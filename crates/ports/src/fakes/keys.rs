//! Stand-ins for `KeyProtector` and `Signer` that keep their contracts but protect nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use firecraft_model::{Category, Error, SecretBytes, error_code};

use super::{FakeKvStore, Faults, fnv1a, lock};
use crate::keys::{
    DeviceKeyState, KeyFamily, KeyId, KeyProtector, KeyUnavailable, NONCE_LEN, SealedSigningKey,
    Signer, TAG_LEN, authentication_failed, key_already_exists, key_not_held, keychain_unavailable,
    keyed_hash_input, no_such_key,
};
use crate::kv::{Precondition, precondition_failed};
use crate::maybe_send::{BoxFuture, MaybeSend};

const SIGNER_MAGIC: &[u8; 8] = b"FAKESIGN";

/// The device key does not exist: the port's own code, as a real adapter reports it.
fn no_device_key() -> Error {
    no_such_key()
}

/// The keychain cannot be used now: the port's own code with its cause, as a real adapter
/// reports it.
fn unavailable(cause: KeyUnavailable) -> Error {
    keychain_unavailable(cause)
}

/// A key that was never prepared, or was dropped: the port's own code, as on the web.
fn missing_key() -> Error {
    no_such_key()
}

#[derive(Debug)]
struct State {
    /// The device key, a number standing for its bytes; `None` while absent.
    device: Option<u64>,
    /// Set while the keys exist but cannot be used.
    unavailable: Option<KeyUnavailable>,
    /// Whether every generation's key exists while the device key does, as on desktop, where keys
    /// are derived; otherwise only prepared keys exist, as on the web.
    derived: bool,
    /// The keys made by `prepare` and not yet dropped.
    prepared: BTreeSet<KeyId>,
    /// Whether a key prepared while it does not exist is a new key, as a key generated in
    /// WebCrypto is: then each prepared key has a number of its own, mixed into its output.
    generating: bool,
    /// The number of each prepared key, while `generating`.
    instances: BTreeMap<KeyId, u64>,
    /// The number the next generated key takes.
    next_instance: u64,
    /// Whether the next `create` reports success but keeps nothing.
    lose_next_created: bool,
    /// The device key another instance makes just before the next `create`.
    made_meanwhile: Option<u64>,
    /// Why the keys cannot be used from the next `create` on.
    unavailable_after_create: Option<KeyUnavailable>,
    /// Whether `seal` returns one byte less than its contract says.
    short_seals: bool,
    /// The device key the next `create` makes.
    next_device: u64,
    /// How many times `create` made a device key.
    created: usize,
    /// Every key, its number while `generating`, and nonce sealed with, in order.
    seals: Vec<(KeyId, Option<u64>, [u8; NONCE_LEN])>,
}

/// A [`KeyProtector`] that binds the key, the nonce and the associated data like the real one, so
/// that a record moved, altered or opened under another key fails as it would with AES-256-GCM,
/// but whose "encryption" is a keystream and a tag made with FNV-1a, which anyone can reverse or
/// forge. Its output has the real layout's lengths: the ciphertext is as long as the plaintext,
/// followed by a 16-byte tag.
///
/// It starts as a device with no key ([`DeviceKeyState::Absent`]) and the web's rule that only
/// prepared keys exist; [`FakeKeyProtector::with_device_key`] starts with a key and
/// [`FakeKeyProtector::deriving`] gives the desktop's rule that every generation's key exists. It
/// records every seal, so a test can check that no nonce was used twice under one key.
#[derive(Clone, Debug)]
pub struct FakeKeyProtector {
    state: Arc<Mutex<State>>,
    faults: Faults,
    /// The store whose records fence `forget` and `retain`, as the web's keys share the store's
    /// database ([`FakeKeyProtector::fenced_by`]).
    fence: Option<FakeKvStore>,
}

impl Default for FakeKeyProtector {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                device: None,
                unavailable: None,
                derived: false,
                prepared: BTreeSet::new(),
                generating: false,
                instances: BTreeMap::new(),
                next_instance: 1,
                lose_next_created: false,
                made_meanwhile: None,
                unavailable_after_create: None,
                short_seals: false,
                next_device: 1,
                created: 0,
                seals: Vec::new(),
            })),
            faults: Faults::default(),
            fence: None,
        }
    }
}

impl FakeKeyProtector {
    /// The operation name of `seal`, for [`Faults::fail_next`].
    pub const SEAL: &'static str = "seal";
    /// The operation name of `erase`.
    pub const ERASE: &'static str = "erase";
    /// The operation name of `open`.
    pub const OPEN: &'static str = "open";
    /// The operation name of `keyed_hash`.
    pub const KEYED_HASH: &'static str = "keyed_hash";
    /// The operation name of `create`.
    pub const CREATE: &'static str = "create";
    /// The operation name of `prepare`.
    pub const PREPARE: &'static str = "prepare";

    /// A device with no key, on which only prepared keys exist.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The same device, whose keys are kept beside the records of `kv`, as the web's are in the
    /// store's own database: a `forget` or `retain` whose condition does not hold in `kv` fails
    /// with [`precondition_failed`] and drops nothing, as the web's adapter checks it in the
    /// transaction of its deletions (ARC-045). Without it a condition is not checked, as on
    /// desktop, where nothing is ever dropped from a keychain.
    #[must_use]
    pub fn fenced_by(mut self, kv: FakeKvStore) -> Self {
        self.fence = Some(kv);
        self
    }

    /// Fails unless `require` holds in the store this protector is fenced by.
    fn admits(&self, require: Option<&Precondition>) -> Result<(), Error> {
        match (&self.fence, require) {
            (Some(kv), Some(require)) if !kv.holds(require) => Err(precondition_failed()),
            _ => Ok(()),
        }
    }

    /// A device whose key is `device_key`, a number standing for its bytes: two protectors with
    /// the same number open each other's records, with different numbers they do not.
    #[must_use]
    pub fn with_device_key(device_key: u64) -> Self {
        let keys = Self::default();
        lock(&keys.state).device = Some(device_key);
        keys
    }

    /// The same device, on which every generation's key exists while the device key does, as when
    /// keys are derived on desktop.
    #[must_use]
    pub fn deriving(self) -> Self {
        lock(&self.state).derived = true;
        self
    }

    /// The same device, on which a key that is prepared while it does not exist is a new key, as
    /// a key generated in WebCrypto is: a key that was forgotten and is prepared again no longer
    /// opens what the old one sealed. Without it, a key prepared again is the same key, which
    /// hides a store that replaces a missing key (LOC-062, LOC-067). Has no effect on derived
    /// keys.
    #[must_use]
    pub fn generating(self) -> Self {
        lock(&self.state).generating = true;
        self
    }

    /// Makes the next `create` report success while keeping nothing, as a keychain that accepts
    /// an item and does not store it would (LOC-062).
    pub fn lose_next_created(&self) {
        lock(&self.state).lose_next_created = true;
    }

    /// Lets another instance make the device key `device_key` just before the next `create`, as
    /// two tabs that both find none do (LOC-062).
    pub fn made_before_next_create(&self, device_key: u64) {
        lock(&self.state).made_meanwhile = Some(device_key);
    }

    /// Makes the keys unusable for `cause` as soon as the next `create` has ended, whatever it
    /// gave, as a keychain that answers it and not the reading after it does.
    pub fn unavailable_after_next_create(&self, cause: KeyUnavailable) {
        lock(&self.state).unavailable_after_create = Some(cause);
    }

    /// Makes every later `seal` return one byte less than the port allows, or the right length
    /// again with `false`: an adapter that breaks its contract.
    pub fn set_short_seals(&self, short: bool) {
        lock(&self.state).short_seals = short;
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Makes the keys unusable for `cause`, or usable again with `None`. With
    /// [`KeyUnavailable::TimedOut`] it stands for a keychain that does not answer within the
    /// adapter's time limit: `state` reports it, and every other call that needs the keys fails,
    /// as the port says.
    pub fn set_unavailable(&self, cause: Option<KeyUnavailable>) {
        lock(&self.state).unavailable = cause;
    }

    /// How many times `create` made a device key.
    #[must_use]
    pub fn created(&self) -> usize {
        lock(&self.state).created
    }

    /// The keys that `prepare` made and that have not been dropped, in order.
    #[must_use]
    pub fn prepared(&self) -> Vec<KeyId> {
        lock(&self.state).prepared.iter().copied().collect()
    }

    /// How many seals were made under `key`.
    #[must_use]
    pub fn seals_under(&self, key: KeyId) -> usize {
        lock(&self.state)
            .seals
            .iter()
            .filter(|(sealed, _, _)| *sealed == key)
            .count()
    }

    /// Whether any nonce was used twice under one key (LOC-012).
    #[must_use]
    pub fn nonce_reused(&self) -> bool {
        let state = lock(&self.state);
        let mut seen = BTreeSet::new();
        !state.seals.iter().all(|seal| seen.insert(*seal))
    }

    /// The device key, if the keys can be used now.
    fn usable(state: &State) -> Result<u64, Error> {
        if let Some(cause) = state.unavailable {
            return Err(unavailable(cause));
        }
        state.device.ok_or_else(no_device_key)
    }

    /// The device key and, while generating, the key's own number, if `key` exists and can be
    /// used now.
    fn key(state: &State, key: KeyId) -> Result<(u64, Option<u64>), Error> {
        let device = Self::usable(state)?;
        if state.derived {
            Ok((device, None))
        } else if state.prepared.contains(&key) {
            Ok((device, state.instances.get(&key).copied()))
        } else {
            Err(missing_key())
        }
    }

    /// What names a key in its output: its label, and its own number while generating.
    fn name(key: KeyId, instance: Option<u64>) -> Vec<u8> {
        let mut name = key.label().into_bytes();
        if let Some(instance) = instance {
            name.push(b'#');
            name.extend_from_slice(&instance.to_le_bytes());
        }
        name
    }

    pub(super) fn keystream(
        device: u64,
        key: KeyId,
        instance: Option<u64>,
        nonce: &[u8; NONCE_LEN],
        length: usize,
    ) -> Vec<u8> {
        let label = Self::name(key, instance);
        let mut stream = Vec::with_capacity(length.saturating_add(8));
        let mut block = 0_u64;
        while stream.len() < length {
            stream.extend_from_slice(
                &fnv1a(&[
                    b"stream",
                    &device.to_le_bytes(),
                    &label,
                    nonce,
                    &block.to_le_bytes(),
                ])
                .to_le_bytes(),
            );
            block = block.wrapping_add(1);
        }
        stream.truncate(length);
        stream
    }

    pub(super) fn tag(
        device: u64,
        key: (KeyId, Option<u64>),
        nonce: &[u8; NONCE_LEN],
        associated_data: &[u8],
        ciphertext: &[u8],
    ) -> [u8; TAG_LEN] {
        let label = Self::name(key.0, key.1);
        let mut tag = [0_u8; TAG_LEN];
        for (half, chunk) in (0_u8..).zip(tag.chunks_mut(8)) {
            let part = fnv1a(&[
                b"tag",
                &[half],
                &device.to_le_bytes(),
                &label,
                nonce,
                associated_data,
                ciphertext,
            ]);
            for (byte, source) in chunk.iter_mut().zip(part.to_le_bytes()) {
                *byte = source;
            }
        }
        tag
    }
}

pub(super) fn ready<T: 'static + MaybeSend>(result: T) -> BoxFuture<'static, T> {
    Box::pin(async move { result })
}

impl KeyProtector for FakeKeyProtector {
    fn state(&self) -> BoxFuture<'_, Result<DeviceKeyState, Error>> {
        let state = lock(&self.state);
        let result = match (state.unavailable, state.device) {
            (Some(cause), _) => DeviceKeyState::Unavailable(cause),
            (None, None) => DeviceKeyState::Absent,
            (None, Some(_)) => DeviceKeyState::Ready,
        };
        ready(Ok(result))
    }

    fn create(&self) -> BoxFuture<'_, Result<(), Error>> {
        let after = lock(&self.state).unavailable_after_create.take();
        let result = match self.faults.take(Self::CREATE) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                if let Some(theirs) = state.made_meanwhile.take() {
                    state.device.get_or_insert(theirs);
                }
                if let Some(cause) = state.unavailable {
                    Err(unavailable(cause))
                } else if state.device.is_some() {
                    Err(key_already_exists())
                } else if std::mem::take(&mut state.lose_next_created) {
                    Ok(())
                } else {
                    state.device = Some(state.next_device);
                    state.next_device = state.next_device.wrapping_add(1);
                    state.created = state.created.saturating_add(1);
                    Ok(())
                }
            }
        };
        if after.is_some() {
            lock(&self.state).unavailable = after;
        }
        ready(result)
    }

    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        if let Some(error) = self.faults.take(Self::ERASE) {
            return ready(Err(error));
        }
        let mut state = lock(&self.state);
        state.device = None;
        state.prepared.clear();
        state.instances.clear();
        ready(Ok(()))
    }

    fn prepare(&self, key: KeyId) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::PREPARE) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                Self::usable(&state).map(|_| {
                    // A key that already exists is kept as it is; one that does not is made,
                    // and while generating it is a new key.
                    if state.prepared.insert(key) && state.generating {
                        let instance = state.next_instance;
                        state.next_instance = instance.wrapping_add(1);
                        state.instances.insert(key, instance);
                    }
                })
            }
        };
        ready(result)
    }

    fn forget(
        &self,
        key: KeyId,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        if let Err(error) = self.admits(require.as_ref()) {
            return ready(Err(error));
        }
        let mut state = lock(&self.state);
        state.prepared.remove(&key);
        state.instances.remove(&key);
        ready(Ok(()))
    }

    fn retain(
        &self,
        family: Option<KeyFamily>,
        live: Vec<u32>,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        if let Err(error) = self.admits(require.as_ref()) {
            return ready(Err(error));
        }
        let mut state = lock(&self.state);
        state.prepared.retain(|key| {
            let in_scope = match (family, key) {
                (Some(wanted), KeyId::Family { family, .. }) => wanted == *family,
                (None, KeyId::Meta { .. }) => true,
                _ => false,
            };
            !in_scope || live.contains(&key.generation())
        });
        let State {
            prepared,
            instances,
            ..
        } = &mut *state;
        instances.retain(|key, _| prepared.contains(key));
        ready(Ok(()))
    }

    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        let result = match self.faults.take(Self::SEAL) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                Self::key(&state, key).map(|(device, instance)| {
                    state.seals.push((key, instance, nonce));
                    let stream = Self::keystream(device, key, instance, &nonce, plaintext.len());
                    let mut sealed: Vec<u8> = plaintext
                        .iter()
                        .zip(stream)
                        .map(|(byte, mask)| byte ^ mask)
                        .collect();
                    let tag = Self::tag(device, (key, instance), &nonce, associated_data, &sealed);
                    sealed.extend_from_slice(&tag);
                    if state.short_seals {
                        sealed.pop();
                    }
                    sealed
                })
            }
        };
        ready(result)
    }

    fn open(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>> {
        let result = match self.faults.take(Self::OPEN) {
            Some(error) => Err(error),
            None => {
                let state = lock(&self.state);
                Self::key(&state, key).and_then(|(device, instance)| {
                    let split = sealed
                        .len()
                        .checked_sub(TAG_LEN)
                        .ok_or_else(authentication_failed)?;
                    let (ciphertext, tag) = sealed.split_at(split);
                    if Self::tag(device, (key, instance), &nonce, associated_data, ciphertext)
                        != tag
                    {
                        return Err(authentication_failed());
                    }
                    let stream = Self::keystream(device, key, instance, &nonce, ciphertext.len());
                    Ok(SecretBytes::new(
                        ciphertext
                            .iter()
                            .zip(stream)
                            .map(|(byte, mask)| byte ^ mask)
                            .collect(),
                    ))
                })
            }
        };
        ready(result)
    }

    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        let result = match self.faults.take(Self::KEYED_HASH) {
            Some(error) => Err(error),
            None => Self::usable(&lock(&self.state)).map(|device| {
                let input = keyed_hash_input(family, natural_key);
                let mut hash = [0_u8; 32];
                for (round, chunk) in (0_u8..).zip(hash.chunks_mut(8)) {
                    let part = fnv1a(&[b"index", &[round], &device.to_le_bytes(), &input]);
                    for (byte, source) in chunk.iter_mut().zip(part.to_le_bytes()) {
                        *byte = source;
                    }
                }
                hash
            }),
        };
        ready(result)
    }
}

/// A [`Signer`] whose "signature" is a checksum of the key and the message. Deterministic, and
/// useless as a signature.
///
/// It holds what it imported as the web's signer does: [`Signer::release`] lets go of a key, and
/// [`FakeSigner::forget_all`] lets go of every key, as a reload of the page does; a later `sign`
/// with such a key fails with the port's [`KEY_NOT_HELD`](crate::KEY_NOT_HELD). Importing the
/// same key again holds it again. Clones share what they hold.
#[derive(Clone, Debug, Default)]
pub struct FakeSigner {
    faults: Faults,
    held: Arc<Mutex<Holding>>,
}

/// What a [`FakeSigner`] no longer holds.
#[derive(Debug, Default)]
struct Holding {
    /// The sealed forms released one by one.
    released: BTreeSet<Vec<u8>>,
    /// How many times a key was released, for the tests' counts.
    releases: usize,
    /// Every key imported before this point is forgotten.
    forgot_all: bool,
    /// The keys imported after the last [`FakeSigner::forget_all`].
    imported_since: BTreeSet<Vec<u8>>,
}

impl FakeSigner {
    /// The operation name of `import`, for [`Faults::fail_next`].
    pub const IMPORT: &'static str = "import";
    /// The operation name of `sign`.
    pub const SIGN: &'static str = "sign";

    /// A signer with no queued failures.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Lets go of every key imported so far, as a reload of the page does on the web.
    pub fn forget_all(&self) {
        let mut held = lock(&self.held);
        held.forgot_all = true;
        held.imported_since.clear();
    }

    /// How many times [`Signer::release`] let go of a key it held.
    #[must_use]
    pub fn releases(&self) -> usize {
        lock(&self.held).releases
    }

    /// Whether `key` would sign now.
    #[must_use]
    pub fn holds(&self, key: &SealedSigningKey) -> bool {
        let held = lock(&self.held);
        let bytes = key.as_bytes();
        !held.released.contains(bytes) && (!held.forgot_all || held.imported_since.contains(bytes))
    }
}

impl Signer for FakeSigner {
    fn import(
        &self,
        private_key_pem: SecretBytes,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>> {
        let result = match self.faults.take(Self::IMPORT) {
            Some(error) => Err(error),
            None if private_key_pem.is_empty() => Err(Error::new(
                Category::InvalidInput,
                error_code!("fake.signer.empty_key"),
            )),
            None => {
                let mut sealed = SIGNER_MAGIC.to_vec();
                sealed.extend_from_slice(&fnv1a(&[private_key_pem.expose()]).to_le_bytes());
                let mut held = lock(&self.held);
                held.released.remove(&sealed);
                held.imported_since.insert(sealed.clone());
                Ok(SealedSigningKey::from_bytes(sealed))
            }
        };
        Box::pin(async move { result })
    }

    fn sign(
        &self,
        key: &SealedSigningKey,
        message: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        let result = match self.faults.take(Self::SIGN) {
            Some(error) => Err(error),
            None if !key.as_bytes().starts_with(SIGNER_MAGIC) => Err(Error::new(
                Category::InvalidInput,
                error_code!("fake.signer.unknown_key"),
            )),
            None if !self.holds(key) => Err(key_not_held()),
            None => Ok(fnv1a(&[key.as_bytes(), message]).to_le_bytes().to_vec()),
        };
        Box::pin(async move { result })
    }

    fn release(&self, key: &SealedSigningKey) {
        if self.holds(key) {
            let mut held = lock(&self.held);
            held.released.insert(key.as_bytes().to_vec());
            held.releases = held.releases.saturating_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FakeKeyProtector, FakeSigner};
    use crate::fakes::block_on;
    use crate::keys::{
        AUTHENTICATION_FAILED, DeviceKeyState, KeyFamily, KeyId, KeyProtector, KeyUnavailable,
        NO_SUCH_KEY, SealedSigningKey, Signer, TAG_LEN,
    };
    use firecraft_model::{Category, Error, SecretBytes, error_code};
    use firecraft_testkit::covers;

    const A: KeyFamily = KeyFamily::new("credentials");
    const B: KeyFamily = KeyFamily::new("settings");
    const A1: KeyId = KeyId::Family {
        family: A,
        generation: 1,
    };
    const A2: KeyId = KeyId::Family {
        family: A,
        generation: 2,
    };
    const M1: KeyId = KeyId::Meta { generation: 1 };
    const N1: [u8; 12] = [1; 12];
    const N2: [u8; 12] = [2; 12];

    fn seal(keys: &FakeKeyProtector, key: KeyId, nonce: [u8; 12], ad: &[u8]) -> Vec<u8> {
        block_on(keys.seal(key, nonce, b"secret", ad))
            .unwrap()
            .unwrap()
    }

    fn open_code(
        keys: &FakeKeyProtector,
        key: KeyId,
        nonce: [u8; 12],
        sealed: &[u8],
        ad: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        block_on(keys.open(key, nonce, sealed, ad))
            .unwrap()
            .map(|plain| plain.expose().to_vec())
            .map_err(|error| error.code().as_str())
    }

    #[test]
    fn sealing_binds_key_nonce_and_associated_data() {
        covers!("ARC-020");
        let keys = FakeKeyProtector::with_device_key(7).deriving();
        let sealed = seal(&keys, A1, N1, b"row-1");
        assert_eq!(sealed.len(), 6 + TAG_LEN);
        assert!(!sealed.windows(6).any(|w| w == b"secret"));
        assert_eq!(
            open_code(&keys, A1, N1, &sealed, b"row-1"),
            Ok(b"secret".to_vec())
        );
        let failed = Err(AUTHENTICATION_FAILED.as_str());
        assert_eq!(open_code(&keys, A2, N1, &sealed, b"row-1"), failed);
        assert_eq!(open_code(&keys, M1, N1, &sealed, b"row-1"), failed);
        assert_eq!(open_code(&keys, A1, N2, &sealed, b"row-1"), failed);
        assert_eq!(open_code(&keys, A1, N1, &sealed, b"row-2"), failed);
        assert_eq!(open_code(&keys, A1, N1, b"short", b"row-1"), failed);
        let mut altered = sealed.clone();
        altered[0] ^= 1;
        assert_eq!(open_code(&keys, A1, N1, &altered, b"row-1"), failed);
        // Another device does not open it.
        let other = FakeKeyProtector::with_device_key(8).deriving();
        assert_eq!(open_code(&other, A1, N1, &sealed, b"row-1"), failed);
        let h1 = block_on(keys.keyed_hash(A, b"x")).unwrap().unwrap();
        assert_eq!(h1, block_on(keys.keyed_hash(A, b"x")).unwrap().unwrap());
        assert_ne!(h1, block_on(keys.keyed_hash(B, b"x")).unwrap().unwrap());
        assert_ne!(h1, block_on(other.keyed_hash(A, b"x")).unwrap().unwrap());
        let error = Error::new(Category::Internal, error_code!("test.locked"));
        keys.faults()
            .fail_next(FakeKeyProtector::SEAL, error.clone());
        assert_eq!(block_on(keys.seal(A1, N1, b"", b"")).unwrap(), Err(error));
    }

    #[test]
    fn keys_exist_only_once_prepared_unless_derived() {
        covers!("ARC-020");
        let keys = FakeKeyProtector::with_device_key(1);
        assert_eq!(
            block_on(keys.seal(A1, N1, b"x", b""))
                .unwrap()
                .unwrap_err()
                .code()
                .as_str(),
            NO_SUCH_KEY.as_str()
        );
        block_on(keys.prepare(A1)).unwrap().unwrap();
        block_on(keys.prepare(A2)).unwrap().unwrap();
        block_on(keys.prepare(M1)).unwrap().unwrap();
        let sealed = seal(&keys, A1, N1, b"");
        block_on(keys.retain(Some(A), vec![2], None))
            .unwrap()
            .unwrap();
        assert_eq!(keys.prepared(), [A2, M1]);
        assert!(open_code(&keys, A1, N1, &sealed, b"").is_err());
        block_on(keys.retain(None, vec![2], None)).unwrap().unwrap();
        assert_eq!(keys.prepared(), [A2]);
        block_on(keys.forget(A2, None)).unwrap().unwrap();
        assert!(keys.prepared().is_empty());
        // Derived keys need no preparing.
        let derived = FakeKeyProtector::with_device_key(1).deriving();
        assert_eq!(
            open_code(&derived, A1, N1, &sealed, b""),
            Ok(b"secret".to_vec())
        );
    }

    #[test]
    fn the_device_key_is_reported_created_and_erased() {
        covers!("ARC-020");
        let keys = FakeKeyProtector::new();
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Absent
        );
        // No device key: every key is missing, under the port's code (LOC-016).
        assert_eq!(
            block_on(keys.keyed_hash(A, b""))
                .unwrap()
                .unwrap_err()
                .code(),
            NO_SUCH_KEY
        );
        block_on(keys.create()).unwrap().unwrap();
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Ready
        );
        // A key that exists is never written again.
        assert!(block_on(keys.create()).unwrap().is_err());
        assert_eq!(keys.created(), 1);
        keys.set_unavailable(Some(KeyUnavailable::Locked));
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Unavailable(KeyUnavailable::Locked)
        );
        assert!(block_on(keys.keyed_hash(A, b"")).unwrap().is_err());
        keys.set_unavailable(None);
        block_on(keys.prepare(M1)).unwrap().unwrap();
        block_on(keys.erase()).unwrap().unwrap();
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Absent
        );
        assert!(keys.prepared().is_empty());
    }

    #[test]
    fn a_keychain_that_does_not_answer_is_reported_as_a_state() {
        // The port's split for a keychain that does not answer in time (SEC-122): `state`
        // reports it, every other call that needs the keys fails.
        covers!("ARC-020");
        let keys = FakeKeyProtector::with_device_key(1).deriving();
        keys.set_unavailable(Some(KeyUnavailable::TimedOut));
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Unavailable(KeyUnavailable::TimedOut)
        );
        // The port's own code, so that the store can name it (LOC-016).
        assert_eq!(
            block_on(keys.keyed_hash(A, b"")).unwrap().unwrap_err(),
            crate::keys::keychain_unavailable(KeyUnavailable::TimedOut)
        );
        assert_eq!(
            block_on(keys.seal(A1, N1, b"x", b"")).unwrap().unwrap_err(),
            crate::keys::keychain_unavailable(KeyUnavailable::TimedOut)
        );
        assert!(block_on(keys.create()).unwrap().is_err());
        assert_eq!(keys.created(), 0);
        keys.set_unavailable(None);
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Ready
        );
    }

    #[test]
    fn a_nonce_used_twice_under_one_key_is_seen() {
        covers!("ARC-020");
        let keys = FakeKeyProtector::with_device_key(1).deriving();
        seal(&keys, A1, N1, b"");
        seal(&keys, A2, N1, b"");
        seal(&keys, A1, N2, b"");
        assert!(!keys.nonce_reused());
        assert_eq!(keys.seals_under(A1), 2);
        seal(&keys, A1, N1, b"");
        assert!(keys.nonce_reused());
    }

    #[test]
    fn a_generated_key_prepared_again_is_another_key() {
        covers!("ARC-020");
        let keys = FakeKeyProtector::with_device_key(1).generating();
        block_on(keys.prepare(A1)).unwrap().unwrap();
        let sealed = seal(&keys, A1, N1, b"");
        // Preparing a key that exists keeps it.
        block_on(keys.prepare(A1)).unwrap().unwrap();
        assert_eq!(
            open_code(&keys, A1, N1, &sealed, b""),
            Ok(b"secret".to_vec())
        );
        // Forgotten and prepared again, it is a new key, as a generated WebCrypto key is.
        block_on(keys.forget(A1, None)).unwrap().unwrap();
        block_on(keys.prepare(A1)).unwrap().unwrap();
        assert_eq!(
            open_code(&keys, A1, N1, &sealed, b""),
            Err(AUTHENTICATION_FAILED.as_str())
        );
        block_on(keys.prepare(A2)).unwrap().unwrap();
        let second = seal(&keys, A2, N1, b"");
        block_on(keys.retain(Some(A), vec![1], None))
            .unwrap()
            .unwrap();
        block_on(keys.prepare(A2)).unwrap().unwrap();
        assert!(open_code(&keys, A2, N1, &second, b"").is_err());
        // The same nonce under two different keys of one name is not a reuse.
        seal(&keys, A2, N1, b"");
        assert!(!keys.nonce_reused());
        // Without the option, a key prepared again is the same key, and nothing changes the
        // bytes a key gives.
        let plain = FakeKeyProtector::with_device_key(1);
        block_on(plain.prepare(A1)).unwrap().unwrap();
        let first = seal(&plain, A1, N1, b"");
        block_on(plain.forget(A1, None)).unwrap().unwrap();
        block_on(plain.prepare(A1)).unwrap().unwrap();
        assert_eq!(seal(&plain, A1, N2, b"").len(), first.len());
        assert_eq!(
            open_code(&plain, A1, N1, &first, b""),
            Ok(b"secret".to_vec())
        );
        let derived = FakeKeyProtector::with_device_key(1).deriving();
        assert_eq!(seal(&derived, A1, N1, b""), first);
    }

    #[test]
    fn a_lost_create_and_short_seals_break_the_contract_on_request() {
        covers!("ARC-020");
        let keys = FakeKeyProtector::new();
        keys.lose_next_created();
        block_on(keys.create()).unwrap().unwrap();
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Absent
        );
        assert_eq!(keys.created(), 0);
        // Only the next one.
        block_on(keys.create()).unwrap().unwrap();
        assert_eq!(
            block_on(keys.state()).unwrap().unwrap(),
            DeviceKeyState::Ready
        );
        block_on(keys.prepare(A1)).unwrap().unwrap();
        keys.set_short_seals(true);
        assert_eq!(seal(&keys, A1, N1, b"").len(), 6 + TAG_LEN - 1);
        keys.set_short_seals(false);
        assert_eq!(seal(&keys, A1, N2, b"").len(), 6 + TAG_LEN);
    }

    #[test]
    fn signer_is_deterministic_and_checks_its_keys() {
        covers!("ARC-020");
        let signer = FakeSigner::new();
        let key = block_on(signer.import(SecretBytes::new(b"-----BEGIN".to_vec())))
            .unwrap()
            .unwrap();
        assert!(!format!("{key:?}").contains("BEGIN"));
        let one = block_on(signer.sign(&key, b"msg")).unwrap().unwrap();
        assert_eq!(one, block_on(signer.sign(&key, b"msg")).unwrap().unwrap());
        assert_ne!(one, block_on(signer.sign(&key, b"other")).unwrap().unwrap());
        let foreign = SealedSigningKey::from_bytes(b"nope".to_vec());
        assert!(block_on(signer.sign(&foreign, b"msg")).unwrap().is_err());
        assert!(
            block_on(signer.import(SecretBytes::new(Vec::new())))
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn signer_forgets_what_it_released_and_everything_at_a_reload() {
        // As the web's signer: a released key, or every key after a reload, signs nothing and
        // fails with the port's own code; importing the key again holds it again.
        covers!("ARC-020", "SEC-076");
        let signer = FakeSigner::new();
        let one = block_on(signer.import(SecretBytes::new(b"one".to_vec())))
            .unwrap()
            .unwrap();
        let two = block_on(signer.import(SecretBytes::new(b"two".to_vec())))
            .unwrap()
            .unwrap();
        signer.release(&one);
        signer.release(&one);
        assert_eq!(signer.releases(), 1);
        let refused = block_on(signer.sign(&one, b"msg")).unwrap().unwrap_err();
        assert_eq!(refused.code(), crate::KEY_NOT_HELD);
        assert!(block_on(signer.sign(&two, b"msg")).unwrap().is_ok());
        signer.forget_all();
        let refused = block_on(signer.sign(&two, b"msg")).unwrap().unwrap_err();
        assert_eq!(refused.code(), crate::KEY_NOT_HELD);
        let again = block_on(signer.import(SecretBytes::new(b"two".to_vec())))
            .unwrap()
            .unwrap();
        assert!(block_on(signer.sign(&again, b"msg")).unwrap().is_ok());
        assert!(block_on(signer.sign(&one, b"msg")).unwrap().is_err());
    }
}
