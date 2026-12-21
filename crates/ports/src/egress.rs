//! The egress policy: which hosts FireCraft may contact, over which scheme, and which redirects it
//! may follow (SEC-020 to SEC-023, spec 003 section 6).
//!
//! This is pure logic, shared by every `HttpClient` adapter and by the fake, so that the rule that
//! is tested is the rule that runs. It works on [`url::Url`], the WHATWG parser that `reqwest`
//! uses for its requests and that browsers implement for `fetch`: the host checked here is the
//! host that is contacted, after the parser has lower-cased it, converted an international name to
//! punycode, and read every IPv4 spelling (decimal, octal, hexadecimal, shortened) as an address.
//!
//! The rules:
//!
//! - Only `https`, and `http` for loopback and for emulator hosts the user added (SEC-021,
//!   SEC-022). Every other scheme is refused.
//! - A URL with a user name or password is refused: credentials go in headers (SEC-024).
//! - Loopback is exactly the address `127.0.0.1`, the address `::1` and the name `localhost`, on
//!   any port. Other `127.x` addresses, `0.0.0.0`, IPv4-mapped IPv6 addresses and `localhost.`
//!   are not loopback here.
//! - Every other host must be on the fixed list of spec 003 ([`FIXED_HOSTS`]), be a real subdomain
//!   of a wildcard entry ([`WILDCARD_SUFFIXES`]), or be in the [`ConditionalHosts`] extension.
//!   Fixed and wildcard hosts are reached over HTTPS on the default port only. An emulator host
//!   the user added is reached on its own port and over the scheme the user chose for it, and no
//!   other (CON-122): `http` is refused to a host added as `https`.
//! - A redirect is followed only to a URL that passes the same check, never from HTTPS to HTTP,
//!   and never into another [`DestinationClass`]: a Google host never sends a request on to this
//!   machine or to an emulator, and the reverse (SEC-023, SEC-054).
//! - Every request carries the [`DestinationClass`] it was made for, and a host of another class
//!   is refused (ARC-093, SEC-054): `crate::http::admit` compares the two. What the followed request may
//!   carry is decided by `HttpRequest::follow`, from the two URLs.
//! - A host appears in logs and `Debug` output only in the form [`EgressPolicy::host_for_log`]
//!   gives, which never names a project (SEC-041, SEC-042).
//!
//! The hosts planned for later stages (`firebaserules.googleapis.com`, `iamcredentials…`,
//! `github.com` and the others in spec 003) are deliberately absent: they join only through the
//! review that spec requires.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, PoisonError, RwLock};

use firecraft_model::{Category, Error, ErrorCode, StaticText, error_code, text};
use url::{Host, Url};

/// The fixed hosts of the egress allow list (spec 003, "Egress allow list"), reached over HTTPS.
pub const FIXED_HOSTS: &[&str] = &[
    "oauth2.googleapis.com",
    "firebase.googleapis.com",
    "firestore.googleapis.com",
    "identitytoolkit.googleapis.com",
    "firebasedatabase.googleapis.com",
    "storage.googleapis.com",
    "firebasestorage.googleapis.com",
];

/// The wildcard entries of the allow list, without their leading `*.`. A host matches when it is
/// one or more valid DNS labels followed by `.` and the suffix: `demo-db.firebaseio.com` and
/// `demo-db.europe-west1.firebasedatabase.app` match, `firebaseio.com` itself does not.
pub const WILDCARD_SUFFIXES: &[&str] = &["firebaseio.com", "firebasedatabase.app"];

/// How a loopback host appears in logs.
const LOG_LOOPBACK: StaticText = text!("loopback");
/// How any host outside the fixed tables appears in logs, user-added emulator hosts included.
const LOG_OTHER: StaticText = text!("other");

/// The one host name that means loopback.
pub const LOOPBACK_NAME: &str = "localhost";

/// The release API host, reachable only when the user enabled the release check (SEC-025, M13).
const RELEASE_API_HOST: &str = "api.github.com";

/// The longest URL the policy accepts, in bytes. Far above any URL FireCraft builds, it stops an
/// absurd value before it is parsed.
pub const MAX_URL_LEN: usize = 16 * 1024;

/// Why a URL or a redirect was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EgressRefusal {
    /// The text is not a URL, is too long, or contains a control character, a space or a
    /// backslash, which a URL that FireCraft builds never does.
    InvalidUrl,
    /// The scheme is neither `https` nor `http`.
    SchemeNotAllowed,
    /// The URL carries a user name or password.
    CredentialsInUrl,
    /// The URL has no host.
    NoHost,
    /// The host is not on the allow list.
    HostNotAllowed,
    /// Plain HTTP to a host that requires HTTPS.
    PlainHttpNotAllowed,
    /// A non-default port on a host that is reached only on the default port.
    PortNotAllowed,
    /// The response is not a redirect, or has no usable `Location`.
    NotARedirect,
    /// The redirect goes from HTTPS to plain HTTP.
    RedirectDowngrade,
    /// The redirect leaves the request's [`DestinationClass`].
    RedirectCrossesClass,
    /// The host belongs to another [`DestinationClass`] than the one the request carries
    /// (ARC-093, SEC-054).
    ClassMismatch,
}

impl EgressRefusal {
    /// The stable error code of this refusal.
    #[must_use]
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::InvalidUrl => error_code!("egress.invalid_url"),
            Self::SchemeNotAllowed => error_code!("egress.scheme_not_allowed"),
            Self::CredentialsInUrl => error_code!("egress.credentials_in_url"),
            Self::NoHost => error_code!("egress.no_host"),
            Self::HostNotAllowed => error_code!("egress.host_not_allowed"),
            Self::PlainHttpNotAllowed => error_code!("egress.plain_http_not_allowed"),
            Self::PortNotAllowed => error_code!("egress.port_not_allowed"),
            Self::NotARedirect => error_code!("egress.not_a_redirect"),
            Self::RedirectDowngrade => error_code!("egress.redirect_downgrade"),
            Self::RedirectCrossesClass => error_code!("egress.redirect_crosses_class"),
            Self::ClassMismatch => error_code!("egress.class_mismatch"),
        }
    }
}

impl fmt::Display for EgressRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code().as_str())
    }
}

/// A refusal becomes an `InvalidInput` error: the URL breaks a documented rule (SEC-020), and
/// nothing was sent. The refused host is not part of the error, because it may come from data.
impl From<EgressRefusal> for Error {
    fn from(refusal: EgressRefusal) -> Self {
        Self::new(Category::InvalidInput, refusal.code())
    }
}

/// What kind of destination an accepted URL has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Destination {
    /// `127.0.0.1`, `::1` or `localhost`.
    Loopback,
    /// A fixed or wildcard entry of the allow list.
    AllowListed,
    /// An emulator host the user added (desktop only, CON-035).
    UserEmulator,
    /// The release API, while the user has the release check turned on.
    ReleaseApi,
}

impl Destination {
    /// The class this destination belongs to.
    #[must_use]
    pub const fn class(self) -> DestinationClass {
        match self {
            Self::AllowListed => DestinationClass::RealProject,
            Self::Loopback | Self::UserEmulator => DestinationClass::Emulator,
            Self::ReleaseApi => DestinationClass::Application,
        }
    }
}

/// The destination classes of SEC-054 and ARC-093. Every request carries one, a redirect never
/// moves a request between two (SEC-023), and the `HttpClient` refuses a host of another class
/// than the request's. They follow the policy's own tables:
///
/// - [`RealProject`](Self::RealProject): the hosts of [`FIXED_HOSTS`] and the subdomains of
///   [`WILDCARD_SUFFIXES`], where real projects and their tokens live;
/// - [`Emulator`](Self::Emulator): loopback (`127.0.0.1`, `::1`, `localhost`) and the emulator
///   hosts of [`ConditionalHosts`], where emulators and any other local service live;
/// - [`Application`](Self::Application): the release API of the release check (SEC-025), which
///   carries no credential and belongs to neither.
///
/// Which class a request carries is the caller's to say, by the rule of SEC-054: the class of the
/// connection it is made for, or of the connection being created; emulator for a discovery
/// probe; real project for the token-information call of CON-021.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DestinationClass {
    /// Google and Firebase hosts: a real project.
    RealProject,
    /// This machine and the emulator hosts the user added.
    Emulator,
    /// The release API.
    Application,
}

/// An emulator host the user added (CON-035, SEC-022): the host, its port, and the scheme the
/// user chose for it (CON-122), all three as the URL parser reads them.
#[derive(Clone, PartialEq, Eq)]
pub struct AddedEmulatorHost {
    host: Host<String>,
    port: u16,
    https: bool,
}

impl AddedEmulatorHost {
    /// The host, port and scheme of `url`, the address of an emulator the user added; `None`
    /// for a URL that is not `http` or `https` or has no host. Loopback is never an added host:
    /// it is reached without one.
    #[must_use]
    pub fn of_url(url: &Url) -> Option<Self> {
        let https = match url.scheme() {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        let host = url.host()?;
        if is_loopback(&host) {
            return None;
        }
        Some(Self {
            host: host.to_owned(),
            port: url.port_or_known_default()?,
            https,
        })
    }

    /// Whether the host was added as `https`.
    #[must_use]
    pub const fn https(&self) -> bool {
        self.https
    }

    /// The port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// The host.
    #[must_use]
    pub const fn host(&self) -> &Host<String> {
        &self.host
    }

    fn admits(&self, host: &Host<&str>, port: Option<u16>, https: bool) -> bool {
        port == Some(self.port) && self.https == https && same_host(&self.host, host)
    }
}

/// Shows the scheme and the port, not the host: a host the user typed may name a machine or a
/// project (SEC-041).
impl fmt::Debug for AddedEmulatorHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AddedEmulatorHost")
            .field("host", &"<host>")
            .field("port", &self.port)
            .field("https", &self.https)
            .finish()
    }
}

/// The emulator hosts the user added, shared between the policy every adapter holds and the
/// engine that keeps them current from the saved emulator connections: every clone of a policy
/// made [`fillable`](ConditionalHosts::fillable) sees the same list.
type SharedHosts = Arc<RwLock<Vec<AddedEmulatorHost>>>;

/// The conditional entries of the allow list: emulator hosts the user added (CON-035, SEC-022)
/// and `api.github.com` while the release check is on (SEC-025). Empty by default. The emulator
/// hosts can be filled only in a policy made with [`ConditionalHosts::fillable`], which the
/// desktop composition root gives the HTTP adapter and the engine alike; the web build's policy is
/// fixed when it is built (SEC-070), so it is never fillable.
#[derive(Clone, Default)]
pub struct ConditionalHosts {
    emulator_hosts: Option<SharedHosts>,
    release_check: bool,
}

impl ConditionalHosts {
    /// No conditional host.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            emulator_hosts: None,
            release_check: false,
        }
    }

    /// No conditional host yet, with emulator hosts that [`EgressPolicy::set_emulator_hosts`]
    /// fills: the same list for every clone.
    #[must_use]
    pub fn fillable() -> Self {
        Self {
            emulator_hosts: Some(Arc::new(RwLock::new(Vec::new()))),
            release_check: false,
        }
    }

    fn emulator_hosts(&self) -> Vec<AddedEmulatorHost> {
        self.emulator_hosts.as_ref().map_or_else(Vec::new, |hosts| {
            hosts.read().unwrap_or_else(PoisonError::into_inner).clone()
        })
    }

    fn is_emulator(&self, host: &Host<&str>, port: Option<u16>, https: bool) -> bool {
        self.emulator_hosts.as_ref().is_some_and(|hosts| {
            hosts
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|added| added.admits(host, port, https))
        })
    }

    fn names(&self, name: &str) -> bool {
        self.emulator_hosts.as_ref().is_some_and(|hosts| {
            hosts
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|added| matches!(&added.host, Host::Domain(known) if known == name))
        })
    }
}

/// Two are equal when both are fillable or neither is, and they hold the same hosts now.
impl PartialEq for ConditionalHosts {
    fn eq(&self, other: &Self) -> bool {
        self.release_check == other.release_check
            && self.emulator_hosts.is_some() == other.emulator_hosts.is_some()
            && self.emulator_hosts() == other.emulator_hosts()
    }
}

impl Eq for ConditionalHosts {}

/// Shows how many emulator hosts there are, not their names: a host the user typed may name a
/// machine or a project (SEC-041).
impl fmt::Debug for ConditionalHosts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConditionalHosts")
            .field("emulator_hosts", &self.emulator_hosts().len())
            .field("fillable", &self.emulator_hosts.is_some())
            .field("release_check", &self.release_check)
            .finish()
    }
}

fn same_host(owned: &Host<String>, borrowed: &Host<&str>) -> bool {
    match (owned, borrowed) {
        (Host::Domain(a), Host::Domain(b)) => a == b,
        (Host::Ipv4(a), Host::Ipv4(b)) => a == b,
        (Host::Ipv6(a), Host::Ipv6(b)) => a == b,
        _ => false,
    }
}

/// The emulator hosts of a policy that is not fillable cannot be set: the web build's policy is
/// fixed when it is built (SEC-070, CON-035).
pub const EMULATOR_HOSTS_FIXED: ErrorCode = error_code!("egress.emulator_hosts_fixed");

/// The policy every `HttpClient` applies before it opens a connection or looks up a name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EgressPolicy {
    conditional: ConditionalHosts,
}

impl EgressPolicy {
    /// The policy of spec 003 with no conditional host: the fixed list and loopback.
    #[must_use]
    pub const fn fixed() -> Self {
        Self {
            conditional: ConditionalHosts::none(),
        }
    }

    /// The policy with the given conditional hosts.
    #[must_use]
    pub const fn with_conditional(conditional: ConditionalHosts) -> Self {
        Self { conditional }
    }

    /// Replaces the emulator hosts the user added, for this policy and every clone of it: the
    /// engine calls it with the hosts of the saved emulator connections, when it reads them and
    /// whenever one is added or removed (CON-035).
    ///
    /// # Errors
    ///
    /// `Unsupported` with [`EMULATOR_HOSTS_FIXED`] when the policy was not made fillable.
    pub fn set_emulator_hosts(&self, hosts: Vec<AddedEmulatorHost>) -> Result<(), Error> {
        let Some(shared) = &self.conditional.emulator_hosts else {
            return Err(Error::new(Category::Unsupported, EMULATOR_HOSTS_FIXED));
        };
        *shared.write().unwrap_or_else(PoisonError::into_inner) = hosts;
        Ok(())
    }

    /// The emulator hosts the user added, as the policy holds them now.
    #[must_use]
    pub fn emulator_hosts(&self) -> Vec<AddedEmulatorHost> {
        self.conditional.emulator_hosts()
    }

    /// Whether emulator hosts can be added to this policy: on desktop only (CON-035).
    #[must_use]
    pub const fn accepts_emulator_hosts(&self) -> bool {
        self.conditional.emulator_hosts.is_some()
    }

    /// Parses `text` and checks it. A URL that contains a control character, a space or a
    /// backslash is refused before parsing, although the WHATWG parser would silently remove or
    /// reinterpret them: what the caller wrote and what is contacted must not differ.
    ///
    /// # Errors
    ///
    /// The first rule the URL breaks.
    pub fn parse(&self, text: &str) -> Result<(Url, Destination), EgressRefusal> {
        let url = parse_strict(text)?;
        let destination = self.check(&url)?;
        Ok((url, destination))
    }

    /// Whether a host name may be looked up in DNS at all: a second line of defence for adapters
    /// that see the name again at lookup time. True for the allow-listed names and the
    /// conditional names; scheme and port were checked by [`EgressPolicy::check`] already.
    ///
    /// False for `localhost`: SEC-020 says that name is never looked up, because it means the
    /// loopback addresses, which an adapter uses without a lookup. Should an adapter lose that
    /// pin, its resolver still refuses the name rather than ask the system resolver.
    #[must_use]
    pub fn may_resolve(&self, name: &str) -> bool {
        is_allow_listed(name)
            || (self.conditional.release_check && name == RELEASE_API_HOST)
            || self.conditional.names(name)
    }

    /// Checks a parsed URL against the policy.
    ///
    /// # Errors
    ///
    /// The first rule the URL breaks.
    pub fn check(&self, url: &Url) -> Result<Destination, EgressRefusal> {
        let https = match url.scheme() {
            "https" => true,
            "http" => false,
            _ => return Err(EgressRefusal::SchemeNotAllowed),
        };
        if !url.username().is_empty() || url.password().is_some() {
            return Err(EgressRefusal::CredentialsInUrl);
        }
        let host = url.host().ok_or(EgressRefusal::NoHost)?;
        if is_loopback(&host) {
            return Ok(Destination::Loopback);
        }
        if self
            .conditional
            .is_emulator(&host, url.port_or_known_default(), https)
        {
            return Ok(Destination::UserEmulator);
        }
        let destination = match host {
            Host::Domain(name) if is_allow_listed(name) => Destination::AllowListed,
            Host::Domain(RELEASE_API_HOST) if self.conditional.release_check => {
                Destination::ReleaseApi
            }
            _ => return Err(EgressRefusal::HostNotAllowed),
        };
        if !https {
            return Err(EgressRefusal::PlainHttpNotAllowed);
        }
        if url.port().is_some() {
            return Err(EgressRefusal::PortNotAllowed);
        }
        Ok(destination)
    }

    /// Decides whether a redirect from `from` may be followed (SEC-023).
    ///
    /// `status` must be 301, 302, 303, 307 or 308 and `location` the response's `Location`
    /// header. The target is resolved against `from`, then it must pass [`EgressPolicy::check`],
    /// must not go from HTTPS to HTTP, and must be in the same [`DestinationClass`] as `from`.
    ///
    /// The result says only that the target may be contacted. What goes with it (method, body,
    /// headers) is decided by `HttpRequest::follow`, which compares the request's own URL with the
    /// target and refuses a request other than the one at `from`.
    ///
    /// # Errors
    ///
    /// [`EgressRefusal::NotARedirect`] for another status or an unusable `Location`, otherwise
    /// the rule `from` or the target breaks.
    pub fn redirect(
        &self,
        from: &Url,
        status: u16,
        location: &str,
    ) -> Result<Redirect, EgressRefusal> {
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Err(EgressRefusal::NotARedirect);
        }
        if location.is_empty() || !is_clean(location) {
            return Err(EgressRefusal::NotARedirect);
        }
        let target = from
            .join(location)
            .map_err(|_| EgressRefusal::NotARedirect)?;
        let to = self.check(&target)?;
        if from.scheme() == "https" && target.scheme() != "https" {
            return Err(EgressRefusal::RedirectDowngrade);
        }
        let from_destination = self.check(from)?;
        if from_destination.class() != to.class() {
            return Err(EgressRefusal::RedirectCrossesClass);
        }
        Ok(Redirect {
            from: from.clone(),
            target,
            status,
        })
    }

    /// The form of a URL's host that logs and `Debug` output may show (SEC-041, SEC-042): a fixed
    /// allow-list host as it is, a host admitted by a wildcard entry as that entry's pattern (for
    /// example `*.firebaseio.com`), the release API host as it is, any loopback address as
    /// `loopback`, and anything else, user-added emulator hosts included, as `other`. It never
    /// returns text taken from the URL, so a project or instance name cannot reach a log through
    /// it.
    #[must_use]
    pub fn host_for_log(url: &Url) -> &'static str {
        Self::host_log_text(url).as_str()
    }

    /// [`EgressPolicy::host_for_log`] as source text, the form a log record's fact takes
    /// (ARC-081). Every value comes from [`HOST_LOG_FORMS`].
    #[must_use]
    pub fn host_log_text(url: &Url) -> StaticText {
        let Some(host) = url.host() else {
            return LOG_OTHER;
        };
        if is_loopback(&host) {
            return LOG_LOOPBACK;
        }
        let Host::Domain(name) = host else {
            return LOG_OTHER;
        };
        HOST_LOG_FORMS
            .iter()
            .find(|(matches, _)| matches(name))
            .map_or(LOG_OTHER, |(_, form)| *form)
    }
}

/// Whether a host name, as the URL parser normalized it, belongs to an entry of [`HOST_LOG_FORMS`].
pub type HostTest = fn(&str) -> bool;

/// How a named host is shown in logs: the first entry whose test accepts the name gives the form.
/// The fixed hosts and the release API appear as themselves, a wildcard's subdomains as the
/// wildcard (SEC-042).
pub const HOST_LOG_FORMS: &[(HostTest, StaticText)] = &[
    (
        |name| name == "oauth2.googleapis.com",
        text!("oauth2.googleapis.com"),
    ),
    (
        |name| name == "firebase.googleapis.com",
        text!("firebase.googleapis.com"),
    ),
    (
        |name| name == "firestore.googleapis.com",
        text!("firestore.googleapis.com"),
    ),
    (
        |name| name == "identitytoolkit.googleapis.com",
        text!("identitytoolkit.googleapis.com"),
    ),
    (
        |name| name == "firebasedatabase.googleapis.com",
        text!("firebasedatabase.googleapis.com"),
    ),
    (
        |name| name == "storage.googleapis.com",
        text!("storage.googleapis.com"),
    ),
    (
        |name| name == "firebasestorage.googleapis.com",
        text!("firebasestorage.googleapis.com"),
    ),
    (|name| name == RELEASE_API_HOST, text!("api.github.com")),
    (
        |name| is_strict_subdomain(name, "firebaseio.com"),
        text!("*.firebaseio.com"),
    ),
    (
        |name| is_strict_subdomain(name, "firebasedatabase.app"),
        text!("*.firebasedatabase.app"),
    ),
];

/// A redirect that the policy allows from one URL to another. Only [`EgressPolicy::redirect`]
/// makes one, and its fields are private, so that `HttpRequest::follow` works only from what the
/// policy decided.
#[derive(Clone, PartialEq, Eq)]
pub struct Redirect {
    from: Url,
    target: Url,
    status: u16,
}

impl Redirect {
    /// The URL of the request that received the redirect.
    #[must_use]
    pub const fn from_url(&self) -> &Url {
        &self.from
    }

    /// The absolute target.
    #[must_use]
    pub const fn target(&self) -> &Url {
        &self.target
    }

    /// The status code: 301, 302, 303, 307 or 308.
    #[must_use]
    pub const fn status(&self) -> u16 {
        self.status
    }
}

/// Shows the status and the two hosts in their log form only (SEC-041).
impl fmt::Debug for Redirect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Redirect")
            .field("status", &self.status)
            .field("from", &EgressPolicy::host_for_log(&self.from))
            .field("target", &EgressPolicy::host_for_log(&self.target))
            .finish()
    }
}

/// Parses a URL after refusing what a URL built by FireCraft never contains.
fn parse_strict(text: &str) -> Result<Url, EgressRefusal> {
    if text.len() > MAX_URL_LEN || !is_clean(text) {
        return Err(EgressRefusal::InvalidUrl);
    }
    Url::parse(text).map_err(|_| EgressRefusal::InvalidUrl)
}

/// No control character, no whitespace, no backslash. The WHATWG parser removes tabs and
/// newlines and reads a backslash as a slash; refusing them keeps the text and the parsed URL in
/// agreement.
fn is_clean(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}

/// Whether `url` names this machine's loopback address in one of the three spellings the policy
/// admits (`127.0.0.1`, `[::1]`, `localhost`). In the browsers with Local Network Access such a
/// request is one to the loopback address space, which a page names with the `fetch` option
/// `targetAddressSpace: "loopback"` (KC-303, CON-030).
#[must_use]
pub fn targets_loopback(url: &Url) -> bool {
    url.host().is_some_and(|host| is_loopback(&host))
}

fn is_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => *name == LOOPBACK_NAME,
        Host::Ipv4(address) => *address == Ipv4Addr::LOCALHOST,
        Host::Ipv6(address) => *address == Ipv6Addr::LOCALHOST,
    }
}

/// Whether a host name, as the URL parser normalized it, is a fixed or wildcard entry.
#[must_use]
pub fn is_allow_listed(name: &str) -> bool {
    FIXED_HOSTS.contains(&name)
        || WILDCARD_SUFFIXES
            .iter()
            .any(|suffix| is_strict_subdomain(name, suffix))
}

/// `name` is one or more valid DNS labels, a dot, and `suffix`.
fn is_strict_subdomain(name: &str, suffix: &str) -> bool {
    name.strip_suffix(suffix)
        .and_then(|head| head.strip_suffix('.'))
        .is_some_and(|labels| !labels.is_empty() && labels.split('.').all(is_dns_label))
}

/// A DNS label as a host name uses it: 1 to 63 lower-case letters, digits and hyphens, not
/// starting or ending with a hyphen. Punycode labels (`xn--…`) qualify.
fn is_dns_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    (1..=63).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::arithmetic_side_effects,
        reason = "test code; a wrong sum fails the test"
    )]

    use super::{
        AddedEmulatorHost, ConditionalHosts, Destination, DestinationClass, EMULATOR_HOSTS_FIXED,
        EgressPolicy, EgressRefusal, FIXED_HOSTS, HOST_LOG_FORMS, MAX_URL_LEN, RELEASE_API_HOST,
        WILDCARD_SUFFIXES,
    };
    use crate::fakes::FakeRandom;
    use crate::system::Random;
    use firecraft_model::Category;
    use firecraft_testkit::covers;
    use url::{Host, Url};

    fn check(text: &str) -> Result<Destination, EgressRefusal> {
        EgressPolicy::fixed().parse(text).map(|(_, d)| d)
    }

    /// The emulator host of `address`, as the engine adds it.
    fn added(address: &str) -> AddedEmulatorHost {
        AddedEmulatorHost::of_url(&Url::parse(address).unwrap()).unwrap()
    }

    /// Conditional hosts holding the emulator hosts of `addresses`.
    fn conditional(addresses: &[&str], release_check: bool) -> ConditionalHosts {
        let conditional = ConditionalHosts {
            release_check,
            ..ConditionalHosts::fillable()
        };
        EgressPolicy::with_conditional(conditional.clone())
            .set_emulator_hosts(addresses.iter().map(|address| added(address)).collect())
            .unwrap();
        conditional
    }

    #[test]
    fn every_fixed_host_is_allowed_over_https() {
        covers!("SEC-020", "SEC-021");
        for host in FIXED_HOSTS {
            assert_eq!(
                check(&format!("https://{host}/v1/x?y=1")),
                Ok(Destination::AllowListed),
                "{host}"
            );
            assert_eq!(
                check(&format!("http://{host}/")),
                Err(EgressRefusal::PlainHttpNotAllowed),
                "{host}"
            );
        }
    }

    #[test]
    fn the_fixed_list_is_exactly_the_specified_one() {
        covers!("SEC-020", "PRD-004");
        // Copied from the table in spec 003. A change here is a change to the specification and
        // needs a deep security review (SEC-101).
        let specified = [
            "oauth2.googleapis.com",
            "firebase.googleapis.com",
            "firestore.googleapis.com",
            "identitytoolkit.googleapis.com",
            "firebasedatabase.googleapis.com",
            "storage.googleapis.com",
            "firebasestorage.googleapis.com",
        ];
        assert_eq!(FIXED_HOSTS, specified);
        assert_eq!(
            WILDCARD_SUFFIXES,
            ["firebaseio.com", "firebasedatabase.app"]
        );
    }

    #[test]
    fn planned_and_conditional_hosts_are_refused_by_default() {
        covers!("SEC-020");
        for host in [
            "firebaserules.googleapis.com",
            "serviceusage.googleapis.com",
            "iamcredentials.googleapis.com",
            "github.com",
            "api.github.com",
            "objects.githubusercontent.com",
            "googleapis.com",
            "www.googleapis.com",
            "accounts.google.com",
        ] {
            assert_eq!(
                check(&format!("https://{host}/")),
                Err(EgressRefusal::HostNotAllowed),
                "{host}"
            );
        }
    }

    #[test]
    fn wildcards_match_real_subdomains_only() {
        covers!("SEC-020");
        for allowed in [
            "https://my-project-default-rtdb.firebaseio.com/.json",
            "https://a.b.firebaseio.com/",
            "https://demo-db.europe-west1.firebasedatabase.app/x.json",
            "https://x1.firebaseio.com/",
            "https://xn--bcher-kva.firebaseio.com/",
            "https://B\u{fc}cher.firebaseio.com/",
            "https://MY-DB.FIREBASEIO.COM/",
        ] {
            assert_eq!(check(allowed), Ok(Destination::AllowListed), "{allowed}");
        }
        for refused in [
            "https://firebaseio.com/",
            "https://firebasedatabase.app/",
            "https://evilfirebaseio.com/",
            "https://evil-firebaseio.com/",
            "https://firebaseio.com.evil.example/",
            "https://x.firebaseio.com.evil.example/",
            "https://x.firebaseio.co/",
            "https://x.firebaseio.com./",
            "https://-x.firebaseio.com/",
            "https://x-.firebaseio.com/",
            "https://x_y.firebaseio.com/",
            "https://*.firebaseio.com/",
            "https://x..firebaseio.com/",
            "https://.firebaseio.com/",
            "https://firestore.googleapis.com.evil.example/",
            "https://evil.example/firestore.googleapis.com",
            "https://evil.example/?host=firestore.googleapis.com",
            "https://evil.example#@firestore.googleapis.com/",
            "https://firestore.googleapis.com./",
            "https://xfirestore.googleapis.com/",
        ] {
            assert!(check(refused).is_err(), "{refused}");
        }
        // A label longer than 63 bytes is not a host name.
        let long = format!("https://{}.firebaseio.com/", "a".repeat(64));
        assert!(check(&long).is_err());
    }

    #[test]
    fn host_names_are_normalized_before_matching() {
        covers!("SEC-020");
        assert_eq!(
            check("https://FIRESTORE.GoogleApis.COM/"),
            Ok(Destination::AllowListed)
        );
        assert_eq!(
            check("HTTPS://firestore.googleapis.com/"),
            Ok(Destination::AllowListed)
        );
        // Cyrillic letters that look Latin become punycode, which matches nothing.
        assert_eq!(
            check("https://fir\u{435}store.googleapis.com/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            check("https://firestore.googleapis.\u{441}om/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        // A full-width dot is a dot after IDNA mapping: the host is the real one.
        assert_eq!(
            check("https://firestore\u{ff0e}googleapis.com/"),
            Ok(Destination::AllowListed)
        );
        // Percent-encoding in the host decodes to the same name, which is what is contacted.
        assert_eq!(
            check("https://firestore%2Egoogleapis.com/"),
            Ok(Destination::AllowListed)
        );
        // A percent-encoded `@` or `/` in the host is invalid.
        assert!(check("https://evil.example%40firestore.googleapis.com/").is_err());
        assert!(check("https://evil.example%2Ffirestore.googleapis.com/").is_err());
    }

    #[test]
    fn userinfo_is_refused_and_does_not_confuse_the_host() {
        covers!("SEC-020", "SEC-024");
        for text in [
            "https://firestore.googleapis.com@evil.example/",
            "https://user:pass@firestore.googleapis.com/",
            "https://user@firestore.googleapis.com/",
            "https://:pass@firestore.googleapis.com/",
            "http://user:pass@127.0.0.1/",
        ] {
            assert_eq!(check(text), Err(EgressRefusal::CredentialsInUrl), "{text}");
        }
        // The parser's view: the host after the `@` is the one that would be contacted.
        let url = Url::parse("https://firestore.googleapis.com@evil.example/").unwrap();
        assert_eq!(url.host_str(), Some("evil.example"));
    }

    #[test]
    fn a_request_to_loopback_is_told_by_its_address() {
        covers!("CON-030");
        for loopback in [
            "http://127.0.0.1:4400/emulators",
            "http://localhost:8080/",
            "http://[::1]:9099/",
            "https://LOCALHOST/",
        ] {
            assert!(
                super::targets_loopback(&Url::parse(loopback).unwrap()),
                "{loopback}"
            );
        }
        for other in [
            "https://firestore.googleapis.com/v1/",
            "http://127.0.0.2/",
            "http://192.168.1.2:8080/",
            "http://localhost.example.com/",
        ] {
            assert!(
                !super::targets_loopback(&Url::parse(other).unwrap()),
                "{other}"
            );
        }
    }

    #[test]
    fn loopback_is_three_spellings_only() {
        covers!("SEC-020", "SEC-022");
        for allowed in [
            "http://127.0.0.1:8080/",
            "http://localhost:9099/",
            "http://LOCALHOST:9099/",
            "http://[::1]:4000/",
            "https://127.0.0.1/",
            "https://localhost:8443/",
            "http://[0:0:0:0:0:0:0:1]/",
            "http://127.0.0.1:0/",
            "http://127.0.0.1:65535/",
        ] {
            assert_eq!(check(allowed), Ok(Destination::Loopback), "{allowed}");
        }
        for refused in [
            "http://127.0.0.2/",
            "http://127.1.0.1/",
            "http://0.0.0.0/",
            "http://[::]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[::ffff:7f00:1]/",
            "http://[::127.0.0.1]/",
            "http://[fe80::1]/",
            "http://localhost./",
            "http://localhost.evil.example/",
            "http://evil.localhost/",
            "http://localhost.localdomain/",
            "http://local-host/",
            "http://10.0.0.1/",
            "http://192.168.1.1/",
            "http://169.254.169.254/",
            "https://203.0.113.9/",
        ] {
            assert!(check(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn ipv4_spellings_are_read_as_the_address_they_name() {
        covers!("SEC-020");
        // All of these are 127.0.0.1 to the WHATWG parser and to the network stack: the address
        // contacted is loopback, so accepting them is correct.
        for text in [
            "http://2130706433/",
            "http://0x7f000001/",
            "http://0177.0.0.1/",
            "http://0x7f.0.0.1/",
            "http://127.1/",
            "http://127.0.1/",
        ] {
            let (url, destination) = EgressPolicy::fixed().parse(text).unwrap();
            assert_eq!(url.host_str(), Some("127.0.0.1"), "{text}");
            assert_eq!(destination, Destination::Loopback, "{text}");
        }
        // And these name other addresses, which are refused.
        for text in [
            "http://2130706434/",
            "http://0x7f000002/",
            "http://0177.0.0.2/",
            "http://0/",
            "http://0x0/",
            "http://134744072/",
        ] {
            assert_eq!(check(text), Err(EgressRefusal::HostNotAllowed), "{text}");
        }
    }

    #[test]
    fn ports_on_remote_hosts_must_be_the_default() {
        covers!("SEC-020");
        assert_eq!(
            check("https://firestore.googleapis.com:443/"),
            Ok(Destination::AllowListed)
        );
        assert_eq!(
            check("https://firestore.googleapis.com:8443/"),
            Err(EgressRefusal::PortNotAllowed)
        );
        assert_eq!(
            check("https://x.firebaseio.com:80/"),
            Err(EgressRefusal::PortNotAllowed)
        );
    }

    #[test]
    fn only_http_and_https_are_allowed() {
        covers!("SEC-021");
        for text in [
            "ftp://firestore.googleapis.com/",
            "ws://127.0.0.1/",
            "wss://firestore.googleapis.com/",
            "file:///etc/passwd",
            "data:text/plain,hi",
            "javascript:alert(1)",
            "gopher://127.0.0.1/",
            "blob:https://firestore.googleapis.com/x",
            "httpx://firestore.googleapis.com/",
        ] {
            assert_eq!(check(text), Err(EgressRefusal::SchemeNotAllowed), "{text}");
        }
        assert_eq!(
            check("firestore.googleapis.com"),
            Err(EgressRefusal::InvalidUrl)
        );
        assert_eq!(
            check("//firestore.googleapis.com/"),
            Err(EgressRefusal::InvalidUrl)
        );
        assert_eq!(check(""), Err(EgressRefusal::InvalidUrl));
    }

    #[test]
    fn control_characters_whitespace_and_backslashes_are_refused() {
        covers!("SEC-020");
        for text in [
            "https://fire\tstore.googleapis.com/",
            "https://firestore.googleapis.com\n.evil.example/",
            "https://evil.example\r\n/",
            " https://firestore.googleapis.com/",
            "https://firestore.googleapis.com/ ",
            "https://firestore.googleapis.com\\@evil.example/",
            "https:\\\\firestore.googleapis.com/",
            "https://evil.example\\firestore.googleapis.com/",
            "https://firestore.googleapis.com/\u{0}",
            "https://firestore.googleapis.com/\u{85}",
            "https://firestore.googleapis.com/\u{a0}",
        ] {
            assert_eq!(check(text), Err(EgressRefusal::InvalidUrl), "{text:?}");
        }
        let too_long = format!(
            "https://firestore.googleapis.com/{}",
            "a".repeat(MAX_URL_LEN)
        );
        assert_eq!(check(&too_long), Err(EgressRefusal::InvalidUrl));
    }

    #[test]
    fn refusals_become_invalid_input_errors_without_the_host() {
        covers!("SEC-020", "SEC-040");
        let error = firecraft_model::Error::from(EgressRefusal::HostNotAllowed);
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(error.code().as_str(), "egress.host_not_allowed");
        assert!(error.facts().is_empty());
    }

    #[test]
    fn conditional_hosts_are_empty_by_default() {
        covers!("SEC-020", "SEC-022");
        assert_eq!(ConditionalHosts::default(), ConditionalHosts::none());
        assert_eq!(EgressPolicy::default(), EgressPolicy::fixed());
        assert_eq!(
            check(&format!(
                "https://{RELEASE_API_HOST}/repos/x/y/releases/latest"
            )),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            check("http://192.168.1.20:8080/"),
            Err(EgressRefusal::HostNotAllowed)
        );
    }

    #[test]
    fn conditional_hosts_once_filled_behave_as_specified() {
        // The release check has no public switch yet; this test sets it from inside the module.
        covers!("SEC-022", "SEC-025", "CON-122");
        let policy =
            EgressPolicy::with_conditional(conditional(&["http://devbox.test:8080"], true));
        let dest = |text: &str| policy.parse(text).map(|(_, d)| d);
        assert_eq!(
            dest("http://devbox.test:8080/"),
            Ok(Destination::UserEmulator)
        );
        // The scheme the user chose is kept with host and port (CON-122): a host added as
        // `http` is not reached over another scheme, and one added as `https` never in clear.
        assert_eq!(
            dest("https://devbox.test:8080/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            dest("http://devbox.test:8081/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            dest("http://devbox.test/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            dest("http://x.devbox.test:8080/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(dest("https://api.github.com/"), Ok(Destination::ReleaseApi));
        assert_eq!(
            dest("http://api.github.com/"),
            Err(EgressRefusal::PlainHttpNotAllowed)
        );
        assert_eq!(
            dest("https://api.github.com:444/"),
            Err(EgressRefusal::PortNotAllowed)
        );
        assert_eq!(
            dest("https://github.com/"),
            Err(EgressRefusal::HostNotAllowed)
        );
    }

    #[test]
    fn a_host_added_as_https_is_never_reached_in_clear() {
        covers!("CON-122", "SEC-021", "SEC-022");
        let policy = EgressPolicy::with_conditional(conditional(
            &["https://tls.devbox.test:8443", "http://[fd00::5]:9099"],
            false,
        ));
        let dest = |text: &str| policy.parse(text).map(|(_, d)| d);
        assert_eq!(
            dest("https://tls.devbox.test:8443/v0"),
            Ok(Destination::UserEmulator)
        );
        assert_eq!(
            dest("http://tls.devbox.test:8443/v0"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            dest("http://[fd00::5]:9099/"),
            Ok(Destination::UserEmulator)
        );
        assert_eq!(
            dest("https://[fd00::5]:9099/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        // A redirect from the `https` host to its own port in clear is refused as well.
        let from = Url::parse("https://tls.devbox.test:8443/a").unwrap();
        assert!(
            policy
                .redirect(&from, 307, "http://tls.devbox.test:8443/b")
                .is_err()
        );
        assert!(policy.may_resolve("tls.devbox.test"));
    }

    #[test]
    fn every_clone_of_a_fillable_policy_sees_the_hosts_the_engine_sets() {
        covers!("SEC-022");
        let policy = EgressPolicy::with_conditional(ConditionalHosts::fillable());
        let adapter = policy.clone();
        assert!(policy.accepts_emulator_hosts());
        assert_eq!(
            adapter.parse("http://devbox.test:8080/").map(|(_, d)| d),
            Err(EgressRefusal::HostNotAllowed)
        );
        policy
            .set_emulator_hosts(vec![added("http://devbox.test:8080")])
            .unwrap();
        assert_eq!(
            adapter.parse("http://devbox.test:8080/").map(|(_, d)| d),
            Ok(Destination::UserEmulator)
        );
        assert_eq!(
            adapter.emulator_hosts(),
            vec![added("http://devbox.test:8080")]
        );
        policy.set_emulator_hosts(Vec::new()).unwrap();
        assert_eq!(
            adapter.parse("http://devbox.test:8080/").map(|(_, d)| d),
            Err(EgressRefusal::HostNotAllowed)
        );
        // The fixed policy, the web build's, takes none.
        let fixed = EgressPolicy::fixed();
        assert!(!fixed.accepts_emulator_hosts());
        let refused = fixed
            .set_emulator_hosts(vec![added("http://devbox.test:8080")])
            .unwrap_err();
        assert_eq!(refused.code(), EMULATOR_HOSTS_FIXED);
        // Loopback is never an added host, and the host stays out of `Debug`.
        assert!(AddedEmulatorHost::of_url(&Url::parse("http://127.0.0.1:1/").unwrap()).is_none());
        assert!(!format!("{:?}", added("http://devbox.test:8080")).contains("devbox"));
    }

    #[test]
    fn redirect_targets_within_a_class_are_resolved_and_recorded() {
        // What a followed request carries is decided by `HttpRequest::follow`; its tests are in
        // `http.rs`. Here: the target is resolved, and every hop inside one class is allowed.
        covers!("SEC-023");
        let policy = EgressPolicy::fixed();
        let from = Url::parse("https://firestore.googleapis.com/v1/a").unwrap();
        let redirect = policy.redirect(&from, 307, "/v1/b").unwrap();
        assert_eq!(
            redirect.target().as_str(),
            "https://firestore.googleapis.com/v1/b"
        );
        assert_eq!(redirect.from_url(), &from);
        assert_eq!(redirect.status(), 307);
        for (from, location) in [
            (
                "https://firestore.googleapis.com/v1/a",
                "https://storage.googleapis.com/b",
            ),
            (
                "https://firestore.googleapis.com/v1/a",
                "https://db.firebaseio.com/b",
            ),
            ("http://127.0.0.1:8080/a", "http://127.0.0.1:9090/a"),
            ("http://127.0.0.1:8080/a", "http://localhost:8080/a"),
            ("http://[::1]:8080/a", "https://localhost:8443/a"),
        ] {
            let from = Url::parse(from).unwrap();
            assert!(
                policy.redirect(&from, 308, location).is_ok(),
                "{from} {location}"
            );
        }
    }

    #[test]
    fn classes_follow_the_policy_tables() {
        covers!("SEC-023", "SEC-054");
        assert_eq!(
            Destination::AllowListed.class(),
            DestinationClass::RealProject
        );
        assert_eq!(Destination::Loopback.class(), DestinationClass::Emulator);
        assert_eq!(
            Destination::UserEmulator.class(),
            DestinationClass::Emulator
        );
        assert_eq!(
            Destination::ReleaseApi.class(),
            DestinationClass::Application
        );
        // A user-added emulator and loopback are one class; the release API is apart from both.
        let policy =
            EgressPolicy::with_conditional(conditional(&["http://devbox.test:8080"], true));
        let local = Url::parse("http://127.0.0.1:9099/a").unwrap();
        assert!(
            policy
                .redirect(&local, 307, "http://devbox.test:8080/b")
                .is_ok()
        );
        assert_eq!(
            policy.redirect(&local, 307, "https://api.github.com/x"),
            Err(EgressRefusal::RedirectCrossesClass)
        );
        let emulator = Url::parse("http://devbox.test:8080/a").unwrap();
        assert_eq!(
            policy.redirect(&emulator, 307, "https://firestore.googleapis.com/x"),
            Err(EgressRefusal::RedirectCrossesClass)
        );
        let release = Url::parse("https://api.github.com/x").unwrap();
        assert_eq!(
            policy.redirect(&release, 302, "https://storage.googleapis.com/x"),
            Err(EgressRefusal::RedirectCrossesClass)
        );
    }

    #[test]
    fn hosts_appear_in_logs_without_a_project_name() {
        covers!("SEC-041", "SEC-042");
        // A made-up project and instance name, which must never be shown.
        let project = "quokka-orchard-7731";
        let form = |text: &str| EgressPolicy::host_for_log(&Url::parse(text).unwrap());
        assert_eq!(
            form(&format!(
                "https://{project}-default-rtdb.firebaseio.com/a.json"
            )),
            "*.firebaseio.com"
        );
        assert_eq!(
            form(&format!(
                "https://{project}.europe-west1.firebasedatabase.app/a.json"
            )),
            "*.firebasedatabase.app"
        );
        assert_eq!(
            form(&format!(
                "https://firestore.googleapis.com/v1/projects/{project}/databases"
            )),
            "firestore.googleapis.com"
        );
        for fixed in FIXED_HOSTS {
            assert_eq!(form(&format!("https://{fixed}/")), *fixed);
        }
        assert_eq!(form("https://api.github.com/x"), "api.github.com");
        for loopback in [
            "http://127.0.0.1:8080/",
            "http://[::1]:1/",
            "http://localhost:9099/",
        ] {
            assert_eq!(form(loopback), "loopback");
        }
        for other in [
            format!("https://{project}.example/"),
            format!("http://{project}.lan:8080/"),
            String::from("http://10.0.0.1/"),
            String::from("https://firebaseio.com/"),
            String::from("file:///x"),
        ] {
            assert_eq!(form(&other), "other", "{other}");
        }
        // The `Debug` forms of the policy and of a redirect use the same rule.
        let policy = EgressPolicy::with_conditional(conditional(
            &[&format!("http://{project}.lan:8080")],
            false,
        ));
        let from = Url::parse(&format!("https://{project}.firebaseio.com/a")).unwrap();
        let redirect = policy
            .redirect(&from, 302, &format!("/{project}/b"))
            .unwrap();
        let shown = format!("{policy:?} {redirect:?}");
        assert!(!shown.contains(project), "{shown}");
        assert!(shown.contains("*.firebaseio.com"), "{shown}");
    }

    #[test]
    fn log_forms_name_every_entry_of_the_list_and_nothing_else() {
        covers!("SEC-042");
        // One form per fixed host, the release API and each wildcard, written as the list writes
        // it, and no form for anything the list does not hold.
        let mut expected: Vec<String> = FIXED_HOSTS.iter().map(|h| (*h).to_owned()).collect();
        expected.push(RELEASE_API_HOST.to_owned());
        expected.extend(WILDCARD_SUFFIXES.iter().map(|s| format!("*.{s}")));
        let forms: Vec<&str> = HOST_LOG_FORMS.iter().map(|(_, f)| f.as_str()).collect();
        assert_eq!(forms, expected);
        for (matches, form) in HOST_LOG_FORMS {
            let sample = form.as_str().replace('*', "instance");
            assert!(matches(&sample), "{form}");
            assert!(!matches("evil.example"), "{form}");
        }
    }

    #[test]
    fn redirect_outside_the_policy_is_refused() {
        covers!("SEC-023");
        let from = Url::parse("https://firestore.googleapis.com/v1/a").unwrap();
        let policy = EgressPolicy::fixed();
        assert_eq!(
            policy.redirect(&from, 302, "https://evil.example/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            policy.redirect(&from, 301, "//evil.example/x"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            policy.redirect(&from, 301, "https://firestore.googleapis.com@evil.example/"),
            Err(EgressRefusal::CredentialsInUrl)
        );
        assert_eq!(
            policy.redirect(&from, 301, "http://firestore.googleapis.com/"),
            Err(EgressRefusal::PlainHttpNotAllowed)
        );
        assert_eq!(
            policy.redirect(&from, 301, "/\\evil.example/"),
            Err(EgressRefusal::NotARedirect)
        );
        assert_eq!(
            policy.redirect(&from, 301, "https://evil.example\t/"),
            Err(EgressRefusal::NotARedirect)
        );
        assert_eq!(
            policy.redirect(&from, 301, ""),
            Err(EgressRefusal::NotARedirect)
        );
        assert_eq!(
            policy.redirect(&from, 200, "/x"),
            Err(EgressRefusal::NotARedirect)
        );
        assert_eq!(
            policy.redirect(&from, 304, "/x"),
            Err(EgressRefusal::NotARedirect)
        );
        // From HTTPS on loopback to plain HTTP on loopback: both allowed hosts, but a downgrade.
        let from = Url::parse("https://127.0.0.1:8443/a").unwrap();
        assert_eq!(
            policy.redirect(&from, 302, "http://127.0.0.1:8080/a"),
            Err(EgressRefusal::RedirectDowngrade)
        );
        // From loopback to a remote host is allowed only if the remote host is.
        let from = Url::parse("http://127.0.0.1:8080/a").unwrap();
        assert_eq!(
            policy.redirect(&from, 302, "https://evil.example/"),
            Err(EgressRefusal::HostNotAllowed)
        );
    }

    /// A redirect that changes the destination class.
    #[test]
    fn a_redirect_never_crosses_between_google_and_loopback() {
        covers!("SEC-023");
        let policy = EgressPolicy::fixed();
        let google = Url::parse("https://firestore.googleapis.com/v1/a").unwrap();
        for location in [
            "https://127.0.0.1:5000/admin",
            "https://[::1]:22/",
            "https://localhost:9099/",
        ] {
            for status in [301, 302, 303, 307, 308] {
                assert!(
                    policy.redirect(&google, status, location).is_err(),
                    "{status} {location}"
                );
            }
        }
        let local = Url::parse("http://127.0.0.1:8080/a").unwrap();
        for location in [
            "https://oauth2.googleapis.com/token",
            "https://x.firebaseio.com/collect",
        ] {
            for status in [301, 302, 303, 307, 308] {
                assert!(
                    policy.redirect(&local, status, location).is_err(),
                    "{status} {location}"
                );
            }
        }
    }

    #[test]
    fn only_listed_names_may_be_resolved() {
        covers!("SEC-020");
        let policy = EgressPolicy::fixed();
        for name in [
            "firestore.googleapis.com",
            "db.firebaseio.com",
            "db.europe-west1.firebasedatabase.app",
        ] {
            assert!(policy.may_resolve(name), "{name}");
        }
        // `localhost` means the loopback addresses and is never looked up (SEC-020), however
        // it is spelled.
        for name in [
            "localhost",
            "LOCALHOST",
            "evil.example",
            "localhost.",
            "firebaseio.com",
            "api.github.com",
            "firestore.googleapis.com.",
            "",
        ] {
            assert!(!policy.may_resolve(name), "{name}");
        }
    }

    #[test]
    fn see_other_is_a_redirect_like_the_others() {
        covers!("SEC-023");
        let from = Url::parse("http://127.0.0.1:8080/a").unwrap();
        let redirect = EgressPolicy::fixed().redirect(&from, 303, "/b").unwrap();
        assert_eq!(redirect.status(), 303);
        assert_eq!(redirect.target().as_str(), "http://127.0.0.1:8080/b");
    }

    /// A seeded search around the allowed hosts: random edits of allowed URLs must either be
    /// refused or still name an allowed host. Built on the deterministic random fake instead of
    /// a property-testing crate, which would add a large dependency tree for one test.
    #[test]
    fn random_mutations_never_reach_a_host_outside_the_list() {
        covers!("SEC-020");
        let random = FakeRandom::with_seed(0x5EC0_2000);
        let pieces = [
            "",
            ".",
            "..",
            "@",
            ":",
            "/",
            "\\",
            "%2e",
            "%40",
            "%00",
            "x",
            "evil",
            "example",
            "-",
            "_",
            "*",
            "[",
            "]",
            "::1",
            "127.0.0.1",
            "localhost",
            "0x7f",
            "\u{ff0e}",
            "\u{3002}",
            "\u{430}",
            "xn--",
            ":443",
            ":80",
            "?",
            "#",
            "firebaseio.com",
            "googleapis.com",
            "firestore",
            ".evil.example",
            "\u{200b}",
            "\u{ad}",
        ];
        let seeds = [
            "https://firestore.googleapis.com/",
            "https://db.firebaseio.com/",
            "https://db.region.firebasedatabase.app/",
            "http://127.0.0.1:8080/",
            "http://localhost:9099/",
            "http://[::1]:4000/",
        ];
        let mut byte = [0_u8; 8];
        let mut next = |bound: usize| -> usize {
            random.fill(&mut byte).unwrap();
            usize::try_from(u64::from_le_bytes(byte) % bound as u64).unwrap()
        };
        let mut accepted = 0_usize;
        for _ in 0..20_000 {
            let seed = seeds[next(seeds.len())];
            let mut text: Vec<char> = seed.chars().collect();
            for _ in 0..1 + next(3) {
                let at = next(text.len() + 1);
                let piece: Vec<char> = pieces[next(pieces.len())].chars().collect();
                if next(2) == 0 && at < text.len() {
                    text.remove(at);
                }
                for (offset, c) in piece.into_iter().enumerate() {
                    text.insert(at + offset, c);
                }
            }
            let text: String = text.into_iter().collect();
            if let Ok((url, destination)) = EgressPolicy::fixed().parse(&text) {
                accepted += 1;
                let host = url.host().unwrap();
                let fine = match (&host, destination) {
                    (Host::Domain(name), Destination::AllowListed) => {
                        FIXED_HOSTS.contains(name)
                            || WILDCARD_SUFFIXES
                                .iter()
                                .any(|s| name.ends_with(&format!(".{s}")))
                    }
                    (Host::Domain("localhost"), Destination::Loopback) => true,
                    (Host::Ipv4(a), Destination::Loopback) => {
                        a.is_loopback() && a.octets() == [127, 0, 0, 1]
                    }
                    (Host::Ipv6(a), Destination::Loopback) => *a == std::net::Ipv6Addr::LOCALHOST,
                    _ => false,
                };
                assert!(
                    fine,
                    "{text:?} was accepted as {destination:?} for {host:?}"
                );
                // What is sent on is the serialization; parsing it again gives the same host.
                let again = Url::parse(url.as_str()).unwrap();
                assert_eq!(again.host(), url.host(), "{text:?}");
                assert_eq!(EgressPolicy::fixed().check(&again), Ok(destination));
            }
        }
        // The search must exercise acceptance as well as refusal.
        assert!(accepted > 1_000, "only {accepted} mutations were accepted");
    }

    /// The host names and IPv4 addresses written as code in the section of the privacy statement
    /// under `heading`.
    fn hosts_named<'a>(statement: &'a str, heading: &str) -> std::collections::BTreeSet<&'a str> {
        let section = statement
            .split("\n## ")
            .find_map(|part| part.strip_prefix(heading))
            .unwrap();
        section
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|code| {
                code.contains('.')
                    && code
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || ".*-".contains(c))
            })
            .collect()
    }

    /// The privacy statement's list of what FireCraft sends names exactly the hosts the policy
    /// can admit (SEC-093): a host that joins the policy without a word to the user fails here,
    /// and so does a host the list names that the policy would refuse. The hosts the statement
    /// says are only opened in the user's browser are each refused by the policy.
    #[test]
    fn the_privacy_statement_names_exactly_the_hosts_the_policy_can_admit() {
        covers!("SEC-093", "SEC-020");
        let statement = include_str!("../../../PRIVACY.md");
        let policy = EgressPolicy::with_conditional(conditional(&[], true));
        let named = hosts_named(statement, "What FireCraft sends\n");
        let wildcards: Vec<String> = WILDCARD_SUFFIXES
            .iter()
            .map(|suffix| format!("*.{suffix}"))
            .collect();
        let admitted: std::collections::BTreeSet<&str> = FIXED_HOSTS
            .iter()
            .copied()
            .chain(wildcards.iter().map(String::as_str))
            .chain([RELEASE_API_HOST, "127.0.0.1"])
            .collect();
        assert_eq!(named, admitted);
        // The other two names of this machine are not host names with a dot.
        for loopback in ["`::1`", "`localhost`"] {
            assert!(statement.contains(loopback), "{loopback} is not named");
        }
        // Each is admitted as written, where a wildcard stands for one label.
        for host in &admitted {
            let url = format!("https://{}/", host.replace('*', "one"));
            assert!(policy.parse(&url).is_ok(), "{host} is named and refused");
        }
        // A host is always written as code, or this test would not see it: outside code, no
        // word is two or more labels joined by dots, in either case, but for a file's name.
        for prose in statement.split('`').step_by(2) {
            for word in prose.split(|c: char| c.is_whitespace() || "()[]/,;:".contains(c)) {
                let word = word.trim_end_matches('.').to_lowercase();
                let labels: Vec<&str> = word.split('.').collect();
                let dotted = labels.len() > 1
                    && labels.iter().all(|label| {
                        !label.is_empty()
                            && label
                                .chars()
                                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                    })
                    && labels
                        .last()
                        .is_some_and(|last| last.chars().all(|c| c.is_ascii_lowercase()));
                assert!(
                    !dotted || word.ends_with(".md"),
                    "a host name outside code: {word}"
                );
            }
        }
        // What only the browser opens is named, and FireCraft itself can request none of it.
        let mut opened = hosts_named(statement, "What FireCraft opens in your browser\n");
        assert!(
            opened.remove("127.0.0.1"),
            "the redirect's address is named"
        );
        assert!(opened.contains("accounts.google.com"));
        for host in &opened {
            let url = format!("https://{host}/");
            assert!(policy.parse(&url).is_err(), "{host} is opened and admitted");
        }
    }
}
