//! RS256 (RSASSA-PKCS1-v1_5 with SHA-256) verification with the crypto provider of the TLS stack
//! the workspace already uses, so that the kit needs no RSA library of its own. The token
//! endpoint's stand-in checks assertions with it, and the browser key prototype of LOC-059 checks
//! with it, outside the browser, the JWT a browser signed: one verifier for both.

/// Whether `signature` is an RS256 signature of `message` under `public_key`, the RSA public key
/// in its PKCS #1 DER form (`RSAPublicKey`).
#[must_use]
pub fn verify(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    provider
        .signature_verification_algorithms
        .all
        .iter()
        .find(|algorithm| {
            algorithm.signature_alg_id() == rustls::pki_types::alg_id::RSA_PKCS1_SHA256
        })
        .is_some_and(|algorithm| {
            algorithm
                .verify_signature(public_key, message, signature)
                .is_ok()
        })
}
