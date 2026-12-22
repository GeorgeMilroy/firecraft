//! # firecraft-auth (layer L2)
//!
//! Turns a credential (a service account key, a Google user sign-in, or the emulator's built-in
//! admin access) into access tokens, and refreshes them before they expire.
//!
//! May depend only on `firecraft-model`, `firecraft-ports` and, for the pages a Google sign-in
//! shows in the browser, `firecraft-i18n` (ARC-070). It must not depend on the other L2
//! crate (`clients`), on any higher layer, on an adapter or on an interface library. Signing and
//! network access go through ports, so that key material stays inside the adapters (ARC-023).
//!
//! The decisions of signing in are functions from bytes and times to an outcome, which need no
//! request and no process. Around them, [`source`] sends the requests and runs `gcloud` through
//! the ports, and [`driver`] is the one place that waits, renews and retries.
//!
//! - [`key_file`]: reading a service account key file and importing its key (CON-010 to
//!   CON-012).
//! - [`scopes`]: the scope table of CON-013.
//! - [`assertion`]: the signed assertion of the JWT bearer grant (KC-001, KC-261).
//! - [`token_answer`]: reading the token endpoint's answer (CON-015, CON-053).
//! - [`token_info`]: reading the token-information answer for a token `gcloud` printed, and what
//!   it means for the connection's principal (CON-020, CON-021, CON-023).
//! - [`cache`]: the token cache as a state machine without I/O (CON-050 to CON-054).
//! - [`gcloud`]: where `gcloud` may be run from and what its outcomes mean (CON-022, CON-125,
//!   SEC-117, SEC-118, SEC-121, SEC-126).
//! - [`pasted`]: a token the user pastes (CON-026 to CON-029).
//! - [`source`]: where a connection's tokens come from: a service account, `gcloud`, a pasted
//!   token, and the interface a Google sign-in implements (CON-011, CON-021, CON-026, CON-135).
//! - [`driver`]: the driver around the cache: one shared renewal, the retry after a rejection,
//!   redirects (CON-050 to CON-052, ARC-037, SEC-023).
//! - [`attach`]: what a request carries for a connection and a destination class (SEC-024,
//!   CON-023, CON-024, CON-032).
//! - [`google`]: a Google sign-in with an OAuth client of the user's (CON-080, CON-105, CON-106,
//!   CON-129 to CON-135, SEC-012, SEC-127): the client file, the authorization address, the
//!   loopback answer, the code exchange, renewal and revocation, and the sign-in sequence over
//!   the ports.
//!
//! No type here that holds a key, a token or an assertion can be printed: each has a redacted
//! `Debug` form, and errors are [`firecraft_model::Error`] values, which hold no run-time text.

pub mod assertion;
pub mod attach;
pub mod base64;
pub mod cache;
pub mod driver;
pub mod gcloud;
pub mod google;
mod http_date;
mod json;
pub mod key_file;
mod oauth_answer;
pub mod pasted;
mod pkcs8;
pub mod scopes;
pub mod source;
pub mod token;
pub mod token_answer;
pub mod token_info;

#[cfg(test)]
mod test_support;

pub use assertion::{
    ASSERTION_LIFETIME, FORM_CONTENT_TYPE, JWT_BEARER_GRANT_TYPE, SignedAssertion, TOKEN_ENDPOINT,
    sign_assertion, signing_input,
};
pub use json::Location;
pub use key_file::{
    KeyField, KeyFileContents, KeyFileProblem, KeyFileRefusal, MAX_KEY_FILE_BYTES,
    MAX_KEY_FILE_DEPTH, ServiceAccountKey, import_key_file, read_key_file,
};
pub use pkcs8::{MAX_RSA_BITS, MIN_RSA_BITS};
pub use scopes::{Access, SCOPE_TABLE, ScopeNeed, ScopeRow, ScopeSet, scope_row, scopes_for};
pub use token::{AccessToken, MAX_TOKEN_BYTES};

/// The SHA-256 of `bytes`. The engine takes the hashes of the activity log with it (JOB-120): this
/// is the one crate below it that holds the algorithm.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes).into()
}
