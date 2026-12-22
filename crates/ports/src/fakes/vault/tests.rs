use firecraft_model::{Error, SecretBytes};
use firecraft_testkit::covers;

use super::FakeVault;
use crate::fakes::{FakeKvStore, FakeSigner, block_on};
use crate::keys::{KeyFamily, KeyId, KeyProtector, Signer, authentication_failed};
use crate::kv::{
    BACKUP_UNFENCED, CopyChange, KeyChange, KvStore, PRECONDITION_FAILED, Precondition, Table,
    WholeBatch, WholeStoreWrite, WriteBatch,
};
use crate::vault::{self, Unlocking, Vault, VaultState};

const T: Table = Table::new("records");
const A: KeyFamily = KeyFamily::new("connections");
const B: KeyFamily = KeyFamily::new("activity");
const PASS: &str = "synthetic passphrase one";
const OTHER: &str = "synthetic passphrase two";
const CREDENTIAL: &str = "00000000-0000-4000-8000-000000000001";

const fn a(generation: u32) -> KeyId {
    KeyId::Family {
        family: A,
        generation,
    }
}

const fn b(generation: u32) -> KeyId {
    KeyId::Family {
        family: B,
        generation,
    }
}

fn secret(text: &str) -> SecretBytes {
    SecretBytes::new(text.as_bytes().to_vec())
}

const fn unlocking(families: Vec<KeyFamily>, renew: bool) -> Unlocking {
    Unlocking {
        families,
        renew,
        below_root: false,
    }
}

fn run<F: Future>(future: F) -> F::Output {
    block_on(future).unwrap()
}

/// A store with an epoch record, and the condition that names it.
fn store() -> (FakeKvStore, Precondition) {
    let kv = FakeKvStore::whole_store();
    run(kv.write(WriteBatch::new().put(T, b"epoch".to_vec(), b"1".to_vec()))).unwrap();
    let fence = Precondition {
        table: T,
        key: b"epoch".to_vec(),
        expected: Some(b"1".to_vec()),
    };
    (kv, fence)
}

fn fenced(fence: &Precondition) -> WriteBatch {
    WriteBatch::new().require(fence.table, fence.key.clone(), fence.expected.clone())
}

fn set(tab: &FakeVault, kv: &FakeKvStore, fence: &Precondition, keys: Vec<KeyId>) {
    let pending = run(tab.begin_set(secret(PASS), keys)).unwrap();
    let (keys, copy) = pending.changes();
    let records = fenced(fence);
    run(kv.write_whole(WholeBatch {
        records,
        keys,
        copy,
    }))
    .unwrap();
    pending.committed();
}

fn state(tab: &FakeVault) -> VaultState {
    run(Vault::state(tab)).unwrap()
}

fn refused<T>(result: Result<T, Error>) -> &'static str {
    result.err().unwrap().code().as_str()
}

#[test]
fn a_whole_batch_applies_all_of_it_or_none_of_it() {
    covers!("ARC-024", "SEC-130", "LOC-073");
    let (kv, fence) = store();
    let tab = FakeVault::new(&kv, &FakeSigner::new());
    run(tab.prepare(a(1))).unwrap();
    run(kv.make_backup(Some(fence.clone()))).unwrap();
    assert_eq!(run(kv.backup_size()).unwrap(), Some(6));
    let batch = |records| WholeBatch {
        records,
        keys: vec![
            KeyChange::Delete {
                name: String::from("family/connections/g1"),
            },
            KeyChange::PutBytes {
                name: String::from("index"),
                value: b"new".to_vec(),
            },
        ],
        copy: vec![CopyChange::Clear],
    };
    let record = || fenced(&fence).put(T, b"r".to_vec(), b"v".to_vec());
    let untouched = || {
        assert_eq!(tab.names(false), ["family/connections/g1"]);
        assert!(run(kv.has_backup()).unwrap());
        assert_eq!(run(kv.get(T, b"r")).unwrap(), None);
    };
    // Unfenced, fenced by another epoch, naming a key that is not held, or cut short before it
    // commits: each leaves all three as they were.
    assert_eq!(
        refused(run(kv.write_whole(batch(WriteBatch::new())))),
        BACKUP_UNFENCED.as_str()
    );
    let stale = WriteBatch::new().require(T, b"epoch".to_vec(), Some(b"0".to_vec()));
    assert_eq!(
        refused(run(kv.write_whole(batch(stale)))),
        PRECONDITION_FAILED.as_str()
    );
    let mut unheld = batch(record());
    unheld.keys.push(KeyChange::PutHeld {
        name: String::from("meta/g1"),
    });
    assert_eq!(refused(run(kv.write_whole(unheld))), "keys.no_such_key");
    kv.cut_after(0);
    assert!(run(kv.write_whole(batch(record()))).is_err());
    kv.restore();
    untouched();
    // Committed, all three are in their new state, whatever becomes of the tab afterwards.
    kv.cut_after(1);
    run(kv.write_whole(batch(record()))).unwrap();
    assert_eq!(tab.names(false), ["index"]);
    assert!(!run(kv.has_backup()).unwrap());
    assert_eq!(run(kv.backup_size()).unwrap(), None);
    assert_eq!(run(kv.get(T, b"r")).unwrap(), Some(b"v".to_vec()));
}

#[test]
fn a_store_with_a_passphrase_is_locked_until_it_is_given() {
    covers!("SEC-129", "SEC-078", "ARC-020");
    let (kv, fence) = store();
    let first = FakeVault::new(&kv, &FakeSigner::new());
    run(first.create()).unwrap();
    assert_eq!(state(&first), VaultState::NoPassphrase);
    set(&first, &kv, &fence, vec![a(1)]);
    assert_eq!(state(&first), VaultState::Unlocked);
    let sealed = run(first.seal(a(1), [1; 12], b"record", b"at")).unwrap();

    let tab = FakeVault::new(&kv, &FakeSigner::new());
    assert_eq!(state(&tab), VaultState::Locked);
    // Each refusal before the derivation costs none; a wrong passphrase costs one.
    assert_eq!(
        refused(run(tab.unlock(secret("short"), unlocking(vec![], false)))),
        vault::TOO_SHORT.as_str()
    );
    assert_eq!(tab.derivations(), 0);
    assert_eq!(
        refused(run(tab.unlock(secret(OTHER), unlocking(vec![], false)))),
        vault::WRONG.as_str()
    );
    assert_eq!(tab.derivations(), 1);
    assert_eq!(state(&tab), VaultState::Locked);
    run(tab.unlock(secret(PASS), unlocking(vec![A, B], false))).unwrap();
    assert_eq!(state(&tab), VaultState::Unlocked);
    assert_eq!(
        run(tab.open(a(1), [1; 12], &sealed, b"at"))
            .unwrap()
            .expose(),
        b"record"
    );
    // The key made for a family without one is stored once the store is held, and opens for the
    // next tab; the next generation of a family is not made without the passphrase.
    assert!(
        !tab.names(false)
            .contains(&String::from("family/activity/g1"))
    );
    run(tab.keep_made(Some(fence))).unwrap();
    assert!(
        tab.names(false)
            .contains(&String::from("family/activity/g1"))
    );
    run(tab.prepare(b(1))).unwrap();
    assert_eq!(refused(run(tab.prepare(a(2)))), vault::REQUIRED.as_str());
    run(tab.unlock(secret(PASS), unlocking(vec![A, B], true))).unwrap();
    run(tab.prepare(a(2))).unwrap();
    run(tab.prepare(KeyId::Meta { generation: 1 })).unwrap();
}

#[test]
fn a_tab_that_does_not_hold_the_new_keys_says_so() {
    covers!("SEC-130");
    let (kv, fence) = store();
    let first = FakeVault::new(&kv, &FakeSigner::new());
    run(first.create()).unwrap();
    let other = FakeVault::new(&kv, &FakeSigner::new());
    set(&first, &kv, &fence, vec![a(1)]);
    // The other tab never had a passphrase: the names now hold wrapped keys.
    let changed = vault::KEYS_CHANGED.as_str();
    assert_eq!(refused(run(other.keyed_hash(A, b"k"))), changed);
    assert_eq!(refused(run(other.seal(a(1), [1; 12], b"", b""))), changed);
    assert_eq!(refused(run(other.prepare(a(2)))), changed);
}

#[test]
fn changing_and_removing_keep_what_the_keys_open() {
    covers!("SEC-130", "SEC-078", "LOC-073");
    let (kv, fence) = store();
    let signer = FakeSigner::new();
    let first = FakeVault::new(&kv, &signer);
    run(first.create()).unwrap();
    set(&first, &kv, &fence, vec![a(1)]);
    let saved = run(first.save_signing_key(
        String::from(CREDENTIAL),
        secret("synthetic-private-key"),
        secret(PASS),
        Some(fence.clone()),
    ))
    .unwrap();
    let sealed = run(first.seal(a(1), [1; 12], b"record", b"at")).unwrap();
    run(kv.make_backup(Some(fence.clone()))).unwrap();
    let copied = kv.backup_entries(super::super::kv::KEYS).unwrap();

    assert_eq!(
        refused(run(first.begin_change(secret(OTHER), secret(OTHER)))),
        vault::WRONG.as_str()
    );
    let pending = run(first.begin_change(secret(PASS), secret(OTHER))).unwrap();
    let (keys, copy) = pending.changes();
    run(kv.write_whole(WholeBatch {
        records: fenced(&fence),
        keys,
        copy,
    }))
    .unwrap();
    pending.committed();
    assert_ne!(kv.backup_entries(super::super::kv::KEYS).unwrap(), copied);

    // A page loaded again: the old passphrase fails, the new one opens the record and the
    // signing key.
    signer.forget_all();
    let tab = FakeVault::new(&kv, &signer);
    assert_eq!(
        refused(run(tab.unlock(secret(PASS), unlocking(vec![], false)))),
        vault::WRONG.as_str()
    );
    assert!(!signer.holds(&saved));
    run(tab.unlock(secret(OTHER), unlocking(vec![], false))).unwrap();
    assert!(run(signer.sign(&saved, b"m")).is_ok());
    assert_eq!(run(tab.signing_keys()).unwrap(), [CREDENTIAL]);

    let pending = run(tab.begin_removal(secret(OTHER))).unwrap();
    let (keys, copy) = pending.changes();
    run(kv.write_whole(WholeBatch {
        records: fenced(&fence),
        keys,
        copy,
    }))
    .unwrap();
    pending.committed();
    assert_eq!(tab.names(false), ["family/connections/g1", "index"]);
    let tab = FakeVault::new(&kv, &signer);
    assert_eq!(state(&tab), VaultState::NoPassphrase);
    assert_eq!(
        run(tab.open(a(1), [1; 12], &sealed, b"at"))
            .unwrap()
            .expose(),
        b"record"
    );
}

#[test]
fn a_wrapped_key_moved_to_another_name_opens_nothing() {
    covers!("SEC-078");
    let (kv, fence) = store();
    let first = FakeVault::new(&kv, &FakeSigner::new());
    run(first.create()).unwrap();
    set(&first, &kv, &fence, vec![a(1), b(1)]);
    first.tamper("family/connections/g1", first.value("family/activity/g1"));
    let tab = FakeVault::new(&kv, &FakeSigner::new());
    run(tab.unlock(secret(PASS), unlocking(vec![], false))).unwrap();
    assert_eq!(
        run(tab.open(a(1), [1; 12], &[0; 20], b"")).unwrap_err(),
        authentication_failed()
    );
}

/// A tab that was unlocked reads the record again: once another tab removed the passphrase it
/// says so, and goes on with the keys kept without one (SEC-129, SEC-130).
#[test]
fn a_tab_unlocked_before_the_passphrase_went_no_longer_claims_one() {
    covers!("SEC-129", "SEC-130");
    let (kv, fence) = store();
    let first = FakeVault::new(&kv, &FakeSigner::new());
    run(first.create()).unwrap();
    set(&first, &kv, &fence, vec![a(1)]);
    let sealed = run(first.seal(a(1), [1; 12], b"record", b"at")).unwrap();
    let second = FakeVault::new(&kv, &FakeSigner::new());
    run(second.unlock(secret(PASS), unlocking(vec![A], false))).unwrap();
    let finish = |pending: std::sync::Arc<dyn vault::PendingVault>| {
        let (keys, copy) = pending.changes();
        run(kv.write_whole(WholeBatch {
            records: fenced(&fence),
            keys,
            copy,
        }))
        .unwrap();
        pending.committed();
    };
    // A changed passphrase changes no key: the tab stays unlocked.
    finish(run(first.begin_change(secret(PASS), secret(OTHER))).unwrap());
    assert_eq!(state(&second), VaultState::Unlocked);
    finish(run(first.begin_removal(secret(OTHER))).unwrap());
    assert_eq!(state(&second), VaultState::NoPassphrase);
    let opened = run(second.open(a(1), [1; 12], &sealed, b"at")).unwrap();
    assert_eq!(opened.expose(), b"record");
    // It can set one, as any tab without a passphrase can.
    finish(run(second.begin_set(secret(PASS), vec![a(2)])).unwrap());
    assert_eq!(state(&second), VaultState::Unlocked);
    // A record that only went missing leaves wrapped keys: they stay in use, unclaimed.
    second.tamper(vault::PASSPHRASE_RECORD, None);
    assert_eq!(state(&second), VaultState::NoPassphrase);
    assert!(run(second.seal(a(2), [1; 12], b"record", b"at")).is_ok());
}
