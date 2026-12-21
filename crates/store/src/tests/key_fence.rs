//! The key protector's deletions under the epoch fence (ARC-045, LOC-067): a tab that lost the
//! store between its own commit and the `forget` or `retain` that follows it deletes no key,
//! because the store passes the epoch it holds as the condition of every deletion.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use firecraft_model::{Error, SecretBytes};
use firecraft_ports::{BoxFuture, DeviceKeyState, KeyFamily, KeyId, KeyProtector, Precondition};
use firecraft_testkit::covers;

use super::{FAMILIES, Rig, run};
use crate::errors::STORE_LOST;
use crate::layout::RECORDS;
use crate::store::{Fencing, Ports, Store};

/// A key protector through which, once armed, another tab takes the store just before each
/// `forget` and `retain` reaches the keys: the epoch record is given other bytes, as that tab's
/// takeover would, and the call goes on to the fake, which checks its condition in the store.
/// The other bytes are the epoch the store held when this protector was made, when they differ,
/// so that the store opens again afterwards; otherwise bytes no epoch has.
struct TakenOverFirst {
    rig: Rig,
    armed: Arc<AtomicBool>,
    earlier: Vec<firecraft_ports::KvEntry>,
    /// Whether only the `retain` of the meta keys (no family named) is preceded by the takeover,
    /// so that every family's `retain` before it still runs under the epoch held.
    meta_retain_only: bool,
}

/// The epoch records of the store of `rig`.
fn epochs(rig: &Rig) -> Vec<firecraft_ports::KvEntry> {
    rig.kv
        .entries(RECORDS)
        .into_iter()
        .filter(|(key, _)| key.starts_with(b"_meta/") && key.ends_with(b"/epoch"))
        .collect()
}

impl TakenOverFirst {
    fn take_over(&self) {
        if !self.armed.load(Ordering::SeqCst) {
            return;
        }
        let held = epochs(&self.rig);
        assert!(!held.is_empty(), "a store fenced by its epoch keeps one");
        for (key, value) in held {
            let other = self
                .earlier
                .iter()
                .find(|(earlier, bytes)| *earlier == key && *bytes != value)
                .map_or_else(
                    || b"another tab's epoch".to_vec(),
                    |(_, bytes)| bytes.clone(),
                );
            self.rig.kv.tamper(RECORDS, key, other);
        }
    }
}

impl KeyProtector for TakenOverFirst {
    fn state(&self) -> BoxFuture<'_, Result<DeviceKeyState, Error>> {
        self.rig.keys.state()
    }
    fn create(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.rig.keys.create()
    }
    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.rig.keys.erase()
    }
    fn prepare(&self, key: KeyId) -> BoxFuture<'_, Result<(), Error>> {
        self.rig.keys.prepare(key)
    }
    fn forget(
        &self,
        key: KeyId,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        if !self.meta_retain_only {
            self.take_over();
        }
        self.rig.keys.forget(key, require)
    }
    fn retain(
        &self,
        family: Option<KeyFamily>,
        live: Vec<u32>,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        if !self.meta_retain_only || family.is_none() {
            self.take_over();
        }
        self.rig.keys.retain(family, live, require)
    }
    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; firecraft_ports::keys::NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        self.rig.keys.seal(key, nonce, plaintext, associated_data)
    }
    fn open(
        &self,
        key: KeyId,
        nonce: [u8; firecraft_ports::keys::NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>> {
        self.rig.keys.open(key, nonce, sealed, associated_data)
    }
    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        self.rig.keys.keyed_hash(family, natural_key)
    }
}

/// The store of `rig`, opened with its keys reached through [`TakenOverFirst`], and the switch
/// that arms it.
fn open_taken_over(rig: &Rig, armed: bool) -> (Result<Store, Error>, Arc<AtomicBool>) {
    open_taken_over_at(rig, armed, false)
}

/// As [`open_taken_over`], with the takeover coming before the `retain` of the meta keys alone
/// when `meta_retain_only` is set.
fn open_taken_over_at(
    rig: &Rig,
    armed: bool,
    meta_retain_only: bool,
) -> (Result<Store, Error>, Arc<AtomicBool>) {
    let switch = Arc::new(AtomicBool::new(armed));
    let ports = Ports {
        keys: Arc::new(TakenOverFirst {
            rig: rig.clone(),
            armed: Arc::clone(&switch),
            earlier: epochs(rig),
            meta_retain_only,
        }),
        ..rig.ports()
    };
    (run(Store::open(ports, &FAMILIES, Fencing::Epoch)), switch)
}

#[test]
fn a_tab_that_lost_the_store_before_its_clean_up_drops_no_key() {
    // The tab takes the store at open, then another tab takes it before the clean-up of LOC-067
    // drops the keys no record names: every key stays, and the tab learns it lost the store.
    covers!("ARC-045", "LOC-067");
    let rig = Rig::new();
    drop(rig.open_with(&FAMILIES, Fencing::Epoch).unwrap());
    // A key prepared by a process that ended before its first record was stored.
    let stray = KeyId::Meta { generation: 9 };
    run(rig.keys.prepare(stray)).unwrap();
    let before = rig.keys.prepared();
    let (opened, _) = open_taken_over(&rig, true);
    assert_eq!(opened.err().map(|error| error.code()), Some(STORE_LOST));
    assert_eq!(rig.keys.prepared(), before, "the clean-up dropped no key");
    // The tab that holds the store drops it.
    drop(rig.open_with(&FAMILIES, Fencing::Epoch).unwrap());
    assert!(!rig.keys.prepared().contains(&stray));
}

#[test]
fn a_tab_that_lost_the_store_after_the_families_clean_up_drops_no_meta_key() {
    // Every family's `retain` of the clean-up runs under the epoch the tab holds; another tab
    // takes the store just before the `retain` of the meta keys, the last step: the meta key no
    // record names stays, and the tab learns that it lost the store.
    covers!("ARC-045", "LOC-067");
    let rig = Rig::new();
    drop(rig.open_with(&FAMILIES, Fencing::Epoch).unwrap());
    // A meta key prepared by a process that ended before its first record was stored, and a
    // family key of a generation no record names: the families' `retain` drops the second
    // before the takeover, which shows that it ran under the epoch held.
    let stray_meta = KeyId::Meta { generation: 9 };
    run(rig.keys.prepare(stray_meta)).unwrap();
    let stray_family = KeyId::Family {
        family: FAMILIES[0].key_family(),
        generation: 9,
    };
    run(rig.keys.prepare(stray_family)).unwrap();
    let (opened, _) = open_taken_over_at(&rig, true, true);
    assert_eq!(opened.err().map(|error| error.code()), Some(STORE_LOST));
    let after = rig.keys.prepared();
    assert!(
        !after.contains(&stray_family),
        "the families' clean-up ran before the takeover"
    );
    assert!(after.contains(&stray_meta), "the meta key was dropped");
    // The tab that holds the store drops it.
    drop(rig.open_with(&FAMILIES, Fencing::Epoch).unwrap());
    assert!(!rig.keys.prepared().contains(&stray_meta));
}

#[test]
fn a_tab_that_lost_the_store_before_dropping_the_old_meta_key_drops_no_key() {
    // The tab commits its records under the new meta key, then another tab takes the store
    // before the old meta key is dropped: that key stays for the tab that holds the store.
    covers!("ARC-045", "LOC-067");
    let rig = Rig::new();
    let (opened, armed) = open_taken_over(&rig, false);
    let mut store = opened.unwrap();
    let before = rig.keys.prepared();
    armed.store(true, Ordering::SeqCst);
    let refused = run(store.replace_meta_key()).unwrap_err();
    assert_eq!(refused.code(), STORE_LOST);
    let after = rig.keys.prepared();
    for key in &before {
        assert!(after.contains(key), "{key:?} was dropped");
    }
}

#[test]
fn the_fake_drops_a_key_only_while_the_condition_holds() {
    // The rule every adapter that deletes keys keeps, here on the fakes the store's tests use.
    covers!("ARC-045", "LOC-067");
    let rig = Rig::new();
    let key = KeyId::Meta { generation: 7 };
    let condition = |expected: Option<&[u8]>| {
        Some(Precondition {
            table: RECORDS,
            key: b"fence".to_vec(),
            expected: expected.map(<[u8]>::to_vec),
        })
    };
    rig.kv.tamper(RECORDS, b"fence".to_vec(), b"held".to_vec());
    run(rig.keys.create()).unwrap();
    run(rig.keys.prepare(key)).unwrap();
    let refused = run(rig.keys.forget(key, condition(Some(b"other")))).unwrap_err();
    assert_eq!(refused.code(), firecraft_ports::kv::PRECONDITION_FAILED);
    let refused = run(rig.keys.retain(None, Vec::new(), condition(None))).unwrap_err();
    assert_eq!(refused.code(), firecraft_ports::kv::PRECONDITION_FAILED);
    assert!(rig.keys.prepared().contains(&key));
    run(rig.keys.retain(None, Vec::new(), condition(Some(b"held")))).unwrap();
    assert!(!rig.keys.prepared().contains(&key));
}
