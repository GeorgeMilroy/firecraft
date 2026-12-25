//! The desktop vault: the `KeyProtector` and `Signer` adapters (ARC-023, ADR-0005, ADR-0013,
//! ADR-0014).
//!
//! - [`DesktopKeyProtector`]: the device-bound key in the operating system's keychain
//!   ([`SystemKeychain`]), every key derived from it with HKDF-SHA-256, records sealed with
//!   AES-256-GCM and natural keys hashed with HMAC-SHA-256, all from `aws-lc-rs`.
//! - [`DesktopSigner`]: RS256 with `aws-lc-rs`, from the PEM text of a service account key.
//!
//! No key leaves these adapters: no function returns key bytes, and no error, log line or `Debug`
//! output carries any (ARC-023, SEC-005, SEC-040).

mod crypto;
mod keychain;
mod offthread;
mod protector;
mod signer;

#[cfg(test)]
mod tests;

use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::KeyUnavailable;
use firecraft_ports::keys::keychain_unavailable;

/// The hidden command of a build with `keychain-test` (LOC-017): see [`keychain::test_item`].
#[cfg(feature = "keychain-test")]
pub use keychain::test_item;
pub use keychain::{
    ACCOUNT, Fault, Keychain, SELF_TEST_ACCOUNT, SERVICE, SystemKeychain, TEST_SERVICE_PREFIX, Turn,
};
pub use offthread::KEYCHAIN_TIME_LIMIT;
pub use protector::DesktopKeyProtector;
pub use signer::{DesktopSigner, KEY_NOT_ACCEPTED, MAX_RSA_BITS, MIN_RSA_BITS, UNKNOWN_SEALED_KEY};
/// What [`Keychain::read`] gives, for whoever implements it.
pub use zeroize::Zeroizing;

/// The code of the error the vault reports when the keychain cannot be used now: it refused
/// access, failed, or did not answer within [`KEYCHAIN_TIME_LIMIT`] (SEC-122, LOC-016). The fact
/// `cause` names which. The port defines it, so that the store can name it.
pub use firecraft_ports::keys::KEYCHAIN_UNAVAILABLE;

/// The code of the error of `create` when the keychain item already exists: it is never written
/// again (LOC-062).
pub const KEY_ALREADY_EXISTS: ErrorCode = error_code!("keys.already_exists");

/// The `keys.keychain_unavailable` error of a keychain call that did not answer in time.
fn keychain_timed_out() -> Error {
    keychain_unavailable(KeyUnavailable::TimedOut)
}

fn already_exists() -> Error {
    Error::new(Category::Conflict, KEY_ALREADY_EXISTS)
}
