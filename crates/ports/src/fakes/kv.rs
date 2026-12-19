//! An in-memory key-value store with atomic batches and ordered scans.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use firecraft_model::Error;

use super::{Faults, lock};
use crate::kv::{KeyRange, KvEntry, KvStore, Table, WriteBatch, WriteOp};
use crate::maybe_send::BoxFuture;

type Tables = BTreeMap<&'static str, BTreeMap<Vec<u8>, Vec<u8>>>;

/// A [`KvStore`] in memory. A batch is applied to a copy that replaces the data only when every
/// change succeeded, so a failure leaves nothing half-written.
#[derive(Clone, Debug, Default)]
pub struct FakeKvStore {
    tables: Arc<Mutex<Tables>>,
    faults: Faults,
}

impl FakeKvStore {
    /// The operation name of `get`, for [`Faults::fail_next`].
    pub const GET: &'static str = "get";
    /// The operation name of `scan`.
    pub const SCAN: &'static str = "scan";
    /// The operation name of `write`: a queued failure rejects the whole batch.
    pub const WRITE: &'static str = "write";

    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// The number of entries in `table`.
    #[must_use]
    pub fn len(&self, table: Table) -> usize {
        lock(&self.tables)
            .get(table.name())
            .map_or(0, BTreeMap::len)
    }
}

impl KvStore for FakeKvStore {
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let result = match self.faults.take(Self::GET) {
            Some(error) => Err(error),
            None => Ok(lock(&self.tables)
                .get(table.name())
                .and_then(|entries| entries.get(key).cloned())),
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
            None => Ok(lock(&self.tables)
                .get(table.name())
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|(key, _)| range.contains(key))
                        .take(limit)
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                })
                .unwrap_or_default()),
        };
        Box::pin(async move { result })
    }

    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::WRITE) {
            Some(error) => Err(error),
            None => {
                let mut tables = lock(&self.tables);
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
                *tables = next;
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
    use crate::kv::{KeyRange, KvStore, Table, WriteBatch};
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
        covers!("ARC-020", "ARC-024");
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
        covers!("ARC-020", "ARC-024");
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
}
