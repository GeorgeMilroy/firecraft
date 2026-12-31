//! The one path every change of a Firestore document takes (SEC-055, FS-087, JOB-261): the create,
//! the edit, the copy, the deletions, the change of several documents, and the undo of each.
//!
//! A command reads and checks what it needs, computes its effect (ARC-032) and hands a [`Plan`] to
//! [`send`], which does the rest in one order:
//!
//! 1. the size of the commit and of its undo (JOB-261, JOB-130), and whether the capture fits;
//! 2. holding the store: the connection is still the one that was read and still takes changes, and
//!    the confirmation is judged (SEC-052, SEC-059). It is asked for here and nowhere before, since
//!    only here is it known whether the change can be undone, which the question must say (JOB-130);
//! 3. the activity entry with its snapshots, in one batch. An entry that cannot be written stops the
//!    change ([`crate::safety::LOG_UNAVAILABLE`]);
//! 4. the commit, which a cancel no longer drops (ARC-037), its first attempt within 30 seconds of
//!    the time the entry holds (ARC-052);
//! 5. what became of it: as answered; or, when an attempt went unanswered, settled by reading
//!    (JOB-260); or, when a precondition refused it, both versions of what changed (FS-088);
//! 6. the entry completed with that outcome, and the meter (FS-141).
//!
//! A program that ends between 3 and 6 leaves an entry without an outcome: "outcome unknown". No
//! step writes an outcome that is not known.
//!
//! When this instance loses the store to another tab after 3, the change is waited for no longer
//! (ARC-045): not sent if it had not left, and "outcome unknown" if it had, with nothing read and
//! nothing written.
//!
//! What differs from the version a change was made on is remote data. It goes to the caller as a
//! partial result ([`Differing`]) before the error, which names rules and numbers alone (SEC-091).

use std::collections::BTreeMap;
use std::task::Poll;
use std::time::Duration;

use firecraft_clients::firestore::{
    CommitOutcome, Counts, Entry, FirestoreDatabase, FirestoreError, Precondition, ReadWatch,
    Write, batch_get_watched, commit, commit_request,
};
use firecraft_clients::refusal::RefusalKind;
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, FieldPath, Map, TOO_MANY_ITEMS, Timestamp, Value,
    check_commit_size, document_size, validate_write,
};
use firecraft_model::json::{self, Limits, Style};
use firecraft_model::typed_json::{HashRule, read_document, read_value, write_document};
use firecraft_model::{
    Category, Effect, Error, ErrorCode, FactValue, Level, Record, StaticText, error_code, text,
};
use firecraft_store::activity::{self, ActivityEntry, Intended, Outcome, UndoSnapshot};
use firecraft_store::errors::STORE_LOST;
use firecraft_store::records::{ConnectionRecord, Environment, ResourceKind};
use firecraft_store::{ACTIVITY, UNDO_SNAPSHOTS};
use schemars::JsonSchema;
use serde::Serialize;

use super::masks;
use super::undo::Restoring;
use super::{CountOnDrop, Reach, path_key, reach};
use crate::command::{ConfirmText, Confirmation, Context};
use crate::commands::connections::{open, saved};
use crate::commands::firestore::typed;
use crate::connections::emulators::firestore_host;
use crate::dispatch::{judge_change, refusal};
use crate::given::{Given, StatedChange};
use crate::local::{StoreState, hex};
use crate::meter::PathKey;
use crate::safety::{self, Caller, Judged, NamedResource, NotUndoable};
use crate::settings::Settings;
use crate::spec::StoreNeed;

/// The most documents one call changes (JOB-261).
pub const MAX_ITEMS: usize = 500;
/// The most bytes of an entry's parameters (JOB-120).
const MAX_PARAMETER_BYTES: usize = 4 * 1024;
/// The most targets an entry lists (JOB-120).
const MAX_TARGETS: usize = 1_000;
/// After the time an entry records, the first attempt of its commit starts within this (ARC-052).
const START_WITHIN: Duration = Duration::from_secs(30);
/// What one record of the store takes beside its text, at most: its key, its seal and the members
/// of a snapshot. Used to judge whether a capture fits (JOB-130).
const RECORD_OVERHEAD: u64 = 1_024;
/// The largest document given as text: above what the Typed JSON of a document of 16 MiB takes.
const MAX_TEXT_BYTES: usize = 128 * 1024 * 1024;

/// A document changed since the version the change was made on, or is gone: the versions are given
/// before the error, and nothing was written (FS-088, FS-091, FS-216).
pub const DOCUMENT_CHANGED: ErrorCode = error_code!("firestore.document_changed");
/// The document to delete does not exist any more (FS-091).
pub const DOCUMENT_DELETED: ErrorCode = error_code!("firestore.document_deleted");
/// There is no document to copy (FS-090).
pub const DOCUMENT_NOT_FOUND: ErrorCode = error_code!("firestore.document_not_found");
/// A create under an ID that a document has (FS-080).
pub const DOCUMENT_EXISTS: ErrorCode = error_code!("firestore.document_exists");
/// The change went unanswered, and every document was still as before when it was read (JOB-260):
/// it may yet be applied.
pub const NOT_APPLIED: ErrorCode = error_code!("firestore.write_not_applied");
/// The change went unanswered, and what became of it is not known (JOB-260).
pub const OUTCOME_UNKNOWN: ErrorCode = error_code!("firestore.write_outcome_unknown");
/// The fact of [`DOCUMENT_CHANGED`] that says how many of the documents are gone.
pub(crate) const MISSING: StaticText = text!("missing");
/// The connection was changed while the command ran; nothing was sent.
pub const CONNECTION_CHANGED: ErrorCode = error_code!("connections.changed_meanwhile");

// ----- what a command asks for -----------------------------------------------------------------

/// What happens to one document.
#[derive(Clone)]
pub(crate) enum Change {
    /// It is created with these fields.
    Create(Map),
    /// It becomes `after` (FS-088), which differs from what it was in the fields of `wrote`; `None`
    /// when these are too many to name ([`masks::differing`]).
    Overwrite {
        after: Map,
        wrote: Option<Vec<FieldPath>>,
    },
    /// The fields of `mask` become what they are in `after`, the whole document after the change.
    Edit { after: Map, mask: Vec<FieldPath> },
    /// It is deleted.
    Delete,
}

/// One document of a change.
#[derive(Clone)]
pub(crate) struct Item {
    pub(crate) path: DocumentPath,
    pub(crate) change: Change,
    /// The version the change was made on; `None` for one that does not exist or was not read.
    pub(crate) before: Option<Document>,
    /// The update time of that version when it could not be read, so that nothing is kept of it
    /// (JOB-130).
    pub(crate) unread: Option<Timestamp>,
}

impl Change {
    /// That a document of `before` becomes `after`; `None` when it is that already.
    pub(crate) fn overwrite(before: &Map, after: Map) -> Option<Self> {
        (*before != after).then(|| Self::Overwrite {
            wrote: masks::differing(before, &after),
            after,
        })
    }
}

impl Item {
    /// The update time of the version the change was made on; `None` when there was no document.
    fn version(&self) -> Option<Timestamp> {
        match &self.before {
            Some(before) => before.update_time,
            None => self.unread,
        }
    }

    fn write(&self) -> Write {
        // Every write names the version it is made on: none writes over what nobody saw (SEC-056).
        let precondition = self
            .version()
            .map_or(Precondition::Missing, Precondition::UpdateTime);
        let path = self.path.clone();
        match &self.change {
            Change::Create(fields) | Change::Overwrite { after: fields, .. } => Write::Update {
                path,
                fields: fields.clone(),
                mask: None,
                precondition,
            },
            Change::Edit { after, mask } => Write::Update {
                path,
                fields: masks::project(after, mask),
                mask: Some(mask.clone()),
                precondition,
            },
            Change::Delete => Write::Delete { path, precondition },
        }
    }

    /// The whole document the change intends to leave; `None` when it is to be absent.
    fn after(&self) -> Option<&Map> {
        match &self.change {
            Change::Create(after)
            | Change::Overwrite { after, .. }
            | Change::Edit { after, .. } => Some(after),
            Change::Delete => None,
        }
    }

    /// The fields the change wrote, which its entry records, its hash covers and its undo
    /// restores (JOB-120, JOB-133): of an overwrite, those that differ from what was there.
    fn mask(&self) -> Option<&[FieldPath]> {
        match &self.change {
            Change::Edit { mask, .. } => Some(mask),
            // Where they are not named, the hash is of the whole document, and the undo restores
            // it only while it is exactly that.
            Change::Overwrite { wrote, .. } => wrote.as_deref(),
            _ => None,
        }
    }

    /// The bytes it counts for in the commit (JOB-261): the document it leaves, or, for a
    /// deletion, the document as read. The limit so covers the documents a commit changes, which
    /// is what the service works on, and not the text of the request. Of a document that could not
    /// be read the size is not known: what is known to be sent counts, its write in the request,
    /// so that the sum is a lower bound, and the service judges the rest.
    fn size(&self, database: &FirestoreDatabase) -> u64 {
        match self
            .after()
            .or(self.before.as_ref().map(|before| &before.fields))
        {
            Some(fields) => document_size(&self.path, fields),
            None => commit_request(database, &[self.write()])
                .map_or(0, |request| count(request.body().len())),
        }
    }

    /// Whether `fields` are the whole document the change intends to leave, and nothing else.
    fn left(&self, fields: &Map, database: &DatabaseName) -> bool {
        let of = |fields| hash(HashRule::CURRENT, &self.path, fields, None, database);
        self.after().is_some_and(|after| of(after) == of(fields))
    }

    /// The bytes it counts for in the commit of its undo (JOB-130).
    fn undo_size(&self) -> u64 {
        self.before
            .as_ref()
            .map(|before| &before.fields)
            .or(self.after())
            .map_or(0, |fields| document_size(&self.path, fields))
    }

    /// The effect of this item alone, by what it does: at least what the command computed.
    fn effect(&self) -> Effect {
        match &self.change {
            Change::Create(_) if self.before.is_none() => Effect::Write,
            Change::Edit { after, .. }
                if !self
                    .before
                    .as_ref()
                    .is_some_and(|before| masks::removes_field(&before.fields, after)) =>
            {
                Effect::Write
            }
            _ => Effect::Destructive,
        }
    }

    pub(crate) fn intended(&self, rule: HashRule, database: &DatabaseName) -> Intended {
        Intended {
            path: self.path.format(),
            sha256: self
                .after()
                .map(|after| hash(rule, &self.path, after, self.mask(), database)),
            mask: self
                .mask()
                .map(|mask| mask.iter().map(FieldPath::format).collect()),
        }
    }
}

/// The hash of JOB-120: of the whole document, or of the fields of `mask`.
pub(crate) fn hash(
    rule: HashRule,
    path: &DocumentPath,
    fields: &Map,
    mask: Option<&[FieldPath]>,
    database: &DatabaseName,
) -> String {
    let bytes = match mask {
        Some(mask) => rule.value_bytes(&Value::Map(masks::project(fields, mask)), database),
        None => rule.document_bytes(
            &Document {
                path: path.clone(),
                fields: fields.clone(),
                create_time: None,
                update_time: None,
            },
            database,
        ),
    };
    hex(&firecraft_auth::sha256(&bytes))
}

/// The parameters as the entry keeps them (JOB-120).
#[derive(Clone, Default)]
pub(crate) struct Parameters {
    /// Those that hold no value to be written.
    base: Vec<(String, json::Value)>,
    /// Those that do: kept only while undo is captured.
    values: Vec<(String, json::Value)>,
    /// The field paths the values are for, kept in their place otherwise.
    fields: Vec<String>,
}

impl Parameters {
    pub(crate) fn of(connection: &str, database: &str) -> Self {
        Self::default()
            .with("connection", text_json(connection))
            .with("database", text_json(database))
    }

    pub(crate) fn with(mut self, name: &str, value: json::Value) -> Self {
        self.base.push((name.to_owned(), value));
        self
    }

    pub(crate) fn with_values(mut self, name: &str, value: json::Value) -> Self {
        self.values.push((name.to_owned(), value));
        self
    }

    pub(crate) fn for_fields(mut self, fields: Vec<String>) -> Self {
        self.fields = fields;
        self
    }

    fn text(self, with_values: bool) -> String {
        let mut members = self.base;
        if with_values {
            members.extend(self.values);
        } else if !self.values.is_empty() {
            let count = u64::try_from(self.fields.len()).unwrap_or(u64::MAX);
            members.push((
                FIELD_COUNT.to_owned(),
                json::Value::Number(json::Number::from_u64(count)),
            ));
            members.push((FIELD_PATHS.to_owned(), list_json(&self.fields)));
        }
        cut(json::write(&json::Value::Object(members), Style::Compact))
    }
}

/// The member of an entry's parameters that names the fields of an edit.
pub const UPDATE_MASK: &str = "updateMask";
/// The members of an entry's parameters that stand for the values not kept (JOB-120).
pub const FIELD_COUNT: &str = "fieldCount";
/// See [`FIELD_COUNT`].
pub(crate) const FIELD_PATHS: &str = "fieldPaths";

pub(crate) fn text_json(text: &str) -> json::Value {
    json::Value::String(text.to_owned())
}

pub(crate) fn list_json(texts: &[String]) -> json::Value {
    json::Value::Array(texts.iter().map(|text| text_json(text)).collect())
}

/// `text` cut at 4 KiB, between two characters (JOB-120).
fn cut(mut text: String) -> String {
    if text.len() > MAX_PARAMETER_BYTES {
        let end = (0..=MAX_PARAMETER_BYTES)
            .rev()
            .find(|end| text.is_char_boundary(*end))
            .unwrap_or(0);
        text.truncate(end);
    }
    text
}

/// A change ready to be sent.
pub(crate) struct Plan {
    /// The command's ID.
    pub(crate) command: StaticText,
    /// The effect computed from the parameters and the local records (ARC-032). It is raised when
    /// the documents show that the change does more.
    pub(crate) effect: Effect,
    /// The documents: at least one, each once.
    pub(crate) items: Vec<Item>,
    /// How many documents the command left alone.
    pub(crate) skipped: u64,
    pub(crate) parameters: Parameters,
    /// What it puts back, if it is an undo.
    pub(crate) undoes: Option<Restoring>,
    /// An undo signed by another principal than the change (JOB-140).
    pub(crate) other_principal: bool,
    /// How many items were read for it once that was confirmed, as [`may_read`] gives it.
    pub(crate) large_read: Option<LargeRead>,
    /// What else the confirmation says.
    pub(crate) statement: Vec<(StaticText, FactValue)>,
}

/// A change that was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WriteOutput {
    /// The number of its activity entry, which `activity.undo` takes. `None` when no document
    /// needed the change, so that nothing was sent.
    pub entry: Option<u64>,
    /// The documents changed, in the order they were named.
    pub documents: Vec<WrittenDocument>,
    /// How many documents changed.
    pub changed: u64,
    /// How many were left alone because the change did not apply to them (FS-218).
    pub skipped: u64,
    /// An attempt went unanswered, and the documents were read to find that the change was applied
    /// (JOB-260).
    pub settled: bool,
    /// Whether `activity.undo` can undo it.
    pub undoable: bool,
    /// Why it cannot be undone: `capture_off`, `below_root`, `capture_items`, `capture_size`,
    /// `undo_size`, `store_full`, `settings_unreadable` or `capture_read_failed` (JOB-130, JOB-136,
    /// SEC-079).
    pub not_undoable: Option<&'static str>,
    /// Every confirmation that the text given covered (SEC-059): `project_id`, `count`, `item`,
    /// `not_undoable`, `other_principal`, `large_read`.
    pub confirmed: Vec<&'static str>,
    /// Whether the entry holds the outcome. If not, the change was made and the log shows its
    /// outcome as unknown.
    pub outcome_logged: bool,
}

/// A document a change wrote or deleted.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WrittenDocument {
    /// Its path.
    pub path: String,
    /// Its new update time, which the next edit gives back; `None` for a deleted one, and with
    /// `read_again`.
    pub update_time: Option<String>,
    /// For a deleted one, when it was not there: every version written until then is gone, and what
    /// is read of a later one is another document.
    pub gone_at: Option<String>,
    /// The change was made, and the document has to be read before it is edited again: when the
    /// outcome was settled, somebody else had changed it since, so that it is not what the caller
    /// holds (JOB-260).
    pub read_again: bool,
}

/// A path is an identifier (SEC-041).
impl std::fmt::Debug for WrittenDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WrittenDocument").finish_non_exhaustive()
    }
}

impl WriteOutput {
    /// Of a call that found nothing to change.
    pub(crate) const fn nothing(skipped: u64) -> Self {
        Self {
            entry: None,
            documents: Vec::new(),
            changed: 0,
            skipped,
            settled: false,
            undoable: false,
            not_undoable: None,
            confirmed: Vec::new(),
            outcome_logged: true,
        }
    }
}

/// The documents that are not in the version a change was made on: a partial result, before the
/// error that ends the command.
#[derive(Clone, PartialEq, Serialize, JsonSchema)]
pub struct Differing {
    /// Both versions of each.
    pub versions: Vec<Versions>,
    /// When those without a version `now` were not there, by the server's time; none when it did not
    /// say, or all of them are there.
    pub gone_at: Option<String>,
}

/// Both versions of a document (FS-088, UX-114).
#[derive(Clone, PartialEq, Serialize, JsonSchema)]
pub struct Versions {
    /// Its path.
    pub path: String,
    /// The version the change was made on, in Typed JSON; `None` when there was no document, or
    /// when that version was not given and is gone. For an undo it is what would be restored: the
    /// document as it was before the change that is undone, `None` when there was none.
    pub before: Option<serde_json::Value>,
    /// The version there is now; `None` when there is no document.
    pub now: Option<serde_json::Value>,
    /// Why `activity.undo` cannot restore the document as it is now, not even when asked to:
    /// `parent_not_a_map` when a field the change named is now inside a value that is no map, which
    /// others wrote; `fields_not_recorded` when the entry does not say which fields the change
    /// wrote, so that restoring could take away others' (JOB-133).
    pub not_restorable: Option<&'static str>,
    /// For an undo, how the call's `restore_anyway` stands to the version `now`: `none` when it
    /// does not name the document, `stale` when it names another version, so that the user decides
    /// again, and `current` when it names this one. `None` for any other change.
    pub decision: Option<&'static str>,
    /// For an undo, how the version `now` stands to the change it undoes: `as_left` when it is as
    /// that change left it, so that the same undo can be made again without a decision (the document
    /// changed beside the change, or not at all); `as_before` when nothing of the change is there to
    /// undo: the fields it wrote are as they were, whatever else changed, or the whole document is
    /// where the entry names no fields; `changed` when it is neither. `None` for any other change.
    pub state: Option<&'static str>,
}

/// Both hold remote data (SEC-091).
impl std::fmt::Debug for Differing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Differing")
            .field("versions", &self.versions.len())
            .finish()
    }
}

impl std::fmt::Debug for Versions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Versions")
            .field("before", &self.before.is_some())
            .field("now", &self.now.is_some())
            .finish_non_exhaustive()
    }
}

pub(crate) fn versions(
    path: &DocumentPath,
    before: Option<&Document>,
    now: Option<&Document>,
    database: &DatabaseName,
) -> Versions {
    Versions {
        path: path.format(),
        before: before.map(|document| typed(document, database)),
        now: now.map(|document| typed(document, database)),
        not_restorable: None,
        decision: None,
        state: None,
    }
}

/// Gives the caller both versions, and returns `error` to end with. A caller that cancelled reads
/// nothing more.
pub(crate) async fn differ(
    context: &Context,
    (versions, gone_at): (Vec<Versions>, Option<Timestamp>),
    error: Error,
) -> Error {
    if !versions.is_empty() {
        let _ = context
            .partial_result(&Differing {
                gone_at: gone_at
                    .filter(|_| versions.iter().any(|one| one.now.is_none()))
                    .map(Timestamp::format_rfc3339),
                versions,
            })
            .await;
    }
    error
}

fn count(items: usize) -> u64 {
    u64::try_from(items).unwrap_or(u64::MAX)
}

/// The refusal of documents not in the version a change was made on.
pub(crate) fn document_changed(documents: usize) -> Error {
    Error::new(Category::Conflict, DOCUMENT_CHANGED).with_fact(text!("documents"), documents)
}

/// The refusal of a change whose connection is not what it was when the change was prepared.
pub(crate) const fn connection_changed() -> Error {
    Error::new(Category::Conflict, CONNECTION_CHANGED)
}

/// Refuses a change that was prepared for another place than the connection of `record` leads to
/// (LOC-041), and one by the interface that does not say for which. The gate refuses the latter by
/// what a command declares, and this does whatever it declares.
pub(crate) fn check_place(context: &Context, record: &ConnectionRecord) -> Result<(), Error> {
    judge_place(context.caller(), context.given(), record)
}

pub(super) fn judge_place(
    caller: Caller,
    given: &Given,
    record: &ConnectionRecord,
) -> Result<(), Error> {
    safety::place_rule(caller, given.states_place())?;
    if given.fits(record) {
        Ok(())
    } else {
        Err(connection_changed())
    }
}

// ----- before the change -----------------------------------------------------------------------

/// Reaches `connection` and `database` for a change. Where the store cannot take an activity entry,
/// because it takes no change or this version does not use the log as it is stored, the change is
/// refused here, before anything is read or sent (SEC-055, SEC-125, ARC-045), and so is one that was
/// prepared for another place than the connection leads to by now.
pub(crate) async fn reach_to_write(
    context: &Context,
    connection: &str,
    database: &str,
) -> Result<(Reach, FirestoreDatabase), Error> {
    {
        let mut slot = context
            .hold(StoreNeed::Open)
            .await
            .map_err(|error| safety::log_unavailable(&error))?;
        let store = slot.store()?;
        let refused = store
            .write_refusal()
            .or_else(|| store.unusable(ACTIVITY.id()));
        if let Some(error) = refused {
            return Err(safety::log_unavailable(&error));
        }
    }
    let reach = reach(context, connection).await?;
    check_place(context, reach.record())?;
    let database = reach.database(Some(database))?;
    Ok((reach, database))
}

/// The database a change names, for the read-only marks (SEC-110).
pub(crate) const fn named_database(database: &str) -> NamedResource<'_> {
    NamedResource {
        kind: ResourceKind::FirestoreDatabase,
        name: database,
    }
}

/// A value of the parameters as the text that Typed JSON is read from.
fn text_of(given: &serde_json::Value) -> Result<Vec<u8>, Error> {
    match given {
        serde_json::Value::String(text) => Ok(text.clone().into_bytes()),
        object => written(object),
    }
}

/// `value` as text in which a number that may have been a whole one outside 64 bits is whole.
///
/// The parameters arrive parsed, and their parser makes a double of every whole number beyond 64
/// bits: `36893488147419103232` is by then the same as `3.6893488147419103e19`. Written in digits
/// alone it is refused as an integer out of range where a value stands, as its own text would be,
/// and is still that double inside `$double`, `$vector` and `$geopoint`, which take any number.
///
/// # Errors
///
/// [`WRITE_INVALID`](firecraft_model::firestore::WRITE_INVALID) with the rule `negative_zero`:
/// `-0`, an integer, and `-0.0`, a double, are one number to that parser, so neither is guessed.
/// The fact `expected` names the marker that says which is meant.
fn written(value: &serde_json::Value) -> Result<Vec<u8>, Error> {
    if holds_negative_zero(value) {
        return Err(
            masks::invalid(text!("negative_zero")).with_fact(text!("expected"), text!("$double"))
        );
    }
    let mut text = Vec::new();
    let mut writer = serde_json::Serializer::with_formatter(&mut text, WholeInDigits);
    if value.serialize(&mut writer).is_err() {
        text.clear();
    }
    Ok(text)
}

/// Whether a negative zero stands in `value` where Typed JSON reads a bare number as a value, and
/// so by its form as an integer or a double. A marker's content says its type itself, but for
/// `$map`, whose members are values.
fn holds_negative_zero(value: &serde_json::Value) -> bool {
    use serde_json::Value as Json;
    match value {
        Json::Number(number) => number
            .as_f64()
            .is_some_and(|number| number == 0.0 && number.is_sign_negative()),
        Json::Array(items) => items.iter().any(holds_negative_zero),
        Json::Object(members) => {
            let marker = members
                .iter()
                .next()
                .filter(|(name, _)| members.len() == 1 && name.starts_with('$'));
            match marker {
                Some((name, Json::Object(fields))) if name == "$map" => {
                    fields.values().any(holds_negative_zero)
                }
                Some(_) => false,
                None => members.values().any(holds_negative_zero),
            }
        }
        Json::Null | Json::Bool(_) | Json::String(_) => false,
    }
}

/// See [`written`].
struct WholeInDigits;

impl serde_json::ser::Formatter for WholeInDigits {
    fn write_f64<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        value: f64,
    ) -> std::io::Result<()> {
        /// 2^63 and 2^64. The parser keeps a whole number between them, and none below -2^63.
        const BELOW: f64 = -9_223_372_036_854_775_808.0;
        const ABOVE: f64 = 18_446_744_073_709_551_616.0;
        if value == BELOW {
            // The first number below it, which reads back as the same double: that of -2^63 is an
            // integer of 64 bits.
            writer.write_all(b"-9223372036854775809")
        } else if value < BELOW || value >= ABOVE {
            write!(writer, "{value:.0}")
        } else {
            serde_json::ser::CompactFormatter.write_f64(writer, value)
        }
    }
}

const LIMITS: Limits = Limits {
    max_bytes: MAX_TEXT_BYTES,
    max_depth: usize::MAX,
};

/// A document's fields, given as the Typed JSON of a map: the object, or its text.
pub(crate) fn read_fields(
    given: &serde_json::Value,
    database: &DatabaseName,
) -> Result<Map, Error> {
    match read_value(&text_of(given)?, LIMITS, database).map_err(|error| error.to_error())? {
        Value::Map(fields) => Ok(fields),
        _ => Err(masks::invalid(text!("fields_not_a_map"))),
    }
}

/// One value in Typed JSON.
pub(crate) fn read_one(given: &serde_json::Value, database: &DatabaseName) -> Result<Value, Error> {
    read_value(&written(given)?, LIMITS, database).map_err(|error| error.to_error())
}

/// The version of a document a change is made on, as its caller names it.
pub(crate) struct Wanted {
    pub(crate) path: DocumentPath,
    /// The update time of the version the user loaded.
    pub(crate) update_time: Timestamp,
    /// That version, when the caller has it whole.
    pub(crate) loaded: Option<Document>,
}

impl Wanted {
    /// Reads what a call gives: the path, the update time, and the whole document in Typed JSON if
    /// there is one, which must be that version of that document.
    pub(crate) fn read(
        path: &str,
        update_time: &str,
        loaded: Option<&serde_json::Value>,
        database: &DatabaseName,
    ) -> Result<Self, Error> {
        let path = super::document_path(path)?;
        let update_time = Timestamp::parse_rfc3339(update_time)
            .map_err(|_| masks::invalid(text!("update_time")))?;
        let loaded = loaded
            .map(|loaded| {
                read_document(&text_of(loaded)?, LIMITS, database).map_err(|error| error.to_error())
            })
            .transpose()?;
        if loaded
            .as_ref()
            .is_some_and(|loaded| loaded.path != path || loaded.update_time != Some(update_time))
        {
            return Err(masks::invalid(text!("loaded_version")));
        }
        Ok(Self {
            path,
            update_time,
            loaded,
        })
    }
}

/// Whether `items` documents may be changed by one call, before any of them is read (JOB-261).
pub(crate) fn check_count(items: usize) -> Result<(), Error> {
    if items == 0 {
        return Err(masks::invalid(text!("no_documents")));
    }
    if items > MAX_ITEMS {
        return Err(Error::new(Category::InvalidInput, TOO_MANY_ITEMS)
            .with_fact(text!("limit"), MAX_ITEMS)
            .with_fact(text!("given"), items)
            .with_fact(text!("unit"), text!("documents")));
    }
    Ok(())
}

/// Refuses a call that names a document twice: one commit writes each document once.
pub(crate) fn check_once<'a>(
    paths: impl IntoIterator<Item = &'a DocumentPath>,
) -> Result<(), Error> {
    let mut seen = std::collections::BTreeSet::new();
    if paths.into_iter().all(|path| seen.insert(path.format())) {
        Ok(())
    } else {
        Err(masks::invalid(text!("document_twice")))
    }
}

/// The path a call is counted under (PRD-052): the document's, or the collection's that several
/// have in common, or the database's root.
fn counted_under(paths: &[DocumentPath]) -> PathKey {
    match paths {
        [one] => path_key(one.segments()),
        [first, rest @ ..] if rest.iter().all(|path| path.parent() == first.parent()) => {
            path_key(first.parent().segments())
        }
        _ => PathKey::Path(String::new()),
    }
}

/// Documents as they were just read.
#[derive(Default)]
pub(crate) struct ReadNow {
    /// In the order of their paths, `None` for each that does not exist.
    pub(crate) documents: Vec<Option<Document>>,
    /// When those that do not exist were not there, by the server's time.
    pub(crate) gone_at: Option<Timestamp>,
}

/// Reads `paths` and counts it (FS-140).
pub(crate) async fn read(
    reach: &Reach,
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
) -> Result<ReadNow, Error> {
    try_read(reach, database, paths)
        .await
        .map_err(|error| Reach::failed(&error))
}

/// As [`read`], with the client's own error.
async fn try_read(
    reach: &Reach,
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
) -> Result<ReadNow, Box<FirestoreError>> {
    if paths.is_empty() {
        return Ok(ReadNow::default());
    }
    let id = database.name().database();
    let under = counted_under(paths);
    let watch = ReadWatch::new();
    let mut cut_short = CountOnDrop::new(reach, id, under.clone(), &watch);
    let got = batch_get_watched(&reach.retrier(), database, paths, None, &watch).await;
    cut_short.ended();
    let counts = match &got {
        Ok(got) => got.counts,
        Err(error) => error.counts(),
    };
    if got.is_ok() || counts != Counts::default() {
        reach.report(id, under, &counts);
    }
    let got = got.map_err(Box::new)?;
    let mut found: BTreeMap<String, Document> = got
        .entries
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Found(document) => Some((document.path.format(), document)),
            Entry::Missing(_) => None,
        })
        .collect();
    Ok(ReadNow {
        documents: paths
            .iter()
            .map(|path| found.remove(&path.format()))
            .collect(),
        gone_at: got.missed_at,
    })
}

/// The documents of `wanted` that the caller did not give, read now, in their order.
async fn read_wanted(
    reach: &Reach,
    database: &FirestoreDatabase,
    wanted: &[Wanted],
) -> Result<ReadNow, Box<FirestoreError>> {
    let paths: Vec<DocumentPath> = wanted
        .iter()
        .filter(|one| one.loaded.is_none())
        .map(|one| one.path.clone())
        .collect();
    try_read(reach, database, &paths).await
}

/// How many documents of `wanted` are to be read: those the caller did not give.
pub(crate) fn unloaded(wanted: &[Wanted]) -> u64 {
    count(wanted.iter().filter(|one| one.loaded.is_none()).count())
}

/// What a change reads before it can be asked for, and the change as its parameters say it.
pub(crate) struct Reading<'a> {
    /// How many items are read, as the service bills them (PRD-015).
    pub(crate) reads: u64,
    /// The strongest effect the change can turn out to have once the documents are read.
    pub(crate) effect: Effect,
    /// The documents named.
    pub(crate) paths: Vec<&'a DocumentPath>,
    pub(crate) other_principal: bool,
    /// What else the confirmation says.
    pub(crate) statement: &'a [(StaticText, FactValue)],
}

/// A large read that was confirmed (PRD-015).
#[derive(Clone, Copy)]
pub(crate) struct LargeRead {
    /// How many items it is.
    items: u64,
}

impl LargeRead {
    /// Every way to take one of the texts of `given` for the read, each with the texts that are
    /// left for the change. A text confirms one thing: the change may need the same number for what
    /// it does (SEC-059).
    fn answered(self, given: &Given) -> impl Iterator<Item = Given> {
        given
            .texts()
            .iter()
            .enumerate()
            .filter(move |(_, text)| ConfirmText::AtLeast(self.items).is(text))
            .map(|(index, _)| given.without(index))
    }
}

/// Judges what a change reads before anything of it is read (PRD-015): `None` within the threshold;
/// otherwise the number of items, once a number not less was given. The refusal asks for the change
/// too, as far as it is known without the documents, so that one answer is enough unless they show
/// more: that it cannot be undone, or that fewer documents change.
///
/// A change that has to keep what it replaces, and cannot, is refused before that (SEC-055), whatever
/// was given: not where it is known already that nothing is kept. That it would be too large to be
/// kept is not known before it is read; it is refused too.
///
/// Only whether a number will do is judged here. Which of the texts is the one for the read shows
/// with the change, whose count may first be known from the documents, and whose question holds this
/// one, with what the user was shown ([`confirmed`]).
///
/// # Errors
///
/// `command.confirmation_required`; [`crate::safety::LOG_UNAVAILABLE`].
pub(crate) async fn may_read(
    context: &Context,
    reach: &Reach,
    reading: &Reading<'_>,
) -> Result<Option<LargeRead>, Error> {
    let settings = reach.settings();
    let reads = reading.reads;
    if reads <= settings.large_read_threshold() {
        return Ok(None);
    }
    let not_undoable = capture_refused(context, settings);
    let (most, _) = settings.data.capture_limits();
    if not_undoable.is_none() && count(reading.paths.len()) <= u64::from(most) {
        let mut slot = open(context)
            .await
            .map_err(|error| safety::log_unavailable(&error))?;
        can_keep(slot.store()?)?;
    }
    let read = LargeRead { items: reads };
    if read.answered(context.given()).next().is_some() {
        return Ok(Some(read));
    }
    let record = reach.record();
    let first = reading.paths.first().map(|path| path.format());
    let judged = Judged {
        effect: reading.effect,
        items: count(reading.paths.len()),
        item: first.as_deref().unwrap_or_default(),
        production: record.environment == Environment::Production,
        project: &record.project_id,
        threshold: settings.production_confirm_threshold(),
        not_undoable,
        other_principal: reading.other_principal,
        large_read: Some(reads),
    };
    Err(refusal(
        stated(&judged, reading.statement),
        !context.given().texts().is_empty(),
    ))
}

/// The confirmations of `judged`, each with `statement` among its facts.
fn stated(judged: &Judged<'_>, statement: &[(StaticText, FactValue)]) -> Vec<Confirmation> {
    let mut wanted = judged.confirmations();
    for one in &mut wanted {
        one.facts.extend(statement.iter().cloned());
    }
    wanted
}

/// The whole documents of `wanted`, in their order: as given, or read now. When one read is not the
/// version the user loaded, nothing may be sent: the command ends as a refused commit does, with
/// both versions of each such document (FS-216, FS-218).
///
/// # Errors
///
/// The read's; [`DOCUMENT_CHANGED`].
pub(crate) async fn load(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    wanted: Vec<Wanted>,
) -> Result<Vec<Document>, Error> {
    let read = read_wanted(reach, database, &wanted)
        .await
        .map_err(|error| Reach::failed(&error))?;
    in_version(context, database, wanted, read).await
}

/// Whether a read that failed so would fail again however often it is made: the caller may not read
/// the document, or it arrived and cannot be read. A sign-in, a quota, the network, an answer that
/// is broken or not the service's, a server that gives none and an API that is off can all be put
/// right instead.
fn never_readable(error: &FirestoreError) -> bool {
    matches!(error, FirestoreError::Unreadable(unreadable) if unreadable.is_of_document())
        || error.refusal().is_some_and(|refusal| {
            matches!(
                refusal.kind(),
                RefusalKind::PermissionMissing | RefusalKind::RefusedUnnamed
            )
        })
}

/// The deletions of `wanted`, each with the document as [`load`] gives it. When the documents can
/// never be read ([`never_readable`]) the deletion can still be sent, on the version the user
/// loaded; what it deletes is not kept, which is asked first, with the cause that is added to
/// `statement` (JOB-130). An edit and an undo are made of what is read, so that theirs ends them.
///
/// # Errors
///
/// [`DOCUMENT_CHANGED`]; that of a read which can succeed another time.
pub(crate) async fn load_to_delete(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    wanted: Vec<Wanted>,
    statement: &mut Vec<(StaticText, FactValue)>,
) -> Result<Vec<Item>, Error> {
    let deletion = |path, before, unread| Item {
        path,
        change: Change::Delete,
        before,
        unread,
    };
    match read_wanted(reach, database, &wanted).await {
        Ok(read) => Ok(in_version(context, database, wanted, read)
            .await?
            .into_iter()
            .map(|before| deletion(before.path.clone(), Some(before), None))
            .collect()),
        Err(error) if !never_readable(&error) => Err(Reach::failed(&error)),
        Err(error) => {
            let error = Reach::failed(&error);
            statement.push((text!("cause"), error.code().text().into()));
            Ok(wanted
                .into_iter()
                .map(|one| {
                    let unread = one.loaded.is_none().then_some(one.update_time);
                    deletion(one.path, one.loaded, unread)
                })
                .collect())
        }
    }
}

/// The documents of `wanted`, those without one from `read`, each in the version it names.
async fn in_version(
    context: &Context,
    database: &FirestoreDatabase,
    wanted: Vec<Wanted>,
    read: ReadNow,
) -> Result<Vec<Document>, Error> {
    let gone_at = read.gone_at;
    let mut read = read.documents.into_iter();
    let mut documents = Vec::with_capacity(wanted.len());
    let mut changed = Vec::new();
    for one in wanted {
        let now = match one.loaded {
            Some(loaded) => Some(loaded),
            None => read.next().flatten(),
        };
        match now {
            Some(document) if document.update_time == Some(one.update_time) => {
                documents.push(document);
            }
            now => changed.push(versions(&one.path, None, now.as_ref(), database.name())),
        }
    }
    if changed.is_empty() {
        return Ok(documents);
    }
    let missing = changed.iter().filter(|one| one.now.is_none()).count();
    let mut error = document_changed(changed.len());
    if missing > 0 {
        error = error.with_fact(MISSING, missing);
    }
    Err(differ(context, (changed, gone_at), error).await)
}

/// Checks the document a write leaves (FS-093): every rule broken, at most 100 of them named with
/// their field paths as a partial result, before the error of the first.
pub(crate) async fn check(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    path: &DocumentPath,
    after: &Map,
) -> Result<(), Error> {
    let edition = context
        .local()
        .net()
        .firestore
        .edition(&reach.listings(), database.name().database());
    let found = validate_write(edition, database.name(), path, after);
    let Some(first) = found.listed().first() else {
        return Ok(());
    };
    let refused = Refused {
        path: path.format(),
        violations: found
            .listed()
            .iter()
            .map(|violation| ViolationView {
                field: match &violation.place {
                    firecraft_model::firestore::Place::Document => None,
                    firecraft_model::firestore::Place::Field(path) => Some(path.format()),
                },
                rule: rule_of(&violation.to_error()),
            })
            .collect(),
        more: count(found.unlisted()),
    };
    let error = first
        .to_error()
        .with_fact(text!("violations"), found.total());
    let _ = context.partial_result(&refused).await;
    Err(error)
}

fn rule_of(error: &Error) -> &'static str {
    match error.fact("rule") {
        Some(FactValue::Static(rule)) => rule.as_str(),
        _ => error.code().as_str(),
    }
}

/// The rules a write breaks (FS-093): a partial result, before the error that ends the command.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Refused {
    /// The document.
    pub path: String,
    /// The violations, in the order of its fields.
    pub violations: Vec<ViolationView>,
    /// How many more there are.
    pub more: u64,
}

/// One violation.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ViolationView {
    /// The field path; `None` for the document itself.
    pub field: Option<String>,
    /// The rule.
    pub rule: &'static str,
}

impl std::fmt::Debug for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refused")
            .field("violations", &self.violations)
            .field("more", &self.more)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ViolationView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViolationView")
            .field("rule", &self.rule)
            .finish_non_exhaustive()
    }
}

// ----- the confirmation ------------------------------------------------------------------------

/// Judges the confirmations of the change, and gives what they cover.
///
/// Where one is missing all of them are asked again, so that what is asked is said whole. The
/// `large_read` was judged before it was made ([`may_read`]); here it takes one text for itself, in
/// whichever way leaves an answer to all of the rest, so that the order of the texts says nothing.
fn confirmed(
    context: &Context,
    wanted: Vec<Confirmation>,
    large_read: Option<LargeRead>,
) -> Result<Vec<&'static str>, Error> {
    let Some(first) = wanted.first() else {
        return Ok(Vec::new());
    };
    let covers = first
        .facts
        .iter()
        .find(|(name, _)| *name == "covers")
        .map(|(_, value)| match value {
            FactValue::List(items) => items
                .iter()
                .filter_map(|item| match item {
                    firecraft_model::FactItem::Static(name) => Some(name.as_str()),
                    firecraft_model::FactItem::Unsigned(_) => None,
                })
                .collect(),
            _ => Vec::new(),
        })
        .unwrap_or_default();
    let question = refusal(wanted.clone(), !context.given().texts().is_empty());
    let of_change: Vec<Confirmation> = wanted
        .into_iter()
        .filter(|one| !matches!(one.text, ConfirmText::AtLeast(_)))
        .collect();
    if of_change.is_empty() {
        return Ok(covers);
    }
    let answers: Vec<Given> = match large_read {
        Some(read) => read.answered(context.given()).collect(),
        None => vec![context.given().clone()],
    };
    let shown = [StatedChange::cleared(&question)];
    let mut outdated = false;
    for given in &answers {
        match judge_change(of_change.clone(), &shown, given) {
            Ok(()) => return Ok(covers),
            Err(error) => outdated |= error.fact("outdated").is_some(),
        }
    }
    Err(if outdated {
        question.with_fact(text!("outdated"), true)
    } else {
        question
    })
}

// ----- the change ------------------------------------------------------------------------------

/// Refuses a change that has to keep a snapshot while this version does not use them as they are
/// stored. It says which family it is: without the capture the change can be made (JOB-136).
fn can_keep(store: &firecraft_store::Store) -> Result<(), Error> {
    store.unusable(UNDO_SNAPSHOTS.id()).map_or(Ok(()), |error| {
        let error = safety::log_unavailable(&error);
        Err(error.with_fact(text!("family"), text!("undo_snapshots")))
    })
}

/// Why no before-image is kept, whatever the change is.
fn capture_refused(context: &Context, settings: &Settings) -> Option<NotUndoable> {
    if context.local().below_root() {
        return Some(NotUndoable::Said(text!("below_root")));
    }
    if !settings.capture_known() {
        return Some(NotUndoable::Asked(text!("settings_unreadable")));
    }
    (!settings.data.capture()).then_some(NotUndoable::Said(text!("capture_off")))
}

/// Why `before`, the texts of the before-images, cannot be kept for the undo; `None` when they can
/// (JOB-130). `read` says whether each could be read.
async fn capture(
    context: &Context,
    settings: &Settings,
    store: &firecraft_store::Store,
    before: &[Option<String>],
    read: bool,
    undo_fits: bool,
) -> Result<Option<NotUndoable>, Error> {
    if let Some(refused) = capture_refused(context, settings) {
        return Ok(Some(refused));
    }
    if !read {
        return Ok(Some(NotUndoable::Asked(text!("capture_read_failed"))));
    }
    const MIB: u64 = 1024 * 1024;
    let (items, mib) = settings.data.capture_limits();
    let bytes = before
        .iter()
        .flatten()
        .fold(0_u64, |sum, text| sum.saturating_add(count(text.len())));
    if count(before.len()) > u64::from(items) {
        return Ok(Some(NotUndoable::Asked(text!("capture_items"))));
    }
    if bytes > u64::from(mib).saturating_mul(MIB) {
        return Ok(Some(NotUndoable::Asked(text!("capture_size"))));
    }
    if !undo_fits {
        return Ok(Some(NotUndoable::Asked(text!("undo_size"))));
    }
    // At 90% of its limit the store removes the snapshots of earlier changes (LOC-033). A record
    // holds the before-image as a JSON string, whose escapes can double it.
    let records = count(before.len()).saturating_add(1);
    let added = bytes
        .saturating_mul(2)
        .saturating_add(records.saturating_mul(RECORD_OVERHEAD));
    let limit = u64::from(settings.data.policy(settings.time_zone).size_limit_mib);
    let room = limit.saturating_mul(MIB).saturating_mul(9) / 10;
    if store.stored_bytes().await?.saturating_add(added) >= room {
        return Ok(Some(NotUndoable::Asked(text!("store_full"))));
    }
    Ok(None)
}

/// Whether the connection still reaches the same project in the same way as when the change was
/// prepared.
fn same_target(before: &ConnectionRecord, now: &ConnectionRecord) -> bool {
    before.project_id == now.project_id
        && before.project_number == now.project_number
        && before.method == now.method
        && before.credential == now.credential
        && before.principal == now.principal
        && before.emulators == now.emulators
}

/// What became of a commit.
struct Ended {
    result: Result<Applied, Error>,
    outcome: Outcome,
    counts: Counts,
    versions: Vec<Versions>,
    /// When those of them that are not there were not.
    gone_at: Option<Timestamp>,
}

struct Applied {
    update_times: Vec<Option<Timestamp>>,
    /// When the documents it deleted were not there.
    gone_at: Option<Timestamp>,
    settled: bool,
}

/// Sends the change of `plan`, as the module documentation says.
///
/// # Errors
///
/// `command.too_many_items` for a commit too large; [`CONNECTION_CHANGED`]; the safety policy's;
/// `command.confirmation_required`; [`crate::safety::LOG_UNAVAILABLE`]; and, once it is logged, why
/// the change was not made ([`DOCUMENT_CHANGED`], [`DOCUMENT_EXISTS`], [`DOCUMENT_DELETED`], the
/// service's refusal) or is not known to be ([`NOT_APPLIED`], [`OUTCOME_UNKNOWN`]).
pub(crate) async fn send(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    plan: Plan,
) -> Result<WriteOutput, Error> {
    let name = database.name();
    let edition = context
        .local()
        .net()
        .firestore
        .edition(&reach.listings(), name.database());
    let items = &plan.items;
    check_commit_size(edition, items.iter().map(|item| item.size(database)))?;
    let undo_fits = check_commit_size(edition, items.iter().map(Item::undo_size)).is_ok();
    let effect = items
        .iter()
        .map(Item::effect)
        .fold(plan.effect, |strongest, effect| strongest.max(effect));
    let paths: Vec<String> = items.iter().map(|item| item.path.format()).collect();
    let before: Vec<Option<String>> = items
        .iter()
        .map(|item| {
            let before = item.before.as_ref()?;
            Some(write_document(before, name, Style::Compact))
        })
        .collect();
    let writes: Vec<Write> = items.iter().map(Item::write).collect();

    // Everything from here to the entry is judged and written while the store is held.
    let mut slot = open(context)
        .await
        .map_err(|error| safety::log_unavailable(&error))?;
    let record = saved(&mut slot, reach.connection())?.record;
    // The last look before the entry is written and the change is sent, whatever led here.
    if !same_target(reach.record(), &record) {
        return Err(connection_changed());
    }
    check_place(context, &record)?;
    safety::writable(
        effect,
        Some(record.id.as_str()),
        Some(named_database(name.database())),
        &context.local().net().marks,
    )?;
    let store = slot.store()?;
    let (settings, _) = crate::commands::settings::load_or_unread(store).await?;
    let read = items.iter().all(|item| item.unread.is_none());
    let not_undoable = capture(context, &settings, store, &before, read, undo_fits).await?;
    // Said before anything is asked.
    if not_undoable.is_none() {
        can_keep(store)?;
    }
    let judged = Judged {
        effect,
        items: count(items.len()),
        item: paths.first().map_or("", String::as_str),
        production: record.environment == Environment::Production,
        project: &record.project_id,
        threshold: settings.production_confirm_threshold(),
        not_undoable,
        other_principal: plan.other_principal,
        large_read: plan.large_read.map(|read| read.items),
    };
    let confirmed = confirmed(context, stated(&judged, &plan.statement), plan.large_read)?;

    let rule = HashRule::CURRENT;
    let intended: Vec<Intended> = items.iter().map(|item| item.intended(rule, name)).collect();
    let keeps = not_undoable.is_none();
    let instance = context.local().instance(store)?;
    let snapshots = if keeps {
        paths
            .iter()
            .zip(before)
            .map(|(path, before)| UndoSnapshot {
                entry: 0,
                connection_id: record.id.clone(),
                database_id: Some(name.database().to_owned()),
                path: path.clone(),
                before,
            })
            .collect()
    } else {
        Vec::new()
    };
    // From here a cancel no longer drops the work (ARC-037).
    let kept = context.keep()?;
    let clock = &context.ports().clock;
    let entry = ActivityEntry {
        time: clock.now_utc().millis_since_epoch(),
        connection_id: record.id.clone(),
        connection_name: record.name.clone(),
        environment: record.environment,
        project_id: record.project_id.clone(),
        project_number: record.project_number.clone(),
        emulator: firestore_host(&record),
        database_id: Some(name.database().to_owned()),
        principal: record.principal.clone(),
        instance,
        command: plan.command.as_str().to_owned(),
        effect: match effect {
            Effect::Destructive => activity::Effect::Destructive,
            _ => activity::Effect::Write,
        },
        parameters: plan.parameters.clone().text(keeps),
        targets: paths.iter().take(MAX_TARGETS).cloned().collect(),
        target_count: count(paths.len()),
        snapshots: Vec::new(),
        intended: if keeps { intended.clone() } else { Vec::new() },
        hash_rule: keeps.then(|| u32::try_from(rule.number()).unwrap_or(u32::MAX)),
        outcome: None,
        counts: None,
        snapshots_removed: None,
        undoes: plan.undoes.as_ref().map(Restoring::entry),
    };
    let start_by = clock.monotonic().saturating_add(START_WITHIN);
    let (number, _) = activity::begin(store, entry, snapshots)
        .await
        .map_err(|error| safety::log_unavailable(&error))?;
    // The lock is asked itself: the task that waits for its loss may not have run yet.
    let lost = slot.lock_lost();
    drop(slot);
    context.local().changed(|changes| changes.activity = true);

    if lost || context.is_store_lost() {
        // Nothing has left: the entry stays without an outcome, which only its holder may write.
        return Err(safety::log_unavailable(
            &StoreState::HeldElsewhere.unavailable(),
        ));
    }
    let retrier = reach.retrier();
    let sent = commit(&retrier, database, &writes, start_by);
    let ended = match unless_store_lost(context, sent).await {
        Some(outcome) => settle(context, reach, database, &plan, outcome, &intended, keeps).await,
        None => Ended {
            result: Err(Error::new(Category::Conflict, OUTCOME_UNKNOWN)
                .with_fact(text!("cause"), STORE_LOST.text())),
            outcome: Outcome::Unknown,
            counts: Counts {
                unknown: count(items.len()),
                ..Counts::default()
            },
            versions: Vec::new(),
            gone_at: None,
        },
    };
    if ended.counts != Counts::default() {
        let paths: Vec<DocumentPath> = items.iter().map(|item| item.path.clone()).collect();
        reach.report(name.database(), counted_under(&paths), &ended.counts);
    }
    let outcome_logged = complete(context, number, &ended, &plan).await;
    drop(kept);
    context.local().changed(|changes| changes.activity = true);

    let applied = match ended.result {
        Ok(applied) => applied,
        Err(error) => {
            let error = super::look_up::with_entry(error, number);
            return Err(differ(context, (ended.versions, ended.gone_at), error).await);
        }
    };
    Ok(WriteOutput {
        entry: Some(number),
        documents: paths
            .into_iter()
            .zip(applied.update_times)
            .zip(items)
            .map(|((path, time), item)| WrittenDocument {
                path,
                gone_at: applied
                    .gone_at
                    .filter(|_| matches!(item.change, Change::Delete))
                    .map(Timestamp::format_rfc3339),
                read_again: time.is_none() && !matches!(item.change, Change::Delete),
                update_time: time.map(Timestamp::format_rfc3339),
            })
            .collect(),
        changed: count(items.len()),
        skipped: plan.skipped,
        settled: applied.settled,
        undoable: keeps,
        not_undoable: not_undoable.map(|why| why.reason().as_str()),
        confirmed,
        outcome_logged,
    })
}

/// What `sent` comes to, or `None`, and the request dropped, once this instance has lost the store
/// (ARC-045). An answer that is there already counts.
async fn unless_store_lost<T>(context: &Context, sent: impl Future<Output = T>) -> Option<T> {
    let mut sent = std::pin::pin!(sent);
    std::future::poll_fn(|task| match sent.as_mut().poll(task) {
        Poll::Ready(outcome) => Poll::Ready(Some(outcome)),
        Poll::Pending if context.is_store_lost() => Poll::Ready(None),
        Poll::Pending => Poll::Pending,
    })
    .await
}

/// Completes the entry with the outcome. One that cannot be written leaves the entry without an
/// outcome, "outcome unknown", which is true of what the log knows: a tab that lost the store
/// writes none (ARC-045).
async fn complete(context: &Context, number: u64, ended: &Ended, plan: &Plan) -> bool {
    if context.is_store_lost() {
        return false;
    }
    let items = count(plan.items.len());
    let counts = activity::Counts {
        changed: if ended.outcome == Outcome::Succeeded {
            items
        } else {
            0
        },
        failed: if matches!(ended.outcome, Outcome::Failed { .. }) {
            items
        } else {
            0
        },
        skipped: plan.skipped,
    };
    let completed = async {
        let mut slot = context.hold(StoreNeed::Open).await?;
        activity::complete(slot.store()?, number, ended.outcome.clone(), counts).await
    };
    match completed.await {
        Ok(written) => written,
        Err(error) => {
            context.ports().logger.log(
                Record::new(Level::Warn, text!("activity outcome not written")).with_error(&error),
            );
            false
        }
    }
}

/// The state of a document against a change of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// As the change intends it.
    Intended,
    /// As it was before.
    Before,
    /// Neither.
    Other,
}

impl State {
    /// The word for it in the versions of an undo.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Intended => "as_left",
            Self::Before => "as_before",
            Self::Other => "changed",
        }
    }
}

/// How the document `now` stands to a change from `before` to `intended` (JOB-260, JOB-132), with
/// `mask` for a change of some fields. `now` in the very version of `before` was not changed; what
/// is compared otherwise is the content, under `rule`.
pub(crate) fn state_of(
    rule: HashRule,
    path: &DocumentPath,
    now: Option<&Document>,
    before: Option<&Document>,
    intended: Option<&str>,
    mask: Option<&[FieldPath]>,
    database: &DatabaseName,
) -> State {
    if let (Some(now), Some(before)) = (now, before)
        && now.update_time.is_some()
        && now.update_time == before.update_time
    {
        return State::Before;
    }
    let is_intended = match (now, intended) {
        (None, None) => true,
        (Some(now), Some(intended)) => {
            mask.is_none_or(|mask| masks::fits(&now.fields, mask))
                && hash(rule, path, &now.fields, mask, database) == intended
        }
        _ => false,
    };
    if is_intended {
        return State::Intended;
    }
    let is_before = match (now, before) {
        (None, None) => true,
        (Some(now), Some(before)) => {
            hash(rule, path, &now.fields, None, database)
                == hash(rule, path, &before.fields, None, database)
        }
        _ => false,
    };
    if is_before {
        State::Before
    } else {
        State::Other
    }
}

/// What became of the commit of `plan`, from its `outcome` and, where that does not say it, from
/// reading the documents once. After a cancel nothing more is sent (ARC-037).
async fn settle(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    plan: &Plan,
    outcome: CommitOutcome,
    intended: &[Intended],
    captured: bool,
) -> Ended {
    let name = database.name();
    let paths: Vec<DocumentPath> = plan.items.iter().map(|item| item.path.clone()).collect();
    let failed = |error: Error, counts: Counts, versions: Vec<Versions>, gone_at| Ended {
        outcome: if error.category() == Category::Cancelled {
            Outcome::Cancelled
        } else {
            Outcome::Failed {
                category: error.category().as_str().to_owned(),
                code: error.code().as_str().to_owned(),
            }
        },
        result: Err(error),
        counts,
        versions,
        gone_at,
    };
    match outcome {
        CommitOutcome::Applied(committed) => Ended {
            outcome: Outcome::Succeeded,
            counts: committed.counts,
            result: Ok(Applied {
                update_times: committed.update_times,
                gone_at: Some(committed.commit_time),
                settled: false,
            }),
            versions: Vec::new(),
            gone_at: None,
        },
        CommitOutcome::NotApplied(error, counts) => {
            let refused = Reach::failed(&error);
            let may_differ = error.refusal().is_some()
                && matches!(
                    refused.category(),
                    Category::Conflict | Category::NotFound | Category::InvalidInput
                );
            if !may_differ || context.is_cancelled() {
                return failed(refused, counts, Vec::new(), None);
            }
            let Ok(now) = read(reach, database, &paths).await else {
                return failed(refused, counts, Vec::new(), None);
            };
            let changed: Vec<(&Item, Option<Document>)> = plan
                .items
                .iter()
                .zip(now.documents)
                .filter(|(item, now)| match (item.version(), now) {
                    (None, None) => false,
                    (Some(version), Some(now)) => now.update_time != Some(version),
                    _ => true,
                })
                .collect();
            if changed.is_empty() {
                return failed(refused, counts, Vec::new(), None);
            }
            let (error, versions) = conflict(plan, &changed, name);
            failed(error, counts, versions, now.gone_at)
        }
        CommitOutcome::Unknown(error, counts) => {
            let cause = error.error();
            let unknown = |versions: Vec<Versions>, gone_at, error: Error| Ended {
                result: Err(error),
                outcome: Outcome::Unknown,
                counts,
                versions,
                gone_at,
            };
            let not_known = Error::new(unsent_category(&cause), OUTCOME_UNKNOWN)
                .with_fact(text!("cause"), cause.code().text());
            if context.is_cancelled() {
                return unknown(Vec::new(), None, not_known);
            }
            let Ok(ReadNow {
                documents: now,
                gone_at,
            }) = read(reach, database, &paths).await
            else {
                return unknown(Vec::new(), None, not_known);
            };
            let states: Vec<State> = plan
                .items
                .iter()
                .zip(&now)
                .zip(intended)
                .map(|((item, now), intended)| {
                    state_of(
                        HashRule::CURRENT,
                        &item.path,
                        now.as_ref(),
                        item.before.as_ref(),
                        intended.sha256.as_deref(),
                        item.mask(),
                        name,
                    )
                })
                .collect();
            if states.iter().all(|state| *state == State::Intended) {
                let deletes = count(writes_that_delete(plan));
                return Ended {
                    outcome: Outcome::Succeeded,
                    counts: Counts {
                        writes: count(plan.items.len()).saturating_sub(deletes),
                        deletes,
                        ..Counts::default()
                    },
                    result: Ok(Applied {
                        // The time of a version that holds more than this change would let the
                        // next one write over what the caller has not seen.
                        update_times: plan
                            .items
                            .iter()
                            .zip(&now)
                            .map(|(item, now)| {
                                now.as_ref()
                                    .filter(|now| item.left(&now.fields, name))
                                    .and_then(|now| now.update_time)
                            })
                            .collect(),
                        gone_at,
                        settled: true,
                    }),
                    versions: Vec::new(),
                    gone_at: None,
                };
            }
            // Without a before-image an item in another state is unknown (JOB-260).
            if !captured {
                return unknown(Vec::new(), None, not_known);
            }
            if states.iter().all(|state| *state == State::Before) {
                let error = Error::new(unsent_category(&cause), NOT_APPLIED)
                    .with_fact(text!("cause"), cause.code().text());
                let counts = Counts {
                    failed: count(plan.items.len()),
                    ..Counts::default()
                };
                return failed(error, counts, Vec::new(), None);
            }
            let changed: Vec<(&Item, Option<Document>)> = plan
                .items
                .iter()
                .zip(now)
                .zip(&states)
                .filter(|(_, state)| **state != State::Intended)
                .map(|(pair, _)| pair)
                .collect();
            let (error, versions) = conflict(plan, &changed, name);
            unknown(versions, gone_at, error.with_fact(text!("settled"), true))
        }
    }
}

fn writes_that_delete(plan: &Plan) -> usize {
    plan.items
        .iter()
        .filter(|item| matches!(item.change, Change::Delete))
        .count()
}

/// The category of an outcome that is not known, from what left it so: never `Cancelled`, which
/// would say that nothing was sent (ARC-037).
fn unsent_category(cause: &Error) -> Category {
    match cause.category() {
        Category::Cancelled => Category::Network,
        category => category,
    }
}

/// The error of a change refused because of `changed`, and both versions of each. An undo gives
/// them as it does when it finds the change itself.
fn conflict(
    plan: &Plan,
    changed: &[(&Item, Option<Document>)],
    database: &DatabaseName,
) -> (Error, Vec<Versions>) {
    if let Some(restoring) = &plan.undoes {
        return restoring.raced(
            changed.iter().map(|(item, now)| (&item.path, now.as_ref())),
            database,
        );
    }
    let versions = changed
        .iter()
        .map(|(item, now)| versions(&item.path, item.before.as_ref(), now.as_ref(), database))
        .collect();
    let error = match (plan.items.as_slice(), changed) {
        ([item], [(_, now)]) => match (&item.change, now) {
            (Change::Create(_), Some(_)) => Error::new(Category::Conflict, DOCUMENT_EXISTS),
            (Change::Delete, None) => Error::new(Category::NotFound, DOCUMENT_DELETED),
            _ => document_changed(1),
        },
        _ => document_changed(changed.len()),
    };
    (error, versions)
}
