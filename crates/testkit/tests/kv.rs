//! The in-memory `KvStore` fake runs the port's conformance suite, as every adapter does
//! (ADR-0006); and the suite fails adapters that break the port's rules.

#![allow(
    clippy::unwrap_used,
    reason = "test code; a failed assumption fails the test"
)]

use firecraft_model::Error;
use firecraft_ports::fakes::FakeKvStore;
use firecraft_ports::{
    BoxFuture, KeyRange, KvEntry, KvStore, Precondition, Table, WriteBatch, WriteOp,
};
use firecraft_testkit::covers;
use firecraft_testkit::kv::{CHECKS, Failure, Options, block_on, run};

/// Opens a store of the adapter under test.
type Make = fn() -> Box<dyn KvStore>;

fn run_with(make: Make) -> Vec<Failure> {
    let mut fresh = || -> BoxFuture<'static, Result<Box<dyn KvStore>, Error>> {
        let store = make();
        Box::pin(async move { Ok(store) })
    };
    block_on(run(&mut fresh, &Options::default()))
}

fn failed(failures: &[Failure]) -> Vec<&'static str> {
    failures.iter().map(|failure| failure.check).collect()
}

#[test]
fn the_in_memory_fake_passes_the_conformance_suite() {
    covers!("ARC-020", "ARC-024", "LOC-030");
    let failures = run_with(|| Box::new(FakeKvStore::new()));
    assert!(failures.is_empty(), "{failures:#?}");
    assert_eq!(CHECKS.len(), 15);
}

/// What a broken adapter gets wrong.
#[derive(Clone, Copy)]
enum Flaw {
    /// Applies every batch, its precondition ignored.
    IgnoresPreconditions,
    /// Applies the changes of a batch up to the first delete, then fails.
    StopsHalfway,
    /// Returns a scan's entries in descending order.
    ScansBackwards,
    /// Returns one entry more than the limit.
    PassesTheLimit,
    /// Copies nothing and says so as success.
    ForgetsTheCopy,
    /// Makes and removes the copy whatever its condition.
    IgnoresTheCopyCondition,
}

/// The fake with one [`Flaw`].
struct Broken(FakeKvStore, Flaw);

impl KvStore for Broken {
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        self.0.get(table, key)
    }

    fn scan(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>> {
        let flaw = self.1;
        let limit = match flaw {
            Flaw::PassesTheLimit => limit.saturating_add(1),
            _ => limit,
        };
        let scan = self.0.scan(table, range, limit);
        Box::pin(async move {
            let mut entries = scan.await?;
            if matches!(flaw, Flaw::ScansBackwards) {
                entries.reverse();
            }
            Ok(entries)
        })
    }

    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        let batch = match self.1 {
            Flaw::IgnoresPreconditions => {
                batch
                    .ops()
                    .iter()
                    .fold(WriteBatch::new(), |next, op| match op.clone() {
                        WriteOp::Put { table, key, value } => next.put(table, key, value),
                        WriteOp::Delete { table, key } => next.delete(table, key),
                    })
            }
            Flaw::StopsHalfway => {
                let mut first = WriteBatch::new();
                for op in batch.ops() {
                    match op.clone() {
                        WriteOp::Put { table, key, value } => first = first.put(table, key, value),
                        WriteOp::Delete { .. } => {
                            let store = self.0.clone();
                            return Box::pin(async move {
                                store.write(first).await?;
                                Err(firecraft_ports::kv::precondition_failed())
                            });
                        }
                    }
                }
                batch
            }
            _ => batch,
        };
        self.0.write(batch)
    }

    fn make_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        match self.1 {
            Flaw::ForgetsTheCopy => Box::pin(async { Ok(()) }),
            Flaw::IgnoresTheCopyCondition => self.0.make_backup(None),
            _ => self.0.make_backup(require),
        }
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        self.0.has_backup()
    }

    fn remove_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        match self.1 {
            Flaw::IgnoresTheCopyCondition => self.0.remove_backup(None),
            _ => self.0.remove_backup(require),
        }
    }

    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.0.destroy()
    }
}

#[test]
fn the_suite_fails_an_adapter_that_breaks_the_port() {
    covers!("ARC-024");
    let cases: [(Make, &[&str]); 6] = [
        (
            || Box::new(Broken(FakeKvStore::new(), Flaw::IgnoresPreconditions)),
            &[
                "a_precondition_is_compared_on_exact_bytes",
                "a_refused_batch_changes_nothing_at_all",
                "a_precondition_alone_is_checked",
                "the_last_precondition_given_counts",
            ],
        ),
        (
            || Box::new(Broken(FakeKvStore::new(), Flaw::StopsHalfway)),
            &["a_refused_batch_changes_nothing_at_all"],
        ),
        (
            || Box::new(Broken(FakeKvStore::new(), Flaw::ScansBackwards)),
            &[
                "scans_return_keys_in_ascending_byte_order",
                "scan_bounds_are_honoured",
                "paging_neither_misses_nor_repeats_a_key",
            ],
        ),
        (
            || Box::new(Broken(FakeKvStore::new(), Flaw::PassesTheLimit)),
            &[
                "scans_return_keys_in_ascending_byte_order",
                "scan_bounds_are_honoured",
                "paging_neither_misses_nor_repeats_a_key",
            ],
        ),
        (
            || Box::new(Broken(FakeKvStore::new(), Flaw::ForgetsTheCopy)),
            &["the_copy_before_a_migration_is_kept_until_removed"],
        ),
        (
            || Box::new(Broken(FakeKvStore::new(), Flaw::IgnoresTheCopyCondition)),
            &["the_copy_is_made_and_removed_only_under_its_condition"],
        ),
    ];
    for (make, expected) in cases {
        let found = failed(&run_with(make));
        for check in expected {
            assert!(found.contains(check), "{check} passed; failed: {found:?}");
        }
    }
}

// ----- the key protector's deletions under a condition ------------------------------------------

#[test]
fn the_fake_key_protector_deletes_keys_only_under_a_condition_that_holds() {
    // The rule every key protector keeps (ARC-045): the fake, fenced by the store beside it as
    // the web's keys are, passes; the same fake with no store to read the condition in deletes
    // under any condition, and the check says so.
    covers!("ARC-045", "ARC-020");
    use firecraft_ports::KeyProtector as _;
    use firecraft_ports::fakes::FakeKeyProtector;
    use firecraft_testkit::keys::deletions_hold_to_their_condition;
    const FENCE: Table = Table::new("key_fence");
    let kv = FakeKvStore::new();
    let keys = FakeKeyProtector::new().fenced_by(kv.clone());
    block_on(keys.create()).unwrap();
    let passed = block_on(deletions_hold_to_their_condition(&keys, &kv, FENCE, true));
    assert!(passed.is_ok(), "{passed:?}");

    let kv = FakeKvStore::new();
    let unfenced = FakeKeyProtector::new();
    block_on(unfenced.create()).unwrap();
    let failed = block_on(deletions_hold_to_their_condition(
        &unfenced, &kv, FENCE, true,
    ))
    .unwrap_err();
    assert!(
        failed.starts_with("forget under a condition that does not hold"),
        "{failed}"
    );
}
