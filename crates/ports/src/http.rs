//! The `HttpClient` port: the only way any crate sends a request to another machine (ARC-021).

use std::fmt;

use firecraft_model::{Category, Error, error_code};
use url::Url;

use crate::egress::{Destination, EgressPolicy, Redirect};
use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// The only client identification FireCraft sends (SEC-026): `FireCraft/<version>`.
pub const USER_AGENT: &str = concat!("FireCraft/", env!("CARGO_PKG_VERSION"));

/// Header names a caller may not set. The adapter sets `user-agent` itself (SEC-026); the others
/// decide where a request goes or how it is framed, which belongs to the HTTP stack alone: a
/// caller-chosen `host` would let a request name one host and reach another.
pub const RESERVED_HEADERS: &[&str] = &[
    "user-agent",
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authorization",
    "te",
    "trailer",
    "upgrade",
    "expect",
];

/// Header names that carry a credential. They are dropped when a redirect leaves the original
/// origin (SEC-023), and their values never appear in a `Debug` form (SEC-040).
pub const CREDENTIAL_HEADERS: &[&str] = &["authorization", "cookie", "x-goog-api-key"];

/// The request methods FireCraft uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    /// `GET`
    Get,
    /// `HEAD`
    Head,
    /// `POST`
    Post,
    /// `PUT`
    Put,
    /// `PATCH`
    Patch,
    /// `DELETE`
    Delete,
}

impl Method {
    /// The method as it goes on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// One header. The name is stored in lower case; the value is bytes, because HTTP does not
/// promise UTF-8.
#[derive(Clone, PartialEq, Eq)]
pub struct Header {
    name: String,
    value: Vec<u8>,
}

impl Header {
    /// A header, after checking that the name is an HTTP token and that the value contains no
    /// line break or NUL, which could split it into two headers.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `http.header_invalid`.
    pub fn new(name: &str, value: impl Into<Vec<u8>>) -> Result<Self, Error> {
        let value = value.into();
        let name_ok = !name.is_empty() && name.bytes().all(is_token_byte);
        let value_ok = !value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0));
        if !name_ok || !value_ok {
            return Err(Error::new(
                Category::InvalidInput,
                error_code!("http.header_invalid"),
            ));
        }
        Ok(Self {
            name: name.to_ascii_lowercase(),
            value,
        })
    }

    /// The name, in lower case.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The value.
    #[must_use]
    pub fn value(&self) -> &[u8] {
        &self.value
    }

    /// Whether the header carries a credential (see [`CREDENTIAL_HEADERS`]).
    #[must_use]
    pub fn is_credential(&self) -> bool {
        CREDENTIAL_HEADERS.contains(&self.name.as_str())
    }
}

/// Shows the name only: a value may be a credential or carry data (SEC-040).
impl fmt::Debug for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: <{} bytes>", self.name, self.value.len())
    }
}

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// A request. The body is held in memory; streamed uploads arrive with the Storage work of M5,
/// which will add a streamed body variant fed by a `FileSource`.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    method: Method,
    url: Url,
    headers: Vec<Header>,
    body: Vec<u8>,
}

impl HttpRequest {
    /// A request with no headers and an empty body.
    #[must_use]
    pub const fn new(method: Method, url: Url) -> Self {
        Self {
            method,
            url,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    /// Adds a header.
    ///
    /// # Errors
    ///
    /// `InvalidInput`: `http.header_invalid` for a malformed header, `http.header_reserved` for a
    /// name in [`RESERVED_HEADERS`].
    pub fn with_header(mut self, name: &str, value: impl Into<Vec<u8>>) -> Result<Self, Error> {
        let header = Header::new(name, value)?;
        if RESERVED_HEADERS.contains(&header.name()) {
            return Err(Error::new(
                Category::InvalidInput,
                error_code!("http.header_reserved"),
            ));
        }
        self.headers.push(header);
        Ok(self)
    }

    /// Sets the body.
    #[must_use]
    pub fn with_body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }

    /// The method.
    #[must_use]
    pub const fn method(&self) -> Method {
        self.method
    }

    /// The URL.
    #[must_use]
    pub const fn url(&self) -> &Url {
        &self.url
    }

    /// The headers, in the order they were added.
    #[must_use]
    pub fn headers(&self) -> &[Header] {
        &self.headers
    }

    /// The body.
    #[must_use]
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// The request to send to a redirect's target: the same request at the new URL, without its
    /// credential headers when the redirect leaves the origin, and turned into a `GET` without a
    /// body when the redirect says so. Get `redirect` from [`EgressPolicy::redirect`].
    #[must_use]
    pub fn follow(&self, redirect: &Redirect) -> Self {
        let mut next = self.clone();
        next.url = redirect.target.clone();
        if !redirect.keep_credentials {
            next.headers.retain(|header| !header.is_credential());
        }
        if redirect.changes_to_get {
            next.method = Method::Get;
            next.body = Vec::new();
            next.headers
                .retain(|header| !header.name().starts_with("content-"));
        }
        next
    }
}

/// Shows the method, the origin, the header names and the body size. The path and query may
/// hold identifiers (SEC-041) and header values may hold credentials (SEC-040), so neither is
/// shown.
impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("origin", &self.url.origin().ascii_serialization())
            .field("headers", &self.headers)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// A response body, read chunk by chunk so that a large download never has to fit in memory.
pub trait BodyStream: MaybeSend {
    /// The next chunk, or `None` at the end of the body. A chunk is never empty.
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>>;
}

/// A response. Redirects are returned as they are, never followed by the adapter: the caller
/// decides with [`EgressPolicy::redirect`] and sends [`HttpRequest::follow`].
pub struct HttpResponse {
    /// The status code.
    pub status: u16,
    /// The headers, names in lower case.
    pub headers: Vec<Header>,
    /// The body.
    pub body: Box<dyn BodyStream>,
}

impl HttpResponse {
    /// The value of the first header called `name` (in lower case).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&[u8]> {
        self.headers
            .iter()
            .find(|header| header.name() == name)
            .map(Header::value)
    }

    /// Whether the status is one of the redirects [`EgressPolicy::redirect`] understands.
    #[must_use]
    pub const fn is_redirect(&self) -> bool {
        matches!(self.status, 301 | 302 | 303 | 307 | 308)
    }

    /// The `Location` header as text, if it is present and valid UTF-8.
    #[must_use]
    pub fn location(&self) -> Option<&str> {
        self.header("location")
            .and_then(|value| std::str::from_utf8(value).ok())
    }

    /// Reads the whole body, refusing more than `limit` bytes so that a hostile or broken server
    /// cannot exhaust memory (ARC-004).
    ///
    /// # Errors
    ///
    /// The stream's error, or `InvalidInput` with code `http.body_too_large` and the limit as a
    /// fact.
    pub async fn read_to_end(mut self, limit: usize) -> Result<Vec<u8>, Error> {
        let mut body = Vec::new();
        while let Some(chunk) = self.body.next_chunk().await? {
            if chunk.len() > limit.saturating_sub(body.len()) {
                return Err(
                    Error::new(Category::InvalidInput, error_code!("http.body_too_large"))
                        .with_fact("limit", limit),
                );
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

/// Sends HTTP requests to the hosts the egress policy allows (ARC-021, SEC-020 to SEC-026).
///
/// An adapter **must**:
///
/// - call [`admit`] on every request before it looks up a name or opens a connection, and return
///   its error unchanged;
/// - validate certificates against the operating system's trust store for every HTTPS request,
///   with no way to turn that off (SEC-021);
/// - send [`USER_AGENT`] and no other identifying header (SEC-026);
/// - return a redirect response to the caller instead of following it (SEC-023);
/// - deliver the body as a stream ([`BodyStream`]);
/// - map failures to `Network` errors whose facts hold no URL, host, header or body (SEC-040).
///
/// It **must not** use a proxy the policy does not know of, send cookies or cached credentials,
/// or retry by itself (retries are the engine's, ARC-052).
///
/// The resource set of SEC-027 (M2) will narrow the policy per connection; it will arrive as a
/// per-request argument, not as a change to the adapters.
pub trait HttpClient: MaybeSend + MaybeSync {
    /// Sends `request` and returns the response once its headers have arrived.
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>>;
}

/// The check every `HttpClient` runs first: the request's URL against `policy`.
///
/// # Errors
///
/// The policy's refusal, as an `InvalidInput` error.
pub fn admit(policy: &EgressPolicy, request: &HttpRequest) -> Result<Destination, Error> {
    policy.check(request.url()).map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::{CREDENTIAL_HEADERS, Header, HttpRequest, Method, RESERVED_HEADERS, USER_AGENT};
    use crate::egress::EgressPolicy;
    use firecraft_model::Category;
    use firecraft_testkit::covers;
    use url::Url;

    fn request() -> HttpRequest {
        HttpRequest::new(
            Method::Post,
            Url::parse("https://firestore.googleapis.com/v1/projects/secret-project").unwrap(),
        )
        .with_header("Authorization", "Bearer ya29.secret-token")
        .unwrap()
        .with_header("Content-Type", "application/json")
        .unwrap()
        .with_header("x-goog-user-project", "billing")
        .unwrap()
        .with_body(b"{\"document\":\"private\"}".to_vec())
    }

    #[test]
    fn user_agent_is_name_and_version_only() {
        covers!("SEC-026");
        assert_eq!(USER_AGENT, concat!("FireCraft/", env!("CARGO_PKG_VERSION")));
        let version = USER_AGENT.strip_prefix("FireCraft/").unwrap();
        assert!(version.chars().all(|c| c.is_ascii_digit() || c == '.'));
    }

    #[test]
    fn reserved_headers_cannot_be_set() {
        covers!("SEC-026", "SEC-020");
        for name in RESERVED_HEADERS {
            let upper = name.to_ascii_uppercase();
            for spelling in [*name, upper.as_str()] {
                let error = request().with_header(spelling, "x").unwrap_err();
                assert_eq!(error.category(), Category::InvalidInput);
                assert_eq!(error.code().as_str(), "http.header_reserved", "{spelling}");
            }
        }
    }

    #[test]
    fn malformed_headers_are_refused() {
        covers!("SEC-020");
        for (name, value) in [
            ("", "x"),
            ("bad name", "x"),
            ("bad:name", "x"),
            ("x", "a\r\nhost: evil.example"),
            ("x", "a\nb"),
            ("x", "a\0b"),
            ("caf\u{e9}", "x"),
        ] {
            assert!(Header::new(name, value).is_err(), "{name:?} {value:?}");
        }
    }

    #[test]
    fn debug_form_hides_credentials_paths_and_bodies() {
        covers!("SEC-040", "SEC-041");
        let shown = format!("{:?}", request());
        assert!(!shown.contains("ya29"), "{shown}");
        assert!(!shown.contains("secret-project"), "{shown}");
        assert!(!shown.contains("private"), "{shown}");
        assert!(!shown.contains("billing"), "{shown}");
        assert!(shown.contains("authorization"));
        assert!(shown.contains("https://firestore.googleapis.com"));
    }

    #[test]
    fn following_a_cross_origin_redirect_drops_credentials() {
        covers!("SEC-023");
        let original = request();
        let redirect = EgressPolicy::fixed()
            .redirect(original.url(), 307, "https://storage.googleapis.com/x")
            .unwrap();
        let next = original.follow(&redirect);
        assert_eq!(next.url().as_str(), "https://storage.googleapis.com/x");
        assert!(next.headers().iter().all(|h| !h.is_credential()));
        assert!(
            next.headers()
                .iter()
                .any(|h| h.name() == "x-goog-user-project")
        );
        assert_eq!(next.method(), Method::Post);
        assert_eq!(next.body(), original.body());
        for name in CREDENTIAL_HEADERS {
            assert!(next.headers().iter().all(|h| h.name() != *name));
        }
    }

    #[test]
    fn following_a_same_origin_see_other_keeps_credentials_and_drops_the_body() {
        covers!("SEC-023");
        let original = request();
        let redirect = EgressPolicy::fixed()
            .redirect(original.url(), 303, "/v1/other")
            .unwrap();
        let next = original.follow(&redirect);
        assert_eq!(next.method(), Method::Get);
        assert!(next.body().is_empty());
        assert!(next.headers().iter().any(|h| h.name() == "authorization"));
        assert!(next.headers().iter().all(|h| h.name() != "content-type"));
    }
}
