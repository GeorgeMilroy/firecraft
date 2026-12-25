//! The vault's tests that need no keychain: the primitives against the known answers of their
//! specifications, the byte-exact vector of LOC-065, and every key state of LOC-016 and LOC-062
//! driven through a fake keychain. The real keychain is touched only by `tests/keychain.rs`.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::string_slice,
    reason = "test code: small counts, and slices of hexadecimal ASCII"
)]

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use firecraft_model::{Category, Error, ErrorCode};
use firecraft_ports::fakes::FakeRandom;
use firecraft_ports::keys::{AUTHENTICATION_FAILED, NO_SUCH_KEY};
use firecraft_ports::{DeviceKeyState, KeyFamily, KeyId, KeyProtector, KeyUnavailable};
use firecraft_testkit::covers;
use zeroize::Zeroizing;

use super::crypto::{DeviceKey, known_answers};
use super::keychain::{Fault, Keychain, Turn, fault_of};
use super::{DesktopKeyProtector, KEY_ALREADY_EXISTS, KEYCHAIN_UNAVAILABLE};

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "{text}");
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn wait<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

fn code(error: &Error) -> ErrorCode {
    error.code()
}

fn cause_of(error: &Error) -> String {
    format!("{:?}", error.fact("cause"))
}

// The primitives against their specifications' own vectors.

#[test]
fn hkdf_without_salt_matches_rfc_5869() {
    // RFC 5869, appendix A.3 (test case 3): SHA-256, zero-length salt and info. A salt that is
    // not provided is HashLen zero bytes (section 2.2), which is the salt of LOC-019.
    covers!("LOC-019", "LOC-018");
    let okm = known_answers::hkdf_without_salt(&[0x0b; 22], b"", 42);
    assert_eq!(
        to_hex(&okm),
        "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8"
    );
}

#[test]
fn hmac_sha256_matches_rfc_4231() {
    // RFC 4231, section 4.2 (test case 1) and section 4.3 (test case 2), HMAC-SHA-256.
    covers!("LOC-013", "LOC-018");
    assert_eq!(
        to_hex(&known_answers::hmac_sha256(&[0x0b; 20], b"Hi There")),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(
        to_hex(&known_answers::hmac_sha256(
            b"Jefe",
            b"what do ya want for nothing?"
        )),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
}

#[test]
fn aes_256_gcm_matches_the_gcm_specification() {
    // McGrew and Viega, "The Galois/Counter Mode of Operation (GCM)", the specification
    // submitted to NIST, appendix B: test cases 13, 14 and 16 (AES-256, 96-bit IV).
    covers!("LOC-010", "LOC-060", "LOC-018");
    let zero = [0_u8; 32];
    assert_eq!(
        to_hex(&known_answers::seal(&zero, [0; 12], b"", b"")),
        "530f8afbc74536b9a963b4f1c4cb738b"
    );
    assert_eq!(
        to_hex(&known_answers::seal(&zero, [0; 12], &[0; 16], b"")),
        "cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919"
    );
    let key = hex("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308");
    let plaintext = hex(
        "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72\
         1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39",
    );
    let aad = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
    let nonce: [u8; 12] = hex("cafebabefacedbaddecaf888").try_into().unwrap();
    let sealed = known_answers::seal(&key, nonce, &plaintext, &aad);
    assert_eq!(
        to_hex(&sealed),
        "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa\
         8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662\
         76fc6ece0f4e1768cddf8853bb2d551b"
    );
    let opened = known_answers::open(&key, nonce, &sealed, &aad).unwrap();
    assert_eq!(opened.expose(), plaintext.as_slice());
    // A changed byte of the ciphertext, the tag or the associated data fails authentication.
    for index in [0, sealed.len() - 1] {
        let mut altered = sealed.clone();
        altered[index] ^= 1;
        assert_eq!(
            code(&known_answers::open(&key, nonce, &altered, &aad).unwrap_err()),
            AUTHENTICATION_FAILED
        );
    }
    assert_eq!(
        code(&known_answers::open(&key, nonce, &sealed, b"other").unwrap_err()),
        AUTHENTICATION_FAILED
    );
    assert_eq!(
        code(&known_answers::open(&key, nonce, &sealed[..15], &aad).unwrap_err()),
        AUTHENTICATION_FAILED
    );
}

// The byte-exact vector of LOC-065, in the store crate, reproduced from the device-bound key.

const VECTOR: &str = include_str!("../../../store/tests/vectors/layout-v1.json");

fn vector_text(vector: &serde_json::Value, path: &str) -> String {
    vector
        .pointer(path)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("{path} is text in the vector"))
        .to_owned()
}

#[test]
fn the_adapter_reproduces_every_value_of_the_vector_from_the_device_key() {
    // Every adapter output of the vector: the three derived keys (HKDF-SHA-256), the keyed hash
    // (HMAC-SHA-256) and the store key built from it, and the two sealed records (AES-256-GCM)
    // with their envelopes. The values were checked once by a second route: HKDF and HMAC from
    // another language's standard library and AES-256-GCM written out from FIPS 197 and SP
    // 800-38D, outside the repository.
    covers!(
        "LOC-065", "LOC-019", "LOC-010", "LOC-013", "LOC-063", "ARC-023"
    );
    let vector: serde_json::Value = serde_json::from_str(VECTOR).unwrap();
    let text = |path: &str| vector_text(&vector, path);
    let item = Zeroizing::new(hex(&text("/inputs/device_key")));
    let device = DeviceKey::from_item(item).unwrap();
    for (info, derived) in [
        ("/layout/family_key_info", "/adapter/family_key"),
        ("/layout/index_key_info", "/adapter/index_key"),
        ("/layout/meta_key_info", "/adapter/meta_key"),
    ] {
        assert_eq!(
            to_hex(&known_answers::derived_key(&device, &text(info))),
            text(derived),
            "{derived}"
        );
    }
    // The labels the adapter derives with are the port's (LOC-019).
    assert_eq!(
        KeyId::Family {
            family: KeyFamily::new("connections"),
            generation: 1
        }
        .label(),
        text("/layout/family_key_info")
    );

    let family = KeyFamily::new("connections");
    assert_eq!(text("/inputs/family"), family.name());
    let natural_key = text("/inputs/natural_key");
    let hash = device.keyed_hash(family, natural_key.as_bytes()).unwrap();
    assert_eq!(to_hex(&hash), text("/adapter/index_hash"));
    assert_eq!(
        format!(
            "{}{}",
            text("/layout/record_store_key_prefix"),
            to_hex(&hash)
        ),
        text("/adapter/record_store_key")
    );

    let record_nonce: [u8; 12] = hex(&text("/inputs/record_nonce")).try_into().unwrap();
    let record_ad = hex(&text("/adapter/record_associated_data"));
    let plaintext = text("/inputs/record_plaintext");
    let family_key = KeyId::Family {
        family,
        generation: 1,
    };
    let sealed = device
        .seal(family_key, record_nonce, plaintext.as_bytes(), &record_ad)
        .unwrap();
    assert_eq!(to_hex(&sealed), text("/adapter/record_sealed"));
    assert_eq!(
        format!("01{}{}", text("/inputs/record_nonce"), to_hex(&sealed)),
        text("/adapter/record_bytes")
    );
    let opened = device
        .open(family_key, record_nonce, &sealed, &record_ad)
        .unwrap();
    assert_eq!(opened.expose(), plaintext.as_bytes());

    let meta = KeyId::Meta { generation: 1 };
    let pointer_nonce: [u8; 12] = hex(&text("/inputs/pointer_nonce")).try_into().unwrap();
    let pointer = device
        .seal(
            meta,
            pointer_nonce,
            &hex(&text("/layout/pointer_plaintext")),
            &hex(&text("/layout/pointer_associated_data")),
        )
        .unwrap();
    assert_eq!(to_hex(&pointer), text("/adapter/pointer_sealed"));
    assert_eq!(
        format!("01{}{}", text("/inputs/pointer_nonce"), to_hex(&pointer)),
        text("/adapter/pointer_bytes")
    );
}

#[test]
fn keys_of_other_labels_and_other_devices_do_not_open_a_record() {
    // Each family generation and meta generation has a key of its own (LOC-019), and a store
    // copied to another device yields only ciphertext (LOC-010).
    covers!("LOC-019", "LOC-010", "LOC-011");
    let device = DeviceKey::from_item(Zeroizing::new(vec![7; 32])).unwrap();
    let other = DeviceKey::from_item(Zeroizing::new(vec![8; 32])).unwrap();
    let family = KeyFamily::new("credentials");
    let g1 = KeyId::Family {
        family,
        generation: 1,
    };
    let sealed = device.seal(g1, [1; 12], b"secret", b"place").unwrap();
    assert_eq!(sealed.len(), 6 + 16);
    for (keys, key) in [
        (
            &device,
            KeyId::Family {
                family,
                generation: 2,
            },
        ),
        (
            &device,
            KeyId::Family {
                family: KeyFamily::new("settings"),
                generation: 1,
            },
        ),
        (&device, KeyId::Meta { generation: 1 }),
        (&other, g1),
    ] {
        assert_eq!(
            code(&keys.open(key, [1; 12], &sealed, b"place").unwrap_err()),
            AUTHENTICATION_FAILED
        );
    }
    assert_ne!(
        device.keyed_hash(family, b"x").unwrap(),
        other.keyed_hash(family, b"x").unwrap()
    );
    assert_ne!(
        device.keyed_hash(family, b"x").unwrap(),
        device.keyed_hash(KeyFamily::new("settings"), b"x").unwrap()
    );
    // An item of another length is not a key.
    assert!(DeviceKey::from_item(Zeroizing::new(vec![7; 31])).is_none());
    assert!(DeviceKey::from_item(Zeroizing::new(vec![7; 33])).is_none());
    assert!(device.same_as(&DeviceKey::from_item(Zeroizing::new(vec![7; 32])).unwrap()));
    assert!(!device.same_as(&other));
}

/// Two device keys are the same only when every byte is: a key that differs in its first byte
/// or in its last is another key, and an item of another length is no key at all. The
/// comparison is the library's constant-time one (LOC-018).
#[test]
fn device_keys_are_the_same_only_when_every_byte_is() {
    covers!("LOC-018");
    let key = |bytes: Vec<u8>| DeviceKey::from_item(Zeroizing::new(bytes));
    let base: Vec<u8> = (0_u8..32).collect();
    let device = key(base.clone()).unwrap();
    assert!(device.same_as(&key(base.clone()).unwrap()));
    for at in [0, 31] {
        let mut changed = base.clone();
        changed[at] ^= 0x01;
        assert!(!device.same_as(&key(changed).unwrap()), "byte {at}");
    }
    let mut longer = base.clone();
    longer.push(0);
    assert!(key(longer).is_none());
    assert!(key(base[..31].to_vec()).is_none());
}

// The keychain library's answers, as the adapter reads them.

#[test]
fn the_library_answers_are_read_as_absent_denied_or_failed() {
    // `keyring-core` 1.1.0 names a missing item `NoEntry` and storage the platform refuses
    // `NoStorageAccess`; everything else, a refused prompt and a locked keychain on macOS among
    // them, is a failure it does not describe further (read from the crate's and the store
    // crates' sources). If a later version told "locked" apart, this test is where it shows.
    covers!("LOC-016");
    let boxed = || -> keyring_core::error::PlatformError {
        Box::new(std::io::Error::other("a system error"))
    };
    assert_eq!(fault_of(&keyring_core::Error::NoEntry), Fault::Absent);
    assert_eq!(
        fault_of(&keyring_core::Error::NoStorageAccess(boxed())),
        Fault::Unavailable(KeyUnavailable::Denied)
    );
    for error in [
        keyring_core::Error::PlatformFailure(boxed()),
        keyring_core::Error::BadEncoding(vec![1, 2, 3]),
        keyring_core::Error::TooLong(String::from("secret"), 2_560),
        keyring_core::Error::NoDefaultStore,
    ] {
        assert_eq!(fault_of(&error), Fault::Unavailable(KeyUnavailable::Failed));
    }
}

// The key states of LOC-016 and LOC-062, through a fake keychain.

/// Holds the reads and deletes of a fake keychain until released.
#[derive(Default)]
struct Hold {
    released: Mutex<bool>,
    wake: Condvar,
}

impl Hold {
    fn wait(&self) {
        let mut released = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        while !*released {
            released = self
                .wake
                .wait(released)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.wake.notify_all();
    }
}

#[derive(Default)]
struct Item {
    bytes: Option<Vec<u8>>,
    read_fault: Option<Fault>,
    write_fault: Option<Fault>,
    hold: Option<Arc<Hold>>,
    /// Holds the next write only, once it has begun.
    write_hold: Option<Arc<Hold>>,
    writing: bool,
    /// Holds the next delete only, once it has begun.
    delete_hold: Option<Arc<Hold>>,
    delete_fault: Option<Fault>,
    reads: usize,
    writes: usize,
    deletes: usize,
}

/// A keychain with one item in memory, whose answers a test sets.
#[derive(Clone, Default)]
struct FakeKeychain(Arc<Mutex<Item>>, Arc<Turn>);

impl FakeKeychain {
    fn with_item(bytes: &[u8]) -> Self {
        let keychain = Self::default();
        keychain.item().bytes = Some(bytes.to_vec());
        keychain
    }

    fn item(&self) -> std::sync::MutexGuard<'_, Item> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until whatever changes the item has ended.
    fn settles(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.turn().is_changing() {
            assert!(Instant::now() < deadline, "the change never ended");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn hold_calls(&self) -> Arc<Hold> {
        let hold = Arc::new(Hold::default());
        self.item().hold = Some(Arc::clone(&hold));
        hold
    }
}

impl Keychain for FakeKeychain {
    fn turn(&self) -> &Turn {
        &self.1
    }

    fn read(&self) -> Result<Zeroizing<Vec<u8>>, Fault> {
        let hold = self.item().hold.clone();
        if let Some(hold) = hold {
            hold.wait();
        }
        let mut item = self.item();
        item.reads += 1;
        if let Some(fault) = item.read_fault {
            return Err(fault);
        }
        item.bytes.clone().map(Zeroizing::new).ok_or(Fault::Absent)
    }

    fn write(&self, secret: &[u8]) -> Result<(), Fault> {
        let hold = self.item().write_hold.take();
        if let Some(hold) = hold {
            self.item().writing = true;
            hold.wait();
        }
        let mut item = self.item();
        if let Some(fault) = item.write_fault {
            return Err(fault);
        }
        item.writes += 1;
        item.bytes = Some(secret.to_vec());
        Ok(())
    }

    fn delete(&self) -> Result<(), Fault> {
        let held = self.item().delete_hold.take();
        let hold = held.or_else(|| self.item().hold.clone());
        if let Some(hold) = hold {
            hold.wait();
        }
        let mut item = self.item();
        if let Some(fault) = item.read_fault.or(item.delete_fault) {
            return Err(fault);
        }
        item.deletes += 1;
        item.bytes.take().map(|_| ()).ok_or(Fault::Absent)
    }
}

fn protector(keychain: &FakeKeychain) -> DesktopKeyProtector<FakeKeychain> {
    DesktopKeyProtector::new(keychain.clone(), Arc::new(FakeRandom::with_seed(1)))
}

const FAMILY: KeyFamily = KeyFamily::new("connections");
const G1: KeyId = KeyId::Family {
    family: FAMILY,
    generation: 1,
};

#[test]
fn an_absent_item_is_reported_absent_and_nothing_is_created_by_reading() {
    covers!("LOC-062", "LOC-016", "SEC-002");
    let keychain = FakeKeychain::default();
    let keys = protector(&keychain);
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
    // Using a key reads the item again and finds none: the port's "no such key", and still no
    // item (LOC-062: only `create` writes one).
    for error in [
        wait(keys.seal(G1, [0; 12], b"x", b"")).unwrap_err(),
        wait(keys.open(G1, [0; 12], &[0; 17], b"")).unwrap_err(),
        wait(keys.keyed_hash(FAMILY, b"x")).unwrap_err(),
    ] {
        assert_eq!(code(&error), NO_SUCH_KEY);
        assert_eq!(error.category(), Category::NotFound);
    }
    assert_eq!(keychain.item().writes, 0);
    assert!(keychain.item().bytes.is_none());
    // Preparing, forgetting and retaining do nothing on desktop, where every key is derived.
    wait(keys.prepare(G1)).unwrap();
    wait(keys.forget(G1, None)).unwrap();
    wait(keys.retain(Some(FAMILY), Vec::new(), None)).unwrap();
    assert_eq!(keychain.item().writes, 0);
}

#[test]
fn a_keychain_that_cannot_be_used_is_a_state_with_its_cause() {
    covers!("LOC-016", "LOC-062");
    for cause in [
        KeyUnavailable::Denied,
        KeyUnavailable::Locked,
        KeyUnavailable::Failed,
    ] {
        let keychain = FakeKeychain::with_item(&[3; 32]);
        keychain.item().read_fault = Some(Fault::Unavailable(cause));
        let keys = protector(&keychain);
        assert_eq!(
            wait(keys.state()).unwrap(),
            DeviceKeyState::Unavailable(cause)
        );
        let error = wait(keys.keyed_hash(FAMILY, b"x")).unwrap_err();
        assert_eq!(code(&error), KEYCHAIN_UNAVAILABLE);
        assert!(cause_named(&error, cause), "{error:?}");
        // Nothing is created over an item the keychain would not show (LOC-062).
        let error = wait(keys.create()).unwrap_err();
        assert_eq!(code(&error), KEYCHAIN_UNAVAILABLE);
        assert_eq!(keychain.item().writes, 0);
        assert_eq!(keychain.item().bytes.as_deref(), Some(&[3_u8; 32][..]));
    }
}

fn cause_named(error: &Error, cause: KeyUnavailable) -> bool {
    let name = match cause {
        KeyUnavailable::Denied => "denied",
        KeyUnavailable::Locked => "locked",
        KeyUnavailable::Failed => "failed",
        KeyUnavailable::TimedOut => "timed_out",
    };
    cause_of(error).contains(name)
}

#[test]
fn an_item_of_the_wrong_length_is_never_used_and_never_replaced() {
    covers!("LOC-016", "LOC-062");
    for length in [0, 16, 31, 33, 64] {
        let keychain = FakeKeychain::with_item(&vec![5; length]);
        let keys = protector(&keychain);
        assert_eq!(
            wait(keys.state()).unwrap(),
            DeviceKeyState::Unavailable(KeyUnavailable::Failed),
            "{length} bytes"
        );
        assert_eq!(
            code(&wait(keys.seal(G1, [0; 12], b"x", b"")).unwrap_err()),
            KEYCHAIN_UNAVAILABLE
        );
        assert_eq!(code(&wait(keys.create()).unwrap_err()), KEY_ALREADY_EXISTS);
        assert_eq!(keychain.item().writes, 0);
    }
}

#[test]
fn the_key_is_read_once_and_a_changed_item_is_reported_not_taken_up() {
    covers!("LOC-016", "LOC-062", "ARC-023");
    let keychain = FakeKeychain::with_item(&[1; 32]);
    let keys = protector(&keychain);
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
    let sealed = wait(keys.seal(G1, [9; 12], b"record", b"place")).unwrap();
    let reads = keychain.item().reads;
    // Sealing, opening and hashing use the key held since the state was read.
    wait(keys.keyed_hash(FAMILY, b"x")).unwrap();
    assert_eq!(keychain.item().reads, reads);
    // Another program changes the item: the state says so, and the key held stays the one the
    // records of this process are sealed under.
    keychain.item().bytes = Some(vec![2; 32]);
    assert_eq!(
        wait(keys.state()).unwrap(),
        DeviceKeyState::Unavailable(KeyUnavailable::Failed)
    );
    let opened = wait(keys.open(G1, [9; 12], &sealed, b"place")).unwrap();
    assert_eq!(opened.expose(), b"record");
    // The item back as it was: ready again.
    keychain.item().bytes = Some(vec![1; 32]);
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
    // A new protector, as at the next start, reads the item and opens what the first sealed.
    let again = protector(&keychain);
    assert_eq!(
        wait(again.open(G1, [9; 12], &sealed, b"place"))
            .unwrap()
            .expose(),
        b"record"
    );
    // Tampering, another place or another key fails authentication, never with plaintext.
    let mut altered = sealed.clone();
    altered[0] ^= 1;
    for (bytes, place) in [(&altered, &b"place"[..]), (&sealed, &b"other"[..])] {
        assert_eq!(
            code(&wait(keys.open(G1, [9; 12], bytes, place)).unwrap_err()),
            AUTHENTICATION_FAILED
        );
    }
}

#[test]
fn create_writes_a_random_key_reads_it_back_and_never_overwrites() {
    covers!("LOC-062", "SEC-002", "LOC-010");
    let keychain = FakeKeychain::default();
    let keys = protector(&keychain);
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
    wait(keys.create()).unwrap();
    let written = keychain.item().bytes.clone().unwrap();
    assert_eq!(written.len(), 32);
    assert_ne!(written, vec![0; 32]);
    assert_eq!(keychain.item().writes, 1);
    // The state's read, then `create`'s own: the read before the write and the read back
    // after it, both before `create` completed.
    assert_eq!(keychain.item().reads, 3);
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
    let hash = wait(keys.keyed_hash(FAMILY, b"x")).unwrap();
    // A second `create` finds the item and writes nothing.
    let error = wait(keys.create()).unwrap_err();
    assert_eq!(code(&error), KEY_ALREADY_EXISTS);
    assert_eq!(error.category(), Category::Conflict);
    assert_eq!(keychain.item().writes, 1);
    assert_eq!(keychain.item().bytes.as_deref(), Some(written.as_slice()));
    // The next start uses the key written.
    assert_eq!(
        wait(protector(&keychain).keyed_hash(FAMILY, b"x")).unwrap(),
        hash
    );
    // Two devices draw different keys.
    let elsewhere = FakeKeychain::default();
    let other = DesktopKeyProtector::new(elsewhere.clone(), Arc::new(FakeRandom::with_seed(2)));
    wait(other.create()).unwrap();
    assert_ne!(elsewhere.item().bytes, Some(written));
}

#[test]
fn a_refused_write_and_a_failed_random_source_create_nothing() {
    covers!("LOC-062");
    let keychain = FakeKeychain::default();
    keychain.item().write_fault = Some(Fault::Unavailable(KeyUnavailable::Denied));
    let keys = protector(&keychain);
    let error = wait(keys.create()).unwrap_err();
    assert_eq!(code(&error), KEYCHAIN_UNAVAILABLE);
    assert!(cause_named(&error, KeyUnavailable::Denied));
    assert!(keychain.item().bytes.is_none());
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);

    let keychain = FakeKeychain::default();
    let random = FakeRandom::with_seed(1);
    random.faults().fail_next(
        FakeRandom::FILL,
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("test.no_randomness"),
        ),
    );
    let keys = DesktopKeyProtector::new(keychain.clone(), Arc::new(random));
    assert_eq!(
        wait(keys.create()).unwrap_err().code().as_str(),
        "test.no_randomness"
    );
    assert_eq!(keychain.item().reads, 0);
    assert!(keychain.item().bytes.is_none());
}

#[test]
fn a_keychain_that_hangs_ends_the_call_after_the_limit_and_writes_nothing_afterwards() {
    // SEC-122 gives 30 seconds; the test gives 50 milliseconds, the same code path.
    covers!("SEC-122", "LOC-062", "LOC-016");
    let keychain = FakeKeychain::default();
    let hold = keychain.hold_calls();
    let keys = protector(&keychain).with_time_limit(Duration::from_millis(50));
    let started = Instant::now();
    // Reading the state is a state at the limit, like any other keychain that cannot be used
    // now, so that the store reports it as LOC-016 says rather than pass an error on.
    assert_eq!(
        wait(keys.state()).unwrap(),
        DeviceKeyState::Unavailable(KeyUnavailable::TimedOut)
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    // `create` while the keychain hangs: it ends with an error at the limit, as `erase` does.
    let error = wait(keys.create()).unwrap_err();
    assert_eq!(code(&error), KEYCHAIN_UNAVAILABLE);
    assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");
    // The keychain answers late: "no item". The abandoned `create` must not write one now.
    hold.release();
    let deadline = Instant::now() + Duration::from_secs(10);
    while keychain.item().reads < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(keychain.item().reads, 2, "both late reads came back");
    // Give the abandoned call time to reach its write, had it been allowed one.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(keychain.item().writes, 0);
    assert!(keychain.item().bytes.is_none());
    // Once the keychain answers in time again, the state is read as usual.
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
}

/// Polls `call` once, waits until its write of the item has begun, and drops it.
fn dropped_as_it_writes(
    call: firecraft_ports::BoxFuture<'_, Result<(), Error>>,
    of: &FakeKeychain,
) {
    let mut call = call;
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(call.as_mut().poll(&mut context).is_pending());
    let deadline = Instant::now() + Duration::from_secs(10);
    while !of.item().writing {
        assert!(Instant::now() < deadline, "the write never began");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A write whose caller is gone never replaces the key a later call made, whether that call waits
/// for the write or gives up first, and whichever protector of the item it is (LOC-062).
#[test]
fn a_write_whose_caller_is_gone_replaces_no_key() {
    covers!("LOC-062", "SEC-122");
    let keychain = FakeKeychain::default();
    let hold = Arc::new(Hold::default());
    keychain.item().write_hold = Some(Arc::clone(&hold));
    let first = protector(&keychain);
    dropped_as_it_writes(first.create(), &keychain);

    let second = DesktopKeyProtector::new(keychain.clone(), Arc::new(FakeRandom::with_seed(2)));
    // "Absent" would not hold for long.
    assert_eq!(wait(second.state()).unwrap(), LATE);
    let second = second.with_time_limit(Duration::from_millis(50));
    let error = wait(second.create()).unwrap_err();
    assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");
    assert_eq!(keychain.item().writes, 0);

    let second = second.with_time_limit(Duration::from_secs(10));
    let late = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        hold.release();
    });
    let error = wait(second.create()).unwrap_err();
    late.join().unwrap();
    assert_eq!(code(&error), KEY_ALREADY_EXISTS);
    assert_eq!(keychain.item().writes, 1, "only the first call wrote");
    // The key that landed is the one used from then on, also at the next start.
    assert_eq!(wait(second.state()).unwrap(), DeviceKeyState::Ready);
    assert_eq!(
        wait(second.keyed_hash(FAMILY, b"x")).unwrap(),
        wait(protector(&keychain).keyed_hash(FAMILY, b"x")).unwrap()
    );
}

const LATE: DeviceKeyState = DeviceKeyState::Unavailable(KeyUnavailable::TimedOut);

/// A removal that outlasts the limit may still come to pass, so its key seals and opens nothing
/// from then on, not even the one held, by any protector of the item. Once it has ended, the item
/// says how: gone, and the removal can be finished, or still there, and what was sealed opens.
#[test]
fn a_removal_past_the_limit_keeps_the_key_from_use_until_it_ends() {
    covers!("LOC-062", "SEC-122", "LOC-016");
    let refused = Fault::Unavailable(KeyUnavailable::Failed);
    for fault in [None, Some(refused)] {
        let keychain = FakeKeychain::with_item(&[4; 32]);
        let hold = Arc::new(Hold::default());
        keychain.item().delete_hold = Some(Arc::clone(&hold));
        keychain.item().delete_fault = fault;
        let keys = protector(&keychain).with_time_limit(Duration::from_millis(300));
        assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
        let sealed = wait(keys.seal(G1, [9; 12], b"record", b"place")).unwrap();

        let error = wait(keys.erase()).unwrap_err();
        assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");
        // The item can still be read: it is not trusted.
        assert!(keychain.item().bytes.is_some());
        for keys in [&keys, &protector(&keychain)] {
            assert_eq!(wait(keys.state()).unwrap(), LATE);
            for error in [
                wait(keys.seal(G1, [0; 12], b"x", b"")).unwrap_err(),
                wait(keys.keyed_hash(FAMILY, b"x")).unwrap_err(),
            ] {
                assert_eq!(code(&error), KEYCHAIN_UNAVAILABLE);
                assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");
            }
        }
        // As long as it does not end, another try ends the same way and changes nothing.
        let error = wait(keys.erase()).unwrap_err();
        assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");

        hold.release();
        keychain.settles();
        let keys = keys.with_time_limit(Duration::from_secs(10));
        if fault.is_none() {
            assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
            let error = wait(keys.seal(G1, [0; 12], b"x", b"")).unwrap_err();
            assert_eq!(code(&error), NO_SUCH_KEY);
            wait(keys.erase()).unwrap();
        } else {
            assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
            let opened = wait(keys.open(G1, [9; 12], &sealed, b"place")).unwrap();
            assert_eq!(opened.expose(), b"record");
        }
    }
}

/// Whoever has the turn and has not begun to change the item is no change: neither another reader
/// nor a call that was given up while it waited for its turn makes the keys look unavailable.
#[test]
fn only_a_change_that_has_begun_keeps_the_key_from_use() {
    covers!("LOC-062", "LOC-016");
    let keychain = FakeKeychain::with_item(&[4; 32]);
    let turn = keychain.turn().take();
    assert_eq!(
        wait(protector(&keychain).state()).unwrap(),
        DeviceKeyState::Ready
    );
    wait(protector(&keychain).keyed_hash(FAMILY, b"x")).unwrap();
    let changing = turn.begin();
    assert_eq!(wait(protector(&keychain).state()).unwrap(), LATE);
    drop(changing);
    assert_eq!(
        wait(protector(&keychain).state()).unwrap(),
        DeviceKeyState::Ready
    );
    drop(turn);
    // Readers at the same moment do not take each other for a change.
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..100 {
                    let state = wait(protector(&keychain).state()).unwrap();
                    assert_eq!(state, DeviceKeyState::Ready);
                }
            });
        }
    });
}

/// The making of a key that outlasts the limit: nothing is made beside it, and once it has ended
/// the key that landed is the one used, or there is none and one can be made.
#[test]
fn a_making_past_the_limit_is_waited_out_and_what_it_left_is_used() {
    covers!("LOC-062", "SEC-122", "LOC-016");
    let refused = Fault::Unavailable(KeyUnavailable::Failed);
    for fault in [None, Some(refused)] {
        let keychain = FakeKeychain::default();
        let hold = Arc::new(Hold::default());
        keychain.item().write_hold = Some(Arc::clone(&hold));
        keychain.item().write_fault = fault;
        let keys = protector(&keychain).with_time_limit(Duration::from_millis(300));
        let error = wait(keys.create()).unwrap_err();
        assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");
        assert_eq!(wait(keys.state()).unwrap(), LATE);

        hold.release();
        keychain.settles();
        keychain.item().write_fault = None;
        let keys = keys.with_time_limit(Duration::from_secs(10));
        if fault.is_some() {
            assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
            wait(keys.create()).unwrap();
        }
        assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
        assert_eq!(keychain.item().writes, 1);
        assert_eq!(
            wait(keys.keyed_hash(FAMILY, b"x")).unwrap(),
            wait(protector(&keychain).keyed_hash(FAMILY, b"x")).unwrap()
        );
    }
}

#[test]
fn only_the_state_answers_a_keychain_that_hangs_with_a_state() {
    // The port's split (SEC-122, LOC-016): `state` reports "did not answer in time" as a state
    // the store can name; the calls that act on the keychain end with an error at the limit.
    covers!("SEC-122", "LOC-016");
    let keychain = FakeKeychain::with_item(&[6; 32]);
    let hold = keychain.hold_calls();
    let keys = protector(&keychain).with_time_limit(Duration::from_millis(50));
    assert_eq!(
        wait(keys.state()).unwrap(),
        DeviceKeyState::Unavailable(KeyUnavailable::TimedOut)
    );
    // No key is held yet, so sealing needs the keychain too.
    let error = wait(keys.seal(G1, [0; 12], b"x", b"")).unwrap_err();
    assert_eq!(code(&error), KEYCHAIN_UNAVAILABLE);
    assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");
    let error = wait(keys.erase()).unwrap_err();
    assert_eq!(code(&error), KEYCHAIN_UNAVAILABLE);
    assert!(cause_named(&error, KeyUnavailable::TimedOut), "{error:?}");
    // The delete had started before the limit passed, so it completes once let go: the
    // caller cannot know the outcome, which is why `erase` answers with an error and the state
    // is read again.
    hold.release();
}

#[test]
fn erase_removes_the_item_and_the_key_held() {
    covers!("SEC-092", "SEC-007", "LOC-016");
    let keychain = FakeKeychain::with_item(&[4; 32]);
    let keys = protector(&keychain);
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
    wait(keys.erase()).unwrap();
    assert!(keychain.item().bytes.is_none());
    // The key held is gone with the item: nothing can be opened any more.
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
    assert_eq!(
        code(&wait(keys.keyed_hash(FAMILY, b"x")).unwrap_err()),
        NO_SUCH_KEY
    );
    // Erasing again, with no item, succeeds: the outcome is the same.
    wait(keys.erase()).unwrap();
    // A keychain that refuses leaves the key in place and says so.
    let keychain = FakeKeychain::with_item(&[4; 32]);
    let keys = protector(&keychain);
    keychain.item().read_fault = Some(Fault::Unavailable(KeyUnavailable::Denied));
    assert_eq!(code(&wait(keys.erase()).unwrap_err()), KEYCHAIN_UNAVAILABLE);
    assert!(keychain.item().bytes.is_some());
}

/// A key that is read while its removal still waits for its turn goes with the item all the same.
#[test]
fn a_key_read_while_its_removal_waits_is_let_go_with_the_item() {
    covers!("SEC-092", "LOC-016");
    let keychain = FakeKeychain::with_item(&[4; 32]);
    let keys = protector(&keychain);
    let turn = keychain.turn().take();
    let mut removal = keys.erase();
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(removal.as_mut().poll(&mut context).is_pending());
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
    drop(turn);
    wait(removal).unwrap();
    assert!(keychain.item().bytes.is_none());
    let error = wait(keys.seal(G1, [0; 12], b"x", b"")).unwrap_err();
    assert_eq!(code(&error), NO_SUCH_KEY);
}

#[test]
fn no_error_of_the_vault_carries_a_byte_of_a_key_or_a_plaintext() {
    // Errors carry a code, a category and static facts only (SEC-040); this checks the facts of
    // every error the protector made above stay among the named causes.
    covers!("SEC-005", "ARC-023");
    let keychain = FakeKeychain::with_item(&[0xab; 32]);
    keychain.item().read_fault = Some(Fault::Unavailable(KeyUnavailable::Failed));
    let keys = protector(&keychain);
    let error = wait(keys.seal(G1, [0; 12], b"plaintext", b"")).unwrap_err();
    let shown = format!("{error:?}");
    assert!(!shown.contains("plaintext"), "{shown}");
    assert!(!shown.contains("171"), "{shown}"); // 0xab as a number
    assert!(!shown.to_lowercase().contains("ab, ab"), "{shown}");
    assert_eq!(error.facts().len(), 1);
}

#[test]
fn the_desktop_protector_keeps_the_rule_of_fenced_deletions_by_deleting_nothing() {
    // The port's rule for `forget` and `retain` under a condition (ARC-045): a key whose
    // deletion is refused stays usable. Every desktop key is derived from the device-bound key,
    // so nothing is ever deleted and no condition needs to be read.
    covers!("ARC-045", "LOC-019");
    let keychain = FakeKeychain::default();
    let keys = protector(&keychain);
    wait(keys.create()).unwrap();
    let kv = firecraft_ports::fakes::FakeKvStore::new();
    let outcome = wait(firecraft_testkit::keys::deletions_hold_to_their_condition(
        &keys,
        &kv,
        firecraft_ports::Table::new("key_fence"),
        false,
    ));
    assert!(outcome.is_ok(), "{outcome:?}");
    assert_eq!(keychain.item().deletes, 0);
}
