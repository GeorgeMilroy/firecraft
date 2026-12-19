//! Stand-ins for `KeyProtector` and `Signer` that keep their contracts but protect nothing.

use firecraft_model::{Category, Error, SecretBytes, error_code};

use super::{Faults, fnv1a};
use crate::keys::{KeyFamily, KeyProtector, SealedSigningKey, Signer};
use crate::maybe_send::BoxFuture;

const SEAL_MAGIC: &[u8; 8] = b"FAKESEAL";
const SIGNER_MAGIC: &[u8; 8] = b"FAKESIGN";
/// The fake "encryption": a fixed XOR, so that sealed bytes differ from the plaintext.
const MASK: u8 = 0xa5;

fn open_failed() -> Error {
    Error::new(
        Category::Internal,
        error_code!("fake.key_protector.open_failed"),
    )
}

/// A [`KeyProtector`] that binds family and associated data like the real one, so that tests of
/// the store see the same failures, but whose "encryption" anyone can reverse.
#[derive(Clone, Debug, Default)]
pub struct FakeKeyProtector {
    faults: Faults,
}

impl FakeKeyProtector {
    /// The operation name of `seal`, for [`Faults::fail_next`].
    pub const SEAL: &'static str = "seal";
    /// The operation name of `open`.
    pub const OPEN: &'static str = "open";
    /// The operation name of `keyed_hash`.
    pub const KEYED_HASH: &'static str = "keyed_hash";

    /// A protector with no queued failures.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    fn header(family: KeyFamily, associated_data: &[u8]) -> Vec<u8> {
        let mut header = SEAL_MAGIC.to_vec();
        header.extend_from_slice(&fnv1a(&[family.name().as_bytes()]).to_le_bytes());
        header.extend_from_slice(&fnv1a(&[associated_data]).to_le_bytes());
        header
    }
}

impl KeyProtector for FakeKeyProtector {
    fn seal(
        &self,
        family: KeyFamily,
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        let result = match self.faults.take(Self::SEAL) {
            Some(error) => Err(error),
            None => {
                let mut sealed = Self::header(family, associated_data);
                sealed.extend(plaintext.iter().map(|byte| byte ^ MASK));
                Ok(sealed)
            }
        };
        Box::pin(async move { result })
    }

    fn open(
        &self,
        family: KeyFamily,
        sealed: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>> {
        let result = match self.faults.take(Self::OPEN) {
            Some(error) => Err(error),
            None => sealed
                .strip_prefix(Self::header(family, associated_data).as_slice())
                .map(|body| SecretBytes::new(body.iter().map(|byte| byte ^ MASK).collect()))
                .ok_or_else(open_failed),
        };
        Box::pin(async move { result })
    }

    fn keyed_hash(&self, family: KeyFamily, data: &[u8]) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        let result = match self.faults.take(Self::KEYED_HASH) {
            Some(error) => Err(error),
            None => {
                let mut hash = [0_u8; 32];
                for (round, chunk) in (0_u8..).zip(hash.chunks_mut(8)) {
                    let part = fnv1a(&[&[round], family.name().as_bytes(), data]).to_le_bytes();
                    for (byte, source) in chunk.iter_mut().zip(part) {
                        *byte = source;
                    }
                }
                Ok(hash)
            }
        };
        Box::pin(async move { result })
    }
}

/// A [`Signer`] whose "signature" is a checksum of the key and the message. Deterministic, and
/// useless as a signature.
#[derive(Clone, Debug, Default)]
pub struct FakeSigner {
    faults: Faults,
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
            None => Ok(fnv1a(&[key.as_bytes(), message]).to_le_bytes().to_vec()),
        };
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::{FakeKeyProtector, FakeSigner};
    use crate::fakes::block_on;
    use crate::keys::{KeyFamily, KeyProtector, SealedSigningKey, Signer};
    use firecraft_model::{Category, Error, SecretBytes, error_code};
    use firecraft_testkit::covers;

    const A: KeyFamily = KeyFamily::new("credentials");
    const B: KeyFamily = KeyFamily::new("settings");

    #[test]
    fn sealing_binds_family_and_associated_data() {
        covers!("ARC-020", "ARC-023");
        let keys = FakeKeyProtector::new();
        let sealed = block_on(keys.seal(A, b"secret", b"row-1"))
            .unwrap()
            .unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"secret"));
        let opened = block_on(keys.open(A, &sealed, b"row-1")).unwrap().unwrap();
        assert_eq!(opened.expose(), b"secret");
        assert!(block_on(keys.open(B, &sealed, b"row-1")).unwrap().is_err());
        assert!(block_on(keys.open(A, &sealed, b"row-2")).unwrap().is_err());
        assert!(
            block_on(keys.open(A, b"garbage", b"row-1"))
                .unwrap()
                .is_err()
        );
        let h1 = block_on(keys.keyed_hash(A, b"x")).unwrap().unwrap();
        assert_eq!(h1, block_on(keys.keyed_hash(A, b"x")).unwrap().unwrap());
        assert_ne!(h1, block_on(keys.keyed_hash(B, b"x")).unwrap().unwrap());
        let error = Error::new(Category::Internal, error_code!("test.locked"));
        keys.faults()
            .fail_next(FakeKeyProtector::SEAL, error.clone());
        assert_eq!(block_on(keys.seal(A, b"", b"")).unwrap(), Err(error));
    }

    #[test]
    fn signer_is_deterministic_and_checks_its_keys() {
        covers!("ARC-020", "ARC-023");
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
}
