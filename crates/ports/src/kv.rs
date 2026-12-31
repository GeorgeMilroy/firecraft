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

/// The code of the error of every call once the store is closed: by FireCraft, or by the platform
/// ([`KvStore::is_closed`]). Nothing was read or written.
pub const STORE_CLOSED: ErrorCode = error_code!("store.closed");

/// The error of [`STORE_CLOSED`].
#[must_use]
pub const fn store_closed() -> Error {
    Error::new(Category::Internal, STORE_CLOSED)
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

/// One change to the store's keys in a [`WholeBatch`], each named as LOC-067 names it.
#[derive(Clone, PartialEq, Eq)]
pub enum KeyChange {
    /// Sets the name to bytes: a wrapped key, a saved service account key as it is kept, or the
    /// `passphrase` record (SEC-078).
    PutBytes {
        /// The name.
        name: String,
        /// The bytes.
        value: Vec<u8>,
    },
    /// Sets the name to the key object the `KeyProtector` adapter holds for it, which no byte
    /// can stand for: what removing the passphrase stores (SEC-130).
    PutHeld {
        /// The name.
        name: String,
    },
    /// Removes the name, if present.
    Delete {
        /// The name.
        name: String,
    },
}

/// Names only: a wrapped key is of no use without the passphrase, and is still not shown
/// (SEC-040).
impl std::fmt::Debug for KeyChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PutBytes { name, value } => {
                write!(f, "PutBytes({name:?}, <{} bytes>)", value.len())
            }
            Self::PutHeld { name } => write!(f, "PutHeld({name:?})"),
            Self::Delete { name } => write!(f, "Delete({name:?})"),
        }
    }
}

/// One change to the copy kept before a migration (LOC-022) in a [`WholeBatch`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyChange {
    /// Removes the whole copy, finished or not (LOC-073).
    Clear,
    /// Changes one record of the copy.
    Record(WriteOp),
    /// Changes one key of the copy.
    Key(KeyChange),
}

/// Records, keys and the copy kept before a migration, changed at once (ARC-024): prepared in
/// full beforehand, like a [`WriteBatch`], whose precondition is the whole batch's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WholeBatch {
    /// The changes to the records, with the precondition of the whole batch.
    pub records: WriteBatch,
    /// The changes to the keys, in order.
    pub keys: Vec<KeyChange>,
    /// The changes to the copy, in order.
    pub copy: Vec<CopyChange>,
}

/// The one operation that writes records, keys and the copy together (ARC-024), on an adapter
/// that keeps all three in one database: the web, in one IndexedDB transaction over every object
/// store. Desktop has none until SEC-004 (M13), and its [`KvStore::whole`] gives none.
///
/// Only setting, changing and removing the web passphrase (SEC-130) and a deletion that also
/// removes the copy (LOC-073) use it.
pub trait WholeStoreWrite: MaybeSend + MaybeSync {
    /// Applies `batch` atomically and durably, as [`KvStore::write`] applies a batch, if the
    /// precondition of its records holds, which is all it reads inside the transaction.
    ///
    /// A batch without a precondition fails with [`BACKUP_UNFENCED`] and changes nothing: the
    /// adapter that has this operation is one on which an instance can lose the store without
    /// knowing (ARC-045). A [`KeyChange::PutHeld`] whose key the `KeyProtector` does not hold
    /// fails with [`NO_SUCH_KEY`](crate::keys::NO_SUCH_KEY), and nothing is changed.
    fn write_whole(&self, batch: WholeBatch) -> BoxFuture<'_, Result<(), Error>>;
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

    /// The size of the copy of [`KvStore::make_backup`] in bytes, for **Settings → Data**
    /// (LOC-073): `None` when there is no whole copy, or when the adapter cannot tell. On desktop
    /// it is the size of the copy's files; on the web, that of its records' keys and values as
    /// written, since the browser reports no size of an object store.
    fn backup_size(&self) -> BoxFuture<'_, Result<Option<u64>, Error>> {
        Box::pin(async { Ok(None) })
    }

    /// The operation that writes records, keys and the copy at once, where the adapter keeps all
    /// three in one database ([`WholeStoreWrite`], ARC-024): the web's. `None` on desktop.
    fn whole(&self) -> Option<&dyn WholeStoreWrite> {
        None
    }

    /// Whether the platform closed the store behind the caller's back, so that every later call
    /// fails with [`STORE_CLOSED`]: a browser does so when the user clears the site's data, when
    /// it evicts them, or when another tab upgrades the database (LOC-069). `false` on desktop,
    /// where nothing closes the store but FireCraft.
    fn is_closed(&self) -> bool {
        false
    }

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
