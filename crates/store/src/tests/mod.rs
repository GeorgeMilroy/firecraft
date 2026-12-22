//! Tests of the store against the fakes of the ports, and the test-only families they use.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::string_slice,
    reason = "test code: counts of a few thousand, and slices of hexadecimal ASCII"
)]

mod clearing;
mod copy_fence;
mod counts;
mod families;
mod key_fence;
mod key_states;
mod migration;
mod opening;
mod properties;
mod records;
mod released;
mod sequences;
mod several;
mod vault;
mod vector;

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use firecraft_model::Error;
use firecraft_ports::fakes::{FakeClock, FakeKeyProtector, FakeKvStore, FakeRandom, block_on};
use firecraft_ports::{KeyId, KeyProtector, KvEntry, Random};
use serde::{Deserialize, Serialize};

use crate::family::{Family, FamilySpec, Lookup};
use crate::layout::{
    META_FAMILY, META_SCHEMA, OwnRecord, Pointer, RECORDS, associated_data, envelope,
};
use crate::store::{Fencing, Ports, RecordKey, Store};

/// Runs a future built on the fakes, which never wait.
pub fn run<F: Future>(future: F) -> F::Output {
    block_on(future).expect("the fakes complete without waiting")
}

/// Runs a future built on the fakes whose only waits are sleeps on `clock`: whenever it has
/// nothing else to do, the clock moves on to the nearest sleep's deadline, as virtual time
/// passes. Returns the output and every wait the clock was moved through, in order.
pub fn run_timed<F: Future>(clock: &FakeClock, future: F) -> (F::Output, Vec<Duration>) {
    let mut future = std::pin::pin!(future);
    let mut waits = Vec::new();
    for _ in 0..10_000 {
        let flag = Arc::new(Woken::default());
        let waker = Waker::from(Arc::clone(&flag));
        if let Poll::Ready(output) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return (output, waits);
        }
        if !flag.0.load(Ordering::SeqCst) {
            let nearest = clock
                .nearest_sleeper()
                .expect("the future waits for something other than the clock");
            waits.push(nearest);
            clock.advance(nearest);
        }
    }
    panic!("the future did not finish");
}

/// Records that a waker was used.
#[derive(Default)]
struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A test-only family found by natural key, with schema versions 1 and 2, which proves the
/// migration path until a released family has a second version (LOC-021).
pub struct Notes;

/// A note at schema version 2.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub title: String,
    pub pinned: bool,
}

/// A note at schema version 1, before `pinned` was added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteV1 {
    pub title: String,
}

impl Family for Notes {
    const SPEC: FamilySpec = FamilySpec::new("test_notes", 2, Lookup::NaturalKey);
    type Record = Note;

    fn decode(schema_version: u32, plaintext: &[u8]) -> Option<Note> {
        match schema_version {
            1 => serde_json::from_slice::<NoteV1>(plaintext)
                .ok()
                .map(|note| Note {
                    title: note.title,
                    pinned: false,
                }),
            2 => serde_json::from_slice(plaintext).ok(),
            _ => None,
        }
    }
}

/// The same family as a build that knew only version 1 declared it.
pub struct NotesV1;

impl Family for NotesV1 {
    const SPEC: FamilySpec = FamilySpec::new("test_notes", 1, Lookup::NaturalKey);
    type Record = NoteV1;
}

/// A test-only family read in order (LOC-063).
pub struct Events;

impl Family for Events {
    const SPEC: FamilySpec = FamilySpec::new("test_events", 1, Lookup::InOrder);
    type Record = String;
}

/// A second test-only family found by natural key, to show that families stay apart.
pub struct Tags;

impl Family for Tags {
    const SPEC: FamilySpec = FamilySpec::new("test_tags", 1, Lookup::NaturalKey);
    type Record = String;
}

/// The families of a build at version 2 of the notes.
pub const FAMILIES: [FamilySpec; 3] = [Notes::SPEC, Events::SPEC, Tags::SPEC];

/// The families of a build that knew only version 1 of the notes.
pub const OLD_FAMILIES: [FamilySpec; 3] = [NotesV1::SPEC, Events::SPEC, Tags::SPEC];

/// The fakes behind one store, shared by every instance a test opens on them, as a device's
/// store and keychain are.
#[derive(Clone)]
pub struct Rig {
    pub kv: FakeKvStore,
    pub keys: FakeKeyProtector,
    pub random: FakeRandom,
    pub clock: FakeClock,
}

impl Rig {
    /// A device with no key and no store, whose keys exist only once prepared, as on the web,
    /// and where a key forgotten and prepared again is a new key, as a generated WebCrypto key
    /// is (LOC-062, LOC-067).
    /// Its keys are kept beside the store's records, as the web's are, so that dropping a key
    /// under a condition checks it in the store (ARC-045).
    pub fn new() -> Self {
        Self::over(FakeKvStore::new())
    }

    /// The same device, with a store that refuses to make or remove the pre-migration copy
    /// without a condition, as the browser's adapter does (ARC-045, LOC-022).
    pub fn fenced() -> Self {
        Self::over(FakeKvStore::fenced())
    }

    fn over(kv: FakeKvStore) -> Self {
        Self {
            keys: FakeKeyProtector::new().generating().fenced_by(kv.clone()),
            kv,
            random: FakeRandom::with_seed(1),
            clock: FakeClock::default(),
        }
    }

    pub fn ports(&self) -> Ports {
        Ports {
            kv: Arc::new(self.kv.clone()),
            keys: Arc::new(self.keys.clone()),
            random: Arc::new(self.random.clone()),
            clock: Arc::new(self.clock.clone()),
        }
    }

    /// The same store, on a device whose key is `device_key` and derives every key.
    pub fn on_device(&self, device_key: u64) -> Self {
        Self {
            keys: FakeKeyProtector::with_device_key(device_key)
                .deriving()
                .fenced_by(self.kv.clone()),
            ..self.clone()
        }
    }

    pub fn open_with(&self, families: &[FamilySpec], fencing: Fencing) -> Result<Store, Error> {
        self.open_timed(families, fencing).0
    }

    /// Opens the store as [`Rig::open_with`] does, and returns every wait opening made.
    pub fn open_timed(
        &self,
        families: &[FamilySpec],
        fencing: Fencing,
    ) -> (Result<Store, Error>, Vec<Duration>) {
        run_timed(&self.clock, Store::open(self.ports(), families, fencing))
    }

    pub fn open(&self) -> Result<Store, Error> {
        self.open_with(&FAMILIES, Fencing::Exclusive)
    }

    pub fn entries(&self) -> Vec<KvEntry> {
        self.kv.entries(RECORDS)
    }

    pub fn keys_text(&self) -> Vec<String> {
        self.entries()
            .into_iter()
            .map(|(key, _)| String::from_utf8(key).unwrap())
            .collect()
    }

    pub fn value(&self, key: &str) -> Option<Vec<u8>> {
        self.entries()
            .into_iter()
            .find(|(stored, _)| stored == key.as_bytes())
            .map(|(_, value)| value)
    }

    /// Opens the own record `record` of meta generation `meta` with the fake, as the store
    /// would.
    pub fn own_plaintext(&self, meta: u32, record: &OwnRecord) -> Option<Vec<u8>> {
        let key = record.key(meta);
        let stored = self.value(&key)?;
        let crate::layout::Envelope::V1 { nonce, sealed } = crate::layout::parse_envelope(&stored)
        else {
            return None;
        };
        let data = associated_data(META_FAMILY, &key, META_SCHEMA);
        run(self
            .keys
            .open(KeyId::Meta { generation: meta }, nonce, sealed, &data))
        .ok()
        .map(|plain| plain.expose().to_vec())
    }

    pub fn pointer(&self, meta: u32, record: &OwnRecord) -> Option<Pointer> {
        Pointer::decode(&self.own_plaintext(meta, record)?)
    }

    /// A nonce from the device's `Random`, as the store would draw it, so that no two records a
    /// test builds share one under a key.
    fn nonce(&self) -> [u8; 12] {
        let mut nonce = [0; 12];
        self.random.fill(&mut nonce).unwrap();
        nonce
    }

    /// Seals `plaintext` as a record of `family` at `store_key`, under `key` and with
    /// `schema_version` in its associated data, and stores it outside any batch: how a test
    /// builds a record the store did not write.
    pub fn plant(
        &self,
        key: KeyId,
        family: &str,
        store_key: &str,
        schema_version: u32,
        plaintext: &[u8],
    ) {
        let nonce = self.nonce();
        let data = associated_data(family, store_key, schema_version);
        let sealed = run(self.keys.seal(key, nonce, plaintext, &data)).unwrap();
        self.kv.tamper(
            RECORDS,
            store_key.as_bytes().to_vec(),
            envelope(&nonce, &sealed),
        );
    }

    /// The stored bytes of own record `record` of meta generation `meta` holding `plaintext`.
    pub fn seal_own(&self, meta: u32, record: &OwnRecord, plaintext: &[u8]) -> Vec<u8> {
        let key = record.key(meta);
        let nonce = self.nonce();
        let data = associated_data(META_FAMILY, &key, META_SCHEMA);
        let sealed = run(self
            .keys
            .seal(KeyId::Meta { generation: meta }, nonce, plaintext, &data))
        .unwrap();
        envelope(&nonce, &sealed)
    }

    /// Runs `write`, which commits batches through this rig, then takes its changes back out of
    /// the store and has them land, all at once, just before the next batch: how a test has another instance
    /// write between this one's reading of the store and its first batch, with whatever that
    /// instance's code really writes.
    pub fn hold_back<T>(&self, write: impl FnOnce() -> T) -> T {
        let before = self.entries();
        let result = write();
        let after = self.entries();
        for (key, _) in &after {
            if !before.iter().any(|(old, _)| old == key) {
                self.kv.tamper_remove(RECORDS, key);
            }
        }
        for (key, value) in &before {
            if !after.iter().any(|(new, _)| new == key) {
                self.kv.interject_removal(RECORDS, key.clone());
            }
            self.kv.tamper(RECORDS, key.clone(), value.clone());
        }
        for (key, value) in after {
            if !before.contains(&(key.clone(), value.clone())) {
                self.kv.interject(RECORDS, key, value);
            }
        }
        result
    }

    /// The stored count of own record `record` (`count`) or the count of pointer `record` of
    /// meta generation `meta`.
    pub fn stored_count(&self, meta: u32, record: &OwnRecord) -> Option<u64> {
        match record {
            OwnRecord::Count => self
                .own_plaintext(meta, record)
                .and_then(|plain| crate::layout::decode_u64(&plain)),
            _ => self.pointer(meta, record).map(|pointer| pointer.count),
        }
    }

    /// Stores own record `record` of meta generation `meta` holding `plaintext`.
    pub fn plant_own(&self, meta: u32, record: &OwnRecord, plaintext: &[u8]) {
        self.plant(
            KeyId::Meta { generation: meta },
            META_FAMILY,
            &record.key(meta),
            META_SCHEMA,
            plaintext,
        );
    }
}

/// The natural key of note `n`.
pub fn note_key(n: u32) -> RecordKey {
    RecordKey::Natural(format!("note-{n}").into_bytes())
}

pub fn note(n: u32) -> Note {
    Note {
        title: format!("Note {n}"),
        pinned: n.is_multiple_of(2),
    }
}
