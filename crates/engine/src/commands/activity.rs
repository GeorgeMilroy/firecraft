//! The activity log (spec 011, section 9): `activity.list`, `.get`, `.look_up`, `.export`,
//! `.clear` and `.undo` (JOB-120 to JOB-140, FS-302). The entries are written by
//! [`crate::firestore::writes`], undone by [`crate::firestore::undo`] and looked up by
//! [`crate::firestore::look_up`].
//!
//! An entry is named by the sequence number the store gave it, which is never given again
//! (LOC-072), and the listing gives the newest first by that number.
//!
//! The names, paths, parameters and before-images are the user's and the project's data: they are
//! in the results only, never in an error, a fact or a `Debug` form (SEC-091).

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;

use firecraft_i18n::key;
use firecraft_model::firestore::{DatabaseName, Document, Timestamp};
use firecraft_model::json::{self, Limits, Style};
use firecraft_model::typed_json::write_document;
use firecraft_model::{
    Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, StaticText, Undo as UndoKind,
    UtcTime, error_code, text,
};
use firecraft_ports::BoxFuture;
use firecraft_store::activity::{self, ActivityEntry, Outcome, UndoSnapshots};
use firecraft_store::records::Environment;
use firecraft_store::{Found, RecordKey, Store};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::connections::open;
use super::data;
use super::firestore::typed;
use super::saved_queries::{limit_of, page_of, search_of};
use crate::command::{Command, Confirmation, Context};
use crate::connections::emulators::AddressView;
use crate::connections::texts::kept;
use crate::connections::view::{Tag, parse_id};
use crate::firestore::look_up::{self, Open, tells};
use crate::firestore::undo::{
    self, Back, Shown, UNDO, Undoable, Undone, connection_gone, entry_of, prepare,
};
use crate::firestore::writes::{
    FIELD_COUNT, FIELD_PATHS, State, WriteOutput, check_once, list_json, named_database,
    reach_to_write, text_json,
};
use crate::firestore::{document_path, masks, reach};
use crate::safety::NamedResource;
use crate::spec::{CommandMeta, StoreNeed};

/// What the ID of every command that deletes documents begins with.
const DELETES: &str = "firestore.documents.delete";

/// The code of a time given for a listing that is not one.
pub const TIME_INVALID: ErrorCode = error_code!("activity.time_invalid");

const fn meta(
    id: StaticText,
    title: firecraft_i18n::Key,
    summary: firecraft_i18n::Key,
) -> CommandMeta {
    CommandMeta {
        id,
        title,
        summary,
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: UndoKind::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    }
}

// ----- activity.list ---------------------------------------------------------------------------

/// How a change ended (JOB-120).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeName {
    /// Every item was changed.
    Succeeded,
    /// It failed.
    Failed,
    /// It was cancelled before it was sent.
    Cancelled,
    /// Whether it was made is not known.
    Unknown,
}

impl OutcomeName {
    /// Of an entry; one that was never completed is of an unknown outcome (JOB-120).
    const fn of(entry: &ActivityEntry) -> Self {
        match &entry.outcome {
            Some(Outcome::Succeeded) => Self::Succeeded,
            Some(Outcome::Failed { .. }) => Self::Failed,
            Some(Outcome::Cancelled) => Self::Cancelled,
            Some(Outcome::Unknown) | None => Self::Unknown,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }
}

/// `activity.list`: the changes made, the newest first, a page at a time.
#[derive(Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// Only those of this connection.
    #[serde(default)]
    pub connection: Option<String>,
    /// Only those of this service, the first part of the command's ID, such as `firestore`. An undo
    /// is of the service it changed.
    #[serde(default)]
    pub service: Option<String>,
    /// Only those that ended so.
    #[serde(default)]
    pub outcome: Option<OutcomeName>,
    /// Only those made at this time or later, as `2026-12-19T10:15:30Z`.
    #[serde(default)]
    pub since: Option<String>,
    /// Only those made before this time.
    #[serde(default)]
    pub until: Option<String>,
    /// Only those with a target whose path holds this text, in any case; at most 256 characters.
    #[serde(default)]
    pub search: Option<String>,
    /// How many to list, from 1 to 200; 50 when not given.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Only the entries older than this one: the previous result's `next`.
    #[serde(default)]
    pub before: Option<u64>,
}

impl fmt::Debug for ListParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListParams")
            .field("outcome", &self.outcome)
            .field("limit", &self.limit)
            .field("before", &self.before)
            .finish_non_exhaustive()
    }
}

/// How many targets the listing gives of each entry; `activity.get` gives those the entry holds.
pub const LISTED_TARGETS: usize = 3;

/// One change.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EntryView {
    /// The entry's number, which `activity.undo` takes.
    pub entry: u64,
    /// When it was made.
    pub time: String,
    /// The connection's ID.
    pub connection: String,
    /// The connection is still saved.
    pub connection_saved: bool,
    /// The connection's name then.
    pub connection_name: String,
    /// The connection's environment then.
    pub environment: Tag,
    /// The project's ID.
    pub project: String,
    /// The emulator that it was sent to; `None` for the real project, and where the entry does not
    /// say it.
    pub emulator: Option<AddressView>,
    /// The database ID.
    pub database: Option<String>,
    /// Who made it; `None` where that was not known.
    pub principal: Option<String>,
    /// The command.
    pub command: String,
    /// `write` or `destructive`.
    pub effect: &'static str,
    /// The first of its targets.
    pub targets: Vec<String>,
    /// How many targets it had in all.
    pub target_count: u64,
    /// How it ended.
    pub outcome: OutcomeName,
    /// The code of the error of one that failed.
    pub code: Option<String>,
    /// How many items it changed, failed and skipped, once it ended.
    pub counts: Option<CountsView>,
    /// It can be undone (JOB-131).
    pub undoable: bool,
    /// Why it cannot be undone: `not_captured`, `expired`, `deleted`, `already_undone`,
    /// `below_root`, `rule_unknown`, or `not_applied` for one that changed nothing.
    pub not_undoable: Option<&'static str>,
    /// What became of it is open, and `activity.look_up` can tell it by what the entry holds.
    pub can_look_up: bool,
    /// The entry this one undid.
    pub undoes: Option<u64>,
}

/// The counts of an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CountsView {
    /// Items changed.
    pub changed: u64,
    /// Items that failed.
    pub failed: u64,
    /// Items skipped.
    pub skipped: u64,
}

impl fmt::Debug for EntryView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntryView")
            .field("entry", &self.entry)
            .field("effect", &self.effect)
            .field("outcome", &self.outcome)
            .field("undoable", &self.undoable)
            .finish_non_exhaustive()
    }
}

fn effect_name(entry: &ActivityEntry) -> &'static str {
    match entry.effect {
        activity::Effect::Write => Effect::Write.as_str(),
        activity::Effect::Destructive => Effect::Destructive.as_str(),
    }
}

fn entry_view(
    connection_saved: bool,
    number: u64,
    entry: &ActivityEntry,
    undone: &BTreeSet<u64>,
    below_root: bool,
    targets: usize,
) -> EntryView {
    let not_undoable = match undo::undoable(number, entry, undone, below_root) {
        Undoable::Yes => None,
        Undoable::No(reason) => Some(reason.as_str()),
    };
    EntryView {
        entry: number,
        time: UtcTime::from_millis_since_epoch(entry.time).to_string(),
        connection: entry.connection_id.as_str().to_owned(),
        connection_saved,
        // An entry of an earlier version has the name as it was then (SEC-128).
        connection_name: kept(&entry.connection_name),
        environment: entry.environment.into(),
        project: entry.project_id.clone(),
        emulator: entry.emulator.as_ref().and_then(AddressView::of_stored),
        database: entry.database_id.clone(),
        principal: entry.principal.as_deref().map(kept),
        command: entry.command.clone(),
        effect: effect_name(entry),
        targets: entry.targets.iter().take(targets).cloned().collect(),
        target_count: entry.target_count,
        outcome: OutcomeName::of(entry),
        code: match &entry.outcome {
            Some(Outcome::Failed { code, .. }) => Some(code.clone()),
            _ => None,
        },
        counts: entry.counts.map(|counts| CountsView {
            changed: counts.changed,
            failed: counts.failed,
            skipped: counts.skipped,
        }),
        undoable: not_undoable.is_none(),
        not_undoable,
        can_look_up: tells(number, entry, undone),
        undoes: entry.undoes,
    }
}

/// What `activity.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListOutput {
    /// This page of the changes, the newest first.
    pub entries: Vec<EntryView>,
    /// How many match in all, once the log was read to its end (`read_to_end`). Before that it is
    /// told only while nothing narrows the listing down, and then as the most there can be: each
    /// entry that turns out not to be readable is one less.
    pub total: Option<usize>,
    /// Give it back as `before` for the next page; none at the end.
    pub next: Option<u64>,
    /// How many entries cannot be read (LOC-015): of the whole log once it was read to its end, and
    /// before that the least there are.
    pub unreadable: u64,
    /// The log was read to its end for this page, so that `total` and `unreadable` are what they
    /// are and not only a limit.
    pub read_to_end: bool,
}

/// `activity.list` (JOB-121, JOB-131).
#[derive(Clone, Copy, Debug, Default)]
pub struct List;

fn time_of(given: Option<&String>) -> Result<Option<i64>, Error> {
    given
        .map(|text| {
            firecraft_model::firestore::Timestamp::parse_rfc3339(text)
                .map(|time| time.micros().div_euclid(1_000))
                .map_err(|_| Error::new(Category::InvalidInput, TIME_INVALID))
        })
        .transpose()
}

/// The service an entry changed: that of its command, and of an undo the one service there is.
fn service_of(entry: &ActivityEntry) -> &str {
    if entry.command == UNDO.as_str() {
        return "firestore";
    }
    entry.command.split('.').next().unwrap_or_default()
}

impl Command for List {
    type Params = ListParams;
    type Output = ListOutput;

    const META: CommandMeta = meta(
        text!("activity.list"),
        key!("List the activity log"),
        key!("Lists the changes made to remote data, the newest first."),
    );

    fn run<'a>(
        &'a self,
        params: ListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListOutput, Error>> {
        Box::pin(async move {
            let limit = limit_of(params.limit)?;
            let search = search_of(params.search.as_deref())?;
            let connection = params.connection.as_deref().map(parse_id).transpose()?;
            let since = time_of(params.since.as_ref())?;
            let until = time_of(params.until.as_ref())?;
            let below_root = context.local().below_root();
            let mut slot = open(&context).await?;
            let (store, _, book) = slot.connections()?;
            let is_wanted = |entry: &ActivityEntry| {
                connection
                    .as_ref()
                    .is_none_or(|id| entry.connection_id == *id)
                    && params
                        .service
                        .as_deref()
                        .is_none_or(|service| service_of(entry) == service)
                    && params
                        .outcome
                        .is_none_or(|outcome| OutcomeName::of(entry) == outcome)
                    && since.is_none_or(|since| entry.time >= since)
                    && until.is_none_or(|until| entry.time < until)
                    && search.as_deref().is_none_or(|search| {
                        entry
                            .targets
                            .iter()
                            .any(|target| target.to_lowercase().contains(search))
                    })
            };
            let everything = connection.is_none()
                && params.service.is_none()
                && params.outcome.is_none()
                && since.is_none()
                && until.is_none()
                && search.is_none();
            // The newest entries are read first, and no more of them than the page needs.
            let mut back = Back::new(store).await?;
            let all = back.left();
            let mut matching = 0_usize;
            let mut views = Vec::new();
            while views.len() <= limit {
                let entries = back.next().await?;
                if entries.is_empty() {
                    break;
                }
                for (number, entry) in entries.iter().filter(|(_, entry)| is_wanted(entry)) {
                    matching = matching.saturating_add(1);
                    if params.before.is_none_or(|before| *number < before) && views.len() <= limit {
                        let view = entry_view(
                            book.get(&entry.connection_id).is_some(),
                            *number,
                            entry,
                            &back.undone,
                            below_root,
                            LISTED_TARGETS,
                        );
                        views.push(view);
                    }
                }
            }
            let unreadable = usize::try_from(back.unreadable).unwrap_or(usize::MAX);
            let read_to_end = back.left() == 0;
            let total = if read_to_end {
                Some(matching)
            } else {
                everything.then(|| all.saturating_sub(unreadable))
            };
            let (page, more) = page_of(views.into_iter(), limit);
            Ok(ListOutput {
                next: page.last().filter(|_| more).map(|last| last.entry),
                entries: page,
                total,
                unreadable: back.unreadable,
                read_to_end,
            })
        })
    }
}

// ----- activity.get ----------------------------------------------------------------------------

/// `activity.get`: one entry in full.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {
    /// The entry's number.
    pub entry: u64,
}

/// What `activity.get` returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The change, with every target the entry holds (at most 1,000).
    pub change: EntryView,
    /// Its parameters as JSON text, cut at 4 KiB, with the values written only where undo was
    /// captured.
    pub parameters: String,
    /// The state of each document before the change, where it is kept.
    pub before: Vec<BeforeView>,
    /// What the change left of each document, or was to leave, where the entry tells it for
    /// certain; a document it does not tell of is not listed.
    pub after: Vec<AfterView>,
}

/// What a change left of a document.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AfterView {
    /// The document's path.
    pub path: String,
    /// The document in Typed JSON, as its text, without its times; `None` when there is none.
    pub document: Option<String>,
}

/// A before-image.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BeforeView {
    /// The document's path.
    pub path: String,
    /// The document in Typed JSON, as its text; `None` when there was none.
    pub document: Option<String>,
}

impl fmt::Debug for GetOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GetOutput")
            .field("change", &self.change)
            .field("before", &self.before.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for AfterView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AfterView")
            .field("exists", &self.document.is_some())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for BeforeView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BeforeView")
            .field("existed", &self.document.is_some())
            .finish_non_exhaustive()
    }
}

/// The before-images `entry` still has. Below the root of the origin none is read (SEC-079).
async fn before_images(
    store: &Store,
    number: u64,
    entry: &ActivityEntry,
    below_root: bool,
) -> Result<Vec<BeforeView>, Error> {
    let mut images = Vec::new();
    if below_root || !entry.keeps_snapshots() {
        return Ok(images);
    }
    for snapshot in &entry.snapshots {
        let key = RecordKey::Sequence(*snapshot);
        if let Found::Present(kept) = store.get::<UndoSnapshots>(&key).await?
            && kept.entry == number
        {
            images.push(BeforeView {
                path: kept.path,
                document: kept.before,
            });
        }
    }
    Ok(images)
}

/// What the change of `entry` left of each document, where the entry tells it for certain.
async fn after_images(
    store: &Store,
    number: u64,
    entry: &ActivityEntry,
    below_root: bool,
) -> Vec<AfterView> {
    // A deletion says what it left by itself, also when no hashes were kept.
    if entry.command.starts_with(DELETES) {
        let gone = |path: &String| AfterView {
            path: path.clone(),
            document: None,
        };
        return entry.targets.iter().map(gone).collect();
    }
    let database = entry.database_id.as_deref();
    let Some(this) = database.and_then(|id| DatabaseName::new(&entry.project_id, id)) else {
        return Vec::new();
    };
    // Snapshots that are not the entry's tell nothing of it (JOB-139).
    let Ok(recorded) = undo::recorded(store, number, entry, &this, below_root).await else {
        return Vec::new();
    };
    let left = look_up::left(entry, &recorded, &this);
    recorded
        .into_iter()
        .zip(left)
        .filter_map(|(one, left)| {
            Some(AfterView {
                path: one.path.format(),
                document: left?.map(|fields| {
                    let document = Document {
                        path: one.path,
                        fields,
                        create_time: None,
                        update_time: None,
                    };
                    write_document(&document, &this, Style::Compact)
                }),
            })
        })
        .collect()
}

/// `activity.get` (JOB-121).
#[derive(Clone, Copy, Debug, Default)]
pub struct Get;

impl Command for Get {
    type Params = GetParams;
    type Output = GetOutput;

    const META: CommandMeta = meta(
        text!("activity.get"),
        key!("Show an entry of the activity log"),
        key!("Shows one change in full, with what was there before."),
    );

    fn run<'a>(
        &'a self,
        params: GetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GetOutput, Error>> {
        Box::pin(async move {
            let below_root = context.local().below_root();
            let mut slot = open(&context).await?;
            let entry = entry_of(slot.store()?, params.entry).await?;
            let (store, _, book) = slot.connections()?;
            let saved = book.get(&entry.connection_id).is_some();
            let undone = Back::undone_after(store, params.entry).await?;
            Ok(GetOutput {
                change: entry_view(saved, params.entry, &entry, &undone, below_root, usize::MAX),
                before: before_images(store, params.entry, &entry, below_root).await?,
                after: after_images(store, params.entry, &entry, below_root).await,
                parameters: entry.parameters,
            })
        })
    }
}

// ----- activity.look_up ------------------------------------------------------------------------

/// `activity.look_up`: what became of a change whose outcome is not known.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LookUpParams {
    /// The connection the entry names: it is looked up through no other (JOB-140).
    pub connection: String,
    /// The database the entry names.
    pub database: String,
    /// The entry's number.
    pub entry: u64,
}

impl fmt::Debug for LookUpParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LookUpParams")
            .field("entry", &self.entry)
            .finish_non_exhaustive()
    }
}

/// What `activity.look_up` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LookUpOutput {
    /// The change as the log holds it now; none when its entry was removed meanwhile.
    pub change: Option<EntryView>,
    /// Its documents as they are now, each read once; none when the entry cannot tell anything, or
    /// its outcome is known: nothing is read then.
    pub documents: Vec<LookedUpView>,
    /// When those that are not there were not, by the server's time: every version written until
    /// then is gone. None when all are there, or it did not say.
    pub gone_at: Option<String>,
    /// Whether the change was made: by the documents as they were just read, or by the log where
    /// nothing was read or it knows for good. None where neither tells, whatever outcome the entry
    /// was given earlier.
    pub made: Option<bool>,
    /// The entry was given its outcome by this look-up.
    pub settled: bool,
    /// Why the log does not say what the documents seem to: `undone` when an undo of the change was
    /// made or may have been, `written_since` when a later entry of the log wrote the same fields or
    /// may have, `later_unreadable` when a later entry cannot be read, `not_stored` when the outcome
    /// could not be written into the log, `entry_gone` when the entry was removed meanwhile.
    pub open: Option<&'static str>,
    /// The code of the error of an outcome that could not be written.
    pub code: Option<String>,
}

/// A document of a change as it is now.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LookedUpView {
    /// The document's path.
    pub path: String,
    /// How it stands to the change: `as_left` for the state the change was to leave, in the fields
    /// it wrote, `as_before` for the one before it, `changed` for neither, and `not_told` when it
    /// is not as the change was to leave it and its earlier version is not kept.
    pub state: &'static str,
    /// The document in Typed JSON; `None` when there is none.
    pub now: Option<Value>,
}

impl fmt::Debug for LookedUpView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LookedUpView")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// `activity.look_up` (JOB-132, JOB-260, FS-302).
#[derive(Clone, Copy, Debug, Default)]
pub struct LookUp;

impl Command for LookUp {
    type Params = LookUpParams;
    type Output = LookUpOutput;

    const META: CommandMeta = CommandMeta {
        effect: Effect::Read,
        scope: Scope::Resource,
        ..meta(
            text!("activity.look_up"),
            key!("Find out what became of a change"),
            key!("Reads the documents of a change without an answer, and logs what became of it."),
        )
    };

    fn connection(params: &LookUpParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn unknown_connection(_refusal: Error) -> Error {
        connection_gone()
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a LookUpParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(look_up::confirmation(context, params.entry))
    }

    fn run<'a>(
        &'a self,
        params: LookUpParams,
        context: Context,
    ) -> BoxFuture<'a, Result<LookUpOutput, Error>> {
        Box::pin(async move {
            let reach = reach(&context, &params.connection).await?;
            let database = reach.database(Some(&params.database))?;
            let found = look_up::look_up(&context, &reach, &database, params.entry).await?;
            let below_root = context.local().below_root();
            // The connection it was looked up through is a saved one.
            let change = found.entry.as_ref().map(|(entry, undone)| {
                entry_view(true, params.entry, entry, undone, below_root, usize::MAX)
            });
            Ok(LookUpOutput {
                change,
                gone_at: found.gone_at.map(Timestamp::format_rfc3339),
                documents: found
                    .documents
                    .into_iter()
                    .map(|one| LookedUpView {
                        path: one.path.format(),
                        state: one.state.map_or("not_told", State::name),
                        now: one.now.map(|now| typed(&now, database.name())),
                    })
                    .collect(),
                made: found.made,
                settled: found.settled,
                open: found.open.map(|open| open.name().as_str()),
                code: match found.open {
                    Some(Open::NotStored(code)) => Some(code.as_str().to_owned()),
                    _ => None,
                },
            })
        })
    }
}

// ----- activity.export -------------------------------------------------------------------------

/// `activity.export`: the log as the text of a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {
    /// With the values that were written, where the entries hold them.
    #[serde(default)]
    pub values: bool,
    /// With the documents as they were before each change, where they are kept.
    #[serde(default)]
    pub before_images: bool,
}

/// What `activity.export` returns.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ExportOutput {
    /// The file's contents: JSON Lines in UTF-8, a header and one line for each entry, the oldest
    /// first. The caller writes it where the user chose.
    pub contents: String,
    /// How many entries it holds.
    pub entries: usize,
    /// How many entries cannot be read, and so are not in it (LOC-015).
    pub unreadable: u64,
}

impl fmt::Debug for ExportOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportOutput")
            .field("entries", &self.entries)
            .finish_non_exhaustive()
    }
}

fn number(value: u64) -> json::Value {
    json::Value::Number(json::Number::from_u64(value))
}

fn optional(text: Option<&str>) -> json::Value {
    text.map_or(json::Value::Null, text_json)
}

/// The members of an entry's parameters that hold values written (JOB-120).
const VALUES: [&str; 2] = ["fields", "values"];

/// The parameters of an entry without the values written: their field names in their place. Text
/// that was cut can no longer be read as JSON, and is left out, since a value may be in it.
fn without_values(command: &str, parameters: &str) -> json::Value {
    let limits = Limits {
        max_bytes: usize::MAX,
        max_depth: usize::MAX,
    };
    let Ok(json::Value::Object(members)) = json::read(parameters.as_bytes(), limits) else {
        return json::Value::Null;
    };
    let many = command == "firestore.documents.update_many";
    let mut kept = Vec::with_capacity(members.len());
    for (name, value) in members {
        // Of a change of several documents, `fields` names the fields and `values` holds values.
        if !VALUES.contains(&name.as_str()) || (many && name == "fields") {
            kept.push((name, value));
            continue;
        }
        let names = match &value {
            json::Value::Object(fields) => fields.iter().map(|(name, _)| name.clone()).collect(),
            _ => Vec::new(),
        };
        let count = match &value {
            json::Value::Array(values) => values.len(),
            _ => names.len(),
        };
        kept.push((
            FIELD_COUNT.to_owned(),
            number(u64::try_from(count).unwrap_or(u64::MAX)),
        ));
        if !names.is_empty() {
            kept.push((FIELD_PATHS.to_owned(), list_json(&names)));
        }
    }
    json::Value::Object(kept)
}

/// The parameters with their values: as JSON, or, when they were cut, as the text there is.
fn with_values(parameters: &str) -> json::Value {
    let limits = Limits {
        max_bytes: usize::MAX,
        max_depth: usize::MAX,
    };
    json::read(parameters.as_bytes(), limits).unwrap_or_else(|_| text_json(parameters))
}

fn outcome_json(entry: &ActivityEntry) -> json::Value {
    let mut members = vec![("state".to_owned(), text_json(OutcomeName::of(entry).name()))];
    if let Some(Outcome::Failed { category, code }) = &entry.outcome {
        members.push(("category".to_owned(), text_json(category)));
        members.push(("code".to_owned(), text_json(code)));
    }
    json::Value::Object(members)
}

/// One line of the export: the members JOB-120 lists.
fn entry_line(
    sequence: u64,
    entry: &ActivityEntry,
    params: ExportParams,
    before: Vec<BeforeView>,
) -> String {
    let intended = entry
        .intended
        .iter()
        .map(|one| {
            let mut members = vec![
                ("path".to_owned(), text_json(&one.path)),
                ("sha256".to_owned(), optional(one.sha256.as_deref())),
            ];
            if let Some(mask) = &one.mask {
                members.push(("mask".to_owned(), list_json(mask)));
            }
            json::Value::Object(members)
        })
        .collect();
    let mut members = vec![
        ("entry".to_owned(), number(sequence)),
        (
            "time".to_owned(),
            text_json(&UtcTime::from_millis_since_epoch(entry.time).to_string()),
        ),
        (
            "connectionId".to_owned(),
            text_json(entry.connection_id.as_str()),
        ),
        (
            "connectionName".to_owned(),
            text_json(&kept(&entry.connection_name)),
        ),
        (
            "environment".to_owned(),
            text_json(match entry.environment {
                Environment::Production => "production",
                Environment::Staging => "staging",
                Environment::Development => "development",
                Environment::Local => "local",
            }),
        ),
        ("projectId".to_owned(), text_json(&entry.project_id)),
        (
            "projectNumber".to_owned(),
            optional(entry.project_number.as_ref().map(|number| number.as_str())),
        ),
        (
            "databaseId".to_owned(),
            optional(entry.database_id.as_deref()),
        ),
        (
            "principal".to_owned(),
            optional(entry.principal.as_deref().map(kept).as_deref()),
        ),
        ("instance".to_owned(), text_json(&entry.instance)),
        ("command".to_owned(), text_json(&entry.command)),
        ("effect".to_owned(), text_json(effect_name(entry))),
        (
            "parameters".to_owned(),
            if params.values {
                with_values(&entry.parameters)
            } else {
                without_values(&entry.command, &entry.parameters)
            },
        ),
        ("targets".to_owned(), list_json(&entry.targets)),
        ("targetCount".to_owned(), number(entry.target_count)),
        ("outcome".to_owned(), outcome_json(entry)),
    ];
    if let Some(counts) = entry.counts {
        members.push((
            "counts".to_owned(),
            json::Value::Object(vec![
                ("changed".to_owned(), number(counts.changed)),
                ("failed".to_owned(), number(counts.failed)),
                ("skipped".to_owned(), number(counts.skipped)),
            ]),
        ));
    }
    if let Some(address) = entry.emulator.as_ref().and_then(AddressView::of_stored) {
        let AddressView {
            scheme, host, port, ..
        } = address;
        members.push((
            "emulator".to_owned(),
            text_json(&format!("{scheme}://{host}:{port}")),
        ));
    }
    if let Some(of) = entry.undoes {
        members.push(("undoes".to_owned(), number(of)));
    }
    if let Some(rule) = entry.hash_rule {
        members.push(("hashRule".to_owned(), number(u64::from(rule))));
        members.push(("intended".to_owned(), json::Value::Array(intended)));
    }
    if params.before_images {
        let images = before
            .into_iter()
            .map(|image| {
                json::Value::Object(vec![
                    ("path".to_owned(), text_json(&image.path)),
                    (
                        "document".to_owned(),
                        image
                            .document
                            .as_deref()
                            .map_or(json::Value::Null, with_values),
                    ),
                ])
            })
            .collect();
        members.push(("before".to_owned(), json::Value::Array(images)));
    }
    json::write(&json::Value::Object(members), Style::Compact)
}

/// `activity.export` (JOB-122).
#[derive(Clone, Copy, Debug, Default)]
pub struct Export;

impl Command for Export {
    type Params = ExportParams;
    type Output = ExportOutput;

    const META: CommandMeta = CommandMeta {
        interactive_only: true,
        ..meta(
            text!("activity.export"),
            key!("Export the activity log"),
            key!("Gives the activity log as JSON Lines, without values unless asked."),
        )
    };

    fn run<'a>(
        &'a self,
        params: ExportParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ExportOutput, Error>> {
        Box::pin(async move {
            let below_root = context.local().below_root();
            let mut slot = open(&context).await?;
            let store = &*slot.store()?;
            let entries = activity::entries(store).await?;
            let unreadable = store.unreadable::<activity::Activity>().await?.len();
            let mut contents = String::from(r#"{"firecraft":"activity","formatVersion":1}"#);
            contents.push('\n');
            for (sequence, entry) in &entries {
                let before = if params.before_images {
                    before_images(store, *sequence, entry, below_root).await?
                } else {
                    Vec::new()
                };
                contents.push_str(&entry_line(*sequence, entry, params, before));
                contents.push('\n');
            }
            Ok(ExportOutput {
                contents,
                entries: entries.len(),
                unreadable: u64::try_from(unreadable).unwrap_or(u64::MAX),
            })
        })
    }
}

// ----- activity.clear --------------------------------------------------------------------------

/// `activity.clear` takes no parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClearParams {}

/// `activity.clear` (JOB-123, SEC-124): what `data.clear` of `activity` does, with its question and
/// its confirmation, `activity`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clear;

const LOG: data::ClearParams = data::ClearParams {
    family: data::DataFamily::Activity,
};

impl Command for Clear {
    type Params = ClearParams;
    type Output = data::ClearOutput;

    const META: CommandMeta = CommandMeta {
        confirm: Confirm::Required,
        // A local command that requires a confirmation (ARC-039).
        interactive_only: true,
        ..meta(
            text!("activity.clear"),
            key!("Clear the activity log"),
            key!("Deletes every entry of the activity log with what its undo needs."),
        )
    };

    fn confirmation<'a>(
        &'a self,
        _params: &'a ClearParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        data::Clear.confirmation(&LOG, context)
    }

    fn run<'a>(
        &'a self,
        _params: ClearParams,
        context: Context,
    ) -> BoxFuture<'a, Result<data::ClearOutput, Error>> {
        data::Clear.run(LOG, context)
    }
}

// ----- activity.undo ---------------------------------------------------------------------------

/// `activity.undo`: the undo of one entry.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoParams {
    /// The connection the entry names: an undo runs on no other (JOB-140).
    pub connection: String,
    /// The database the entry names.
    pub database: String,
    /// The entry's number.
    pub entry: u64,
    /// The documents to restore though they changed since: the user's decision for each, after
    /// seeing both versions (JOB-132).
    #[serde(default)]
    pub restore_anyway: Vec<RestoreAnyway>,
}

/// A document to restore though it changed since, in the version the user was shown. When there is
/// another by now it is not restored: both versions are given again.
#[derive(Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestoreAnyway {
    /// Its path.
    pub path: String,
    /// The `updateTime` of the version shown as `now`, a text; `null` when there was no document. It
    /// is always given.
    // An optional text would be read as `null` when it is left out; this is refused then, because a
    // decision says what it was taken on.
    #[schemars(with = "TextOrNull")]
    pub update_time: Value,
}

/// The schema of a text that may be `null` and is not left out.
struct TextOrNull;

impl JsonSchema for TextOrNull {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "TextOrNull".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": ["string", "null"] })
    }
}

impl RestoreAnyway {
    fn read(&self) -> Result<Shown, Error> {
        let refused = || masks::invalid(text!("update_time"));
        let update_time = match &self.update_time {
            Value::Null => None,
            Value::String(time) => Some(Timestamp::parse_rfc3339(time).map_err(|_| refused())?),
            _ => return Err(refused()),
        };
        Ok(Shown {
            path: document_path(&self.path)?,
            update_time,
        })
    }
}

impl fmt::Debug for RestoreAnyway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RestoreAnyway")
            .field("absent", &self.update_time.is_null())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for UndoParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UndoParams")
            .field("entry", &self.entry)
            .field("restore_anyway", &self.restore_anyway.len())
            .finish_non_exhaustive()
    }
}

/// What `activity.undo` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UndoOutput {
    /// The change that put the documents back, with an entry of its own, whose undo is the redo
    /// (JOB-134).
    pub change: WriteOutput,
    /// Every document was as before the change: nothing was sent (JOB-132).
    pub nothing_to_undo: bool,
}

/// `activity.undo` (JOB-130 to JOB-134, JOB-140, FS-302).
#[derive(Clone, Copy, Debug, Default)]
pub struct Undo;

impl Command for Undo {
    type Params = UndoParams;
    type Output = UndoOutput;

    const META: CommandMeta = CommandMeta {
        effect: Effect::Destructive,
        scope: Scope::Resource,
        undo: UndoKind::Snapshot,
        ..meta(
            UNDO,
            key!("Undo a change"),
            key!("Puts back what an entry of the activity log changed, unless it changed since."),
        )
    };

    fn connection(params: &UndoParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn resource(params: &UndoParams) -> Option<NamedResource<'_>> {
        Some(named_database(&params.database))
    }

    fn unknown_connection(_refusal: Error) -> Error {
        connection_gone()
    }

    fn run<'a>(
        &'a self,
        params: UndoParams,
        context: Context,
    ) -> BoxFuture<'a, Result<UndoOutput, Error>> {
        Box::pin(async move {
            let anyway = params
                .restore_anyway
                .iter()
                .map(RestoreAnyway::read)
                .collect::<Result<Vec<_>, _>>()?;
            check_once(anyway.iter().map(|shown| &shown.path))?;
            let prepared =
                prepare(&context, &params.connection, &params.database, params.entry).await?;
            // A store that takes no entry refuses the undo before it reads anything.
            let (reach, database) =
                reach_to_write(&context, &params.connection, &params.database).await?;
            let undone = undo::run(&context, &reach, &database, prepared, anyway).await?;
            Ok(match undone {
                Undone::Restored(change) => UndoOutput {
                    change,
                    nothing_to_undo: false,
                },
                Undone::NothingToUndo => UndoOutput {
                    change: WriteOutput::nothing(0),
                    nothing_to_undo: true,
                },
            })
        })
    }
}
