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
//!   of a wildcard entry ([`WILDCARD_SUFFIXES`]), or be in the [`ConditionalHosts`] extension,
//!   which is empty until a later stage fills it. Such hosts are reached over HTTPS on the default
//!   port only.
//! - A redirect is followed only to a URL that passes the same check, never from HTTPS to HTTP,
//!   and credentials are dropped when it leaves the original origin (SEC-023).
//!
//! The hosts planned for later stages (`firebaserules.googleapis.com`, `iamcredentials…`,
//! `github.com` and the others in spec 003) are deliberately absent: they join only through the
//! review that spec requires.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use firecraft_model::{Category, Error, ErrorCode, error_code};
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
/// one or more valid DNS labels followed by `.` and the suffix: `my-db.firebaseio.com` and
/// `my-db.europe-west1.firebasedatabase.app` match, `firebaseio.com` itself does not.
pub const WILDCARD_SUFFIXES: &[&str] = &["firebaseio.com", "firebasedatabase.app"];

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

/// The conditional entries of the allow list: emulator hosts the user added (CON-035, SEC-022)
/// and `api.github.com` while the release check is on (SEC-025). Empty by default, and there is
/// deliberately no way yet to fill it: the stages that bring those features add the methods,
/// together with the interface that shows the user what was added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConditionalHosts {
    emulator_hosts: Vec<(Host<String>, u16)>,
    release_check: bool,
}

impl ConditionalHosts {
    /// No conditional host.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            emulator_hosts: Vec::new(),
            release_check: false,
        }
    }

    fn is_emulator(&self, host: &Host<&str>, port: Option<u16>) -> bool {
        port.is_some_and(|port| {
            self.emulator_hosts
                .iter()
                .any(|(known, known_port)| *known_port == port && same_host(known, host))
        })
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
    /// that see the name again at lookup time. True for `localhost`, the allow-listed names and
    /// the conditional names; scheme and port were checked by [`EgressPolicy::check`] already.
    #[must_use]
    pub fn may_resolve(&self, name: &str) -> bool {
        name == LOOPBACK_NAME
            || is_allow_listed(name)
            || (self.conditional.release_check && name == RELEASE_API_HOST)
            || self
                .conditional
                .emulator_hosts
                .iter()
                .any(|(host, _)| matches!(host, Host::Domain(known) if known == name))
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
            .is_emulator(&host, url.port_or_known_default())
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
    /// header. The target is resolved against `from`, then it must pass [`EgressPolicy::check`]
    /// and must not go from HTTPS to HTTP.
    ///
    /// # Errors
    ///
    /// [`EgressRefusal::NotARedirect`] for another status or an unusable `Location`, otherwise
    /// the rule the target breaks.
    pub fn redirect(
        &self,
        from: &Url,
        status: u16,
        location: &str,
    ) -> Result<Redirect, EgressRefusal> {
        let changes_to_get = match status {
            303 => true,
            301 | 302 | 307 | 308 => false,
            _ => return Err(EgressRefusal::NotARedirect),
        };
        if location.is_empty() || !is_clean(location) {
            return Err(EgressRefusal::NotARedirect);
        }
        let target = from
            .join(location)
            .map_err(|_| EgressRefusal::NotARedirect)?;
        self.check(&target)?;
        if from.scheme() == "https" && target.scheme() != "https" {
            return Err(EgressRefusal::RedirectDowngrade);
        }
        let keep_credentials = from.origin() == target.origin();
        Ok(Redirect {
            target,
            keep_credentials,
            changes_to_get,
        })
    }
}

/// A redirect that the policy allows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect {
    /// The absolute target.
    pub target: Url,
    /// Whether credentials may be sent to the target: only when it has the same scheme, host and
    /// port as the original request. Otherwise every credential header is dropped (SEC-023).
    pub keep_credentials: bool,
    /// Whether the request becomes a `GET` without a body (status 303).
    pub changes_to_get: bool,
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
        ConditionalHosts, Destination, EgressPolicy, EgressRefusal, FIXED_HOSTS, MAX_URL_LEN,
        RELEASE_API_HOST, WILDCARD_SUFFIXES,
    };
    use crate::fakes::FakeRandom;
    use crate::system::Random;
    use firecraft_model::Category;
    use firecraft_testkit::covers;
    use url::{Host, Url};

    fn check(text: &str) -> Result<Destination, EgressRefusal> {
        EgressPolicy::fixed().parse(text).map(|(_, d)| d)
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
        covers!("SEC-020");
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
            "https://my-db.europe-west1.firebasedatabase.app/x.json",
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
            "https://8.8.8.8/",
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
        // The extension has no public constructor yet; this test builds one from inside the
        // module to prove the matching a later stage will rely on.
        covers!("SEC-022", "SEC-025");
        let conditional = ConditionalHosts {
            emulator_hosts: vec![(Host::Domain(String::from("devbox.lan")), 8080)],
            release_check: true,
        };
        let policy = EgressPolicy::with_conditional(conditional);
        let dest = |text: &str| policy.parse(text).map(|(_, d)| d);
        assert_eq!(
            dest("http://devbox.lan:8080/"),
            Ok(Destination::UserEmulator)
        );
        assert_eq!(
            dest("https://devbox.lan:8080/"),
            Ok(Destination::UserEmulator)
        );
        assert_eq!(
            dest("http://devbox.lan:8081/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            dest("http://devbox.lan/"),
            Err(EgressRefusal::HostNotAllowed)
        );
        assert_eq!(
            dest("http://x.devbox.lan:8080/"),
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
    fn redirect_within_the_origin_keeps_credentials() {
        covers!("SEC-023");
        let from = Url::parse("https://firestore.googleapis.com/v1/a").unwrap();
        let redirect = EgressPolicy::fixed().redirect(&from, 307, "/v1/b").unwrap();
        assert_eq!(
            redirect.target.as_str(),
            "https://firestore.googleapis.com/v1/b"
        );
        assert!(redirect.keep_credentials);
        assert!(!redirect.changes_to_get);
    }

    #[test]
    fn redirect_to_another_allowed_host_drops_credentials() {
        covers!("SEC-023");
        let from = Url::parse("https://firestore.googleapis.com/v1/a").unwrap();
        let redirect = EgressPolicy::fixed()
            .redirect(&from, 302, "https://storage.googleapis.com/b")
            .unwrap();
        assert!(!redirect.keep_credentials);
        // A different port on loopback is a different origin too.
        let from = Url::parse("http://127.0.0.1:8080/a").unwrap();
        let redirect = EgressPolicy::fixed()
            .redirect(&from, 308, "http://127.0.0.1:9090/a")
            .unwrap();
        assert!(!redirect.keep_credentials);
        // `localhost` and `127.0.0.1` are different origins.
        let redirect = EgressPolicy::fixed()
            .redirect(&from, 308, "http://localhost:8080/a")
            .unwrap();
        assert!(!redirect.keep_credentials);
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

    #[test]
    fn only_listed_names_may_be_resolved() {
        covers!("SEC-020");
        let policy = EgressPolicy::fixed();
        for name in [
            "localhost",
            "firestore.googleapis.com",
            "db.firebaseio.com",
            "db.europe-west1.firebasedatabase.app",
        ] {
            assert!(policy.may_resolve(name), "{name}");
        }
        for name in [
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
    fn see_other_becomes_get() {
        covers!("SEC-023");
        let from = Url::parse("http://127.0.0.1:8080/a").unwrap();
        let redirect = EgressPolicy::fixed().redirect(&from, 303, "/b").unwrap();
        assert!(redirect.changes_to_get);
        assert!(redirect.keep_credentials);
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
}
