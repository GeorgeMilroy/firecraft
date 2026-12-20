//! The `KeyProtector` and `Signer` ports: the only places key material lives (ARC-023).

use firecraft_model::{Error, SecretBytes};

use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// A record family, named by its identifier (LOC-020). Each generation of a family has a key of
/// its own, derived on desktop with the label `firecraft/v1/family/<identifier>/g<generation>`
/// (LOC-019, ADR-0013), so that a record sealed for one family cannot be opened as another. The
/// names are fixed in code. Which generation's key a call uses, and the meta key that seals the
/// store's own records (LOC-064), are not yet expressed by this port; M1 adds them with the store.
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

/// Seals and opens records with the device's keys, and computes keyed hashes, without handing a
/// key to its caller (spec 002 section 5, ARC-023, SEC-001 to SEC-003).
///
/// An adapter **must** keep every key inside itself (on the web: as WebCrypto keys that script
/// cannot read), use authenticated encryption that binds `associated_data` and the family, and
/// fail `open` with an error rather than return unauthenticated bytes. It **must not** log or
/// return key bytes, plaintext or associated data in an error.
///
/// M1 extends this port with creating and erasing the device-bound key (SEC-002, SEC-007), and
/// M13 with the passphrase wrapping of SEC-004 and SEC-078; those methods are not guessed here.
pub trait KeyProtector: MaybeSend + MaybeSync {
    /// Encrypts `plaintext` for `family`, bound to `associated_data`, which the store builds as
    /// LOC-011 says.
    fn seal(
        &self,
        family: KeyFamily,
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>>;

    /// Decrypts what [`KeyProtector::seal`] returned, if `family` and `associated_data` match.
    fn open(
        &self,
        family: KeyFamily,
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>>;

    /// HMAC-SHA-256 under the index key, not under `family`'s key, of `family`'s identifier
    /// framed in front of `data`: the identifier's length in bytes as a 32-bit unsigned big-endian
    /// integer, the identifier, then `data`, the record's natural key (LOC-013, LOC-063,
    /// ADR-0013). Equal inputs give equal outputs on this device, the same `data` in two families
    /// gives unrelated outputs, and nothing about `data` can be learned without the key. It forms
    /// the store keys of records that must not reveal their natural key.
    fn keyed_hash(&self, family: KeyFamily, data: &[u8]) -> BoxFuture<'_, Result<[u8; 32], Error>>;
}

/// A service account private key in the form a `Signer` adapter can load again: encrypted, or a
/// handle to a key the platform holds. The bytes are opaque to everyone but the adapter, and the
/// store saves them as they are.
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

    /// Signs `message` with the key in `key`.
    fn sign(&self, key: &SealedSigningKey, message: &[u8])
    -> BoxFuture<'_, Result<Vec<u8>, Error>>;
}
