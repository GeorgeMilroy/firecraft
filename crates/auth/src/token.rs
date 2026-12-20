//! An access token, as sign-in holds it: in memory only, in a buffer that erases itself, and
//! never in a form that can be printed (SEC-005, CON-027).

use firecraft_model::{Error, SecretBytes};
use firecraft_ports::HttpRequest;

/// The longest access token accepted from any source, in bytes. Google's are a few hundred bytes
/// long; the limit only bounds what a hostile answer or a careless paste can make FireCraft hold
/// (SEC-061).
pub const MAX_TOKEN_BYTES: usize = 8 * 1024;

/// An OAuth access token.
///
/// It cannot be cloned, compared, printed or serialized: its `Debug` form is redacted, and its
/// bytes are reachable only through [`AccessToken::expose`] and
/// [`AccessToken::authorization_value`], the one place a token leaves sign-in, in the
/// `Authorization` header (SEC-024).
pub struct AccessToken(SecretBytes);

impl AccessToken {
    /// Takes `bytes` as a token if they have the shape of a bearer token (RFC 6750 section 2.1):
    /// one to [`MAX_TOKEN_BYTES`] characters of `A-Z a-z 0-9 - . _ ~ + /`, optionally followed by
    /// `=` padding. Anything else is not a token FireCraft can send, and is dropped (and erased).
    #[must_use]
    pub fn from_secret(bytes: SecretBytes) -> Option<Self> {
        is_token_text(bytes.expose()).then_some(Self(bytes))
    }

    /// The token. Every call site is a place where a token is used.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }

    /// The value of the `Authorization` header that carries this token: `Bearer <token>`.
    #[must_use]
    pub fn authorization_value(&self) -> SecretBytes {
        const SCHEME: &[u8] = b"Bearer ";
        let mut value = Vec::with_capacity(SCHEME.len().saturating_add(self.0.len()));
        value.extend_from_slice(SCHEME);
        value.extend_from_slice(self.0.expose());
        SecretBytes::new(value)
    }

    /// `request` with this token in its `Authorization` header, handed over as a secret so that
    /// the request holds it in memory that erases itself (SEC-005, SEC-024).
    ///
    /// # Errors
    ///
    /// The request's own, such as `http.header_repeated` for a request that already has an
    /// `Authorization` header.
    pub fn authorize(&self, request: HttpRequest) -> Result<HttpRequest, Error> {
        request.with_secret_header("authorization", self.authorization_value())
    }
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessToken(<redacted>)")
    }
}

/// Whether `bytes` has the shape of a bearer token (see [`AccessToken::from_secret`]).
pub(crate) fn is_token_text(bytes: &[u8]) -> bool {
    let body_end = bytes
        .iter()
        .rposition(|byte| *byte != b'=')
        .map_or(0, |at| at.saturating_add(1));
    let body = bytes.get(..body_end).unwrap_or_default();
    !body.is_empty()
        && bytes.len() <= MAX_TOKEN_BYTES
        && body.iter().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/')
        })
}

#[cfg(test)]
mod tests {
    use super::{AccessToken, MAX_TOKEN_BYTES};
    use firecraft_model::SecretBytes;
    use firecraft_testkit::covers;

    fn token(text: &str) -> Option<AccessToken> {
        AccessToken::from_secret(SecretBytes::new(text.as_bytes().to_vec()))
    }

    #[test]
    fn accepts_only_the_shape_of_a_bearer_token() {
        covers!("SEC-005", "SEC-024");
        for good in ["a", "test-token.1_2~3+4/5", "abc==", "x="] {
            assert!(token(good).is_some(), "{good:?}");
        }
        let long = "a".repeat(MAX_TOKEN_BYTES + 1);
        for bad in [
            "",
            "=",
            "a b",
            "a\n",
            "a=b",
            "tok\u{e9}n",
            "a\"",
            long.as_str(),
        ] {
            assert!(token(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_token_never_shows_in_debug_and_leaves_only_as_a_bearer_header() {
        covers!("SEC-005", "SEC-024", "SEC-040");
        let secret = "test-access-token-0123456789";
        let held = token(secret).unwrap();
        let shown = format!("{held:?} {held:#?}");
        assert!(!shown.contains("test-access"), "{shown}");
        assert!(!shown.contains("0123"), "{shown}");
        assert_eq!(held.expose(), secret.as_bytes());
        assert_eq!(
            held.authorization_value().expose(),
            format!("Bearer {secret}").as_bytes()
        );
    }

    /// The token goes into a request only as a secret header value, and a second token cannot
    /// be added beside it.
    #[test]
    fn a_request_gets_the_token_as_a_secret_header() {
        covers!("SEC-024", "SEC-005");
        use firecraft_ports::{DestinationClass, HttpRequest, Method, Url};
        let held = token("tok-42").unwrap();
        let request = HttpRequest::new(
            DestinationClass::RealProject,
            Method::Get,
            Url::parse("https://firestore.googleapis.com/v1/x").unwrap(),
        )
        .unwrap();
        let request = held.authorize(request).unwrap();
        assert_eq!(request.headers()[0].name(), "authorization");
        assert_eq!(request.headers()[0].value(), b"Bearer tok-42");
        assert!(request.headers()[0].is_credential());
        assert!(!format!("{request:?}").contains("tok-42"));
        let error = held.authorize(request).unwrap_err();
        assert_eq!(error.code().as_str(), "http.header_repeated");
    }
}
