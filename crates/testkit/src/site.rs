//! What the files of the built web site may hold (REL-036, SEC-071, PRD-005): no address of a
//! host outside the page's own origin and the egress policy, and no tracking or analytics code.
//!
//! The browser test `the_built_site_carries_no_code_or_address_outside_the_release` reads every
//! file of the build with [`outside`] and the egress policy's allow list; the rules themselves
//! are tested here, on every machine.
//!
//! An address is a scheme of [`SCHEMES`] followed by `://` and a host, or `//` and a host with
//! no scheme (which `fetch` and `import()` read against the page's scheme), found in the bytes of
//! any file, text or WebAssembly: a module keeps its text as bytes, so an address it can request
//! is found there as in a script. In a module's data strings are packed with no separator, so a
//! scheme is the end of the run of letters before `://` (`...xhttps://`). Escaped forms of `/`
//! and `:` (`https:\/\/`, `\u002f`, `%2F`) are read as the characters they stand for. `https://`
//! with no host after it is not an address but the start of one that code builds from parts, each
//! of which the egress policy checks when the request is made; neither is a `//` followed by
//! something that is not shaped like a host (a comment, a path). A relative address is the page's
//! own origin.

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

/// Addresses the build holds as text, never as a destination of the page's requests, each exactly
/// as the scan reads it from the built files, with where it comes from. A new address in the
/// build is not admitted until it is reviewed and added here; the page's content security policy
/// would refuse a request to any of them in any case (SEC-070), which this list does not rely on.
///
/// In a module's data strings are packed with no separator, so the scan may read the start of
/// the next string as the end of an address's path (`.../apis/libraryChoose`). An entry with a
/// path therefore also admits itself followed by letters, digits, `_` and `-` only, which cannot
/// name another path, query or host ([`is_text_only`]); an entry without a path admits only
/// itself.
pub const TEXT_ONLY: [(&str, &str); 36] = [
    (
        "https://www.googleapis.com/auth/userinfo.email",
        "the name of an OAuth scope, an identifier",
    ),
    (
        "https://www.googleapis.com/auth/firebase.readonly",
        "the name of an OAuth scope, an identifier",
    ),
    (
        "https://www.googleapis.com/auth/datastore",
        "the name of an OAuth scope, an identifier",
    ),
    (
        "https://www.googleapis.com/auth/firebase",
        "the name of an OAuth scope, an identifier",
    ),
    (
        "https://www.googleapis.com/auth/firebase.database",
        "the name of an OAuth scope, an identifier",
    ),
    (
        "https://www.googleapis.com/auth/devstorage.read_write",
        "the name of an OAuth scope, an identifier",
    ),
    (
        "https://www.googleapis.com/auth/devstorage.read_only",
        "the name of an OAuth scope, an identifier",
    ),
    (
        "https://accounts.google.com/o/oauth2/v2/auth",
        "Google's sign-in page, opened in the user's own browser (SEC-011)",
    ),
    (
        "https://console.cloud.google.com/iam-admin/serviceaccounts",
        "a link the user opens in their own browser (SEC-011)",
    ),
    (
        "https://console.cloud.google.com/auth/overview/personal",
        "a link the user opens in their own browser (SEC-011)",
    ),
    (
        "https://console.cloud.google.com/apis/library",
        "a link the user opens in their own browser (SEC-011)",
    ),
    (
        "https://console.developers.google.com/auth/clients",
        "a link the user opens in their own browser (SEC-011)",
    ),
    (
        "https://console.firebase.google.com/project/",
        "the start of the page of a project's Firestore databases, before the project's ID: a link the user opens or copies (CON-115, SEC-011)",
    ),
    (
        "https://myaccount.google.com/permissions",
        "the page where the user removes access by hand, opened in their own browser (SEC-011)",
    ),
    (
        "https://json-schema.org/draft/2020-12/schema",
        "the `$schema` identifier of the settings file's schema",
    ),
    (
        "https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/typeof#description",
        "a comment in the script of the WebAssembly bindings",
    ),
    (
        "https://github.com/gfx-rs/wgpu/issues/",
        "an error message of the shader translator, which adds the issue's number",
    ),
    (
        "https://github.com/gfx-rs/wgpu/issues/5276",
        "an error message of the drawing library",
    ),
    (
        "https://github.com/gfx-rs/wgpu/issues/5320",
        "an error message of the shader translator",
    ),
    (
        "https://www.w3.org/TR/WGSL/#enable-extension",
        "an error message of the shader translator",
    ),
    (
        "https://www.w3.org/TR/WGSL/#language-extensions-sec",
        "an error message of the shader translator",
    ),
    (
        "https://www.w3.org/TR/WGSL/#filterable-triggering-rules",
        "an error message of the shader translator",
    ),
    (
        "https://www.w3.org/TR/WGSL/#diagnostic-severity",
        "an error message of the shader translator",
    ),
    (
        "https://github.com/emilk/egui/issues/5295",
        "a comment in a shader of the drawing library",
    ),
    (
        "https://www.shadertoy.com/view/llVGzG",
        "a comment in a shader of the drawing library",
    ),
    (
        "https://blog.demofox.org/2022/01/01/interleaved-gradient-noise-a-different-kind-of-low-discrepancy-sequence/",
        "a comment in a shader of the drawing library",
    ),
    (
        "https://github.com/rerun-io/rerun/",
        "a comment in a shader of the drawing library",
    ),
    (
        "http://www.apache.org/licenses/",
        "the licence text of a bundled font",
    ),
    (
        "http://scripts.sil.org/OFL",
        "the licence notice of a bundled font",
    ),
    (
        "https://scripts.sil.org/OFL",
        "the licence notice of a bundled font",
    ),
    (
        "https://github.com/rsms/inter",
        "the copyright notice of a bundled font",
    ),
    (
        "https://github.com/floriankarsten/space-grotesk",
        "the copyright notice of a bundled font",
    ),
    (
        "https://www.github.com/googlefonts/dm-mono",
        "the copyright notice of a bundled font",
    ),
    ("http://fontello.com", "the notice of a bundled icon font"),
    (
        "http://demo-no-project",
        "no address: the `http://` that the emulator code writes before a host it is given, packed before `demo-no-project`, the emulator CLI's name for no project",
    ),
    (
        "https://http",
        "no address: `https://` packed before `http://`, the two schemes taken off a pasted console address before its host is read (FS-210)",
    ),
];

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

/// Whether `byte` may be part of an address's path, query or fragment as it is written in code
/// or text: the characters of RFC 3986 without the quotes, brackets, commas and semicolons that
/// end a string or an argument around it.
const fn path_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'-' | b'.'
                | b'_'
                | b'~'
                | b'/'
                | b'?'
                | b'#'
                | b'@'
                | b'$'
                | b'&'
                | b'+'
                | b'='
                | b'%'
                | b':'
        )
}

/// Whether `byte` may stand before the `@` of an address, in the name and password that a browser
/// skips to find the host. The braces are those of a value put in by a script, `${name}@`.
const fn user_byte(byte: u8) -> bool {
    (path_byte(byte) && !matches!(byte, b'/' | b'?' | b'#'))
        || matches!(byte, b'!' | b'*' | b'(' | b')' | b',' | b';' | b'{' | b'}')
}

/// The escaped forms of `/`, `:` and `@` that a script, JSON or a URL may hold, each with the byte it
/// stands for: the JavaScript and JSON escapes, and a percent escape.
const ESCAPES: [(&[u8], u8); 13] = [
    (b"\\/", b'/'),
    (b"\\u002f", b'/'),
    (b"\\u003a", b':'),
    (b"\\u0040", b'@'),
    (b"\\u{2f}", b'/'),
    (b"\\u{3a}", b':'),
    (b"\\u{40}", b'@'),
    (b"\\x2f", b'/'),
    (b"\\x3a", b':'),
    (b"\\x40", b'@'),
    (b"%2f", b'/'),
    (b"%3a", b':'),
    (b"%40", b'@'),
];

/// `bytes` with each form of [`ESCAPES`] (in any case) written as the byte it stands for, so that
/// `https:\/\/host`, `\u002f\u002fhost` and `https%3A%2F%2Fhost` are read as addresses.
fn unescaped(bytes: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(bytes.len());
    let mut at = 0_usize;
    while let Some(rest) = bytes.get(at..).filter(|rest| !rest.is_empty()) {
        let escape = ESCAPES.iter().find(|(form, _)| {
            rest.get(..form.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(form))
        });
        if let Some((form, byte)) = escape {
            plain.push(*byte);
            at = at.saturating_add(form.len());
        } else {
            plain.extend_from_slice(rest.get(..1).unwrap_or_default());
            at = at.saturating_add(1);
        }
    }
    plain
}

/// Whether `host` (with no port) has the form of a name on the network or an IP address: a
/// bracketed address, or labels of letters, digits, `-` and `_` joined by dots, the last of
/// which is letters only (a top-level domain) or which are four numbers (an IPv4 address). An
/// address with no scheme is read only with such a host, so that a comment `// text` or a path
/// `a//b` is not taken for one.
fn host_shaped(host: &str) -> bool {
    if host.starts_with('[') {
        return host.ends_with(']');
    }
    let labels: Vec<&str> = host.split('.').collect();
    let well_formed = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        });
    let last = labels.last().copied().unwrap_or_default();
    well_formed
        && ((last.len() >= 2 && last.bytes().all(|byte| byte.is_ascii_alphabetic()))
            || (labels.len() == 4
                && labels
                    .iter()
                    .all(|label| label.bytes().all(|byte| byte.is_ascii_digit()))))
}

/// Every address in `bytes`, in the order found, as written (`scheme://host[:port][path]`, or
/// `//host[:port][path]` for one with no scheme), with the scheme and the host in lower case.
#[must_use]
pub fn addresses(bytes: &[u8]) -> Vec<String> {
    read(bytes)
        .into_iter()
        .map(|(address, _)| address)
        .collect()
}

/// [`addresses`], each with whether a control character ends it: in a module's data, that is a
/// byte of a number and not of a text.
fn read(bytes: &[u8]) -> Vec<(String, bool)> {
    let bytes = unescaped(bytes);
    let mut found = Vec::new();
    let mut at = 0_usize;
    while let Some(offset) = bytes
        .get(at..)
        .and_then(|rest| rest.windows(2).position(|window| window == b"//"))
    {
        let mark = at.saturating_add(offset);
        at = mark.saturating_add(2);
        let before = bytes.get(..mark).unwrap_or_default();
        // `scheme://`: the scheme is the end of the run of letters before the colon, as in a
        // module's data, where strings are packed with no separator (`...xhttps://`). Any other
        // scheme (`ftp://`, `file://`) is no request of the page's.
        let scheme = match before.strip_suffix(b":") {
            Some(letters) => {
                let Some(scheme) = SCHEMES.iter().find(|scheme| {
                    letters
                        .len()
                        .checked_sub(scheme.len())
                        .and_then(|start| letters.get(start..))
                        .is_some_and(|end| end.eq_ignore_ascii_case(scheme.as_bytes()))
                }) else {
                    continue;
                };
                Some(*scheme)
            }
            None => None,
        };
        let after = bytes.get(at..).unwrap_or_default();
        let length = after.iter().take_while(|byte| host_byte(**byte)).count();
        let host = after.get(..length).unwrap_or_default();
        let host = String::from_utf8_lossy(host).to_ascii_lowercase();
        let rest = after.get(length..).unwrap_or_default();
        // `name:password@`: what stands before it is no host, however it looks, so all of it is kept.
        let user = rest.iter().take_while(|byte| user_byte(**byte)).count();
        let user = rest.get(..user).unwrap_or_default();
        let user = user.iter().rposition(|byte| *byte == b'@');
        let host = match user {
            Some(_) => &host,
            None => host.trim_end_matches(['.', ':']),
        };
        if host.is_empty() && user.is_none() {
            continue;
        }
        // With no scheme, only the form tells an address from other text: that of the host a
        // browser would go to, which is the one after the `@`.
        let reached = match user {
            Some(end) => {
                let after = rest.get(end.saturating_add(1)..).unwrap_or_default();
                let length = after.iter().take_while(|byte| host_byte(**byte)).count();
                String::from_utf8_lossy(after.get(..length).unwrap_or_default())
                    .trim_end_matches(['.', ':'])
                    .to_owned()
            }
            None => host.to_owned(),
        };
        // The name before the `@` counts too: that sign may belong to a text packed after a host.
        if scheme.is_none() && !host_shaped(host_of(&reached)) && !host_shaped(host_of(host)) {
            continue;
        }
        let mut before_control = false;
        let path = if host.len() == length {
            let user = user.map_or(0, |end| end.saturating_add(1));
            let path = rest
                .iter()
                .enumerate()
                .take_while(|(index, byte)| *index < user || path_byte(**byte))
                .count();
            before_control = rest.get(path).is_some_and(u8::is_ascii_control);
            let path = String::from_utf8_lossy(rest.get(..path).unwrap_or_default()).into_owned();
            path.trim_end_matches(['.', ':', '?', '#', '&', '=', '+'])
                .to_owned()
        } else {
            String::new()
        };
        at = at.saturating_add(host.len());
        let scheme = scheme.map_or(String::new(), |s| format!("{s}:"));
        found.push((format!("{scheme}//{host}{path}"), before_control));
    }
    found
}

/// The host of an address `[scheme:]//host[:port][path]`, without its port or path; an IPv6
/// address keeps its brackets. An address with a name or a password before an `@` gives all of
/// that too, which is no host and so is never an admitted one.
#[must_use]
pub fn host_of(address: &str) -> &str {
    let rest = address.split_once("//").map_or(address, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if rest.contains('@') {
        return rest;
    }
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

/// Whether `address`, as [`addresses`] reads it, is one of [`TEXT_ONLY`]: equal to an entry, or
/// an entry with a path followed only by letters, digits, `_` and `-`, the start of the string
/// packed after it.
#[must_use]
pub fn is_text_only(address: &str) -> bool {
    TEXT_ONLY.iter().any(|(known, _)| {
        let has_path = known
            .split_once("//")
            .is_some_and(|(_, rest)| rest.contains('/'));
        address == *known
            || (has_path
                && address.strip_prefix(known).is_some_and(|tail| {
                    tail.bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                }))
    })
}

/// Whether `address` is an entry of [`TEXT_ONLY`] with a path, followed by the first bytes of a
/// number that a module's data holds right after the string: a pointer or a length has four bytes,
/// the last of them zero, so at most three can look like text. The host is that of the entry.
fn is_text_before_a_number(address: &str) -> bool {
    TEXT_ONLY.iter().any(|(known, _)| {
        known
            .split_once("//")
            .is_some_and(|(_, rest)| rest.contains('/'))
            && address
                .strip_prefix(known)
                .is_some_and(|tail| tail.len() <= 3)
    })
}

/// What the file `name`, holding `bytes`, carries that is not part of the release: each address
/// whose host is not loopback, not admitted by `allowed`, not a reserved example name, and that
/// is not one of [`TEXT_ONLY`]; and each name of [`TRACKING`]; as `<name>: <what>`, each once.
#[must_use]
pub fn outside(name: &str, bytes: &[u8], allowed: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (address, before_control) in read(bytes) {
        let host = host_of(&address);
        if !is_loopback(host)
            && !allowed(host)
            && !is_reserved_example(host)
            && !is_text_only(&address)
            && !(before_control && is_text_before_a_number(&address))
        {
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
    use super::{
        TEXT_ONLY, addresses, host_of, is_loopback, is_reserved_example, is_text_only, outside,
    };
    use crate::covers;

    #[test]
    fn addresses_are_read_from_text_and_from_the_bytes_of_a_module() {
        // An address in a script, in a module's data between other bytes, with a port, in
        // brackets, and after the letters of the string packed before it; another scheme is not
        // ours, and a scheme with no host after it is the start of an address built from parts.
        covers!("SEC-071", "PRD-005");
        let mut bytes = b"fetch('https://Firestore.googleapis.com/v1/projects')".to_vec();
        bytes.extend_from_slice(&[0, 159, 3]);
        bytes.extend_from_slice(b"http://127.0.0.1:4400/emulators\0wss://[::1]:9000/");
        bytes.extend_from_slice(b"\0xhttps://other.example/ ftp://files.example/ https://\0");
        bytes.extend_from_slice(b"'https://' + host");
        assert_eq!(
            addresses(&bytes),
            [
                "https://firestore.googleapis.com/v1/projects",
                "http://127.0.0.1:4400/emulators",
                "wss://[::1]:9000/",
                "https://other.example/",
            ]
        );
        assert_eq!(
            host_of("https://firestore.googleapis.com/v1/projects"),
            "firestore.googleapis.com"
        );
        assert_eq!(host_of("http://127.0.0.1:4400/emulators"), "127.0.0.1");
        assert_eq!(host_of("wss://[::1]:9000/"), "[::1]");
        assert_eq!(host_of("//cdn.example.net/x.js"), "cdn.example.net");
        assert!(is_loopback("127.0.0.1") && is_loopback("localhost") && is_loopback("[::1]"));
        assert!(!is_loopback("127.example") && !is_loopback("128.0.0.1"));
    }

    #[test]
    fn an_address_without_a_scheme_or_written_with_escapes_is_read() {
        // `//host`, which `fetch` and `import()` read against the page's scheme; `/` and `:`
        // escaped for JavaScript, JSON or a URL; a scheme after letters in any case.
        covers!("SEC-071");
        for (text, address) in [
            ("import('//cdn.evil.net/x.js')", "//cdn.evil.net/x.js"),
            ("fetch(\"//203.0.113.9:8080/p\")", "//203.0.113.9:8080/p"),
            ("\"https:\\/\\/evil.net\\/c\"", "https://evil.net/c"),
            ("'https\\u003a\\u002f\\u002fevil.net'", "https://evil.net"),
            ("'\\u002F\\u002Fevil.net/x'", "//evil.net/x"),
            ("?next=https%3A%2F%2Fevil.net%2Fp", "https://evil.net/p"),
            ("data:abcWSS://Evil.Net/s", "wss://evil.net/s"),
            ("'https\\x3a\\x2F\\x2fevil.net/x'", "https://evil.net/x"),
            ("'\\u{2f}\\u{2F}evil.net/x'", "//evil.net/x"),
            ("//evil.net(a@b)", "//evil.net(a@b"),
            // The host is the one after the `@`.
            ("fetch('//x@evil.example/p')", "//x@evil.example/p"),
            ("fetch('//x\\x40evil.example/p')", "//x@evil.example/p"),
            (
                "fetch(`https://${x}@evil.example/p`)",
                "https://${x}@evil.example/p",
            ),
            ("fetch(`//${x}@evil.example/p`)", "//${x}@evil.example/p"),
            (
                "?u=https%3A%2F%2Fx%40evil.example",
                "https://x@evil.example",
            ),
        ] {
            assert_eq!(addresses(text.as_bytes()), [address], "{text}");
        }
        // A comment, a path with a doubled slash and a scheme that is not ours are no address.
        for text in [
            "// see below",
            "//! docs",
            "a//b",
            "a//b/c",
            "file:///etc/hosts",
            "ftp://files.example.net/",
            "x = y // 2.5",
            "//x@y",
            "//${x}/@y",
        ] {
            assert_eq!(addresses(text.as_bytes()), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn a_host_outside_the_allow_list_and_tracking_code_are_named_with_their_file() {
        // Only what `allowed` admits and loopback pass; each address is named once; a tracking
        // name is found whatever its case.
        covers!("SEC-071", "PRD-005");
        let allowed = |host: &str| host.ends_with(".googleapis.com");
        let page = b"<script src=\"https://www.googletagmanager.com/gtag/js\"></script>\
            fetch('https://firestore.googleapis.com/'); fetch('https://cdn.corp.internal/x');\
            fetch('https://cdn.corp.internal/x'); navigator.SENDBEACON('/x'); fetch('http://localhost:8080/')";
        assert_eq!(
            outside("index.html", page, &allowed),
            [
                "index.html: https://www.googletagmanager.com/gtag/js",
                "index.html: https://cdn.corp.internal/x",
                "index.html: googletagmanager",
                "index.html: sendBeacon",
            ]
        );
        assert!(outside("app.js", b"fetch('/canonical-origin.txt')", &allowed).is_empty());
        // Text the build holds that no request goes to: a reviewed address, the same followed by
        // the string packed after it, an example name.
        let text = b"see https://www.w3.org/TR/WGSL/#diagnostic-severity and \
            https://console.cloud.google.com/apis/libraryChoose and \
            https://console.firebase.google.com/project/H and https://http:// and \
            https://emulators.example.test:8443";
        assert!(outside("module", text, &allowed).is_empty());
        // A number packed after the text, whose first bytes look like text; not a longer path, and
        // not a host that goes on.
        let packed = b"https://www.googleapis.com/auth/firebase.readonly?p\x13\0\x31\0\0\0";
        assert!(outside("module", packed, &|_| false).is_empty());
        for longer in [
            "https://www.googleapis.com/auth/firebase.readonly?p=1\0",
            "https://www.googleapis.com/auth/firebase.readonly?p ",
            "http://fontello.com.x\0",
        ] {
            assert_eq!(outside("module", longer.as_bytes(), &|_| false).len(), 1);
        }
        // Only the admitted address: not another path on its host, not the same under another
        // scheme, not the address with another path or a host after it, not a host given without
        // a path followed by more letters.
        for (text, found) in [
            (
                "https://github.com/evil/x",
                "module: https://github.com/evil/x",
            ),
            (
                "wss://www.w3.org/TR/WGSL/#diagnostic-severity",
                "module: wss://www.w3.org/TR/WGSL/#diagnostic-severity",
            ),
            (
                "https://console.cloud.google.com/apis/library/x",
                "module: https://console.cloud.google.com/apis/library/x",
            ),
            (
                "https://console.firebase.google.com/project/x/settings",
                "module: https://console.firebase.google.com/project/x/settings",
            ),
            (
                "https://console.firebase.google.com/u/0",
                "module: https://console.firebase.google.com/u/0",
            ),
            // What follows the two packed schemes is read as an address of its own.
            ("https://http://evil.net/c", "module: http://evil.net/c"),
            ("https://http.evil.net", "module: https://http.evil.net"),
            ("https://http/c", "module: https://http/c"),
            // A browser goes to the host after the `@`.
            (
                "https://http:@evil.net/c",
                "module: https://http:@evil.net/c",
            ),
            (
                "https://http.@evil.net/c",
                "module: https://http.@evil.net/c",
            ),
            (
                "https://firestore.googleapis.com:p@evil.net/",
                "module: https://firestore.googleapis.com:p@evil.net/",
            ),
            (
                "https://firestore.googleapis.com:!@evil.net/",
                "module: https://firestore.googleapis.com:!@evil.net/",
            ),
            (
                r"https:\/\/firestore.googleapis.com\u0040evil.net",
                "module: https://firestore.googleapis.com@evil.net",
            ),
            (
                "//firestore.googleapis.com:@evil.net/",
                "module: //firestore.googleapis.com:@evil.net/",
            ),
            ("https://:p@evil.net/", "module: https://:p@evil.net/"),
            (
                "https://github.com/rsms/inter.evil.net",
                "module: https://github.com/rsms/inter.evil.net",
            ),
            (
                "http://fontello.community",
                "module: http://fontello.community",
            ),
            ("//github.com/rsms/inter", "module: //github.com/rsms/inter"),
        ] {
            assert_eq!(
                outside("module", text.as_bytes(), &allowed),
                [found],
                "{text}"
            );
        }
        assert!(is_reserved_example("demo.example.com") && is_reserved_example("x.invalid"));
        assert!(!is_reserved_example("example.community"));
    }

    #[test]
    fn each_text_only_address_is_read_back_as_itself() {
        // An entry the scan would read otherwise could never match.
        covers!("SEC-071");
        for (address, _) in TEXT_ONLY {
            assert_eq!(addresses(address.as_bytes()), [address]);
            assert!(is_text_only(address), "{address}");
        }
    }
}
