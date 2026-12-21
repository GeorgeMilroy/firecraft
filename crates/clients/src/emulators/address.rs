//! Where an emulator listens: the address a user types (CON-031, CON-035, CON-121, CON-122), and
//! the one rule for a host that an answer or a locator file names (CON-030).
//!
//! A host is a name, an IPv4 address in dotted decimal, or an IPv6 address; in an address the
//! user types, an IPv6 address is written in brackets so that its colons are not read as the port.
//! Loopback is exactly what the egress policy calls loopback: `127.0.0.1`, `::1` and the name
//! `localhost` (`firecraft_ports::egress`). No name is ever looked up to find out what it is.

use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::{PlatformKind, Url};

use super::EmulatorService;

/// The one name that means loopback (`firecraft_ports::egress::LOOPBACK_NAME`).
const LOOPBACK_NAME: &str = "localhost";

/// The longest host name, as DNS allows.
const MAX_NAME_LEN: usize = 253;

/// A host an emulator listens on.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum EmulatorHost {
    /// An IPv4 address.
    Ipv4(Ipv4Addr),
    /// An IPv6 address.
    Ipv6(Ipv6Addr),
    /// A host name, in lower case.
    Name(String),
}

impl EmulatorHost {
    /// `127.0.0.1`.
    pub const LOOPBACK_V4: Self = Self::Ipv4(Ipv4Addr::LOCALHOST);

    /// Reads a host: a name, an IPv4 address in dotted decimal, or an IPv6 address with or
    /// without brackets. A name is lower-cased; it must be labels of letters, digits and hyphens
    /// that neither start nor end with a hyphen, and its last label must not be a number, which a
    /// URL would read as an IPv4 address.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `clients.emulator_host_invalid`; nothing of the text is in it.
    pub fn parse(text: &str) -> Result<Self, Error> {
        read_host(text, true).map_err(|_| invalid(error_code!("clients.emulator_host_invalid")))
    }

    /// Whether the host is loopback as the egress policy says: `127.0.0.1`, `::1` or
    /// `localhost`.
    #[must_use]
    pub fn is_loopback(&self) -> bool {
        match self {
            Self::Ipv4(address) => *address == Ipv4Addr::LOCALHOST,
            Self::Ipv6(address) => *address == Ipv6Addr::LOCALHOST,
            Self::Name(name) => name == LOOPBACK_NAME,
        }
    }

    /// The host as a URL writes it: an IPv6 address in brackets.
    #[must_use]
    pub fn url_text(&self) -> String {
        match self {
            Self::Ipv4(address) => address.to_string(),
            Self::Ipv6(address) => format!("[{address}]"),
            Self::Name(name) => name.clone(),
        }
    }
}

/// Says whether the host is loopback, and nothing else: a host the user typed may name a machine
/// or a project (SEC-041).
impl fmt::Debug for EmulatorHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_loopback() {
            f.write_str("EmulatorHost(loopback)")
        } else {
            f.write_str("EmulatorHost(<other>)")
        }
    }
}

/// The scheme of an emulator address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scheme {
    /// Plain HTTP, as the emulators serve.
    Http,
    /// HTTPS, for an emulator behind a TLS proxy, on desktop only (CON-122); the certificate is
    /// validated as for any host (SEC-021).
    Https,
}

impl Scheme {
    /// The scheme as a URL writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

/// Where an emulator listens: scheme, host and port.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct EmulatorAddress {
    scheme: Scheme,
    host: EmulatorHost,
    port: u16,
}

impl EmulatorAddress {
    /// `http://<host>:<port>`.
    #[must_use]
    pub const fn http(host: EmulatorHost, port: u16) -> Self {
        Self {
            scheme: Scheme::Http,
            host,
            port,
        }
    }

    /// `<scheme>://<host>:<port>`, as a saved emulator connection holds it.
    #[must_use]
    pub const fn new(scheme: Scheme, host: EmulatorHost, port: u16) -> Self {
        Self { scheme, host, port }
    }

    /// The address prefilled for `service`: loopback at its default port (CON-031, KC-017).
    #[must_use]
    pub const fn default_for(service: EmulatorService) -> Self {
        Self::http(EmulatorHost::LOOPBACK_V4, service.default_port())
    }

    /// Reads an address the user typed on `platform`:
    /// `[http:// | https://] host : port [/]`, where the host is a name, an IPv4 address or an
    /// IPv6 address in brackets (CON-121) and the port is 1 to 65535. Without a scheme the
    /// address is `http`. `https` (CON-122) and a host other than loopback (CON-035) are
    /// desktop only: the web build's policy is fixed when it is built (SEC-070). On desktop a
    /// host other than loopback is accepted and [`EmulatorAddress::needs_warning`] says that the
    /// caller must show the warning of SEC-022 and have the user confirm it.
    ///
    /// # Errors
    ///
    /// `InvalidInput`, with the column of the first character that is wrong as the fact `column`
    /// (counted in characters from 1) and nothing of the text, and one of the codes:
    /// `clients.emulator_address_empty`, `…_scheme`, `…_host`, `…_ipv6_brackets`, `…_port`,
    /// `…_trailing`, `…_https_desktop_only`, `…_remote_desktop_only`.
    pub fn parse(text: &str, platform: PlatformKind) -> Result<Self, Error> {
        read_address(text, platform)
            .map_err(|refusal| invalid(refusal.code).with_fact(text!("column"), refusal.column))
    }

    /// The scheme.
    #[must_use]
    pub const fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// The host.
    #[must_use]
    pub const fn host(&self) -> &EmulatorHost {
        &self.host
    }

    /// The port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Whether the caller must show the warning that the traffic is not encrypted and have the
    /// user add the host explicitly (CON-035, SEC-022): any host other than loopback.
    #[must_use]
    pub fn needs_warning(&self) -> bool {
        !self.host.is_loopback()
    }

    /// The URL of the address's root, `/`: what the egress policy reads a host the user added
    /// from (`firecraft_ports::AddedEmulatorHost::of_url`), so that both read it with one parser.
    ///
    /// # Errors
    ///
    /// `Internal` with code `clients.url_invalid`, which an address this module read never gives.
    pub fn root_url(&self) -> Result<Url, Error> {
        self.url("/")
    }

    /// The URL of `path` at this address. `path` is one of this crate's constant paths.
    pub(crate) fn url(&self, path: &str) -> Result<Url, Error> {
        Url::parse(&format!(
            "{}://{}:{}{path}",
            self.scheme.as_str(),
            self.host.url_text(),
            self.port
        ))
        .map_err(|_| Error::new(Category::Internal, error_code!("clients.url_invalid")))
    }
}

/// Shows the scheme, whether the host is loopback, and the port.
impl fmt::Debug for EmulatorAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmulatorAddress")
            .field("scheme", &self.scheme)
            .field("host", &self.host)
            .field("port", &self.port)
            .finish()
    }
}

/// The emulator hosts the user already added, each with its port and the scheme the user chose
/// (CON-122), as the egress policy holds them (CON-035). Always empty on the web, where no host may
/// be added.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AddedHosts(Vec<EmulatorAddress>);

impl AddedHosts {
    /// No host.
    #[must_use]
    pub const fn none() -> Self {
        Self(Vec::new())
    }

    /// The hosts of `added`, each with its scheme and port.
    #[must_use]
    pub fn new(added: Vec<EmulatorAddress>) -> Self {
        Self(added)
    }

    /// The scheme the user chose for `host` at `port`, when it was added.
    fn scheme_of(&self, host: &EmulatorHost, port: u16) -> Option<Scheme> {
        self.0
            .iter()
            .find(|known| known.port == port && known.host == *host)
            .map(|known| known.scheme)
    }
}

/// Shows how many hosts there are, not their names (SEC-041).
impl fmt::Debug for AddedHosts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AddedHosts(<{}>)", self.0.len())
    }
}

/// The host to use for `text`, a host that a hub answer, a locator file or an Emulator UI answer
/// names for something listening at `port`, or `None` when it may not be used (CON-030).
///
/// It may be used when it is loopback, or when it is a host the user already added for that port
/// (`added`). The hub writes the wildcard addresses as their loopback form (KC-308), and a locator
/// file's origins are made connectable the same way (KC-019); should `0.0.0.0` or `::` still
/// appear, it is taken as the loopback address of its family, which a wildcard listener also
/// answers on. Every other host, and any text that is not a host, gives `None`, which the caller
/// counts and never asks the user about. A name is compared as text, never looked up.
#[must_use]
pub fn usable_host(text: &str, port: u16, added: &AddedHosts) -> Option<EmulatorHost> {
    usable_address(text, port, added).map(|address| address.host)
}

/// The address to use for `text` at `port`, under the rule of [`usable_host`], with the scheme
/// that goes with it: the one the user chose for an added host (CON-122), so that a host added
/// as `https` is never asked in clear, and `http` for loopback otherwise.
#[must_use]
pub fn usable_address(text: &str, port: u16, added: &AddedHosts) -> Option<EmulatorAddress> {
    let host = read_host(text, true).ok()?;
    let host = match host {
        EmulatorHost::Ipv4(address) if address.is_unspecified() => EmulatorHost::LOOPBACK_V4,
        EmulatorHost::Ipv6(address) if address.is_unspecified() => {
            EmulatorHost::Ipv6(Ipv6Addr::LOCALHOST)
        }
        other => other,
    };
    match added.scheme_of(&host, port) {
        Some(scheme) => Some(EmulatorAddress::new(scheme, host, port)),
        None if host.is_loopback() => Some(EmulatorAddress::http(host, port)),
        None => None,
    }
}

fn invalid(code: ErrorCode) -> Error {
    Error::new(Category::InvalidInput, code)
}

/// Why an address was refused, and the column of the first character that is wrong.
struct Refusal {
    code: ErrorCode,
    column: usize,
}

/// A host refused as a host, with the character offset where it goes wrong.
struct BadHost {
    at: usize,
}

/// Reads a host. `bare_ipv6` allows an IPv6 address without brackets, as the hub writes `host`.
fn read_host(text: &str, bare_ipv6: bool) -> Result<EmulatorHost, BadHost> {
    if let Some(inner) = text.strip_prefix('[') {
        let inner = inner.strip_suffix(']').ok_or(BadHost { at: 0 })?;
        return inner
            .parse::<Ipv6Addr>()
            .map(EmulatorHost::Ipv6)
            .map_err(|_| BadHost { at: 1 });
    }
    if text.contains(':') {
        if !bare_ipv6 {
            return Err(BadHost { at: 0 });
        }
        return text
            .parse::<Ipv6Addr>()
            .map(EmulatorHost::Ipv6)
            .map_err(|_| BadHost { at: 0 });
    }
    if let Ok(address) = text.parse::<Ipv4Addr>() {
        return Ok(EmulatorHost::Ipv4(address));
    }
    read_name(text).map(EmulatorHost::Name)
}

/// A host name: labels of ASCII letters, digits and hyphens, 1 to 63 characters each, neither
/// starting nor ending with a hyphen, at most 253 in all, the last not all digits.
fn read_name(text: &str) -> Result<String, BadHost> {
    if text.is_empty() || text.len() > MAX_NAME_LEN {
        return Err(BadHost { at: 0 });
    }
    let mut offset = 0_usize;
    let mut last_numeric = false;
    for label in text.split('.') {
        let bytes = label.as_bytes();
        if let Some(at) = bytes
            .iter()
            .position(|b| !(b.is_ascii_alphanumeric() || *b == b'-'))
        {
            // Character offset: the text is ASCII up to here, so bytes and characters agree.
            return Err(BadHost {
                at: offset.saturating_add(at),
            });
        }
        if bytes.is_empty() || bytes.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return Err(BadHost { at: offset });
        }
        last_numeric = bytes.iter().all(u8::is_ascii_digit);
        offset = offset.saturating_add(bytes.len()).saturating_add(1);
    }
    if last_numeric {
        return Err(BadHost { at: 0 });
    }
    Ok(text.to_ascii_lowercase())
}

fn read_address(text: &str, platform: PlatformKind) -> Result<EmulatorAddress, Refusal> {
    let refuse = |code: ErrorCode, at: usize| Refusal {
        code,
        column: at.saturating_add(1),
    };
    if text.is_empty() {
        return Err(refuse(error_code!("clients.emulator_address_empty"), 0));
    }
    let chars: Vec<char> = text.chars().collect();
    // The scheme, when the text has one.
    let (scheme, mut at) = match text.find("://") {
        Some(end) => {
            let written = text.get(..end).unwrap_or_default();
            let scheme = if written.eq_ignore_ascii_case("http") {
                Scheme::Http
            } else if written.eq_ignore_ascii_case("https") {
                Scheme::Https
            } else {
                return Err(refuse(error_code!("clients.emulator_address_scheme"), 0));
            };
            (scheme, written.chars().count().saturating_add(3))
        }
        None => (Scheme::Http, 0),
    };
    if scheme == Scheme::Https && platform == PlatformKind::Web {
        return Err(refuse(
            error_code!("clients.emulator_address_https_desktop_only"),
            0,
        ));
    }
    // The host runs to the colon before the port: after the closing bracket for IPv6.
    let host_starts = at;
    let host_ends = if chars.get(at) == Some(&'[') {
        chars
            .iter()
            .skip(at)
            .position(|c| *c == ']')
            .map(|offset| at.saturating_add(offset).saturating_add(1))
            .ok_or_else(|| refuse(error_code!("clients.emulator_address_host"), at))?
    } else {
        let colon = chars
            .iter()
            .skip(at)
            .position(|c| *c == ':')
            .map_or(chars.len(), |offset| at.saturating_add(offset));
        // A second colon in what would be the port means an IPv6 address without brackets.
        if chars
            .iter()
            .skip(colon.saturating_add(1))
            .any(|c| *c == ':')
        {
            return Err(refuse(
                error_code!("clients.emulator_address_ipv6_brackets"),
                at,
            ));
        }
        colon
    };
    let host_text: String = chars
        .get(host_starts..host_ends)
        .unwrap_or_default()
        .iter()
        .collect();
    let host = read_host(&host_text, false).map_err(|bad| {
        refuse(
            error_code!("clients.emulator_address_host"),
            host_starts.saturating_add(bad.at),
        )
    })?;
    at = host_ends;
    if chars.get(at) != Some(&':') {
        return Err(refuse(error_code!("clients.emulator_address_port"), at));
    }
    at = at.saturating_add(1);
    let digits = chars
        .iter()
        .skip(at)
        .take_while(|c| c.is_ascii_digit())
        .count();
    let port_text: String = chars
        .get(at..at.saturating_add(digits))
        .unwrap_or_default()
        .iter()
        .collect();
    let port = match port_text.parse::<u16>() {
        Ok(port) if port != 0 && digits <= 5 && !port_text.starts_with('0') => port,
        _ => return Err(refuse(error_code!("clients.emulator_address_port"), at)),
    };
    at = at.saturating_add(digits);
    if chars.get(at) == Some(&'/') {
        at = at.saturating_add(1);
    }
    if at < chars.len() {
        return Err(refuse(error_code!("clients.emulator_address_trailing"), at));
    }
    if !host.is_loopback() && platform == PlatformKind::Web {
        return Err(refuse(
            error_code!("clients.emulator_address_remote_desktop_only"),
            host_starts,
        ));
    }
    Ok(EmulatorAddress { scheme, host, port })
}

#[cfg(test)]
mod tests;
