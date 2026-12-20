//! The desktop `Signer`: RS256 with `aws-lc-rs` (ADR-0014, KC-324, CON-012).

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeyPair;
use aws_lc_rs::signature::RSA_PKCS1_SHA256;
use firecraft_model::{Category, Error, ErrorCode, SecretBytes, error_code};
use firecraft_ports::{BoxFuture, SealedSigningKey, Signer};
use rustls_pki_types::PrivatePkcs8KeyDer;
use rustls_pki_types::pem::PemObject as _;
use zeroize::Zeroizing;

/// The code of a private key the signer does not accept: not a PEM "PRIVATE KEY" block, not a
/// PKCS #8 RSA key, or an RSA key outside 2048 to 8192 bits (CON-010, KC-324).
pub const KEY_NOT_ACCEPTED: ErrorCode = error_code!("signer.key_not_accepted");

/// The code of a sealed key this signer did not produce.
pub const UNKNOWN_SEALED_KEY: ErrorCode = error_code!("signer.unknown_sealed_key");

/// The code of a signature the library could not make.
pub const SIGNING_FAILED: ErrorCode = error_code!("signer.signing_failed");

/// The smallest and largest RSA modulus accepted, in bits (CON-010, KC-324).
pub const MIN_RSA_BITS: usize = 2048;
/// See [`MIN_RSA_BITS`].
pub const MAX_RSA_BITS: usize = 8192;

/// The first byte of every sealed key of this signer: the form of what follows. Version 1 is the
/// key's PKCS #8 DER.
const SEALED_V1: u8 = 1;

fn key_not_accepted() -> Error {
    Error::new(Category::InvalidInput, KEY_NOT_ACCEPTED)
}

/// Whether a modulus of `bits` is in the accepted range.
const fn accepted_size(bits: usize) -> bool {
    bits >= MIN_RSA_BITS && bits <= MAX_RSA_BITS
}

/// The key pair of PKCS #8 `der`, when it is an RSA key of an accepted size.
fn key_pair(der: &[u8]) -> Result<KeyPair, Error> {
    let pair = KeyPair::from_pkcs8(der).map_err(|_| key_not_accepted())?;
    if accepted_size(pair.public_modulus_len().saturating_mul(8)) {
        Ok(pair)
    } else {
        Err(key_not_accepted())
    }
}

/// Signs RS256 (RSASSA-PKCS1-v1_5 with SHA-256) and nothing else, with the private key of a
/// service account key file.
///
/// [`Signer::import`] reads the PEM text through `rustls-pki-types` (KC-326), checks that it is a
/// PKCS #8 RSA key of 2048 to 8192 bits, and returns as its sealed form a version byte followed by
/// the key's PKCS #8 DER. That form is the key material itself: it is protected at rest because
/// the store seals it in a record of the `credentials` family (ADR-0005), not by this adapter,
/// which keeps no store of its own. [`Signer::sign`] opens the sealed form for each signature and
/// drops the parsed key afterwards (CON-012); the signer holds nothing between calls. No error
/// carries any byte of the key.
#[derive(Clone, Copy, Debug, Default)]
pub struct DesktopSigner;

impl DesktopSigner {
    /// The signer.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    fn import_now(private_key_pem: &SecretBytes) -> Result<SealedSigningKey, Error> {
        let der = Zeroizing::new(
            PrivatePkcs8KeyDer::from_pem_slice(private_key_pem.expose())
                .map_err(|_| key_not_accepted())?,
        );
        // Parsed once to refuse a key that could never sign, then dropped.
        key_pair(der.secret_pkcs8_der())?;
        let mut sealed = Vec::with_capacity(der.secret_pkcs8_der().len().saturating_add(1));
        sealed.push(SEALED_V1);
        sealed.extend_from_slice(der.secret_pkcs8_der());
        Ok(SealedSigningKey::from_bytes(sealed))
    }

    fn sign_now(key: &SealedSigningKey, message: &[u8]) -> Result<Vec<u8>, Error> {
        let der = match key.as_bytes().split_first() {
            Some((&SEALED_V1, der)) => der,
            _ => return Err(Error::new(Category::InvalidInput, UNKNOWN_SEALED_KEY)),
        };
        let pair = key_pair(der)?;
        let mut signature = vec![0_u8; pair.public_modulus_len()];
        pair.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            message,
            &mut signature,
        )
        .map_err(|_| Error::new(Category::Internal, SIGNING_FAILED))?;
        Ok(signature)
    }
}

impl Signer for DesktopSigner {
    fn import(
        &self,
        private_key_pem: SecretBytes,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>> {
        let result = Self::import_now(&private_key_pem);
        drop(private_key_pem);
        Box::pin(async move { result })
    }

    fn sign(
        &self,
        key: &SealedSigningKey,
        message: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        let result = Self::sign_now(key, message);
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests;
