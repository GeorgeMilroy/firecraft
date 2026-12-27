//! The keychain item that holds the device-bound key (SEC-002, LOC-017, ADR-0014), behind a trait
//! so that every state of LOC-016 and LOC-062 can be driven by a fake in the unit tests, and the
//! operating system's keychain is touched only by the contract tests of `tests/keychain.rs`.
//!
//! The item is reached through `keyring-core` with a store crate per system, never through the
//! system's own functions, which are `unsafe` (KC-329, ARC-002):
//!
//! - Windows: a generic credential of Credential Manager, written with local-machine persistence,
//!   never the default that roams with the profile (KC-092, KC-327, KC-328);
//! - macOS: a generic password in the file-based keychain of the user's login, which iCloud
//!   Keychain never synchronizes (KC-330, KC-331).
//!
//! No other system has a keychain store yet: Linux comes with M11 (KC-178), and until then
//! [`SystemKeychain::open`] reports the port as not built.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use firecraft_model::Error;
use firecraft_ports::KeyUnavailable;
use zeroize::Zeroizing;

/// The keychain service of the device-bound key in a release build (SEC-002): a constant of the
/// build, never taken from the environment or a command-line flag.
pub const SERVICE: &str = "io.github.georgemilroy.firecraft";

/// The keychain account of the device-bound key (SEC-002).
pub const ACCOUNT: &str = "device-key/v1";

/// The keychain account of the packaged app's self-test (QA-054): an item of its own, under the
/// same service, which the self-test writes, reads and deletes. It is never [`ACCOUNT`].
pub const SELF_TEST_ACCOUNT: &str = "self-test/v1";

/// The prefix of the service of a test build (LOC-017); a random suffix follows it.
pub const TEST_SERVICE_PREFIX: &str = "io.github.georgemilroy.firecraft.test.";

/// What a keychain call reports when it did not do what it was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The keychain reports that the item does not exist.
    Absent,
    /// The keychain cannot be used now, for this cause, as far as the library tells the causes
    /// apart (LOC-016).
    Unavailable(KeyUnavailable),
}

/// Whose turn it is to change the item, and whether a change of it has begun.
///
/// The two are apart. Whoever has the turn may still be reading, or find that it was given up and
/// change nothing; and a reader asks for the mark alone, so that readers never meet each other.
#[derive(Debug, Default)]
pub struct Turn {
    lock: Mutex<()>,
    changing: AtomicBool,
}

impl Turn {
    /// A turn that nobody has.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            lock: Mutex::new(()),
            changing: AtomicBool::new(false),
        }
    }

    /// The turn, once whoever has it is done.
    pub fn take(&self) -> Taken<'_> {
        Taken {
            turn: self,
            _held: self.lock.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// Whether a change of the item is under way. Its caller may have given it up long ago: until
    /// it ends, nobody can tell whether the item found now is the one that stays.
    #[must_use]
    pub fn is_changing(&self) -> bool {
        self.changing.load(Ordering::SeqCst)
    }
}

/// The turn, until this is dropped.
#[derive(Debug)]
pub struct Taken<'a> {
    turn: &'a Turn,
    _held: MutexGuard<'a, ()>,
}

impl Taken<'_> {
    /// Marks the item as being changed, until what is returned is dropped.
    pub fn begin(&self) -> Changing<'_> {
        self.turn.changing.store(true, Ordering::SeqCst);
        Changing(self.turn)
    }
}

/// A change of the item under way. It borrows the turn, so that it ends before the turn does.
#[derive(Debug)]
pub struct Changing<'a>(&'a Turn);

impl Drop for Changing<'_> {
    fn drop(&mut self) {
        self.0.changing.store(false, Ordering::SeqCst);
    }
}

/// The one keychain item of the vault. Each call may block (a prompt on macOS) and may hang; the
/// protector runs every call off the caller's thread, under a time limit (SEC-122).
pub trait Keychain: Send + Sync + 'static {
    /// The item's bytes. They are erased when dropped.
    ///
    /// # Errors
    ///
    /// [`Fault::Absent`] when the item does not exist, [`Fault::Unavailable`] otherwise.
    fn read(&self) -> Result<Zeroizing<Vec<u8>>, Fault>;

    /// Writes `secret` as the item, replacing one that exists. The protector never calls it while
    /// an item exists (LOC-062).
    ///
    /// # Errors
    ///
    /// [`Fault::Unavailable`] when the keychain refused the write.
    fn write(&self, secret: &[u8]) -> Result<(), Fault>;

    /// Deletes the item.
    ///
    /// # Errors
    ///
    /// [`Fault::Absent`] when there was none, [`Fault::Unavailable`] otherwise.
    fn delete(&self) -> Result<(), Fault>;

    /// Held by whoever changes the item, from the read before the change to the read after it, so
    /// that a write whose caller is gone never lands on what a later call wrote (LOC-062). While a
    /// change is under way, the item is neither read for use nor used. One for the item, not for each
    /// protector of it, and within this process only: between processes the instance lock of the
    /// store stands for it (ARC-045), which a process that ends lets go of, whatever the system
    /// still does for it.
    fn turn(&self) -> &Turn;
}

/// What a failure of `keyring-core` means for the vault. Only the variant is read: the library's
/// errors can carry the item's bytes (`BadEncoding`, `BadDataFormat`) and the system's message,
/// so none is ever formatted, logged or kept (SEC-040).
///
/// `keyring-core` 1.1.0 tells three cases apart: no such item (`NoEntry`), storage the platform
/// does not let this process use (`NoStorageAccess`: on macOS a permission or keychain-state
/// error, on Windows a logon session without credentials), and every other failure
/// (`PlatformFailure` and the rest). A refused prompt and a locked keychain both arrive as
/// `PlatformFailure` on macOS, so the library cannot tell "locked" from any other failure, and
/// this adapter never reports [`KeyUnavailable::Locked`] (LOC-016: "as far as the keychain library
/// tells them apart").
pub fn fault_of(error: &keyring_core::Error) -> Fault {
    match error {
        keyring_core::Error::NoEntry => Fault::Absent,
        keyring_core::Error::NoStorageAccess(_) => Fault::Unavailable(KeyUnavailable::Denied),
        _ => Fault::Unavailable(KeyUnavailable::Failed),
    }
}

/// The device-bound key's item in the operating system's keychain.
pub struct SystemKeychain {
    entry: keyring_core::Entry,
}

impl SystemKeychain {
    /// The item of this build: under [`SERVICE`] in a release build; in a build with the test-only
    /// feature `keychain-test`, under [`TEST_SERVICE_PREFIX`] and a suffix drawn once per process
    /// (LOC-017), so that a test never reaches an installed FireCraft's item.
    ///
    /// # Errors
    ///
    /// Unsupported (not built yet) on a system without a keychain store, and the store's refusal
    /// to name the item otherwise.
    pub fn open() -> Result<Self, Error> {
        Self::named(&service())
    }

    /// The self-test's own item (QA-054): under this build's service, as [`SystemKeychain::open`]
    /// chooses it, and [`SELF_TEST_ACCOUNT`], never the device key's account. Only the
    /// self-test of a packaged artifact uses it, where it is asked for, which is never on a developer's machine.
    ///
    /// # Errors
    ///
    /// As [`SystemKeychain::open`].
    pub fn self_test() -> Result<Self, Error> {
        Self::item(&service(), SELF_TEST_ACCOUNT)
    }

    /// The item under `service` and [`ACCOUNT`].
    fn named(service: &str) -> Result<Self, Error> {
        Self::item(service, ACCOUNT)
    }

    /// The item under `service` and `account`.
    fn item(service: &str, account: &str) -> Result<Self, Error> {
        let (store, modifiers) = platform_store()?;
        let modifiers: HashMap<&str, &str> = modifiers.iter().copied().collect();
        keyring_core::Entry::new_in_store_with_modifiers(&store, service, account, &modifiers)
            .map(|entry| Self { entry })
            .map_err(|_| super::keychain_unavailable(KeyUnavailable::Failed))
    }

    /// The item of a contract test, under [`TEST_SERVICE_PREFIX`] and `suffix`, which must be
    /// lower-case letters and digits: a test can name an item only under the test prefix. Only in
    /// a build with the test-only feature `keychain-test`.
    ///
    /// # Errors
    ///
    /// As [`SystemKeychain::open`]; and an invalid input error for any other suffix.
    #[cfg(feature = "keychain-test")]
    pub fn for_test(suffix: &str) -> Result<Self, Error> {
        if suffix.is_empty()
            || !suffix
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        {
            return Err(Error::new(
                firecraft_model::Category::InvalidInput,
                firecraft_model::error_code!("keys.test_service_suffix"),
            ));
        }
        Self::named(&format!("{TEST_SERVICE_PREFIX}{suffix}"))
    }

    /// The item's `persistence` attribute as the Windows store reads it back from Credential
    /// Manager (`Session`, `Local` or `Enterprise`), for the contract test of LOC-017; `None`
    /// on another system or when it cannot be read.
    #[cfg(feature = "keychain-test")]
    pub fn persistence(&self) -> Option<String> {
        self.entry
            .get_attributes()
            .ok()
            .and_then(|mut attributes| attributes.remove("persistence"))
    }

    /// Whether the item is found through the file-based keychain of the user's login, named
    /// explicitly, for the contract test of LOC-017 on macOS; `None` on another system.
    #[cfg(feature = "keychain-test")]
    pub fn in_login_keychain(&self) -> Option<bool> {
        login_keychain_holds(&self.entry)
    }
}

/// The turn of the system's keychain: a build has one item.
static TURN: Turn = Turn::new();

impl Keychain for SystemKeychain {
    fn turn(&self) -> &Turn {
        &TURN
    }

    fn read(&self) -> Result<Zeroizing<Vec<u8>>, Fault> {
        self.entry
            .get_secret()
            .map(Zeroizing::new)
            .map_err(|error| fault_of(&error))
    }

    fn write(&self, secret: &[u8]) -> Result<(), Fault> {
        // As bytes, never as text, which the Windows store would write in UTF-16 (KC-328).
        self.entry
            .set_secret(secret)
            .map_err(|error| fault_of(&error))
    }

    fn delete(&self) -> Result<(), Fault> {
        self.entry
            .delete_credential()
            .map_err(|error| fault_of(&error))
    }
}

/// The hidden command of a program built with the test-only feature `keychain-test`, with which
/// the keychain contract test writes the item with one of the two shipped programs and reads it
/// with the other (LOC-017, KC-327, KC-093). A release build has neither the argument nor this
/// code (ARC-091, proven by `cargo xtask layers`).
///
/// The command line is `--keychain-test-item <suffix> write <hex>`, `<suffix> read <hex>` or
/// `<suffix> delete`: the item is the test item of [`SystemKeychain::for_test`] with that suffix,
/// so it can never be the item of an installed FireCraft; `write` writes the bytes given in
/// hexadecimal, `read` answers whether the item holds exactly those bytes, and `delete` deletes
/// it. The answer is the exit code alone: a program prints nothing (the desktop app has no
/// console on Windows), and the item's bytes never leave the program that read them.
#[cfg(feature = "keychain-test")]
pub mod test_item {
    use std::ffi::OsString;

    use super::{Fault, Keychain as _, SystemKeychain};
    use firecraft_ports::KeyUnavailable;

    /// The hidden argument, the first after the program's name.
    pub const ARGUMENT: &str = "--keychain-test-item";

    /// Written, read with the bytes given, or deleted.
    pub const DONE: u8 = 0;
    /// The command line after the argument is not one of the three forms.
    pub const USAGE: u8 = 2;
    /// The keychain reports that the item does not exist.
    pub const ABSENT: u8 = 3;
    /// The item exists but holds other bytes.
    pub const OTHER_BYTES: u8 = 4;
    /// The keychain refused this program access to the item (on macOS a permission the system
    /// would ask the user for, or refused).
    pub const DENIED: u8 = 5;
    /// The keychain failed otherwise.
    pub const FAILED: u8 = 6;

    /// Runs the command of `args`, the program's arguments after its name, when the first is
    /// [`ARGUMENT`], and returns the exit code; `None` otherwise, and the program goes on as
    /// usual.
    #[must_use]
    pub fn run(args: &[OsString]) -> Option<u8> {
        let (first, rest) = args.split_first()?;
        if first != ARGUMENT {
            return None;
        }
        let words: Option<Vec<&str>> = rest.iter().map(|arg| arg.to_str()).collect();
        // The whole command line is checked before the keychain is named.
        Some(match words.as_deref() {
            Some([suffix, "write", hex]) => match bytes(hex) {
                Some(secret) => with_item(suffix, |item| code(item.write(&secret))),
                None => USAGE,
            },
            Some([suffix, "read", hex]) => match bytes(hex) {
                Some(expected) => with_item(suffix, |item| match item.read() {
                    Ok(found) if found.as_slice() == expected.as_slice() => DONE,
                    Ok(_) => OTHER_BYTES,
                    Err(fault) => code(Err(fault)),
                }),
                None => USAGE,
            },
            Some([suffix, "delete"]) => with_item(suffix, |item| code(item.delete())),
            _ => USAGE,
        })
    }

    /// `act` on the test item of `suffix`, or the exit code of why there is none: a suffix that
    /// is not one is refused before the keychain is named.
    fn with_item(suffix: &str, act: impl FnOnce(&SystemKeychain) -> u8) -> u8 {
        match SystemKeychain::for_test(suffix) {
            Ok(item) => act(&item),
            Err(error) if error.category() == firecraft_model::Category::InvalidInput => USAGE,
            Err(_) => FAILED,
        }
    }

    fn code(result: Result<(), Fault>) -> u8 {
        match result {
            Ok(()) => DONE,
            Err(Fault::Absent) => ABSENT,
            Err(Fault::Unavailable(KeyUnavailable::Denied)) => DENIED,
            Err(Fault::Unavailable(_)) => FAILED,
        }
    }

    /// The bytes of `hex`: 1 to 64 of them, two lower-case hexadecimal digits each.
    fn bytes(hex: &str) -> Option<Vec<u8>> {
        let digits = hex.as_bytes();
        if digits.is_empty() || digits.len() > 128 || !digits.len().is_multiple_of(2) {
            return None;
        }
        digits
            .chunks(2)
            .map(|pair| match pair {
                [high, low] => nibble(*high)?.checked_mul(16)?.checked_add(nibble(*low)?),
                _ => None,
            })
            .collect()
    }

    fn nibble(digit: u8) -> Option<u8> {
        match digit {
            b'0'..=b'9' => digit.checked_sub(b'0'),
            b'a'..=b'f' => digit.checked_sub(b'a')?.checked_add(10),
            _ => None,
        }
    }

    #[cfg(test)]
    mod tests {
        use std::ffi::OsString;

        use firecraft_testkit::covers;

        use super::{ARGUMENT, USAGE, bytes, run};

        fn line(words: &[&str]) -> Vec<OsString> {
            words.iter().map(OsString::from).collect()
        }

        /// Only the hidden argument starts the command, and a malformed one is refused before
        /// the keychain is named, so these cases touch no keychain.
        #[test]
        fn only_the_hidden_argument_starts_the_command_and_a_malformed_one_touches_nothing() {
            covers!("LOC-017");
            assert_eq!(run(&[]), None);
            assert_eq!(run(&line(&["--self-test"])), None);
            assert_eq!(run(&line(&["x", ARGUMENT])), None);
            for malformed in [
                &[ARGUMENT][..],
                &[ARGUMENT, "abc"],
                &[ARGUMENT, "abc", "list"],
                &[ARGUMENT, "abc", "write"],
                &[ARGUMENT, "abc", "read", "0g"],
                &[ARGUMENT, "abc", "write", "abc"],
                &[ARGUMENT, "abc", "delete", "00"],
                // Only a suffix under the test prefix: never the app's own item.
                &[ARGUMENT, "", "delete"],
                &[ARGUMENT, "ABC", "delete"],
                &[ARGUMENT, "../x", "delete"],
            ] {
                assert_eq!(run(&line(malformed)), Some(USAGE), "{malformed:?}");
            }
            assert_eq!(bytes("00ff7a"), Some(vec![0, 255, 122]));
            assert_eq!(bytes("00FF"), None);
            assert_eq!(bytes(""), None);
            assert_eq!(bytes(&"ab".repeat(64)).map(|bytes| bytes.len()), Some(64));
            assert_eq!(bytes(&"ab".repeat(65)), None);
        }
    }
}

/// The store-specific modifiers of every entry, as (name, value).
type Modifiers = &'static [(&'static str, &'static str)];

/// The service of this build's item.
#[cfg(not(feature = "keychain-test"))]
fn service() -> String {
    SERVICE.to_owned()
}

/// The service of a test build's item: the test prefix and 16 random hexadecimal digits drawn
/// once per process from the operating system's generator.
#[cfg(feature = "keychain-test")]
fn service() -> String {
    use std::sync::OnceLock;

    use firecraft_ports::Random as _;

    static SUFFIX: OnceLock<String> = OnceLock::new();
    let suffix = SUFFIX.get_or_init(|| {
        let mut bytes = [0_u8; 8];
        // Without randomness the suffix is still under the test prefix, never the app's service.
        let _ = crate::OsRandom.fill(&mut bytes);
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    });
    format!("{TEST_SERVICE_PREFIX}{suffix}")
}

/// The store and the modifiers of every entry on Windows: local-machine persistence (KC-092).
#[cfg(target_os = "windows")]
fn platform_store() -> Result<(Arc<keyring_core::CredentialStore>, Modifiers), Error> {
    let store: Arc<keyring_core::CredentialStore> = windows_native_keyring_store::Store::new()
        .map_err(|_| super::keychain_unavailable(KeyUnavailable::Failed))?;
    Ok((store, &[("persistence", "Local")]))
}

/// The store and the modifiers of every entry on macOS: the file-based keychain of the user's
/// login, named explicitly rather than left to the store's default (KC-330).
#[cfg(target_os = "macos")]
fn platform_store() -> Result<(Arc<keyring_core::CredentialStore>, Modifiers), Error> {
    let store: Arc<keyring_core::CredentialStore> =
        apple_native_keyring_store::keychain::Store::new()
            .map_err(|_| super::keychain_unavailable(KeyUnavailable::Failed))?;
    Ok((store, &[("keychain", "User")]))
}

/// No keychain store on this system yet (KC-178, M11).
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn platform_store() -> Result<(Arc<keyring_core::CredentialStore>, Modifiers), Error> {
    Err(
        firecraft_ports::Unsupported::new(firecraft_ports::capability::reasons::NOT_BUILT_YET)
            .error(),
    )
}

/// Whether the item of `entry` is found through the login keychain's own store, configured
/// explicitly with the `User` domain.
#[cfg(all(feature = "keychain-test", target_os = "macos"))]
fn login_keychain_holds(entry: &keyring_core::Entry) -> Option<bool> {
    let (service, account) = entry.get_specifiers()?;
    let configuration = HashMap::from([("keychain", "User")]);
    let store: Arc<keyring_core::CredentialStore> =
        apple_native_keyring_store::keychain::Store::new_with_configuration(&configuration).ok()?;
    let found = keyring_core::Entry::new_in_store(&store, &service, &account).ok()?;
    Some(found.get_credential().is_ok())
}

#[cfg(all(feature = "keychain-test", not(target_os = "macos")))]
fn login_keychain_holds(_entry: &keyring_core::Entry) -> Option<bool> {
    None
}
