//! An in-memory key-value store with atomic batches, preconditions and ordered scans.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use firecraft_model::{Category, Error, error_code};

use super::{Faults, lock};
use crate::keys::no_such_key;
use crate::kv::{
    CopyChange, KeyChange, KeyRange, KvEntry, KvStore, Precondition, Table, WholeBatch,
    WholeStoreWrite, WriteBatch, WriteOp, backup_unfenced, precondition_failed,
};
use crate::maybe_send::BoxFuture;

/// The table in which a store with [`WholeStoreWrite`] keeps its keys beside its records, as the
/// web's object store `keys` is in the same database.
pub(crate) const KEYS: Table = Table::new("keys");

type Entries = BTreeMap<Vec<u8>, Vec<u8>>;
type Tables = BTreeMap<&'static str, Entries>;

/// The copy of `make_backup` (LOC-022).
#[derive(Debug)]
struct Copy {
    tables: Tables,
    /// Whether the copy was finished; an unfinished one is never taken for a whole one.
    whole: bool,
}

/// What a test lets happen, once.
struct Happening(Box<dyn FnOnce() + Send>);

impl std::fmt::Debug for Happening {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Happening")
    }
}

#[derive(Debug, Default)]
struct State {
    tables: Tables,
    /// The copy of `make_backup` (LOC-022), if one exists, whole or not.
    backup: Option<Copy>,
    /// Whether the next copy is cut short, as by a tab closed while it copies.
    cut_copy: bool,
    /// Whether the copy is made and removed only under a condition, as on the web.
    fenced: bool,
    /// Whether the store offers [`WholeStoreWrite`], as the web's does.
    whole: bool,
    /// What a [`KeyChange::PutHeld`] stands for, by name: what the key protector holds.
    held: Entries,
    /// How many more batches may commit before every write fails, as after a crash: `None` for
    /// no limit.
    writes_left: Option<usize>,
    /// How many batches committed since the store was made.
    committed: usize,
    /// How many entries `get` and `scan` have given since the store was made.
    given: usize,
    /// How many times the store was destroyed.
    destroyed: usize,
    /// Changes another writer makes just before the next call of the named operation.
    interjected: Vec<Interjection>,
    /// The failure to queue once the next batch over the whole store commits.
    after_whole: Option<(&'static str, Error)>,
    /// What happens once the next batch committed.
    after_batch: Option<Happening>,
}

/// A change another writer makes: the operation it lands before, the table, the key and the
/// value, or `None` to remove the key.
type Interjection = (&'static str, &'static str, Vec<u8>, Option<Vec<u8>>);

/// A [`KvStore`] in memory. A batch is applied to a copy that replaces the data only when every
/// change succeeded and its precondition held, so a failure leaves nothing half-written.
///
/// Besides the fault queue it can stand for a process that ends at a chosen point:
/// [`FakeKvStore::cut_after`] lets a given number of batches commit and fails every later one,
/// until [`FakeKvStore::restore`]. The data stays as the last committed batch left it, which is
/// what a store opened again after a crash finds (LOC-030).
#[derive(Clone, Debug, Default)]
pub struct FakeKvStore {
    state: Arc<Mutex<State>>,
    faults: Faults,
}

fn cut() -> Error {
    Error::new(Category::Internal, error_code!("fake.kv.cut"))
}

impl FakeKvStore {
    /// The operation name of `get`, for [`Faults::fail_next`].
    pub const GET: &'static str = "get";
    /// The operation name of `scan`.
    pub const SCAN: &'static str = "scan";
    /// The operation name of `write`: a queued failure rejects the whole batch.
    pub const WRITE: &'static str = "write";
    /// The operation name of a `write` whose outcome the caller does not learn: the batch
    /// commits, and the call fails with the queued failure all the same, as a disk may do
    /// (`store.commit_failed`).
    pub const WRITE_UNCERTAIN: &'static str = "write_uncertain";
    /// The operation name of `make_backup`.
    pub const MAKE_BACKUP: &'static str = "make_backup";
    /// The operation name of `has_backup`, for [`FakeKvStore::interject_at`].
    pub const HAS_BACKUP: &'static str = "has_backup";
    /// The operation name of `remove_backup`, for [`FakeKvStore::interject_at`] and for a fault.
    pub const REMOVE_BACKUP: &'static str = "remove_backup";
    /// The operation name of `destroy`, for a fault.
    pub const DESTROY: &'static str = "destroy";

    /// The operation name of `write_whole`: a queued failure rejects the whole batch.
    pub const WRITE_WHOLE: &'static str = "write_whole";

    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty store that, as the browser's adapter does, refuses to make or remove the copy of
    /// `make_backup` without a condition ([`crate::kv::BACKUP_UNFENCED`]): the store fenced by
    /// its epoch must pass one on every path (ARC-045, LOC-022).
    #[must_use]
    pub fn fenced() -> Self {
        let store = Self::default();
        lock(&store.state).fenced = true;
        store
    }

    /// A store fenced as [`FakeKvStore::fenced`], which also keeps the keys beside its records
    /// and offers [`WholeStoreWrite`], as the web's database does (ARC-024).
    #[must_use]
    pub fn whole_store() -> Self {
        let store = Self::fenced();
        lock(&store.state).whole = true;
        store
    }

    /// Reads or changes the keys kept beside the records, those of the copy when `copy`, if
    /// there is one.
    pub(crate) fn with_keys<T>(
        &self,
        copy: bool,
        work: impl FnOnce(&mut Entries) -> T,
    ) -> Option<T> {
        let mut state = lock(&self.state);
        let tables = if copy {
            &mut state.backup.as_mut()?.tables
        } else {
            &mut state.tables
        };
        Some(work(tables.entry(KEYS.name()).or_default()))
    }

    /// What [`KeyChange::PutHeld`] stores for each name.
    pub(crate) fn hold(&self, held: Entries) {
        lock(&self.state).held = held;
    }

    /// Cuts the next copy of `make_backup` short: it is left unfinished and the call fails, as
    /// when the tab that copies is closed. An unfinished copy is not reported by `has_backup`,
    /// and the next `make_backup` replaces it.
    pub fn cut_next_copy(&self) {
        lock(&self.state).cut_copy = true;
    }

    /// Whether a copy that was never finished is held.
    #[must_use]
    pub fn has_unfinished_copy(&self) -> bool {
        lock(&self.state)
            .backup
            .as_ref()
            .is_some_and(|copy| !copy.whole)
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Whether `precondition` holds in the store now, compared as a batch's is: for a stand-in
    /// that is fenced by a record of this store, as the key protector's deletions are (ARC-045).
    #[must_use]
    pub fn holds(&self, precondition: &Precondition) -> bool {
        check(&lock(&self.state).tables, Some(precondition)).is_ok()
    }

    /// The number of entries in `table`.
    #[must_use]
    pub fn len(&self, table: Table) -> usize {
        lock(&self.state)
            .tables
            .get(table.name())
            .map_or(0, BTreeMap::len)
    }

    /// Lets `batches` more batches commit, then fails every later one, as a process that ends at
    /// that point would.
    pub fn cut_after(&self, batches: usize) {
        lock(&self.state).writes_left = Some(batches);
    }

    /// Makes the next call of `operation` fail with `error` once the next batch over the whole
    /// store has committed: what an operation that has done its work reads afterwards.
    pub fn fail_after_whole(&self, operation: &'static str, error: Error) {
        lock(&self.state).after_whole = Some((operation, error));
    }

    /// Lets `happens` happen as soon as the next batch has committed, before its writer learns of
    /// it. It must not use this store.
    pub fn once_written(&self, happens: impl FnOnce() + Send + 'static) {
        lock(&self.state).after_batch = Some(Happening(Box::new(happens)));
    }

    /// Lifts [`FakeKvStore::cut_after`]: the next process can write again.
    pub fn restore(&self) {
        lock(&self.state).writes_left = None;
    }

    /// How many times the store was destroyed. A destroyed fake goes on as an empty store, as
    /// the new store its source would open.
    #[must_use]
    pub fn destroyed(&self) -> usize {
        lock(&self.state).destroyed
    }

    /// How many batches have committed since the store was made.
    #[must_use]
    pub fn committed(&self) -> usize {
        lock(&self.state).committed
    }

    /// How many entries `get` and `scan` have given since the store was made.
    #[must_use]
    pub fn given(&self) -> usize {
        lock(&self.state).given
    }

    /// Every entry of `table`, in key order.
    #[must_use]
    pub fn entries(&self, table: Table) -> Vec<KvEntry> {
        lock(&self.state)
            .tables
            .get(table.name())
            .map(|entries| {
                entries
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Sets `key` of `table` to `value` outside any batch, as someone editing the store's files
    /// would.
    pub fn tamper(&self, table: Table, key: Vec<u8>, value: Vec<u8>) {
        lock(&self.state)
            .tables
            .entry(table.name())
            .or_default()
            .insert(key, value);
    }

    /// Sets `key` of `table` to `value` just before the next batch is checked and applied, as
    /// another writer whose batch lands first would: how a test races two instances.
    pub fn interject(&self, table: Table, key: Vec<u8>, value: Vec<u8>) {
        self.interject_at(Self::WRITE, table, key, value);
    }

    /// Sets `key` of `table` to `value` just before the next call of `operation` (one of the
    /// operation names of this type) does anything, as another writer whose batch lands between
    /// two steps of the code under test would: how a test races a read, such as a scan or the
    /// check of a copy, against another instance.
    pub fn interject_at(
        &self,
        operation: &'static str,
        table: Table,
        key: Vec<u8>,
        value: Vec<u8>,
    ) {
        lock(&self.state)
            .interjected
            .push((operation, table.name(), key, Some(value)));
    }

    /// Removes `key` of `table` just before the next batch is checked and applied, as
    /// [`FakeKvStore::interject`] sets one.
    pub fn interject_removal(&self, table: Table, key: Vec<u8>) {
        lock(&self.state)
            .interjected
            .push((Self::WRITE, table.name(), key, None));
    }

    /// Applies the interjections queued for `operation`.
    fn land(state: &mut State, operation: &str) {
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut state.interjected)
            .into_iter()
            .partition(|(at, ..)| *at == operation);
        state.interjected = later;
        for (_, table, key, value) in now {
            let entries = state.tables.entry(table).or_default();
            match value {
                Some(value) => entries.insert(key, value),
                None => entries.remove(&key),
            };
        }
    }

    /// Removes `key` of `table` outside any batch.
    pub fn tamper_remove(&self, table: Table, key: &[u8]) {
        if let Some(entries) = lock(&self.state).tables.get_mut(table.name()) {
            entries.remove(key);
        }
    }

    /// Every entry of `table` in the copy of `make_backup`, whole or not, or `None` without a
    /// copy.
    #[must_use]
    pub fn backup_entries(&self, table: Table) -> Option<Vec<KvEntry>> {
        lock(&self.state).backup.as_ref().map(|copy| {
            copy.tables
                .get(table.name())
                .map(|entries| {
                    entries
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default()
        })
    }
}

/// Fails with [`precondition_failed`] unless `precondition` holds in `tables`.
fn check(tables: &Tables, precondition: Option<&Precondition>) -> Result<(), Error> {
    if let Some(precondition) = precondition {
        let found = tables
            .get(precondition.table.name())
            .and_then(|entries| entries.get(&precondition.key));
        if found != precondition.expected.as_ref() {
            return Err(precondition_failed());
        }
    }
    Ok(())
}

/// The condition of a call on the copy, or the refusal of a store that requires one.
fn copy_condition(state: &State, require: Option<&Precondition>) -> Result<(), Error> {
    if state.fenced && require.is_none() {
        return Err(backup_unfenced());
    }
    check(&state.tables, require)
}

fn apply(tables: &Tables, batch: &WriteBatch) -> Result<Tables, Error> {
    check(tables, batch.precondition())?;
    let mut next = tables.clone();
    for op in batch.ops() {
        match op {
            WriteOp::Put { table, key, value } => {
                next.entry(table.name())
                    .or_default()
                    .insert(key.clone(), value.clone());
            }
            WriteOp::Delete { table, key } => {
                if let Some(entries) = next.get_mut(table.name()) {
                    entries.remove(key);
                }
            }
        }
    }
    Ok(next)
}

/// Applies one change to `entries`, the keys of the store or of its copy.
fn apply_key(entries: &mut Entries, change: &KeyChange, held: &Entries) -> Result<(), Error> {
    match change {
        KeyChange::PutBytes { name, value } => {
            entries.insert(name.clone().into_bytes(), value.clone());
        }
        KeyChange::PutHeld { name } => {
            let value = held.get(name.as_bytes()).ok_or_else(no_such_key)?;
            entries.insert(name.clone().into_bytes(), value.clone());
        }
        KeyChange::Delete { name } => {
            entries.remove(name.as_bytes());
        }
    }
    Ok(())
}

/// The state after `batch`: every change applied to copies, which take the place of the data
/// only when all of them succeeded.
fn apply_whole(state: &State, batch: &WholeBatch) -> Result<(Tables, Option<Copy>), Error> {
    if batch.records.precondition().is_none() {
        return Err(backup_unfenced());
    }
    let mut tables = apply(&state.tables, &batch.records)?;
    for change in &batch.keys {
        apply_key(tables.entry(KEYS.name()).or_default(), change, &state.held)?;
    }
    let mut copy = state.backup.as_ref().map(|copy| Copy {
        tables: copy.tables.clone(),
        whole: copy.whole,
    });
    for change in &batch.copy {
        match change {
            CopyChange::Clear => copy = None,
            CopyChange::Record(op) => {
                if let Some(copy) = &mut copy {
                    let (table, key, value) = match op {
                        WriteOp::Put { table, key, value } => (table, key, Some(value)),
                        WriteOp::Delete { table, key } => (table, key, None),
                    };
                    let entries = copy.tables.entry(table.name()).or_default();
                    match value {
                        Some(value) => entries.insert(key.clone(), value.clone()),
                        None => entries.remove(key),
                    };
                }
            }
            CopyChange::Key(change) => {
                if let Some(copy) = &mut copy {
                    let entries = copy.tables.entry(KEYS.name()).or_default();
                    apply_key(entries, change, &state.held)?;
                }
            }
        }
    }
    Ok((tables, copy))
}

impl WholeStoreWrite for FakeKvStore {
    fn write_whole(&self, batch: WholeBatch) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::WRITE_WHOLE) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                // Another writer's batch lands before this one as before any other.
                Self::land(&mut state, Self::WRITE);
                match state.writes_left {
                    Some(0) => Err(cut()),
                    left => apply_whole(&state, &batch).map(|(tables, copy)| {
                        if let Some((operation, error)) = state.after_whole.take() {
                            self.faults.fail_next(operation, error);
                        }
                        state.tables = tables;
                        state.backup = copy;
                        state.writes_left = left.map(|left| left.saturating_sub(1));
                        state.committed = state.committed.saturating_add(1);
                    }),
                }
            }
        };
        Box::pin(async move { result })
    }
}

impl KvStore for FakeKvStore {
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let result = match self.faults.take(Self::GET) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                Self::land(&mut state, Self::GET);
                let entries = state.tables.get(table.name());
                let found = entries.and_then(|entries| entries.get(key).cloned());
                state.given = state.given.saturating_add(usize::from(found.is_some()));
                Ok(found)
            }
        };
        Box::pin(async move { result })
    }

    fn scan(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>> {
        let result = match self.faults.take(Self::SCAN) {
            Some(error) => Err(error),
            None => Ok({
                let mut state = lock(&self.state);
                Self::land(&mut state, Self::SCAN);
                let found: Vec<KvEntry> = state
                    .tables
                    .get(table.name())
                    .map(|entries| {
                        entries
                            .iter()
                            .filter(|(key, _)| range.contains(key))
                            .take(limit)
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                state.given = state.given.saturating_add(found.len());
                found
            }),
        };
        Box::pin(async move { result })
    }

    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::WRITE) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                Self::land(&mut state, Self::WRITE);
                match state.writes_left {
                    Some(0) => Err(cut()),
                    left => apply(&state.tables, &batch).and_then(|next| {
                        state.tables = next;
                        state.writes_left = left.map(|left| left.saturating_sub(1));
                        state.committed = state.committed.saturating_add(1);
                        if let Some(Happening(happens)) = state.after_batch.take() {
                            happens();
                        }
                        self.faults.take(Self::WRITE_UNCERTAIN).map_or(Ok(()), Err)
                    }),
                }
            }
        };
        Box::pin(async move { result })
    }

    fn make_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::MAKE_BACKUP) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                Self::land(&mut state, Self::MAKE_BACKUP);
                copy_condition(&state, require.as_ref()).and_then(|()| {
                    if state.backup.as_ref().is_some_and(|copy| copy.whole) {
                        return Ok(());
                    }
                    // An unfinished copy is replaced, never completed or taken for a whole one.
                    let whole = !std::mem::take(&mut state.cut_copy);
                    state.backup = Some(Copy {
                        tables: state.tables.clone(),
                        whole,
                    });
                    if whole { Ok(()) } else { Err(cut()) }
                })
            }
        };
        Box::pin(async move { result })
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        let mut state = lock(&self.state);
        Self::land(&mut state, Self::HAS_BACKUP);
        let result = Ok(state.backup.as_ref().is_some_and(|copy| copy.whole));
        Box::pin(async move { result })
    }

    fn remove_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::REMOVE_BACKUP) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                Self::land(&mut state, Self::REMOVE_BACKUP);
                copy_condition(&state, require.as_ref()).map(|()| state.backup = None)
            }
        };
        Box::pin(async move { result })
    }

    fn backup_size(&self) -> BoxFuture<'_, Result<Option<u64>, Error>> {
        let size = lock(&self.state)
            .backup
            .as_ref()
            .filter(|copy| copy.whole)
            .map(|copy| {
                copy.tables
                    .iter()
                    .filter(|(table, _)| **table != KEYS.name())
                    .flat_map(|(_, entries)| entries)
                    .fold(0_u64, |total, (key, value)| {
                        let size = key.len().saturating_add(value.len());
                        total.saturating_add(u64::try_from(size).unwrap_or(u64::MAX))
                    })
            });
        Box::pin(async move { Ok(size) })
    }

    fn whole(&self) -> Option<&dyn WholeStoreWrite> {
        lock(&self.state)
            .whole
            .then_some(self as &dyn WholeStoreWrite)
    }

    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::DESTROY) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                state.tables.clear();
                state.backup = None;
                state.destroyed = state.destroyed.saturating_add(1);
                Ok(())
            }
        };
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::FakeKvStore;
    use crate::fakes::block_on;
    use crate::kv::{BACKUP_UNFENCED, KeyRange, KvStore, PRECONDITION_FAILED, Table, WriteBatch};
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;

    const T: Table = Table::new("t");
    const U: Table = Table::new("u");

    fn keys(store: &FakeKvStore, table: Table, range: KeyRange, limit: usize) -> Vec<Vec<u8>> {
        block_on(store.scan(table, range, limit))
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|(k, _)| k)
            .collect()
    }

    #[test]
    fn scans_are_ordered_bounded_and_per_table() {
        covers!("ARC-020");
        let store = FakeKvStore::new();
        let batch = WriteBatch::new()
            .put(T, b"b".to_vec(), b"2".to_vec())
            .put(T, b"a".to_vec(), b"1".to_vec())
            .put(T, b"ab".to_vec(), b"x".to_vec())
            .put(T, b"c".to_vec(), b"3".to_vec())
            .put(U, b"a".to_vec(), b"other".to_vec());
        block_on(store.write(batch)).unwrap().unwrap();
        assert_eq!(
            keys(&store, T, KeyRange::all(), 10),
            [&b"a"[..], b"ab", b"b", b"c"]
        );
        assert_eq!(keys(&store, T, KeyRange::all(), 2), [&b"a"[..], b"ab"]);
        assert_eq!(
            keys(&store, T, KeyRange::prefix(b"a"), 10),
            [&b"a"[..], b"ab"]
        );
        assert_eq!(keys(&store, U, KeyRange::all(), 10), [&b"a"[..]]);
        assert_eq!(
            block_on(store.get(U, b"a")).unwrap().unwrap(),
            Some(b"other".to_vec())
        );
        assert_eq!(block_on(store.get(T, b"zz")).unwrap().unwrap(), None);
        // A reversed range is empty, not a panic.
        let reversed = KeyRange {
            start: std::ops::Bound::Excluded(b"c".to_vec()),
            end: std::ops::Bound::Excluded(b"a".to_vec()),
        };
        assert!(keys(&store, T, reversed, 10).is_empty());
    }

    #[test]
    fn a_failed_batch_changes_nothing() {
        covers!("ARC-020");
        let store = FakeKvStore::new();
        block_on(store.write(WriteBatch::new().put(T, b"k".to_vec(), b"old".to_vec())))
            .unwrap()
            .unwrap();
        let full = Error::new(Category::Internal, error_code!("test.disk_full"));
        store.faults().fail_next(FakeKvStore::WRITE, full.clone());
        let batch = WriteBatch::new()
            .put(T, b"k".to_vec(), b"new".to_vec())
            .delete(T, b"k".to_vec())
            .put(T, b"other".to_vec(), b"v".to_vec());
        assert_eq!(block_on(store.write(batch.clone())).unwrap(), Err(full));
        assert_eq!(
            block_on(store.get(T, b"k")).unwrap().unwrap(),
            Some(b"old".to_vec())
        );
        assert_eq!(store.len(T), 1);
        // Applied, the later change to a key wins.
        block_on(store.write(batch)).unwrap().unwrap();
        assert_eq!(block_on(store.get(T, b"k")).unwrap().unwrap(), None);
        assert_eq!(store.len(T), 1);
    }

    #[test]
    fn an_uncertain_batch_is_applied_and_reported_as_failed() {
        covers!("ARC-020");
        let store = FakeKvStore::new();
        let failed = Error::new(Category::Internal, error_code!("test.commit_failed"));
        store
            .faults()
            .fail_next(FakeKvStore::WRITE_UNCERTAIN, failed.clone());
        let batch = WriteBatch::new().put(T, b"k".to_vec(), b"new".to_vec());
        assert_eq!(block_on(store.write(batch)).unwrap(), Err(failed));
        assert_eq!(
            block_on(store.get(T, b"k")).unwrap().unwrap(),
            Some(b"new".to_vec())
        );
    }

    #[test]
    fn a_precondition_that_does_not_hold_aborts_the_whole_batch() {
        covers!("ARC-020");
        let store = FakeKvStore::new();
        let fence = |expected: Option<&[u8]>| {
            WriteBatch::new()
                .put(T, b"x".to_vec(), b"1".to_vec())
                .put(U, b"epoch".to_vec(), b"e2".to_vec())
                .require(U, b"epoch".to_vec(), expected.map(<[u8]>::to_vec))
        };
        // Absent is required and found.
        block_on(store.write(fence(None))).unwrap().unwrap();
        assert_eq!(store.len(T), 1);
        // Absent is required but the key now exists.
        block_on(store.write(WriteBatch::new().delete(T, b"x".to_vec())))
            .unwrap()
            .unwrap();
        let refused = block_on(store.write(fence(None))).unwrap().unwrap_err();
        assert_eq!(refused.code(), PRECONDITION_FAILED);
        assert_eq!(refused.category(), Category::Conflict);
        assert_eq!(store.len(T), 0);
        // Other bytes are required.
        let refused = block_on(store.write(fence(Some(b"e1"))))
            .unwrap()
            .unwrap_err();
        assert_eq!(refused.code(), PRECONDITION_FAILED);
        assert_eq!(store.len(T), 0);
        // The bytes it holds are required.
        block_on(store.write(fence(Some(b"e2")))).unwrap().unwrap();
        assert_eq!(store.len(T), 1);
        // The last precondition given is the one that counts.
        let batch = WriteBatch::new()
            .require(U, b"epoch".to_vec(), Some(b"e2".to_vec()))
            .require(U, b"epoch".to_vec(), None);
        assert!(block_on(store.write(batch)).unwrap().is_err());
    }

    #[test]
    fn an_interjected_change_lands_just_before_the_next_batch_is_checked() {
        covers!("ARC-020");
        // It stands for another tab writing between a read and the batch built on it.
        let store = FakeKvStore::new();
        block_on(store.write(WriteBatch::new().put(U, b"epoch".to_vec(), b"e1".to_vec())))
            .unwrap()
            .unwrap();
        store.interject(U, b"epoch".to_vec(), b"e2".to_vec());
        assert_eq!(
            block_on(store.get(U, b"epoch")).unwrap().unwrap(),
            Some(b"e1".to_vec())
        );
        let fenced = WriteBatch::new()
            .put(T, b"x".to_vec(), b"1".to_vec())
            .require(U, b"epoch".to_vec(), Some(b"e1".to_vec()));
        let refused = block_on(store.write(fenced)).unwrap().unwrap_err();
        assert_eq!(refused.code(), PRECONDITION_FAILED);
        assert_eq!(store.len(T), 0);
        assert_eq!(
            block_on(store.get(U, b"epoch")).unwrap().unwrap(),
            Some(b"e2".to_vec())
        );
    }

    #[test]
    fn an_interjection_can_land_before_any_named_operation() {
        covers!("ARC-020");
        let store = FakeKvStore::new();
        store.interject_at(FakeKvStore::SCAN, T, b"a".to_vec(), b"1".to_vec());
        store.interject_at(FakeKvStore::HAS_BACKUP, T, b"b".to_vec(), b"2".to_vec());
        // Nothing lands before its operation is called.
        assert_eq!(block_on(store.get(T, b"a")).unwrap().unwrap(), None);
        assert_eq!(keys(&store, T, KeyRange::all(), 10), [&b"a"[..]]);
        assert!(!block_on(store.has_backup()).unwrap().unwrap());
        assert_eq!(keys(&store, T, KeyRange::all(), 10), [&b"a"[..], b"b"]);
        store.interject_at(FakeKvStore::GET, T, b"c".to_vec(), b"3".to_vec());
        assert_eq!(
            block_on(store.get(T, b"c")).unwrap().unwrap(),
            Some(b"3".to_vec())
        );
        store.interject_at(FakeKvStore::REMOVE_BACKUP, T, b"d".to_vec(), vec![]);
        block_on(store.remove_backup(None)).unwrap().unwrap();
        assert_eq!(store.len(T), 4);
        store.interject_removal(T, b"a".to_vec());
        assert_eq!(store.len(T), 4);
        block_on(store.write(WriteBatch::new())).unwrap().unwrap();
        assert_eq!(
            keys(&store, T, KeyRange::all(), 10),
            [&b"b"[..], b"c", b"d"]
        );
    }

    #[test]
    fn a_cut_lets_the_chosen_number_of_batches_commit() {
        covers!("ARC-020");
        let store = FakeKvStore::new();
        store.cut_after(2);
        for (index, key) in [b"a", b"b", b"c"].into_iter().enumerate() {
            let result =
                block_on(store.write(WriteBatch::new().put(T, key.to_vec(), vec![]))).unwrap();
            assert_eq!(result.is_ok(), index < 2, "batch {index}");
        }
        assert_eq!(store.len(T), 2);
        assert_eq!(store.committed(), 2);
        store.restore();
        block_on(store.write(WriteBatch::new().put(T, b"c".to_vec(), vec![])))
            .unwrap()
            .unwrap();
        assert_eq!(store.len(T), 3);
    }

    #[test]
    fn a_backup_keeps_the_first_copy_until_removed() {
        covers!("ARC-020");
        let store = FakeKvStore::new();
        block_on(store.write(WriteBatch::new().put(T, b"k".to_vec(), b"v1".to_vec())))
            .unwrap()
            .unwrap();
        assert!(!block_on(store.has_backup()).unwrap().unwrap());
        block_on(store.make_backup(None)).unwrap().unwrap();
        block_on(store.write(WriteBatch::new().put(T, b"k".to_vec(), b"v2".to_vec())))
            .unwrap()
            .unwrap();
        block_on(store.make_backup(None)).unwrap().unwrap();
        assert_eq!(
            store.backup_entries(T),
            Some(vec![(b"k".to_vec(), b"v1".to_vec())])
        );
        block_on(store.remove_backup(None)).unwrap().unwrap();
        assert!(!block_on(store.has_backup()).unwrap().unwrap());
        let refused = Error::new(Category::Internal, error_code!("test.disk_full"));
        store
            .faults()
            .fail_next(FakeKvStore::MAKE_BACKUP, refused.clone());
        assert_eq!(block_on(store.make_backup(None)).unwrap(), Err(refused));
        assert_eq!(store.backup_entries(T), None);
    }

    #[test]
    fn a_fenced_store_makes_and_removes_its_copy_only_while_the_condition_holds() {
        // As the browser's adapter does: no copy is made or removed without a condition, and a
        // condition that does not hold changes nothing (LOC-022, ARC-045).
        covers!("ARC-020", "LOC-022");
        let store = FakeKvStore::fenced();
        block_on(store.write(WriteBatch::new().put(U, b"epoch".to_vec(), b"e1".to_vec())))
            .unwrap()
            .unwrap();
        let held = |value: &[u8]| {
            Some(crate::kv::Precondition {
                table: U,
                key: b"epoch".to_vec(),
                expected: Some(value.to_vec()),
            })
        };
        let refused = |result: Option<Result<(), Error>>| result.unwrap().unwrap_err().code();
        assert_eq!(refused(block_on(store.make_backup(None))), BACKUP_UNFENCED);
        assert_eq!(
            refused(block_on(store.make_backup(held(b"e0")))),
            PRECONDITION_FAILED
        );
        assert!(!block_on(store.has_backup()).unwrap().unwrap());
        block_on(store.make_backup(held(b"e1"))).unwrap().unwrap();
        assert!(block_on(store.has_backup()).unwrap().unwrap());
        assert_eq!(
            refused(block_on(store.remove_backup(None))),
            BACKUP_UNFENCED
        );
        assert_eq!(
            refused(block_on(store.remove_backup(held(b"e2")))),
            PRECONDITION_FAILED
        );
        assert!(block_on(store.has_backup()).unwrap().unwrap());
        block_on(store.remove_backup(held(b"e1"))).unwrap().unwrap();
        assert!(!block_on(store.has_backup()).unwrap().unwrap());
    }

    #[test]
    fn a_copy_cut_short_is_not_reported_and_is_replaced_by_the_next() {
        covers!("ARC-020", "LOC-022");
        let store = FakeKvStore::new();
        block_on(store.write(WriteBatch::new().put(T, b"k".to_vec(), b"v1".to_vec())))
            .unwrap()
            .unwrap();
        store.cut_next_copy();
        assert!(block_on(store.make_backup(None)).unwrap().is_err());
        assert!(store.has_unfinished_copy());
        assert!(!block_on(store.has_backup()).unwrap().unwrap());
        block_on(store.write(WriteBatch::new().put(T, b"k".to_vec(), b"v2".to_vec())))
            .unwrap()
            .unwrap();
        block_on(store.make_backup(None)).unwrap().unwrap();
        assert!(!store.has_unfinished_copy());
        assert!(block_on(store.has_backup()).unwrap().unwrap());
        assert_eq!(
            store.backup_entries(T),
            Some(vec![(b"k".to_vec(), b"v2".to_vec())])
        );
    }
}
