//! The `KvStore` port: ordered key-value storage with atomic batches and range scans.

use std::ops::Bound;

use firecraft_model::{Category, Error, ErrorCode, error_code};

use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// A table of the store. Names are fixed in code; the store's schemas are registered in
/// `registries/store-schemas.txt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Table(&'static str);

impl Table {
    /// The table called `name`.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// The name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// A range of keys in byte order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRange {
    /// The lower bound.
    pub start: Bound<Vec<u8>>,
    /// The upper bound.
    pub end: Bound<Vec<u8>>,
}

impl KeyRange {
    /// Every key.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            start: Bound::Unbounded,
            end: Bound::Unbounded,
        }
    }

    /// Every key that starts with `prefix`.
    #[must_use]
    pub fn prefix(prefix: &[u8]) -> Self {
        let end = prefix_successor(prefix).map_or(Bound::Unbounded, Bound::Excluded);
        Self {
            start: Bound::Included(prefix.to_vec()),
            end,
        }
    }

    /// Whether `key` lies in the range.
    #[must_use]
    pub fn contains(&self, key: &[u8]) -> bool {
        let above = match &self.start {
            Bound::Included(start) => key >= start.as_slice(),
            Bound::Excluded(start) => key > start.as_slice(),
            Bound::Unbounded => true,
        };
        let below = match &self.end {
            Bound::Included(end) => key <= end.as_slice(),
            Bound::Excluded(end) => key < end.as_slice(),
            Bound::Unbounded => true,
        };
        above && below
    }
}

/// The smallest key greater than every key starting with `prefix`, or `None` if there is none
/// (the prefix is empty or all `0xFF`).
fn prefix_successor(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut end = prefix.to_vec();
    while let Some(last) = end.pop() {
        if let Some(next) = last.checked_add(1) {
            end.push(next);
            return Some(end);
        }
    }
    None
}

/// One key and its value, as a scan returns them.
pub type KvEntry = (Vec<u8>, Vec<u8>);

/// One change in a [`WriteBatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteOp {
    /// Sets `key` to `value`.
    Put {
        /// The table.
        table: Table,
        /// The key.
        key: Vec<u8>,
        /// The value.
        value: Vec<u8>,
    },
    /// Removes `key`, if present.
    Delete {
        /// The table.
        table: Table,
        /// The key.
        key: Vec<u8>,
    },
}

/// The code of the error [`KvStore::write`] returns when the batch's [`Precondition`] does not
/// hold: nothing of the batch was applied (ARC-024, ARC-045).
pub const PRECONDITION_FAILED: ErrorCode = error_code!("kv.precondition.failed");

/// The error of [`PRECONDITION_FAILED`].
#[must_use]
pub const fn precondition_failed() -> Error {
    Error::new(Category::Conflict, PRECONDITION_FAILED)
}

/// The code of the error [`KvStore::make_backup`] and [`KvStore::remove_backup`] return, writing
/// nothing, when they are called without a condition on an adapter where an instance can lose the
/// store without knowing it (the web, ARC-045): there no copy is made or removed unfenced.
pub const BACKUP_UNFENCED: ErrorCode = error_code!("kv.backup.unfenced");

/// The error of [`BACKUP_UNFENCED`].
#[must_use]
pub const fn backup_unfenced() -> Error {
    Error::new(Category::Internal, BACKUP_UNFENCED)
}

/// What a batch requires of one key before any of its changes is applied (ARC-024): that `key`
/// of `table` holds exactly `expected`, or is absent when `expected` is `None`. The store uses it
/// to fence a browser tab that lost the store (ARC-045).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Precondition {
    /// The table.
    pub table: Table,
    /// The key.
    pub key: Vec<u8>,
    /// The bytes the key must hold, or `None` if it must be absent.
    pub expected: Option<Vec<u8>>,
}

/// Writes and deletes prepared in full before the transaction starts, with at most one
/// precondition (ARC-024).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteBatch {
    ops: Vec<WriteOp>,
    precondition: Option<Precondition>,
}

impl WriteBatch {
    /// An empty batch.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ops: Vec::new(),
            precondition: None,
        }
    }

    /// Makes the batch apply only if `key` of `table` holds `expected` (absent when `None`). A
    /// batch carries one precondition (ARC-024): a second call replaces the first.
    #[must_use]
    pub fn require(mut self, table: Table, key: Vec<u8>, expected: Option<Vec<u8>>) -> Self {
        self.precondition = Some(Precondition {
            table,
            key,
            expected,
        });
        self
    }

    /// The precondition, if any.
    #[must_use]
    pub const fn precondition(&self) -> Option<&Precondition> {
        self.precondition.as_ref()
    }

    /// Whether the batch changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Adds a put.
    #[must_use]
    pub fn put(mut self, table: Table, key: Vec<u8>, value: Vec<u8>) -> Self {
        self.ops.push(WriteOp::Put { table, key, value });
        self
    }

    /// Adds a delete.
    #[must_use]
    pub fn delete(mut self, table: Table, key: Vec<u8>) -> Self {
        self.ops.push(WriteOp::Delete { table, key });
        self
    }

    /// The changes, in order; a later change to the same key wins.
    #[must_use]
    pub fn ops(&self) -> &[WriteOp] {
        &self.ops
    }
}

/// Ordered key-value storage (spec 002 section 5, ADR-0006).
///
/// An adapter **must** apply a [`WriteBatch`] atomically, all of it or none of it, so that a
/// crash or power loss at any point leaves the state before or after the batch (LOC-030), and
/// durably before the future completes: the desktop engine commits with its immediate durability
/// (KC-334), IndexedDB opens write transactions with durability `strict` (KC-335). It **must**
/// check the batch's [`Precondition`] inside the same transaction as the changes, and when it
/// does not hold fail with [`PRECONDITION_FAILED`] and apply nothing (ARC-024). It **must**
/// return scans in ascending byte order of the key, and never hold a transaction open across an
/// `await` of the caller or wait inside one for anything but its own requests (ARC-024, KC-089).
/// It **must not** encrypt or interpret values: the `store` crate does that through
/// `KeyProtector`.
///
/// Values are stored already encrypted, so they are plain `Vec<u8>` here.
pub trait KvStore: MaybeSend + MaybeSync {
    /// The value of `key`, if present.
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>>;

    /// Up to `limit` entries of `range`, in ascending key order. To continue, scan again from
    /// just after the last key returned.
    fn scan(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>>;

    /// Applies `batch` atomically, if its precondition holds.
    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>>;

    /// Makes sure a copy of the whole store exists, for the migration of LOC-022: on desktop the
    /// directory `premigration/` inside the store directory, on the web object stores of the
    /// store's own IndexedDB database. A copy that already exists is kept as it is: it holds the
    /// store as it was before the migration that made it, which is the state worth keeping. The
    /// store removes a copy whose migration finished before it asks for a new one (LOC-022). It
    /// fails, and the store starts no migration, when the copy cannot be written.
    ///
    /// `require` is the condition every step of the copy that writes is fenced by: it is checked
    /// as a batch's [`Precondition`] is, in the same transaction as each of those steps, and when
    /// it does not hold the call fails with [`PRECONDITION_FAILED`] and the step writes nothing
    /// (ARC-045). A copy left unfinished that way is never taken for a whole one: the next call
    /// clears it, under its own condition, and starts again. `None` is for a store whose instance
    /// lock is exclusive for the life of the process (desktop); an adapter on which an instance
    /// can lose the store without knowing (the web) refuses it with [`BACKUP_UNFENCED`] and
    /// writes nothing.
    fn make_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>>;

    /// Whether a whole copy of [`KvStore::make_backup`] exists.
    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>>;

    /// Removes the copy of [`KvStore::make_backup`], if any: the store calls it once the
    /// migrated store has been opened successfully (LOC-022), and before it makes the copy of a
    /// new migration when the one it finds belongs to a migration that finished.
    ///
    /// `require` fences the removal as it fences [`KvStore::make_backup`]: when it does not hold,
    /// the call fails with [`PRECONDITION_FAILED`] and the copy is kept, so that an instance that
    /// lost the store cannot remove the copy of the one that holds it (LOC-022, ARC-045). `None`
    /// is refused where `make_backup` refuses it.
    fn remove_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>>;

    /// Closes the store and removes it from the device, for the erasure of SEC-092: the database
    /// first, then the copy of [`KvStore::make_backup`]. On desktop the database file and the
    /// directory of the copy are deleted; on the web the store's IndexedDB database, which holds
    /// the copy, and any older copy beside it. Both steps are tried; the first failure is
    /// returned. The instance lock is not the store's and stays.
    ///
    /// Afterwards every call fails: the caller asks its source for a new store.
    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>>;
}

#[cfg(test)]
mod tests {
    use super::KeyRange;
    use firecraft_testkit::covers;

    #[test]
    fn prefix_ranges_cover_exactly_the_prefix() {
        covers!("ARC-020");
        let range = KeyRange::prefix(b"ab");
        assert!(range.contains(b"ab"));
        assert!(range.contains(b"ab\x00"));
        assert!(range.contains(b"ab\xff\xff"));
        assert!(!range.contains(b"aa\xff"));
        assert!(!range.contains(b"ac"));
        let range = KeyRange::prefix(b"a\xff");
        assert!(range.contains(b"a\xff\xff"));
        assert!(!range.contains(b"b"));
        let range = KeyRange::prefix(b"\xff\xff");
        assert!(range.contains(b"\xff\xff\x01"));
        assert!(!range.contains(b"\xff\xfe"));
        assert!(KeyRange::prefix(b"").contains(b"anything"));
        assert!(KeyRange::all().contains(b""));
    }
}
