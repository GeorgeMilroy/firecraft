//! The content security policy of the web build (SEC-070), generated from the egress allow list.
//!
//! The hosts come from `crates/ports/src/egress.rs`, the one place that lists them, read as Rust
//! tokens: xtask may not depend on `firecraft-ports` (ARC-010), and a second copy of the list here
//! would drift from the one the HTTP adapters enforce.

use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use sha2::{Digest as _, Sha256};

/// The source file the hosts are read from, relative to the workspace root.
pub const EGRESS_SOURCE: &str = "crates/ports/src/egress.rs";

/// The loopback address the egress policy admits besides the name `localhost`. The policy in
/// `egress.rs` writes it as a parsed address, not as a constant this file could read. Its other
/// loopback address, `::1`, has no form in a content security policy, so the web build cannot
/// reach an emulator by that address.
const LOOPBACK_ADDRESS: &str = "127.0.0.1";

/// The style attributes the toolkit writes with `setAttribute("style", …)` when it starts:
/// eframe 0.38.1, `src/web/embedded_views.rs`, `Elements::new`, on the container of embedded views
/// and on its input element. A policy refuses a style attribute unless `style-src-attr` admits
/// it, and only `'unsafe-hashes'` with its hash admits one exact value (observed in Edge 159 with
/// the M0 app: two `style-src-attr` violations with exactly these hashes, at the start). Styles
/// the toolkit sets through the CSS object model need nothing (KC-228). If eframe changes either
/// text, the smoke test `the_page_runs_with_no_policy_violation` reports the violation.
pub const TOOLKIT_STYLE_ATTRIBUTES: &[&str] = &[
    "position: absolute; left: 0px; top: 0px; width: 0; height: 0; z-index: 0; \
     pointer-events: none;",
    "display: none;",
];

/// The hosts of the egress allow list, as `egress.rs` declares them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hosts {
    /// `FIXED_HOSTS`: reached over HTTPS on the default port.
    pub fixed: Vec<String>,
    /// `WILDCARD_SUFFIXES`: any real subdomain, over HTTPS.
    pub wildcard_suffixes: Vec<String>,
    /// `LOOPBACK_NAME`: reached over HTTP on any port, as is `127.0.0.1`.
    pub loopback_name: String,
}

/// Reads the hosts from the text of `egress.rs`.
pub fn hosts(source: &str) -> Result<Hosts, String> {
    let tokens: Vec<TokenTree> = TokenStream::from_str(source)
        .map_err(|error| format!("{EGRESS_SOURCE} does not tokenize: {error}"))?
        .into_iter()
        .collect();
    let list = |name: &str| -> Result<Vec<String>, String> {
        let value = constant(&tokens, name)?;
        match value.as_slice() {
            [TokenTree::Punct(and), TokenTree::Group(group)]
                if and.as_char() == '&' && group.delimiter() == Delimiter::Bracket =>
            {
                group
                    .stream()
                    .into_iter()
                    .filter(
                        |token| !matches!(token, TokenTree::Punct(comma) if comma.as_char() == ','),
                    )
                    .map(|token| host(&token, name))
                    .collect()
            }
            _ => Err(format!(
                "{EGRESS_SOURCE}: `{name}` is not written as `&[\"host\", …]`"
            )),
        }
    };
    let fixed = list("FIXED_HOSTS")?;
    let wildcard_suffixes = list("WILDCARD_SUFFIXES")?;
    let loopback_name = match constant(&tokens, "LOOPBACK_NAME")?.as_slice() {
        [token] => host(token, "LOOPBACK_NAME")?,
        _ => {
            return Err(format!(
                "{EGRESS_SOURCE}: `LOOPBACK_NAME` is not a string literal"
            ));
        }
    };
    if fixed.is_empty() {
        return Err(format!("{EGRESS_SOURCE}: `FIXED_HOSTS` is empty"));
    }
    Ok(Hosts {
        fixed,
        wildcard_suffixes,
        loopback_name,
    })
}

/// The tokens between `=` and `;` of the top-level `const <name>`.
fn constant(tokens: &[TokenTree], name: &str) -> Result<Vec<TokenTree>, String> {
    let mut iter = tokens.iter();
    while let Some(token) = iter.next() {
        let is_const = matches!(token, TokenTree::Ident(ident) if ident == "const");
        if is_const && matches!(iter.clone().next(), Some(TokenTree::Ident(ident)) if ident == name)
        {
            return Ok(iter
                .skip_while(|token| !is_punct(token, '='))
                .skip(1)
                .take_while(|token| !is_punct(token, ';'))
                .cloned()
                .collect());
        }
    }
    Err(format!("{EGRESS_SOURCE} declares no `const {name}`"))
}

fn is_punct(token: &TokenTree, c: char) -> bool {
    matches!(token, TokenTree::Punct(punct) if punct.as_char() == c)
}

/// A plain string literal holding a host name. Anything else is refused, so that nothing but a
/// host name can reach the policy, where a space or a `;` would add a source or a directive.
fn host(token: &TokenTree, constant: &str) -> Result<String, String> {
    let TokenTree::Literal(literal) = token else {
        return Err(format!(
            "{EGRESS_SOURCE}: `{constant}` holds `{token}`, not a string literal"
        ));
    };
    let written = literal.to_string();
    let name = written
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-'))
        })
        .ok_or_else(|| {
            format!(
                "{EGRESS_SOURCE}: `{constant}` holds {written}, which is not a plain lower-case \
                 host name"
            )
        })?;
    Ok(name.to_owned())
}

/// The policy for a page whose inline scripts (the import map and the loader) and inline style
/// have these SHA-256 hashes (in base64).
///
/// Everything not named falls back to `default-src 'none'`: no fonts, frames, plugins or media.
/// `img-src 'self'` admits the page's tab icon, a file of the build: a favicon is fetched as an
/// image and is governed by `img-src`, and without the directive a browser that shows the icon
/// reports a violation for it. No other image source is admitted (no `data:`, no other origin).
/// Two kinds of directive do not reach `default-src` and are therefore named: `worker-src`
/// falls back to `script-src` (through `child-src`), whose `'self'` would admit any script on the
/// origin as a worker, so it is `'none'`; `base-uri` and `form-action` have no fallback at all. A
/// policy in a `meta` element cannot carry `frame-ancestors` or `report-uri` (KC-094), so neither
/// is here: the app refuses a frame of another origin in code (SEC-075), and a deployment that
/// sends headers adds both.
///
/// Trusted Types (`require-trusted-types-for 'script'; trusted-types 'none'`) make every
/// injection sink of the DOM (`innerHTML`, a script's `src` or text, `eval` and the like) refuse a
/// plain string, and allow no policy that could make one trusted: neither the generated script
/// nor the loader uses such a sink, so the page loses nothing. Browsers without Trusted Types
/// ignore both directives.
///
/// A policy in the page cannot name its own origin, so `script-src` admits the generated script
/// through `'self'`, which also admits any other script the host serves on that origin (KC-099),
/// and `img-src` admits the icon the same way. The stricter form, the script and the icon each by
/// its exact URL and no `'self'` in either directive (KC-107), belongs to the policy the host
/// sends as a header; the web smoke tests serve the build with it.
pub fn policy(hosts: &Hosts, scripts_sha256: &[&str], style_sha256: &str) -> String {
    let mut connect = vec![String::from("'self'")];
    connect.extend(hosts.fixed.iter().map(|host| format!("https://{host}")));
    connect.extend(
        hosts
            .wildcard_suffixes
            .iter()
            .map(|suffix| format!("https://*.{suffix}")),
    );
    connect.push(format!("http://{LOOPBACK_ADDRESS}:*"));
    connect.push(format!("http://{}:*", hosts.loopback_name));
    [
        String::from("default-src 'none'"),
        // `'self'` admits the generated JavaScript, which the loader imports; the import map and
        // the loader are admitted by their hashes, and `'wasm-unsafe-eval'` lets the page compile
        // the module. `worker-src` would fall back to this directive, and is named below.
        format!(
            "script-src 'self' {} 'wasm-unsafe-eval'",
            scripts_sha256
                .iter()
                .map(|hash| format!("'sha256-{hash}'"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        format!("style-src 'sha256-{style_sha256}'"),
        // Exactly the toolkit's two style attributes, by their hashes; no other.
        format!(
            "style-src-attr 'unsafe-hashes' {}",
            TOOLKIT_STYLE_ATTRIBUTES
                .iter()
                .map(|css| format!("'sha256-{}'", BASE64.encode(Sha256::digest(css.as_bytes()))))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        // The tab icon, the build's one image; the header form names it by its URL.
        String::from("img-src 'self'"),
        // `'self'` admits the module, which the loader fetches.
        format!("connect-src {}", connect.join(" ")),
        // No workers: not even a script of this origin.
        String::from("worker-src 'none'"),
        String::from("base-uri 'none'"),
        String::from("form-action 'none'"),
        String::from("require-trusted-types-for 'script'"),
        String::from("trusted-types 'none'"),
    ]
    .join("; ")
}

/// The policy a host sends as a response header for a page that declares `page_policy`
/// (REL-032, KC-107): the same policy, with the script and the icon each admitted by its exact
/// URL instead of `'self'` (which would admit any script or image the host serves on the origin,
/// KC-099), and with `frame-ancestors 'none'`, which only a header can carry (KC-094). Nothing
/// else changes, Trusted Types included (a page policy without them is refused); no address for
/// violation reports is added. The web smoke tests serve the build with the same changes
/// (`strict_policy` of the test kit), and the test below holds the two to the same example.
pub fn header_policy(
    page_policy: &str,
    script_url: &str,
    icon_url: &str,
) -> Result<String, String> {
    for (url, kind, suffix) in [
        (script_url, "a script", ".js"),
        (icon_url, "an icon", ".png"),
    ] {
        let url_is_plain = url.starts_with("https://")
            && !url.contains([' ', ';', ',', '\'', '"'])
            && url.ends_with(suffix);
        if !url_is_plain {
            return Err(format!(
                "`{url}` is not an https URL of {kind} that a policy can name"
            ));
        }
    }
    let (mut script_named, mut icon_named) = (false, false);
    let mut directives: Vec<String> = Vec::new();
    for directive in page_policy.split(';') {
        let words: Vec<&str> = directive.split_whitespace().collect();
        let Some(&name) = words.first() else {
            continue;
        };
        if name == "frame-ancestors" || name.starts_with("report-") {
            return Err(format!("the page's policy already has `{name}`"));
        }
        if name == "script-src" && words.contains(&"'self'") {
            script_named = true;
            directives.push(
                words
                    .iter()
                    .map(|word| if *word == "'self'" { script_url } else { word })
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        } else if name == "img-src" {
            // The icon is the build's one image: `img-src` admits it and nothing else.
            if words != ["img-src", "'self'"] {
                return Err(format!(
                    "the page's policy has `{}`, not `img-src 'self'`",
                    words.join(" ")
                ));
            }
            icon_named = true;
            directives.push(format!("img-src {icon_url}"));
        } else {
            directives.push(words.join(" "));
        }
    }
    if !script_named {
        return Err(String::from("the page's policy has no `script-src 'self'`"));
    }
    if !icon_named {
        return Err(String::from("the page's policy has no `img-src 'self'`"));
    }
    // The header must not be weaker than the page: Trusted Types stay on.
    for required in ["require-trusted-types-for 'script'", "trusted-types 'none'"] {
        if !directives.iter().any(|directive| directive == required) {
            return Err(format!("the page's policy has no `{required}`"));
        }
    }
    directives.push(String::from("frame-ancestors 'none'"));
    Ok(directives.join("; "))
}

#[cfg(test)]
mod tests {
    use super::{Hosts, header_policy, hosts, policy};
    use firecraft_testkit::covers;

    const SOURCE: &str = r#"
        //! The egress policy.
        pub const FIXED_HOSTS: &[&str] = &[
            "oauth2.googleapis.com",
            "firestore.googleapis.com",
        ];
        /// Subdomains.
        pub const WILDCARD_SUFFIXES: &[&str] = &["firebaseio.com"];
        pub const LOOPBACK_NAME: &str = "localhost";
        pub const fn none() -> u8 { 0 }
    "#;

    #[test]
    fn reads_the_hosts_from_the_egress_source() {
        covers!("SEC-070");
        assert_eq!(
            hosts(SOURCE).unwrap(),
            Hosts {
                fixed: vec![
                    String::from("oauth2.googleapis.com"),
                    String::from("firestore.googleapis.com"),
                ],
                wildcard_suffixes: vec![String::from("firebaseio.com")],
                loopback_name: String::from("localhost"),
            }
        );
    }

    #[test]
    fn refuses_a_host_that_could_change_the_policy() {
        covers!("SEC-070");
        for bad in [
            "\"evil.example; script-src *\"",
            "\"a.example b.example\"",
            "\"Upper.example\"",
            "r\"raw.example\"",
            "\"\"",
            "HOST",
        ] {
            let source = SOURCE.replace("\"firestore.googleapis.com\"", bad);
            assert!(hosts(&source).is_err(), "{bad} was accepted");
        }
        let missing = SOURCE.replace("WILDCARD_SUFFIXES", "OTHER");
        assert!(hosts(&missing).is_err());
    }

    #[test]
    fn the_policy_admits_the_loader_the_style_the_allow_list_and_loopback_only() {
        covers!("SEC-070");
        let hosts = hosts(SOURCE).unwrap();
        assert_eq!(
            policy(&hosts, &["MAP", "LOADER"], "STYLE"),
            "default-src 'none'; \
             script-src 'self' 'sha256-MAP' 'sha256-LOADER' 'wasm-unsafe-eval'; \
             style-src 'sha256-STYLE'; \
             style-src-attr 'unsafe-hashes' 'sha256-aMIHsXDhZE43g0AJTpwSiJBhfRGaZ8D6AZ/PGHInLIY=' \
             'sha256-biLFinpqYMtWHmXfkA1BPeCY0/fNt46SAZ+BBk5YUog='; \
             img-src 'self'; \
             connect-src 'self' https://oauth2.googleapis.com https://firestore.googleapis.com \
             https://*.firebaseio.com http://127.0.0.1:* http://localhost:*; \
             worker-src 'none'; base-uri 'none'; form-action 'none'; \
             require-trusted-types-for 'script'; trusted-types 'none'"
        );
    }

    #[test]
    fn the_header_form_names_the_script_and_the_icon_by_url_and_refuses_framing() {
        covers!("SEC-070", "REL-032");
        // The example of the test kit's `admits_the_script_and_the_icon_by_url_in_the_strict_policy`,
        // with https URLs, gives the same directives, and `frame-ancestors 'none'` after them.
        let page = "default-src 'none'; script-src 'self' 'sha256-M' 'sha256-L' \
                    'wasm-unsafe-eval'; style-src 'sha256-S'; img-src 'self'; connect-src 'self' \
                    http://localhost:*; require-trusted-types-for 'script'; trusted-types 'none'";
        let (script, icon) = (
            "https://firecraft.example/app-1.js",
            "https://firecraft.example/icon-1.png",
        );
        assert_eq!(
            header_policy(page, script, icon).unwrap(),
            "default-src 'none'; script-src https://firecraft.example/app-1.js 'sha256-M' \
             'sha256-L' 'wasm-unsafe-eval'; style-src 'sha256-S'; \
             img-src https://firecraft.example/icon-1.png; connect-src 'self' \
             http://localhost:*; require-trusted-types-for 'script'; trusted-types 'none'; \
             frame-ancestors 'none'"
        );
        // A page policy without Trusted Types is refused rather than copied weaker.
        let untyped = page.replace("; trusted-types 'none'", "");
        assert!(header_policy(&untyped, script, icon).is_err());
        assert!(header_policy("default-src 'none'", script, icon).is_err());
        assert!(header_policy(page, "http://x.example/a.js", icon).is_err());
        assert!(header_policy(page, "https://x.example/a.js; script-src *", icon).is_err());
        let framed = format!("{page}; frame-ancestors *");
        assert!(header_policy(&framed, script, icon).is_err());
        // The icon: an https URL of a PNG, in place of exactly `img-src 'self'`.
        for bad_icon in [
            "http://x.example/i.png",
            "https://x.example/i.png data:",
            "https://x.example/i.png; img-src *",
            "https://x.example/i.svg",
            "data:image/png;base64,AA==",
        ] {
            assert!(header_policy(page, script, bad_icon).is_err(), "{bad_icon}");
        }
        let no_image = page.replace(" img-src 'self';", "");
        assert!(header_policy(&no_image, script, icon).is_err());
        let wider = page.replace("img-src 'self'", "img-src 'self' data:");
        assert!(header_policy(&wider, script, icon).is_err());
    }
}
