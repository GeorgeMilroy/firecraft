//! The content security policy of the web build (SEC-070), generated from the egress allow list.
//!
//! The hosts come from `crates/ports/src/egress.rs`, the one place that lists them, read as Rust
//! tokens: xtask may not depend on `firecraft-ports` (ARC-010), and a second copy of the list here
//! would drift from the one the HTTP adapters enforce.

use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// The source file the hosts are read from, relative to the workspace root.
pub const EGRESS_SOURCE: &str = "crates/ports/src/egress.rs";

/// The loopback address the egress policy admits besides the name `localhost`. The policy in
/// `egress.rs` writes it as a parsed address, not as a constant this file could read. Its other
/// loopback address, `::1`, has no form in a content security policy, so the web build cannot
/// reach an emulator by that address.
const LOOPBACK_ADDRESS: &str = "127.0.0.1";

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

/// The policy for a page whose inline loader and inline style have these SHA-256 hashes (in
/// base64).
///
/// Everything not named falls back to `default-src 'none'`: no images, fonts, frames, plugins,
/// workers or media. `base-uri` and `form-action` do not fall back, so they are named. A policy in
/// a `meta` element cannot carry `frame-ancestors` or `report-uri` (KC-094), so neither is here:
/// the app refuses a frame of another origin in code (SEC-075), and a deployment that sends
/// headers adds both.
pub fn policy(hosts: &Hosts, loader_sha256: &str, style_sha256: &str) -> String {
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
        // `'self'` admits the generated JavaScript, which the loader imports; the loader itself
        // is admitted by its hash, and `'wasm-unsafe-eval'` lets the page compile the module.
        format!("script-src 'self' 'sha256-{loader_sha256}' 'wasm-unsafe-eval'"),
        format!("style-src 'sha256-{style_sha256}'"),
        // `'self'` admits the module, which the loader fetches.
        format!("connect-src {}", connect.join(" ")),
        String::from("base-uri 'none'"),
        String::from("form-action 'none'"),
    ]
    .join("; ")
}

#[cfg(test)]
mod tests {
    use super::{Hosts, hosts, policy};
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
            policy(&hosts, "LOADER", "STYLE"),
            "default-src 'none'; \
             script-src 'self' 'sha256-LOADER' 'wasm-unsafe-eval'; \
             style-src 'sha256-STYLE'; \
             connect-src 'self' https://oauth2.googleapis.com https://firestore.googleapis.com \
             https://*.firebaseio.com http://127.0.0.1:* http://localhost:*; \
             base-uri 'none'; form-action 'none'"
        );
    }
}
