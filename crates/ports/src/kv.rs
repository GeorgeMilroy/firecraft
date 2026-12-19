//! The `KvStore` port: ordered key-value storage with atomic batches and range scans.

use std::ops::Bound;

use firecraft_model::Error;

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

/// Writes and deletes prepared in full before the transaction starts (ARC-024).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteBatch {
    ops: Vec<WriteOp>,
}

impl WriteBatch {
    /// An empty batch.
    #[must_use]
    pub const fn new() -> Self {
        Self { ops: Vec::new() }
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
/// An adapter **must** apply a [`WriteBatch`] atomically, all of it or none of it, and durably
/// before the future completes; return scans in ascending byte order of the key; and never hold a
/// transaction open across an `await` of the caller (ARC-024, KC-089). It **must not** encrypt or
/// interpret values: the `store` crate does that through `KeyProtector`.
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

    /// Applies `batch` atomically.
    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>>;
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
