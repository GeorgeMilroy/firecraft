//! Settings → Data (LOC-040, LOC-041, LOC-042, LOC-045, SEC-065, SEC-092, SEC-124): what
//! FireCraft saved on this device, clearing one kind of it, erasing all of it, and exporting and
//! importing the settings and the connections, never a credential, through the file picker. The
//! connections of an imported file are chosen one by one in [`super::importing`].
//!
//! Every action is an engine command, run as the interface (ARC-034). A command that needs a
//! confirmation is first sent without one: the engine refuses it before anything runs and
//! names the text it wants and the facts of what would be lost, and the dialog is built from
//! that answer. The user never types a family's name; **Erase all data** asks for the word the
//! engine names, `erase` (SEC-124).
//!
//! While the store is not open, the section shows its state, never an empty list.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Context, Id, RichText, Ui};
use firecraft_engine::commands::data::{
    Clear, ClearOutput, ClearParams, DataFamily, EraseAll, EraseOutput, EraseParams, FamilySummary,
    GOOGLE_PERMISSIONS_PAGE, MigrationStopped, Summary, SummaryOutput, SummaryParams,
};
use firecraft_engine::commands::settings::{
    Export, ExportParams, IMPORT_CHOICE_REFUSED, IMPORT_CHOICE_UNKNOWN, Import, ImportOutput,
    ImportParams, ImportSection,
};
use firecraft_engine::settings::{self, SettingChange, Settings};
use firecraft_engine::{
    CONFIRMATION_REQUIRED, Changes, Invocation, Options, RetentionReport, StoreState,
};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error, FactValue};
use firecraft_ports::{FileFilter, FilePicker, PlatformKind, Spawner};

use super::action::Action;
use super::add::Links;
use super::importing::{self, Picks};
use super::kept::{ended, setting_of};
use super::preferences::Preferences;
use super::screens::Screens;
use super::shell::Via;
use super::stored;
use super::view::{self, Load};
use crate::components::chip::{Status, Tone, chip};
use crate::components::choice::checkbox;
use crate::components::feedback::{self, ErrorReport};
use crate::components::overlay::{self, Overlay};
use crate::components::{Button, TextField};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;
use crate::{ident, wire};

/// The colors of Settings → Data (UX-064).
pub const INKS: &[Ink] = &[NAME, DETAIL, DIALOG_TEXT, DIALOG_DATA, DATA_ON_CANVAS];
/// A record family's name.
const NAME: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// What a family holds, how long it is kept, and the sentences of the section.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Surface]);
/// The sentences of a dialog.
pub(super) const DIALOG_TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// Data in a dialog: a setting's values, a web address.
pub(super) const DIALOG_DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised]);

/// A value a task on the spawner hands to the interface: put once, taken once.
struct Mailbox<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Mailbox<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Mailbox<T> {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }

    fn put(&self, value: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }

    fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// What the engine said a confirmation must hold, and what would be lost (SEC-092, SEC-124).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Statement {
    /// The text the engine wants as the confirmation.
    confirm: String,
    /// Google sign-ins that would be deleted without being revoked: a count, or `None` when
    /// the engine could not count them.
    sign_ins: Option<u64>,
    /// Where the user removes FireCraft's access at Google, when there may be a sign-in.
    revoke_at: Option<String>,
    /// The copy kept before a migration is deleted too (LOC-073).
    deletes_copy: bool,
}

impl Statement {
    /// The statement in the engine's refusal of an invocation sent without a confirmation.
    fn of(error: &Error) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let confirm = error.fact(wire!("confirm"))?.as_text()?.to_owned();
        let sign_ins = match error.fact(wire!("google_sign_ins")) {
            Some(FactValue::Unsigned(count)) => Some(count),
            _ if error.fact(wire!("google_sign_ins_unknown")).is_some() => None,
            _ => Some(0),
        };
        let revoke_at = error
            .fact(wire!("revoke_at"))
            .and_then(|value| value.as_text())
            .map(str::to_owned);
        let deletes_copy = error.fact(wire!("deletes_premigration_copy")).is_some();
        Some(Self {
            confirm,
            sign_ins,
            revoke_at,
            deletes_copy,
        })
    }

    /// What the statement says about Google sign-ins, if there may be one.
    fn sign_ins_sentence(&self) -> Option<String> {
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

/// What an action ended in, shown in the section until the next one.
#[derive(Clone, Debug)]
enum Outcome {
    Done(String),
    /// An import applied: what it did, and whether it touched connections, which Home lists
    /// with what each one needs (LOC-041).
    Imported {
        said: String,
        connections: bool,
    },
    /// What failed, as the one place that reports errors made it (ARC-050).
    Failed(ErrorReport),
}

/// Clearing one record family.
#[derive(Default)]
struct ClearFlow {
    overlay: Overlay,
    family: Option<DataFamily>,
    /// The engine's statement of what clearing would remove, or why it cannot be had.
    statement: Option<Load<Statement>>,
    asking: Option<Invocation<ClearOutput>>,
    running: Option<(DataFamily, Invocation<ClearOutput>)>,
}

/// Erasing all data.
#[derive(Default)]
struct EraseFlow {
    overlay: Overlay,
    statement: Option<Load<Statement>>,
    asking: Option<Invocation<EraseOutput>>,
    typed: String,
    running: Option<(Statement, Invocation<EraseOutput>)>,
}

/// A settings file the user chose, read.
#[derive(Clone, Debug)]
struct Chosen {
    name: String,
    /// Its contents, or `None` when they are not UTF-8 text.
    contents: Option<String>,
}

/// Importing a settings file: chosen, previewed, reviewed, applied.
#[derive(Default)]
struct ImportFlow {
    opener: Option<egui::Id>,
    choosing: Option<Mailbox<Result<Option<Chosen>, Error>>>,
    chosen: Option<Chosen>,
    previewing: Option<Invocation<ImportOutput>>,
    review: Option<ImportOutput>,
    /// The section `settings` is chosen (LOC-045: the user chooses the sections).
    settings_section: bool,
    /// The section `connections` is chosen.
    connections_section: bool,
    /// The choice for each connection of the file, and the changes the user confirmed.
    picks: Picks,
    /// The keys of the changes that weaken a protection which the user turned on (SEC-065).
    turned_on: Vec<&'static str>,
    overlay: Overlay,
    applying: Option<Invocation<ImportOutput>>,
}

/// Exporting the settings: where to, then the file.
#[derive(Default)]
struct ExportFlow {
    /// The number of connections the file holds once written, `None` when the user cancelled.
    running: Option<Mailbox<Result<Option<usize>, Error>>>,
}

/// Everything Settings → Data keeps between frames.
#[derive(Default)]
pub(crate) struct Data {
    summary: Option<Load<SummaryOutput>>,
    reading: Option<Invocation<SummaryOutput>>,
    stale: bool,
    clear: ClearFlow,
    erase: EraseFlow,
    import: ImportFlow,
    export: ExportFlow,
    outcome: Option<Outcome>,
    /// After an erasure that deleted Google sign-ins: where to revoke them, until dismissed.
    pub revoke: Option<String>,
}

impl Data {
    /// Takes in what the engine reports for this frame. Returns whether all data was erased,
    /// so that the app shows its first-run state.
    pub(crate) fn follow(
        &mut self,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
    ) -> bool {
        // A connection saved or removed, by an import among others, changes what is saved.
        let connections = &changes.connections;
        if state != previous
            || changes.settings
            || changes.erased
            || changes.retention
            || !changes.cleared.is_empty()
            || !connections.appeared.is_empty()
            || !connections.went.is_empty()
            || connections.reloaded
        {
            self.stale = true;
        }
        if !state.is_open() {
            self.summary = None;
        }
        if let Some(reading) = &mut self.reading
            && let Some(result) = ended(reading)
        {
            self.reading = None;
            self.summary = Some(match result {
                Ok(summary) => Load::Ready(summary),
                // The state, not an error panel, says why while the store is not open.
                Err(error) if error.code() == firecraft_engine::STORE_UNAVAILABLE => {
                    self.stale = true;
                    return self.follow_actions();
                }
                Err(error) => Load::Failed(view::report(
                    &error,
                    &tr!("What is saved on this device could not be read."),
                )),
            });
        }
        self.follow_actions()
    }

    fn follow_actions(&mut self) -> bool {
        let mut erased = false;
        if let Some(asking) = &mut self.clear.asking
            && let Some(result) = ended(asking)
        {
            self.clear.asking = None;
            self.clear.statement = Some(statement(result));
        }
        if let Some((family, running)) = &mut self.clear.running
            && let Some(result) = ended(running)
        {
            let family = *family;
            self.clear.running = None;
            self.outcome = Some(match result {
                Ok(output) => Outcome::Done(tr!(
                    one: "{family}: {count} saved entry removed.",
                    other: "{family}: {count} saved entries removed.",
                    count = output.removed,
                    family = family_name(family),
                )),
                Err(error) => Outcome::Failed(failure(&error)),
            });
        }
        if let Some(asking) = &mut self.erase.asking
            && let Some(result) = ended(asking)
        {
            self.erase.asking = None;
            self.erase.statement = Some(statement(result));
        }
        if let Some((said, running)) = &mut self.erase.running
            && let Some(result) = ended(running)
        {
            let said = said.clone();
            self.erase.running = None;
            match result {
                Ok(_) => {
                    erased = true;
                    self.outcome = None;
                    self.revoke = said.sign_ins_sentence().and(said.revoke_at.clone());
                }
                Err(error) => self.outcome = Some(Outcome::Failed(failure(&error))),
            }
        }
        if let Some(previewing) = &mut self.import.previewing
            && let Some(result) = ended(previewing)
        {
            self.import.previewing = None;
            match result {
                Ok(output) => {
                    self.import.connections_section = !output.connections.is_empty();
                    self.import.picks = Picks::default();
                    self.import.review = Some(output);
                    self.import.turned_on.clear();
                    if let Some(opener) = self.import.opener {
                        self.import.overlay.open_for(Some(opener));
                    }
                }
                Err(error) => {
                    let name = self
                        .import
                        .chosen
                        .take()
                        .map(|chosen| chosen.name)
                        .unwrap_or_default();
                    self.outcome = Some(Outcome::Failed(file_refusal(&error, &name)));
                }
            }
        }
        if let Some(applying) = &mut self.import.applying
            && let Some(result) = ended(applying)
        {
            self.import.applying = None;
            let name = self
                .import
                .chosen
                .take()
                .map(|chosen| chosen.name)
                .unwrap_or_default();
            self.outcome = Some(match result {
                Ok(output) => imported(&output, &name),
                Err(error) => Outcome::Failed(file_refusal(&error, &name)),
            });
        }
        if let Some(export) = &self.export.running
            && let Some(result) = export.take()
        {
            self.export.running = None;
            match result {
                Ok(Some(0)) => {
                    self.outcome = Some(Outcome::Done(tr!("Your settings were exported.")));
                }
                Ok(Some(count)) => {
                    self.outcome = Some(Outcome::Done(tr!(
                        one: "Your settings and {count} connection were exported, without its credential.",
                        other: "Your settings and {count} connections were exported, without their credentials.",
                        count = count,
                    )));
                }
                // The user cancelled the picker: nothing changes, nothing is said.
                Ok(None) => {}
                Err(error) => self.outcome = Some(Outcome::Failed(failure(&error))),
            }
        }
        erased
    }
}

/// What an applied import says: the settings it changed and what it did to each connection.
fn imported(output: &ImportOutput, name: &str) -> Outcome {
    let connections = importing::outcome(output);
    let mut said = if output.changes.is_empty() && connections.is_some() {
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
    Outcome::Imported {
        said,
        connections: connections.is_some(),
    }
}

/// The statement of an invocation sent without its confirmation, or why there is none.
fn statement<T>(result: Result<T, Error>) -> Load<Statement> {
    let what = tr!("What this would remove could not be read.");
    match result {
        Err(error) => Statement::of(&error)
            .map_or_else(|| Load::Failed(view::report(&error, &what)), Load::Ready),
        // The engine runs such a command only with its confirmation; it never ran here.
        Ok(_) => Load::Failed(view::report(
            &Error::new(Category::Internal, CONFIRMATION_REQUIRED),
            &what,
        )),
    }
}

/// What a failed action says.
fn failure(error: &Error) -> ErrorReport {
    view::stated(
        error,
        tr!(
            "This did not work: {problem}, code {code}.",
            problem = view::category_name(error.category()).to_lowercase(),
            code = error.code().as_str()
        ),
    )
}

/// Why a settings file was not imported, said of the file `name`, with where the problem is
/// when the engine says (LOC-045, SEC-061).
fn file_refusal(error: &Error, name: &str) -> ErrorReport {
    view::stated(error, file_refusal_sentence(error, name))
}

/// The sentence of [`file_refusal`].
fn file_refusal_sentence(error: &Error, name: &str) -> String {
    let number = |fact: &str| match error.fact(fact) {
        Some(FactValue::Unsigned(value)) => value.to_string(),
        Some(other) => other.to_string(),
        None => tr!("unknown"),
    };
    let code = error.code();
    if code == settings::FILE_TOO_LARGE {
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
fn connections_refusal(error: &Error, name: &str) -> String {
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
fn family_name(family: DataFamily) -> String {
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
fn family_clears(family: DataFamily) -> String {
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

fn clear_title(family: DataFamily) -> String {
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

pub(crate) fn clear_action(family: DataFamily) -> String {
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
fn retention(retention: &str) -> String {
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

/// Draws Settings → Data.
pub(crate) fn show(ui: &mut Ui, screens: &mut Screens) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let state = screens.store.state().clone();
    let detail = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(DETAIL.color(&palette)));
    };

    if state == StoreState::Absent {
        detail(
            ui,
            match screens.platform {
                PlatformKind::Web => super::capability::session_only_notice(
                    &screens.capabilities,
                    screens.not_canonical,
                )
                .unwrap_or_else(|| {
                    tr!(
                        "FireCraft keeps nothing in this browser: your settings last until \
                             the tab closes."
                    )
                }),
                PlatformKind::Desktop => tr!(
                    "This copy of FireCraft keeps nothing on this device: your settings last \
                     until it closes."
                ),
            },
        );
        return;
    }

    // The same facts as the banner above the workspace; its Try again stays there, once.
    if let Some(notice) = stored::notice(&state) {
        detail(ui, notice.message);
    }
    if state == StoreState::Opening {
        detail(ui, tr!("Your saved data is being opened."));
    }
    if let Some(outcome) = &screens.data.outcome {
        match outcome {
            Outcome::Done(text) => {
                let _ = feedback::banner(ui, Status::Success, text, None);
            }
            Outcome::Imported { said, connections } => {
                let _ = feedback::banner(ui, Status::Success, said, None);
                // Home lists each connection with what it needs (LOC-041).
                if *connections {
                    ui.add_space(space::S);
                    let home = ui
                        .horizontal_wrapped(|ui| Button::new(Action::GoHome.title()).show(ui))
                        .inner;
                    if home.clicked() {
                        screens.asked.push((Action::GoHome, Via::opened_by(&home)));
                    }
                }
            }
            Outcome::Failed(report) => view::banner(ui, Status::Danger, report),
        }
        ui.add_space(space::S);
    }
    if screens.store.unreadable() {
        let _ = view::partial(
            ui,
            &tr!(
                "Your saved settings cannot be read, so the defaults are shown. They stay set \
                 aside until you clear the settings below."
            ),
            None,
        );
    }

    if state.is_open() {
        summary(ui, screens, &palette);
    }

    // Whether the browser keeps what is saved here, with the warning of SEC-077; nothing on
    // desktop, whose host gives no persistent storage.
    if screens.persist.offered() {
        screens.persist.read_again(&screens.spawner);
        ui.add_space(space::M);
        section_heading(ui, &palette, tr!("Keeping data in this browser"));
        for sentence in screens.persist.sentences() {
            detail(ui, sentence);
        }
    }

    ui.add_space(space::M);
    section_heading(ui, &palette, tr!("Export and import"));
    // What the file will hold, said before the picker opens (LOC-040).
    detail(
        ui,
        tr!(
            one: "A settings file holds your settings and your {count} saved connection, and never a credential, so you can bring them to another device, where each connection asks for its credential again. Importing shows what would change before anything does.",
            other: "A settings file holds your settings and your {count} saved connections, and never a credential, so you can bring them to another device, where each connection asks for its credential again. Importing shows what would change before anything does.",
            count = screens.connections.listed().len(),
        ),
    );
    transfer(ui, screens, &state);

    ui.add_space(space::M);
    section_heading(ui, &palette, tr!("Erase all data"));
    detail(
        ui,
        tr!(
            "Removes everything FireCraft saved on this device and the key that protects it, as \
             if FireCraft had never run here."
        ),
    );
    let reason = match &state {
        StoreState::HeldElsewhere => Some(tr!(
            "Another FireCraft is using your saved data; this window changes nothing saved."
        )),
        StoreState::Opening => Some(tr!("Your saved data is being opened.")),
        _ if screens.data.erase.running.is_some() => Some(tr!("Erasing.")),
        _ => None,
    };
    ui.horizontal_wrapped(|ui| {
        let button = Button::danger(tr!("Erase all data"))
            .icon(Icon::Trash)
            .disabled_if(reason)
            .show(ui);
        if button.clicked() {
            screens
                .asked
                .push((Action::EraseAllData, Via::opened_by(&button)));
        }
    });
}

fn section_heading(ui: &mut Ui, palette: &Palette, text: String) {
    ui.label(
        Type::Body
            .wrapped(text)
            .family(fonts::bold())
            .color(NAME.color(palette)),
    );
}

/// What is saved, family by family, with a way to clear each (LOC-042).
fn summary(ui: &mut Ui, screens: &mut Screens, palette: &Palette) {
    let data = &mut screens.data;
    // Read when something changed, and the first time the section is drawn: the store may
    // have opened before the app was built, which changes nothing the section sees.
    if (data.stale || data.summary.is_none()) && data.reading.is_none() {
        data.stale = false;
        data.reading = Some(screens.engine.call::<Summary>(SummaryParams {}));
        if data.summary.is_none() {
            data.summary = Some(Load::Loading);
        }
    }
    let Some(load) = data.summary.clone() else {
        return;
    };
    let writable = screens.store.keeps();
    let _ = view::show(ui, &tr!("Reading what is saved"), &load, |ui, summary| {
        let saved = summary
            .families
            .iter()
            .any(|family| family.records > 0 || family.bytes > 0);
        if !saved && summary.copy.is_none() {
            view::nothing_yet(
                ui,
                Icon::Database,
                &tr!("Nothing is saved yet"),
                &tr!("Settings you change are kept here, and connections once you add one."),
            );
            return;
        }
        for family in &summary.families {
            ui.add_space(space::S);
            ui.push_id(family.family.id().as_str(), |ui| {
                family_row(ui, screens, family, writable, palette);
            });
        }
        kept_apart(ui, screens, summary, writable, palette);
    });
}

/// What the summary says beside the families (LOC-033, LOC-073, SEC-079): below the root of
/// the origin, that clean-up waits for the app at the root; what the last retention pass
/// removed; and the copy kept before a migration, with why it is kept and a way to delete it.
fn kept_apart(
    ui: &mut Ui,
    screens: &mut Screens,
    summary: &SummaryOutput,
    writable: bool,
    palette: &Palette,
) {
    let detail = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(DETAIL.color(palette)));
    };
    if summary.below_root {
        ui.add_space(space::S);
        detail(
            ui,
            tr!(
                "FireCraft is not at the root of this site, so the data that holds values from \
                 your projects is kept for FireCraft at the root, and its clean-up by age waits \
                 for it."
            ),
        );
    }
    if let Some(report) = &summary.retention
        && let Some(sentence) = retention_sentence(report)
    {
        ui.add_space(space::S);
        detail(ui, sentence);
    }
    let Some(copy) = &summary.copy else {
        return;
    };
    ui.add_space(space::S);
    ui.push_id(DataFamily::PremigrationCopy.id().as_str(), |ui| {
        ui.label(
            Type::Body
                .wrapped(family_name(DataFamily::PremigrationCopy))
                .family(fonts::bold())
                .color(NAME.color(palette)),
        );
        let why = if copy.kept_for.is_empty() {
            tr!("Every update has finished; the copy is removed by the next change of saved data.")
        } else {
            let names: Vec<String> = copy
                .kept_for
                .iter()
                .map(|kept| family_name(kept.family))
                .collect();
            tr!(
                "Kept so that an update that has not finished can go back to it: {families}.",
                families = names.join(", ")
            )
        };
        detail(ui, why);
        let reason = if !writable {
            Some(tr!(
                "Your saved data cannot be changed now; the notice above says why."
            ))
        } else if screens.data.clear.running.is_some() {
            Some(tr!("Clearing."))
        } else {
            None
        };
        ui.horizontal_wrapped(|ui| {
            let button = Button::new(clear_action(DataFamily::PremigrationCopy))
                .disabled_if(reason)
                .show(ui);
            if button.clicked() {
                screens.asked.push((
                    Action::ClearData(DataFamily::PremigrationCopy),
                    Via::opened_by(&button),
                ));
            }
        });
    });
}

/// What the last retention pass did, when there is something to say.
fn retention_sentence(report: &RetentionReport) -> Option<String> {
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
    let records: u64 = report
        .removed
        .iter()
        .map(|removed| removed.records)
        .fold(0, u64::saturating_add);
    if records == 0 {
        return None;
    }
    let room = report
        .removed
        .iter()
        .any(|removed| removed.reason == wire!("size_limit"));
    Some(if room {
        tr!(
            one: "The last clean-up removed {count} old record, some of them to keep the saved data under its size limit.",
            other: "The last clean-up removed {count} old records, some of them to keep the saved data under its size limit.",
            count = records,
        )
    } else {
        tr!(
            one: "The last clean-up removed {count} record older than its retention.",
            other: "The last clean-up removed {count} records older than their retention.",
            count = records,
        )
    })
}

fn family_row(
    ui: &mut Ui,
    screens: &mut Screens,
    summary: &FamilySummary,
    writable: bool,
    palette: &Palette,
) {
    let family = summary.family;
    ui.label(
        Type::Body
            .wrapped(family_name(family))
            .family(fonts::bold())
            .color(NAME.color(palette)),
    );
    ui.label(
        Type::Small
            .wrapped(tr!(
                one: "{count} record, {bytes} bytes. {kept}",
                other: "{count} records, {bytes} bytes. {kept}",
                count = summary.records,
                bytes = summary.bytes,
                kept = retention(summary.retention),
            ))
            .color(DETAIL.color(palette)),
    );
    if summary.unreadable > 0 {
        let _ = view::partial(
            ui,
            &tr!(
                one: "{count} record cannot be read and is set aside. Clearing removes it.",
                other: "{count} records cannot be read and are set aside. Clearing removes them.",
                count = summary.unreadable,
            ),
            None,
        );
    }
    if let Some(refusal) = summary.refusal {
        let _ = view::partial(
            ui,
            &tr!(
                "This version does not read this kind of data as it is stored (reason {reason}), \
                 so it is left as it is.",
                reason = refusal
            ),
            None,
        );
    }
    if let Some(stopped) = &summary.stopped {
        let _ = view::partial(ui, &stopped_sentence(stopped), None);
    }
    let reason = if !writable {
        Some(tr!(
            "Your saved data cannot be changed now; the notice above says why."
        ))
    } else if summary.bytes == 0 {
        Some(tr!("Nothing of this kind is saved."))
    } else if screens.data.clear.running.is_some() {
        Some(tr!("Clearing."))
    } else {
        None
    };
    ui.horizontal_wrapped(|ui| {
        let button = Button::new(clear_action(family))
            .disabled_if(reason)
            .show(ui);
        if button.clicked() {
            screens
                .asked
                .push((Action::ClearData(family), Via::opened_by(&button)));
        }
    });
}

/// Why a family is not used while its migration to this version has stopped (LOC-021), in words
/// for each kind of reason; nothing of a record is in it.
fn stopped_sentence(stopped: &MigrationStopped) -> String {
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
fn suggested_name() -> String {
    tr!(context: "file name", "firecraft-settings.json")
}

/// The filter the pickers offer: FireCraft settings files, which are JSON.
fn settings_filter() -> Vec<FileFilter> {
    vec![FileFilter {
        label_key: SETTINGS_FILES.english(),
        extensions: vec![wire!("json")],
    }]
}

/// The label of the pickers' filter, which the host translates ([`filter_label`]).
const SETTINGS_FILES: firecraft_i18n::Key = firecraft_i18n::key!("FireCraft settings files");

/// The words of a picker filter's label key, for the host that shows the picker; the key
/// itself when it is not one of the interface's.
#[must_use]
pub fn filter_label(key: &str) -> String {
    if key == SETTINGS_FILES.english() {
        firecraft_i18n::translate(SETTINGS_FILES)
    } else if key == super::add::KEY_FILES.english() {
        firecraft_i18n::translate(super::add::KEY_FILES)
    } else if key == super::add::CLIENT_FILES.english() {
        firecraft_i18n::translate(super::add::CLIENT_FILES)
    } else {
        key.to_owned()
    }
}

/// Export and Import, through the file picker (LOC-040).
fn transfer(ui: &mut Ui, screens: &mut Screens, state: &StoreState) {
    let busy = screens.data.export.running.is_some()
        || screens.data.import.choosing.is_some()
        || screens.data.import.previewing.is_some()
        || screens.data.import.applying.is_some();
    let no_picker = screens
        .files
        .is_none()
        .then(|| tr!("This platform cannot show a file picker."));
    let export_reason = no_picker.clone().or_else(|| {
        (!state.is_open())
            .then(|| tr!("Your saved settings cannot be read now; the notice above says why."))
    });
    let import_reason = no_picker.or_else(|| {
        (!screens.store.keeps())
            .then(|| tr!("Your saved settings cannot be changed now; the notice above says why."))
    });
    let (export_reason, import_reason) = if busy {
        (
            Some(tr!("Wait for the file being handled.")),
            Some(tr!("Wait for the file being handled.")),
        )
    } else {
        (export_reason, import_reason)
    };
    ui.horizontal_wrapped(|ui| {
        let export = Button::new(tr!("Export settings"))
            .disabled_if(export_reason)
            .show(ui);
        if export.clicked() {
            screens
                .asked
                .push((Action::ExportSettings, Via::opened_by(&export)));
        }
        let import = Button::new(tr!("Import settings"))
            .disabled_if(import_reason)
            .show(ui);
        if import.clicked() {
            screens
                .asked
                .push((Action::ImportSettings, Via::opened_by(&import)));
        }
    });
    // A file chosen and read: the engine previews it before anything is applied.
    if let Some(choosing) = &screens.data.import.choosing
        && let Some(result) = choosing.take()
    {
        screens.data.import.choosing = None;
        match result {
            // A cancel in the picker changes nothing and shows nothing.
            Ok(None) => {}
            Ok(Some(Chosen {
                name,
                contents: None,
            })) => {
                screens.data.outcome = Some(Outcome::Failed(view::said(tr!(
                    "{name} was not imported: it is not text.",
                    name = name
                ))));
            }
            Ok(Some(chosen)) => {
                screens.data.import.settings_section = true;
                // Every connection of the file is listed, none chosen (LOC-045).
                screens.data.import.previewing =
                    Some(screens.engine.call::<Import>(ImportParams {
                        contents: chosen.contents.clone().unwrap_or_default(),
                        sections: vec![ImportSection::Settings, ImportSection::Connections],
                        apply: false,
                        confirmed: Vec::new(),
                        connections: Vec::new(),
                    }));
                screens.data.import.chosen = Some(chosen);
            }
            Err(error) => screens.data.outcome = Some(Outcome::Failed(failure(&error))),
        }
    }
}

/// Spawns `task` on the host's spawner, off the interface thread (ARC-040).
fn spawn(
    spawner: &Arc<dyn Spawner>,
    task: firecraft_ports::BoxFuture<'static, ()>,
) -> Result<(), Error> {
    spawner.spawn(task)
}

/// Asks the engine what erasing all data would remove, and opens the confirmation; `opener`
/// gets the focus back when it closes (LOC-050).
pub(crate) fn ask_erase(screens: &mut Screens, opener: Option<egui::Id>) {
    let erase = &mut screens.data.erase;
    erase.typed.clear();
    erase.statement = Some(Load::Loading);
    erase.asking = Some(screens.engine.call::<EraseAll>(EraseParams {}));
    erase.overlay.open_for(opener);
}

/// Asks the engine what clearing `family` would remove, and opens the confirmation (LOC-002).
pub(crate) fn ask_clear(screens: &mut Screens, family: DataFamily, opener: Option<egui::Id>) {
    let clear = &mut screens.data.clear;
    clear.family = Some(family);
    clear.statement = Some(Load::Loading);
    clear.asking = Some(screens.engine.call::<Clear>(ClearParams { family }));
    clear.overlay.open_for(opener);
}

/// Chooses a settings file to import; its review opens with the focus coming back to `opener`.
pub(crate) fn ask_import(screens: &mut Screens, ctx: &Context, opener: Option<egui::Id>) {
    screens.data.outcome = None;
    screens.data.import.opener = opener;
    start_import(screens, ctx);
}

pub(crate) fn start_export(screens: &mut Screens, ctx: &Context) {
    let Some(picker) = screens.files.clone() else {
        return;
    };
    screens.data.outcome = None;
    let mailbox = Mailbox::new();
    let answer = mailbox.clone();
    let mut export = screens.engine.call::<Export>(ExportParams {});
    let ctx = ctx.clone();
    let name = suggested_name();
    let task = Box::pin(async move {
        let result = write_export(&*picker, name, &mut export).await;
        answer.put(result);
        ctx.request_repaint();
    });
    match spawn(&screens.spawner, task) {
        Ok(()) => screens.data.export.running = Some(mailbox),
        Err(error) => screens.data.outcome = Some(Outcome::Failed(failure(&error))),
    }
}

/// Asks where to save, then writes the engine's settings file there. The number of connections
/// it holds, or `None` when the user cancelled the picker.
async fn write_export(
    picker: &dyn FilePicker,
    name: String,
    export: &mut Invocation<firecraft_engine::commands::settings::ExportOutput>,
) -> Result<Option<usize>, Error> {
    let Some(mut sink) = picker.pick_save(name, settings_filter()).await? else {
        export.cancel();
        return Ok(None);
    };
    let file = export.outcome().await?;
    sink.write(file.contents.into_bytes()).await?;
    sink.finish().await?;
    Ok(Some(file.connections))
}

fn start_import(screens: &mut Screens, ctx: &Context) {
    let Some(picker) = screens.files.clone() else {
        return;
    };
    let mailbox = Mailbox::new();
    let answer = mailbox.clone();
    let ctx = ctx.clone();
    let task = Box::pin(async move {
        let result = read_import(&*picker).await;
        answer.put(result);
        ctx.request_repaint();
    });
    match spawn(&screens.spawner, task) {
        Ok(()) => screens.data.import.choosing = Some(mailbox),
        Err(error) => screens.data.outcome = Some(Outcome::Failed(failure(&error))),
    }
}

/// Asks for a settings file and reads it, a piece at a time, up to one byte more than a
/// settings file may hold, so that the engine refuses a larger one by its size (SEC-061).
/// `None` when the user cancelled.
async fn read_import(picker: &dyn FilePicker) -> Result<Option<Chosen>, Error> {
    let mut chosen = picker.pick_open(settings_filter(), false).await?;
    let Some(mut source) = chosen.pop() else {
        return Ok(None);
    };
    let limit = settings::MAX_FILE_BYTES.saturating_add(1);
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
    let contents = String::from_utf8(bytes).ok();
    Ok(Some(Chosen { name, contents }))
}

/// The dialogs of Settings → Data, drawn every frame whatever the screen shows, so that one
/// that is open stays open.
pub(crate) fn dialogs(ctx: &Context, screens: &mut Screens) {
    clear_dialog(ctx, screens);
    erase_dialog(ctx, screens);
    import_dialog(ctx, screens);
}

/// The statement of a dialog while the engine is asked, or why it could not be had.
fn statement_body<'a>(ui: &mut Ui, load: Option<&'a Load<Statement>>) -> Option<&'a Statement> {
    match load {
        None | Some(Load::Loading) => {
            view::loading(ui, &tr!("Reading what this would remove"));
            None
        }
        Some(Load::Failed(report)) => {
            let _ = feedback::error_panel(ui, report);
            None
        }
        Some(Load::Ready(statement)) => Some(statement),
    }
}

/// A sentence of a dialog.
fn dialog_text(ui: &mut Ui, text: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(Type::Body.wrapped(text).color(DIALOG_TEXT.color(&palette)));
    ui.add_space(space::S);
}

/// The page where the user revokes FireCraft's access at Google, shown as every address the
/// interface shows (CON-100's function): in full, to select and copy, and opened in the system
/// browser where the platform can.
fn revoke_page(ui: &mut Ui, links: &Links, page: &str, ink: Ink) {
    super::add::address(ui, links, page, ink);
}

fn clear_dialog(ctx: &Context, screens: &mut Screens) {
    let links = screens.links();
    let clear = &mut screens.data.clear;
    let Some(family) = clear.family else {
        return;
    };
    let statement = clear.statement.clone();
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("data-clear-dialog")),
        &clear_title(family),
        &mut clear.overlay,
        |ui| {
            if let Some(statement) = statement_body(ui, statement.as_ref()) {
                dialog_text(ui, &family_clears(family));
                dialog_text(ui, &tr!("This cannot be undone."));
                if statement.deletes_copy && family != DataFamily::PremigrationCopy {
                    dialog_text(
                        ui,
                        &tr!(
                            "The copy of your saved data kept before an update is deleted too; an \
                             update that has not finished can then no longer go back to it."
                        ),
                    );
                }
                if let Some(sentence) = statement.sign_ins_sentence() {
                    dialog_text(ui, &sentence);
                    if let Some(page) = &statement.revoke_at {
                        revoke_page(ui, &links, page, DIALOG_DATA);
                    }
                }
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let ready = matches!(statement, Some(Load::Ready(_)));
            let confirm = Button::danger(clear_action(family))
                .icon(Icon::Trash)
                .disabled_if((!ready).then(|| tr!("Wait until it says what is removed.")))
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        return;
    };
    if confirmed && let Some(Load::Ready(statement)) = &clear.statement {
        let options = Options::default().confirmed(statement.confirm.clone());
        let running = screens
            .engine
            .call_with::<Clear>(ClearParams { family }, options);
        clear.running = Some((family, running));
        screens.data.outcome = None;
    }
    if confirmed || cancelled {
        clear.overlay.close(ctx);
        clear.asking = None;
    }
}

fn erase_dialog(ctx: &Context, screens: &mut Screens) {
    let links = screens.links();
    let erase = &mut screens.data.erase;
    let statement = erase.statement.clone();
    // Decided on what was typed up to this frame, before the field takes this frame's keys.
    let reason = match &statement {
        Some(Load::Ready(said)) if erase.typed.trim() == said.confirm => None,
        Some(Load::Ready(said)) => Some(tr!("Type {word} first.", word = said.confirm.as_str())),
        _ => Some(tr!("Wait until it says what is removed.")),
    };
    let typed = &mut erase.typed;
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("data-erase-dialog")),
        &tr!("Erase all data?"),
        &mut erase.overlay,
        |ui| {
            if let Some(statement) = statement_body(ui, statement.as_ref()) {
                dialog_text(
                    ui,
                    &tr!(
                        "This removes from this device your settings, connections and \
                         credentials, the key that protects them, the copy kept while saved data \
                         is updated, and the log files with the notes of earlier crashes. \
                         FireCraft then starts as it did the first time. This cannot be undone."
                    ),
                );
                if let Some(sentence) = statement.sign_ins_sentence() {
                    dialog_text(ui, &sentence);
                    if let Some(page) = &statement.revoke_at {
                        revoke_page(ui, &links, page, DIALOG_DATA);
                    }
                }
                let _ = TextField::new(
                    tr!("Type {word} to confirm", word = statement.confirm.as_str()),
                    typed,
                )
                .show(ui);
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let confirm = Button::danger(tr!("Erase all data"))
                .icon(Icon::Trash)
                .disabled_if(reason)
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        return;
    };
    if confirmed
        && let Some(Load::Ready(statement)) = &erase.statement
        && erase.typed.trim() == statement.confirm
    {
        // What the user typed is what is sent: the engine compares it with its own word.
        let options = Options::default().confirmed(erase.typed.trim());
        let running = screens
            .engine
            .call_with::<EraseAll>(EraseParams {}, options);
        erase.running = Some((statement.clone(), running));
        screens.data.outcome = None;
    }
    if confirmed || cancelled {
        erase.overlay.close(ctx);
        erase.asking = None;
        erase.typed.clear();
    }
}

/// One change of an import, in words: the setting and its value before and after.
fn change_words(change: &SettingChange) -> (String, String, String) {
    let Some(setting) = setting_of(change.key) else {
        return (
            change.key.to_owned(),
            change.from.to_string(),
            change.to.to_string(),
        );
    };
    let words = |value| {
        let mut engine = Settings::default();
        if engine.set(change.key, value).is_ok() {
            setting.value_text(&Preferences::from_settings(&engine))
        } else {
            change.to.to_string()
        }
    };
    (setting.label(), words(&change.from), words(&change.to))
}

fn import_dialog(ctx: &Context, screens: &mut Screens) {
    let import = &mut screens.data.import;
    let Some(review) = import.review.clone() else {
        return;
    };
    let name = import
        .chosen
        .as_ref()
        .map(|chosen| chosen.name.clone())
        .unwrap_or_default();
    // Decided on the choices up to this frame, before the dialog takes this frame's clicks.
    let picked = import.connections_section.then_some(&import.picks);
    let reason = import_blocked(&review, &import.turned_on, import.settings_section, picked);
    let count = import_changes(&review, import.settings_section, picked);
    let said = reason.clone().filter(|_| !review.connections.is_empty());
    let turned_on = &mut import.turned_on;
    let settings_section = &mut import.settings_section;
    let connections_section = &mut import.connections_section;
    let picks = &mut import.picks;
    let answer = overlay::decision(
        ctx,
        Id::unique(ident!("data-import-dialog")),
        &importing::title(&review, &name),
        &mut import.overlay,
        |ui| {
            import_body(ui, &review, settings_section, turned_on);
            importing::section(ui, &review, picks, connections_section);
            // With connections to choose, why Import waits is said in words above it, not only
            // when it is hovered or focused.
            if let Some(why) = said.as_deref() {
                ui.add_space(space::S);
                let palette = *Palette::of(ui.visuals().dark_mode);
                ui.label(Type::Small.wrapped(why).color(DIALOG_DATA.color(&palette)));
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let confirm = Button::primary(tr!(
                one: "Import {count} change",
                other: "Import {count} changes",
                count = count,
            ))
            .disabled_if(reason)
            .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        if !import.overlay.is_open() {
            // Closed by Escape or the backdrop: nothing is applied.
            import.review = None;
            import.chosen = None;
        }
        return;
    };
    if confirmed && let Some(chosen) = &import.chosen {
        let mut sections = Vec::new();
        if import.settings_section {
            sections.push(ImportSection::Settings);
        }
        let with_connections = import.connections_section && !review.connections.is_empty();
        if with_connections {
            sections.push(ImportSection::Connections);
        }
        let mut confirmed: Vec<String> = import
            .turned_on
            .iter()
            .map(|key| (*key).to_owned())
            .collect();
        let mut connections = Vec::new();
        if with_connections {
            confirmed.extend(import.picks.confirmed(&review));
            connections = import.picks.choices(&review);
        }
        import.applying = Some(screens.engine.call::<Import>(ImportParams {
            contents: chosen.contents.clone().unwrap_or_default(),
            sections,
            apply: true,
            confirmed,
            connections,
        }));
    }
    if confirmed || cancelled {
        import.overlay.close(ctx);
        import.review = None;
        if cancelled {
            import.chosen = None;
        }
    }
}

/// How many changes an import makes: the settings it changes, when that section is chosen,
/// and the connections it adds, copies or replaces, when `picks` is given for a chosen
/// connections section.
fn import_changes(review: &ImportOutput, settings_section: bool, picks: Option<&Picks>) -> usize {
    let settings = if settings_section {
        review.changes.len()
    } else {
        0
    };
    settings.saturating_add(picks.map_or(0, |picks| picks.changes(review)))
}

/// Why an import cannot be applied yet: no section chosen, a listed connection with no choice
/// (LOC-045), or a change that weakens a protection or a change of a replaced connection that
/// the user has not confirmed, one by one (SEC-065). `picks` is given when the connections
/// section is chosen.
fn import_blocked(
    review: &ImportOutput,
    turned_on: &[&'static str],
    settings_section: bool,
    picks: Option<&Picks>,
) -> Option<String> {
    let picks = picks.filter(|_| !review.connections.is_empty());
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
    if !settings_section && picks.is_none() {
        Some(if review.connections.is_empty() {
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
    } else if import_changes(review, settings_section, picks) == 0 {
        // Settings this version does not know are left out, so they change nothing either.
        Some(if picks.is_none() {
            tr!("The file changes no setting.")
        } else {
            tr!("The import changes nothing you chose.")
        })
    } else {
        None
    }
}

/// What an import would change, item by item (LOC-045, SEC-065).
fn import_body(
    ui: &mut Ui,
    review: &ImportOutput,
    settings_section: &mut bool,
    turned_on: &mut Vec<&'static str>,
) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    dialog_text(
        ui,
        &tr!("Nothing changes until you import. Imported settings replace the ones you have."),
    );
    let _ = checkbox(ui, settings_section, &tr!("Settings"), false, None);
    ui.add_space(space::S);
    if review.changes.is_empty() {
        dialog_text(ui, &tr!("The file changes no setting."));
    }
    for change in &review.changes {
        let (label, from, to) = change_words(change);
        ui.push_id(change.key, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    Type::Body
                        .wrapped(tr!(
                            "{setting}: {from} to {to}",
                            setting = label.as_str(),
                            from = from.as_str(),
                            to = to.as_str()
                        ))
                        .color(DIALOG_TEXT.color(&palette)),
                );
                if change.weakens {
                    let _ = chip(
                        ui,
                        &tr!("Less safe"),
                        Some(Icon::TriangleAlert),
                        Tone::Status(Status::Warning),
                    );
                }
            });
            if change.weakens {
                let mut on = turned_on.contains(&change.key);
                let _ = checkbox(
                    ui,
                    &mut on,
                    &tr!("Apply this change to {setting}", setting = label.as_str()),
                    false,
                    None,
                );
                turned_on.retain(|key| *key != change.key);
                if on {
                    turned_on.push(change.key);
                }
            }
        });
    }
    if review.unknown_settings > 0 {
        dialog_text(
            ui,
            &tr!(
                one: "{count} setting in the file is one this version does not know; it is left out.",
                other: "{count} settings in the file are ones this version does not know; they are left out.",
                count = review.unknown_settings,
            ),
        );
    }
    if !review.skipped_sections.is_empty() {
        dialog_text(
            ui,
            &tr!(
                "These sections of the file are skipped, because this version does not import \
                 them:"
            ),
        );
        ui.label(
            RichText::new(review.skipped_sections.join(", "))
                .text_style(Type::Mono.style())
                .color(DIALOG_DATA.color(&palette)),
        );
        ui.add_space(space::S);
    }
    if review.unknown_sections > 0 {
        dialog_text(
            ui,
            &tr!(
                one: "{count} other part of the file is not FireCraft's and is skipped.",
                other: "{count} other parts of the file are not FireCraft's and are skipped.",
                count = review.unknown_sections,
            ),
        );
    }
}

/// The notice after an erasure that deleted Google sign-ins without revoking them (SEC-092):
/// where to revoke them, as text to copy. Returns whether the user dismissed it.
pub(crate) fn revoke_notice(ui: &mut Ui, links: &Links, page: &str) -> bool {
    let _ = feedback::banner(
        ui,
        Status::Warning,
        &tr!(
            "All data was erased. Google sign-ins were deleted from this device but not revoked \
             at Google: remove FireCraft's access on your Google Account's page {page}.",
            page = page
        ),
        None,
    );
    revoke_page(ui, links, page, DATA_ON_CANVAS);
    let dismissed = ui
        .horizontal_wrapped(|ui| Button::quiet(tr!("Dismiss")).show(ui).clicked())
        .inner;
    ui.add_space(space::S);
    dismissed
}

/// The address of the notice above the workspace.
const DATA_ON_CANVAS: Ink = Ink::text(Token::Text, &[Token::Canvas]);

/// The page of the Google Account where access is revoked, for tests and the CLI to compare.
#[must_use]
pub fn google_permissions_page() -> &'static str {
    GOOGLE_PERMISSIONS_PAGE.as_str()
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "a failed unwrap or assertion is how a test reports"
    )]

    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use firecraft_engine::commands::settings::ImportOutput;
    use firecraft_engine::settings::{SettingChange, Settings};

    use super::{import_blocked, import_body};
    use crate::app::kept::key_of;
    use crate::app::settings::Setting;

    /// A review of an import that turns finding emulators at start off, marked as a change
    /// that weakens a protection. No setting of this version weakens one, so the engine never
    /// marks one: the review is made here, as a later version's engine would answer.
    fn weakening_review() -> (ImportOutput, &'static str) {
        let key = key_of(Setting::FindEmulators).unwrap();
        let mut after = Settings::default();
        after.find_emulators_at_start = false;
        let review = ImportOutput {
            applied: false,
            changes: vec![SettingChange {
                key,
                from: Settings::default().get(key).unwrap(),
                to: after.get(key).unwrap(),
                weakens: true,
            }],
            settings_in_file: true,
            unknown_settings: 0,
            skipped_sections: Vec::new(),
            unknown_sections: 0,
            connections: Vec::new(),
            added: 0,
            copied: 0,
            replaced: 0,
            left_out: 0,
        };
        (review, key)
    }

    #[test]
    fn a_change_that_weakens_a_protection_is_marked_and_off_until_turned_on() {
        firecraft_testkit::covers!("SEC-065");
        let (review, key) = weakening_review();
        // Off: the import cannot be applied, and says why.
        assert!(import_blocked(&review, &[], true, None).is_some());
        assert!(import_blocked(&review, &[key], true, None).is_none());
        // No section chosen: nothing to import.
        assert!(import_blocked(&review, &[key], false, None).is_some());

        let mut harness = Harness::new_ui_state(
            move |ui, (section, turned_on): &mut (bool, Vec<&'static str>)| {
                crate::install(ui.ctx());
                import_body(ui, &review, section, turned_on);
            },
            (true, Vec::new()),
        );
        harness.run();
        assert!(
            harness.query_by_label("Less safe").is_some(),
            "the change is marked"
        );
        let label = "Apply this change to Find emulators at start";
        let checkbox = harness.get_by_role_and_label(Role::CheckBox, label);
        assert_eq!(
            checkbox.accesskit_node().toggled(),
            Some(egui::accesskit::Toggled::False),
            "off until the user turns it on"
        );
        checkbox.click();
        harness.run();
        assert_eq!(harness.state().1, vec![key]);
    }
}
