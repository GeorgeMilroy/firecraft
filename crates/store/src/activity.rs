//! The records of the `activity` and `undo_snapshots` families (spec 004, section 2; JOB-120,
//! JOB-130, JOB-139), at schema version 1, and the operations their users call: an entry begun
//! with its snapshots in one batch, completed with its outcome, and marked when its snapshots go.
//!
//! Both families are read in order (LOC-063). An entry names the sequence numbers of its own
//! snapshots, and each snapshot the sequence number of its entry, so that the numbers of both
//! families are chosen inside the one call that writes them ([`begin`], LOC-072). Both hold
//! remote data (spec 004 marks them **Yes**): a parameter value, a path, a before-image. None of
//! it is shown by a `Debug` form here (SEC-040, SEC-091). A member that holds values of remote
//! data holds them as JSON text, as the model's writer writes it, never as a parsed value: the
//! token of a number is kept as it was written.

use std::fmt;

use firecraft_model::Error;
use serde::{Deserialize, Serialize};

use crate::family::{ACTIVITY, Family, FamilySpec, UNDO_SNAPSHOTS};
use crate::records::{EmulatorHost, Environment, ProjectNumber, RecordId};
use crate::store::{Change, Found, RecordKey, Store};

/// The computed effect of the invocation an entry records (ARC-032): only `write` and
/// `destructive` invocations are recorded (JOB-120).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    /// A write.
    Write,
    /// A destructive change.
    Destructive,
}

/// How an invocation ended (JOB-120, JOB-260).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Outcome {
    /// Every item was changed as intended.
    Succeeded,
    /// It failed, with the error's category and code.
    Failed {
        /// The error's category, as `Category::as_str` names it.
        category: String,
        /// The error's stable code.
        code: String,
    },
    /// The user cancelled it.
    Cancelled,
    /// Whether the change was made is not known (JOB-260).
    Unknown,
}

impl fmt::Debug for Outcome {
    // A category and a code are fixed in the source; they are shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Succeeded => f.write_str("Succeeded"),
            Self::Failed { category, code } => write!(f, "Failed({category}, {code})"),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Unknown => f.write_str("Unknown"),
        }
    }
}

/// The counts of items an invocation changed, failed and skipped (JOB-120).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Counts {
    /// Items changed.
    pub changed: u64,
    /// Items that failed.
    pub failed: u64,
    /// Items skipped.
    pub skipped: u64,
}

/// What the invocation intends to leave of one item (JOB-120): the SHA-256 of the canonical
/// form (JOB-262) of the state it intends, or that it intends the item to be absent.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Intended {
    /// The item's path.
    pub path: String,
    /// The hash as 64 lower-case hexadecimal digits; `None` when the item is to be absent.
    pub sha256: Option<String>,
    /// The field paths the change wrote, each as an update mask writes it (KC-480): those of a
    /// masked update, and of an overwrite those that differ from what was there. The hash covers
    /// those fields alone, and the undo restores those alone (JOB-133). `None` when the hash is of
    /// the whole item, as for one that was created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Vec<String>>,
}

impl fmt::Debug for Intended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Intended")
            .field("path", &"<path>")
            .field("absent", &self.sha256.is_none())
            .field("masked", &self.mask.is_some())
            .finish()
    }
}

/// Why an entry's snapshots are gone before the entry (JOB-139, JOB-131).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapshotsRemoved {
    /// Removed by retention (LOC-032) or by the size limit (LOC-033).
    Expired,
    /// Removed by the user: by clearing them, by turning capture off (JOB-136) or by removing
    /// the connection (CON-136).
    Deleted,
}

/// A record of the `activity` family (JOB-120): what an invocation whose computed effect is
/// `write` or `destructive` changed, where, when, by which credential, with what outcome.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivityEntry {
    /// When the batch that writes the entry was written, in milliseconds since the Unix epoch.
    pub time: i64,
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The connection's name.
    pub connection_name: String,
    /// The connection's environment tag.
    pub environment: Environment,
    /// Its project ID.
    pub project_id: String,
    /// Its project number, once known (CON-040).
    pub project_number: Option<ProjectNumber>,
    /// The emulator that it was sent to (JOB-140); `None` for the real project, and in an entry
    /// that was written before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emulator: Option<EmulatorHost>,
    /// The database ID (JOB-140); `None` for a command that names no database.
    pub database_id: Option<String>,
    /// The principal as SEC-009 shows it; `None` where it is not known ("Unknown").
    pub principal: Option<String>,
    /// The instance that began it: on desktop and in the CLI 32 lower-case hexadecimal digits,
    /// on the web the epoch the tab holds, in decimal.
    pub instance: String,
    /// The command ID.
    pub command: String,
    /// The computed effect.
    pub effect: Effect,
    /// The parameters, without any field marked secret, cut at 4 KiB, as the caller prepared
    /// them (JOB-120): JSON text, as the model's writer writes it, so that every number keeps
    /// its exact token.
    pub parameters: String,
    /// Its targets, at most 1,000 paths.
    pub targets: Vec<String>,
    /// How many targets it had in all, which may be more than `targets` lists.
    pub target_count: u64,
    /// The sequence numbers of its snapshots in `undo_snapshots`; empty when none was captured.
    pub snapshots: Vec<u64>,
    /// For each item, the state it intends to leave (JOB-120); empty for an entry that is not
    /// undoable.
    pub intended: Vec<Intended>,
    /// The number of the rule of JOB-262 its hashes were taken under; `None` without hashes.
    pub hash_rule: Option<u32>,
    /// The outcome; `None` until the entry is completed. An entry left without one by a crash
    /// is shown as "outcome unknown".
    pub outcome: Option<Outcome>,
    /// The counts of items changed, failed and skipped, once completed.
    pub counts: Option<Counts>,
    /// Why its snapshots are gone, once they are, before the entry (JOB-139).
    pub snapshots_removed: Option<SnapshotsRemoved>,
    /// For an undo, the number of the entry it undoes, from which that entry tells whether it was
    /// undone already (JOB-131).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes: Option<u64>,
}

impl fmt::Debug for ActivityEntry {
    // Names, project IDs, parameters and paths are kept out (SEC-040, SEC-091).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivityEntry")
            .field("time", &self.time)
            .field("connection_id", &self.connection_id)
            .field("environment", &self.environment)
            .field("effect", &self.effect)
            .field("target_count", &self.target_count)
            .field("snapshots", &self.snapshots.len())
            .field("outcome", &self.outcome)
            .field("counts", &self.counts)
            .field("snapshots_removed", &self.snapshots_removed)
            .finish_non_exhaustive()
    }
}

impl ActivityEntry {
    /// Whether it names snapshots that are still kept: it names at least one, and none of them
    /// was marked removed (JOB-139). Below the root of the origin only an entry without kept
    /// snapshots is deleted by retention, and counted alone (SEC-079).
    #[must_use]
    pub fn keeps_snapshots(&self) -> bool {
        !self.snapshots.is_empty() && self.snapshots_removed.is_none()
    }
}

/// A record of the `undo_snapshots` family (JOB-130, JOB-139): the state of one item before an
/// invocation changed it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UndoSnapshot {
    /// The sequence number of its activity entry.
    pub entry: u64,
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The database ID; `None` for a service without databases.
    pub database_id: Option<String>,
    /// The item's path.
    pub path: String,
    /// The whole before-image as the text of its Typed JSON with its update time (JOB-041),
    /// as the model's writer writes it, so that every number keeps its exact token; `None` when
    /// the item did not exist.
    pub before: Option<String>,
}

impl fmt::Debug for UndoSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UndoSnapshot")
            .field("entry", &self.entry)
            .field("connection_id", &self.connection_id)
            .field("existed", &self.before.is_some())
            .finish_non_exhaustive()
    }
}

/// The `activity` family.
#[derive(Debug)]
pub enum Activity {}

impl Family for Activity {
    const SPEC: FamilySpec = ACTIVITY;
    type Record = ActivityEntry;
}

/// The `undo_snapshots` family.
#[derive(Debug)]
pub enum UndoSnapshots {}

impl Family for UndoSnapshots {
    const SPEC: FamilySpec = UNDO_SNAPSHOTS;
    type Record = UndoSnapshot;
}

/// Writes `entry` to `activity` and `snapshots` to `undo_snapshots` in one batch (SEC-055,
/// JOB-130), the numbers of both chosen inside the call (LOC-072): the entry is given the
/// numbers of its snapshots in `snapshots`, and each snapshot the entry's number in `entry`,
/// whatever the caller put there. Returns the entry's number and its snapshots' numbers. Without
/// `snapshots` it is written also while `undo_snapshots` cannot be used (LOC-023).
///
/// # Errors
///
/// As [`Store::append_linked`].
pub async fn begin(
    store: &mut Store,
    entry: ActivityEntry,
    snapshots: Vec<UndoSnapshot>,
) -> Result<(u64, Vec<u64>), Error> {
    store
        .append_linked::<Activity, UndoSnapshots>(
            entry,
            snapshots,
            |number, numbers, entry, snapshots| {
                entry.snapshots = numbers.to_vec();
                for snapshot in snapshots {
                    snapshot.entry = number;
                }
            },
        )
        .await
}

/// Completes the entry `number` with its outcome and counts, in one batch (JOB-120). Returns
/// whether the entry was there: one deleted meanwhile, by retention or by the user, is not
/// written again.
///
/// # Errors
///
/// The store's error; a record that cannot be read is left as it is.
pub async fn complete(
    store: &mut Store,
    number: u64,
    outcome: Outcome,
    counts: Counts,
) -> Result<bool, Error> {
    let key = RecordKey::Sequence(number);
    let Found::Present(mut entry) = store.get::<Activity>(&key).await? else {
        return Ok(false);
    };
    entry.outcome = Some(outcome);
    entry.counts = Some(counts);
    store
        .write::<Activity>(vec![Change::Put(key, entry)])
        .await?;
    Ok(true)
}

/// The changes that delete `snapshots` and mark every entry of `entries` that names one of them
/// as `removed`, in one batch (JOB-139): the entries keep every other member as stored (SEC-079).
#[must_use]
pub fn removal(
    entries: &[(u64, ActivityEntry)],
    snapshots: &[u64],
    removed: SnapshotsRemoved,
) -> (Vec<Change<ActivityEntry>>, Vec<Change<UndoSnapshot>>) {
    let marks = entries
        .iter()
        .filter(|(_, entry)| {
            entry.snapshots_removed.is_none()
                && entry
                    .snapshots
                    .iter()
                    .any(|number| snapshots.contains(number))
        })
        .map(|(number, entry)| {
            let mut entry = entry.clone();
            entry.snapshots_removed = Some(removed);
            Change::Put(RecordKey::Sequence(*number), entry)
        })
        .collect();
    let deletes = snapshots
        .iter()
        .map(|number| Change::Delete(RecordKey::Sequence(*number)))
        .collect();
    (marks, deletes)
}

/// Every readable entry, with its number, oldest first.
///
/// # Errors
///
/// The store's error.
pub async fn entries(store: &Store) -> Result<Vec<(u64, ActivityEntry)>, Error> {
    Ok(store
        .list::<Activity>()
        .await?
        .records
        .into_iter()
        .filter_map(|listed| listed.sequence.map(|number| (number, listed.record)))
        .collect())
}

/// Deletes every snapshot, those that cannot be read included, and marks every entry that named
/// one as "deleted", in one batch (JOB-139): clearing `undo_snapshots` (LOC-042), turning capture
/// off and deleting what was kept (JOB-136). A deletion that LOC-073 names: the copy kept before a
/// migration goes with it. Returns how many stored snapshots were deleted.
///
/// # Errors
///
/// The store's error; nothing is deleted then.
pub async fn delete_every_snapshot(store: &mut Store) -> Result<u64, Error> {
    let entries = entries(store).await?;
    let named: Vec<u64> = entries
        .iter()
        .flat_map(|(_, entry)| entry.snapshots.iter().copied())
        .collect();
    let (marks, _) = removal(&entries, &named, SnapshotsRemoved::Deleted);
    let (_, removed) = store
        .clear_with::<Activity, UndoSnapshots>(marks, false)
        .await?;
    Ok(removed)
}
