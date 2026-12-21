//! The primitives of the desktop vault, all from `aws-lc-rs` (LOC-018, ADR-0014): HKDF-SHA-256 to
//! derive every key from the device-bound key (LOC-019), AES-256-GCM to seal and open records
//! (LOC-010, LOC-060) and HMAC-SHA-256 for the keyed hash of a natural key (LOC-013, LOC-063).
//!
//! The derived keys are expanded straight into the library's own key objects, so their bytes are
//! never in a buffer of this crate; only the device-bound key is, in [`DeviceKey`], which erases
//! itself. Every key is derived again for each call and dropped after it: HKDF costs microseconds,
//! and no derived key outlives the call that needed it.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::{hkdf, hmac};
use firecraft_model::{Category, Error, SecretBytes, error_code};
use firecraft_ports::keys::{INDEX_LABEL, NONCE_LEN, TAG_LEN, authentication_failed};
use firecraft_ports::{KeyFamily, KeyId, keys::keyed_hash_input};
use zeroize::{Zeroize, Zeroizing};

/// The length of the device-bound key: 256 bits (SEC-002, LOC-019).
pub const DEVICE_KEY_LEN: usize = 32;

/// The salt of every derivation: none, which RFC 5869 defines as HashLen (32) zero bytes
/// (LOC-019, ADR-0013 decision 3).
const NO_SALT: [u8; 32] = [0; 32];

/// The error of a primitive that refused its input for a reason other than authentication, which
/// the library does not tell apart further (an input too long for AES-GCM, an internal failure).
fn primitive_failed() -> Error {
    Error::new(Category::Internal, error_code!("keys.primitive_failed"))
}

/// The device-bound key, as read from the keychain or just generated.
///
/// It has no `Debug`, `Display`, `Clone` or serialization, so it cannot be printed, logged or
/// copied by accident (SEC-005), and its bytes are overwritten when it is dropped. Two keys can be
/// compared, so that a keychain item that changed while the store is open is noticed; the
/// comparison is the library's constant-time one.
pub struct DeviceKey(Zeroizing<[u8; DEVICE_KEY_LEN]>);

impl DeviceKey {
    /// The key in `item`, the bytes of a keychain item, which is erased either way; `None` when
    /// the item is not 32 bytes long, so it is not a key this build wrote.
    pub fn from_item(mut item: Zeroizing<Vec<u8>>) -> Option<Self> {
        let mut key = Zeroizing::new([0_u8; DEVICE_KEY_LEN]);
        if item.len() != DEVICE_KEY_LEN {
            item.zeroize();
            return None;
        }
        key.copy_from_slice(&item);
        item.zeroize();
        Some(Self(key))
    }

    /// The bytes, to write to the keychain. Every caller is a place where the key leaves memory.
    pub fn expose(&self) -> &[u8; DEVICE_KEY_LEN] {
        &self.0
    }

    /// Whether `other` holds the same bytes, compared in constant time by `aws-lc-rs`
    /// (`CRYPTO_memcmp`), so that no comparison of key bytes is FireCraft's own code (LOC-018).
    pub fn same_as(&self, other: &Self) -> bool {
        aws_lc_rs::constant_time::verify_slices_are_equal(self.0.as_ref(), other.0.as_ref()).is_ok()
    }

    /// The pseudorandom key of HKDF's extract step (RFC 5869, section 2.2).
    fn extract(&self) -> hkdf::Prk {
        extract_from(self.0.as_ref())
    }

    /// The AES-256-GCM key of `key`, expanded with its label (LOC-019).
    fn aead_key(&self, key: KeyId) -> Result<LessSafeKey, Error> {
        let label = key.label();
        let info = [label.as_bytes()];
        let prk = self.extract();
        let okm = prk
            .expand(&info, &AES_256_GCM)
            .map_err(|_| primitive_failed())?;
        Ok(LessSafeKey::new(UnboundKey::from(okm)))
    }

    /// The HMAC-SHA-256 index key (LOC-019, LOC-063).
    fn index_key(&self) -> Result<hmac::Key, Error> {
        let info = [INDEX_LABEL.as_bytes()];
        let prk = self.extract();
        let okm = prk
            .expand(&info, hmac::HMAC_SHA256)
            .map_err(|_| primitive_failed())?;
        Ok(hmac::Key::from(okm))
    }

    /// Seals `plaintext` under `key` (LOC-010): the ciphertext followed by the 16-byte tag.
    pub fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<Vec<u8>, Error> {
        seal_with(&self.aead_key(key)?, nonce, plaintext, associated_data)
    }

    /// Opens `sealed` under `key` when its tag verifies with `associated_data`; otherwise
    /// [`authentication_failed`], whatever the reason, so that no unauthenticated byte is ever
    /// returned (LOC-011, LOC-015).
    pub fn open(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        sealed: &[u8],
        associated_data: &[u8],
    ) -> Result<SecretBytes, Error> {
        open_with(&self.aead_key(key)?, nonce, sealed, associated_data)
    }

    /// HMAC-SHA-256 under the index key of the framed natural key (LOC-013, LOC-063).
    pub fn keyed_hash(&self, family: KeyFamily, natural_key: &[u8]) -> Result<[u8; 32], Error> {
        hash_with(&self.index_key()?, &keyed_hash_input(family, natural_key))
    }
}

/// HKDF's extract step over `ikm` with no salt (RFC 5869, section 2.2; LOC-019).
fn extract_from(ikm: &[u8]) -> hkdf::Prk {
    hkdf::Salt::new(hkdf::HKDF_SHA256, &NO_SALT).extract(ikm)
}

/// AES-256-GCM under `key`: the ciphertext followed by the 16-byte tag.
fn seal_with(
    key: &LessSafeKey,
    nonce: [u8; NONCE_LEN],
    plaintext: &[u8],
    associated_data: &[u8],
) -> Result<Vec<u8>, Error> {
    let mut sealed = Vec::with_capacity(plaintext.len().saturating_add(TAG_LEN));
    sealed.extend_from_slice(plaintext);
    let sealing = key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::from(associated_data),
        &mut sealed,
    );
    match sealing {
        Ok(()) => Ok(sealed),
        Err(_) => {
            // The buffer may still hold the plaintext.
            sealed.zeroize();
            Err(primitive_failed())
        }
    }
}

/// The plaintext of `sealed` under `key` when its tag verifies with `associated_data`;
/// otherwise [`authentication_failed`], whatever the reason, so that no unauthenticated byte is
/// ever returned (LOC-011, LOC-015).
fn open_with(
    key: &LessSafeKey,
    nonce: [u8; NONCE_LEN],
    sealed: &[u8],
    associated_data: &[u8],
) -> Result<SecretBytes, Error> {
    if sealed.len() < TAG_LEN {
        return Err(authentication_failed());
    }
    let mut buffer = sealed.to_vec();
    let opened = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(associated_data),
            &mut buffer,
        )
        .map(|plaintext| plaintext.len());
    match opened {
        Ok(length) => {
            // The tag sits after the plaintext; it is not secret, but it is not plaintext.
            buffer.truncate(length);
            Ok(SecretBytes::new(buffer))
        }
        Err(_) => {
            buffer.zeroize();
            Err(authentication_failed())
        }
    }
}

/// HMAC-SHA-256 of `message` under `key`.
fn hash_with(key: &hmac::Key, message: &[u8]) -> Result<[u8; 32], Error> {
    hmac::sign(key, message)
        .as_ref()
        .try_into()
        .map_err(|_| primitive_failed())
}

/// The primitives of this module with keys given as bytes, for the known-answer tests of their
/// RFCs and NIST documents only: no build but a test of this crate has them, so no key enters or
/// leaves the adapter as bytes (ARC-023).
#[cfg(test)]
pub mod known_answers {
    use aws_lc_rs::aead::{AES_256_GCM, LessSafeKey, UnboundKey};
    use aws_lc_rs::{hkdf, hmac};
    use firecraft_model::{Error, SecretBytes};

    use super::{DeviceKey, extract_from, hash_with, open_with, seal_with};

    struct Length(usize);

    impl hkdf::KeyType for Length {
        fn len(&self) -> usize {
            self.0
        }
    }

    /// HKDF-SHA-256 with no salt, as every key of the adapter is derived.
    pub fn hkdf_without_salt(ikm: &[u8], info: &[u8], length: usize) -> Vec<u8> {
        let mut out = vec![0_u8; length];
        let parts = [info];
        extract_from(ikm)
            .expand(&parts, Length(length))
            .and_then(|okm| okm.fill(&mut out))
            .unwrap_or_else(|_| panic!("HKDF expands {length} bytes"));
        out
    }

    /// The key the adapter derives from `device` with the label `info`.
    pub fn derived_key(device: &DeviceKey, info: &str) -> Vec<u8> {
        hkdf_without_salt(device.0.as_ref(), info.as_bytes(), 32)
    }

    fn aes(key: &[u8]) -> LessSafeKey {
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).unwrap_or_else(|_| panic!("a key")))
    }

    /// AES-256-GCM sealing as the adapter seals.
    pub fn seal(key: &[u8], nonce: [u8; 12], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
        seal_with(&aes(key), nonce, plaintext, aad).unwrap_or_else(|_| panic!("sealed"))
    }

    /// AES-256-GCM opening as the adapter opens.
    pub fn open(
        key: &[u8],
        nonce: [u8; 12],
        sealed: &[u8],
        aad: &[u8],
    ) -> Result<SecretBytes, Error> {
        open_with(&aes(key), nonce, sealed, aad)
    }

    /// HMAC-SHA-256 as the adapter hashes.
    pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
        hash_with(&hmac::Key::new(hmac::HMAC_SHA256, key), message)
            .unwrap_or_else(|_| panic!("hashed"))
    }
}
