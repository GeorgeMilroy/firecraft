//! The request FireCraft opens in the system browser (CON-080, SEC-011, SEC-012, KC-004, KC-360,
//! KC-364).
//!
//! For every sign-in a new PKCE verifier and a new `state` come from the `Random` port; the
//! address of Google's page carries exactly the parameters CON-080 lists, built from constants,
//! from values FireCraft made itself, and from values it validated (the client ID and an
//! account's `sub`), each percent-encoded: `client_id`, `redirect_uri`, `response_type=code`,
//! `scope`, `code_challenge`, `code_challenge_method=S256`, `state` and, when signing an account
//! in again or granting it one more scope, `login_hint` with its `sub`. Nothing else: no
//! `access_type`, `prompt` or `include_granted_scopes`, which the installed-app table of KC-360
//! does not list.

use std::fmt;

use firecraft_model::{Category, Error, SecretBytes, error_code};
use firecraft_ports::{Random, Url};
use sha2::{Digest as _, Sha256};

use super::client::ClientId;
use super::exchange::Subject;
use super::form;
use super::scopes::RequestedScopes;
use super::unsettled;
use crate::base64::encode_url_safe;

/// Google's authorization page for installed apps (KC-004). A constant of the application.
pub const AUTHORIZATION_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";

/// The random bytes of a verifier: 32 bytes are 43 characters of base64url, the shortest
/// verifier RFC 7636 allows (KC-364).
const VERIFIER_BYTES: usize = 32;

/// The random bytes of `state`: 32 bytes, twice the 128 bits SEC-012 asks for.
const STATE_BYTES: usize = 32;

/// The PKCE verifier of one sign-in: 43 characters of base64url from 32 random bytes, in memory
/// that erases itself (SEC-012, SEC-005). It never leaves FireCraft but in the form body of the
/// exchange, and cannot be printed.
pub struct PkceVerifier(SecretBytes);

impl PkceVerifier {
    /// The verifier.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }

    /// The `S256` challenge: the SHA-256 of the verifier, in base64url without padding (RFC 7636
    /// section 4.2).
    #[must_use]
    pub fn challenge(&self) -> String {
        let digest = Sha256::digest(self.0.expose());
        let mut out = Vec::new();
        encode_url_safe(digest.as_slice(), &mut out);
        String::from_utf8(out).unwrap_or_default()
    }
}

impl fmt::Debug for PkceVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PkceVerifier(<redacted>)")
    }
}

/// The `state` of one sign-in: 43 characters of base64url from 32 random bytes (SEC-012). It is
/// in the address the browser opens, so it is no secret from the browser; it is never logged,
/// and the listener compares a request's value with it without stopping at the first difference
/// (SEC-127).
pub struct SignInState(SecretBytes);

impl SignInState {
    /// A state of the tests' choosing.
    #[cfg(test)]
    pub(crate) fn of(value: &[u8]) -> Self {
        Self(SecretBytes::new(value.to_vec()))
    }

    /// The value.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }

    /// Whether `candidate` is this value, compared over every byte whatever the first
    /// difference: the time taken depends on the lengths only (SEC-127).
    #[must_use]
    pub fn matches(&self, candidate: &[u8]) -> bool {
        let expected = self.0.expose();
        let mut difference = u8::from(expected.len() != candidate.len());
        for (index, byte) in candidate.iter().enumerate() {
            let other = expected.get(index).copied().unwrap_or(!*byte);
            difference |= byte ^ other;
        }
        std::hint::black_box(difference) == 0
    }
}

impl fmt::Debug for SignInState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SignInState(<redacted>)")
    }
}

/// `count` random bytes from `random`, encoded in base64url, in memory that erases itself.
fn random_text(random: &dyn Random, count: usize) -> Result<SecretBytes, Error> {
    let mut bytes = vec![0_u8; count];
    let filled = random.fill(&mut bytes);
    let mut encoded = Vec::new();
    if filled.is_ok() {
        encode_url_safe(&bytes, &mut encoded);
    }
    firecraft_model::secret::erase(&mut bytes);
    filled?;
    Ok(SecretBytes::new(encoded))
}

/// A new verifier and a new `state` for one sign-in, from the system's random source (SEC-012).
///
/// # Errors
///
/// The `Random` port's error: there is no weaker fallback.
pub fn new_sign_in_secrets(random: &dyn Random) -> Result<(PkceVerifier, SignInState), Error> {
    let verifier = PkceVerifier(random_text(random, VERIFIER_BYTES)?);
    let state = SignInState(random_text(random, STATE_BYTES)?);
    Ok((verifier, state))
}

/// The address Google sends the browser back to: `http://127.0.0.1:<port>`, the port the
/// listener was given, and no path ([`unsettled::redirect_address_text`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RedirectAddress {
    port: u16,
}

impl RedirectAddress {
    /// The address for a listener on `port`.
    #[must_use]
    pub const fn new(port: u16) -> Self {
        Self { port }
    }

    /// The port.
    #[must_use]
    pub const fn port(self) -> u16 {
        self.port
    }

    /// The address as it is sent, in the authorization request and in the exchange alike.
    #[must_use]
    pub fn as_text(self) -> String {
        unsettled::redirect_address_text(self.port)
    }

    /// The value the `Host` header of a request to the listener must have (SEC-127).
    #[must_use]
    pub fn host_header(self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

/// The address of Google's page for one sign-in. It holds `state` and the challenge, so it is
/// never logged (SEC-012): its `Debug` form does not show it, and it is handed only to the
/// `Opener`.
pub struct AuthorizationAddress(Url);

impl AuthorizationAddress {
    /// The address, for the `Opener` port.
    #[must_use]
    pub const fn url(&self) -> &Url {
        &self.0
    }
}

impl fmt::Debug for AuthorizationAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthorizationAddress(<redacted>)")
    }
}

/// The address of Google's page (CON-080, SEC-011): the constant [`AUTHORIZATION_ENDPOINT`] with
/// exactly the parameters CON-080 lists, in that order, each value percent-encoded.
/// `login_hint` is `Some` only when the user signs an account in again or grants it one more
/// scope.
///
/// # Errors
///
/// `Internal` should the address not parse, which percent-encoding behind a constant makes
/// impossible.
pub fn authorization_address(
    client: &ClientId,
    redirect: RedirectAddress,
    scopes: &RequestedScopes,
    verifier: &PkceVerifier,
    state: &SignInState,
    login_hint: Option<&Subject>,
) -> Result<AuthorizationAddress, Error> {
    let challenge = verifier.challenge();
    let scope = scopes.as_list().join(" ");
    let redirect_text = redirect.as_text();
    let mut parameters: Vec<(&str, &[u8])> = vec![
        ("client_id", client.as_str().as_bytes()),
        ("redirect_uri", redirect_text.as_bytes()),
        ("response_type", b"code"),
        ("scope", scope.as_bytes()),
        ("code_challenge", challenge.as_bytes()),
        ("code_challenge_method", b"S256"),
        ("state", state.expose()),
    ];
    if let Some(subject) = login_hint {
        parameters.push(("login_hint", subject.login_hint().as_bytes()));
    }
    let mut address = String::from(AUTHORIZATION_ENDPOINT);
    for (index, (name, value)) in parameters.iter().enumerate() {
        address.push(if index == 0 { '?' } else { '&' });
        address.push_str(name);
        address.push('=');
        address.push_str(&form::encoded(value));
    }
    let url = Url::parse(&address)
        .map_err(|_| Error::new(Category::Internal, error_code!("auth.google.address")))?;
    Ok(AuthorizationAddress(url))
}

#[cfg(test)]
mod tests;
