//! A stand-in for the web's key protector with its vault (SEC-078, SEC-129, SEC-130): its keys
//! are kept beside the records of a [`FakeKvStore`] of [`FakeKvStore::whole_store`], as key
//! objects while no passphrase is set and wrapped under one, so that a second [`FakeVault`] over
//! the same store finds what the first left there, as a page loaded again does.
//!
//! It keeps the contract, the real `passphrase` record and the real names, and protects nothing:
//! a key is a number, and wrapping and sealing are made with FNV-1a, which anyone can reverse.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use firecraft_model::{Error, SecretBytes};

use super::keys::ready;
use super::{FakeKeyProtector, FakeKvStore, FakeSigner, Faults, block_on, fnv1a, lock};
use crate::keys::{
    DeviceKeyState, KeyFamily, KeyId, KeyProtector, KeyUnavailable, NONCE_LEN, SealedSigningKey,
    Signer, TAG_LEN, authentication_failed, key_already_exists, keyed_hash_input, no_such_key,
};
use crate::kv::{CopyChange, KeyChange, Precondition, precondition_failed, store_closed};
use crate::maybe_send::BoxFuture;
use crate::vault::{
    self, PASSPHRASE_RECORD, PassphraseRecord, PendingVault, SALT_LEN, Unlocking, Vault, VaultState,
};

/// The name of the index key (LOC-067).
const INDEX: &str = "index";

/// What a kept key object begins with.
const OBJECT: &[u8] = b"OBJECT";

/// What a value wrapped under a passphrase begins with.
const WRAPPED: &[u8] = b"WRAPPED";

/// Every number given to a key or a salt in this process, so that no two are alike.
static NEXT: AtomicU64 = AtomicU64::new(1);

fn new_number() -> u64 {
    fnv1a(&[b"key", &NEXT.fetch_add(1, Ordering::Relaxed).to_le_bytes()])
}

/// The name of `key` in the object store `keys` (LOC-067).
fn name_of(key: KeyId) -> String {
    match key {
        KeyId::Family { family, generation } => format!("family/{}/g{generation}", family.name()),
        KeyId::Meta { generation } => format!("meta/g{generation}"),
    }
}

/// The part of a name that names its generations, and the generation, for a family or meta key.
fn generation_of(name: &str) -> Option<(&str, u32)> {
    let (group, generation) = name.rsplit_once("/g")?;
    Some((group, generation.parse().ok()?))
}

/// The value kept for `bytes` wrapped under `derived` at `name`.
fn wrap(derived: u64, name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut kept = WRAPPED.to_vec();
    let mut tag = fnv1a(&[b"wrap", &derived.to_le_bytes(), name.as_bytes(), bytes]);
    kept.extend_from_slice(&tag.to_le_bytes());
    for byte in bytes {
        tag = fnv1a(&[b"mask", &derived.to_le_bytes(), &tag.to_le_bytes()]);
        let [mask, ..] = tag.to_le_bytes();
        kept.push(byte ^ mask);
    }
    kept
}

/// What `kept` holds at `name`, if it was wrapped there under `derived`.
fn unwrap(derived: u64, name: &str, kept: &[u8]) -> Option<Vec<u8>> {
    let (tag, masked) = kept.strip_prefix(WRAPPED)?.split_first_chunk::<8>()?;
    let mut chain = u64::from_le_bytes(*tag);
    let mut bytes = Vec::with_capacity(masked.len());
    for byte in masked {
        chain = fnv1a(&[b"mask", &derived.to_le_bytes(), &chain.to_le_bytes()]);
        let [mask, ..] = chain.to_le_bytes();
        bytes.push(byte ^ mask);
    }
    (wrap(derived, name, &bytes) == kept).then_some(bytes)
}

fn object(number: u64) -> Vec<u8> {
    let mut kept = OBJECT.to_vec();
    kept.extend_from_slice(&number.to_le_bytes());
    kept
}

/// The number of a kept key object.
fn number_of(kept: &[u8]) -> Option<u64> {
    kept.strip_prefix(OBJECT)
        .and_then(|number| number.try_into().ok())
        .map(u64::from_le_bytes)
}

fn number(bytes: &[u8]) -> Option<u64> {
    bytes.try_into().ok().map(u64::from_le_bytes)
}

/// What an unlocked tab holds.
#[derive(Clone, Debug, Default)]
struct Session {
    /// The `passphrase` record it unlocked with.
    record: Vec<u8>,
    /// The keys it unwrapped or stored, by name.
    keys: BTreeMap<String, u64>,
    /// The names whose wrapped key did not unwrap though the index key did.
    broken: BTreeSet<String>,
    /// The keys it made and has not stored: the number and the wrapped value.
    made: BTreeMap<String, (u64, Vec<u8>)>,
    /// The names in `made` of the keys every family has from the unlock.
    first: BTreeSet<String>,
    /// Whether it was unlocked below the root of the origin (SEC-079).
    below_root: bool,
}

#[derive(Debug, Default)]
struct State {
    session: Option<Session>,
    derivations: usize,
    seals: usize,
    /// The handles of the saved signing keys the signer was given.
    signing: Vec<SealedSigningKey>,
    /// Whether the browser closed the database.
    closed: bool,
}

/// A [`KeyProtector`] with a [`Vault`], over the keys kept in a [`FakeKvStore`] (see the module's
/// documentation). Clones are one tab; a new one over the same store is another, or the same
/// page loaded again.
#[derive(Clone, Debug)]
pub struct FakeVault {
    kv: FakeKvStore,
    signer: FakeSigner,
    state: Arc<Mutex<State>>,
    faults: Faults,
}

impl FakeVault {
    /// The operation name of every derivation, for [`Faults::fail_next`]: the code a real one
    /// fails with is [`vault::DERIVATION_FAILED`].
    pub const DERIVE: &'static str = "derive";
    /// The operation name of `prepare`.
    pub const PREPARE: &'static str = "prepare";
    /// The operation name of the vault's `state`.
    pub const STATE: &'static str = "vault_state";
    /// The operation name of `signing_keys`.
    pub const SIGNING_KEYS: &'static str = "signing_keys";

    /// A tab over the keys of `kv`, which hands saved signing keys to `signer`.
    #[must_use]
    pub fn new(kv: &FakeKvStore, signer: &FakeSigner) -> Self {
        Self {
            kv: kv.clone(),
            signer: signer.clone(),
            state: Arc::default(),
            faults: Faults::default(),
        }
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// The browser closes the database behind this tab (LOC-069): the vault's state, an unlock and
    /// an erasure fail from now on.
    pub fn close(&self) {
        lock(&self.state).closed = true;
    }

    /// Fails once the browser closed the database.
    fn open_still(&self) -> Result<(), Error> {
        if lock(&self.state).closed {
            Err(store_closed())
        } else {
            Ok(())
        }
    }

    /// How many saved signing keys this tab has given the signer and not taken back.
    #[must_use]
    pub fn signing(&self) -> usize {
        lock(&self.state).signing.len()
    }

    /// How many times this tab derived a key.
    #[must_use]
    pub fn derivations(&self) -> usize {
        lock(&self.state).derivations
    }

    /// How many records this tab sealed under a live key.
    #[must_use]
    pub fn seals(&self) -> usize {
        lock(&self.state).seals
    }

    /// The names kept in `keys`, those of the copy when `copy`, in order.
    #[must_use]
    pub fn names(&self, copy: bool) -> Vec<String> {
        self.kept(copy).into_keys().collect()
    }

    /// The value kept under `name`.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<Vec<u8>> {
        self.kept(false).remove(name)
    }

    /// Sets or removes the value kept under `name`, as someone editing the database would.
    pub fn tamper(&self, name: &str, value: Option<Vec<u8>>) {
        self.kv.with_keys(false, |keys| match value {
            Some(value) => keys.insert(name.as_bytes().to_vec(), value),
            None => keys.remove(name.as_bytes()),
        });
    }

    fn kept(&self, copy: bool) -> BTreeMap<String, Vec<u8>> {
        self.kv
            .with_keys(copy, |keys| {
                keys.iter()
                    .filter_map(|(name, value)| {
                        Some((String::from_utf8(name.clone()).ok()?, value.clone()))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn put(&self, name: &str, value: Vec<u8>) {
        self.tamper(name, Some(value));
    }

    fn admits(&self, require: Option<&Precondition>) -> Result<(), Error> {
        match require {
            Some(require) if !self.kv.holds(require) => Err(precondition_failed()),
            _ => Ok(()),
        }
    }

    /// The number of the key kept under `name`.
    fn key(&self, name: &str) -> Result<u64, Error> {
        let kept = self.value(name);
        let state = lock(&self.state);
        let Some(session) = &state.session else {
            return match kept {
                None => Err(no_such_key()),
                Some(kept) => number_of(&kept).ok_or_else(vault::keys_changed),
            };
        };
        if let Some(number) = session.keys.get(name) {
            Ok(*number)
        } else if session.broken.contains(name) {
            Err(authentication_failed())
        } else if kept.is_some() {
            Err(vault::required())
        } else {
            Err(no_such_key())
        }
    }

    fn checked(passphrase: &SecretBytes) -> Result<(), Error> {
        let text = std::str::from_utf8(passphrase.expose()).map_err(|_| vault::too_short())?;
        vault::check_passphrase(text)
    }

    fn derive(&self, passphrase: &SecretBytes, record: &PassphraseRecord) -> Result<u64, Error> {
        {
            let mut state = lock(&self.state);
            state.derivations = state.derivations.saturating_add(1);
        }
        match self.faults.take(Self::DERIVE) {
            Some(error) => Err(error),
            None => Ok(fnv1a(&[passphrase.expose(), record.text().as_bytes()])),
        }
    }

    /// The derived key of `passphrase` under the stored record, once it unwraps the index key,
    /// with the record's bytes.
    fn admit(&self, passphrase: &SecretBytes) -> Result<(u64, Vec<u8>), Error> {
        let stored = self.value(PASSPHRASE_RECORD).ok_or_else(vault::not_set)?;
        let record = PassphraseRecord::read(&stored)?;
        Self::checked(passphrase)?;
        let derived = self.derive(passphrase, &record)?;
        let index = self.value(INDEX).unwrap_or_default();
        unwrap(derived, INDEX, &index).ok_or_else(vault::wrong)?;
        Ok((derived, stored))
    }

    fn new_record() -> PassphraseRecord {
        let mut salt = [0_u8; SALT_LEN];
        for chunk in salt.chunks_mut(8) {
            for (byte, source) in chunk.iter_mut().zip(new_number().to_le_bytes()) {
                *byte = source;
            }
        }
        PassphraseRecord::new(salt)
    }

    fn open_vault(&self, passphrase: &SecretBytes, unlocking: &Unlocking) -> Result<(), Error> {
        let Unlocking {
            families,
            renew,
            below_root,
        } = unlocking;
        let (renew, below_root) = (*renew, *below_root);
        let (derived, record) = self.admit(passphrase)?;
        let kept = self.kept(false);
        let mut session = Session {
            record,
            below_root,
            ..Session::default()
        };
        let mut newest: BTreeMap<String, u32> = BTreeMap::new();
        for (name, value) in &kept {
            if let Some((group, generation)) = generation_of(name) {
                let newest = newest.entry(group.to_owned()).or_default();
                *newest = generation.max(*newest);
            }
            if name == PASSPHRASE_RECORD {
                continue;
            }
            let saved = vault::signer_credential(name).is_some();
            if saved && below_root {
                continue;
            }
            let opened = unwrap(derived, name, value);
            if saved {
                if let Some(pem) = opened
                    && let Some(Ok(handle)) = block_on(self.signer.import(SecretBytes::new(pem)))
                {
                    lock(&self.state).signing.push(handle);
                }
                continue;
            }
            match opened.as_deref().and_then(number) {
                Some(number) => _ = session.keys.insert(name.clone(), number),
                None => _ = session.broken.insert(name.clone()),
            }
        }
        let mut make = |name: String| {
            let number = new_number();
            let wrapped = wrap(derived, &name, &number.to_le_bytes());
            session.made.insert(name, (number, wrapped));
        };
        let mut first = BTreeSet::new();
        for family in families {
            let group = format!("family/{}", family.name());
            match newest.get(&group) {
                None => {
                    make(format!("{group}/g1"));
                    first.insert(format!("{group}/g1"));
                }
                Some(newest) if renew => make(format!("{group}/g{}", newest.saturating_add(1))),
                Some(_) => {}
            }
        }
        if renew {
            let meta = newest.get("meta").copied().unwrap_or(0);
            make(format!("meta/g{}", meta.saturating_add(1)));
        }
        session.first = first;
        lock(&self.state).session = Some(session);
        Ok(())
    }

    /// Stores the key `name` this tab made, if the passphrase is still the one it unlocked with.
    fn store_made(&self, name: &str) -> Result<(), Error> {
        let stored = self.value(PASSPHRASE_RECORD);
        let taken = self.value(name).is_some();
        let mut state = lock(&self.state);
        let Some(session) = &mut state.session else {
            return Ok(());
        };
        if stored
            .as_ref()
            .is_some_and(|stored| *stored != session.record)
            || taken
        {
            return Err(vault::required());
        }
        let (number, wrapped) = session.made.remove(name).ok_or_else(vault::required)?;
        session.keys.insert(name.to_owned(), number);
        drop(state);
        self.put(
            name,
            if stored.is_some() {
                wrapped
            } else {
                object(number)
            },
        );
        Ok(())
    }

    fn make_ready(&self, key: KeyId) -> Result<(), Error> {
        if let Some(error) = self.faults.take(Self::PREPARE) {
            return Err(error);
        }
        let name = name_of(key);
        let held = lock(&self.state)
            .session
            .as_ref()
            .map(|session| session.keys.contains_key(&name));
        match held {
            Some(true) => Ok(()),
            Some(false) => self.store_made(&name),
            None if self.value(PASSPHRASE_RECORD).is_some() => Err(vault::keys_changed()),
            None => {
                if self.value(&name).is_none() {
                    self.put(&name, object(new_number()));
                }
                Ok(())
            }
        }
    }

    /// Drops the names of `names` from what is kept and held.
    fn drop_names(&self, names: &[String]) {
        for name in names {
            self.tamper(name, None);
        }
        if let Some(session) = &mut lock(&self.state).session {
            session.keys.retain(|name, _| !names.contains(name));
        }
    }

    fn sealed(
        number: u64,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Vec<u8> {
        let stream = FakeKeyProtector::keystream(number, key, None, &nonce, plaintext.len());
        let mut sealed: Vec<u8> = plaintext
            .iter()
            .zip(stream)
            .map(|(byte, mask)| byte ^ mask)
            .collect();
        let tag = FakeKeyProtector::tag(number, (key, None), &nonce, associated_data, &sealed);
        sealed.extend_from_slice(&tag);
        sealed
    }

    fn opened(
        number: u64,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> Result<SecretBytes, Error> {
        let split = sealed
            .len()
            .checked_sub(TAG_LEN)
            .ok_or_else(authentication_failed)?;
        let (ciphertext, tag) = sealed.split_at(split);
        if FakeKeyProtector::tag(number, (key, None), &nonce, associated_data, ciphertext) != tag {
            return Err(authentication_failed());
        }
        let stream = FakeKeyProtector::keystream(number, key, None, &nonce, ciphertext.len());
        Ok(SecretBytes::new(
            ciphertext
                .iter()
                .zip(stream)
                .map(|(byte, mask)| byte ^ mask)
                .collect(),
        ))
    }

    fn hashed(number: u64, family: KeyFamily, natural_key: &[u8]) -> [u8; 32] {
        let input = keyed_hash_input(family, natural_key);
        let mut hash = [0_u8; 32];
        for (round, chunk) in (0_u8..).zip(hash.chunks_mut(8)) {
            let part = fnv1a(&[b"index", &[round], &number.to_le_bytes(), &input]);
            for (byte, source) in chunk.iter_mut().zip(part.to_le_bytes()) {
                *byte = source;
            }
        }
        hash
    }

    fn setting(&self, passphrase: &SecretBytes, keys: &[KeyId]) -> Result<Pending, Error> {
        if self.value(PASSPHRASE_RECORD).is_some() {
            return Err(vault::already_set());
        }
        Self::checked(passphrase)?;
        let record = Self::new_record();
        let derived = self.derive(passphrase, &record)?;
        let mut session = Session {
            record: record.text().into_bytes(),
            ..Session::default()
        };
        let mut changes: Vec<KeyChange> = self
            .names(false)
            .into_iter()
            .map(|name| KeyChange::Delete { name })
            .collect();
        let names = std::iter::once(INDEX.to_owned()).chain(keys.iter().copied().map(name_of));
        for name in names {
            let number = new_number();
            changes.push(KeyChange::PutBytes {
                value: wrap(derived, &name, &number.to_le_bytes()),
                name: name.clone(),
            });
            session.keys.insert(name, number);
        }
        changes.push(KeyChange::PutBytes {
            name: PASSPHRASE_RECORD.to_owned(),
            value: session.record.clone(),
        });
        Ok(self.pending(changes, Vec::new(), Some(session), true))
    }

    /// `kept` wrapped again under `new`.
    fn wrapped_again(
        kept: &BTreeMap<String, Vec<u8>>,
        old: u64,
        new: u64,
        record: &[u8],
    ) -> Vec<KeyChange> {
        kept.iter()
            .filter_map(|(name, value)| {
                let value = if name == PASSPHRASE_RECORD {
                    record.to_vec()
                } else {
                    // A key that did not unwrap stays as it is: nothing opens it either way.
                    wrap(new, name, &unwrap(old, name, value)?)
                };
                Some(KeyChange::PutBytes {
                    name: name.clone(),
                    value,
                })
            })
            .collect()
    }

    fn changing(&self, current: &SecretBytes, new: &SecretBytes) -> Result<Pending, Error> {
        Self::checked(new)?;
        let (old, _) = self.admit(current)?;
        let record = Self::new_record();
        let text = record.text().into_bytes();
        let derived = self.derive(new, &record)?;
        let keys = Self::wrapped_again(&self.kept(false), old, derived, &text);
        let copy = Self::wrapped_again(&self.kept(true), old, derived, &text)
            .into_iter()
            .map(CopyChange::Key)
            .collect();
        let session = lock(&self.state).session.clone().map(|session| Session {
            record: text,
            // What it made is wrapped under the old passphrase: it is made again when asked for.
            made: BTreeMap::new(),
            first: BTreeSet::new(),
            ..session
        });
        Ok(self.pending(keys, copy, session, false))
    }

    fn removing(&self, current: &SecretBytes) -> Result<Pending, Error> {
        let (derived, _) = self.admit(current)?;
        let mut held = BTreeMap::new();
        let changes = self
            .kept(false)
            .into_iter()
            .map(|(name, value)| {
                let number = unwrap(derived, &name, &value)
                    .filter(|_| vault::signer_credential(&name).is_none())
                    .as_deref()
                    .and_then(number);
                match number {
                    Some(number) => {
                        held.insert(name.clone().into_bytes(), object(number));
                        KeyChange::PutHeld { name }
                    }
                    None => KeyChange::Delete { name },
                }
            })
            .collect();
        self.kv.hold(held);
        Ok(self.pending(changes, Vec::new(), None, false))
    }

    fn pending(
        &self,
        keys: Vec<KeyChange>,
        copy: Vec<CopyChange>,
        session: Option<Session>,
        seals: bool,
    ) -> Pending {
        Pending {
            state: Arc::clone(&self.state),
            keys,
            copy,
            session,
            seals,
        }
    }
}

/// A preparation of [`FakeVault`].
#[derive(Debug)]
struct Pending {
    state: Arc<Mutex<State>>,
    keys: Vec<KeyChange>,
    copy: Vec<CopyChange>,
    /// What the tab holds once the batch has committed; `None` without a passphrase.
    session: Option<Session>,
    /// Whether records are sealed under its keys: a setting.
    seals: bool,
}

impl Pending {
    fn key(&self, name: &str) -> Result<u64, Error> {
        self.session
            .as_ref()
            .filter(|_| self.seals)
            .and_then(|session| session.keys.get(name).copied())
            .ok_or_else(no_such_key)
    }
}

impl PendingVault for Pending {
    fn changes(&self) -> (Vec<KeyChange>, Vec<CopyChange>) {
        (self.keys.clone(), self.copy.clone())
    }

    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        ready(
            self.key(&name_of(key))
                .map(|number| FakeVault::sealed(number, key, nonce, plaintext, associated_data)),
        )
    }

    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        ready(
            self.key(INDEX)
                .map(|number| FakeVault::hashed(number, family, natural_key)),
        )
    }

    fn committed(&self) {
        lock(&self.state).session.clone_from(&self.session);
    }
}

impl KeyProtector for FakeVault {
    fn state(&self) -> BoxFuture<'_, Result<DeviceKeyState, Error>> {
        let unlocked = lock(&self.state).session.is_some();
        let state = match self.value(INDEX) {
            None => DeviceKeyState::Absent,
            Some(kept) if unlocked || number_of(&kept).is_some() => DeviceKeyState::Ready,
            Some(_) => DeviceKeyState::Unavailable(KeyUnavailable::Failed),
        };
        ready(Ok(state))
    }

    fn create(&self) -> BoxFuture<'_, Result<(), Error>> {
        ready(if self.value(PASSPHRASE_RECORD).is_some() {
            Err(vault::keys_changed())
        } else if self.value(INDEX).is_some() {
            Err(key_already_exists())
        } else {
            self.put(INDEX, object(new_number()));
            Ok(())
        })
    }

    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        if let Err(error) = self.open_still() {
            return ready(Err(error));
        }
        for copy in [false, true] {
            self.kv.with_keys(copy, BTreeMap::clear);
        }
        let mut state = lock(&self.state);
        state.session = None;
        let signing = std::mem::take(&mut state.signing);
        drop(state);
        for handle in signing {
            self.signer.release(&handle);
        }
        ready(Ok(()))
    }

    fn prepare(&self, key: KeyId) -> BoxFuture<'_, Result<(), Error>> {
        ready(self.make_ready(key))
    }

    fn forget(
        &self,
        key: KeyId,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        ready(
            self.admits(require.as_ref())
                .map(|()| self.drop_names(&[name_of(key)])),
        )
    }

    fn retain(
        &self,
        family: Option<KeyFamily>,
        live: Vec<u32>,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        let group = family.map_or_else(
            || String::from("meta"),
            |family| format!("family/{}", family.name()),
        );
        ready(self.admits(require.as_ref()).map(|()| {
            let dropped: Vec<String> = self
                .names(false)
                .into_iter()
                .filter(|name| {
                    generation_of(name)
                        .is_some_and(|(of, generation)| of == group && !live.contains(&generation))
                })
                .collect();
            self.drop_names(&dropped);
        }))
    }

    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        ready(self.key(&name_of(key)).map(|number| {
            let mut state = lock(&self.state);
            state.seals = state.seals.saturating_add(1);
            drop(state);
            Self::sealed(number, key, nonce, plaintext, associated_data)
        }))
    }

    fn open(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>> {
        ready(
            self.key(&name_of(key))
                .and_then(|number| Self::opened(number, key, nonce, sealed, associated_data)),
        )
    }

    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        ready(
            self.key(INDEX)
                .map(|number| Self::hashed(number, family, natural_key)),
        )
    }

    fn is_closed(&self) -> bool {
        lock(&self.state).closed
    }

    fn vault(&self) -> Option<&dyn Vault> {
        Some(self)
    }
}

impl Vault for FakeVault {
    fn state(&self) -> BoxFuture<'_, Result<VaultState, Error>> {
        if let Some(error) = self.faults.take(Self::STATE) {
            return ready(Err(error));
        }
        if let Err(error) = self.open_still() {
            return ready(Err(error));
        }
        let kept = self.kept(false);
        let mut state = lock(&self.state);
        ready(Ok(if kept.contains_key(PASSPHRASE_RECORD) {
            if state.session.is_some() {
                VaultState::Unlocked
            } else {
                VaultState::Locked
            }
        } else {
            if kept
                .get(INDEX)
                .is_some_and(|kept| number_of(kept).is_some())
            {
                state.session = None;
            }
            VaultState::NoPassphrase
        }))
    }

    fn unlock(
        &self,
        passphrase: SecretBytes,
        unlocking: Unlocking,
    ) -> BoxFuture<'_, Result<(), Error>> {
        ready(
            self.open_still()
                .and_then(|()| self.open_vault(&passphrase, &unlocking)),
        )
    }

    fn tidies_signing_keys(&self) -> bool {
        !lock(&self.state)
            .session
            .as_ref()
            .is_some_and(|session| session.below_root)
    }

    fn keep_made(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        let first = lock(&self.state)
            .session
            .as_mut()
            .map(|session| std::mem::take(&mut session.first))
            .unwrap_or_default();
        ready(self.admits(require.as_ref()).map(|()| {
            for name in first {
                // Another tab's key, or another passphrase: this tab does not hold it.
                let _ = self.store_made(&name);
            }
        }))
    }

    fn begin_set(
        &self,
        passphrase: SecretBytes,
        keys: Vec<KeyId>,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>> {
        ready(
            self.setting(&passphrase, &keys)
                .map(|pending| Arc::new(pending) as Arc<dyn PendingVault>),
        )
    }

    fn begin_change(
        &self,
        current: SecretBytes,
        new: SecretBytes,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>> {
        ready(
            self.changing(&current, &new)
                .map(|pending| Arc::new(pending) as Arc<dyn PendingVault>),
        )
    }

    fn begin_removal(
        &self,
        current: SecretBytes,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>> {
        ready(
            self.removing(&current)
                .map(|pending| Arc::new(pending) as Arc<dyn PendingVault>),
        )
    }

    fn save_signing_key(
        &self,
        credential_id: String,
        private_key_pem: SecretBytes,
        passphrase: SecretBytes,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>> {
        let name = vault::signer_key_name(&credential_id).ok_or_else(no_such_key);
        let result = name.and_then(|name| {
            let (derived, _) = self.admit(&passphrase)?;
            self.admits(require.as_ref())?;
            let kept = wrap(derived, &name, private_key_pem.expose());
            let sealed =
                block_on(self.signer.import(private_key_pem)).ok_or_else(no_such_key)??;
            self.put(&name, kept);
            lock(&self.state).signing.push(sealed.clone());
            Ok(sealed)
        });
        ready(result)
    }

    fn signing_keys(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        if let Some(error) = self.faults.take(Self::SIGNING_KEYS) {
            return ready(Err(error));
        }
        ready(Ok(self
            .names(false)
            .iter()
            .filter_map(|name| vault::signer_credential(name))
            .map(str::to_owned)
            .collect()))
    }

    fn drop_signing_keys(
        &self,
        credentials: Vec<String>,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        let names: Vec<String> = credentials
            .iter()
            .filter_map(|id| vault::signer_key_name(id))
            .collect();
        ready(
            self.admits(require.as_ref())
                .map(|()| self.drop_names(&names)),
        )
    }
}

#[cfg(test)]
mod tests;
