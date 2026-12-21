//! What the files of the built web site may hold (REL-036, SEC-071, PRD-005): no address of a
//! host outside the page's own origin and the egress policy, and no tracking or analytics code.
//!
//! The browser test `the_built_site_carries_no_code_or_address_outside_the_release` reads every
//! file of the build with [`outside`] and the egress policy's allow list; the rules themselves
//! are tested here, on every machine.
//!
//! An address is a scheme of [`SCHEMES`] followed by `://` and a host, found in the bytes of any
//! file, text or WebAssembly: a module keeps its text as bytes, so an address it can request is
//! found there as in a script. `https://` with no host after it is not an address but the start
//! of one that code builds from parts, each of which the egress policy checks when the request
//! is made. A relative address is the page's own origin.

/// The schemes whose addresses are read: the ones a page can send a request, a beacon or a
/// socket to.
pub const SCHEMES: [&str; 4] = ["http", "https", "ws", "wss"];

/// Names that only analytics, tracking or error-reporting code of a third party carries, or the
/// browser call such code sends its reports with. None is part of the release (PRD-005).
pub const TRACKING: [&str; 16] = [
    "google-analytics",
    "googletagmanager",
    "gtag(",
    "doubleclick",
    "sendBeacon",
    "mixpanel",
    "segment.io",
    "hotjar",
    "plausible.io",
    "matomo",
    "sentry.io",
    "newrelic",
    "clarity.ms",
    "facebook.net",
    "amplitude.com",
    "posthog",
];

/// Addresses the build holds as text, never as a destination of the page's requests, each with
/// where it comes from. A new address in the build is not admitted until it is reviewed and
/// added here; the page's content security policy would refuse a request to any of them in any
/// case (SEC-070), which this list does not rely on.
pub const TEXT_ONLY: [(&str, &str); 13] = [
    (
        "https://www.googleapis.com",
        "the names of OAuth scopes, which are identifiers",
    ),
    (
        "https://console.cloud.google.com",
        "a link the user opens in a new tab (SEC-011)",
    ),
    (
        "https://console.developers.google.com",
        "a link in Google's error answers, shown to the user",
    ),
    (
        "https://myaccount.google.com",
        "the page where the user removes access by hand, opened in their own browser (SEC-011)",
    ),
    (
        "https://developer.mozilla.org",
        "a link in an error message of the WebAssembly bindings",
    ),
    (
        "https://github.com",
        "links in the comments and messages of dependencies",
    ),
    (
        "https://www.github.com",
        "links in the comments and messages of dependencies",
    ),
    ("https://www.w3.org", "the names of XML and SVG namespaces"),
    (
        "http://www.apache.org",
        "the licence notice of a bundled font",
    ),
    (
        "http://scripts.sil.org",
        "the licence notice of a bundled font",
    ),
    (
        "https://scripts.sil.org",
        "the licence notice of a bundled font",
    ),
    ("http://fontello.com", "the notice of a bundled icon font"),
    (
        "https://www.shadertoy.com",
        "a comment in a shader of the drawing library",
    ),
];

/// Hosts all of whose addresses in the build are text: a blog cited in a shader's comments.
const TEXT_ONLY_HOSTS: [&str; 1] = ["blog.demofox.org"];

/// Whether `host` is a name reserved for examples and tests (RFC 2606, RFC 6761), which no
/// request reaches: placeholders in the interface's hints.
#[must_use]
pub fn is_reserved_example(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    ["test", "example", "invalid", "localhost"]
        .iter()
        .any(|top| host.ends_with(&format!(".{top}")))
        || ["example.com", "example.net", "example.org"]
            .iter()
            .any(|name| host == *name || host.ends_with(&format!(".{name}")))
        || host == "host"
}

/// Whether `byte` may be part of a host name, an IP address in brackets, or a port.
const fn host_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'[' | b']' | b':' | b'_')
}

/// Every address in `bytes`, as `scheme://host[:port]`, in the order found, with the host in
/// lower case.
#[must_use]
pub fn addresses(bytes: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    let mut at = 0_usize;
    while let Some(offset) = bytes
        .get(at..)
        .and_then(|rest| rest.windows(3).position(|window| window == b"://"))
    {
        let mark = at.saturating_add(offset);
        at = mark.saturating_add(3);
        let before = bytes.get(..mark).unwrap_or_default();
        let letters = before
            .iter()
            .rev()
            .take_while(|byte| byte.is_ascii_alphabetic())
            .count();
        let scheme = before
            .get(before.len().saturating_sub(letters)..)
            .map(|scheme| String::from_utf8_lossy(scheme).to_ascii_lowercase())
            .unwrap_or_default();
        // `xhttps` is no scheme of ours: the scheme is the whole run of letters.
        if !SCHEMES.contains(&scheme.as_str()) {
            continue;
        }
        let after = bytes.get(at..).unwrap_or_default();
        let length = after.iter().take_while(|byte| host_byte(**byte)).count();
        let host = after.get(..length).unwrap_or_default();
        let host = String::from_utf8_lossy(host).to_ascii_lowercase();
        let host = host.trim_end_matches(['.', ':']);
        if host.is_empty() {
            continue;
        }
        found.push(format!("{scheme}://{host}"));
    }
    found
}

/// The host of an address `scheme://host[:port]`, without its port; an IPv6 address keeps its
/// brackets.
#[must_use]
pub fn host_of(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    if rest.starts_with('[') {
        return rest
            .find(']')
            .and_then(|end| rest.get(..=end))
            .unwrap_or(rest);
    }
    rest.split_once(':').map_or(rest, |(host, _)| host)
}

/// Whether `host` is a loopback address or name, which the egress policy always admits.
#[must_use]
pub fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host == "[::1]"
        || host
            .strip_prefix("127.")
            .is_some_and(|rest| rest.split('.').count() == 3)
}

/// What the file `name`, holding `bytes`, carries that is not part of the release: each address
/// whose host is not loopback, not admitted by `allowed`, not a reserved example name, and not
/// one of [`TEXT_ONLY`]; and each name of [`TRACKING`]; as `<name>: <what>`, each once.
#[must_use]
pub fn outside(name: &str, bytes: &[u8], allowed: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for address in addresses(bytes) {
        let host = host_of(&address);
        let text_only = TEXT_ONLY.iter().any(|(known, _)| {
            known
                .split_once("://")
                .is_some_and(|(scheme, known)| address == format!("{scheme}://{known}"))
        }) || TEXT_ONLY_HOSTS.contains(&host);
        if !is_loopback(host) && !allowed(host) && !is_reserved_example(host) && !text_only {
            let line = format!("{name}: {address}");
            if !found.contains(&line) {
                found.push(line);
            }
        }
    }
    for tracker in TRACKING {
        if bytes
            .windows(tracker.len())
            .any(|window| window.eq_ignore_ascii_case(tracker.as_bytes()))
        {
            found.push(format!("{name}: {tracker}"));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{addresses, host_of, is_loopback, is_reserved_example, outside};
    use crate::covers;

    #[test]
    fn addresses_are_read_from_text_and_from_the_bytes_of_a_module() {
        // An address in a script, in a module's data between other bytes, with a port, in
        // brackets; a scheme with letters before it is not ours, and a scheme with no host after
        // it is the start of an address built from parts.
        covers!("SEC-071", "PRD-005");
        let mut bytes = b"fetch('https://Firestore.googleapis.com/v1/projects')".to_vec();
        bytes.extend_from_slice(&[0, 159, 3]);
        bytes.extend_from_slice(b"http://127.0.0.1:4400/emulators\0wss://[::1]:9000/");
        bytes.extend_from_slice(b"\0xhttps://other.example/ ftp://files.example/ https://\0");
        bytes.extend_from_slice(b"'https://' + host");
        assert_eq!(
            addresses(&bytes),
            [
                "https://firestore.googleapis.com",
                "http://127.0.0.1:4400",
                "wss://[::1]:9000",
            ]
        );
        assert_eq!(
            host_of("https://firestore.googleapis.com"),
            "firestore.googleapis.com"
        );
        assert_eq!(host_of("http://127.0.0.1:4400"), "127.0.0.1");
        assert_eq!(host_of("wss://[::1]:9000"), "[::1]");
        assert!(is_loopback("127.0.0.1") && is_loopback("localhost") && is_loopback("[::1]"));
        assert!(!is_loopback("127.example") && !is_loopback("128.0.0.1"));
    }

    #[test]
    fn a_host_outside_the_allow_list_and_tracking_code_are_named_with_their_file() {
        // Only what `allowed` admits and loopback pass; each address is named once; a tracking
        // name is found whatever its case.
        covers!("SEC-071", "PRD-005");
        let allowed = |host: &str| host.ends_with(".googleapis.com");
        let page = b"<script src=\"https://www.googletagmanager.com/gtag/js\"></script>\
            fetch('https://firestore.googleapis.com/'); fetch('https://cdn.corp.internal/x');\
            fetch('https://cdn.corp.internal/y'); navigator.SENDBEACON('/x'); fetch('http://localhost:8080/')";
        assert_eq!(
            outside("index.html", page, &allowed),
            [
                "index.html: https://www.googletagmanager.com",
                "index.html: https://cdn.corp.internal",
                "index.html: googletagmanager",
                "index.html: sendBeacon",
            ]
        );
        assert!(outside("app.js", b"fetch('/canonical-origin.txt')", &allowed).is_empty());
        // Text the build holds that no request goes to: a reviewed address, an example name.
        let text = b"see https://www.w3.org/2000/svg and https://emulators.example.test:8443";
        assert!(outside("module", text, &allowed).is_empty());
        // The same host under another scheme is not the reviewed address.
        assert_eq!(
            outside("module", b"wss://www.w3.org/", &allowed),
            ["module: wss://www.w3.org"]
        );
        assert!(is_reserved_example("demo.example.com") && is_reserved_example("x.invalid"));
        assert!(!is_reserved_example("example.community"));
    }
}
