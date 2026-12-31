//! The `HttpClient` port: the only way any crate sends a request to another machine (ARC-021).

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use firecraft_model::secret::erase;
use firecraft_model::{Category, Error, ErrorCode, MonotonicTime, SecretBytes, error_code};
use url::Url;

use crate::egress::{Destination, DestinationClass, EgressPolicy, EgressRefusal, Redirect};
use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

pub mod scope;

pub use scope::{
    BUCKET_OUTSIDE_SCOPE, INSTANCE_OUTSIDE_SCOPE, PROJECT_OUTSIDE_SCOPE, ResourceScope,
};

/// The only client identification FireCraft sends (SEC-026): `FireCraft/<version>`.
pub const USER_AGENT: &str = concat!("FireCraft/", env!("CARGO_PKG_VERSION"));

/// Header names a caller may not set (SEC-026, SEC-020). Each belongs to the HTTP stack or the
/// browser, not to a request FireCraft builds:
///
/// - `user-agent` is set by the adapter to [`USER_AGENT`], the only identification sent;
/// - `referer`, `origin`, `forwarded` and `via`, with every `x-forwarded-*` name
///   ([`RESERVED_HEADER_PREFIXES`]), would identify the user, the device or a network path;
/// - `cookie` and `proxy-authorization` are credentials FireCraft never holds;
/// - `host` and the framing and connection headers decide where a request goes and how it is
///   read: a caller-chosen `host` would let a request name one host and reach another.
pub const RESERVED_HEADERS: &[&str] = &[
    "host",
    "user-agent",
    "referer",
    "origin",
    "cookie",
    "proxy-authorization",
    "forwarded",
    "via",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "trailer",
    "keep-alive",
    "proxy-connection",
    "expect",
];

/// Prefixes of header names a caller may not set: proxies use them to name the client.
pub const RESERVED_HEADER_PREFIXES: &[&str] = &["x-forwarded-"];

/// Header names that carry a credential or a secret key. Their values are marked sensitive in the
/// HTTP stack, so that its own `Debug` never shows them (SEC-040). A redirect to another origin
/// drops them, as it drops every header outside [`CROSS_ORIGIN_HEADERS`] (SEC-023).
///
/// - `authorization`: the OAuth access token or ID token (SEC-024);
/// - `x-goog-api-key`: an API key;
/// - `x-goog-iam-authorization-token`: an IAM token, the older form of `authorization` that some
///   Google APIs still accept;
/// - `x-firebase-appcheck`: an App Check token;
/// - `x-goog-encryption-key` and `x-goog-copy-source-encryption-key`: Cloud Storage
///   customer-supplied encryption keys;
/// - `cookie` and `proxy-authorization`: refused as request headers ([`RESERVED_HEADERS`]), listed
///   so that the rule holds should either ever be allowed.
///
/// `x-goog-user-project` names a project rather than granting access: it is not listed, but a
/// cross-origin redirect drops it all the same.
pub const CREDENTIAL_HEADERS: &[&str] = &[
    "authorization",
    "x-goog-api-key",
    "x-goog-iam-authorization-token",
    "x-firebase-appcheck",
    "x-goog-encryption-key",
    "x-goog-copy-source-encryption-key",
    "cookie",
    "proxy-authorization",
];

/// The only caller headers that go with a request to another origin after a redirect, besides the
/// adapter's own `user-agent`. They describe what the caller wants back and carry nothing about
/// the user or the project; every other header is dropped, so a credential header that nobody
/// thought to list can never leak (SEC-023).
pub const CROSS_ORIGIN_HEADERS: &[&str] = &[
    "accept",
    "accept-language",
    "range",
    "if-none-match",
    "if-modified-since",
];

/// Query parameter names that carry a credential: `access_token`, `token` and `id_token` hold an
/// OAuth or ID token, `key` an API key, and `auth` the Realtime Database's token parameter
/// (KC-060, KC-167), which RT-121 forbids as well. `refresh_token`, `client_secret` and
/// `code_verifier` belong to a Google sign-in, which sends them in a form body only (CON-131). A
/// token goes only in the `Authorization` header (SEC-024), and no requirement allows one of
/// these in a URL, so a request whose URL holds one, in any letter case and however it is
/// percent-encoded, cannot be built.
pub const CREDENTIAL_QUERY_PARAMETERS: &[&str] = &[
    "access_token",
    "key",
    "token",
    "id_token",
    "auth",
    "refresh_token",
    "client_secret",
    "code_verifier",
];

/// The most redirects one request follows. Google's REST APIs do not redirect in normal use; a
/// longer chain is a loop or an attack, and the caller gets the last redirect unfollowed.
pub const MAX_REDIRECTS: u8 = 5;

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
/// promise UTF-8. Every value is held in a buffer that erases itself (SEC-005), so that a header
/// that carries a credential leaves nothing behind when the request is dropped; a header cannot be
/// cloned by accident ([`Header::duplicate`] is the explicit copy).
pub struct Header {
    name: String,
    value: SecretBytes,
}

impl Header {
    /// A header, after checking it against the HTTP field grammar: the name is a token, and the
    /// value holds no control character other than a tab. A line break could split the value into
    /// two headers; NUL and the other control characters are refused by the HTTP stacks, and
    /// refusing them here makes the desktop and the browser agree.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `http.header_invalid`.
    pub fn new(name: &str, value: impl Into<Vec<u8>>) -> Result<Self, Error> {
        Self::secret(name, SecretBytes::new(value.into()))
    }

    /// A header whose value is a secret, such as `Authorization: Bearer …`, taken without a copy.
    /// A value that is refused is erased with the error.
    ///
    /// # Errors
    ///
    /// As [`Header::new`].
    pub fn secret(name: &str, value: SecretBytes) -> Result<Self, Error> {
        let name_ok = !name.is_empty() && name.bytes().all(is_token_byte);
        let value_ok = value
            .expose()
            .iter()
            .all(|b| *b == b'\t' || (*b >= 0x20 && *b != 0x7f));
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
        self.value.expose()
    }

    /// A copy of the header, its value in a buffer that erases itself in turn. Every call is a
    /// place where a header, possibly a credential, is duplicated on purpose.
    #[must_use]
    pub fn duplicate(&self) -> Self {
        Self {
            name: self.name.clone(),
            value: self.value.duplicate(),
        }
    }

    /// Whether the header carries a credential (see [`CREDENTIAL_HEADERS`]).
    #[must_use]
    pub fn is_credential(&self) -> bool {
        CREDENTIAL_HEADERS.contains(&self.name.as_str())
    }

    /// Whether a caller may not set this header (see [`RESERVED_HEADERS`]).
    #[must_use]
    pub fn is_reserved(&self) -> bool {
        RESERVED_HEADERS.contains(&self.name.as_str())
            || RESERVED_HEADER_PREFIXES
                .iter()
                .any(|prefix| self.name.starts_with(prefix))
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
///
/// Two rules are part of the type, so that no request can break them:
///
/// - it carries a [`DestinationClass`] (ARC-093, SEC-054), given to its one constructor, and
///   [`admit`] refuses it for a host of another class;
/// - its URL holds no credential parameter ([`CREDENTIAL_QUERY_PARAMETERS`], SEC-024), neither
///   when it is built nor after a redirect.
///
/// Its header values and its body are held in buffers that erase themselves (SEC-005): a secret
/// is given as [`SecretBytes`] ([`HttpRequest::with_secret_header`],
/// [`HttpRequest::with_secret_body`]) and taken without a copy. A request cannot be cloned:
/// [`HttpRequest::follow`] consumes it, and [`HttpRequest::duplicate`] is the one, explicit way to
/// copy it, every copy erasing itself in turn.
///
/// Two marks let the retry discipline of ARC-052 see through the layers that wait before a
/// request leaves (the connection's gate, the token client), which hand the request on unchanged:
/// [`Departures`], which counts the sends of the request, and [`RetryCutoff`], the latest moment
/// the retry after a token renewal of a request that changes remote data may start. Neither is
/// sent; copies share the first and keep the second.
///
/// A request made with a connection's credential carries the connection's [`ResourceScope`]
/// (SEC-027), set by the token client in the step that attaches the credential; [`admit`] refuses
/// the request, and every redirect hop of it that still carries the credential, outside that
/// scope. Copies and hops keep it.
pub struct HttpRequest {
    class: DestinationClass,
    method: Method,
    url: Url,
    headers: Vec<Header>,
    body: SecretBytes,
    redirects: u8,
    departures: Option<Departures>,
    retry_cutoff: Option<RetryCutoff>,
    scope: Option<Arc<ResourceScope>>,
}

impl HttpRequest {
    /// A request of `class`, with no headers and an empty body.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `http.credential_in_url` when the URL's query holds a parameter
    /// of [`CREDENTIAL_QUERY_PARAMETERS`]. Neither the name nor the value is in the error.
    pub fn new(class: DestinationClass, method: Method, url: Url) -> Result<Self, Error> {
        refuse_credential_parameters(&url)?;
        Ok(Self {
            class,
            method,
            url,
            headers: Vec::new(),
            body: SecretBytes::new(Vec::new()),
            redirects: 0,
            departures: None,
            retry_cutoff: None,
            scope: None,
        })
    }

    /// A copy of the request, headers and body included, each in a buffer that erases itself.
    /// Every call is a place where a request, and the credentials it may carry, is copied on
    /// purpose: a caller that may follow a redirect keeps one to follow.
    #[must_use]
    pub fn duplicate(&self) -> Self {
        Self {
            class: self.class,
            method: self.method,
            url: self.url.clone(),
            headers: self.headers.iter().map(Header::duplicate).collect(),
            body: self.body.duplicate(),
            redirects: self.redirects,
            departures: self.departures.clone(),
            retry_cutoff: self.retry_cutoff,
            scope: self.scope.clone(),
        }
    }

    /// The same request, limited to what `scope` admits (SEC-027): [`admit`] refuses it, and
    /// every redirect hop of it that still carries a credential, outside the scope. A scope given
    /// earlier is replaced: the token
    /// client sets the connection's own in the step that attaches its credential, whatever a
    /// caller set before.
    #[must_use]
    pub fn with_scope(mut self, scope: Arc<ResourceScope>) -> Self {
        self.scope = Some(scope);
        self
    }

    /// The scope the request is limited to; `None` for a request that carries no connection's
    /// credential.
    #[must_use]
    pub fn scope(&self) -> Option<&ResourceScope> {
        self.scope.as_deref()
    }

    /// The same request, its sends counted by `departures` (ARC-052): every copy made with
    /// [`HttpRequest::duplicate`] and every hop of [`HttpRequest::follow`] counts into it, and
    /// [`admit`] counts a send each time it admits one.
    #[must_use]
    pub fn with_departures(mut self, departures: Departures) -> Self {
        self.departures = Some(departures);
        self
    }

    /// What counts the request's sends, if anything does.
    #[must_use]
    pub const fn departures(&self) -> Option<&Departures> {
        self.departures.as_ref()
    }

    /// The same request, marked as one that changes remote data whose retry after a token
    /// renewal (CON-052) starts no later than `cutoff` (ARC-052).
    #[must_use]
    pub const fn with_retry_cutoff(mut self, cutoff: RetryCutoff) -> Self {
        self.retry_cutoff = Some(cutoff);
        self
    }

    /// The latest moment the retry after a token renewal may start, for a request that changes
    /// remote data; `None` for every other request, whose retry has no such limit.
    #[must_use]
    pub const fn retry_cutoff(&self) -> Option<RetryCutoff> {
        self.retry_cutoff
    }

    /// The destination class the request was made for.
    #[must_use]
    pub const fn class(&self) -> DestinationClass {
        self.class
    }

    /// Adds a header. The rules hold for every adapter, the browser's included, because they are
    /// checked here, before any adapter sees the request.
    ///
    /// # Errors
    ///
    /// `InvalidInput`, with no part of the name or value in the error: `http.header_invalid` for
    /// a name or value outside the HTTP grammar, `http.header_reserved` for a name a caller may
    /// not set ([`RESERVED_HEADERS`], [`RESERVED_HEADER_PREFIXES`]), and `http.header_repeated`
    /// for a second header of the same name. FireCraft builds no request that repeats a header:
    /// a second `authorization` would leave which credential counts to the server, and a list
    /// goes in one comma-separated value.
    pub fn with_header(self, name: &str, value: impl Into<Vec<u8>>) -> Result<Self, Error> {
        self.with_secret_header(name, SecretBytes::new(value.into()))
    }

    /// Adds a header whose value is a secret, such as the `Authorization` value of an access
    /// token, taken without a copy and held in memory that erases itself (SEC-005).
    ///
    /// # Errors
    ///
    /// As [`HttpRequest::with_header`]; a refused value is erased with the error.
    pub fn with_secret_header(mut self, name: &str, value: SecretBytes) -> Result<Self, Error> {
        let header = Header::secret(name, value)?;
        if header.is_reserved() {
            return Err(Error::new(
                Category::InvalidInput,
                error_code!("http.header_reserved"),
            ));
        }
        if self.headers.iter().any(|known| known.name == header.name) {
            return Err(Error::new(
                Category::InvalidInput,
                error_code!("http.header_repeated"),
            ));
        }
        self.headers.push(header);
        Ok(self)
    }

    /// Sets the body.
    #[must_use]
    pub fn with_body(self, body: Vec<u8>) -> Self {
        self.with_secret_body(SecretBytes::new(body))
    }

    /// Sets a body that is a secret, such as the form body that carries a signed assertion,
    /// taken without a copy and held in memory that erases itself (SEC-005).
    #[must_use]
    pub fn with_secret_body(mut self, body: SecretBytes) -> Self {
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
        self.body.expose()
    }

    /// The request to send to a redirect's target (SEC-023), made from this one without copying
    /// its headers or its body. Get `redirect` from
    /// [`EgressPolicy::redirect`] for this request's URL; this method then decides from the two
    /// URLs alone, and trusts nothing else:
    ///
    /// - **Same origin** (scheme, host and port): the request goes on with its headers. A 303
    ///   becomes a `GET` without a body (a `HEAD` stays a `HEAD`), as does a `POST` under 301 or
    ///   302; 307 and 308 keep the method and the body. A request that loses its body loses its
    ///   `content-*` headers too. A request that changes remote data (one with a
    ///   [`HttpRequest::retry_cutoff`]) is not followed where it would lose its method or its body:
    ///   the answer to what is left of it says nothing of the change.
    /// - **Another origin**: only a `GET` or `HEAD` without a body is followed, whatever the
    ///   status, and it takes only the headers of [`CROSS_ORIGIN_HEADERS`]. A body can hold a
    ///   refresh token or a client secret, and a header nobody listed can hold a credential, so
    ///   neither ever reaches another origin.
    ///
    /// The policy has already refused a target outside the allow list, a downgrade to HTTP and a
    /// change of destination class. A chain is bounded by [`MAX_REDIRECTS`], and each hop is
    /// decided afresh against the request as the previous hop left it, so a header dropped once
    /// never comes back.
    ///
    /// # Errors
    ///
    /// `InvalidInput`, and the redirect is not followed: `http.credential_in_url` when the target
    /// names a credential parameter (SEC-024), `http.redirect_not_for_request` when
    /// `redirect` was decided for another URL, `egress.redirect_downgrade` from HTTPS to HTTP,
    /// `http.redirect_limit` past [`MAX_REDIRECTS`], `http.redirect_unsafe_cross_origin` for
    /// a request to another origin that is not a `GET` or `HEAD` without a body, and
    /// `http.redirect_drops_change` for a change that the redirect would make a `GET`.
    pub fn follow(self, redirect: &Redirect) -> Result<Self, Error> {
        let target = redirect.target();
        refuse_credential_parameters(target)?;
        if *redirect.from_url() != self.url {
            return Err(refuse_redirect(error_code!(
                "http.redirect_not_for_request"
            )));
        }
        if self.url.scheme() == "https" && target.scheme() != "https" {
            return Err(EgressRefusal::RedirectDowngrade.into());
        }
        let redirects = self
            .redirects
            .checked_add(1)
            .filter(|count| *count <= MAX_REDIRECTS)
            .ok_or_else(|| refuse_redirect(error_code!("http.redirect_limit")))?;
        if self.url.origin() != target.origin() {
            let safe = matches!(self.method, Method::Get | Method::Head) && self.body.is_empty();
            if !safe {
                return Err(refuse_redirect(error_code!(
                    "http.redirect_unsafe_cross_origin"
                )));
            }
            return Ok(Self {
                class: self.class,
                method: self.method,
                url: target.clone(),
                headers: self
                    .headers
                    .into_iter()
                    .filter(|header| CROSS_ORIGIN_HEADERS.contains(&header.name()))
                    .collect(),
                body: SecretBytes::new(Vec::new()),
                redirects,
                departures: self.departures,
                retry_cutoff: self.retry_cutoff,
                scope: self.scope,
            });
        }
        let becomes_get = match redirect.status() {
            303 => self.method != Method::Head,
            301 | 302 => self.method == Method::Post,
            _ => false,
        };
        if becomes_get && self.retry_cutoff.is_some() {
            return Err(refuse_redirect(error_code!("http.redirect_drops_change")));
        }
        let mut next = self;
        next.url = target.clone();
        next.redirects = redirects;
        if becomes_get {
            next.method = Method::Get;
            next.body = SecretBytes::new(Vec::new());
            next.headers
                .retain(|header| !header.name().starts_with("content-"));
        }
        Ok(next)
    }
}

fn refuse_redirect(code: ErrorCode) -> Error {
    Error::new(Category::InvalidInput, code)
}

/// A request that was given up before it left was handed to an adapter after all: it is not
/// sent (ARC-052, ARC-037).
pub const REQUEST_WITHDRAWN: ErrorCode = error_code!("network.request_withdrawn");

/// How many times a request has left for the network, how many of those sends were answered
/// and the answer used up before the request was handed back, and whether the request was
/// withdrawn (ARC-052).
///
/// A request leaves when an adapter's [`admit`] admits it: the moment before a name is looked up
/// or a connection opened, so that everything after it, connecting included, belongs to the
/// attempt. Until then the request is only waiting (for its place in the connection's gate, for a
/// token), and dropping it sends nothing. The token client marks a send answered when it has read
/// a rejection and sends the request again after a renewal (CON-052), so that the time between
/// the two is counted as neither send's. Clones share the counts.
///
/// A caller that gives a request up while no send of it is out (its start deadline passed, the
/// user cancelled) [withdraws](Departures::withdraw) it. Leaving and being withdrawn exclude each
/// other: both are one change of the same word, so a withdrawal fails when a send was admitted
/// first, and [`admit`] refuses a request withdrawn first with [`REQUEST_WITHDRAWN`]. "Nothing was
/// sent" then holds whichever task the adapter admits on and however late it does.
#[derive(Clone, Default)]
pub struct Departures(Arc<AtomicU64>);

/// The word of [`Departures`]: the sends in the low 31 bits, the answered sends in the 31 above
/// them, and the withdrawal in the top bit.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Counts {
    sent: u32,
    answered: u32,
    withdrawn: bool,
}

impl Counts {
    /// The largest count the word holds; a count stops there.
    const MAX: u32 = (1 << 31) - 1;
    const WITHDRAWN: u64 = 1 << 63;

    const fn read(word: u64) -> Self {
        // Each count is masked to its 31 bits, so the casts lose nothing.
        #[allow(
            clippy::cast_possible_truncation,
            reason = "masked to 31 bits just before"
        )]
        Self {
            sent: (word & Self::MAX as u64) as u32,
            answered: ((word >> 31) & Self::MAX as u64) as u32,
            withdrawn: word & Self::WITHDRAWN != 0,
        }
    }

    const fn word(self) -> u64 {
        let withdrawn = if self.withdrawn { Self::WITHDRAWN } else { 0 };
        (self.sent as u64 & Self::MAX as u64)
            | ((self.answered as u64 & Self::MAX as u64) << 31)
            | withdrawn
    }
}

impl Departures {
    /// Counts that start at zero.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn counts(&self) -> Counts {
        Counts::read(self.0.load(Ordering::SeqCst))
    }

    /// Changes the word in one step when `change` gives a new value; false when it gave none.
    fn update(&self, change: impl Fn(Counts) -> Option<Counts>) -> bool {
        self.0
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |word| {
                change(Counts::read(word)).map(Counts::word)
            })
            .is_ok()
    }

    /// How many sends were admitted.
    #[must_use]
    pub fn sent(&self) -> u32 {
        self.counts().sent
    }

    /// How many sends were answered and their answers used up by the layer that sends again.
    #[must_use]
    pub fn answered(&self) -> u32 {
        self.counts().answered
    }

    /// Whether a send is out: admitted and not yet marked answered.
    #[must_use]
    pub fn in_flight(&self) -> bool {
        let counts = self.counts();
        counts.sent > counts.answered
    }

    /// Whether the request was withdrawn: no send of it is admitted any more.
    #[must_use]
    pub fn withdrawn(&self) -> bool {
        self.counts().withdrawn
    }

    /// Marks the latest send answered: its answer was read by the layer that sends again.
    pub fn mark_answered(&self) {
        // Never more answers than sends.
        let _ = self.update(|counts| {
            (counts.answered < counts.sent).then(|| Counts {
                answered: counts.answered.saturating_add(1),
                ..counts
            })
        });
    }

    /// Gives the request up: from now on [`admit`] refuses it. True when it was withdrawn, or
    /// had been; false when a send of it is out, admitted before this call, which then stands:
    /// the caller treats the request as one that left.
    #[must_use]
    pub fn withdraw(&self) -> bool {
        self.withdrawn()
            || self.update(|counts| {
                (counts.sent == counts.answered).then_some(Counts {
                    withdrawn: true,
                    ..counts
                })
            })
    }

    /// Counts a send, unless the request was withdrawn.
    fn mark_sent(&self) -> Result<(), Error> {
        let admitted = self.update(|counts| {
            (!counts.withdrawn).then(|| Counts {
                sent: counts.sent.saturating_add(1).min(Counts::MAX),
                ..counts
            })
        });
        if admitted {
            Ok(())
        } else {
            Err(Error::new(Category::Cancelled, REQUEST_WITHDRAWN))
        }
    }
}

/// Shows the counts, which say nothing about the request.
impl fmt::Debug for Departures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let counts = self.counts();
        f.debug_struct("Departures")
            .field("sent", &counts.sent)
            .field("answered", &counts.answered)
            .field("withdrawn", &counts.withdrawn)
            .finish()
    }
}

/// The latest moment the retry that follows a token renewal (CON-052) of a request that changes
/// remote data may start: no later than 60 seconds after the request's first attempt started
/// (ARC-052). The token client that renews honours it; when the retry would start later, the
/// request ends with the rejection it got, which wrote nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryCutoff {
    /// This long after the token client first sends the request: the first attempt, whose start
    /// is that send.
    AfterFirstSend(Duration),
    /// At this instant: a later attempt, whose first attempt started earlier.
    At(MonotonicTime),
}

impl RetryCutoff {
    /// The instant, for a request the token client first sent at `first_send`.
    #[must_use]
    pub fn instant(self, first_send: MonotonicTime) -> MonotonicTime {
        match self {
            Self::AfterFirstSend(within) => first_send.saturating_add(within),
            Self::At(at) => at,
        }
    }
}

/// SEC-024: no credential travels in a URL. The names are compared after percent-decoding, as
/// the server reads them, and in any letter case. Parameters are separated by `&` and by `;`,
/// which some servers also read as a separator.
fn refuse_credential_parameters(url: &Url) -> Result<(), Error> {
    let named = query_parameter_names(url).any(|name| {
        CREDENTIAL_QUERY_PARAMETERS
            .iter()
            .any(|credential| name.eq_ignore_ascii_case(credential))
    });
    if named {
        return Err(Error::new(
            Category::InvalidInput,
            error_code!("http.credential_in_url"),
        ));
    }
    Ok(())
}

/// The names of the query parameters of `url`, percent-decoded, with `&` and `;` both taken as
/// separators. Values are never read.
pub fn query_parameter_names(url: &Url) -> impl Iterator<Item = String> + '_ {
    url.query()
        .unwrap_or_default()
        .split(';')
        .flat_map(|part| url::form_urlencoded::parse(part.as_bytes()))
        .map(|(name, _)| name.into_owned())
}

/// Shows the method, the scheme, the host in its log form ([`EgressPolicy::host_for_log`]), the
/// header names and the body size. The host's own label, the path and the query may hold
/// identifiers (SEC-041) and header values may hold credentials (SEC-040), so none is shown.
impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("class", &self.class)
            .field("method", &self.method)
            .field("scheme", &self.url.scheme())
            .field("host", &EgressPolicy::host_for_log(&self.url))
            .field("headers", &self.headers)
            .field("body_len", &self.body.len())
            .field("redirects", &self.redirects)
            .finish()
    }
}

/// A response body, read chunk by chunk so that a large download never has to fit in memory.
pub trait BodyStream: MaybeSend {
    /// The next chunk, or `None` at the end of the body. A chunk is never empty.
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>>;
}

/// A response. Redirects are returned as they are, never followed by the adapter: the caller
/// decides with [`EgressPolicy::redirect`] and sends what [`HttpRequest::follow`] returns, or
/// keeps the redirect response when either refuses.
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

    /// The announced length of the body (`content-length`), when the header is present and a
    /// number.
    #[must_use]
    pub fn content_length(&self) -> Option<u64> {
        self.header("content-length")
            .and_then(|value| std::str::from_utf8(value).ok())
            .and_then(|value| value.trim().parse().ok())
    }

    /// Reads the whole body, refusing more than `limit` bytes so that a hostile or broken server
    /// cannot exhaust memory (ARC-004, SEC-061). Every parser of an answer reads it through this
    /// method or [`HttpResponse::read_secret`], with the limit of its kind of answer ([`limits`]).
    /// A body announced as longer than the limit is refused before a byte of it is read.
    ///
    /// # Errors
    ///
    /// The stream's error, or `InvalidInput` with code `http.body_too_large` and the limit as a
    /// fact.
    pub async fn read_to_end(mut self, limit: usize) -> Result<Vec<u8>, Error> {
        self.refuse_announced_over(limit)?;
        let mut body = Vec::new();
        while let Some(chunk) = self.body.next_chunk().await? {
            if chunk.len() > limit.saturating_sub(body.len()) {
                return Err(too_large(limit));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// Reads a body that is a secret, such as a token answer, into one buffer that erases itself
    /// (SEC-005): it is allocated once with room for `limit` bytes and never grows, so no copy of
    /// the secret is left in memory a growing buffer freed. Each chunk the stream gave is erased
    /// as soon as it is copied. The limits are those of [`HttpResponse::read_to_end`].
    ///
    /// # Errors
    ///
    /// As [`HttpResponse::read_to_end`]; what was read is erased with the error.
    pub async fn read_secret(mut self, limit: usize) -> Result<SecretBytes, Error> {
        self.refuse_announced_over(limit)?;
        let mut body = SecretBytes::with_capacity(limit);
        while let Some(mut chunk) = self.body.next_chunk().await? {
            let fits = chunk.len() <= limit.saturating_sub(body.len())
                && body.extend_within_capacity(&chunk);
            erase(&mut chunk);
            if !fits {
                return Err(too_large(limit));
            }
        }
        Ok(body)
    }

    fn refuse_announced_over(&self, limit: usize) -> Result<(), Error> {
        if self
            .content_length()
            .is_some_and(|announced| u64::try_from(limit).is_ok_and(|limit| announced > limit))
        {
            return Err(too_large(limit));
        }
        Ok(())
    }
}

fn too_large(limit: usize) -> Error {
    Error::new(Category::InvalidInput, error_code!("http.body_too_large"))
        .with_fact(firecraft_model::text!("limit"), limit)
}

/// The limits of SEC-061 for the answers M1 reads, in bytes, for [`HttpResponse::read_to_end`].
pub mod limits {
    /// An answer of the token endpoint or of the token-information endpoint: 64 KiB.
    pub const TOKEN_ANSWER: usize = 64 * 1024;
    /// An answer to a discovery or connection probe (the Emulator Hub, the Emulator UI, and the
    /// project and resource listings of the connection test): 1 MiB. A Google API error answer
    /// to such a request is read with the same limit.
    pub const PROBE_ANSWER: usize = 1024 * 1024;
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
/// The resource set of SEC-027 narrows the policy per connection: it arrives on the request
/// ([`HttpRequest::scope`]) and is judged by [`admit`], so no adapter changes for it.
pub trait HttpClient: MaybeSend + MaybeSync {
    /// Sends `request` and returns the response once its headers have arrived.
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>>;
}

/// The check every `HttpClient` runs first: the request's URL against `policy`, then the class of
/// the host against the class the request carries (ARC-093, SEC-054), then, for a request made
/// with a connection's credential (one that carries its scope and a header of
/// [`CREDENTIAL_HEADERS`]), the URL against the connection's [`ResourceScope`] (SEC-027); a
/// request to a real project that carries such a header and no scope is judged by
/// [`ResourceScope::account`].
/// It reads only the request,
/// so it runs before any name is looked up. A request it admits has left: its [`Departures`], if
/// it has any, count one more send (ARC-052), so an adapter calls it once per send, when it
/// begins to send, and nothing else calls it before the request is handed to an adapter. A
/// request whose [`Departures`] were withdrawn is refused in the same step, and the adapter sends
/// nothing.
///
/// # Errors
///
/// The policy's refusal, as an `InvalidInput` error; `egress.class_mismatch` for a host of
/// another class; the scope's refusal, an `InvalidInput` error with
/// [`PROJECT_OUTSIDE_SCOPE`], [`INSTANCE_OUTSIDE_SCOPE`] or [`BUCKET_OUTSIDE_SCOPE`];
/// [`REQUEST_WITHDRAWN`], of the category `Cancelled`, for a request given up before it left.
pub fn admit(policy: &EgressPolicy, request: &HttpRequest) -> Result<Destination, Error> {
    let destination = policy.check(request.url()).map_err(Error::from)?;
    if destination.class() != request.class() {
        return Err(EgressRefusal::ClassMismatch.into());
    }
    // A request made with the connection's credential is judged by its scope. A hop to another
    // origin no longer carries the credential (SEC-023), and is judged as any other request. A
    // credential that goes to a real project without a scope reaches no project, instance or
    // bucket: it is judged as a request made before a project is chosen.
    if request.headers.iter().any(Header::is_credential) {
        match &request.scope {
            Some(scope) => scope.check(request.url())?,
            None if request.class() == DestinationClass::RealProject => {
                ResourceScope::account().check(request.url())?;
            }
            None => {}
        }
    }
    if let Some(departures) = &request.departures {
        departures.mark_sent()?;
    }
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::{
        CREDENTIAL_HEADERS, CREDENTIAL_QUERY_PARAMETERS, CROSS_ORIGIN_HEADERS, Header, HttpRequest,
        MAX_REDIRECTS, Method, RESERVED_HEADERS, USER_AGENT, admit,
    };
    use crate::egress::{DestinationClass, EgressPolicy};
    use firecraft_model::{Category, Error, SecretBytes};
    use firecraft_testkit::covers;
    use url::Url;

    /// A value that stands for a secret, built at run time so that no literal looks like one.
    fn synthetic(kind: &str) -> String {
        format!("synthetic-{kind}")
    }

    /// A request of the class the policy gives its URL, so that `admit` would accept it.
    fn to(method: Method, url: Url) -> HttpRequest {
        let class = EgressPolicy::fixed()
            .check(&url)
            .map_or(DestinationClass::RealProject, |d| d.class());
        HttpRequest::new(class, method, url).unwrap()
    }

    fn request() -> HttpRequest {
        to(
            Method::Post,
            Url::parse("https://firestore.googleapis.com/v1/projects/secret-project").unwrap(),
        )
        .with_header("Authorization", format!("Bearer {}", synthetic("access")))
        .unwrap()
        .with_header("Content-Type", "application/json")
        .unwrap()
        .with_header("x-goog-user-project", "billing")
        .unwrap()
        .with_body(b"{\"document\":\"private\"}".to_vec())
    }

    /// A `GET` carrying every kind of header: credentials, a project, and the harmless ones.
    fn get_with_everything(url: &str) -> HttpRequest {
        let mut request = to(Method::Get, Url::parse(url).unwrap());
        for name in CREDENTIAL_HEADERS
            .iter()
            .filter(|name| !RESERVED_HEADERS.contains(name))
        {
            request = request.with_header(name, synthetic(name)).unwrap();
        }
        for name in CROSS_ORIGIN_HEADERS {
            request = request.with_header(name, "v").unwrap();
        }
        request
            .with_header("x-goog-user-project", "billing")
            .unwrap()
            .with_header("x-made-up-secret", synthetic("unlisted"))
            .unwrap()
    }

    fn follow(request: &HttpRequest, status: u16, location: &str) -> Result<HttpRequest, Error> {
        let redirect = EgressPolicy::fixed()
            .redirect(request.url(), status, location)
            .map_err(Error::from)?;
        request.duplicate().follow(&redirect)
    }

    fn names(request: &HttpRequest) -> Vec<&str> {
        request.headers().iter().map(Header::name).collect()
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
        let mut names: Vec<String> = RESERVED_HEADERS.iter().map(|n| (*n).to_owned()).collect();
        names.extend(
            [
                "x-forwarded-for",
                "x-forwarded-host",
                "x-forwarded-proto",
                "X-Forwarded-Anything",
            ]
            .map(String::from),
        );
        for name in [
            "host",
            "user-agent",
            "referer",
            "origin",
            "cookie",
            "proxy-authorization",
            "forwarded",
            "content-length",
            "transfer-encoding",
            "connection",
            "upgrade",
            "te",
            "trailer",
            "keep-alive",
            "proxy-connection",
        ] {
            assert!(RESERVED_HEADERS.contains(&name), "{name}");
        }
        for name in &names {
            let upper = name.to_ascii_uppercase();
            for spelling in [name.as_str(), upper.as_str()] {
                let error = request().with_header(spelling, "x").unwrap_err();
                assert_eq!(error.category(), Category::InvalidInput);
                assert_eq!(error.code().as_str(), "http.header_reserved", "{spelling}");
                assert!(error.facts().is_empty());
            }
        }
    }

    /// Two `Authorization` headers, and identifying headers.
    #[test]
    fn identifying_and_repeated_headers_are_refused() {
        covers!("SEC-026");
        for name in ["referer", "origin", "x-forwarded-for", "forwarded", "via"] {
            assert!(request().with_header(name, "x").is_err(), "{name}");
        }
        for name in [
            "authorization",
            "AUTHORIZATION",
            "content-type",
            "x-goog-user-project",
        ] {
            let error = request().with_header(name, "second").unwrap_err();
            assert_eq!(error.category(), Category::InvalidInput);
            assert_eq!(error.code().as_str(), "http.header_repeated", "{name}");
            assert!(error.facts().is_empty());
        }
    }

    #[test]
    fn malformed_headers_are_refused() {
        covers!("SEC-020");
        for (name, value) in [
            ("", "x"),
            ("bad name", "x"),
            ("bad:name", "x"),
            ("bad\nname", "x"),
            ("bad\0name", "x"),
            ("x", "a\r\nhost: evil.example"),
            ("x", "a\rb"),
            ("x", "a\nb"),
            ("x", "a\0b"),
            ("x", "a\u{1}b"),
            ("x", "a\u{1b}b"),
            ("x", "a\u{7f}b"),
            ("caf\u{e9}", "x"),
        ] {
            let error = Header::new(name, value).unwrap_err();
            assert_eq!(
                error.code().as_str(),
                "http.header_invalid",
                "{name:?} {value:?}"
            );
            assert!(error.facts().is_empty());
            assert!(request().with_header(name, value).is_err());
        }
        // A tab, a space and bytes above ASCII are allowed in a value by the HTTP grammar.
        assert!(Header::new("x", "a\tb c").is_ok());
        assert!(Header::new("x", vec![b'a', 0x80, 0xff]).is_ok());
    }

    /// The reviewer's finding M3: Google's other credential headers.
    #[test]
    fn google_credential_headers_are_credentials() {
        covers!("SEC-040", "SEC-023");
        for name in [
            "authorization",
            "x-goog-api-key",
            "x-goog-iam-authorization-token",
            "x-firebase-appcheck",
            "x-goog-encryption-key",
            "x-goog-copy-source-encryption-key",
        ] {
            assert!(Header::new(name, "v").unwrap().is_credential(), "{name}");
        }
        for name in ["x-goog-user-project", "content-type", "accept"] {
            assert!(!Header::new(name, "v").unwrap().is_credential(), "{name}");
        }
    }

    #[test]
    fn debug_form_hides_credentials_paths_bodies_and_project_names() {
        covers!("SEC-040", "SEC-041");
        let shown = format!("{:?}", request());
        let token = synthetic("access");
        assert!(!shown.contains(&token), "{shown}");
        assert!(!shown.contains("secret-project"), "{shown}");
        assert!(!shown.contains("private"), "{shown}");
        assert!(!shown.contains("billing"), "{shown}");
        assert!(shown.contains("authorization"));
        assert!(shown.contains("firestore.googleapis.com"));
        // A Realtime Database host names the project: only the wildcard is shown.
        let rtdb = to(
            Method::Get,
            Url::parse("https://wombat-ledger-5150-default-rtdb.firebaseio.com/a.json?b=c")
                .unwrap(),
        );
        let shown = format!("{rtdb:?}");
        assert!(!shown.contains("wombat"), "{shown}");
        assert!(!shown.contains("a.json"), "{shown}");
        assert!(shown.contains("*.firebaseio.com"), "{shown}");
    }

    /// The reviewer's finding M1, as pure logic: a `POST` with a secret body and a 307 or 308 to
    /// another allowed origin.
    #[test]
    fn a_cross_origin_redirect_never_resends_a_body() {
        covers!("SEC-023");
        let original = request();
        for status in [301, 302, 303, 307, 308] {
            for location in [
                "https://storage.googleapis.com/x",
                "https://x.firebaseio.com/collect",
            ] {
                let error = follow(&original, status, location).unwrap_err();
                assert_eq!(error.category(), Category::InvalidInput);
                assert_eq!(
                    error.code().as_str(),
                    "http.redirect_unsafe_cross_origin",
                    "{status} {location}"
                );
            }
        }
        // Even a `GET` with a body is not sent on to another origin.
        let get_with_body = to(
            Method::Get,
            Url::parse("https://firestore.googleapis.com/a").unwrap(),
        )
        .with_body(b"x".to_vec());
        assert!(follow(&get_with_body, 302, "https://storage.googleapis.com/b").is_err());
    }

    #[test]
    fn a_cross_origin_redirect_keeps_only_the_listed_headers() {
        covers!("SEC-023");
        for method in [Method::Get, Method::Head] {
            let mut original = get_with_everything("https://firestore.googleapis.com/a");
            original.method = method;
            for status in [301, 302, 303, 307, 308] {
                let next = follow(&original, status, "https://storage.googleapis.com/x").unwrap();
                assert_eq!(next.url().as_str(), "https://storage.googleapis.com/x");
                assert_eq!(next.method(), method, "{status}");
                assert!(next.body().is_empty());
                assert_eq!(names(&next), CROSS_ORIGIN_HEADERS, "{status}");
            }
        }
        // Another port, or `localhost` for `127.0.0.1`, is another origin.
        let original = get_with_everything("http://127.0.0.1:8080/a");
        for location in ["http://127.0.0.1:9090/a", "http://localhost:8080/a"] {
            let next = follow(&original, 307, location).unwrap();
            assert_eq!(names(&next), CROSS_ORIGIN_HEADERS, "{location}");
        }
    }

    #[test]
    fn a_same_origin_redirect_keeps_what_the_status_says() {
        covers!("SEC-023");
        let original = request();
        for (status, method, has_body) in [
            (301, Method::Get, false),
            (302, Method::Get, false),
            (303, Method::Get, false),
            (307, Method::Post, true),
            (308, Method::Post, true),
        ] {
            let next = follow(&original, status, "/v1/other").unwrap();
            assert_eq!(
                next.url().as_str(),
                "https://firestore.googleapis.com/v1/other"
            );
            assert_eq!(next.method(), method, "{status}");
            assert_eq!(!next.body().is_empty(), has_body, "{status}");
            assert!(names(&next).contains(&"authorization"), "{status}");
            assert!(names(&next).contains(&"x-goog-user-project"), "{status}");
            assert_eq!(names(&next).contains(&"content-type"), has_body, "{status}");
        }
        // `PUT` keeps its method under 301 and 302; `HEAD` stays `HEAD` under 303.
        let put = to(Method::Put, original.url().clone()).with_body(b"x".to_vec());
        assert_eq!(follow(&put, 301, "/b").unwrap().method(), Method::Put);
        let head = to(Method::Head, original.url().clone());
        assert_eq!(follow(&head, 303, "/b").unwrap().method(), Method::Head);
        // The default port written out is the same origin.
        let next = follow(&original, 307, "https://FIRESTORE.googleapis.com:443/b").unwrap();
        assert!(names(&next).contains(&"authorization"));
    }

    /// A request that changes remote data is not followed where the redirect would take its method
    /// or its body: the answer to the `GET` that is left would be read as that of the change.
    #[test]
    fn a_change_is_not_followed_where_it_would_become_a_get() {
        covers!("SEC-023");
        use super::RetryCutoff;
        use std::time::Duration;
        let cutoff = RetryCutoff::AfterFirstSend(Duration::from_secs(60));
        let post = || request().with_retry_cutoff(cutoff);
        for status in [301, 302, 303] {
            let error = follow(&post(), status, "/v1/other").unwrap_err();
            assert_eq!(error.category(), Category::InvalidInput);
            assert_eq!(
                error.code().as_str(),
                "http.redirect_drops_change",
                "{status}"
            );
        }
        for status in [307, 308] {
            let next = follow(&post(), status, "/v1/other").unwrap();
            assert_eq!(next.method(), Method::Post, "{status}");
            assert!(!next.body().is_empty(), "{status}");
            assert_eq!(next.retry_cutoff(), Some(cutoff), "{status}");
        }
        // `DELETE` keeps its method under 301 and 302, and loses it under 303.
        let delete = to(Method::Delete, request().url().clone()).with_retry_cutoff(cutoff);
        assert_eq!(follow(&delete, 302, "/b").unwrap().method(), Method::Delete);
        let error = follow(&delete, 303, "/b").unwrap_err();
        assert_eq!(error.code().as_str(), "http.redirect_drops_change");
    }

    /// The reviewer's finding L2: a redirect decided for another URL, or a stale one.
    #[test]
    fn a_redirect_decided_for_another_request_is_refused() {
        covers!("SEC-023");
        let original = request();
        let elsewhere = Url::parse("https://storage.googleapis.com/a").unwrap();
        let redirect = EgressPolicy::fixed()
            .redirect(&elsewhere, 307, "/b")
            .unwrap();
        let error = original.follow(&redirect).unwrap_err();
        assert_eq!(error.code().as_str(), "http.redirect_not_for_request");
        // After a cross-origin hop, a redirect decided for the first URL does not apply to the
        // second request, so the dropped credential cannot come back.
        let first = get_with_everything("https://firestore.googleapis.com/a");
        let back_home = EgressPolicy::fixed()
            .redirect(first.url(), 307, "/b")
            .unwrap();
        let second = follow(&first, 302, "https://storage.googleapis.com/x").unwrap();
        assert!(second.duplicate().follow(&back_home).is_err());
        // And a hop back to the first origin starts from what the second request kept.
        let third = follow(&second, 302, "https://firestore.googleapis.com/c").unwrap();
        assert!(third.headers().iter().all(|h| !h.is_credential()));
    }

    #[test]
    fn a_redirect_chain_is_bounded() {
        covers!("SEC-023");
        let mut request = get_with_everything("http://127.0.0.1:8080/0");
        for hop in 1..=MAX_REDIRECTS {
            request = follow(&request, 307, &format!("/{hop}")).unwrap();
        }
        let error = follow(&request, 307, "/again").unwrap_err();
        assert_eq!(error.code().as_str(), "http.redirect_limit");
    }

    #[test]
    fn a_downgrade_is_never_followed() {
        covers!("SEC-023");
        // The policy refuses this redirect before `follow`, which checks the two URLs again
        // rather than rely on that.
        let original = get_with_everything("https://127.0.0.1:8443/a");
        assert_eq!(
            follow(&original, 302, "http://127.0.0.1:8443/a")
                .unwrap_err()
                .code()
                .as_str(),
            "egress.redirect_downgrade"
        );
    }

    #[test]
    fn a_request_cannot_be_built_with_a_credential_in_its_url() {
        covers!("SEC-024");
        let secret = synthetic("token");
        for name in CREDENTIAL_QUERY_PARAMETERS {
            let upper = name.to_ascii_uppercase();
            for query in [
                format!("{name}={secret}"),
                format!("{upper}={secret}"),
                format!("alt=json&{name}={secret}"),
                (*name).to_owned(),
                format!("{name}="),
            ] {
                let url =
                    Url::parse(&format!("https://firestore.googleapis.com/v1/x?{query}")).unwrap();
                let error =
                    HttpRequest::new(DestinationClass::RealProject, Method::Get, url).unwrap_err();
                assert_eq!(error.category(), Category::InvalidInput, "{query}");
                assert_eq!(error.code().as_str(), "http.credential_in_url", "{query}");
                assert!(error.facts().is_empty());
                let shown = format!("{error} {error:?}");
                assert!(!shown.contains(&secret), "{shown}");
            }
        }
        // The server decodes a percent-encoded name, so the check does too.
        for query in [
            "acc%65ss_token=x",
            "%6Bey=x",
            "id%5Ftoken=x",
            "a=1&tok%65n=x",
        ] {
            let url =
                Url::parse(&format!("https://firestore.googleapis.com/v1/x?{query}")).unwrap();
            assert!(
                HttpRequest::new(DestinationClass::RealProject, Method::Get, url).is_err(),
                "{query}"
            );
        }
        // Names that only contain one of the words, values that do, and the fragment, which is
        // never sent, are not credential parameters.
        for query in [
            "pageToken=abc",
            "nextPageToken=abc",
            "tokens=1",
            "keys=1",
            "authority=1",
            "q=access_token",
            "x=1#access_token=y",
        ] {
            let url =
                Url::parse(&format!("https://firestore.googleapis.com/v1/x?{query}")).unwrap();
            assert!(
                HttpRequest::new(DestinationClass::RealProject, Method::Get, url).is_ok(),
                "{query}"
            );
        }
    }

    #[test]
    fn a_redirect_never_puts_a_credential_into_the_url() {
        covers!("SEC-024");
        let original = get_with_everything("https://firestore.googleapis.com/a");
        for location in [
            "/b?access_token=x",
            "https://storage.googleapis.com/b?key=x",
            "?TOKEN=x",
        ] {
            let error = follow(&original, 307, location).unwrap_err();
            assert_eq!(
                error.code().as_str(),
                "http.credential_in_url",
                "{location}"
            );
        }
    }

    #[test]
    fn a_host_of_another_class_is_refused_before_anything_else() {
        covers!("ARC-093", "SEC-054");
        let policy = EgressPolicy::fixed();
        let urls = [
            (
                "https://oauth2.googleapis.com/tokeninfo",
                DestinationClass::RealProject,
            ),
            (
                "https://db.firebaseio.com/.json",
                DestinationClass::RealProject,
            ),
            ("http://127.0.0.1:8080/", DestinationClass::Emulator),
            ("http://localhost:9099/", DestinationClass::Emulator),
            ("http://[::1]:4400/emulators", DestinationClass::Emulator),
        ];
        let classes = [
            DestinationClass::RealProject,
            DestinationClass::Emulator,
            DestinationClass::Application,
        ];
        for (url, host_class) in urls {
            for class in classes {
                let request =
                    HttpRequest::new(class, Method::Get, Url::parse(url).unwrap()).unwrap();
                let result = admit(&policy, &request);
                if class == host_class {
                    assert_eq!(result.unwrap().class(), class, "{url}");
                } else {
                    let error = result.unwrap_err();
                    assert_eq!(error.category(), Category::InvalidInput);
                    assert_eq!(
                        error.code().as_str(),
                        "egress.class_mismatch",
                        "{url} {class:?}"
                    );
                    assert!(error.facts().is_empty());
                }
            }
        }
        // A host outside the list is refused as such, whatever the class.
        let request = HttpRequest::new(
            DestinationClass::RealProject,
            Method::Get,
            Url::parse("https://evil.example/").unwrap(),
        )
        .unwrap();
        assert_eq!(
            admit(&policy, &request).unwrap_err().code().as_str(),
            "egress.host_not_allowed"
        );
    }

    #[test]
    fn a_redirect_keeps_the_class_of_the_request() {
        covers!("ARC-093", "SEC-023");
        let original = get_with_everything("https://firestore.googleapis.com/a");
        let next = follow(&original, 302, "https://storage.googleapis.com/b").unwrap();
        assert_eq!(next.class(), DestinationClass::RealProject);
        let next = follow(&original, 307, "/c").unwrap();
        assert_eq!(next.class(), DestinationClass::RealProject);
        let shown = format!("{next:?}");
        assert!(shown.contains("RealProject"), "{shown}");
    }

    #[test]
    fn an_announced_body_over_the_limit_is_refused_before_it_is_read() {
        covers!("SEC-061", "ARC-004");
        use crate::fakes::{FakeHttpClient, ScriptedResponse, block_on};
        use crate::http::HttpClient;
        let client = FakeHttpClient::default();
        let url = Url::parse("http://127.0.0.1:9/").unwrap();
        // Announced as over the limit: refused, although the body itself is short.
        client.respond(
            ScriptedResponse::new(200)
                .with_header("content-length", "65537")
                .unwrap()
                .with_chunk("{}"),
        );
        let response = block_on(client.send(to(Method::Get, url.clone())))
            .unwrap()
            .unwrap();
        let error = block_on(response.read_to_end(super::limits::TOKEN_ANSWER))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code().as_str(), "http.body_too_large");
        assert_eq!(
            error.fact("limit").map(|v| v.to_string()),
            Some(String::from("65536"))
        );
        // At the limit exactly: read.
        client.respond(ScriptedResponse::new(200).with_chunk(vec![b'x'; 65_536]));
        let response = block_on(client.send(to(Method::Get, url)))
            .unwrap()
            .unwrap();
        let body = block_on(response.read_to_end(super::limits::TOKEN_ANSWER))
            .unwrap()
            .unwrap();
        assert_eq!(body.len(), 65_536);
        assert_eq!(super::limits::TOKEN_ANSWER, 64 * 1024);
        assert_eq!(super::limits::PROBE_ANSWER, 1024 * 1024);
    }

    /// SEC-024 with `;` as a separator: some servers read it as `&`, so a credential name after
    /// it is refused as well.
    #[test]
    fn a_credential_after_a_semicolon_is_refused_too() {
        covers!("SEC-024");
        for query in [
            "a=1;access_token=x",
            "a=1;KEY=x",
            "token=x;a=1",
            "a=1&b=2;id%5Ftoken=x",
            ";auth",
        ] {
            let url =
                Url::parse(&format!("https://firestore.googleapis.com/v1/x?{query}")).unwrap();
            let error =
                HttpRequest::new(DestinationClass::RealProject, Method::Get, url).unwrap_err();
            assert_eq!(error.code().as_str(), "http.credential_in_url", "{query}");
        }
        let original = get_with_everything("https://firestore.googleapis.com/a");
        let error = follow(&original, 307, "/b?x=1;access_token=y").unwrap_err();
        assert_eq!(error.code().as_str(), "http.credential_in_url");
        // A semicolon inside a value of another parameter is not a credential name.
        let url = Url::parse("https://firestore.googleapis.com/v1/x?q=a;b").unwrap();
        assert!(HttpRequest::new(DestinationClass::RealProject, Method::Get, url).is_ok());
    }

    /// A secret header value and a secret body are taken without a copy: the request holds the
    /// very buffers it was given, which erase themselves (SEC-005).
    #[test]
    fn secrets_are_held_in_the_buffers_they_came_in() {
        covers!("SEC-005");
        let header = SecretBytes::new(format!("Bearer {}", synthetic("access")).into_bytes());
        let header_at = header.expose().as_ptr();
        let body = SecretBytes::new(b"grant_type=x&assertion=synthetic".to_vec());
        let body_at = body.expose().as_ptr();
        let request = to(
            Method::Post,
            Url::parse("https://oauth2.googleapis.com/token").unwrap(),
        )
        .with_secret_header("authorization", header)
        .unwrap()
        .with_secret_body(body);
        assert_eq!(request.headers()[0].value().as_ptr(), header_at);
        assert_eq!(request.body().as_ptr(), body_at);
        // A same-origin redirect moves them on, still without a copy.
        let next = follow_owned(request, 307, "/token2").unwrap();
        assert_eq!(next.headers()[0].value().as_ptr(), header_at);
        assert_eq!(next.body().as_ptr(), body_at);
        // A refused secret header is an error that shows nothing of it.
        let error = to(
            Method::Get,
            Url::parse("https://oauth2.googleapis.com/a").unwrap(),
        )
        .with_secret_header("authorization", SecretBytes::new(b"a\nb".to_vec()))
        .unwrap_err();
        assert_eq!(error.code().as_str(), "http.header_invalid");
        // The explicit copy holds the same bytes in buffers of its own.
        let copy = next.duplicate();
        assert_eq!(copy.body(), next.body());
        assert_ne!(copy.body().as_ptr(), body_at);
        assert_eq!(copy.headers()[0].value(), next.headers()[0].value());
    }

    fn follow_owned(
        request: HttpRequest,
        status: u16,
        location: &str,
    ) -> Result<HttpRequest, Error> {
        let redirect = EgressPolicy::fixed()
            .redirect(request.url(), status, location)
            .map_err(Error::from)?;
        request.follow(&redirect)
    }

    /// A secret answer is read into one buffer of the caller's limit that never grows, and the
    /// limits of SEC-061 hold for it as for `read_to_end`.
    #[test]
    fn a_secret_answer_is_read_into_one_buffer_within_the_limit() {
        covers!("SEC-005", "SEC-061");
        use crate::fakes::{FakeHttpClient, ScriptedResponse, block_on};
        use crate::http::HttpClient;
        let client = FakeHttpClient::default();
        let url = Url::parse("http://127.0.0.1:9/").unwrap();
        let send = |response: ScriptedResponse| {
            client.respond(response);
            block_on(client.send(to(Method::Get, url.clone())))
                .unwrap()
                .unwrap()
        };
        let response = send(
            ScriptedResponse::new(200)
                .with_chunk("{\"access_token\":")
                .with_chunk("\"synthetic\"}"),
        );
        let body = block_on(response.read_secret(64)).unwrap().unwrap();
        assert_eq!(body.expose(), b"{\"access_token\":\"synthetic\"}");
        assert_eq!(body.capacity(), 64, "allocated once, at the limit");
        // At the limit exactly: read. One byte more, in any chunk: refused.
        let response = send(ScriptedResponse::new(200).with_chunk(vec![b'x'; 16]));
        assert_eq!(
            block_on(response.read_secret(16)).unwrap().unwrap().len(),
            16
        );
        let response = send(
            ScriptedResponse::new(200)
                .with_chunk(vec![b'x'; 10])
                .with_chunk(vec![b'x'; 7]),
        );
        let error = block_on(response.read_secret(16)).unwrap().unwrap_err();
        assert_eq!(error.code().as_str(), "http.body_too_large");
        // Announced over the limit: refused before a byte is read.
        let response = send(
            ScriptedResponse::new(200)
                .with_header("content-length", "17")
                .unwrap()
                .with_chunk("{}"),
        );
        let error = block_on(response.read_secret(16)).unwrap().unwrap_err();
        assert_eq!(error.code().as_str(), "http.body_too_large");
        assert_eq!(
            error.fact("limit").map(|v| v.to_string()),
            Some(String::from("16"))
        );
    }

    /// The sends of a request are counted where it is admitted, by every copy and redirect hop,
    /// and only there: a request refused by the policy, or one never handed to an adapter, has
    /// not left.
    #[test]
    fn a_request_leaves_when_it_is_admitted_and_copies_share_the_count() {
        covers!("ARC-052");
        use super::{Departures, RetryCutoff};
        use firecraft_model::MonotonicTime;
        use std::time::Duration;
        let departures = Departures::new();
        let request = to(
            Method::Get,
            Url::parse("https://firestore.googleapis.com/v1/x").unwrap(),
        )
        .with_departures(departures.clone())
        .with_retry_cutoff(RetryCutoff::AfterFirstSend(Duration::from_secs(60)));
        let copy = request.duplicate();
        assert_eq!(departures.sent(), 0, "building and copying is not sending");
        assert!(!departures.in_flight());
        admit(&EgressPolicy::fixed(), &copy).unwrap();
        assert_eq!(departures.sent(), 1);
        assert!(departures.in_flight());
        departures.mark_answered();
        departures.mark_answered();
        assert_eq!(departures.answered(), 1, "never more answers than sends");
        assert!(!departures.in_flight());
        let followed = follow(&request, 307, "https://firestore.googleapis.com/v1/y").unwrap();
        assert_eq!(
            followed.retry_cutoff(),
            Some(RetryCutoff::AfterFirstSend(Duration::from_secs(60)))
        );
        admit(&EgressPolicy::fixed(), &followed).unwrap();
        assert_eq!(departures.sent(), 2, "a hop counts into the same request");
        // A request the policy refuses has not left.
        let refused = HttpRequest::new(
            DestinationClass::RealProject,
            Method::Get,
            Url::parse("https://example.com/").unwrap(),
        )
        .unwrap()
        .with_departures(departures.clone());
        assert!(admit(&EgressPolicy::fixed(), &refused).is_err());
        assert_eq!(departures.sent(), 2);
        // The cut-off of a first attempt counts from its first send.
        let first = MonotonicTime::from_nanos(5_000_000_000);
        assert_eq!(
            RetryCutoff::AfterFirstSend(Duration::from_secs(60)).instant(first),
            MonotonicTime::from_nanos(65_000_000_000)
        );
        assert_eq!(RetryCutoff::At(first).instant(MonotonicTime::ORIGIN), first);
        assert_eq!(
            format!("{departures:?}"),
            "Departures { sent: 2, answered: 1, withdrawn: false }"
        );
    }

    /// A withdrawal that comes first: the request is refused by `admit` in the same step, in the
    /// category `Cancelled`, and nothing is counted as sent, however late the adapter admits it.
    #[test]
    fn a_withdrawn_request_is_refused_and_never_counted_as_sent() {
        covers!("ARC-052", "ARC-037");
        use super::{Departures, REQUEST_WITHDRAWN};
        let departures = Departures::new();
        let request = to(
            Method::Post,
            Url::parse("https://firestore.googleapis.com/v1/x:commit").unwrap(),
        )
        .with_departures(departures.clone());
        let held = request.duplicate();
        assert!(departures.withdraw(), "nothing had left");
        assert!(departures.withdrawn());
        assert!(departures.withdraw(), "withdrawing again changes nothing");
        let error = admit(&EgressPolicy::fixed(), &held).unwrap_err();
        assert_eq!(error.category(), Category::Cancelled);
        assert_eq!(error.code(), REQUEST_WITHDRAWN);
        assert_eq!(departures.sent(), 0);
        assert!(!departures.in_flight());
        // A redirect hop of it is refused too: it shares the mark.
        let hop = follow(&request, 307, "https://firestore.googleapis.com/v1/y").unwrap();
        assert!(admit(&EgressPolicy::fixed(), &hop).is_err());
        assert_eq!(departures.sent(), 0);
    }

    /// A send admitted first: the withdrawal fails, the send stands and is counted, and the
    /// caller must treat the request as one that left. Once that send is answered and nothing
    /// is out (the token client renews), the request can be withdrawn, and its retry is refused.
    #[test]
    fn a_withdrawal_fails_once_a_send_is_out() {
        covers!("ARC-052", "ARC-037");
        use super::Departures;
        let departures = Departures::new();
        let request = to(
            Method::Post,
            Url::parse("https://firestore.googleapis.com/v1/x:commit").unwrap(),
        )
        .with_departures(departures.clone());
        admit(&EgressPolicy::fixed(), &request).unwrap();
        assert!(!departures.withdraw(), "a send is out");
        assert!(!departures.withdrawn());
        assert_eq!(departures.sent(), 1);
        assert!(departures.in_flight());
        departures.mark_answered();
        assert!(
            departures.withdraw(),
            "the send was answered; the retry has not left"
        );
        assert!(admit(&EgressPolicy::fixed(), &request.duplicate()).is_err());
        assert_eq!((departures.sent(), departures.answered()), (1, 1));
    }

    /// The counts and the mark share one word: each count stops at its largest value without
    /// running into the other or into the mark.
    #[test]
    fn the_counts_stop_at_their_largest_value() {
        covers!("ARC-052");
        use super::{Counts, Departures};
        let departures = Departures::new();
        departures.0.store(
            Counts {
                sent: Counts::MAX,
                answered: Counts::MAX - 1,
                withdrawn: false,
            }
            .word(),
            std::sync::atomic::Ordering::SeqCst,
        );
        let request = to(
            Method::Get,
            Url::parse("https://firestore.googleapis.com/v1/x").unwrap(),
        )
        .with_departures(departures.clone());
        admit(&EgressPolicy::fixed(), &request).unwrap();
        assert_eq!(departures.sent(), Counts::MAX);
        departures.mark_answered();
        departures.mark_answered();
        assert_eq!(departures.answered(), Counts::MAX);
        assert!(!departures.withdrawn());
        assert!(departures.withdraw());
        assert_eq!(
            (departures.sent(), departures.answered()),
            (Counts::MAX, Counts::MAX)
        );
    }
}
