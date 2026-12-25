//! The desktop `KeyProtector` (ARC-023, LOC-010, LOC-016, LOC-019, LOC-062).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use firecraft_model::{Error, SecretBytes};
use firecraft_ports::keys::{NONCE_LEN, no_such_key};
use firecraft_ports::{
    BoxFuture, DeviceKeyState, KeyFamily, KeyId, KeyProtector, KeyUnavailable, Precondition, Random,
};
use zeroize::Zeroizing;

use super::crypto::{DEVICE_KEY_LEN, DeviceKey};
use super::keychain::{Fault, Keychain, SystemKeychain};
use super::offthread::{self, Answer, KEYCHAIN_TIME_LIMIT};
use super::{already_exists, keychain_timed_out, keychain_unavailable};

/// What one read of the keychain item gave.
enum Reading {
    Key(DeviceKey),
    Absent,
    Unavailable(KeyUnavailable),
    /// The item exists but is not 32 bytes: not a key this build wrote.
    WrongLength,
}

impl Reading {
    fn of(item: Result<Zeroizing<Vec<u8>>, Fault>) -> Self {
        match item {
            Ok(bytes) => DeviceKey::from_item(bytes).map_or(Self::WrongLength, Self::Key),
            Err(Fault::Absent) => Self::Absent,
            Err(Fault::Unavailable(cause)) => Self::Unavailable(cause),
        }
    }
}

/// The end of a keychain call run off the caller's thread, as the port's error when it did not
/// answer: after the time limit, `keychain_unavailable` with the cause "timed out" (SEC-122).
/// For `create` and `erase`; a read reports the same ends as a [`Reading`].
fn answered<T>(answer: Answer<T>) -> Result<T, Error> {
    match answer {
        Answer::Answered(value) => Ok(value),
        Answer::TimedOut => Err(keychain_timed_out()),
        Answer::Lost => Err(keychain_unavailable(KeyUnavailable::Failed)),
    }
}

/// The turn to change the item, once whoever has it is done.
fn taken<K: Keychain>(keychain: &K) -> MutexGuard<'_, ()> {
    keychain
        .turn()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Whether a change of the item is under way. Its caller may have given it up long ago: until it
/// ends, nobody can tell whether the item found now is the one that stays.
fn changing<K: Keychain>(keychain: &K) -> bool {
    matches!(keychain.turn().try_lock(), Err(TryLockError::WouldBlock))
}

/// Seals, opens and hashes with keys derived from the device-bound key in the operating system's
/// keychain (ADR-0005, ADR-0013, ADR-0014).
///
/// - The item is read when the store asks for the state, and the key is then held in memory, in a
///   type that erases itself, for the life of the protector. Every key the store names is derived
///   from it for each call with HKDF-SHA-256 (LOC-019); none is kept.
/// - Nothing is ever created as a side effect: only [`KeyProtector::create`] writes the item, and
///   only after a read in the same call found none (LOC-062). One call at a time changes the item
///   ([`Keychain::turn`]), and one that waits for its turn past the time limit changes nothing.
/// - While a change is under way, one given up after the time limit above all, the item is not
///   read: the state is [`KeyUnavailable::TimedOut`], so that nothing is saved under a key that a
///   late removal takes away. How the change ended is read once it has: a key removed late is
///   absent, one that stayed is used again. A change that never ends keeps the keys unavailable
///   to this process.
/// - Every keychain call runs on a thread of its own and is abandoned after the time limit
///   (30 seconds, SEC-122) or when its caller is gone, and an abandoned call begins no change.
///   [`KeyProtector::state`] then answers [`KeyUnavailable::TimedOut`] as a state; every other
///   call ends with `keys.keychain_unavailable` and the cause `timed_out`.
/// - When the device-bound key does not exist, sealing, opening and hashing fail with the port's
///   `keys.no_such_key` (LOC-016).
pub struct DesktopKeyProtector<K: Keychain = SystemKeychain> {
    keychain: Arc<K>,
    random: Arc<dyn Random>,
    limit: Duration,
    /// The device-bound key, once read or created: held until its removal begins.
    held: Mutex<Option<Arc<DeviceKey>>>,
}

impl DesktopKeyProtector<SystemKeychain> {
    /// The protector of this build's keychain item, with `random` for a new key: the operating
    /// system's generator, [`crate::OsRandom`], in the apps.
    ///
    /// # Errors
    ///
    /// Unsupported where no keychain store exists yet (Linux, until M11), and
    /// `keys.keychain_unavailable` when the store refuses to name the item.
    pub fn system(random: Arc<dyn Random>) -> Result<Self, Error> {
        SystemKeychain::open().map(|keychain| Self::new(keychain, random))
    }
}

impl<K: Keychain> DesktopKeyProtector<K> {
    /// A protector of the item behind `keychain`.
    #[must_use]
    pub fn new(keychain: K, random: Arc<dyn Random>) -> Self {
        Self {
            keychain: Arc::new(keychain),
            random,
            limit: KEYCHAIN_TIME_LIMIT,
            held: Mutex::new(None),
        }
    }

    /// The same protector with another time limit for each keychain call, for tests; the apps
    /// keep the 30 seconds of SEC-122.
    #[must_use]
    pub fn with_time_limit(self, limit: Duration) -> Self {
        Self { limit, ..self }
    }

    fn held(&self) -> Option<Arc<DeviceKey>> {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn hold(&self, key: DeviceKey) -> Arc<DeviceKey> {
        let key = Arc::new(key);
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&key));
        key
    }

    fn let_go(&self) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Reads the item once, off the caller's thread. A read that does not answer within the
    /// time limit, or whose thread is lost, is a reading like any other failure of the keychain,
    /// so that [`KeyProtector::state`] reports it as a state (LOC-016, SEC-122). So is an item that
    /// is being changed: what a read found now might be gone or replaced a moment later.
    async fn read(&self) -> Reading {
        if changing(&*self.keychain) {
            return Reading::Unavailable(KeyUnavailable::TimedOut);
        }
        let keychain = Arc::clone(&self.keychain);
        match offthread::run(self.limit, move |_| keychain.read()).await {
            Answer::Answered(item) => Reading::of(item),
            Answer::TimedOut => Reading::Unavailable(KeyUnavailable::TimedOut),
            Answer::Lost => Reading::Unavailable(KeyUnavailable::Failed),
        }
    }

    /// The device-bound key: the one held, or else the item, read now and held from then on.
    async fn key(&self) -> Result<Arc<DeviceKey>, Error> {
        if let Some(key) = self.held() {
            return Ok(key);
        }
        match self.read().await {
            Reading::Key(key) => Ok(self.hold(key)),
            Reading::Absent => Err(no_such_key()),
            Reading::Unavailable(cause) => Err(keychain_unavailable(cause)),
            Reading::WrongLength => Err(keychain_unavailable(KeyUnavailable::Failed)),
        }
    }

    async fn state_now(&self) -> Result<DeviceKeyState, Error> {
        Ok(match self.read().await {
            Reading::Absent => DeviceKeyState::Absent,
            Reading::Unavailable(cause) => DeviceKeyState::Unavailable(cause),
            // An item this build did not write is never used, and never replaced (LOC-062).
            Reading::WrongLength => DeviceKeyState::Unavailable(KeyUnavailable::Failed),
            Reading::Key(key) => match self.held() {
                None => {
                    self.hold(key);
                    DeviceKeyState::Ready
                }
                Some(held) if held.same_as(&key) => DeviceKeyState::Ready,
                // The item changed since it was read: the records already sealed in this
                // process are under the key held, so the new one is not taken up, and the store
                // is told that the keys cannot be used.
                Some(_) => DeviceKeyState::Unavailable(KeyUnavailable::Failed),
            },
        })
    }

    async fn create_now(&self) -> Result<(), Error> {
        let mut bytes = Zeroizing::new(vec![0_u8; DEVICE_KEY_LEN]);
        self.random.fill(&mut bytes)?;
        let key = DeviceKey::from_item(bytes)
            .ok_or_else(|| keychain_unavailable(KeyUnavailable::Failed))?;
        let keychain = Arc::clone(&self.keychain);
        let outcome = offthread::run(self.limit, move |gate| -> Result<DeviceKey, Error> {
            // An earlier call may still be writing: its item is found by the read below.
            let _turn = taken(&*keychain);
            match Reading::of(keychain.read()) {
                Reading::Absent => {}
                Reading::Key(_) | Reading::WrongLength => return Err(already_exists()),
                Reading::Unavailable(cause) => return Err(keychain_unavailable(cause)),
            }
            // A call abandoned after the time limit writes nothing.
            match gate.write(|| keychain.write(key.expose())) {
                None => return Err(keychain_timed_out()),
                Some(Err(Fault::Unavailable(cause))) => return Err(keychain_unavailable(cause)),
                Some(Err(Fault::Absent)) => {
                    return Err(keychain_unavailable(KeyUnavailable::Failed));
                }
                Some(Ok(())) => {}
            }
            // Read back before the store's first batch is committed (LOC-062).
            match Reading::of(keychain.read()) {
                Reading::Key(read) if read.same_as(&key) => Ok(key),
                Reading::Unavailable(cause) => Err(keychain_unavailable(cause)),
                Reading::Key(_) | Reading::Absent | Reading::WrongLength => {
                    Err(keychain_unavailable(KeyUnavailable::Failed))
                }
            }
        })
        .await;
        let key = answered(outcome)??;
        self.hold(key);
        Ok(())
    }

    async fn erase_now(&self) -> Result<(), Error> {
        // Before the outcome is known: a removal given up may still come to pass, and nothing may
        // be sealed under its key then. A key that stays is read again.
        self.let_go();
        let keychain = Arc::clone(&self.keychain);
        let deleted = answered(
            offthread::run(self.limit, move |gate| {
                let _turn = taken(&*keychain);
                gate.write(|| keychain.delete())
            })
            .await,
        )?;
        match deleted {
            None => Err(keychain_timed_out()),
            Some(Ok(()) | Err(Fault::Absent)) => Ok(()),
            Some(Err(Fault::Unavailable(cause))) => Err(keychain_unavailable(cause)),
        }
    }
}

impl<K: Keychain> KeyProtector for DesktopKeyProtector<K> {
    fn state(&self) -> BoxFuture<'_, Result<DeviceKeyState, Error>> {
        Box::pin(self.state_now())
    }

    fn create(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.create_now())
    }

    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.erase_now())
    }

    fn prepare(&self, _key: KeyId) -> BoxFuture<'_, Result<(), Error>> {
        // Every key is derived on desktop: there is nothing to make.
        Box::pin(async { Ok(()) })
    }

    // Every key is derived from the device-bound key: nothing is ever deleted here, so there is
    // nothing a condition could keep a second instance from deleting, and the condition is not
    // read. The desktop's instance lock is exclusive for the life of the process (ARC-045), so
    // the store passes none anyway.
    fn forget(
        &self,
        _key: KeyId,
        _require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn retain(
        &self,
        _family: Option<KeyFamily>,
        _live: Vec<u32>,
        _require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        let plaintext = Zeroizing::new(plaintext.to_vec());
        let associated_data = associated_data.to_vec();
        Box::pin(async move {
            self.key()
                .await?
                .seal(key, nonce, &plaintext, &associated_data)
        })
    }

    fn open(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>> {
        let sealed = sealed.to_vec();
        let associated_data = associated_data.to_vec();
        Box::pin(async move {
            self.key()
                .await?
                .open(key, nonce, &sealed, &associated_data)
        })
    }

    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        let natural_key = Zeroizing::new(natural_key.to_vec());
        Box::pin(async move { self.key().await?.keyed_hash(family, &natural_key) })
    }
}
