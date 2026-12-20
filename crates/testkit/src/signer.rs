//! A stand-in for the `Signer` port that records what it is asked to do.
//!
//! The sign-in logic builds the bytes of an assertion and hands them to the signer; whether the
//! RSA signature over them is right is the signer adapter's own test. So a test of that logic
//! needs a signer that shows what it was handed and answers with something it can recognise:
//!
//! - `import` keeps no part of the key. It records only that it was called and how long the key
//!   was, and returns a sealed key that names the import by its number (`test-sealed-key/1`).
//! - `sign` records the sealed key and the exact message, and returns
//!   [`SIGNATURE_PREFIX`] followed by the message's length and a checksum of key and message, so
//!   that the same call always gives the same bytes and two different calls do not.
//!
//! Either call can be made to fail once, with an error the test chooses. The signature protects
//! nothing and must never be taken for a real one.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use firecraft_model::{Error, SecretBytes};
use firecraft_ports::{BoxFuture, SealedSigningKey, Signer};

/// How every signature of [`RecordingSigner`] starts.
pub const SIGNATURE_PREFIX: &[u8] = b"test-signature/";

/// How every sealed key of [`RecordingSigner`] starts.
pub const SEALED_KEY_PREFIX: &[u8] = b"test-sealed-key/";

/// One call of [`Signer::sign`], as the signer received it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignCall {
    /// The sealed key it was asked to sign with.
    pub key: Vec<u8>,
    /// The exact bytes it was asked to sign.
    pub message: Vec<u8>,
}

#[derive(Debug, Default)]
struct State {
    imported_lengths: Vec<usize>,
    signed: Vec<SignCall>,
    import_failure: Option<Error>,
    sign_failure: Option<Error>,
}

/// A [`Signer`] that records its calls. Clones share what they record.
#[derive(Clone, Debug, Default)]
pub struct RecordingSigner {
    state: Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    // A test that panicked while holding the lock has already failed.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 64-bit FNV-1a over the parts, each followed by a separator byte. Not cryptographic.
fn checksum(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.iter().chain(&[0xff]) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

impl RecordingSigner {
    /// A signer that has recorded nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The signature this signer gives for `message` signed with `key`: what a test expects to
    /// find at the end of an assertion.
    #[must_use]
    pub fn signature_for(key: &SealedSigningKey, message: &[u8]) -> Vec<u8> {
        let mut signature = SIGNATURE_PREFIX.to_vec();
        signature.extend_from_slice(
            format!(
                "{}/{:016x}",
                message.len(),
                checksum(&[key.as_bytes(), message])
            )
            .as_bytes(),
        );
        signature
    }

    /// Makes the next `import` fail with `error`.
    pub fn fail_next_import(&self, error: Error) {
        lock(&self.state).import_failure = Some(error);
    }

    /// Makes the next `sign` fail with `error`.
    pub fn fail_next_sign(&self, error: Error) {
        lock(&self.state).sign_failure = Some(error);
    }

    /// The length of each key imported so far, in order. The key itself is not kept.
    #[must_use]
    pub fn imported_lengths(&self) -> Vec<usize> {
        lock(&self.state).imported_lengths.clone()
    }

    /// Every call of `sign` so far, in order.
    #[must_use]
    pub fn sign_calls(&self) -> Vec<SignCall> {
        lock(&self.state).signed.clone()
    }
}

impl Signer for RecordingSigner {
    fn import(
        &self,
        private_key_pem: SecretBytes,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>> {
        let result = {
            let mut state = lock(&self.state);
            match state.import_failure.take() {
                Some(error) => Err(error),
                None => {
                    state.imported_lengths.push(private_key_pem.len());
                    let mut sealed = SEALED_KEY_PREFIX.to_vec();
                    sealed.extend_from_slice(state.imported_lengths.len().to_string().as_bytes());
                    Ok(SealedSigningKey::from_bytes(sealed))
                }
            }
        };
        // The key is dropped here, and erased with it, as a real adapter must.
        drop(private_key_pem);
        Box::pin(async move { result })
    }

    fn sign(
        &self,
        key: &SealedSigningKey,
        message: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        let result = {
            let mut state = lock(&self.state);
            match state.sign_failure.take() {
                Some(error) => Err(error),
                None => {
                    state.signed.push(SignCall {
                        key: key.as_bytes().to_vec(),
                        message: message.to_vec(),
                    });
                    Ok(Self::signature_for(key, message))
                }
            }
        };
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use firecraft_model::{Category, Error, SecretBytes, error_code};
    use firecraft_ports::{SealedSigningKey, Signer};

    use super::{RecordingSigner, SEALED_KEY_PREFIX, SIGNATURE_PREFIX, SignCall};

    /// The signer's futures are ready at once; a pending one is a broken fake.
    fn ready<T>(future: impl Future<Output = T>) -> T {
        match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("the recording signer never waits"),
        }
    }

    #[test]
    fn records_what_it_signs_and_answers_recognisably() {
        crate::covers!("QA-060");
        let signer = RecordingSigner::new();
        let key = ready(signer.import(SecretBytes::new(b"pem text".to_vec()))).unwrap();
        assert!(key.as_bytes().starts_with(SEALED_KEY_PREFIX));
        assert_eq!(signer.imported_lengths(), [8]);
        let one = ready(signer.sign(&key, b"message")).unwrap();
        assert!(one.starts_with(SIGNATURE_PREFIX));
        assert_eq!(one, RecordingSigner::signature_for(&key, b"message"));
        assert_eq!(one, ready(signer.sign(&key, b"message")).unwrap());
        assert_ne!(one, ready(signer.sign(&key, b"other")).unwrap());
        assert_eq!(
            signer.sign_calls().first(),
            Some(&SignCall {
                key: key.as_bytes().to_vec(),
                message: b"message".to_vec(),
            })
        );
        assert_eq!(signer.sign_calls().len(), 3);
        let other = SealedSigningKey::from_bytes(b"another".to_vec());
        assert_ne!(one, ready(signer.sign(&other, b"message")).unwrap());
    }

    #[test]
    fn fails_once_when_told() {
        crate::covers!("QA-060");
        let signer = RecordingSigner::new();
        let error = Error::new(Category::InvalidInput, error_code!("test.refused"));
        signer.fail_next_import(error.clone());
        assert_eq!(
            ready(signer.import(SecretBytes::new(b"x".to_vec()))),
            Err(error.clone())
        );
        assert!(signer.imported_lengths().is_empty());
        let key = ready(signer.import(SecretBytes::new(b"x".to_vec()))).unwrap();
        signer.fail_next_sign(error.clone());
        assert_eq!(ready(signer.sign(&key, b"m")), Err(error));
        assert!(signer.sign_calls().is_empty());
        assert!(ready(signer.sign(&key, b"m")).is_ok());
    }
}
