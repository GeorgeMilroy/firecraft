//! Retention (LOC-032) and the size limit (LOC-033) over the record families of M2: what a pass
//! deletes, in which batches, and the report of what it removed and why.
//!
//! A pass is made of steps. Each step reads what it needs afresh, plans every deletion that is
//! due ([`plan`], a pure function of what was read, the time and the policy) and commits the
//! first batch of the plan, so that a caller can let other work use the store between two steps
//! and nothing is deleted on the strength of a reading that a step in between made stale.
//! [`preview`] plans the whole pass without deleting anything: what a change of a setting would
//! delete is said beforehand that way (LOC-044).
//!
//! What a pass deletes, in this order:
//!
//! 1. query history older than `retention.query_history_days`, and beyond the newest
//!    `retention.query_history_items` of each connection and database;
//! 2. known names not seen for `retention.known_names_days`;
//! 3. usage history older than `retention.usage_history_days`, by its day in the time zone of
//!    PRD-051;
//! 4. activity entries older than `retention.activity_days`, and the oldest entries beyond
//!    `retention.activity_mib` of stored size, counted with their undo snapshots (JOB-123); the
//!    snapshots of every entry deleted go in the entry's batch (ARC-024);
//! 5. when what those deletions leave of the whole store is at 90% of `store.size_limit_mib` or
//!    more, undo snapshots, those of the oldest entries first, each entry marked "expired" in the
//!    batch that removes them (JOB-139), and then the oldest entries, until the store is below 80%
//!    (LOC-033). No other family is ever deleted to make room. The size is judged after the deletions above, so that
//!    the least is deleted, and a pass and its preview judge it by the same function.
//!
//! "Newest" and "oldest" follow the sequence numbers, which are given in the order the records
//! were made, and never their times: a device's clock can be set back.
//!
//! Below the root of the origin on the web (SEC-079) a pass deletes nothing at all while a copy
//! kept before a migration exists; otherwise the query history waits for the app at the root,
//! an activity entry is deleted only when it keeps no undo snapshot and is counted alone for
//! `retention.activity_mib`, and the size limit deletes no snapshot and no entry that keeps one.
//!
//! A family that is refused (LOC-023), or that waits for its migration (LOC-021), is left out: a
//! pass and its preview read nothing of it, delete nothing of it and name it in
//! [`Report::skipped`], and the other families are cleaned as usual. While the activity log is, its
//! undo snapshots are left out with it. While the snapshots alone are, the log is still cleaned of
//! the entries that name none, each counted alone for `retention.activity_mib`: an entry that names
//! some stays as it is, because they could neither be deleted with it nor marked removed (JOB-139).
//! The size limit of the store deletes no entry then: the snapshots, which have to stay, may be what
//! fills it, and the whole log could go without the store getting below it.
//!
//! A record that cannot be read is never deleted here (LOC-015), and a record is deleted only
//! when the rule above names it: an age is "older" only once it is strictly more than the
//! number of days, and a day of the usage history only once it lies wholly before that, read in
//! the earliest time zone when the system's is not known.
//!
//! Every batch of a pass is a deletion of LOC-073: the first that deletes something removes the
//! copy kept before a migration, and a pass that deletes nothing leaves it.

use std::collections::{BTreeMap, BTreeSet};

use firecraft_model::{Error, UtcTime};
use serde::Serialize;

use crate::activity::{self, Activity, ActivityEntry, SnapshotsRemoved, UndoSnapshots};
use crate::family::Family;
use crate::queries::{KnownNames, QueryHistory};
use crate::store::{Change, RecordKey, Store};
use crate::usage::UsageHistory;

/// How many records one batch of a pass deletes at most.
pub const BATCH: usize = 256;

/// One mebibyte.
const MIB: u64 = 1024 * 1024;

/// One day in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// The earliest offset from UTC a time zone has, in minutes: used when the system's is not
/// known, so that no day is taken to be over before it is over everywhere.
const EARLIEST_OFFSET_MINUTES: i32 = -12 * 60;

/// The settings a pass follows (LOC-032, LOC-033, LOC-044, PRD-051), with the time zone the
/// usage history's days are counted in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Policy {
    /// `retention.query_history_days`.
    pub query_history_days: u32,
    /// `retention.query_history_items`.
    pub query_history_items: u32,
    /// `retention.known_names_days`.
    pub known_names_days: u32,
    /// `retention.activity_days`.
    pub activity_days: u32,
    /// `retention.activity_mib`.
    pub activity_mib: u32,
    /// `retention.usage_history_days`.
    pub usage_history_days: u32,
    /// `store.size_limit_mib`.
    pub size_limit_mib: u32,
    /// The offset from UTC of the time zone of `appearance.time_zone`, in minutes east, at the
    /// time of the pass; `None` when the system does not report it.
    pub offset_minutes: Option<i32>,
}

impl Default for Policy {
    /// The defaults of LOC-032, LOC-033 and PRD-051, in UTC.
    fn default() -> Self {
        Self {
            query_history_days: 30,
            query_history_items: 100,
            known_names_days: 30,
            activity_days: 30,
            activity_mib: 500,
            usage_history_days: 30,
            size_limit_mib: 1024,
            offset_minutes: Some(0),
        }
    }
}

/// Where the app runs, for the limits of SEC-079.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// On desktop, in the CLI, or on the web at the root of the origin.
    Root,
    /// On the web below the root of the origin.
    BelowRoot,
}

/// Why records were removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Older than its family's retention.
    Age,
    /// Beyond `retention.query_history_items` of its connection and database.
    Items,
    /// Among the oldest entries beyond `retention.activity_mib`.
    ActivitySize,
    /// The store reached 90% of `store.size_limit_mib` (LOC-033).
    SizeLimit,
}

/// How many records of one family were removed for one reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Removal {
    /// The family's identifier.
    pub family: &'static str,
    /// Why.
    pub reason: Reason,
    /// How many records.
    pub records: u64,
}

/// What a pass removed and why, for the interface to show (LOC-033, LOC-073).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The records removed, by family and reason, in the order first removed.
    pub removed: Vec<Removal>,
    /// How many entries were marked "expired" because their snapshots were removed (JOB-139).
    pub marked: u64,
    /// Whether the copy kept before a migration was deleted with the records (LOC-073).
    pub copy_removed: bool,
    /// Below the root of the origin: the pass waits for the app at the root, because a copy
    /// kept before a migration exists (SEC-079); nothing was deleted.
    pub waits_for_root: bool,
    /// Whether the store was still at or above 80% of `store.size_limit_mib` when the pass
    /// ended, because nothing more could be removed (LOC-033).
    pub still_full: bool,
    /// The families that were left out, because they, or the family that is cleaned with them,
    /// cannot be used as they are stored (LOC-021, LOC-023): nothing of them was deleted. Where the
    /// undo snapshots are among them and the activity log is not, no entry that names a snapshot was
    /// deleted either.
    pub skipped: Vec<&'static str>,
}

impl Report {
    /// Whether the pass removed anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.marked == 0
    }

    fn add(&mut self, family: &'static str, reason: Reason, records: u64) {
        if records == 0 {
            return;
        }
        match self
            .removed
            .iter_mut()
            .find(|removal| removal.family == family && removal.reason == reason)
        {
            Some(removal) => removal.records = removal.records.saturating_add(records),
            None => self.removed.push(Removal {
                family,
                reason,
                records,
            }),
        }
    }

    fn take(&mut self, batch: &Batch) {
        match batch {
            Batch::History { numbers, reason } => {
                self.add(QueryHistory::ID, *reason, count(numbers.len()));
            }
            Batch::KnownNames(keys) => self.add(KnownNames::ID, Reason::Age, count(keys.len())),
            Batch::Usage(keys) => self.add(UsageHistory::ID, Reason::Age, count(keys.len())),
            Batch::Entries {
                entries,
                snapshots,
                reason,
            } => {
                self.add(Activity::ID, *reason, count(entries.len()));
                self.add(UndoSnapshots::ID, *reason, count(snapshots.len()));
            }
            Batch::Snapshots { entries, snapshots } => {
                self.add(UndoSnapshots::ID, Reason::SizeLimit, count(snapshots.len()));
                self.marked = self.marked.saturating_add(count(entries.len()));
            }
        }
    }
}

fn count(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

/// The identifier of a family, for the report.
trait Id {
    const ID: &'static str;
}

impl<F: Family> Id for F {
    const ID: &'static str = F::SPEC.id();
}

/// One activity entry as a pass sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct EntryRead {
    /// Its sequence number.
    pub number: u64,
    /// When it was begun, in milliseconds since the Unix epoch.
    pub time: i64,
    /// The numbers of its snapshots that are stored.
    pub snapshots: Vec<u64>,
    /// Whether it keeps snapshots (SEC-079): it names some and none was marked removed.
    pub keeps_snapshots: bool,
    /// Its stored size.
    pub bytes: u64,
    /// How much larger the mark of JOB-139 makes it; 0 for an entry that takes none.
    pub mark_bytes: u64,
    /// The entry, for the mark of JOB-139.
    pub entry: ActivityEntry,
}

/// What a step reads before it plans.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// Each readable history entry: number, connection and database, time.
    pub history: Vec<(u64, String, String, i64)>,
    /// The stored size of each history entry, by number.
    pub history_bytes: BTreeMap<u64, u64>,
    /// Each readable known name: its key, when it was last seen and its stored size.
    pub known_names: Vec<(RecordKey, i64, u64)>,
    /// Each readable usage day: its key, its day and its stored size.
    pub usage: Vec<(RecordKey, String, u64)>,
    /// Each readable activity entry, oldest first.
    pub entries: Vec<EntryRead>,
    /// The stored size of each undo snapshot, by number.
    pub snapshot_bytes: BTreeMap<u64, u64>,
    /// The stored size of the whole store.
    pub store_bytes: u64,
    /// Whether a copy kept before a migration exists.
    pub copy: bool,
    /// The families of which nothing was read, as [`Report::skipped`] says.
    pub skipped: Vec<&'static str>,
}

/// One batch of a pass.
#[derive(Clone, Debug, PartialEq)]
pub enum Batch {
    /// Query history entries, by number.
    History {
        /// The numbers.
        numbers: Vec<u64>,
        /// Why.
        reason: Reason,
    },
    /// Known names, by key.
    KnownNames(Vec<RecordKey>),
    /// Usage days, by key.
    Usage(Vec<RecordKey>),
    /// Activity entries with their stored snapshots.
    Entries {
        /// The entries' numbers.
        entries: Vec<u64>,
        /// Their snapshots' numbers.
        snapshots: Vec<u64>,
        /// Why.
        reason: Reason,
    },
    /// Snapshots removed by the size limit, with the entries they belonged to, which are
    /// marked "expired" (JOB-139).
    Snapshots {
        /// The entries marked, with what is stored of them.
        entries: Vec<(u64, ActivityEntry)>,
        /// The snapshots' numbers.
        snapshots: Vec<u64>,
    },
}

/// What [`plan`] gives: the batches, and whether the size limit leaves the store at or above
/// 80% because nothing more may be removed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The batches, in the order they are committed.
    pub batches: Vec<Batch>,
    /// Whether the size limit could not bring the store below 80%.
    pub still_full: bool,
    /// Whether the store is being brought below 80%: it is at 90% or more once everything else
    /// that is due is deleted, or an earlier step of the pass found it so (LOC-033).
    pub reducing: bool,
}

/// The date `YYYY-MM-DD` of `millis` in a time zone `offset_minutes` east of UTC.
fn date_at(millis: i64, offset_minutes: i32) -> String {
    let shifted = millis.saturating_add(i64::from(offset_minutes).saturating_mul(60_000));
    UtcTime::from_millis_since_epoch(shifted)
        .to_civil()
        .date()
        .to_string()
}

/// Whether `time` is strictly more than `days` days before `now`.
fn older(now: i64, time: i64, days: u32) -> bool {
    now.saturating_sub(time) > i64::from(days).saturating_mul(DAY_MS)
}

fn chunks<T: Clone>(items: &[T]) -> impl Iterator<Item = Vec<T>> + '_ {
    items.chunks(BATCH).map(<[T]>::to_vec)
}

/// Every deletion a pass would make now, in its batches. `reducing` says that an earlier step
/// of the same pass found the store at 90% of its limit, so that the size limit goes on until
/// the store is below 80% (LOC-033).
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "the rules of LOC-032 and LOC-033 in their order, read best in one place"
)]
pub fn plan(
    reading: &Reading,
    now: UtcTime,
    policy: &Policy,
    place: Place,
    reducing: bool,
) -> Plan {
    let mut batches = Vec::new();
    let below = place == Place::BelowRoot;
    // SEC-079: while the copy exists, nothing is deleted below the root.
    if below && reading.copy {
        return Plan::default();
    }
    let now = now.millis_since_epoch();
    let mut freed = 0_u64;

    // 1. The query history, which waits for the app at the root below it.
    if !below {
        let mut gone: BTreeSet<u64> = reading
            .history
            .iter()
            .filter(|(_, _, _, time)| older(now, *time, policy.query_history_days))
            .map(|(number, ..)| *number)
            .collect();
        let aged: Vec<u64> = gone.iter().copied().collect();
        let mut groups: BTreeMap<(&str, &str), Vec<u64>> = BTreeMap::new();
        for (number, connection, database, _) in &reading.history {
            if !gone.contains(number) {
                groups
                    .entry((connection.as_str(), database.as_str()))
                    .or_default()
                    .push(*number);
            }
        }
        let keep = usize::try_from(policy.query_history_items).unwrap_or(usize::MAX);
        let mut beyond = Vec::new();
        for mut group in groups.into_values() {
            // The newest first, by the order the runs were made in: only the newest entry's time
            // is ever updated (FS-055), and a time a wrong clock gave says nothing of the order.
            group.sort_unstable_by(|a, b| b.cmp(a));
            beyond.extend(group.into_iter().skip(keep));
        }
        beyond.sort_unstable();
        gone.extend(beyond.iter().copied());
        for numbers in chunks(&aged) {
            batches.push(Batch::History {
                numbers,
                reason: Reason::Age,
            });
        }
        for numbers in chunks(&beyond) {
            batches.push(Batch::History {
                numbers,
                reason: Reason::Items,
            });
        }
        for number in &gone {
            freed = freed.saturating_add(reading.history_bytes.get(number).copied().unwrap_or(0));
        }
    }

    // 2. Known names, and 3. the usage history: no remote data, as anywhere.
    let mut names: Vec<RecordKey> = Vec::new();
    for (key, seen, bytes) in &reading.known_names {
        if older(now, *seen, policy.known_names_days) {
            names.push(key.clone());
            freed = freed.saturating_add(*bytes);
        }
    }
    batches.extend(chunks(&names).map(Batch::KnownNames));
    let offset = policy.offset_minutes.unwrap_or(EARLIEST_OFFSET_MINUTES);
    let cutoff = date_at(
        now.saturating_sub(i64::from(policy.usage_history_days).saturating_mul(DAY_MS)),
        offset,
    );
    let mut days: Vec<RecordKey> = Vec::new();
    for (key, day, bytes) in &reading.usage {
        if day.as_str() < cutoff.as_str() {
            days.push(key.clone());
            freed = freed.saturating_add(*bytes);
        }
    }
    batches.extend(chunks(&days).map(Batch::Usage));

    // 4. The activity log: by age, then by its size with its snapshots. What an entry names stays
    // with it where it is not deleted here (SEC-079), or cannot be (LOC-021, LOC-023).
    let unread = reading.skipped.contains(&UndoSnapshots::ID);
    let deletable = |entry: &EntryRead| {
        !(below && entry.keeps_snapshots) && !(unread && !entry.entry.snapshots.is_empty())
    };
    let snapshot_size = |entry: &EntryRead| -> u64 {
        entry
            .snapshots
            .iter()
            .map(|number| reading.snapshot_bytes.get(number).copied().unwrap_or(0))
            .fold(0, u64::saturating_add)
    };
    // What an entry counts for `retention.activity_mib`: with its snapshots, or alone below the
    // root (SEC-079).
    let counted = |entry: &EntryRead| -> u64 {
        if below {
            entry.bytes
        } else {
            entry.bytes.saturating_add(snapshot_size(entry))
        }
    };
    let mut gone_entries: BTreeSet<u64> = BTreeSet::new();
    let aged: Vec<&EntryRead> = reading
        .entries
        .iter()
        .filter(|entry| deletable(entry) && older(now, entry.time, policy.activity_days))
        .collect();
    gone_entries.extend(aged.iter().map(|entry| entry.number));
    let mut total: u64 = reading
        .entries
        .iter()
        .filter(|entry| !gone_entries.contains(&entry.number))
        .map(&counted)
        .fold(0, u64::saturating_add);
    let limit = u64::from(policy.activity_mib).saturating_mul(MIB);
    let mut by_size = Vec::new();
    for entry in &reading.entries {
        if total <= limit {
            break;
        }
        if gone_entries.contains(&entry.number) || !deletable(entry) {
            continue;
        }
        total = total.saturating_sub(counted(entry));
        gone_entries.insert(entry.number);
        by_size.push(entry);
    }
    for (group, reason) in [(aged, Reason::Age), (by_size, Reason::ActivitySize)] {
        for chunk in group.chunks(BATCH) {
            let snapshots: Vec<u64> = chunk
                .iter()
                .flat_map(|entry| entry.snapshots.iter().copied())
                .collect();
            for entry in chunk {
                freed = freed.saturating_add(entry.bytes.saturating_add(snapshot_size(entry)));
            }
            batches.push(Batch::Entries {
                entries: chunk.iter().map(|entry| entry.number).collect(),
                snapshots,
                reason,
            });
        }
    }

    // 5. The size limit (LOC-033), judged on what the deletions above leave.
    let size_limit = u64::from(policy.size_limit_mib).saturating_mul(MIB);
    let high = size_limit.saturating_mul(9) / 10;
    let low = size_limit.saturating_mul(8) / 10;
    let mut size = reading.store_bytes.saturating_sub(freed);
    let mut still_full = false;
    let reducing = reducing || size >= high;
    if reducing && size >= low {
        // The snapshots of the oldest entries first, never below the root.
        if !below {
            let mut marked = Vec::new();
            let mut snapshots = Vec::new();
            for entry in &reading.entries {
                if size < low {
                    break;
                }
                if gone_entries.contains(&entry.number) || entry.snapshots.is_empty() {
                    continue;
                }
                size = size
                    .saturating_sub(snapshot_size(entry))
                    .saturating_add(entry.mark_bytes);
                snapshots.extend(entry.snapshots.iter().copied());
                if entry.entry.snapshots_removed.is_none() {
                    marked.push((entry.number, entry.entry.clone()));
                }
                if snapshots.len() >= BATCH {
                    batches.push(Batch::Snapshots {
                        entries: std::mem::take(&mut marked),
                        snapshots: std::mem::take(&mut snapshots),
                    });
                }
            }
            if !snapshots.is_empty() || !marked.is_empty() {
                batches.push(Batch::Snapshots {
                    entries: marked,
                    snapshots,
                });
            }
        }
        // Then the oldest entries: below the root only those that keep no snapshot; at the root
        // every snapshot is gone by now, or the store is below 80% already. None while the snapshots
        // cannot be deleted: they may be what fills the store, and the log would go for nothing.
        let oldest = if unread {
            &[][..]
        } else {
            &reading.entries[..]
        };
        let mut entries = Vec::new();
        for entry in oldest {
            if size < low {
                break;
            }
            if gone_entries.contains(&entry.number) || (below && entry.keeps_snapshots) {
                continue;
            }
            // An entry whose snapshots go above is marked first, and larger by its mark.
            let marked = if entry.snapshots.is_empty() {
                0
            } else {
                entry.mark_bytes
            };
            size = size.saturating_sub(entry.bytes.saturating_add(marked));
            entries.push(entry.number);
        }
        for chunk in chunks(&entries) {
            batches.push(Batch::Entries {
                entries: chunk,
                snapshots: Vec::new(),
                reason: Reason::SizeLimit,
            });
        }
        still_full = size >= low;
    }
    Plan {
        batches,
        still_full,
        reducing,
    }
}

/// How much larger the mark "expired" makes `entry` once stored: 0 for an entry that names no
/// snapshot or is marked already.
fn mark_bytes(entry: &ActivityEntry) -> Result<u64, Error> {
    if !entry.keeps_snapshots() {
        return Ok(0);
    }
    let marked = ActivityEntry {
        snapshots_removed: Some(SnapshotsRemoved::Expired),
        ..entry.clone()
    };
    let grown = Activity::encode(&marked)?
        .len()
        .saturating_sub(Activity::encode(entry)?.len());
    Ok(count(grown))
}

/// Whether a pass cleans `families`, which it does together: the store has them, and every one can
/// be used. Those it has and does not clean are added to `skipped`.
fn cleans(store: &Store, families: &[&'static str], skipped: &mut Vec<&'static str>) -> bool {
    if !families.iter().all(|id| store.knows(id)) {
        return false;
    }
    let usable = families.iter().all(|id| store.is_usable(id));
    if !usable {
        skipped.extend(families);
    }
    usable
}

/// Reads what a step plans from.
///
/// # Errors
///
/// The store's error.
pub async fn read(store: &Store) -> Result<Reading, Error> {
    let mut reading = Reading::default();
    let mut skipped = Vec::new();
    if cleans(store, &[QueryHistory::ID], &mut skipped) {
        reading.history = store
            .list::<QueryHistory>()
            .await?
            .records
            .into_iter()
            .filter_map(|listed| {
                let record = listed.record;
                listed.sequence.map(|number| {
                    (
                        number,
                        record.connection_id.as_str().to_owned(),
                        record.database_id,
                        record.time,
                    )
                })
            })
            .collect();
        reading.history_bytes = store
            .sizes::<QueryHistory>()
            .await?
            .into_iter()
            .map(|size| (size.sequence, size.bytes))
            .collect();
    }
    if cleans(store, &[KnownNames::ID], &mut skipped) {
        for listed in store.list::<KnownNames>().await?.records {
            let seen = listed.record.last_seen;
            reading
                .known_names
                .push((listed.record.record_key()?, seen, listed.bytes));
        }
    }
    if cleans(store, &[UsageHistory::ID], &mut skipped) {
        for listed in store.list::<UsageHistory>().await?.records {
            let key = listed.record.record_key()?;
            reading.usage.push((key, listed.record.day, listed.bytes));
        }
    }
    // While the snapshots alone cannot be used, the log is read without them ([`plan`]).
    let log_alone = store.is_usable(Activity::ID)
        && store.knows(UndoSnapshots::ID)
        && !store.is_usable(UndoSnapshots::ID);
    if log_alone {
        skipped.push(UndoSnapshots::ID);
    }
    if log_alone || cleans(store, &[Activity::ID, UndoSnapshots::ID], &mut skipped) {
        if !log_alone {
            reading.snapshot_bytes = store
                .sizes::<UndoSnapshots>()
                .await?
                .into_iter()
                .map(|size| (size.sequence, size.bytes))
                .collect();
        }
        let sizes: BTreeMap<u64, u64> = store
            .sizes::<Activity>()
            .await?
            .into_iter()
            .map(|size| (size.sequence, size.bytes))
            .collect();
        for (number, entry) in activity::entries(store).await? {
            let snapshots = entry
                .snapshots
                .iter()
                .copied()
                .filter(|snapshot| reading.snapshot_bytes.contains_key(snapshot))
                .collect();
            reading.entries.push(EntryRead {
                number,
                time: entry.time,
                snapshots,
                keeps_snapshots: entry.keeps_snapshots(),
                bytes: sizes.get(&number).copied().unwrap_or(0),
                mark_bytes: mark_bytes(&entry)?,
                entry,
            });
        }
    }
    reading.store_bytes = store.stored_bytes().await?;
    reading.copy = store.has_copy().await?;
    reading.skipped = skipped;
    Ok(reading)
}

/// Commits one batch of a plan: a deletion of LOC-073.
async fn commit(store: &mut Store, batch: &Batch) -> Result<(), Error> {
    let numbered = |numbers: &[u64]| -> Vec<RecordKey> {
        numbers
            .iter()
            .map(|number| RecordKey::Sequence(*number))
            .collect()
    };
    match batch {
        Batch::History { numbers, .. } => {
            store
                .write_deletion::<QueryHistory>(deletes(numbered(numbers)))
                .await
        }
        Batch::KnownNames(keys) => {
            store
                .write_deletion::<KnownNames>(deletes(keys.clone()))
                .await
        }
        Batch::Usage(keys) => {
            store
                .write_deletion::<UsageHistory>(deletes(keys.clone()))
                .await
        }
        // The snapshots need not be usable where none goes.
        Batch::Entries {
            entries, snapshots, ..
        } if snapshots.is_empty() => {
            store
                .write_deletion::<Activity>(deletes(numbered(entries)))
                .await
        }
        Batch::Entries {
            entries, snapshots, ..
        } => {
            store
                .write_pair_deletion::<Activity, UndoSnapshots>(
                    deletes(numbered(entries)),
                    deletes(numbered(snapshots)),
                )
                .await
        }
        Batch::Snapshots { entries, snapshots } => {
            let (marks, removals) =
                activity::removal(entries, snapshots, SnapshotsRemoved::Expired);
            store
                .write_pair_deletion::<Activity, UndoSnapshots>(marks, removals)
                .await
        }
    }
}

fn deletes<R>(keys: Vec<RecordKey>) -> Vec<Change<R>> {
    keys.into_iter().map(Change::Delete).collect()
}

/// A retention pass in progress: the policy it follows, where the app runs, and what it removed
/// so far.
#[derive(Clone, Debug)]
pub struct Pass {
    policy: Policy,
    place: Place,
    reducing: bool,
    started: bool,
    copy_before: bool,
    report: Report,
}

impl Pass {
    /// A pass that follows `policy`, for an app at `place`.
    #[must_use]
    pub fn new(policy: Policy, place: Place) -> Self {
        Self {
            policy,
            place,
            reducing: false,
            started: false,
            copy_before: false,
            report: Report::default(),
        }
    }

    /// Follows `policy` from the next step on: the settings can change between two batches. A
    /// size limit that changed is judged anew.
    pub fn follow(&mut self, policy: Policy) {
        if policy.size_limit_mib != self.policy.size_limit_mib {
            self.reducing = false;
        }
        self.policy = policy;
    }

    /// Commits the next batch the pass has to make at `now`, and returns whether there may be
    /// more: `false` once nothing is left to delete, with the report then complete.
    ///
    /// # Errors
    ///
    /// The store's error, [`crate::errors::PREMIGRATION_NOT_REMOVED`] among them; the batch was
    /// not made then, and the next pass makes it again.
    pub async fn step(&mut self, store: &mut Store, now: UtcTime) -> Result<bool, Error> {
        let reading = read(store).await?;
        if !self.started {
            self.started = true;
            self.copy_before = reading.copy;
        }
        self.report.skipped.clone_from(&reading.skipped);
        if self.place == Place::BelowRoot && reading.copy {
            self.report.waits_for_root = true;
            return Ok(false);
        }
        let plan = plan(&reading, now, &self.policy, self.place, self.reducing);
        self.reducing = plan.reducing;
        let Some(batch) = plan.batches.first() else {
            self.report.still_full = plan.still_full;
            return Ok(false);
        };
        commit(store, batch).await?;
        self.report.take(batch);
        if self.copy_before && !self.report.copy_removed {
            self.report.copy_removed = !store.has_copy().await?;
        }
        Ok(true)
    }

    /// What the pass removed so far.
    #[must_use]
    pub fn report(&self) -> &Report {
        &self.report
    }

    /// Runs the pass to its end, holding the store throughout, and returns its report.
    ///
    /// # Errors
    ///
    /// As [`Pass::step`].
    pub async fn run(mut self, store: &mut Store, now: UtcTime) -> Result<Report, Error> {
        while self.step(store, now).await? {}
        Ok(self.report)
    }
}

/// What a pass made at `now` under `policy` would delete, without deleting anything: what a
/// change that shortens a retention or lowers a limit says beforehand (LOC-044).
///
/// # Errors
///
/// The store's error.
pub async fn preview(
    store: &Store,
    now: UtcTime,
    policy: &Policy,
    place: Place,
) -> Result<Report, Error> {
    let reading = read(store).await?;
    let mut report = Report {
        skipped: reading.skipped.clone(),
        ..Report::default()
    };
    if place == Place::BelowRoot && reading.copy {
        report.waits_for_root = true;
        return Ok(report);
    }
    let plan = plan(&reading, now, policy, place, false);
    for batch in &plan.batches {
        report.take(batch);
    }
    report.still_full = plan.still_full;
    report.copy_removed = reading.copy && !report.is_empty();
    Ok(report)
}

#[cfg(test)]
mod tests;
