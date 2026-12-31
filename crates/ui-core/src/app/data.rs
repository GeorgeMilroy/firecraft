//! What Settings → Data says and does (LOC-040, LOC-041, LOC-042, LOC-045, SEC-065, SEC-092,
//! SEC-124), without a toolkit: the words of each kind of saved data, what the engine says that
//! clearing and erasing would remove, why a settings file was refused, and reading and writing
//! one through the file picker.

use std::sync::{Arc, Mutex, PoisonError};

use firecraft_engine::commands::data::{
    CopySummary, DataFamily, FamilySummary, MigrationStopped, SummaryOutput,
};
use firecraft_engine::commands::settings::{
    ExportOutput, IMPORT_CHOICE_REFUSED, IMPORT_CHOICE_UNKNOWN, ImportOutput,
};
use firecraft_engine::{
    CONFIRMATION_REQUIRED, Given, Invocation, RemovedRecords, RetentionReport, StatedChange,
    StoreState, settings,
};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error, FactValue};
use firecraft_ports::{CapabilityReport, FileFilter, FilePicker, FileSource, PlatformKind};

use super::asked::asked_one;
use super::capability::{NotCanonical, session_only_notice};
use super::front::firestore::filing::bringing::{QueryPicks, brought, queries_refusal};
use super::importing::{self, Picks};
use super::kept::setting_of;
use super::stored;
use super::view::{self, ErrorReport, Load};
use crate::wire;

/// A value a task on the spawner hands to the interface: put once, taken once.
pub struct Mailbox<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Mailbox<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Mailbox<T> {
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }

    pub fn put(&self, value: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }

    /// What was put, once.
    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// What the engine said a confirmation must hold, and what would be lost (SEC-092, SEC-124).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    /// The text the engine wants as the confirmation.
    pub confirm: String,
    /// Google sign-ins that would be deleted without being revoked: a count, or `None` when
    /// the engine could not count them.
    pub sign_ins: Option<u64>,
    /// Where the user removes FireCraft's access at Google, when there may be a sign-in.
    pub revoke_at: Option<String>,
    /// The copy kept before a migration is deleted too (LOC-073).
    pub deletes_copy: bool,
    /// The records that the clean-up which follows deletes, by family (LOC-044).
    pub deletes: Vec<(&'static str, u64)>,
    /// The families of which that clean-up deletes nothing, because this version cannot use them
    /// as they are stored (LOC-023).
    pub leaves: Vec<&'static str>,
    /// It is asked again, because what would be removed changed while the user was asked.
    pub again: bool,
    /// All of it, as the engine compares it with what it is about to remove (SEC-131).
    stated: StatedChange,
}

/// What the clean-up that follows a change of the settings deletes at once, as the engine's
/// question about the change says it (LOC-044, LOC-073).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Goes {
    /// How many records, by family.
    records: Vec<(&'static str, u64)>,
    /// The copy kept before a migration too.
    copy: bool,
    /// The families of which nothing goes, because this version cannot use them as they are
    /// stored (LOC-023).
    leaves: Vec<&'static str>,
}

impl Goes {
    /// What the facts of `error` say.
    #[must_use]
    pub fn of(error: &Error) -> Self {
        let family = |name: &'static str| {
            let what = name.strip_prefix(wire!("deletes"))?;
            what.strip_prefix('_')
        };
        let records = error.facts().iter().filter_map(|fact| match fact.value {
            FactValue::Unsigned(records) => Some((family(fact.name.as_str())?, records)),
            _ => None,
        });
        Self {
            records: records.collect(),
            copy: error.fact(wire!("deletes_premigration_copy")).is_some(),
            leaves: error
                .facts()
                .iter()
                .filter_map(|fact| {
                    let name = fact.name.as_str().strip_prefix(wire!("leaves"))?;
                    name.strip_prefix('_')
                })
                .collect(),
        }
    }

    /// The families of which nothing goes.
    #[must_use]
    pub fn leaves(&self) -> &[&'static str] {
        &self.leaves
    }

    /// A sentence for the records and one for the copy, for what goes.
    #[must_use]
    pub fn sentences(&self) -> Vec<String> {
        let records = deleted_at_once(self.records.iter().copied());
        let copy = self.copy.then(copy_goes_too);
        records.into_iter().chain(copy).collect()
    }
}

impl Statement {
    /// The statement in the engine's refusal of an invocation sent without a confirmation.
    #[must_use]
    pub fn of(error: &Error) -> Option<Self> {
        let confirm = asked_one(error, wire!("confirm"))?.to_owned();
        Self::with(error, confirm)
    }

    /// The same where the refusal does not say the text that confirms, because it is the user's
    /// own, such as a name: the caller knows it, and gives it as `confirm`.
    #[must_use]
    pub fn with(error: &Error, confirm: String) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let sign_ins = match error.fact(wire!("google_sign_ins")) {
            Some(FactValue::Unsigned(count)) => Some(count),
            _ if error.fact(wire!("google_sign_ins_unknown")).is_some() => None,
            _ => Some(0),
        };
        let revoke_at = error
            .fact(wire!("revoke_at"))
            .and_then(|value| value.as_text())
            .map(str::to_owned);
        let Goes {
            records,
            copy,
            leaves,
        } = Goes::of(error);
        Some(Self {
            confirm,
            sign_ins,
            revoke_at,
            deletes_copy: copy,
            deletes: records,
            leaves,
            again: error.fact(wire!("outdated")).is_some(),
            stated: StatedChange::cleared(error),
        })
    }

    /// What to send for a user who confirmed clearing what this statement says, and nothing else.
    #[must_use]
    pub fn given(&self) -> Given {
        Given::of(vec![self.confirm.clone()], vec![self.stated.clone()])
    }

    /// Why the user is asked again, if they are.
    #[must_use]
    pub fn again_sentence(&self) -> Option<String> {
        self.again.then(|| {
            tr!(
                "What this removes changed while you were asked, so nothing was removed yet. This \
                 is what it removes now."
            )
        })
    }

    /// What the clean-up that follows deletes, by family, if anything (LOC-044), and what it
    /// leaves out.
    #[must_use]
    pub fn deletes_sentence(&self) -> Option<String> {
        let goes = deleted_at_once(self.deletes.iter().copied())?;
        let left = left_out(&self.leaves);
        Some(
            std::iter::once(goes)
                .chain(left)
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    /// What the statement says about Google sign-ins, if there may be one.
    #[must_use]
    pub fn sign_ins_sentence(&self) -> Option<String> {
        let page = self.revoke_at.as_deref()?;
        Some(match self.sign_ins {
            Some(0) => return None,
            Some(count) => tr!(
                one: "{count} Google sign-in is deleted from this device but not revoked at Google. Remove FireCraft's access on your Google Account's page {page}.",
                other: "{count} Google sign-ins are deleted from this device but not revoked at Google. Remove FireCraft's access on your Google Account's page {page}.",
                count = count,
                page = page,
            ),
            None => tr!(
                "Google sign-ins that may be among them are deleted from this device but not \
                 revoked at Google. Remove FireCraft's access on your Google Account's page \
                 {page}.",
                page = page
            ),
        })
    }
}

/// What a clean-up deletes at once, by family (LOC-044): `removed` gives each family's identifier
/// and how many records go, once or more. `None` when nothing does.
fn deleted_at_once(removed: impl Iterator<Item = (&'static str, u64)>) -> Option<String> {
    let mut families: Vec<(&str, u64)> = Vec::new();
    for (family, records) in removed {
        match families.iter_mut().find(|(known, _)| *known == family) {
            Some((_, all)) => *all = all.saturating_add(records),
            None => families.push((family, records)),
        }
    }
    families.retain(|(_, records)| *records > 0);
    if families.is_empty() {
        return None;
    }
    let records: Vec<String> = families
        .into_iter()
        .map(|(family, records)| records_of(family, records))
        .collect();
    Some(tr!(
        "Saved data past the new periods and limits is deleted at once: {records}. That cannot be \
         undone.",
        records = records.join(", ")
    ))
}

/// That nothing of `families` is deleted by a clean-up, because this version cannot use them as they
/// are stored, or not the one that is cleaned with them (LOC-021, LOC-023); `None` for none. Where
/// those are the undo snapshots without the log, the entries that name some stay too (LOC-032).
#[must_use]
pub fn left_out(families: &[&'static str]) -> Option<String> {
    let mut named: Vec<String> = Vec::new();
    for family in DataFamily::ALL {
        if families.contains(&family.id().as_str()) {
            named.push(family_name(family));
        }
    }
    if named.is_empty() {
        return None;
    }
    let said = tr!(
        "Nothing of this is deleted by a clean-up, because this version cannot use all of it as it \
         is stored: {kinds}.",
        kinds = named.join(", ")
    );
    let left = |family: DataFamily| families.contains(&family.id().as_str());
    if left(DataFamily::Activity) || !left(DataFamily::UndoSnapshots) {
        return Some(said);
    }
    let entries = tr!(
        "The entries of the activity log that belong to undo snapshots stay with them; the others \
         are deleted only past the period or the size of the log itself."
    );
    Some(format!("{said} {entries}"))
}

/// How many records of `family`, in words that name it.
fn records_of(family: &str, count: u64) -> String {
    if family == wire!("query_history") {
        tr!(
            one: "{count} query in the history",
            other: "{count} queries in the history",
            count = count,
        )
    } else if family == wire!("known_names") {
        tr!(one: "{count} known name", other: "{count} known names", count = count)
    } else if family == wire!("activity") {
        tr!(
            one: "{count} entry of the activity log",
            other: "{count} entries of the activity log",
            count = count,
        )
    } else if family == wire!("undo_snapshots") {
        tr!(one: "{count} undo snapshot", other: "{count} undo snapshots", count = count)
    } else if family == wire!("usage_history") {
        tr!(
            one: "{count} entry of the usage history",
            other: "{count} entries of the usage history",
            count = count,
        )
    } else {
        tr!(one: "{count} other record", other: "{count} other records", count = count)
    }
}

/// What importing the settings of a file deletes at once, by family (LOC-044, SEC-065).
#[must_use]
pub fn import_deletes(review: &ImportOutput) -> Vec<String> {
    let Some(report) = &review.deletes else {
        return Vec::new();
    };
    let removed = report
        .removed
        .iter()
        .map(|removed| (removed.family, removed.records));
    let copy = report.copy_removed.then(copy_goes_too);
    let mut said: Vec<String> = deleted_at_once(removed).into_iter().chain(copy).collect();
    if !said.is_empty() {
        said.extend(left_out(&report.skipped));
    }
    said
}

/// A file of settings or of a query that the user chose, read.
#[derive(Clone)]
pub struct Chosen {
    pub name: String,
    /// Its contents, or `None` when they are not UTF-8 text.
    pub contents: Option<String>,
}

/// Neither the name nor what is in it (SEC-091).
impl std::fmt::Debug for Chosen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("chosen"))
            .field(wire!("bytes"), &self.contents.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

/// The statement of an invocation sent without its confirmation, or why there is none.
pub fn statement<T>(result: Result<T, Error>) -> Load<Statement> {
    statement_by(result, Statement::of)
}

/// Why a removal cannot be confirmed while its statement is not there: it is still read, or could
/// not be, which the dialog says.
#[must_use]
pub fn unconfirmed<T>(statement: Option<&Load<T>>) -> String {
    match statement {
        Some(Load::Failed(_)) => tr!("Nothing can be removed now; the reason is given above."),
        _ => tr!("Wait until it says what is removed."),
    }
}

/// The same with the statement that `read` makes of the refusal.
pub fn statement_by<T>(
    result: Result<T, Error>,
    read: impl FnOnce(&Error) -> Option<Statement>,
) -> Load<Statement> {
    let what = tr!("What this would remove could not be read.");
    match result {
        Err(error) => {
            read(&error).map_or_else(|| Load::Failed(view::report(&error, &what)), Load::Ready)
        }
        // The engine runs such a command only with its confirmation; it never ran here.
        Ok(_) => Load::Failed(view::report(
            &Error::new(Category::Internal, CONFIRMATION_REQUIRED),
            &what,
        )),
    }
}

/// What a failed action says.
pub fn failure(error: &Error) -> ErrorReport {
    view::stated(
        error,
        tr!(
            "This did not work: {problem}, code {code}.",
            problem = view::category_name(error.category()).to_lowercase(),
            code = error.code().as_str()
        ),
    )
}

/// What a failed erasure says while the store is in `state`, and whether that holds only until the
/// store opens. Where the keychain did not answer in time, the removal of the key may still come to
/// pass: the sentence says what is known, and what to do in either case. A store that is open again
/// shows that the key stayed, so nothing of it is said then.
#[must_use]
pub fn erase_failure(error: &Error, state: &StoreState) -> (ErrorReport, bool) {
    if state.is_open() || !stored::unanswered(error) {
        return (failure(error), false);
    }
    let report = view::stated(
        error,
        tr!(
            "The keychain did not answer in time, so it is not known whether the key that protects \
             your saved data was removed. Your saved data stays closed until the keychain has \
             answered. Then choose Try again if you want to keep it, which works if the key is \
             still there, or Erase all data to finish."
        ),
    );
    (report, true)
}

/// Why a settings file was not imported, said of the file `name`, with where the problem is
/// when the engine says (LOC-045, SEC-061).
pub fn file_refusal(error: &Error, name: &str) -> ErrorReport {
    view::stated(error, file_refusal_sentence(error, name))
}

/// The sentence of [`file_refusal`].
pub fn file_refusal_sentence(error: &Error, name: &str) -> String {
    let number = |fact: &str| match error.fact(fact) {
        Some(FactValue::Unsigned(value)) => value.to_string(),
        Some(other) => other.to_string(),
        None => tr!("unknown"),
    };
    let code = error.code();
    if let Some(said) = queries_refusal(error, name) {
        said
    } else if code == settings::FILE_TOO_LARGE {
        tr!(
            "{name} was not imported: it is larger than {limit} bytes, the most a settings file \
             may be.",
            name = name,
            limit = number(wire!("limit"))
        )
    } else if code == settings::FILE_TOO_DEEP {
        tr!(
            "{name} was not imported: it nests deeper than {limit} levels, the most a settings \
             file may.",
            name = name,
            limit = number(wire!("limit"))
        )
    } else if code == settings::FILE_NOT_JSON {
        tr!(
            "{name} was not imported: it is not JSON. The first problem is at line {line}, \
             column {column}.",
            name = name,
            line = number(wire!("line")),
            column = number(wire!("column"))
        )
    } else if code == settings::FILE_OTHER_KIND || code == settings::FILE_NO_VERSION {
        tr!(
            "{name} was not imported: it is not a FireCraft settings file. Its first lines must \
             say “firecraft”: “settings” and give its formatVersion.",
            name = name
        )
    } else if code == settings::FILE_NEWER {
        tr!(
            "{name} was not imported: a newer version of FireCraft wrote it, in format version \
             {found}. This version reads format version {newest} and older.",
            name = name,
            found = number(wire!("found")),
            newest = number(wire!("newest"))
        )
    } else if code == settings::FILE_MANIFEST {
        tr!(
            "{name} was not imported: it is a kind of FireCraft file this version does not read \
             yet.",
            name = name
        )
    } else if code == settings::FILE_INVALID_SECTION
        && error
            .fact(wire!("section"))
            .and_then(|value| value.as_text())
            == Some(wire!("connections"))
    {
        connections_refusal(error, name)
    } else if error.fact(wire!("outdated")).is_some() {
        tr!(
            "{name} was not imported: what is saved here changed after it was read. Nothing was \
             changed; import it again.",
            name = name
        )
    } else if code == IMPORT_CHOICE_UNKNOWN || code == IMPORT_CHOICE_REFUSED {
        tr!(
            "{name} was not imported: the connections saved here changed after it was read. \
             Nothing was changed; import it again.",
            name = name
        )
    } else if code == settings::FILE_INVALID_SECTION {
        tr!(
            "{name} was not imported: its settings section is not a list of settings.",
            name = name
        )
    } else if code == settings::INVALID_VALUE {
        let setting = error
            .fact(wire!("setting"))
            .and_then(|value| value.as_text())
            .map(|key| setting_of(key).map_or_else(|| key.to_owned(), |setting| setting.label()))
            .unwrap_or_default();
        tr!(
            "{name} was not imported: it gives the setting “{setting}” a value it cannot have. \
             Nothing was changed.",
            name = name,
            setting = setting
        )
    } else {
        tr!(
            "{name} was not imported: {problem}, code {code}. Nothing was changed.",
            name = name,
            problem = view::category_name(error.category()).to_lowercase(),
            code = code.as_str()
        )
    }
}

/// Why the connections section of a settings file was refused, said of the file `name` with the
/// place of the connection and the member that failed (LOC-045, SEC-061). The file is never
/// quoted (SEC-128).
pub fn connections_refusal(error: &Error, name: &str) -> String {
    let text = |fact: &str| {
        error
            .fact(fact)
            .and_then(|value| value.as_text().map(str::to_owned))
    };
    let number = |fact: &str| match error.fact(fact) {
        Some(FactValue::Unsigned(value)) => value.to_string(),
        Some(other) => other.to_string(),
        None => tr!("unknown"),
    };
    let problem = text(wire!("problem"));
    match problem.as_deref() {
        Some(problem) if problem == wire!("too_many") => tr!(
            "{name} was not imported: it holds more than {limit} connections, the most a settings \
             file may.",
            name = name,
            limit = number(wire!("limit"))
        ),
        Some(problem) if problem == wire!("not_a_list") => tr!(
            "{name} was not imported: its connections section is not a list of connections.",
            name = name
        ),
        Some(problem) if problem == wire!("duplicate") => tr!(
            "{name} was not imported: connection {item} has the same ID as one before it.",
            name = name,
            item = number(wire!("item"))
        ),
        Some(problem) if problem == wire!("shape") => tr!(
            "{name} was not imported: connection {item} is not a connection this version reads.",
            name = name,
            item = number(wire!("item"))
        ),
        _ => tr!(
            "{name} was not imported: connection {item} has a value it cannot have, in {member}. \
             Nothing was changed.",
            name = name,
            item = number(wire!("item")),
            member = text(wire!("member")).unwrap_or_default()
        ),
    }
}

/// The name of a record family, in words.
pub fn family_name(family: DataFamily) -> String {
    match family {
        DataFamily::Settings => tr!("Settings"),
        DataFamily::Connections => tr!("Connections"),
        DataFamily::Credentials => tr!("Credentials"),
        DataFamily::WorkspaceSession => tr!("Open tabs and panes"),
        DataFamily::SavedQueries => tr!("Saved queries"),
        DataFamily::QueryHistory => tr!("Query history"),
        DataFamily::KnownNames => tr!("Known names"),
        DataFamily::Activity => tr!("Activity log"),
        DataFamily::UndoSnapshots => tr!("Undo snapshots"),
        DataFamily::UsageHistory => tr!("Usage history"),
        DataFamily::SavedViews => tr!("Saved views and filters"),
        DataFamily::PremigrationCopy => tr!("Copy kept before an update"),
    }
}

/// What clearing `family` removes and what stays, in words.
pub fn family_clears(family: DataFamily) -> String {
    match family {
        DataFamily::Settings => tr!(
            "Every setting goes back to its default. Your connections and credentials stay as \
             they are."
        ),
        DataFamily::Connections => tr!(
            "Every saved connection is removed from this device. Your settings and credentials \
             stay as they are."
        ),
        DataFamily::Credentials => tr!(
            "Every saved key, Google sign-in and OAuth client is removed from this device; \
             connections that used one will ask for it again. Your settings and connections \
             stay as they are."
        ),
        DataFamily::WorkspaceSession => tr!(
            "The open tabs and panes are forgotten; the next start opens none. Everything else \
             stays as it is."
        ),
        DataFamily::SavedQueries => {
            tr!("Every saved query is removed from this device. Everything else stays as it is.")
        }
        DataFamily::QueryHistory => {
            tr!("Every query you ran is removed from the history. Everything else stays as it is.")
        }
        DataFamily::KnownNames => tr!(
            "The collection and path names FireCraft has seen are forgotten; they are learned \
             again as you browse. Everything else stays as it is."
        ),
        DataFamily::Activity => tr!(
            "Every entry of the activity log is removed, with its undo snapshots, so nothing \
             already done can be undone. Everything else stays as it is."
        ),
        DataFamily::UndoSnapshots => tr!(
            "Every undo snapshot is removed, so nothing already done can be undone; the \
             activity log keeps its entries and says that their snapshots were deleted."
        ),
        DataFamily::UsageHistory => tr!(
            "The daily counts of reads, writes and deletes are removed. Everything else stays \
             as it is."
        ),
        DataFamily::SavedViews => tr!(
            "Every saved view and filter is removed from this device. Everything else stays as \
             it is."
        ),
        DataFamily::PremigrationCopy => tr!(
            "The copy of your saved data made before this version updated it is deleted. An \
             update that has not finished can then no longer go back to it. Your saved data \
             stays as it is."
        ),
    }
}

pub fn clear_title(family: DataFamily) -> String {
    match family {
        DataFamily::Settings => tr!("Clear the saved settings?"),
        DataFamily::Connections => tr!("Clear the saved connections?"),
        DataFamily::Credentials => tr!("Clear the saved credentials?"),
        DataFamily::WorkspaceSession => tr!("Clear the open tabs and panes?"),
        DataFamily::SavedQueries => tr!("Clear the saved queries?"),
        DataFamily::QueryHistory => tr!("Clear the query history?"),
        DataFamily::KnownNames => tr!("Clear the known names?"),
        DataFamily::Activity => tr!("Clear the activity log?"),
        DataFamily::UndoSnapshots => tr!("Clear the undo snapshots?"),
        DataFamily::UsageHistory => tr!("Clear the usage history?"),
        DataFamily::SavedViews => tr!("Clear the saved views and filters?"),
        DataFamily::PremigrationCopy => tr!("Delete the copy kept before an update?"),
    }
}

pub fn clear_action(family: DataFamily) -> String {
    match family {
        DataFamily::Settings => tr!("Clear settings"),
        DataFamily::Connections => tr!("Clear connections"),
        DataFamily::Credentials => tr!("Clear credentials"),
        DataFamily::WorkspaceSession => tr!("Clear tabs and panes"),
        DataFamily::SavedQueries => tr!("Clear saved queries"),
        DataFamily::QueryHistory => tr!("Clear query history"),
        DataFamily::KnownNames => tr!("Clear known names"),
        DataFamily::Activity => tr!("Clear activity log"),
        DataFamily::UndoSnapshots => tr!("Clear undo snapshots"),
        DataFamily::UsageHistory => tr!("Clear usage history"),
        DataFamily::SavedViews => tr!("Clear saved views"),
        DataFamily::PremigrationCopy => tr!("Delete the copy"),
    }
}

/// How long a family's records are kept, in words (spec 004, section 2).
pub fn retention(retention: &str) -> String {
    if retention == wire!("until_changed") {
        tr!("Kept until you change them.")
    } else if retention == wire!("until_removed") {
        tr!("Kept until you remove them.")
    } else if retention == wire!("until_signed_out_or_unused") {
        tr!("Kept until you sign out, or until no connection uses them.")
    } else if retention == wire!("until_deleted") {
        tr!("Kept until you delete them.")
    } else if retention == wire!("query_history_days_and_items") {
        tr!(
            "Kept for the days and up to the number per database that Query history retention \
             sets."
        )
    } else if retention == wire!("known_names_days") {
        tr!("Kept until not seen for the days that Known names retention sets.")
    } else if retention == wire!("activity_days_and_mib") {
        tr!("Kept for the days and up to the size that Activity log retention sets.")
    } else if retention == wire!("with_activity_entry") {
        tr!("Kept with their activity log entry, unless the store needs the room.")
    } else if retention == wire!("usage_history_days") {
        tr!("Kept for the days that Usage history retention sets.")
    } else {
        tr!("Kept as this version decides.")
    }
}

/// What the last retention pass did, when there is something to say.
pub fn retention_sentence(report: &RetentionReport) -> Option<String> {
    if let Some(code) = report.failed {
        return Some(tr!(
            "The last clean-up of old data stopped (code {code}); it is tried again later.",
            code = code
        ));
    }
    if report.waits_for_root {
        return Some(tr!(
            "Clean-up of old data waits for FireCraft at the root of this site, because a copy \
             kept before an update exists."
        ));
    }
    let is_snapshot = |removed: &RemovedRecords| removed.family == wire!("undo_snapshots");
    let count = |of: &dyn Fn(&RemovedRecords) -> bool| {
        let removed = report.removed.iter().filter(|removed| of(removed));
        removed
            .map(|it| it.records)
            .fold(0_u64, u64::saturating_add)
    };
    let [items, activity, room] = [wire!("items"), wire!("activity_size"), wire!("size_limit")];
    let because = |reason: &'static str| count(&|it| it.reason == reason && !is_snapshot(it));
    let mut says = Vec::new();
    let old = count(&|it| ![items, activity, room].contains(&it.reason) && !is_snapshot(it));
    if old > 0 {
        says.push(tr!(
            one: "The last clean-up removed {count} record older than its retention.",
            other: "The last clean-up removed {count} records older than their retention.",
            count = old,
        ));
    }
    let queries = because(items);
    if queries > 0 {
        says.push(tr!(
            one: "The last clean-up removed {count} query beyond the number that the history keeps for each database.",
            other: "The last clean-up removed {count} queries beyond the number that the history keeps for each database.",
            count = queries,
        ));
    }
    let entries = because(activity);
    if entries > 0 {
        says.push(tr!(
            one: "The last clean-up removed {count} old entry of the activity log to keep the log under its own size limit.",
            other: "The last clean-up removed {count} old entries of the activity log to keep the log under its own size limit.",
            count = entries,
        ));
    }
    // Beside snapshots nothing but entries goes for want of room (LOC-033).
    let entries = because(room);
    if entries > 0 {
        says.push(tr!(
            one: "The last clean-up removed {count} old entry of the activity log to keep the saved data under its size limit.",
            other: "The last clean-up removed {count} old entries of the activity log to keep the saved data under its size limit.",
            count = entries,
        ));
    }
    // One change has a snapshot of each document it changed.
    let snapshots = count(&|it| it.reason == room && is_snapshot(it));
    if snapshots > 0 {
        says.push(tr!(
            one: "The last clean-up removed {count} undo snapshot to keep the saved data under its size limit; what was changed in its document can no longer be undone.",
            other: "The last clean-up removed {count} undo snapshots to keep the saved data under its size limit; what was changed in their documents can no longer be undone.",
            count = snapshots,
        ));
    }
    let snapshots = count(&|it| it.reason != room && is_snapshot(it));
    if snapshots > 0 {
        says.push(tr!(
            one: "The last clean-up removed {count} undo snapshot with its entry of the activity log; what was changed in its document can no longer be undone.",
            other: "The last clean-up removed {count} undo snapshots with their entries of the activity log; what was changed in their documents can no longer be undone.",
            count = snapshots,
        ));
    }
    says.extend(left_out(&report.skipped));
    (!says.is_empty()).then(|| says.join(" "))
}

/// Whether there is nothing to say of what is saved but that there is nothing: no record, no copy
/// kept before an update, and no kind of data that is refused or waits (LOC-015, LOC-021).
#[must_use]
pub fn is_nothing_saved(summary: &SummaryOutput) -> bool {
    let is_empty = |family: &FamilySummary| {
        family.records == 0 && family.bytes == 0 && family_problems(family, summary).is_empty()
    };
    summary.copy.is_none() && summary.unknown == 0 && summary.families.iter().all(is_empty)
}

/// That saved data of a kind that this version does not know is here too, and the way out (LOC-023,
/// LOC-042); `None` where there is none.
#[must_use]
pub fn unknown_kinds(saved: &SummaryOutput) -> Option<String> {
    (saved.unknown > 0).then(|| {
        tr!(
            "Saved data of a kind that this version does not know is also here, and is left \
             untouched. A newer version may read it; {erase} removes it only together with \
             everything else that FireCraft saved.",
            erase = tr!("Erase all data")
        )
    })
}

/// Whether `family`, which holds something that is read, cannot be cleared because the kind of data
/// that changes with it is refused: the activity log goes with its undo snapshots (JOB-123), and
/// without them its entries are marked (JOB-139), so the engine clears neither while it does not read
/// the other.
fn is_held(family: &FamilySummary, saved: &SummaryOutput) -> bool {
    let partner = match family.family {
        DataFamily::Activity => DataFamily::UndoSnapshots,
        DataFamily::UndoSnapshots => DataFamily::Activity,
        _ => return false,
    };
    let mut others = saved.families.iter();
    family.refusal.is_none()
        && family.bytes > 0
        && others.any(|other| other.family == partner && other.refusal.is_some())
}

/// Why `family`, one of the kinds of data `saved`, cannot be cleared as it is stored: the engine
/// clears nothing that it refuses to read, whatever its size (LOC-023), nor what changes together
/// with that; and what is empty needs no clearing.
#[must_use]
pub fn not_cleared(family: &FamilySummary, saved: &SummaryOutput) -> Option<String> {
    if family.refusal.is_none() && family.bytes == 0 {
        return Some(tr!("Nothing of this kind is saved."));
    }
    not_read(family, saved)
}

/// The same where the reason is that this version does not read `family`, or the kind of data that
/// changes with it.
#[must_use]
pub fn not_read(family: &FamilySummary, saved: &SummaryOutput) -> Option<String> {
    if family.refusal.is_some() {
        return Some(tr!("This version cannot clear what it does not read."));
    }
    is_held(family, saved).then(|| {
        if family.family == DataFamily::Activity {
            tr!("Clearing it clears the undo snapshots too, which this version does not read.")
        } else {
            tr!("Clearing them changes the activity log too, which this version does not read.")
        }
    })
}

/// Why a family is not used while its migration to this version has stopped (LOC-021), in words
/// for each kind of reason; nothing of a record is in it.
pub fn stopped_sentence(stopped: &MigrationStopped) -> String {
    if let Some(family) = stopped.waits_for {
        return tr!(
            "This kind of data is not used until it is brought up to this version, which waits \
             for {family}: they come first, and any of their records that cannot be read must be \
             removed.",
            family = family_name(family)
        );
    }
    match stopped.code {
        code if code == wire!("store.family.migration_stopped") => tr!(
            "This kind of data is not used until it is brought up to this version, which stopped \
             at a record that cannot be read. Once that record is removed, it goes on at the next \
             start."
        ),
        code if code == wire!("store.key.unavailable") || code == wire!("store.key.not_found") => {
            tr!(
                "This kind of data is not used until it is brought up to this version, which \
                 stopped because the key that opens it could not be used. It is tried again at \
                 the next start."
            )
        }
        code => tr!(
            "This kind of data is not used until it is brought up to this version, which stopped \
             (error {code}). It is tried again at the next start.",
            code = code
        ),
    }
}

/// The file name the save picker suggests.
pub fn suggested_name() -> String {
    tr!(context: "file name", "firecraft-settings.json")
}

/// The filter the pickers offer: FireCraft settings files, which are JSON.
pub fn settings_filter() -> Vec<FileFilter> {
    vec![FileFilter {
        label_key: SETTINGS_FILES.english(),
        extensions: vec![wire!("json")],
    }]
}

/// The label of the pickers' filter, which the host translates.
pub const SETTINGS_FILES: firecraft_i18n::Key = firecraft_i18n::key!("FireCraft settings files");

/// The words of a picker filter's label key, for the host that shows the picker; the key
/// itself when it is not one of the interface's.
#[must_use]
pub fn filter_label(key: &str) -> String {
    if key == SETTINGS_FILES.english() {
        firecraft_i18n::translate(SETTINGS_FILES)
    } else if key == super::exporting_log::LOG_FILES.english() {
        firecraft_i18n::translate(super::exporting_log::LOG_FILES)
    } else if key == super::front::firestore::filing::QUERY_FILES.english() {
        firecraft_i18n::translate(super::front::firestore::filing::QUERY_FILES)
    } else if key == super::front::firestore::document_files::DOCUMENT_FILES.english() {
        firecraft_i18n::translate(super::front::firestore::document_files::DOCUMENT_FILES)
    } else if key == super::add::KEY_FILES.english() {
        firecraft_i18n::translate(super::add::KEY_FILES)
    } else if key == super::add::google::CLIENT_FILES.english() {
        firecraft_i18n::translate(super::add::google::CLIENT_FILES)
    } else {
        key.to_owned()
    }
}

/// Asks where to save, then writes the engine's settings file there.
/// What the file holds, without its contents, or `None` when the user cancelled the picker.
pub async fn write_export(
    picker: &dyn FilePicker,
    name: String,
    export: &mut Invocation<ExportOutput>,
) -> Result<Option<ExportOutput>, Error> {
    let Some(mut sink) = picker.pick_save(name, settings_filter()).await? else {
        export.cancel();
        return Ok(None);
    };
    let mut file = export.outcome().await?;
    let contents = std::mem::take(&mut file.contents);
    sink.write(contents.into_bytes()).await?;
    sink.finish().await?;
    Ok(Some(file))
}

/// Asks for a settings file and reads it, a piece at a time, up to one byte more than a
/// settings file may hold, so that the engine refuses a larger one by its size (SEC-061).
/// `None` when the user cancelled.
pub async fn read_import(picker: &dyn FilePicker) -> Result<Option<Chosen>, Error> {
    let mut chosen = picker.pick_open(settings_filter(), false).await?;
    match chosen.pop() {
        Some(source) => read_chosen(source, settings::MAX_FILE_BYTES.saturating_add(1))
            .await
            .map(Some),
        None => Ok(None),
    }
}

/// Reads `source` a piece at a time, up to `limit` bytes.
pub(crate) async fn read_chosen(
    source: Box<dyn FileSource>,
    limit: usize,
) -> Result<Chosen, Error> {
    let (name, bytes) = read_bytes(source, limit).await?;
    let contents = String::from_utf8(bytes).ok();
    Ok(Chosen { name, contents })
}

/// The same for a file that need not be text: its name as it is shown, and its bytes.
pub async fn read_bytes(
    mut source: Box<dyn FileSource>,
    limit: usize,
) -> Result<(String, Vec<u8>), Error> {
    let mut bytes = Vec::new();
    while bytes.len() < limit {
        let wanted = limit.saturating_sub(bytes.len());
        match source.read(wanted).await? {
            Some(piece) if !piece.is_empty() => bytes.extend_from_slice(&piece),
            _ => break,
        }
    }
    // Shown in the dialog's title and in messages, cleaned and cut (SEC-128).
    let name = view::file_name(source.name());
    // The file is no longer needed: it is closed before anything else happens (SEC-006).
    drop(source);
    Ok((name, bytes))
}

/// How many changes an import makes: the settings it changes, when that section is chosen, the
/// connections it adds, copies or replaces, when `picks` is given for a chosen connections
/// section, and the saved queries it brings in, when `queries` is given for theirs.
pub fn import_changes(
    review: &ImportOutput,
    settings_section: bool,
    picks: Option<&Picks>,
    queries: Option<&QueryPicks>,
) -> usize {
    let settings = if settings_section {
        review.changes.len()
    } else {
        0
    };
    settings
        .saturating_add(picks.map_or(0, |picks| picks.changes(review)))
        .saturating_add(queries.map_or(0, QueryPicks::changes))
}

/// Why an import cannot be applied yet: no section chosen, a listed connection with no choice
/// (LOC-045), or a change that weakens a protection or a change of a replaced connection that
/// the user has not confirmed, one by one (SEC-065), or saved queries that wait for a choice
/// (FS-058). `picks` is given when the connections section is chosen, and `queries` when that of
/// the saved queries is.
pub fn import_blocked(
    review: &ImportOutput,
    turned_on: &[&'static str],
    settings_section: bool,
    picks: Option<&Picks>,
    queries: Option<&QueryPicks>,
) -> Option<String> {
    let picks = picks.filter(|_| !review.connections.is_empty());
    let only_settings = review.connections.is_empty() && review.queries.is_none();
    let off = if settings_section {
        review
            .changes
            .iter()
            .filter(|change| change.weakens && !turned_on.contains(&change.key))
            .count()
    } else {
        0
    };
    let unchosen = picks.map_or(0, |picks| picks.unchosen(review));
    let unconfirmed = picks.map_or(0, |picks| picks.unconfirmed(review));
    if !settings_section && picks.is_none() && queries.is_none() {
        Some(if only_settings {
            tr!("Choose the settings section to import it.")
        } else {
            tr!("Choose a section to import.")
        })
    } else if unchosen > 0 {
        Some(tr!(
            one: "Choose what to do with the connection that has no choice yet.",
            other: "Choose what to do with each of the {count} connections that have no choice yet.",
            count = unchosen,
        ))
    } else if off > 0 {
        Some(tr!(
            one: "Turn on the change marked less safe, or cancel.",
            other: "Turn on each of the {count} changes marked less safe, or cancel.",
            count = off,
        ))
    } else if unconfirmed > 0 {
        Some(tr!(
            one: "Tick the change to confirm under a connection you replace, or cancel.",
            other: "Tick each of the {count} changes to confirm under the connections you replace, or cancel.",
            count = unconfirmed,
        ))
    } else if let Some(waits) = queries.and_then(QueryPicks::waits) {
        Some(waits)
    } else if import_changes(review, settings_section, picks, queries) == 0 {
        // Settings this version does not know are left out, so they change nothing either.
        Some(if picks.is_none() && queries.is_none() {
            tr!("The file changes no setting.")
        } else {
            tr!("The import changes nothing you chose.")
        })
    } else {
        None
    }
}

/// What an applied import says, the settings it changed and what it did to each connection, and
/// whether it touched any connection.
#[must_use]
pub fn imported(output: &ImportOutput, name: &str) -> (String, bool) {
    let connections = importing::outcome(output);
    let queries = output.queries.as_ref().filter(|queries| queries.total > 0);
    let others = connections.is_some() || queries.is_some();
    let mut said = if output.changes.is_empty() && others {
        tr!("Imported from {name}.", name = name)
    } else {
        tr!(
            one: "{count} setting imported from {name}.",
            other: "{count} settings imported from {name}.",
            count = output.changes.len(),
            name = name,
        )
    };
    if let Some(sentence) = &connections {
        said.push(' ');
        said.push_str(sentence);
    }
    if let Some(queries) = queries {
        said.push(' ');
        said.push_str(&brought(queries));
    }
    (said, connections.is_some())
}

/// What clearing `family` came to.
#[must_use]
pub fn cleared(family: DataFamily, removed: u64) -> String {
    tr!(
        one: "{family}: {count} saved entry removed.",
        other: "{family}: {count} saved entries removed.",
        count = removed,
        family = family_name(family),
    )
}

/// What an export came to: what the file holds, and what was asked for and is not in it.
#[must_use]
pub fn exported(file: &ExportOutput) -> String {
    let settings = !file.settings_left_out && !file.not_chosen.contains(&wire!("settings"));
    let mut said = Vec::new();
    match (settings, file.connections) {
        (true, 0) => said.push(tr!("Your settings were exported.")),
        (true, connections) => said.push(tr!(
            one: "Your settings and {count} connection were exported, without its credential.",
            other: "Your settings and {count} connections were exported, without their credentials.",
            count = connections,
        )),
        (false, 0) => {}
        (false, connections) => said.push(tr!(
            one: "{count} connection was exported, without its credential.",
            other: "{count} connections were exported, without their credentials.",
            count = connections,
        )),
    }
    if file.marks_left_out > 0 {
        said.push(tr!(
            one: "{count} read-only mark is not in the file, because no resource can have its name. It \
                  stays in force on this device.",
            other: "{count} read-only marks are not in the file, because no resource can have their \
                    names. They stay in force on this device.",
            count = file.marks_left_out,
        ));
    }
    if !file.not_chosen.contains(&settings::saved_queries::SECTION) {
        said.push(tr!(
            one: "{count} saved query was exported.",
            other: "{count} saved queries were exported.",
            count = file.queries,
        ));
    }
    if file.queries_left_out > 0 {
        said.push(tr!(
            one: "{count} saved query that this version cannot read is not in the file.",
            other: "{count} saved queries that this version cannot read are not in the file.",
            count = file.queries_left_out,
        ));
    }
    if file.settings_left_out {
        said.push(tr!(
            "Your settings are not in the file, because what is saved of them cannot be read."
        ));
    }
    if said.is_empty() {
        said.push(tr!("The file holds no connection: none is saved here."));
    }
    said.join(" ")
}

/// What there is to say where this copy of FireCraft keeps nothing at all (PRD-003).
#[must_use]
pub fn nothing_kept(
    platform: PlatformKind,
    capabilities: &CapabilityReport,
    not_canonical: Option<NotCanonical>,
) -> String {
    match platform {
        PlatformKind::Web => {
            session_only_notice(capabilities, not_canonical).unwrap_or_else(|| {
                tr!(
                    "FireCraft keeps nothing in this browser: your settings last until the tab \
                     closes."
                )
            })
        }
        PlatformKind::Desktop => tr!(
            "This copy of FireCraft keeps nothing on this device: your settings last until it \
             closes."
        ),
    }
}

/// What a settings file holds, said before the picker opens (LOC-040).
#[must_use]
pub fn file_holds(connections: usize) -> String {
    tr!(
        one: "A settings file holds your settings and your {count} saved connection, and never a credential, so you can bring them to another device, where each connection asks for its credential again. Importing shows what would change before anything does.",
        other: "A settings file holds your settings and your {count} saved connections, and never a credential, so you can bring them to another device, where each connection asks for its credential again. Importing shows what would change before anything does.",
        count = connections,
    )
}

/// The same while not every saved connection can be read, so that their number is not known.
#[must_use]
pub fn file_holds_some() -> String {
    tr!(
        "A settings file holds your settings and those of your saved connections that can be read, \
         and never a credential, so you can bring them to another device, where each connection asks \
         for its credential again. Importing shows what would change before anything does."
    )
}

/// The defaults are shown because the saved settings cannot be read (LOC-015).
#[must_use]
pub fn settings_unreadable() -> String {
    tr!(
        "Your saved settings cannot be read, so the defaults are shown. They stay set aside until \
         you clear the settings below."
    )
}

/// Below the root of the site, clean-up waits for the app at the root (SEC-079).
#[must_use]
pub fn below_root() -> String {
    tr!(
        "FireCraft is not at the root of this site, so the data that holds values from your \
         projects is kept for FireCraft at the root, and its clean-up by age waits for it."
    )
}

/// Why the copy made before an update is still there (LOC-073).
#[must_use]
pub fn copy_kept(copy: &CopySummary) -> String {
    if copy.kept_for.is_empty() {
        return tr!(
            "Every update has finished; the copy is removed by the next change of saved data."
        );
    }
    let names: Vec<String> = copy
        .kept_for
        .iter()
        .map(|kept| family_name(kept.family))
        .collect();
    tr!(
        "Kept so that an update that has not finished can go back to it: {families}.",
        families = names.join(", ")
    )
}

/// What there is to say of a kind of the `saved` data beside how much of it there is: the records
/// that cannot be read, why it is not used (LOC-015, LOC-021), and what is left to do where it cannot
/// be cleared on its own (LOC-042).
#[must_use]
pub fn family_problems(summary: &FamilySummary, saved: &SummaryOutput) -> Vec<String> {
    let mut said = Vec::new();
    if summary.unreadable > 0 {
        said.push(tr!(
            one: "{count} record cannot be read and is set aside.",
            other: "{count} records cannot be read and are set aside.",
            count = summary.unreadable,
        ));
        // Only where it is offered.
        if not_cleared(summary, saved).is_none() {
            said.push(tr!(
                one: "Clearing removes it.",
                other: "Clearing removes them.",
                count = summary.unreadable,
            ));
        }
    }
    if let Some(refusal) = summary.refusal {
        said.push(tr!(
            "This version does not read this kind of data as it is stored (reason {reason}), so \
             it is left as it is.",
            reason = refusal
        ));
        // Its own button is disabled. That one is no way to remove this kind alone.
        said.push(tr!(
            "A newer version may read it; {erase} removes it only together with everything else \
             that FireCraft saved.",
            erase = tr!("Erase all data")
        ));
    }
    if is_held(summary, saved) {
        said.push(tr!(
            "This version cannot clear the activity log and its undo snapshots one without the \
             other, and does not read both. A newer version may; {erase} removes both, together \
             with everything else that FireCraft saved.",
            erase = tr!("Erase all data")
        ));
    }
    said.extend(summary.stopped.as_ref().map(stopped_sentence));
    said
}

/// What erasing all data removes, before it is asked.
#[must_use]
pub fn erase_says() -> String {
    tr!(
        "Removes everything FireCraft saved on this device and the key that protects it, as if \
         FireCraft had never run here."
    )
}

/// What erasing all data removes, in its confirmation.
#[must_use]
pub fn erase_removes() -> String {
    tr!(
        "This removes from this device your settings, connections and credentials, the key that \
         protects them, the copy kept while saved data is updated, and the log files with the \
         notes of earlier crashes. FireCraft then starts as it did the first time. This cannot be \
         undone."
    )
}

/// Where to revoke the Google sign-ins that erasing deleted without revoking them (SEC-092).
#[must_use]
pub fn revoke_says(page: &str) -> String {
    tr!(
        "All data was erased. Google sign-ins were deleted from this device but not revoked at \
         Google: remove FireCraft's access on your Google Account's page {page}.",
        page = page
    )
}

/// The copy of the saved data goes with what is cleared (LOC-073).
#[must_use]
pub fn copy_goes_too() -> String {
    tr!(
        "The copy of your saved data kept before an update is deleted too; an update that has not \
         finished can then no longer go back to it."
    )
}

/// What the file holds that this version leaves out, a sentence each. The names of sections it
/// skips are given apart, because they are data.
#[must_use]
pub fn import_leaves_out(review: &ImportOutput) -> Vec<String> {
    let mut said = Vec::new();
    if review.unknown_settings > 0 {
        said.push(tr!(
            one: "{count} setting in the file is one this version does not know; it is left out.",
            other: "{count} settings in the file are ones this version does not know; they are left out.",
            count = review.unknown_settings,
        ));
    }
    if review.unknown_sections > 0 {
        said.push(tr!(
            one: "{count} other part of the file is not FireCraft's and is skipped.",
            other: "{count} other parts of the file are not FireCraft's and are skipped.",
            count = review.unknown_sections,
        ));
    }
    said
}

/// The sections of the file this version skips.
#[must_use]
pub fn import_skips() -> String {
    tr!("These sections of the file are skipped, because they are not imported here:")
}

#[cfg(test)]
mod tests {
    use super::{
        Statement, exported, family_problems, import_deletes, is_nothing_saved, not_cleared,
        retention_sentence, unknown_kinds,
    };
    use firecraft_engine::commands::data::{
        CopySummary, DataFamily, FamilySummary, MigrationStopped, SummaryOutput,
    };
    use firecraft_engine::commands::settings::{ExportOutput, ImportOutput};
    use firecraft_engine::{CONFIRMATION_REQUIRED, RemovedRecords, RetentionReport};
    use firecraft_model::{Category, Error, FactItem, text};
    use firecraft_testkit::covers;

    /// An export says how many read-only marks the file does not hold, and nothing when it holds
    /// them all.
    #[test]
    fn an_export_says_how_many_marks_are_not_in_the_file() {
        covers!("SEC-110");
        let says = |marks_left_out| {
            exported(&ExportOutput {
                contents: String::new(),
                connections: 1,
                marks_left_out,
                queries: 0,
                queries_left_out: 0,
                not_chosen: vec!["settings", "savedQueries"],
                settings_left_out: false,
            })
        };
        let held = "1 connection was exported, without its credential.";
        assert_eq!(says(0), held);
        assert_eq!(
            says(1),
            format!(
                "{held} 1 read-only mark is not in the file, because no resource can have its name. \
                 It stays in force on this device."
            )
        );
        assert_eq!(
            says(2),
            format!(
                "{held} 2 read-only marks are not in the file, because no resource can have their \
                 names. They stay in force on this device."
            )
        );
    }

    /// A kind of data that holds nothing.
    fn holding_nothing(family: DataFamily) -> FamilySummary {
        FamilySummary {
            family,
            records: 0,
            bytes: 0,
            unreadable: 0,
            status: "empty",
            refusal: None,
            stopped: None,
            retention: "until_changed",
        }
    }

    fn holding(families: Vec<FamilySummary>) -> SummaryOutput {
        SummaryOutput {
            store: "ready",
            families,
            copy: None,
            retention: None,
            unknown: 0,
            below_root: false,
        }
    }

    /// Nothing is saved only where there is nothing to say of any kind of data, nor of a copy.
    #[test]
    fn nothing_is_saved_only_where_no_kind_of_data_says_anything() {
        covers!("LOC-015");
        let empty = || {
            holding(vec![
                holding_nothing(DataFamily::Settings),
                holding_nothing(DataFamily::Connections),
            ])
        };
        // Of the second kind alone, for one that says something is enough.
        let with = |change: fn(&mut FamilySummary)| {
            let mut summary = empty();
            change(summary.families.last_mut().unwrap());
            summary
        };
        assert!(is_nothing_saved(&empty()));
        let refused = with(|family| {
            family.status = "refused";
            family.refusal = Some("unreadable_pointer");
        });
        assert!(!is_nothing_saved(&refused), "refused, with no byte counted");
        let stopped = with(|family| {
            family.status = "needs_migration";
            family.stopped = Some(MigrationStopped {
                code: "store.key.unavailable",
                category: "unavailable",
                waits_for: None,
            });
        });
        assert!(!is_nothing_saved(&stopped), "stopped");
        let set_aside = with(|family| family.unreadable = 1);
        assert!(!is_nothing_saved(&set_aside), "one that cannot be read");
        assert!(!is_nothing_saved(&with(|family| family.records = 1)));
        assert!(!is_nothing_saved(&with(|family| family.bytes = 1)));
        let copied = SummaryOutput {
            copy: Some(CopySummary {
                bytes: None,
                kept_for: Vec::new(),
            }),
            ..empty()
        };
        assert!(!is_nothing_saved(&copied), "only a copy");
        assert_eq!(unknown_kinds(&empty()), None);
        let unknown = SummaryOutput {
            unknown: 1,
            ..empty()
        };
        assert!(!is_nothing_saved(&unknown), "only what is not known");
        let said = unknown_kinds(&unknown).unwrap();
        assert!(said.contains("Erase all data removes it only together"));
    }

    /// The refusal comes before the size: neither is nothing saved there, nor does a clearing help.
    #[test]
    fn what_is_refused_is_not_cleared_whatever_its_size() {
        covers!("LOC-023");
        let family = holding_nothing(DataFamily::Settings);
        let saved = holding(Vec::new());
        let says = |bytes, refusal| {
            let family = FamilySummary {
                bytes,
                refusal,
                ..family.clone()
            };
            not_cleared(&family, &saved)
        };
        let refused = Some("This version cannot clear what it does not read.".to_owned());
        assert_eq!(says(0, Some("unreadable_pointer")), refused);
        assert_eq!(says(9, Some("unreadable_pointer")), refused);
        let nothing = Some("Nothing of this kind is saved.".to_owned());
        assert_eq!(says(0, None), nothing);
        assert_eq!(says(9, None), None);
        // What there is to do instead is said beside it, and only there.
        let instead = "A newer version may read it; Erase all data removes it only together with \
                       everything else that FireCraft saved.";
        let refused = FamilySummary {
            refusal: Some("newer_schema"),
            ..family.clone()
        };
        let said = family_problems(&refused, &saved);
        assert_eq!(said.last().map(String::as_str), Some(instead), "{said:?}");
        assert!(family_problems(&family, &saved).is_empty());
    }

    /// The activity log and its undo snapshots change together: neither is cleared while the other
    /// is refused. No other kind of data is held by one that is refused.
    #[test]
    fn what_changes_with_a_refused_kind_is_not_cleared_either() {
        covers!("LOC-023", "LOC-042");
        let [log, snapshots] = [DataFamily::Activity, DataFamily::UndoSnapshots];
        for refused in DataFamily::ALL {
            let families = DataFamily::ALL.map(|family| FamilySummary {
                bytes: 9,
                refusal: (family == refused).then_some("newer_schema"),
                ..holding_nothing(family)
            });
            let saved = holding(families.to_vec());
            for family in &saved.families {
                let held = [(log, snapshots), (snapshots, log)].contains(&(family.family, refused));
                let is_free = family.family != refused && !held;
                assert_eq!(not_cleared(family, &saved).is_none(), is_free, "{family:?}");
                let said = family_problems(family, &saved);
                assert_eq!(said.is_empty(), is_free, "{family:?}: {said:?}");
                let both = "Erase all data removes both, together with everything else";
                let names_both = said.iter().any(|said| said.contains(both));
                assert_eq!(names_both, held, "{family:?}: {said:?}");
            }
        }
        // That clearing removes what cannot be read is said only where it can be cleared.
        let removes = "Clearing removes it.";
        for (refused, is_said) in [(DataFamily::Settings, true), (snapshots, false)] {
            let families = [log, refused].map(|family| FamilySummary {
                bytes: 9,
                unreadable: 1,
                refusal: (family == refused).then_some("newer_schema"),
                ..holding_nothing(family)
            });
            let saved = holding(families.to_vec());
            let said = family_problems(&saved.families[0], &saved);
            assert!(said[0].starts_with("1 record cannot be read"), "{said:?}");
            assert_eq!(said.contains(&removes.to_owned()), is_said, "{said:?}");
        }
        // What is empty needs no clearing, whatever the other is.
        let refused = FamilySummary {
            refusal: Some("newer_schema"),
            ..holding_nothing(snapshots)
        };
        let empty = holding_nothing(log);
        let saved = holding(vec![empty.clone(), refused]);
        let nothing = Some("Nothing of this kind is saved.".to_owned());
        assert_eq!(not_cleared(&empty, &saved), nothing);
        assert!(family_problems(&empty, &saved).is_empty());
    }

    /// An import says what its settings delete at once, and after it what that leaves out because it
    /// cannot be used. Where nothing is deleted there is nothing to leave out.
    #[test]
    fn an_import_says_what_it_leaves_out_of_what_it_deletes() {
        covers!("LOC-044", "LOC-032");
        let says = |records: u64, skipped: &[&'static str]| {
            let removed = RemovedRecords {
                family: "query_history",
                reason: "age",
                records,
            };
            import_deletes(&ImportOutput {
                applied: false,
                settings_in_file: true,
                changes: Vec::new(),
                deletes: Some(RetentionReport {
                    removed: vec![removed],
                    skipped: skipped.to_vec(),
                    ..RetentionReport::default()
                }),
                unknown_settings: 0,
                skipped_sections: Vec::new(),
                unknown_sections: 0,
                connections: Vec::new(),
                added: 0,
                copied: 0,
                replaced: 0,
                left_out: 0,
                queries: None,
            })
        };
        let deleted = "Saved data past the new periods and limits is deleted at once: 2 queries in \
                       the history. That cannot be undone.";
        let left = "Nothing of this is deleted by a clean-up, because this version cannot use all \
                    of it as it is stored: Activity log, Undo snapshots.";
        let pair = ["activity", "undo_snapshots"];
        assert_eq!(says(2, &pair), [deleted, left]);
        assert_eq!(says(2, &[]), [deleted]);
        assert!(says(0, &pair).is_empty());
    }

    /// A clean-up says what went and why, apart for each reason, and names the undo that is lost
    /// whatever the reason was.
    #[test]
    fn a_clean_up_says_what_went_and_why_and_which_undo_is_lost() {
        covers!("LOC-032", "LOC-033");
        let says = |removed: &[(&'static str, &'static str, u64)]| {
            let of = |&(family, reason, records)| RemovedRecords {
                family,
                reason,
                records,
            };
            retention_sentence(&RetentionReport {
                removed: removed.iter().map(of).collect(),
                ..RetentionReport::default()
            })
        };
        let of_old = "The last clean-up removed 3 records older than their retention.";
        let of_queries = "The last clean-up removed 2 queries beyond the number that the history \
                          keeps for each database.";
        let of_entries = "The last clean-up removed 4 old entries of the activity log to keep the \
                          log under its own size limit.";
        let for_room = "The last clean-up removed 5 old entries of the activity log to keep the \
                        saved data under its size limit.";
        let snapshots = "The last clean-up removed 6 undo snapshots to keep the saved data under \
                         its size limit; what was changed in their documents can no longer be \
                         undone.";
        let with_entries = "The last clean-up removed 9 undo snapshots with their entries of the \
                            activity log; what was changed in their documents can no longer be \
                            undone.";
        let all = [
            ("undo_snapshots", "size_limit", 6),
            ("undo_snapshots", "age", 2),
            ("undo_snapshots", "activity_size", 7),
            ("activity", "size_limit", 5),
            ("activity", "activity_size", 4),
            ("query_history", "items", 2),
            ("query_history", "age", 2),
            ("activity", "age", 1),
        ];
        let whole = [
            of_old,
            of_queries,
            of_entries,
            for_room,
            snapshots,
            with_entries,
        ];
        assert_eq!(says(&all).unwrap(), whole.join(" "));
        for (family, reason, only) in [
            (
                "query_history",
                "age",
                "The last clean-up removed 1 record older than its retention.",
            ),
            (
                "query_history",
                "items",
                "The last clean-up removed 1 query beyond the number that the history keeps for \
                 each database.",
            ),
            (
                "activity",
                "activity_size",
                "The last clean-up removed 1 old entry of the activity log to keep the log under \
                 its own size limit.",
            ),
            (
                "activity",
                "size_limit",
                "The last clean-up removed 1 old entry of the activity log to keep the saved data \
                 under its size limit.",
            ),
            (
                "undo_snapshots",
                "size_limit",
                "The last clean-up removed 1 undo snapshot to keep the saved data under its size \
                 limit; what was changed in its document can no longer be undone.",
            ),
            (
                "undo_snapshots",
                "age",
                "The last clean-up removed 1 undo snapshot with its entry of the activity log; \
                 what was changed in its document can no longer be undone.",
            ),
        ] {
            assert_eq!(says(&[(family, reason, 1)]).as_deref(), Some(only));
        }
        assert_eq!(says(&[]), None);
    }

    /// What a clean-up leaves out is said after a pass, and beside what else goes at once.
    #[test]
    fn a_clean_up_says_what_it_leaves_out() {
        covers!("LOC-023", "LOC-032", "LOC-044");
        let left = "Nothing of this is deleted by a clean-up, because this version cannot use all \
                    of it as it is stored: Activity log, Undo snapshots.";
        let report = RetentionReport {
            skipped: vec!["undo_snapshots", "activity"],
            ..RetentionReport::default()
        };
        assert_eq!(retention_sentence(&report).as_deref(), Some(left));
        let alone = RetentionReport {
            skipped: vec!["undo_snapshots"],
            ..RetentionReport::default()
        };
        let stay = "Nothing of this is deleted by a clean-up, because this version cannot use all \
                    of it as it is stored: Undo snapshots. The entries of the activity log that \
                    belong to undo snapshots stay with them; the others are deleted only past the \
                    period or the size of the log itself.";
        assert_eq!(retention_sentence(&alone).as_deref(), Some(stay));
        let asked = Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED)
            .with_fact(text!("confirm"), vec![FactItem::from(text!("settings"))])
            .with_fact(text!("leaves_activity"), true)
            .with_fact(text!("leaves_undo_snapshots"), true);
        let says = |error: &Error| Statement::of(error).unwrap().deletes_sentence();
        // Nothing goes, so nothing is said to stay.
        assert_eq!(says(&asked), None);
        let said = says(&asked.with_fact(text!("deletes_known_names"), 2_u64)).unwrap();
        assert!(
            said.contains("2 known names") && said.ends_with(left),
            "{said}"
        );
    }
}
