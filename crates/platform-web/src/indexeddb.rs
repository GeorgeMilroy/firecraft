//! How the browser's store lays the `KvStore` port out in IndexedDB, as plain data, so that
//! desktop tests check it: the names of the databases and object stores, the key of each record,
//! the key range of each scan, and the error each failure of the browser becomes. The code that
//! calls IndexedDB (`crate::kv`) only turns these values into JavaScript ones.
//!
//! ## Keys
//!
//! IndexedDB compares two strings by their UTF-16 code units, an array after every string, and
//! two arrays element by element, a shorter one first when it is a prefix of the longer (W3C
//! Indexed Database API 3.0, "compare two keys"). The port compares keys as byte strings. A key's
//! bytes are therefore written as a string of the code units 0 to 255, one per byte, in order:
//! two such strings compare as their bytes do, and the store's own keys, which are ASCII by
//! construction (LOC-063), are stored as the very strings the store writes.
//!
//! The port's table `records`, the only one the store uses (LOC-063), keeps those strings as its
//! keys in the object store `records`. Any other table, which only the conformance suite of
//! ADR-0006 writes, shares the object store under the key `[table, string]`: every array sorts
//! after every string, and two arrays of different tables never interleave, so a scan of one
//! table can be bounded so that it reaches no key of another.
//!
//! ## The copy before a migration
//!
//! The copy of LOC-022 lives in object stores of the store's own database: what `records` and
//! `keys` hold is copied into [`COPY_RECORDS`] and [`COPY_KEYS`], and the mark [`COMPLETE`] is
//! written into [`COPY_STATE`] last. Every transaction that writes the copy also reads the
//! epoch record in `records`, so the copy is made, marked and removed only while the tab holds
//! the store (ARC-045). Version 1 of the database kept the copy in a second database,
//! `<name>-premigration` ([`legacy_copy_name`]); version 2 adds the object stores of the copy,
//! and the second database is adopted or deleted under the same condition, once the store is
//! held.

use std::ops::Bound;

use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::{KeyRange, Table};

/// The database of the store (spec 004, section 3).
pub const DATABASE: &str = "firecraft";
/// The version of the database's schema. Version 1 declared `records` and `keys`, so that the
/// key vault needs no upgrade (LOC-067); version 2 adds the object stores of the copy before a
/// migration (LOC-022). A database of a higher version was written by a newer build, and is
/// refused untouched (LOC-023): IndexedDB itself refuses to open it at a lower version.
pub const SCHEMA_VERSION: u32 = 2;
/// The object store of the records, and the port's table of the store (LOC-063).
pub const RECORDS: &str = "records";
/// The object store of the WebCrypto keys (LOC-067): key objects while no passphrase is set, and
/// under one the wrapped keys, the saved service account keys and the `passphrase` record
/// (SEC-078). The copy before a migration copies it with the records.
pub const KEYS: &str = "keys";
/// The object store of the copy of `records` (LOC-022).
pub const COPY_RECORDS: &str = "premigration_records";
/// The object store of the copy of `keys` (LOC-022).
pub const COPY_KEYS: &str = "premigration_keys";
/// The object store that says whether the copy is whole.
pub const COPY_STATE: &str = "premigration_state";
/// The key, in [`COPY_STATE`], of the mark written last, once the copy is whole.
pub const COMPLETE: &str = "complete";
/// The object stores of the store's database, in the order version 1 and version 2 added them.
pub const STORE_OBJECT_STORES: [&str; 5] = [RECORDS, KEYS, COPY_RECORDS, COPY_KEYS, COPY_STATE];
/// The object stores of the copy, which removing it clears in one transaction.
pub const COPY_OBJECT_STORES: [&str; 3] = [COPY_RECORDS, COPY_KEYS, COPY_STATE];
/// What is copied where: each object store of the store and the object store of its copy.
pub const COPIED: [(&str, &str); 2] = [(RECORDS, COPY_RECORDS), (KEYS, COPY_KEYS)];
/// How many records one transaction of the copy reads and writes.
pub const COPY_PAGE: u32 = 256;
/// What the name of the second database, where version 1 kept the copy, adds to the store's name:
/// `firecraft-premigration`.
pub const LEGACY_COPY_SUFFIX: &str = "-premigration";
/// The object store of that database that says whether its copy is whole, under [`COMPLETE`].
pub const LEGACY_STATE: &str = "state";
/// What a whole copy in that database is adopted as: each of its object stores and the object
/// store of the copy in the store's database.
pub const LEGACY_COPIED: [(&str, &str); 2] = [(RECORDS, COPY_RECORDS), (KEYS, COPY_KEYS)];
/// The name of the Web Lock that the tab writing to the store holds (ARC-045, LOC-031).
pub const LOCK_NAME: &str = "firecraft-store";

/// The name of the second database where version 1 kept the copy of `database`.
#[must_use]
pub fn legacy_copy_name(database: &str) -> String {
    format!("{database}{LEGACY_COPY_SUFFIX}")
}

/// The object stores the upgrade of a database that holds `existing` must create, in order:
/// every object store of [`STORE_OBJECT_STORES`] it lacks. A new database (version 0) gets all of
/// them, one of version 1 the three of the copy; nothing already there is touched, so the
/// records and keys of version 1 stay as they are.
#[must_use]
pub fn stores_to_create(existing: &[String]) -> Vec<&'static str> {
    STORE_OBJECT_STORES
        .into_iter()
        .filter(|store| !existing.iter().any(|name| name == store))
        .collect()
}

/// A key of the object store `records`, or a bound of a scan of it, in the form IndexedDB
/// compares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdbKey {
    /// A key of the table `records`: its bytes as a string of code units 0 to 255.
    Text(String),
    /// `[table, text]`: a key of any other table.
    Pair(String, String),
    /// `[table]`: below every key of that table and above every key of a table that sorts first.
    TableStart(String),
    /// `[table, []]`: above every key of that table and below every key of a table that sorts
    /// after it.
    TableEnd(String),
    /// `[]`: above every string, so above every key of the table `records`.
    FirstArray,
}

/// One end of a range of [`IdbKey`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdbBound {
    /// No bound.
    Unbounded,
    /// The key is in the range.
    Included(IdbKey),
    /// The key is not.
    Excluded(IdbKey),
}

/// The range of a scan, as `IDBKeyRange` takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdbRange {
    /// The lower end.
    pub lower: IdbBound,
    /// The upper end.
    pub upper: IdbBound,
}

/// `bytes` as a string of the code units 0 to 255, one per byte.
#[must_use]
pub fn text_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| char::from(*byte)).collect()
}

/// The bytes of a string that [`text_of`] made, or `None` if it holds a code unit above 255,
/// which no key this adapter wrote does.
#[must_use]
pub fn bytes_of(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|character| u8::try_from(u32::from(character)).ok())
        .collect()
}

/// The key of `key` of `table` in the object store `records`.
#[must_use]
pub fn key_of(table: Table, key: &[u8]) -> IdbKey {
    if table.name() == RECORDS {
        IdbKey::Text(text_of(key))
    } else {
        IdbKey::Pair(table.name().to_owned(), text_of(key))
    }
}

/// The range of [`IdbKey`]s that holds exactly the keys of `table` in `range`, or `None` when
/// the range holds no key at all, which `IDBKeyRange` refuses to express (its lower end above
/// its upper, or one key with an end excluded).
#[must_use]
pub fn range_of(table: Table, range: &KeyRange) -> Option<IdbRange> {
    if is_empty(range) {
        return None;
    }
    let records = table.name() == RECORDS;
    let bound = |end: &Bound<Vec<u8>>| match end {
        Bound::Included(key) => Some(IdbBound::Included(key_of(table, key))),
        Bound::Excluded(key) => Some(IdbBound::Excluded(key_of(table, key))),
        Bound::Unbounded => None,
    };
    let lower = bound(&range.start).unwrap_or_else(|| {
        if records {
            IdbBound::Unbounded
        } else {
            IdbBound::Excluded(IdbKey::TableStart(table.name().to_owned()))
        }
    });
    let upper = bound(&range.end).unwrap_or_else(|| {
        if records {
            IdbBound::Excluded(IdbKey::FirstArray)
        } else {
            IdbBound::Excluded(IdbKey::TableEnd(table.name().to_owned()))
        }
    });
    Some(IdbRange { lower, upper })
}

/// Whether `range` holds no byte string at all.
fn is_empty(range: &KeyRange) -> bool {
    let (start, start_included) = match &range.start {
        Bound::Included(key) => (key, true),
        Bound::Excluded(key) => (key, false),
        Bound::Unbounded => return false,
    };
    let (end, end_included) = match &range.end {
        Bound::Included(key) => (key, true),
        Bound::Excluded(key) => (key, false),
        Bound::Unbounded => return false,
    };
    start > end || (start == end && !(start_included && end_included))
}

/// How many entries one request of a scan asks for: IndexedDB counts in 32 bits, and reads a
/// count of 0 as "no limit", so a scan with a limit of 0 must not reach it (`None`).
#[must_use]
pub fn request_count(limit: usize) -> Option<u32> {
    if limit == 0 {
        None
    } else {
        Some(u32::try_from(limit).unwrap_or(u32::MAX))
    }
}

/// Whether a request whose `readyState` reads `state` has ended: `done` once its `success` or
/// `error` event has been fired, `pending` before (W3C Indexed Database API 3.0, `IDBRequest`).
/// An ended request fires no event again, so its outcome is read as it stands; anything else,
/// a value no engine gives included, is waited for.
#[must_use]
pub fn request_ended(state: Option<&str>) -> bool {
    state == Some("done")
}

/// The browser's IndexedDB is missing: the page is in a browser or a mode that offers none.
pub const UNAVAILABLE: ErrorCode = error_code!("store.unavailable");
/// The connection was closed because another tab deletes or upgrades the database; the store
/// must be opened again.
pub const CLOSED: ErrorCode = error_code!("store.closed");
/// The device is out of the space the browser grants the origin.
pub const DISK_FULL: ErrorCode = error_code!("store.disk_full");
/// The database was written by a newer build, with a schema this one does not know.
pub const FORMAT_UNSUPPORTED: ErrorCode = error_code!("store.format_unsupported");
/// A transaction was aborted by the browser: nothing of its batch was written.
pub const WRITE_ABORTED: ErrorCode = error_code!("store.write_aborted");
/// A value read is not the bytes this adapter writes.
pub const DAMAGED: ErrorCode = error_code!("store.damaged");
/// The browser failed in reading or writing the database.
pub const IO_FAILED: ErrorCode = error_code!("store.io_failed");
/// The browser refused a call that this adapter makes as the specification allows.
pub const ENGINE_FAILED: ErrorCode = error_code!("store.engine_failed");
/// The browser offers no Web Locks, so no tab can hold the store: nothing is written (ARC-045).
pub const LOCKS_UNAVAILABLE: ErrorCode = error_code!("store.locks_unavailable");

/// What a failure of a transaction or a request becomes, from the name of the browser's
/// `DOMException` (or `None` when it gave none). Its message is never kept (SEC-040).
#[must_use]
pub fn error_for(name: Option<&str>, writing: bool) -> Error {
    match name {
        Some("QuotaExceededError") => Error::new(Category::Quota, DISK_FULL),
        Some("VersionError") => Error::new(Category::Unsupported, FORMAT_UNSUPPORTED),
        Some("InvalidStateError") => Error::new(Category::Internal, CLOSED),
        Some("UnknownError") => Error::new(Category::Internal, IO_FAILED),
        Some("AbortError") | None if writing => Error::new(Category::Internal, WRITE_ABORTED),
        _ => Error::new(Category::Internal, ENGINE_FAILED),
    }
}

/// The error of a store whose browser has no IndexedDB.
#[must_use]
pub const fn unavailable() -> Error {
    Error::new(Category::Unsupported, UNAVAILABLE)
}

/// The error of a connection closed for another tab.
#[must_use]
pub const fn closed() -> Error {
    Error::new(Category::Internal, CLOSED)
}

/// The error of a value that is not the bytes this adapter writes.
#[must_use]
pub const fn damaged() -> Error {
    Error::new(Category::Internal, DAMAGED)
}

/// The error of a call the browser refused.
#[must_use]
pub const fn engine_failed() -> Error {
    Error::new(Category::Internal, ENGINE_FAILED)
}

/// The error of a browser without Web Locks. Neither ARC-045 nor ARC-046 says what such a
/// browser does; a tab that cannot hold the lock cannot show that it alone writes, so it writes
/// nothing.
#[must_use]
pub const fn locks_unavailable() -> Error {
    Error::new(Category::Unsupported, LOCKS_UNAVAILABLE)
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;
    use std::ops::Bound;

    use super::{
        COPIED, COPY_OBJECT_STORES, IdbBound, IdbKey, IdbRange, KEYS, LEGACY_COPIED, RECORDS,
        STORE_OBJECT_STORES, bytes_of, error_for, key_of, legacy_copy_name, range_of,
        request_count, stores_to_create, text_of,
    };
    use firecraft_model::Category;
    use firecraft_ports::{KeyRange, Table};
    use firecraft_testkit::covers;

    /// A key as IndexedDB compares it: a string of UTF-16 code units, or an array.
    #[derive(Debug)]
    enum Model {
        Text(Vec<u16>),
        Array(Vec<Model>),
    }

    /// IndexedDB's "compare two keys" for strings and arrays: an array is greater than any
    /// string, strings compare by code unit, arrays element by element and then by length.
    fn compare(a: &Model, b: &Model) -> Ordering {
        match (a, b) {
            (Model::Text(a), Model::Text(b)) => a.cmp(b),
            (Model::Text(_), Model::Array(_)) => Ordering::Less,
            (Model::Array(_), Model::Text(_)) => Ordering::Greater,
            (Model::Array(a), Model::Array(b)) => a
                .iter()
                .zip(b)
                .map(|(a, b)| compare(a, b))
                .find(|order| *order != Ordering::Equal)
                .unwrap_or_else(|| a.len().cmp(&b.len())),
        }
    }

    fn text(value: &str) -> Model {
        Model::Text(value.encode_utf16().collect())
    }

    fn model(key: &IdbKey) -> Model {
        match key {
            IdbKey::Text(value) => text(value),
            IdbKey::Pair(table, value) => Model::Array(vec![text(table), text(value)]),
            IdbKey::TableStart(table) => Model::Array(vec![text(table)]),
            IdbKey::TableEnd(table) => Model::Array(vec![text(table), Model::Array(vec![])]),
            IdbKey::FirstArray => Model::Array(vec![]),
        }
    }

    /// Whether IndexedDB would return `key` for `range`.
    fn in_range(key: &IdbKey, range: &IdbRange) -> bool {
        let key = model(key);
        let above = match &range.lower {
            IdbBound::Unbounded => true,
            IdbBound::Included(lower) => compare(&key, &model(lower)) != Ordering::Less,
            IdbBound::Excluded(lower) => compare(&key, &model(lower)) == Ordering::Greater,
        };
        let below = match &range.upper {
            IdbBound::Unbounded => true,
            IdbBound::Included(upper) => compare(&key, &model(upper)) != Ordering::Greater,
            IdbBound::Excluded(upper) => compare(&key, &model(upper)) == Ordering::Less,
        };
        above && below
    }

    /// Whether `IDBKeyRange.bound` accepts the range: lower not above upper, and equal ends both
    /// included.
    fn expressible(range: &IdbRange) -> bool {
        let end = |bound: &IdbBound| match bound {
            IdbBound::Unbounded => None,
            IdbBound::Included(key) => Some((model(key), true)),
            IdbBound::Excluded(key) => Some((model(key), false)),
        };
        match (end(&range.lower), end(&range.upper)) {
            (Some((lower, lower_in)), Some((upper, upper_in))) => match compare(&lower, &upper) {
                Ordering::Less => true,
                Ordering::Equal => lower_in && upper_in,
                Ordering::Greater => false,
            },
            _ => true,
        }
    }

    const TABLES: [Table; 5] = [
        Table::new(RECORDS),
        Table::new("conformance"),
        Table::new("conformance2"),
        Table::new("conformance_other"),
        Table::new("r"),
    ];

    /// Every byte string of up to three bytes over an alphabet that holds the edges: 0x00, the
    /// last ASCII byte, the first byte above ASCII, 0xFF, and the separator the store writes.
    fn keys() -> Vec<Vec<u8>> {
        let alphabet = [0x00_u8, b'/', b'a', b'b', 0x80, 0xff];
        let mut keys = vec![Vec::new()];
        let mut last = vec![Vec::new()];
        for _ in 0..3 {
            last = last
                .iter()
                .flat_map(|key: &Vec<u8>| {
                    alphabet.iter().map(move |byte| {
                        let mut longer = key.clone();
                        longer.push(*byte);
                        longer
                    })
                })
                .collect();
            keys.extend(last.iter().cloned());
        }
        keys
    }

    #[test]
    fn a_key_is_kept_as_a_string_of_its_bytes_and_read_back_whole() {
        covers!("ARC-024", "LOC-063");
        for key in keys() {
            assert_eq!(bytes_of(&text_of(&key)), Some(key.clone()));
        }
        // The store's own keys are the strings it writes, unchanged.
        let store_key = "settings/g1/00ff7a";
        assert_eq!(text_of(store_key.as_bytes()), store_key);
        assert_eq!(
            key_of(Table::new(RECORDS), store_key.as_bytes()),
            IdbKey::Text(store_key.to_owned())
        );
        // A code unit above 255 is no key this adapter wrote.
        assert_eq!(bytes_of("caf\u{e9}"), Some(vec![b'c', b'a', b'f', 0xe9]));
        assert_eq!(bytes_of("\u{100}"), None);
        assert_eq!(bytes_of("\u{1f600}"), None);
    }

    #[test]
    fn indexeddb_orders_the_keys_of_a_table_as_their_bytes() {
        covers!("ARC-024", "LOC-063");
        let keys = keys();
        for table in TABLES {
            for a in &keys {
                for b in &keys {
                    assert_eq!(
                        compare(&model(&key_of(table, a)), &model(&key_of(table, b))),
                        a.cmp(b),
                        "{table:?} {a:?} {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_keys_the_store_writes_sort_as_the_store_assumes() {
        // LOC-063: generations in decimal, sequence numbers and hashes in hexadecimal, the
        // store's own records under `_meta/`. The store reads them in byte order; IndexedDB
        // must give the same order for the strings that hold them.
        covers!("LOC-063");
        let mut written = vec![
            "_meta/g1/count",
            "_meta/g1/current/settings",
            "_meta/g1/epoch",
            "_meta/g1/format",
            "_meta/g1/next/settings",
            "_meta/g10/count",
            "_meta/g2/count",
            "connections/g1/0000000000000000000000000000000000000000000000000000000000000000",
            "connections/g1/ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            "events/g1/0000000000000001",
            "events/g1/0000000000000010",
            "events/g1/00000000000000ff",
            "events/g1/0000000000000100",
            "events/g12/0000000000000001",
            "events/g2/0000000000000001",
            "settings/g1/7a",
        ];
        written.reverse();
        let mut by_bytes = written.clone();
        by_bytes.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        let mut by_indexeddb = written;
        by_indexeddb.sort_by(|a, b| {
            compare(
                &model(&key_of(Table::new(RECORDS), a.as_bytes())),
                &model(&key_of(Table::new(RECORDS), b.as_bytes())),
            )
        });
        assert_eq!(by_indexeddb, by_bytes);
    }

    #[test]
    fn a_scan_reaches_exactly_the_keys_of_its_table_in_its_range() {
        covers!("ARC-024");
        let keys = keys();
        let ends: Vec<Bound<Vec<u8>>> = [&b""[..], b"\x00", b"a", b"a\xff", b"b", b"\xff\xff"]
            .iter()
            .flat_map(|key| [Bound::Included(key.to_vec()), Bound::Excluded(key.to_vec())])
            .chain([Bound::Unbounded])
            .collect();
        let mut ranges: Vec<KeyRange> = Vec::new();
        for start in &ends {
            for end in &ends {
                ranges.push(KeyRange {
                    start: start.clone(),
                    end: end.clone(),
                });
            }
        }
        ranges.extend([b"a".as_slice(), b"\xff", b""].map(KeyRange::prefix));
        for table in TABLES {
            for range in &ranges {
                let stored = range_of(table, range);
                if let Some(stored) = &stored {
                    assert!(expressible(stored), "{table:?} {range:?} -> {stored:?}");
                }
                for other in TABLES {
                    for key in &keys {
                        let wanted = other == table && range.contains(key);
                        let found = stored
                            .as_ref()
                            .is_some_and(|stored| in_range(&key_of(other, key), stored));
                        assert_eq!(found, wanted, "{table:?} {range:?} {other:?} {key:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_request_that_has_ended_is_read_as_it_stands_and_any_other_is_waited_for() {
        // A handler set on a request that has already fired its event would wait for ever.
        covers!("ARC-024");
        assert!(super::request_ended(Some("done")));
        assert!(!super::request_ended(Some("pending")));
        assert!(!super::request_ended(None));
        assert!(!super::request_ended(Some("DONE")));
    }

    #[test]
    fn a_scan_of_no_entries_never_reaches_indexeddb() {
        // IndexedDB reads a count of 0 as no limit.
        covers!("ARC-024");
        assert_eq!(request_count(0), None);
        assert_eq!(request_count(1), Some(1));
        assert_eq!(request_count(usize::MAX), Some(u32::MAX));
    }

    #[test]
    fn the_copy_lives_in_object_stores_of_the_store_s_own_database() {
        covers!("LOC-022");
        // Every object store of the store has a copy, and every object store of the copy is one
        // the database declares, so that one transaction can reach the copy and the epoch.
        for (from, to) in COPIED {
            assert!(STORE_OBJECT_STORES.contains(&from));
            assert!(STORE_OBJECT_STORES.contains(&to));
            assert!(COPY_OBJECT_STORES.contains(&to));
        }
        assert_eq!(
            COPIED.map(|(from, _)| from),
            [RECORDS, KEYS],
            "the copy holds the records and the keys"
        );
        assert!(COPY_OBJECT_STORES.iter().all(|store| *store != RECORDS));
        // The second database of version 1, and what its copy is adopted as.
        assert_eq!(legacy_copy_name(super::DATABASE), "firecraft-premigration");
        assert_eq!(LEGACY_COPIED, COPIED);
    }

    #[test]
    fn an_upgrade_creates_only_the_object_stores_the_database_lacks() {
        covers!("LOC-022", "LOC-067");
        let names = |stores: &[&str]| {
            stores
                .iter()
                .map(|store| (*store).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(stores_to_create(&[]), STORE_OBJECT_STORES);
        // A database of version 1 keeps its records and keys; the copy's three are added.
        assert_eq!(
            stores_to_create(&names(&[RECORDS, KEYS])),
            COPY_OBJECT_STORES
        );
        assert!(stores_to_create(&names(&STORE_OBJECT_STORES)).is_empty());
        assert_eq!(super::SCHEMA_VERSION, 2);
    }

    #[test]
    fn a_failure_of_the_browser_becomes_a_stable_error_without_its_message() {
        covers!("ARC-024", "LOC-030");
        let code = |name: Option<&str>, writing: bool| {
            let error = error_for(name, writing);
            (error.category(), error.code().as_str())
        };
        assert_eq!(
            code(Some("QuotaExceededError"), true),
            (Category::Quota, "store.disk_full")
        );
        assert_eq!(
            code(Some("VersionError"), false),
            (Category::Unsupported, "store.format_unsupported")
        );
        // An aborted write wrote nothing, whatever aborted it.
        assert_eq!(
            code(Some("AbortError"), true),
            (Category::Internal, "store.write_aborted")
        );
        assert_eq!(
            code(None, true),
            (Category::Internal, "store.write_aborted")
        );
        assert_eq!(
            code(Some("AbortError"), false),
            (Category::Internal, "store.engine_failed")
        );
        assert_eq!(
            code(Some("InvalidStateError"), false),
            (Category::Internal, "store.closed")
        );
        assert_eq!(
            code(Some("UnknownError"), true),
            (Category::Internal, "store.io_failed")
        );
        assert_eq!(
            code(Some("DataCloneError"), true),
            (Category::Internal, "store.engine_failed")
        );
    }
}
