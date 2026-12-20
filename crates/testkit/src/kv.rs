//! The conformance suite of the `KvStore` port (ADR-0006): one set of checks, written against the
//! port alone, that every adapter runs, so that the in-memory fake, the desktop store on `redb`
//! and the browser's IndexedDB store keep the same behaviour.
//!
//! An adapter's test calls [`run`] with a function that opens a fresh, empty store of that adapter
//! for each check, and asserts that no check failed:
//!
//! ```ignore
//! let mut fresh = || -> BoxFuture<'static, Result<Box<dyn KvStore>, Error>> {
//!     Box::pin(async { Ok(Box::new(FakeKvStore::new()) as Box<dyn KvStore>) })
//! };
//! let failures = block_on(run(&mut fresh, &Options::default()));
//! assert!(failures.is_empty(), "{failures:#?}");
//! ```
//!
//! [`run`] is an `async` function and needs no runtime, so the browser's test runs it as it is;
//! a native test drives it with [`block_on`], which waits for an adapter that answers from a
//! thread of its own.
//!
//! What the checks hold every adapter to, beyond the port's documentation:
//!
//! - keys are compared as byte strings: the empty key first, `0x00` below every other byte and
//!   `0xFF` above, a key before every longer key it starts;
//! - a batch applies all of its changes in order, the last change to a key winning, or none of
//!   them; its precondition is compared on exact bytes (a prefix, a longer value, an empty value
//!   and an absent key are all different), even on a table never written;
//! - paging with "scan again from just after the last key returned" neither misses nor repeats a
//!   key when a write lands between two pages, even one that deletes the last key returned;
//! - a batch of [`Options::large_batch_bytes`] commits whole;
//! - the copy of `make_backup` is made once, kept as it is until `remove_backup`, and the store
//!   stays usable throughout. What the copy holds cannot be read through the port: each adapter's
//!   own tests check that;
//! - making and removing the copy apply only while their condition holds, compared as a batch's
//!   precondition is, and a call whose condition does not hold changes neither the copy nor the
//!   store, whether a copy exists or not. Every call of the suite passes a condition, since the
//!   browser's adapter refuses one without (ARC-045).
//!
//! What only a real file can show (reopening, a damaged file, a crash) is tested beside each
//! adapter, not here.

use std::fmt;
use std::ops::Bound;

use firecraft_model::{Category, Error};
use firecraft_ports::kv::PRECONDITION_FAILED;
use firecraft_ports::{BoxFuture, KeyRange, KvEntry, KvStore, Precondition, Table, WriteBatch};

/// What an adapter's run of the suite may set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// The size, in bytes of values, of the batch that [`CHECKS`]'s large-batch check writes at
    /// once. The store crate's batches are far smaller (see the hand-over notes of the adapter);
    /// this proves headroom.
    pub large_batch_bytes: usize,
}

impl Default for Options {
    /// 8 MiB.
    fn default() -> Self {
        Self {
            large_batch_bytes: 8 * 1024 * 1024,
        }
    }
}

/// A check that failed, by its name in [`CHECKS`].
#[derive(Clone, PartialEq, Eq)]
pub struct Failure {
    /// The check's name.
    pub check: &'static str,
    /// What was found instead of what was expected.
    pub message: String,
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.check, self.message)
    }
}

/// Opens a fresh, empty store of the adapter under test.
pub type Fresh<'f> = dyn FnMut() -> BoxFuture<'static, Result<Box<dyn KvStore>, Error>> + 'f;

/// One check: it gets a fresh store and the options, and says what it found when it fails.
pub type Check = for<'a> fn(&'a dyn KvStore, &'a Options) -> BoxFuture<'a, Result<(), String>>;

/// Every check of the suite, by name.
pub const CHECKS: &[(&str, Check)] = &[
    ("an_empty_store_holds_nothing", an_empty_store_holds_nothing),
    (
        "values_round_trip_byte_for_byte",
        values_round_trip_byte_for_byte,
    ),
    (
        "scans_return_keys_in_ascending_byte_order",
        scans_return_keys_in_ascending_byte_order,
    ),
    ("scan_bounds_are_honoured", scan_bounds_are_honoured),
    ("tables_are_independent", tables_are_independent),
    (
        "a_batch_applies_in_order_and_the_last_change_wins",
        a_batch_applies_in_order_and_the_last_change_wins,
    ),
    (
        "an_empty_batch_changes_nothing",
        an_empty_batch_changes_nothing,
    ),
    (
        "a_precondition_is_compared_on_exact_bytes",
        a_precondition_is_compared_on_exact_bytes,
    ),
    (
        "a_refused_batch_changes_nothing_at_all",
        a_refused_batch_changes_nothing_at_all,
    ),
    (
        "a_precondition_alone_is_checked",
        a_precondition_alone_is_checked,
    ),
    (
        "the_last_precondition_given_counts",
        the_last_precondition_given_counts,
    ),
    (
        "paging_neither_misses_nor_repeats_a_key",
        paging_neither_misses_nor_repeats_a_key,
    ),
    ("a_large_batch_commits_whole", a_large_batch_commits_whole),
    (
        "the_copy_before_a_migration_is_kept_until_removed",
        the_copy_before_a_migration_is_kept_until_removed,
    ),
    (
        "the_copy_is_made_and_removed_only_under_its_condition",
        the_copy_is_made_and_removed_only_under_its_condition,
    ),
];

/// Runs every check of [`CHECKS`], each on a store that `fresh` opens for it, and returns those
/// that failed. A store that cannot be opened fails its check.
pub async fn run(fresh: &mut Fresh<'_>, options: &Options) -> Vec<Failure> {
    let mut failures = Vec::new();
    for (name, check) in CHECKS {
        let outcome = match fresh().await {
            Ok(store) => check(store.as_ref(), options).await,
            Err(error) => Err(format!(
                "the store could not be opened: {}",
                describe(&error)
            )),
        };
        if let Err(message) = outcome {
            failures.push(Failure {
                check: name,
                message,
            });
        }
    }
    failures
}

/// Runs `future` to completion on the current thread, sleeping until it is woken: for a native
/// test of an adapter that answers from another thread. Not for the browser, whose test runner
/// awaits [`run`] itself.
#[cfg(not(target_arch = "wasm32"))]
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread::{self, Thread};

    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        // A wake-up that came before this point leaves the token set, so nothing is missed.
        thread::park();
    }
}

const T: Table = Table::new("conformance");
const U: Table = Table::new("conformance_other");
/// A table whose name starts with that of [`T`].
const T2: Table = Table::new("conformance2");
/// The table of the key that fences the copy, as the store's epoch record does.
const FENCE: Table = Table::new("conformance_fence");

/// The condition that `FENCE`'s key `epoch` holds `value`, or is absent for `None`.
fn condition(value: Option<&[u8]>) -> Option<Precondition> {
    Some(Precondition {
        table: FENCE,
        key: b"epoch".to_vec(),
        expected: value.map(<[u8]>::to_vec),
    })
}

/// The error's category and code, which is all an error of the port carries (SEC-040).
fn describe(error: &Error) -> String {
    format!("{:?} {}", error.category(), error.code().as_str())
}

/// Fails with `what` when `found` is not `expected`.
fn same<V: PartialEq + fmt::Debug>(found: &V, expected: &V, what: &str) -> Result<(), String> {
    if found == expected {
        Ok(())
    } else {
        Err(format!("{what}: expected {expected:?}, found {found:?}"))
    }
}

/// Fails with `what` unless `holds`.
fn ensure(holds: bool, what: &str) -> Result<(), String> {
    if holds {
        Ok(())
    } else {
        Err(String::from(what))
    }
}

async fn write(kv: &dyn KvStore, batch: WriteBatch, what: &str) -> Result<(), String> {
    kv.write(batch)
        .await
        .map_err(|error| format!("{what}: the batch failed with {}", describe(&error)))
}

async fn put(kv: &dyn KvStore, table: Table, key: &[u8], value: &[u8]) -> Result<(), String> {
    write(
        kv,
        WriteBatch::new().put(table, key.to_vec(), value.to_vec()),
        "a put",
    )
    .await
}

async fn get(kv: &dyn KvStore, table: Table, key: &[u8]) -> Result<Option<Vec<u8>>, String> {
    kv.get(table, key)
        .await
        .map_err(|error| format!("get failed with {}", describe(&error)))
}

async fn scan(
    kv: &dyn KvStore,
    table: Table,
    range: KeyRange,
    limit: usize,
) -> Result<Vec<KvEntry>, String> {
    kv.scan(table, range, limit)
        .await
        .map_err(|error| format!("scan failed with {}", describe(&error)))
}

async fn keys(
    kv: &dyn KvStore,
    table: Table,
    range: KeyRange,
    limit: usize,
) -> Result<Vec<Vec<u8>>, String> {
    Ok(scan(kv, table, range, limit)
        .await?
        .into_iter()
        .map(|(key, _)| key)
        .collect())
}

/// The range from just after `last` to the end of `range`: how a caller continues a scan.
fn after(last: &[u8], range: &KeyRange) -> KeyRange {
    KeyRange {
        start: Bound::Excluded(last.to_vec()),
        end: range.end.clone(),
    }
}

/// Every entry of `range`, read in pages of `page`.
async fn all_in(
    kv: &dyn KvStore,
    table: Table,
    range: KeyRange,
    page: usize,
) -> Result<Vec<KvEntry>, String> {
    let mut entries: Vec<KvEntry> = Vec::new();
    let mut next = range.clone();
    loop {
        let found = scan(kv, table, next, page).await?;
        let full = found.len() == page;
        entries.extend(found);
        match entries.last() {
            Some((last, _)) if full => next = after(last, &range),
            _ => return Ok(entries),
        }
    }
}

async fn all(kv: &dyn KvStore, table: Table) -> Result<Vec<KvEntry>, String> {
    all_in(kv, table, KeyRange::all(), 7).await
}

fn bytes(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn an_empty_store_holds_nothing<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        same(&get(kv, T, b"k").await?, &None, "a key never written")?;
        same(
            &get(kv, T, b"").await?,
            &None,
            "the empty key, never written",
        )?;
        same(
            &scan(kv, T, KeyRange::all(), 10).await?,
            &Vec::new(),
            "a scan",
        )?;
        let backup = kv
            .has_backup()
            .await
            .map_err(|error| format!("has_backup failed with {}", describe(&error)))?;
        same(&backup, &false, "a copy in a new store")
    })
}

fn values_round_trip_byte_for_byte<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let every_byte: Vec<u8> = (0..=u8::MAX).collect();
        let long_key: Vec<u8> = (0..1_000_u32)
            .map(|index| u8::try_from(index % 251).unwrap_or(0))
            .collect();
        let large: Vec<u8> = (0..100 * 1024_u32)
            .map(|index| u8::try_from(index % 253).unwrap_or(0))
            .collect();
        let pairs: Vec<(Vec<u8>, Vec<u8>)> = vec![
            (Vec::new(), b"the empty key".to_vec()),
            (vec![0], Vec::new()),
            (vec![0xff], every_byte.clone()),
            (vec![0xff, 0xff], vec![0]),
            (bytes("caf\u{e9}"), bytes("\u{1f600}")),
            (long_key, large),
            (every_byte, b"v".to_vec()),
        ];
        let mut batch = WriteBatch::new();
        for (key, value) in &pairs {
            batch = batch.put(T, key.clone(), value.clone());
        }
        write(kv, batch, "the batch of keys and values").await?;
        for (key, value) in &pairs {
            same(
                &get(kv, T, key).await?,
                &Some(value.clone()),
                "a value read back",
            )?;
        }
        put(kv, T, &[0], b"replaced").await?;
        same(
            &get(kv, T, &[0]).await?,
            &Some(b"replaced".to_vec()),
            "a value written again",
        )?;
        same(&all(kv, T).await?.len(), &pairs.len(), "the number of keys")
    })
}

fn scans_return_keys_in_ascending_byte_order<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let scrambled: [&[u8]; 10] = [
            b"b",
            b"\xff",
            b"a\x00",
            b"",
            b"ab",
            b"A",
            b"z",
            b"\xc3\xa9",
            b"a",
            b"\xff\x00",
        ];
        // Written over several batches, so that no adapter can keep the order of one batch.
        for chunk in scrambled.chunks(3) {
            let mut batch = WriteBatch::new();
            for key in chunk {
                batch = batch.put(T, key.to_vec(), key.to_vec());
            }
            write(kv, batch, "a batch of keys").await?;
        }
        let mut expected: Vec<Vec<u8>> = scrambled.iter().map(|key| key.to_vec()).collect();
        expected.sort();
        same(
            &keys(kv, T, KeyRange::all(), 100).await?,
            &expected,
            "every key, in byte order",
        )?;
        let first: Vec<Vec<u8>> = expected.iter().take(3).cloned().collect();
        same(
            &keys(kv, T, KeyRange::all(), 3).await?,
            &first,
            "the first three keys",
        )?;
        let entries = scan(kv, T, KeyRange::all(), 100).await?;
        ensure(
            entries.iter().all(|(key, value)| key == value),
            "a scan returned a value with another key",
        )
    })
}

fn scan_bounds_are_honoured<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let mut batch = WriteBatch::new();
        for key in [&b"a"[..], b"b", b"b\x00", b"ba", b"c", b"d", b"\xff\x01"] {
            batch = batch.put(T, key.to_vec(), b"v".to_vec());
        }
        write(kv, batch, "the keys").await?;
        let range = |start: Bound<&[u8]>, end: Bound<&[u8]>| KeyRange {
            start: start.map(<[u8]>::to_vec),
            end: end.map(<[u8]>::to_vec),
        };
        let cases: Vec<(KeyRange, Vec<&[u8]>, &str)> = vec![
            (
                range(Bound::Included(b"b"), Bound::Excluded(b"c")),
                vec![b"b", b"b\x00", b"ba"],
                "included start, excluded end",
            ),
            (
                range(Bound::Excluded(b"b"), Bound::Included(b"c")),
                vec![b"b\x00", b"ba", b"c"],
                "excluded start, included end",
            ),
            (
                range(Bound::Unbounded, Bound::Excluded(b"b")),
                vec![b"a"],
                "no start",
            ),
            (
                range(Bound::Included(b"bb"), Bound::Unbounded),
                vec![b"c", b"d", b"\xff\x01"],
                "a start that is no key",
            ),
            (
                KeyRange::prefix(b"b"),
                vec![b"b", b"b\x00", b"ba"],
                "a prefix",
            ),
            (
                KeyRange::prefix(b"\xff"),
                vec![b"\xff\x01"],
                "the prefix 0xFF",
            ),
            (
                range(Bound::Included(b"b"), Bound::Included(b"b")),
                vec![b"b"],
                "one key, both ends included",
            ),
            (
                range(Bound::Included(b"c"), Bound::Included(b"a")),
                vec![],
                "a range that ends before it starts",
            ),
            (
                range(Bound::Excluded(b"b"), Bound::Excluded(b"b")),
                vec![],
                "an empty range, both ends excluded",
            ),
            (
                range(Bound::Included(b"b"), Bound::Excluded(b"b")),
                vec![],
                "an empty range, its end excluded",
            ),
        ];
        for (range, expected, what) in cases {
            let expected: Vec<Vec<u8>> = expected.into_iter().map(<[u8]>::to_vec).collect();
            same(&keys(kv, T, range, 100).await?, &expected, what)?;
        }
        same(
            &keys(kv, T, KeyRange::all(), 0).await?,
            &Vec::<Vec<u8>>::new(),
            "a scan with a limit of 0",
        )
    })
}

fn tables_are_independent<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let batch = WriteBatch::new()
            .put(T, bytes("k"), bytes("in t"))
            .put(T2, bytes("k"), bytes("in t2"))
            .put(U, bytes("k"), bytes("in u"))
            .put(U, bytes("only u"), bytes("v"));
        write(kv, batch, "a batch over three tables").await?;
        same(
            &get(kv, T, b"k").await?,
            &Some(bytes("in t")),
            "the key of t",
        )?;
        same(
            &get(kv, T2, b"k").await?,
            &Some(bytes("in t2")),
            "the key of t2",
        )?;
        same(
            &get(kv, T, b"only u").await?,
            &None,
            "a key of another table",
        )?;
        same(&all(kv, T).await?.len(), &1, "the keys of t")?;
        same(&all(kv, U).await?.len(), &2, "the keys of u")?;
        write(kv, WriteBatch::new().delete(T, bytes("k")), "a delete").await?;
        same(&get(kv, T, b"k").await?, &None, "the deleted key")?;
        same(
            &get(kv, U, b"k").await?,
            &Some(bytes("in u")),
            "the same key of u",
        )?;
        let never = Table::new("conformance_never_written");
        same(&get(kv, never, b"k").await?, &None, "a table never written")?;
        same(
            &all(kv, never).await?,
            &Vec::new(),
            "a scan of a table never written",
        )
    })
}

fn a_batch_applies_in_order_and_the_last_change_wins<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        put(kv, T, b"kept", b"before").await?;
        let batch = WriteBatch::new()
            .put(T, bytes("put then delete"), bytes("v"))
            .delete(T, bytes("put then delete"))
            .put(T, bytes("put twice"), bytes("first"))
            .put(T, bytes("put twice"), bytes("second"))
            .delete(T, bytes("delete then put"))
            .put(T, bytes("delete then put"), bytes("v"))
            .delete(T, bytes("never written"))
            .put(U, bytes("other table"), bytes("v"));
        write(kv, batch, "the batch").await?;
        same(
            &get(kv, T, b"put then delete").await?,
            &None,
            "a key put then deleted",
        )?;
        same(
            &get(kv, T, b"put twice").await?,
            &Some(bytes("second")),
            "a key put twice",
        )?;
        same(
            &get(kv, T, b"delete then put").await?,
            &Some(bytes("v")),
            "a key deleted then put",
        )?;
        same(
            &get(kv, T, b"never written").await?,
            &None,
            "a key deleted unwritten",
        )?;
        same(
            &get(kv, U, b"other table").await?,
            &Some(bytes("v")),
            "the other table",
        )?;
        same(
            &get(kv, T, b"kept").await?,
            &Some(bytes("before")),
            "a key not in the batch",
        )
    })
}

fn an_empty_batch_changes_nothing<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        put(kv, T, b"k", b"v").await?;
        write(kv, WriteBatch::new(), "an empty batch").await?;
        same(
            &all(kv, T).await?,
            &vec![(bytes("k"), bytes("v"))],
            "the store",
        )
    })
}

/// A key of [`U`], the precondition on it, whether the batch applies, and what the case is.
type Fenced<'a> = (&'a [u8], Option<&'a [u8]>, bool, &'a str);

/// Writes a marker under the precondition `expected` on `key` of [`U`]: `Ok(true)` when the
/// batch applied, `Ok(false)` when it was refused as the port says, with nothing written.
async fn fenced(kv: &dyn KvStore, key: &[u8], expected: Option<&[u8]>) -> Result<bool, String> {
    let marker = bytes("marker");
    write(
        kv,
        WriteBatch::new().delete(T, marker.clone()),
        "clearing the marker",
    )
    .await?;
    let batch = WriteBatch::new()
        .put(T, marker.clone(), bytes("written"))
        .require(U, key.to_vec(), expected.map(<[u8]>::to_vec));
    match kv.write(batch).await {
        Ok(()) => {
            same(
                &get(kv, T, &marker).await?,
                &Some(bytes("written")),
                "the marker",
            )?;
            Ok(true)
        }
        Err(error) => {
            same(
                &error.code(),
                &PRECONDITION_FAILED,
                "the error of a refused batch",
            )?;
            same(&error.category(), &Category::Conflict, "its category")?;
            same(
                &get(kv, T, &marker).await?,
                &None,
                "the marker of a refused batch",
            )?;
            Ok(false)
        }
    }
}

fn a_precondition_is_compared_on_exact_bytes<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        put(kv, U, b"epoch", b"e1").await?;
        put(kv, U, b"empty", b"").await?;
        let cases: [Fenced<'_>; 12] = [
            (b"epoch", Some(b"e1"), true, "the bytes it holds"),
            (b"epoch", Some(b"e"), false, "a prefix of them"),
            (b"epoch", Some(b"e1\x00"), false, "a longer value"),
            (b"epoch", Some(b"E1"), false, "other bytes"),
            (b"epoch", Some(b""), false, "the empty value"),
            (b"epoch", None, false, "absence, where a value is"),
            (b"absent", None, true, "absence, where none is"),
            (
                b"absent",
                Some(b""),
                false,
                "the empty value, where none is",
            ),
            (b"empty", Some(b""), true, "the empty value it holds"),
            (b"empty", None, false, "absence, where the empty value is"),
            (b"epoc", None, true, "absence of a prefix of a key"),
            (b"epoch\x00", None, true, "absence of a longer key"),
        ];
        for (key, expected, applies, what) in cases {
            same(&fenced(kv, key, expected).await?, &applies, what)?;
        }
        // A table that was never written holds no key.
        let batch = WriteBatch::new().put(T, bytes("k"), bytes("v")).require(
            Table::new("conformance_never_written"),
            bytes("k"),
            None,
        );
        write(kv, batch, "a precondition on a table never written").await?;
        same(&get(kv, T, b"k").await?, &Some(bytes("v")), "its change")
    })
}

fn a_refused_batch_changes_nothing_at_all<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let before = WriteBatch::new()
            .put(T, bytes("a"), bytes("1"))
            .put(T, bytes("b"), bytes("2"))
            .put(U, bytes("epoch"), bytes("e1"));
        write(kv, before, "the first batch").await?;
        let t_before = all(kv, T).await?;
        let u_before = all(kv, U).await?;
        let refused = WriteBatch::new()
            .put(T, bytes("a"), bytes("changed"))
            .delete(T, bytes("b"))
            .put(T, bytes("c"), bytes("new"))
            .put(U, bytes("epoch"), bytes("e2"))
            .put(T2, bytes("new table"), bytes("v"))
            .require(U, bytes("epoch"), Some(bytes("e0")));
        let error = kv.write(refused).await;
        same(
            &error.map_err(|error| error.code()),
            &Err(PRECONDITION_FAILED),
            "the refused batch",
        )?;
        same(&all(kv, T).await?, &t_before, "table t after the refusal")?;
        same(&all(kv, U).await?, &u_before, "table u after the refusal")?;
        same(
            &all(kv, T2).await?,
            &Vec::new(),
            "a table the refused batch named",
        )
    })
}

fn a_precondition_alone_is_checked<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        put(kv, U, b"epoch", b"e1").await?;
        let holds = WriteBatch::new().require(U, bytes("epoch"), Some(bytes("e1")));
        write(kv, holds, "a precondition that holds, alone").await?;
        let fails = WriteBatch::new().require(U, bytes("epoch"), Some(bytes("e2")));
        same(
            &kv.write(fails).await.map_err(|error| error.code()),
            &Err(PRECONDITION_FAILED),
            "a precondition that fails, alone",
        )?;
        same(
            &all(kv, U).await?,
            &vec![(bytes("epoch"), bytes("e1"))],
            "the store",
        )
    })
}

fn the_last_precondition_given_counts<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        put(kv, U, b"epoch", b"e1").await?;
        let batch = WriteBatch::new()
            .put(T, bytes("k"), bytes("v"))
            .require(U, bytes("epoch"), Some(bytes("e1")))
            .require(U, bytes("epoch"), None);
        same(
            &kv.write(batch).await.map_err(|error| error.code()),
            &Err(PRECONDITION_FAILED),
            "a batch whose last precondition fails",
        )?;
        same(&get(kv, T, b"k").await?, &None, "its change")
    })
}

fn paging_neither_misses_nor_repeats_a_key<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let key = |index: u32| bytes(&format!("k{index:02}"));
        let mut batch = WriteBatch::new();
        for index in 0..10 {
            batch = batch.put(T, key(index), bytes("1"));
        }
        // A key of another prefix, which the range must not reach.
        batch = batch.put(T, bytes("l"), bytes("1"));
        write(kv, batch, "the keys").await?;
        let range = KeyRange::prefix(b"k");
        let mut seen: Vec<KvEntry> = scan(kv, T, range.clone(), 4).await?;
        same(
            &seen.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>(),
            &(0..4).map(key).collect::<Vec<_>>(),
            "the first page",
        )?;
        // Another writer between two pages: inserts before and after the place reached, deletes
        // a key already returned, the last key returned and a key not yet returned, and changes
        // a key not yet returned.
        let between = WriteBatch::new()
            .put(T, bytes("k015"), bytes("1"))
            .put(T, bytes("k055"), bytes("1"))
            .delete(T, key(2))
            .delete(T, key(3))
            .delete(T, key(7))
            .put(T, key(8), bytes("2"));
        write(kv, between, "the write between pages").await?;
        loop {
            let Some((last, _)) = seen.last() else {
                return Err(String::from("the first page was empty"));
            };
            let page = scan(kv, T, after(last, &range), 4).await?;
            let full = page.len() == 4;
            seen.extend(page);
            if !full {
                break;
            }
        }
        let expected: Vec<KvEntry> = [0, 1, 2, 3]
            .into_iter()
            .map(|index| (key(index), bytes("1")))
            .chain([
                (key(4), bytes("1")),
                (key(5), bytes("1")),
                (bytes("k055"), bytes("1")),
                (key(6), bytes("1")),
                (key(8), bytes("2")),
                (key(9), bytes("1")),
            ])
            .collect();
        same(&seen, &expected, "every page, in order")
    })
}

fn a_large_batch_commits_whole<'a>(
    kv: &'a dyn KvStore,
    options: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        const VALUE: usize = 64 * 1024;
        let count = (options.large_batch_bytes / VALUE).max(1);
        let value = |index: usize| -> Vec<u8> {
            let first = u8::try_from(index % 251).unwrap_or(0);
            let mut value = vec![first; VALUE];
            if let Some(last) = value.last_mut() {
                *last = !first;
            }
            value
        };
        let mut batch = WriteBatch::new();
        for index in 0..count {
            batch = batch.put(T, bytes(&format!("big/{index:08}")), value(index));
        }
        write(kv, batch, "the large batch").await?;
        let entries = all_in(kv, T, KeyRange::prefix(b"big/"), 16).await?;
        same(&entries.len(), &count, "the number of values read back")?;
        for (index, (key, found)) in entries.iter().enumerate() {
            same(key, &bytes(&format!("big/{index:08}")), "a key read back")?;
            ensure(found == &value(index), "a value read back differs")?;
        }
        let mut batch = WriteBatch::new();
        for (key, _) in entries {
            batch = batch.delete(T, key);
        }
        write(kv, batch, "deleting the large batch").await?;
        same(
            &all(kv, T).await?,
            &Vec::new(),
            "the store after deleting it",
        )
    })
}

fn the_copy_before_a_migration_is_kept_until_removed<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let failed = |what: &'static str| {
            move |error: Error| format!("{what} failed with {}", describe(&error))
        };
        let has = || async { kv.has_backup().await.map_err(failed("has_backup")) };
        same(&has().await?, &false, "a copy before any was made")?;
        kv.remove_backup(condition(None))
            .await
            .map_err(failed("remove_backup without a copy"))?;
        put(kv, T, b"k", b"v1").await?;
        kv.make_backup(condition(None))
            .await
            .map_err(failed("make_backup"))?;
        same(&has().await?, &true, "the copy just made")?;
        put(kv, T, b"k", b"v2").await?;
        kv.make_backup(condition(None))
            .await
            .map_err(failed("make_backup with a copy"))?;
        same(&has().await?, &true, "the copy kept")?;
        same(
            &get(kv, T, b"k").await?,
            &Some(bytes("v2")),
            "the store beside its copy",
        )?;
        kv.remove_backup(condition(None))
            .await
            .map_err(failed("remove_backup"))?;
        same(&has().await?, &false, "the copy removed")?;
        kv.remove_backup(condition(None))
            .await
            .map_err(failed("remove_backup a second time"))?;
        kv.make_backup(condition(None))
            .await
            .map_err(failed("make_backup after a removal"))?;
        same(&has().await?, &true, "a new copy")?;
        kv.remove_backup(condition(None))
            .await
            .map_err(failed("remove_backup of the new copy"))?;
        same(
            &get(kv, T, b"k").await?,
            &Some(bytes("v2")),
            "the store after it all",
        )
    })
}

fn the_copy_is_made_and_removed_only_under_its_condition<'a>(
    kv: &'a dyn KvStore,
    _: &'a Options,
) -> BoxFuture<'a, Result<(), String>> {
    Box::pin(async move {
        let refused = |what: &'static str| {
            move |outcome: Result<(), Error>| match outcome {
                Err(error) if error.code() == PRECONDITION_FAILED => Ok(()),
                Err(error) => Err(format!("{what} failed with {}", describe(&error))),
                Ok(()) => Err(format!("{what} was not refused")),
            }
        };
        let failed = |what: &'static str| {
            move |error: Error| format!("{what} failed with {}", describe(&error))
        };
        let has = || async { kv.has_backup().await.map_err(failed("has_backup")) };
        put(kv, FENCE, b"epoch", b"e1").await?;
        put(kv, T, b"k", b"v1").await?;
        refused("make_backup under another value")(kv.make_backup(condition(Some(b"e0"))).await)?;
        refused("make_backup under an absent key")(kv.make_backup(condition(None)).await)?;
        same(
            &has().await?,
            &false,
            "a copy made under a condition that does not hold",
        )?;
        kv.make_backup(condition(Some(b"e1")))
            .await
            .map_err(failed("make_backup under the value held"))?;
        same(&has().await?, &true, "the copy made under its condition")?;
        refused("remove_backup under another value")(
            kv.remove_backup(condition(Some(b"e2"))).await,
        )?;
        same(&has().await?, &true, "the copy after a refused removal")?;
        // Another holder raises the fence: the earlier holder can neither remove the copy nor
        // make one, though a copy exists.
        put(kv, FENCE, b"epoch", b"e2").await?;
        refused("remove_backup under the old value")(
            kv.remove_backup(condition(Some(b"e1"))).await,
        )?;
        refused("make_backup under the old value")(kv.make_backup(condition(Some(b"e1"))).await)?;
        same(&has().await?, &true, "the copy after refused calls")?;
        same(
            &get(kv, T, b"k").await?,
            &Some(bytes("v1")),
            "the store after refused calls",
        )?;
        kv.remove_backup(condition(Some(b"e2")))
            .await
            .map_err(failed("remove_backup under the new value"))?;
        same(&has().await?, &false, "the copy removed by the new holder")?;
        same(
            &get(kv, FENCE, b"epoch").await?,
            &Some(bytes("e2")),
            "the fence after it all",
        )
    })
}
