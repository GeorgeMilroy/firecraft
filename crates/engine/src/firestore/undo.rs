//! The undo of an activity entry (JOB-130 to JOB-134, JOB-139, JOB-140, SEC-056).
//!
//! [`prepare`] judges the entry from the local records alone, before anything is read or sent:
//! whether it can be undone ([`Undoable`]), whether its connection still reaches what it reached
//! then, whether its snapshots are its own, and the effect of undoing it (ARC-032). [`run`] then
//! reads the documents once and tells for each whether it is as the entry left it, as it was
//! before, or neither, and sends what is to be put back through [`super::writes::send`], as one
//! commit with the version just read as each document's precondition. A document that is neither is
//! put back only when the user decided so on the very version that is there ([`Shown`]). So an undo is itself logged
//! with its snapshots, and undoing it is the redo (JOB-134).

use std::collections::BTreeSet;
use std::time::Duration;

use firecraft_clients::firestore::FirestoreDatabase;
use firecraft_model::firestore::{DatabaseName, Document, DocumentPath, FieldPath, Map, Timestamp};
use firecraft_model::json::{self, Limits};
use firecraft_model::typed_json::{HashRule, read_document};
use firecraft_model::{Category, Effect, Error, ErrorCode, StaticText, UtcTime, error_code, text};
use firecraft_store::activity::{
    Activity, ActivityEntry, Intended, Outcome, SnapshotsRemoved, UndoSnapshot, UndoSnapshots,
};
use firecraft_store::records::{ConnectionRecord, Environment, RecordId};
use firecraft_store::{Found, RecordKey, Store};

use super::Reach;
use super::masks;
use super::writes::{
    Change, Item, Parameters, Plan, Reading, State, Versions, WriteOutput, check_place, differ,
    hash, may_read, read, send, state_of, text_json, versions,
};
use crate::command::Context;
use crate::commands::connections::{open, saved};
use crate::connections::emulators::firestore_host;
use crate::connections::view::parse_id;

/// There is no such entry on the connection.
pub const ENTRY_NOT_FOUND: ErrorCode = error_code!("activity.entry_not_found");
/// The entry cannot be undone; the fact `reason` says why (JOB-131).
pub const NOT_UNDOABLE: ErrorCode = error_code!("activity.not_undoable");
/// The change may still be running (JOB-132): the fact `wait_seconds` says for how long.
pub const UNDO_TOO_EARLY: ErrorCode = error_code!("activity.undo_too_early");
/// The connection is gone or no longer reaches what the entry changed (JOB-140).
pub const UNDO_TARGET_CHANGED: ErrorCode = error_code!("activity.undo_target_changed");
/// A snapshot is not that of the entry (JOB-139).
pub const UNDO_SNAPSHOT_MISMATCH: ErrorCode = error_code!("activity.undo_snapshot_mismatch");
/// A document changed since: both versions are given before the error, and nothing was written
/// (JOB-132).
pub const UNDO_CONFLICT: ErrorCode = error_code!("activity.undo_conflict");

/// How long after the time an entry without an outcome records its change may still run (JOB-132).
pub const SETTLES_AFTER: Duration = Duration::from_secs(160);

/// The command.
pub(crate) const UNDO: StaticText = text!("activity.undo");

// ----- whether an entry can be undone ----------------------------------------------------------

/// Whether an entry can be undone, by the records alone (JOB-131).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Undoable {
    Yes,
    No(StaticText),
}

/// The entries of the log from the newest back, as many as are asked for, with those whose change
/// is undone now. An undo comes after what it undoes, so all that undo an entry were read before it.
pub(crate) struct Back<'a> {
    store: &'a Store,
    /// Those not read yet, in order.
    numbers: Vec<u64>,
    /// The numbers of the entries whose change is undone now, by the entries read so far: each that
    /// a later undo undid, unless that undo was itself undone (JOB-134).
    pub(crate) undone: BTreeSet<u64>,
    /// How many could not be read so far (LOC-015).
    pub(crate) unreadable: u64,
}

/// How many entries are read from the store at once.
const READ_AT_ONCE: usize = 256;

impl<'a> Back<'a> {
    pub(crate) async fn new(store: &'a Store) -> Result<Self, Error> {
        Ok(Self {
            store,
            numbers: store.sequences::<Activity>().await?,
            undone: BTreeSet::new(),
            unreadable: 0,
        })
    }

    /// How many entries were not read yet.
    pub(crate) fn left(&self) -> usize {
        self.numbers.len()
    }

    /// The next entries, the newest first; none at the end.
    pub(crate) async fn next(&mut self) -> Result<Vec<(u64, ActivityEntry)>, Error> {
        let mut entries = Vec::new();
        while entries.is_empty() && !self.numbers.is_empty() {
            let from = self.numbers.len().saturating_sub(READ_AT_ONCE);
            let some = self.numbers.split_off(from);
            for (number, found) in self
                .store
                .numbered::<Activity>(&some)
                .await?
                .into_iter()
                .rev()
            {
                match found {
                    Found::Present(entry) => {
                        if let Some(of) = undoes_now(number, &entry, &self.undone) {
                            self.undone.insert(of);
                        }
                        entries.push((number, entry));
                    }
                    Found::Unreadable(_) => self.unreadable = self.unreadable.saturating_add(1),
                    Found::Missing => {}
                }
            }
        }
        Ok(entries)
    }

    /// The same as far back as the entry `number`, which is not read.
    pub(crate) async fn after(store: &'a Store, number: u64) -> Result<Self, Error> {
        Ok(Self {
            store,
            numbers: store.sequences_after::<Activity>(number).await?,
            undone: BTreeSet::new(),
            unreadable: 0,
        })
    }

    /// The entries whose change is undone now, as far back as the entry `number`.
    pub(crate) async fn undone_after(
        store: &'a Store,
        number: u64,
    ) -> Result<BTreeSet<u64>, Error> {
        let mut back = Self::after(store, number).await?;
        while !back.next().await?.is_empty() {}
        Ok(back.undone)
    }
}

/// The entry that `entry`, number `number`, undid, while that holds: given those that later ones
/// undid.
fn undoes_now(number: u64, entry: &ActivityEntry, undone: &BTreeSet<u64>) -> Option<u64> {
    let made = entry.outcome == Some(Outcome::Succeeded) && !undone.contains(&number);
    entry.undoes.filter(|_| made)
}

/// Whether `entry`, number `number`, can be undone.
pub(crate) fn undoable(
    number: u64,
    entry: &ActivityEntry,
    undone: &BTreeSet<u64>,
    below_root: bool,
) -> Undoable {
    if below_root {
        return Undoable::No(text!("below_root"));
    }
    let known = entry
        .hash_rule
        .is_none_or(|rule| HashRule::from_number(u64::from(rule)).is_ok());
    if !known {
        return Undoable::No(text!("rule_unknown"));
    }
    if undone.contains(&number) {
        return Undoable::No(text!("already_undone"));
    }
    match &entry.outcome {
        Some(Outcome::Cancelled) => return Undoable::No(text!("not_applied")),
        // One that was still as before when it was read may have been applied since (JOB-132).
        Some(Outcome::Failed { code, .. }) if code != super::writes::NOT_APPLIED.as_str() => {
            return Undoable::No(text!("not_applied"));
        }
        _ => {}
    }
    match entry.snapshots_removed {
        Some(SnapshotsRemoved::Expired) => return Undoable::No(text!("expired")),
        Some(SnapshotsRemoved::Deleted) => return Undoable::No(text!("deleted")),
        None => {}
    }
    if entry.snapshots.is_empty() || entry.intended.is_empty() {
        return Undoable::No(text!("not_captured"));
    }
    Undoable::Yes
}

/// How much longer an entry without an outcome waits before it is settled for undo (JOB-132). It is
/// so for any such entry, this instance's too: its change may be the one still running.
fn waits(entry: &ActivityEntry, now: UtcTime) -> Option<u64> {
    if entry.outcome.is_some() {
        return None;
    }
    let settles = i64::try_from(SETTLES_AFTER.as_millis()).unwrap_or(i64::MAX);
    let left = entry
        .time
        .saturating_add(settles)
        .saturating_sub(now.millis_since_epoch());
    u64::try_from(left)
        .ok()
        .filter(|left| *left > 0)
        .map(|left| left.div_ceil(1_000))
}

// ----- from the records ------------------------------------------------------------------------

/// One document of an entry, from its records.
pub(crate) struct Recorded {
    pub(crate) path: DocumentPath,
    /// Its earlier version is still kept: `before` says nothing otherwise.
    kept: bool,
    pub(super) before: Option<Document>,
    /// The hash of the state the change left, `None` for a deletion.
    pub(super) intended: Option<String>,
    /// The fields the change wrote; `None` when the entry names none, as that of a creation and of a
    /// deletion.
    pub(super) mask: Option<Vec<FieldPath>>,
}

impl Recorded {
    /// How the document `now` stands to the change (JOB-132); `None` where its earlier version is
    /// gone and it is not as the change left it, since nothing says then what it was before.
    pub(super) fn state(
        &self,
        rule: HashRule,
        now: Option<&Document>,
        database: &DatabaseName,
    ) -> Option<State> {
        let state = state_of(
            rule,
            &self.path,
            now,
            self.before.as_ref(),
            self.intended.as_deref(),
            self.mask.as_deref(),
            database,
        );
        if state == State::Intended {
            return Some(state);
        }
        if !self.kept {
            return None;
        }
        if state == State::Other && self.fields_as_before(rule, now, database) {
            return Some(State::Before);
        }
        Some(state)
    }

    /// Whether every field the change wrote is in `now` as it was before it: nothing of the change
    /// is left then, whatever others wrote beside it (JOB-132). Never so where the entry names no
    /// fields, or fields inside what was no map: such a change took more than its fields say.
    fn fields_as_before(
        &self,
        rule: HashRule,
        now: Option<&Document>,
        database: &DatabaseName,
    ) -> bool {
        let (Some(before), Some(now), Some(mask)) = (&self.before, now, self.mask.as_deref())
        else {
            return false;
        };
        let of = |fields: &Map| hash(rule, &self.path, fields, Some(mask), database);
        !mask.is_empty()
            && masks::fits(&before.fields, mask)
            && of(&before.fields) == of(&now.fields)
    }
}

/// An entry ready to be undone.
pub(crate) struct Prepared {
    number: u64,
    entry: ActivityEntry,
    rule: HashRule,
    recorded: Vec<Recorded>,
    /// The effect of the undo, by the records (ARC-032).
    effect: Effect,
    other_principal: bool,
}

fn target_changed(what: StaticText) -> Error {
    Error::new(Category::Conflict, UNDO_TARGET_CHANGED).with_fact(text!("changed"), what)
}

/// The refusal of an undo through a connection that is no longer saved (JOB-140).
pub(crate) fn connection_gone() -> Error {
    target_changed(text!("connection"))
}

fn mismatch() -> Error {
    Error::new(Category::Conflict, UNDO_SNAPSHOT_MISMATCH)
}

/// Refuses an undo on a connection that no longer reaches what the entry changed (JOB-140).
pub(super) fn same_target(
    entry: &ActivityEntry,
    database: &str,
    record: &ConnectionRecord,
    context: &Context,
) -> Result<(), Error> {
    if record.project_id != entry.project_id {
        return Err(target_changed(text!("project")));
    }
    if let (Some(then), Some(now)) = (&entry.project_number, &record.project_number)
        && then != now
    {
        return Err(target_changed(text!("project_number")));
    }
    // An import can turn an emulator's connection into a real project's, or the reverse, under the
    // same ID and with the same project ID.
    let local = |environment: Environment| environment == Environment::Local;
    if local(entry.environment) != local(record.environment) {
        return Err(target_changed(text!("emulator")));
    }
    // Another emulator can serve the same project ID. An entry from before the address was kept
    // names none, and is held by the version of each document alone.
    if entry.emulator.is_some() && entry.emulator != firestore_host(record) {
        return Err(target_changed(text!("emulator_address")));
    }
    // One added by hand is offered whatever a listing names (CON-104).
    let by_hand = record.added_resources.iter().any(|resource| {
        resource.kind == firecraft_store::records::ResourceKind::FirestoreDatabase
            && resource.name == database
    });
    let session = &context.local().net().firestore;
    if !by_hand && session.is_gone(&super::ListingsOf::of(record), database) {
        return Err(target_changed(text!("database")));
    }
    Ok(())
}

/// Refuses to judge an entry whose change may still run (JOB-132).
pub(super) fn too_early(entry: &ActivityEntry, context: &Context) -> Result<(), Error> {
    let Some(seconds) = waits(entry, context.ports().clock.now_utc()) else {
        return Ok(());
    };
    Err(Error::new(Category::Conflict, UNDO_TOO_EARLY)
        .with_fact(text!("reason"), text!("outcome_not_known_yet"))
        .with_fact(text!("wait_seconds"), seconds))
}

/// The earlier version of an item, checked against what `entry` names of it (JOB-139).
async fn earlier(
    store: &Store,
    (number, entry): (u64, &ActivityEntry),
    (snapshot, intended): (u64, &Intended),
    this: &DatabaseName,
) -> Result<Option<Document>, Error> {
    let key = RecordKey::Sequence(snapshot);
    let Found::Present(kept) = store.get::<UndoSnapshots>(&key).await? else {
        return Err(mismatch());
    };
    let UndoSnapshot {
        entry: of,
        connection_id,
        database_id,
        path,
        before,
    } = kept;
    if of != number
        || connection_id != entry.connection_id
        || database_id != entry.database_id
        || path != intended.path
    {
        return Err(mismatch());
    }
    let limits = Limits {
        max_bytes: usize::MAX,
        max_depth: usize::MAX,
    };
    before
        .map(|text| read_document(text.as_bytes(), limits, this))
        .transpose()
        .map_err(|_| mismatch())
}

/// The documents of `entry`, each with its earlier version while those are kept. Below the root of
/// the origin none is read (SEC-079).
pub(crate) async fn recorded(
    store: &Store,
    number: u64,
    entry: &ActivityEntry,
    this: &DatabaseName,
    below_root: bool,
) -> Result<Vec<Recorded>, Error> {
    let kept = entry.keeps_snapshots() && !below_root;
    if kept && entry.snapshots.len() != entry.intended.len() {
        return Err(mismatch());
    }
    let mut recorded = Vec::with_capacity(entry.intended.len());
    for (index, intended) in entry.intended.iter().enumerate() {
        let before = match entry.snapshots.get(index).filter(|_| kept) {
            Some(snapshot) => earlier(store, (number, entry), (*snapshot, intended), this).await?,
            None => None,
        };
        let path = DocumentPath::from_text(&intended.path).ok_or_else(mismatch)?;
        if before.as_ref().is_some_and(|before| before.path != path) {
            return Err(mismatch());
        }
        let mask = intended
            .mask
            .as_ref()
            .map(|mask| {
                mask.iter()
                    .map(|path| FieldPath::parse(path).map_err(|_| mismatch()))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?;
        recorded.push(Recorded {
            path,
            kept,
            before,
            intended: intended.sha256.clone(),
            mask,
        });
    }
    Ok(recorded)
}

/// The effect of putting `recorded` back: `write` only when it recreates what is absent, a document
/// that was deleted or fields that were removed (spec 011, section 9).
fn effect_of(rule: HashRule, recorded: &[Recorded], this: &FirestoreDatabase) -> Effect {
    let recreates = recorded.iter().all(|one| {
        match (&one.before, &one.intended, &one.mask) {
            (Some(_), None, _) => true,
            // The change left none of the fields it named: it removed them all.
            (Some(_), Some(intended), Some(mask)) => {
                *intended == hash(rule, &one.path, &Map::new(), Some(mask), this.name())
            }
            _ => false,
        }
    });
    if recreates {
        Effect::Write
    } else {
        Effect::Destructive
    }
}

/// Judges the undo of the entry `number` of `connection` and `database`, from the local records.
///
/// # Errors
///
/// `connections.changed_meanwhile`; [`ENTRY_NOT_FOUND`]; [`UNDO_TARGET_CHANGED`]; `activity.undo_rule_unknown`; [`NOT_UNDOABLE`];
/// [`UNDO_TOO_EARLY`]; [`UNDO_SNAPSHOT_MISMATCH`].
pub(crate) async fn prepare(
    context: &Context,
    connection: &str,
    database: &str,
    number: u64,
) -> Result<Prepared, Error> {
    let id = parse_id(connection)?;
    let mut slot = open(context)
        .await
        .map_err(|error| crate::safety::log_unavailable(&error))?;
    let entry = entry_in(slot.store()?, &id, database, number).await?;
    let record = saved(&mut slot, &id).map_err(|_| connection_gone())?.record;
    // Before the entry is held against the connection: that it leads elsewhere for a while is no
    // reason for this entry never to be undone.
    check_place(context, &record)?;
    same_target(&entry, database, &record, context)?;
    let rule = HashRule::from_number(
        entry
            .hash_rule
            .map_or(HashRule::CURRENT.number(), u64::from),
    )?;
    let below_root = context.local().below_root();
    let undone = Back::undone_after(slot.store()?, number).await?;
    if let Undoable::No(reason) = undoable(number, &entry, &undone, below_root) {
        return Err(
            Error::new(Category::Unsupported, NOT_UNDOABLE).with_fact(text!("reason"), reason)
        );
    }
    too_early(&entry, context)?;
    let this = FirestoreDatabase::new(
        &firecraft_clients::ProjectId::parse(&record.project_id)?,
        database,
        firecraft_clients::firestore::Destination::Google,
    )?;
    let recorded = recorded(slot.store()?, number, &entry, this.name(), below_root).await?;
    Ok(Prepared {
        effect: effect_of(rule, &recorded, &this),
        other_principal: entry.principal != record.principal,
        number,
        rule,
        recorded,
        entry,
    })
}

// ----- the undo --------------------------------------------------------------------------------

/// What an undo did.
pub(crate) enum Undone {
    /// The documents were put back.
    Restored(WriteOutput),
    /// Every document is as it was before the change: there was nothing to undo (JOB-132).
    NothingToUndo,
}

/// A document to restore though it changed since: the user's decision, and the version they were
/// shown when they took it (JOB-132, SEC-056).
pub(crate) struct Shown {
    pub(crate) path: DocumentPath,
    /// Its update time; `None` when there was no document.
    pub(crate) update_time: Option<Timestamp>,
}

impl Shown {
    /// Whether `now` is the version the user was shown.
    fn is(&self, now: Option<&Document>) -> bool {
        match (now, self.update_time) {
            (None, None) => true,
            (Some(now), Some(shown)) => now.update_time == Some(shown),
            _ => false,
        }
    }
}

/// How the user's decision stands to the version of a document there is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    /// The call names no version of it.
    None,
    /// It names another version.
    Stale,
    /// It names this one.
    Current,
}

impl Decision {
    const fn text(self) -> StaticText {
        match self {
            Self::None => text!("none"),
            Self::Stale => STALE,
            Self::Current => text!("current"),
        }
    }
}

/// The word for [`Decision::Stale`], also the fact that counts them.
const STALE: StaticText = text!("stale");

/// What an undo makes of a document as it is now.
struct Judgement {
    state: State,
    decision: Decision,
    /// Why it cannot be put back whatever the user decides (JOB-133).
    not_restorable: Option<StaticText>,
}

impl Judgement {
    /// Whether the document keeps the undo from being made (JOB-132).
    fn conflicts(&self) -> bool {
        match self.state {
            State::Before => false,
            State::Intended => self.not_restorable.is_some(),
            State::Other => self.not_restorable.is_some() || self.decision != Decision::Current,
        }
    }
}

/// What an undo puts back, and what the user decided about it: kept to the end of the undo, so that
/// a document found changed when the commit is refused, or when its outcome is settled, is judged
/// and shown as one found changed by the undo's own read.
pub(crate) struct Restoring {
    entry: u64,
    rule: HashRule,
    recorded: Vec<Recorded>,
    anyway: Vec<Shown>,
}

impl Restoring {
    /// The number of the entry it undoes.
    pub(crate) const fn entry(&self) -> u64 {
        self.entry
    }

    fn judge(&self, one: &Recorded, now: Option<&Document>, database: &DatabaseName) -> Judgement {
        let state = one.state(self.rule, now, database).unwrap_or(State::Other);
        let decision = match self.anyway.iter().find(|shown| shown.path == one.path) {
            None => Decision::None,
            Some(shown) if shown.is(now) => Decision::Current,
            Some(_) => Decision::Stale,
        };
        let not_restorable = match (&one.before, now, &one.mask) {
            // A field of the change is now inside a value that is no map. To set it would take that
            // value away, which the change did not write.
            (Some(_), Some(now), Some(mask))
                if state != State::Before && !masks::fits(&now.fields, mask) =>
            {
                Some(text!("parent_not_a_map"))
            }
            // An entry that does not say which fields the change wrote is undone on what the change
            // left and on nothing else: what others wrote since could not be told from it.
            (Some(_), Some(_), None) if one.intended.is_some() && state == State::Other => {
                Some(text!("fields_not_recorded"))
            }
            _ => None,
        };
        Judgement {
            state,
            decision,
            not_restorable,
        }
    }

    /// Both versions of `one`, judged as `judgement`: what would be restored, and what is there.
    fn versions(
        one: &Recorded,
        now: Option<&Document>,
        judgement: &Judgement,
        database: &DatabaseName,
    ) -> Versions {
        Versions {
            not_restorable: judgement.not_restorable.map(StaticText::as_str),
            decision: Some(judgement.decision.text().as_str()),
            state: Some(judgement.state.name()),
            ..versions(&one.path, one.before.as_ref(), now, database)
        }
    }

    /// The error and the versions of an undo whose commit was not applied as sent, with the
    /// documents `changed` as they are now. Those that would end the undo again are named; where
    /// none would, all of them.
    pub(crate) fn raced<'a>(
        &self,
        changed: impl Iterator<Item = (&'a DocumentPath, Option<&'a Document>)>,
        database: &DatabaseName,
    ) -> (Error, Vec<Versions>) {
        let judged: Vec<_> = changed
            .filter_map(|(path, now)| {
                let one = self.recorded.iter().find(|one| one.path == *path)?;
                Some((one, now, self.judge(one, now, database)))
            })
            .collect();
        let any = judged.iter().any(|(.., judgement)| judgement.conflicts());
        let versions: Vec<Versions> = judged
            .iter()
            .filter(|(.., judgement)| !any || judgement.conflicts())
            .map(|(one, now, judgement)| Self::versions(one, *now, judgement, database))
            .collect();
        (conflict(&versions), versions)
    }
}

/// The error of an undo that the documents of `versions` keep from being made.
fn conflict(versions: &[Versions]) -> Error {
    let count = |of: &dyn Fn(&Versions) -> bool| versions.iter().filter(|one| of(one)).count();
    let mut error =
        Error::new(Category::Conflict, UNDO_CONFLICT).with_fact(text!("documents"), versions.len());
    let never = count(&|one| one.not_restorable.is_some());
    if never > 0 {
        error = error.with_fact(text!("not_restorable"), never);
    }
    let stale = count(&|one| one.decision == Some(STALE.as_str()));
    if stale > 0 {
        error = error.with_fact(STALE, stale);
    }
    error
}

/// The change that puts `one` back, given the document `now`; `None` when it is as before. Where
/// [`Judgement::not_restorable`] says why not, there is none to be made.
fn put_back(one: &Recorded, now: Option<Document>) -> Option<Item> {
    let change = match (&one.before, &now) {
        (None, None) => return None,
        (None, Some(_)) => Change::Delete,
        (Some(before), None) => Change::Create(before.fields.clone()),
        (Some(before), Some(now)) => match &one.mask {
            Some(mask) => {
                let (after, mask) = masks::restored(&before.fields, &now.fields, mask);
                let mask = masks::changed(&now.fields, &after, mask);
                if mask.is_empty() {
                    return None;
                }
                Change::Edit { after, mask }
            }
            // A deletion, whose document is there again: the user decided on that version, and what
            // was deleted takes its place. Or a change that does not name its fields, on exactly
            // what it left ([`Restoring::judge`]).
            None => Change::overwrite(&now.fields, before.fields.clone())?,
        },
    };
    Some(Item {
        path: one.path.clone(),
        change,
        before: now,
        unread: None,
    })
}

/// Undoes what `prepared` holds. `anyway` names the documents to restore though they changed since,
/// each in the version the user was shown: one that changed again is a conflict again (SEC-056).
///
/// # Errors
///
/// [`UNDO_CONFLICT`], after both versions; those of [`send`].
pub(crate) async fn run(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    prepared: Prepared,
    anyway: Vec<Shown>,
) -> Result<Undone, Error> {
    let Prepared {
        number,
        entry,
        rule,
        recorded,
        effect,
        other_principal,
    } = prepared;
    if anyway
        .iter()
        .any(|shown| !recorded.iter().any(|one| one.path == shown.path))
    {
        return Err(masks::invalid(text!("document_not_in_entry")));
    }
    // Restoring over a later change replaces what somebody else wrote.
    let effect = if anyway.is_empty() {
        effect
    } else {
        Effect::Destructive
    };
    // The connection may have changed since the entry was judged; `send` judges it once more.
    same_target(&entry, database.name().database(), reach.record(), context)?;
    let paths: Vec<DocumentPath> = recorded.iter().map(|one| one.path.clone()).collect();
    let large_read = may_read(
        context,
        reach,
        &Reading {
            reads: u64::try_from(paths.len()).unwrap_or(u64::MAX),
            effect,
            paths: paths.iter().collect(),
            other_principal,
            statement: &[],
        },
    )
    .await?;
    let restoring = Restoring {
        entry: number,
        rule,
        recorded,
        anyway,
    };
    let now = read(reach, database, &paths).await?;
    let mut items = Vec::new();
    let mut conflicts: Vec<Versions> = Vec::new();
    for (one, now) in restoring.recorded.iter().zip(now.documents) {
        let judgement = restoring.judge(one, now.as_ref(), database.name());
        if judgement.conflicts() {
            conflicts.push(Restoring::versions(
                one,
                now.as_ref(),
                &judgement,
                database.name(),
            ));
        } else if judgement.state != State::Before {
            items.extend(put_back(one, now));
        }
    }
    if !conflicts.is_empty() {
        let error = conflict(&conflicts);
        return Err(differ(context, (conflicts, now.gone_at), error).await);
    }
    if items.is_empty() {
        return Ok(Undone::NothingToUndo);
    }
    let mut parameters = Parameters::of(entry.connection_id.as_str(), database.name().database())
        .with("entry", json::Value::Number(json::Number::from_u64(number)));
    if !restoring.anyway.is_empty() {
        let shown = restoring.anyway.iter().map(|shown| {
            let time = shown
                .update_time
                .map_or(json::Value::Null, |time| text_json(&time.format_rfc3339()));
            json::Value::Object(vec![
                (String::from("path"), text_json(&shown.path.format())),
                (String::from("update_time"), time),
            ])
        });
        parameters = parameters.with("restore_anyway", json::Value::Array(shown.collect()));
    }
    let plan = Plan {
        command: UNDO,
        effect,
        items,
        skipped: 0,
        parameters,
        undoes: Some(restoring),
        other_principal,
        large_read,
        statement: Vec::new(),
    };
    send(context, reach, database, plan)
        .await
        .map(Undone::Restored)
}

/// The entry `number`, whatever its connection.
pub(crate) async fn entry_of(store: &Store, number: u64) -> Result<ActivityEntry, Error> {
    match store.get::<Activity>(&RecordKey::Sequence(number)).await? {
        Found::Present(entry) => Ok(entry),
        Found::Unreadable(_) => Err(Error::new(
            Category::Conflict,
            firecraft_store::errors::RECORD_UNREADABLE,
        )),
        Found::Missing => Err(Error::new(Category::NotFound, ENTRY_NOT_FOUND)),
    }
}

/// The entry `number`, when it is one of `connection` and `database`.
///
/// # Errors
///
/// As [`entry_of`]; [`ENTRY_NOT_FOUND`] for one of another connection or database.
pub(crate) async fn entry_in(
    store: &Store,
    connection: &RecordId,
    database: &str,
    number: u64,
) -> Result<ActivityEntry, Error> {
    let entry = entry_of(store, number).await?;
    if entry.connection_id == *connection && entry.database_id.as_deref() == Some(database) {
        Ok(entry)
    } else {
        Err(Error::new(Category::NotFound, ENTRY_NOT_FOUND))
    }
}
