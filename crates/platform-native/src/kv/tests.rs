//! Unit tests of the redb adapter: what needs its private parts (a copy that fails as a full disk
//! would, the mapping of errors). The behaviour on real files is in `tests/store.rs`.

use std::io;
use std::ops::Bound;
use std::path::Path;
use std::sync::Arc;

use firecraft_model::{Category, FactValue};
use firecraft_ports::fakes::{FakeClock, FakeLogSink};
use firecraft_ports::{KeyRange, KvStore, Logger, Table, WriteBatch};
use firecraft_testkit::kv::block_on;
use firecraft_testkit::{TempDir, covers};

use super::{
    BACKUP_DIR, BACKUP_PARTIAL, COPY_CHUNK_BYTES, RedbStore, STORE_ACCESS_DENIED, STORE_DAMAGED,
    STORE_DISK_FULL, STORE_FILE, STORE_IO_FAILED, STORE_LOCATION_LINK, WRITE_DURABILITY,
    cause_text, io_error, is_empty_range, location_error,
};

const T: Table = Table::new("records");

fn open(dir: &Path) -> RedbStore {
    let logger = Logger::new(Arc::new(FakeLogSink::new()), Arc::new(FakeClock::default()));
    block_on(RedbStore::open(dir.to_path_buf(), logger)).unwrap()
}

fn fill(store: &RedbStore, count: usize, size: usize) {
    let mut batch = WriteBatch::new();
    for index in 0..count {
        batch = batch.put(
            T,
            format!("k{index:06}").into_bytes(),
            vec![u8::try_from(index % 251).unwrap(); size],
        );
    }
    block_on(store.write(batch)).unwrap();
}

/// Every write transaction asks `redb` for `Immediate` durability itself, which LOC-030 names,
/// rather than relying on it being the default of the version in use (KC-334).
#[test]
fn every_write_transaction_asks_for_immediate_durability() {
    covers!("LOC-030");
    assert!(matches!(WRITE_DURABILITY, redb::Durability::Immediate));
}

#[test]
fn a_copy_that_cannot_be_written_leaves_no_copy_and_the_store_usable() {
    covers!("LOC-022");
    let temp = TempDir::new("firecraft-kv-unit-full").unwrap();
    let dir = temp.path().join("store");
    let store = open(&dir);
    fill(&store, 8, 1024);
    // The disk fills after a little more than one value of the copy.
    block_on(store.fail_copy_after(1_500)).unwrap();
    let error = block_on(store.make_backup(None)).unwrap_err();
    assert_eq!(error.code(), STORE_DISK_FULL);
    assert_eq!(error.category(), Category::Quota);
    // No copy, whole or partial, is left: the migration does not start, and nothing claims a
    // copy exists.
    assert!(!block_on(store.has_backup()).unwrap());
    assert_eq!(block_on(store.backup_size()).unwrap(), None);
    assert!(!dir.join(BACKUP_DIR).exists());
    assert!(!dir.join(BACKUP_PARTIAL).exists());
    // The store itself is untouched and goes on.
    assert_eq!(
        block_on(store.scan(T, KeyRange::all(), usize::MAX))
            .unwrap()
            .len(),
        8
    );
    fill(&store, 9, 16);
    block_on(store.fail_copy_after(usize::MAX)).unwrap();
    block_on(store.make_backup(None)).unwrap();
    assert!(block_on(store.has_backup()).unwrap());
    // Its size is that of its file, for Settings → Data (LOC-073).
    let file = std::fs::metadata(dir.join(BACKUP_DIR).join(STORE_FILE)).unwrap();
    assert_eq!(block_on(store.backup_size()).unwrap(), Some(file.len()));
}

#[test]
fn a_store_larger_than_one_copy_transaction_is_copied_whole() {
    covers!("LOC-022");
    let temp = TempDir::new("firecraft-kv-unit-chunks").unwrap();
    let dir = temp.path().join("store");
    let store = open(&dir);
    // Two and a half chunks of the copy, so that it takes three transactions.
    let size = 64 * 1024;
    let count = COPY_CHUNK_BYTES * 5 / 2 / size;
    fill(&store, count, size);
    let before = block_on(store.scan(T, KeyRange::all(), usize::MAX)).unwrap();
    block_on(store.make_backup(None)).unwrap();
    drop(store);
    let copy = open(&dir.join(BACKUP_DIR));
    let copied = block_on(copy.scan(T, KeyRange::all(), usize::MAX)).unwrap();
    assert_eq!(copied.len(), count);
    assert!(copied == before, "the copy differs from the store");
    assert!(dir.join(BACKUP_DIR).join(STORE_FILE).is_file());
}

#[test]
fn errors_carry_a_code_by_kind_and_nothing_the_system_said() {
    covers!("SEC-040");
    let cases = [
        (io::ErrorKind::StorageFull, STORE_DISK_FULL),
        (io::ErrorKind::QuotaExceeded, STORE_DISK_FULL),
        (io::ErrorKind::PermissionDenied, STORE_ACCESS_DENIED),
        (io::ErrorKind::InvalidData, STORE_DAMAGED),
        (io::ErrorKind::Other, STORE_IO_FAILED),
    ];
    for (kind, code) in cases {
        let error = io_error(&io::Error::new(kind, "C:\\Users\\someone\\secret"));
        assert_eq!(error.code(), code, "{kind:?}");
        assert!(!format!("{error:?}").contains("secret"), "{error:?}");
    }
    let link = location_error(&super::paths::link_error());
    assert_eq!(link.code(), STORE_LOCATION_LINK);
    // The system's own error of an invalid argument has the same kind and tells of no link.
    let system = io::Error::from_raw_os_error(if cfg!(windows) { 87 } else { 22 });
    assert_eq!(system.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(location_error(&system).code(), STORE_IO_FAILED);
    assert_eq!(
        cause_text(&io_error(&io::ErrorKind::StorageFull.into())).as_str(),
        "disk_full"
    );
    let commit = super::commit_error(redb::CommitError::Storage(redb::StorageError::Io(
        io::ErrorKind::StorageFull.into(),
    )));
    assert_eq!(commit.code(), super::COMMIT_FAILED);
    assert!(
        commit.facts().iter().any(
            |fact| matches!(fact.value, FactValue::Static(text) if text.as_str() == "disk_full")
        ),
        "{commit:?}"
    );
}

#[test]
fn a_range_that_ends_before_it_starts_is_empty_without_asking_the_engine() {
    covers!("ARC-024");
    let range = |start: Bound<&[u8]>, end: Bound<&[u8]>| KeyRange {
        start: start.map(<[u8]>::to_vec),
        end: end.map(<[u8]>::to_vec),
    };
    assert!(is_empty_range(&range(
        Bound::Included(b"b"),
        Bound::Included(b"a")
    )));
    assert!(is_empty_range(&range(
        Bound::Excluded(b"a"),
        Bound::Included(b"a")
    )));
    assert!(is_empty_range(&range(
        Bound::Included(b"a"),
        Bound::Excluded(b"a")
    )));
    assert!(!is_empty_range(&range(
        Bound::Included(b"a"),
        Bound::Included(b"a")
    )));
    assert!(!is_empty_range(&range(
        Bound::Unbounded,
        Bound::Excluded(b"")
    )));
    assert!(!is_empty_range(&KeyRange::all()));
    assert!(!is_empty_range(&KeyRange::prefix(b"\xff")));
}

/// Destroying the store closes it and deletes its database file, then the copy; afterwards every
/// call fails, and the store opened next in the same place is a new, empty one (SEC-092).
#[test]
fn destroying_the_store_deletes_its_file_and_its_copy() {
    covers!("SEC-092", "LOC-022");
    let temp = TempDir::new("firecraft-kv-unit-destroy").unwrap();
    let dir = temp.path().join("store");
    let store = open(&dir);
    fill(&store, 4, 16);
    block_on(store.make_backup(None)).unwrap();
    assert!(dir.join(STORE_FILE).exists());
    assert!(dir.join(BACKUP_DIR).exists());
    block_on(store.destroy()).unwrap();
    assert!(!dir.join(STORE_FILE).exists(), "the database file is gone");
    assert!(!dir.join(BACKUP_DIR).exists(), "the copy is gone");
    assert!(!dir.join(BACKUP_PARTIAL).exists());
    let after = block_on(store.scan(T, KeyRange::all(), usize::MAX)).unwrap_err();
    assert_eq!(after.code(), super::ENGINE_FAILED);
    drop(store);
    let next = open(&dir);
    assert!(
        block_on(next.scan(T, KeyRange::all(), usize::MAX))
            .unwrap()
            .is_empty()
    );
}
