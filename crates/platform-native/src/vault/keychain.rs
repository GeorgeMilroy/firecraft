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
use std::sync::Arc;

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
    /// self-test of a packaged artifact uses it, when continuous integration asks for it.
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

impl Keychain for SystemKeychain {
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
