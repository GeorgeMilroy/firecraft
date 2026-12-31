//! The `KeyProtector` and `Signer` ports: the only places key material lives (ARC-023).
//!
//! The byte layout of a stored record (envelope, nonce, associated data, store keys) belongs to
//! the `store` crate. What an adapter needs to derive or name its keys is here, because both
//! adapters need it and neither may depend on the store: the `info` label of each key (LOC-019)
//! and the input of the keyed hash (LOC-063).

use firecraft_model::{Category, Error, ErrorCode, SecretBytes, error_code, text};

use crate::kv::Precondition;
use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// The length of a nonce in bytes: 96 bits (LOC-012, LOC-060).
pub const NONCE_LEN: usize = 12;

/// The length of an AES-GCM tag in bytes: 128 bits (LOC-060).
pub const TAG_LEN: usize = 16;

/// The `info` label of the index key, the HMAC-SHA-256 key of the keyed hash (LOC-019).
pub const INDEX_LABEL: &str = "firecraft/v1/index";

/// The code of the error [`KeyProtector::open`] returns when the tag does not verify: the record
/// was altered, moved, or sealed under another key (LOC-011, LOC-015). An adapter **must** use
/// this code for that case and no other, so that the store can tell a record that fails
/// authentication from a key that cannot be used.
pub const AUTHENTICATION_FAILED: ErrorCode = error_code!("keys.open.unauthentic");

/// The error of [`AUTHENTICATION_FAILED`].
#[must_use]
pub const fn authentication_failed() -> Error {
    Error::new(Category::Internal, AUTHENTICATION_FAILED)
}

/// The code of the error an adapter returns when the key a call needs does not exist: on desktop
/// the device-bound key, from which every key is derived, is not in the keychain; on the web the
/// key of a family generation, the index key or a meta key was never prepared or was dropped
/// (LOC-016, LOC-062). An adapter **must** use this code for a key that does not exist and no
/// other, so that the store can name a missing key as such, apart from a keychain that cannot be
/// used now.
pub const NO_SUCH_KEY: ErrorCode = error_code!("keys.no_such_key");

/// The error of [`NO_SUCH_KEY`].
#[must_use]
pub const fn no_such_key() -> Error {
    Error::new(Category::NotFound, NO_SUCH_KEY)
}

/// The code of the error of [`KeyProtector::create`] when the key already exists: nothing is
/// written (LOC-062). An adapter **must** use this code for that case and no other, so that the
/// store can use a key that another instance made at the same moment.
pub const KEY_ALREADY_EXISTS: ErrorCode = error_code!("keys.already_exists");

/// The error of [`KEY_ALREADY_EXISTS`].
#[must_use]
pub const fn key_already_exists() -> Error {
    Error::new(Category::Conflict, KEY_ALREADY_EXISTS)
}

/// The code of the error [`Signer::sign`] returns for a sealed form whose key the adapter no
/// longer holds: on the web the page was loaded again since the key was imported, or the key was
/// released ([`Signer::release`]), so the credential must be supplied again (SEC-076, CON-127).
/// An adapter **must** use this code for that case and no other, so that the engine can ask for
/// the credential again rather than report a failure.
pub const KEY_NOT_HELD: ErrorCode = error_code!("signer.key_not_held");

/// The error of [`KEY_NOT_HELD`].
#[must_use]
pub const fn key_not_held() -> Error {
    Error::new(Category::NotFound, KEY_NOT_HELD)
}

/// The code of the error an adapter returns when the keychain cannot be used now: it refused
/// access, is locked, failed, or did not answer within the adapter's time limit (SEC-122,
/// LOC-016). The fact `cause` names which: `denied`, `locked`, `failed` or `timed_out`. An
/// adapter **must** use this code for that case, so that the store can name it as LOC-016 asks
/// without knowing the adapter.
pub const KEYCHAIN_UNAVAILABLE: ErrorCode = error_code!("keys.keychain_unavailable");

/// The error of [`KEYCHAIN_UNAVAILABLE`] for `cause`.
#[must_use]
pub fn keychain_unavailable(cause: KeyUnavailable) -> Error {
    let cause = match cause {
        KeyUnavailable::Denied => text!("denied"),
        KeyUnavailable::Locked => text!("locked"),
        KeyUnavailable::Failed => text!("failed"),
        KeyUnavailable::TimedOut => text!("timed_out"),
    };
    Error::new(Category::Permission, KEYCHAIN_UNAVAILABLE).with_fact(text!("cause"), cause)
}

/// The cause of `error` when it is a [`KEYCHAIN_UNAVAILABLE`] error, `None` for any other code.
/// A cause the code does not name, or none, reads as [`KeyUnavailable::Failed`]: the keychain
/// still cannot be used, for a reason the adapter did not tell apart.
#[must_use]
pub fn keychain_unavailable_cause(error: &Error) -> Option<KeyUnavailable> {
    if error.code() != KEYCHAIN_UNAVAILABLE {
        return None;
    }
    Some(
        match error.fact("cause").and_then(|value| value.as_text()) {
            Some("denied") => KeyUnavailable::Denied,
            Some("locked") => KeyUnavailable::Locked,
            Some("timed_out") => KeyUnavailable::TimedOut,
            _ => KeyUnavailable::Failed,
        },
    )
}

/// A record family, named by its identifier (LOC-020). The names are fixed in code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyFamily(&'static str);

impl KeyFamily {
    /// The family called `name`.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// The name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        self.0
    }
}

/// Which key seals a record (LOC-019, ADR-0013): one generation of a family's key, or one
/// generation of the meta key that seals the store's own records (LOC-064). Generations are
/// counted from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyId {
    /// The AES-256-GCM key of generation `generation` of `family`.
    Family {
        /// The family.
        family: KeyFamily,
        /// The generation, from 1.
        generation: u32,
    },
    /// The AES-256-GCM key of meta generation `generation`.
    Meta {
        /// The generation, from 1.
        generation: u32,
    },
}

impl KeyId {
    /// The `info` label from which the desktop adapter derives this key with HKDF-SHA-256
    /// (LOC-019): `firecraft/v1/family/<family id>/g<generation>` or `firecraft/v1/meta/g<m>`,
    /// the generation in decimal without leading zeros. Its ASCII bytes are the `info` input.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Family { family, generation } => {
                format!("firecraft/v1/family/{}/g{generation}", family.name())
            }
            Self::Meta { generation } => format!("firecraft/v1/meta/g{generation}"),
        }
    }

    /// The generation.
    #[must_use]
    pub const fn generation(self) -> u32 {
        match self {
            Self::Family { generation, .. } | Self::Meta { generation } => generation,
        }
    }
}

/// The message of the keyed hash of `natural_key` in `family` (LOC-013, LOC-063): the family
/// identifier's length in bytes as a 32-bit unsigned big-endian integer, the identifier, then the
/// natural key. Framing the identifier by its length makes the input injective, so the same
/// natural key in two families gives unrelated hashes.
#[must_use]
pub fn keyed_hash_input(family: KeyFamily, natural_key: &[u8]) -> Vec<u8> {
    let name = family.name().as_bytes();
    // A family identifier is a short constant of the build; one longer than 2^32 - 1 bytes
    // cannot exist, so the saturation never changes a real input.
    let length = u32::try_from(name.len()).unwrap_or(u32::MAX);
    let mut input = Vec::with_capacity(
        4_usize
            .saturating_add(name.len())
            .saturating_add(natural_key.len()),
    );
    input.extend_from_slice(&length.to_be_bytes());
    input.extend_from_slice(name);
    input.extend_from_slice(natural_key);
    input
}

/// Why the device's keys cannot be used, as far as the keychain or the browser tells the causes
/// apart (LOC-016).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyUnavailable {
    /// The user or the system refused access.
    Denied,
    /// The keychain is locked.
    Locked,
    /// Any other failure the system reported.
    Failed,
    /// The keychain did not answer within the adapter's time limit (SEC-122): the call was
    /// abandoned, and nothing is known about the item. Also while an abandoned change of the item
    /// may still come to pass (LOC-062).
    TimedOut,
}

/// The state of the device's keys, read without creating anything (LOC-016, LOC-062).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceKeyState {
    /// The keys exist and can be used.
    Ready,
    /// The keychain reports that the item does not exist (on the web: no key has been made).
    Absent,
    /// The keys exist, or may exist, but cannot be used now.
    Unavailable(KeyUnavailable),
}

/// Seals and opens records with the device's keys, and computes keyed hashes, without handing a
/// key to its caller (spec 002 section 5, ARC-023, SEC-001 to SEC-003).
///
/// The store builds every byte of the layout: it draws the nonce from the `Random` port, builds
/// the associated data (LOC-011) and assembles the envelope (LOC-060). An adapter only encrypts,
/// decrypts and hashes, with AES-256-GCM and HMAC-SHA-256 from an established library or the
/// platform (LOC-018).
///
/// An adapter **must** keep every key inside itself (on the web: as WebCrypto keys that script
/// cannot read), fail [`KeyProtector::open`] with [`AUTHENTICATION_FAILED`] rather than return
/// unauthenticated bytes, and never log or return key bytes, plaintext or associated data, in an
/// error or otherwise. On desktop the keys of [`KeyId`] are derived from the device-bound key with
/// the labels of [`KeyId::label`] (LOC-019); on the web each is a WebCrypto key of its own
/// (LOC-067).
///
/// An adapter whose keys a passphrase can wrap also offers a [`Vault`](crate::vault::Vault)
/// ([`KeyProtector::vault`], SEC-078): the web's from M2; desktop's comes with SEC-004.
pub trait KeyProtector: MaybeSend + MaybeSync {
    /// Reads the state of the device's keys without creating or changing anything (LOC-016,
    /// LOC-062). A failure of the keychain is a state, [`DeviceKeyState::Unavailable`]: that
    /// includes a keychain that did not answer within the adapter's time limit
    /// ([`KeyUnavailable::TimedOut`], SEC-122). The error is for a port that cannot work at all,
    /// such as an unsupported one (ARC-022).
    ///
    /// Only this call reports a keychain that cannot be used as a state. Every other call of the
    /// port that needs the keychain ([`KeyProtector::create`], [`KeyProtector::erase`], and the
    /// first [`KeyProtector::seal`], [`KeyProtector::open`] or [`KeyProtector::keyed_hash`] while
    /// no key is held) fails with an error of the adapter instead, also at the time limit: a
    /// `create` or `erase` that was abandoned may still reach the keychain, so its caller reads the
    /// state again rather than assume an outcome. Until such a change has ended, the state is
    /// [`KeyUnavailable::TimedOut`] and no key is given out, also one that was held before.
    fn state(&self) -> BoxFuture<'_, Result<DeviceKeyState, Error>>;

    /// Creates the device's keys: on desktop the device-bound key, written to the keychain and
    /// read back before this completes; on the web the index key. The store calls it only when
    /// [`KeyProtector::state`] reported [`DeviceKeyState::Absent`] and the store holds no record
    /// at all (LOC-062). An adapter **must** fail, and write nothing, when the item already
    /// exists.
    fn create(&self) -> BoxFuture<'_, Result<(), Error>>;

    /// Erases every key of the device, for **Erase all data** (SEC-092), which removes the keys
    /// before the store.
    fn erase(&self) -> BoxFuture<'_, Result<(), Error>>;

    /// Makes the key of `key` usable before its first seal: on the web it generates the key and
    /// stores it durably before this completes (LOC-067); on desktop, where every key is derived,
    /// it does nothing. A key that already exists is kept as it is.
    fn prepare(&self, key: KeyId) -> BoxFuture<'_, Result<(), Error>>;

    /// Drops the key of `key` once no record sealed under it remains (LOC-067). On desktop it does
    /// nothing.
    ///
    /// `require` fences the deletion as [`KvStore::make_backup`](crate::KvStore::make_backup)'s
    /// condition fences the copy (ARC-045): it names a record of the store whose keys these are,
    /// and is checked as a batch's [`Precondition`] is, in the same transaction as the deletion;
    /// when it does not hold, the call fails with
    /// [`PRECONDITION_FAILED`](crate::kv::PRECONDITION_FAILED) and deletes nothing. So a tab that
    /// lost the store between its own commit and this call cannot delete a key the tab that
    /// holds the store needs. `None` is for a store whose instance lock is exclusive for the life
    /// of the process. An adapter that never deletes a key (desktop, whose keys are derived)
    /// needs no check: it deletes nothing whether the condition holds or not.
    fn forget(&self, key: KeyId, require: Option<Precondition>)
    -> BoxFuture<'_, Result<(), Error>>;

    /// Drops every key of `family` (the meta key when `None`) whose generation is not in `live`,
    /// for the clean-up at start of LOC-067: a key prepared by a process that ended before its
    /// first record was stored. Keys of families not named are never touched. On desktop it does
    /// nothing. `require` fences the deletions as it does [`KeyProtector::forget`]'s: when it
    /// does not hold, nothing is deleted.
    fn retain(
        &self,
        family: Option<KeyFamily>,
        live: Vec<u32>,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>>;

    /// Encrypts `plaintext` with AES-256-GCM under `key` with `nonce`, bound to
    /// `associated_data`, and returns the ciphertext followed by the 16-byte tag: exactly
    /// [`TAG_LEN`] bytes longer than `plaintext`.
    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>>;

    /// Decrypts `sealed` (ciphertext followed by the tag) under `key` with `nonce`, if the tag
    /// verifies with `associated_data`; otherwise fails with [`AUTHENTICATION_FAILED`].
    fn open(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>>;

    /// HMAC-SHA-256 under the index key of [`keyed_hash_input`]`(family, natural_key)`
    /// (LOC-013, LOC-063). Equal inputs give equal outputs on this device, the same natural key
    /// in two families gives unrelated outputs, and nothing about the natural key can be learned
    /// without the key.
    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>>;

    /// Whether the platform itself closed the database of the keys, so that every later call that
    /// needs it fails with [`STORE_CLOSED`](crate::kv::STORE_CLOSED) until the page is loaded again
    /// (LOC-069): never when it was closed for another connection that deletes or upgrades it,
    /// after which the next call opens it anew. `false` on desktop.
    fn is_closed(&self) -> bool {
        false
    }

    /// The operations of the passphrase, where the adapter has them (SEC-129, SEC-130): the
    /// web's. `None` on desktop, where every one of them is `Unsupported` until SEC-004
    /// (ARC-022).
    fn vault(&self) -> Option<&dyn crate::vault::Vault> {
        None
    }
}

/// A service account private key in the form a `Signer` adapter can load again. The bytes are
/// opaque to everyone but the adapter, and they are **not** protected by themselves: on desktop
/// they are the key itself (a version byte, then the key's PKCS #8 bytes). They are therefore kept
/// only inside a record of the `credentials` family, which the store seals like every other record
/// (SEC-005); they are never written anywhere unsealed, never logged, and never shown. Neither
/// `Debug` nor any serialization shows them: the type implements no serialization at all, and its
/// `Debug` gives the length only.
///
/// On the web they are a handle that names a key the adapter holds for the session only, as a
/// WebCrypto key that script cannot read (SEC-076): nothing of the key is in them, and after a
/// reload they sign nothing. A caller treats both forms alike and never assumes that a value
/// read back from the store can still sign.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedSigningKey(Vec<u8>);

impl SealedSigningKey {
    /// Wraps bytes an adapter produced, or that the store read back.
    #[must_use]
    pub const fn from_bytes(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// The bytes to store.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for SealedSigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SealedSigningKey(<{} bytes>)", self.0.len())
    }
}

impl SealedSigningKey {
    /// Overwrites the whole allocation, as [`SecretBytes`] does, with writes the compiler cannot
    /// remove as dead stores before the memory is freed (`firecraft_model::secret::erase`).
    fn erase(&mut self) {
        firecraft_model::secret::erase(&mut self.0);
    }
}

/// A desktop adapter's sealed form can hold the key material itself, which the store then seals
/// as a record of the `credentials` family (SEC-005): the bytes are erased when the value is
/// dropped, as best effort, like [`SecretBytes`].
impl Drop for SealedSigningKey {
    fn drop(&mut self) {
        self.erase();
    }
}

/// Imports a service account private key and signs assertions with it, without exposing the key
/// (spec 002 section 5, ARC-023, KC-001).
///
/// An adapter **must** drop every copy of the imported key once it has sealed it, and sign with
/// RSASSA-PKCS1-v1_5 over SHA-256 (RS256). Which RSA implementation does that safely on desktop
/// is open (ARQ-1, KC-082) and decided in M1, when this port gets its adapters.
pub trait Signer: MaybeSend + MaybeSync {
    /// Imports a PKCS #8 private key (the `private_key` of a key file) and returns its sealed form.
    fn import(
        &self,
        private_key_pem: SecretBytes,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>>;

    /// Signs `message` with the key in `key`. A key the adapter no longer holds fails with
    /// [`KEY_NOT_HELD`].
    fn sign(&self, key: &SealedSigningKey, message: &[u8])
    -> BoxFuture<'_, Result<Vec<u8>, Error>>;

    /// Lets go of the key `key` names, once no credential uses it any more: the connection that
    /// held it was removed, its credential replaced, or all data erased (CON-054, SEC-092). A
    /// later [`Signer::sign`] with it fails with [`KEY_NOT_HELD`]. An adapter whose sealed form
    /// is the key itself (desktop) holds nothing to let go of, since dropping the sealed form
    /// erases it: that is what the default does. An adapter that holds the key apart from its
    /// sealed form (the web, SEC-076) **must** drop it here.
    fn release(&self, key: &SealedSigningKey) {
        let _ = key;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AUTHENTICATION_FAILED, INDEX_LABEL, KEYCHAIN_UNAVAILABLE, KeyFamily, KeyId, KeyUnavailable,
        NO_SUCH_KEY, SealedSigningKey, authentication_failed, keychain_unavailable,
        keychain_unavailable_cause, keyed_hash_input, no_such_key,
    };
    use firecraft_model::{Category, Error};
    use firecraft_testkit::covers;

    #[test]
    fn a_missing_key_has_a_code_of_its_own() {
        // The store tells a key that does not exist (LOC-062: maybe create one; LOC-016: say
        // "not found") from a record that fails authentication and from a keychain that cannot
        // be used now, by the code alone.
        covers!("LOC-016", "LOC-062");
        assert_eq!(no_such_key().code(), NO_SUCH_KEY);
        assert_eq!(no_such_key().category(), Category::NotFound);
        assert_eq!(NO_SUCH_KEY.as_str(), "keys.no_such_key");
        assert_ne!(NO_SUCH_KEY, AUTHENTICATION_FAILED);
        assert_ne!(authentication_failed().category(), Category::NotFound);
    }

    #[test]
    fn a_keychain_that_cannot_be_used_has_a_code_of_its_own_with_its_cause() {
        // The store names this case by the code and passes the cause on (LOC-016); the code's
        // text and the cause's words are what adapters and earlier errors already used.
        covers!("LOC-016", "SEC-122");
        assert_eq!(KEYCHAIN_UNAVAILABLE.as_str(), "keys.keychain_unavailable");
        assert_ne!(KEYCHAIN_UNAVAILABLE, NO_SUCH_KEY);
        for (cause, word) in [
            (KeyUnavailable::Denied, "denied"),
            (KeyUnavailable::Locked, "locked"),
            (KeyUnavailable::Failed, "failed"),
            (KeyUnavailable::TimedOut, "timed_out"),
        ] {
            let error = keychain_unavailable(cause);
            assert_eq!(error.code(), KEYCHAIN_UNAVAILABLE);
            assert_eq!(error.category(), Category::Permission);
            assert_eq!(
                error.fact("cause").and_then(|value| value.as_text()),
                Some(word)
            );
            // The store reads the cause back from the error alone.
            assert_eq!(keychain_unavailable_cause(&error), Some(cause));
        }
        assert_eq!(keychain_unavailable_cause(&no_such_key()), None);
        // A cause the code does not name is still a keychain that cannot be used.
        assert_eq!(
            keychain_unavailable_cause(&Error::new(Category::Permission, KEYCHAIN_UNAVAILABLE)),
            Some(KeyUnavailable::Failed)
        );
    }

    #[test]
    fn labels_follow_the_layout() {
        covers!("LOC-019");
        let family = KeyFamily::new("connections");
        assert_eq!(
            KeyId::Family {
                family,
                generation: 1
            }
            .label(),
            "firecraft/v1/family/connections/g1"
        );
        assert_eq!(
            KeyId::Family {
                family,
                generation: 4_294_967_295
            }
            .label(),
            "firecraft/v1/family/connections/g4294967295"
        );
        assert_eq!(
            KeyId::Meta { generation: 10 }.label(),
            "firecraft/v1/meta/g10"
        );
        assert_eq!(INDEX_LABEL, "firecraft/v1/index");
    }

    #[test]
    fn the_hash_input_frames_the_family_by_its_length() {
        covers!("LOC-013", "LOC-063");
        assert_eq!(
            keyed_hash_input(KeyFamily::new("ab"), b"c"),
            b"\x00\x00\x00\x02abc"
        );
        // Without the length, `ab` + `c` and `a` + `bc` would hash alike.
        assert_ne!(
            keyed_hash_input(KeyFamily::new("ab"), b"c"),
            keyed_hash_input(KeyFamily::new("a"), b"bc")
        );
        assert_eq!(
            keyed_hash_input(KeyFamily::new("settings"), b""),
            b"\x00\x00\x00\x08settings"
        );
    }

    /// The bytes of a sealed signing key, the private key itself on desktop, are erased the way
    /// `SecretBytes` erases its own: the whole allocation, spare capacity included, by writes the
    /// compiler cannot remove. A plain `fill(0)` leaves the spare capacity as it was.
    #[test]
    fn a_sealed_signing_key_erases_its_whole_allocation() {
        covers!("SEC-005");
        let mut bytes = Vec::with_capacity(64);
        bytes.extend_from_slice(b"\x01pkcs8-bytes-made-in-the-test");
        let mut key = SealedSigningKey::from_bytes(bytes);
        key.erase();
        assert_eq!(key.as_bytes().len(), 64);
        assert!(key.as_bytes().iter().all(|byte| *byte == 0));
    }
}
