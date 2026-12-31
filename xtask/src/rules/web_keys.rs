//! SEC-003: the web app's keys are made and imported as keys that script cannot read. The browser
//! tests prove it in a browser; this check holds the same line on a machine without one.
//!
//! In every `.rs` file of [`SOURCES`], read as Rust tokens, a string literal
//! `"generateKey"` or `"importKey"` must be followed by the list of the call's arguments,
//! `, &[…]`, whose `extractable` argument is `JsValue::FALSE`. The calls that need a key script can
//! read for a moment are named in [`READABLE`], each by its file, function and method: there
//! `JsValue::TRUE` is allowed once, and an entry that no longer matches a call is refused too.
//!
//! What it does not see: `unwrapKey`, whose `extractable` is chosen at run time; a method name or
//! an argument list put together elsewhere, as in a constant; what becomes of a key afterwards;
//! and whether the browser does as it is told. Those remain for the browser tests and for review.

use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::{Finding, finding};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "SEC-003";

/// Where the web's adapters and the web app that is built from them are.
const SOURCES: &[&str] = &["crates/platform-web/src/", "apps/firecraft-web/src/"];

/// The WebCrypto methods that make a key, and the place of `extractable` among the arguments.
const METHODS: &[(&str, usize)] = &[("\"generateKey\"", 1), ("\"importKey\"", 3)];

/// The calls that make a key script can read, by file, function and method.
const READABLE: &[(&str, &str, &str)] = &[
    // `wrapKey` takes only an extractable key: this one is wrapped under the passphrase, dropped,
    // and unwrapped again as a key that script cannot read (SEC-078).
    (
        "crates/platform-web/src/vault_web.rs",
        "make_wrapped",
        "\"generateKey\"",
    ),
    // The key of a published test vector, wrapped for the browser tests.
    (
        "crates/platform-web/src/vault_web.rs",
        "wrap_vector",
        "\"importKey\"",
    ),
];

/// One call that makes a key: its function, method and line, and its `extractable` argument as
/// written, `None` where the arguments cannot be read.
#[derive(Debug, PartialEq, Eq)]
struct Call {
    function: String,
    method: &'static str,
    line: usize,
    extractable: Option<String>,
}

/// The argument at `place` of the list `tokens` begins with, `, &[…]`, without spaces.
fn argument(tokens: &[TokenTree], place: usize) -> Option<String> {
    let [
        TokenTree::Punct(comma),
        TokenTree::Punct(reference),
        TokenTree::Group(list),
        ..,
    ] = tokens
    else {
        return None;
    };
    if comma.as_char() != ','
        || reference.as_char() != '&'
        || list.delimiter() != Delimiter::Bracket
    {
        return None;
    }
    let list: Vec<TokenTree> = list.stream().into_iter().collect();
    let argument = list
        .split(|token| matches!(token, TokenTree::Punct(punct) if punct.as_char() == ','))
        .nth(place)?;
    Some(argument.iter().map(ToString::to_string).collect())
}

fn calls_in(tokens: &[TokenTree], function: &str, calls: &mut Vec<Call>) {
    let mut function = function.to_owned();
    for (index, token) in tokens.iter().enumerate() {
        let rest = tokens.get(index.saturating_add(1)..).unwrap_or_default();
        match token {
            TokenTree::Ident(ident) if unraw(ident) == "fn" => {
                if let Some(TokenTree::Ident(name)) = rest.first() {
                    function = unraw(name);
                }
            }
            TokenTree::Group(group) => {
                let inside: Vec<TokenTree> = group.stream().into_iter().collect();
                calls_in(&inside, &function, calls);
            }
            TokenTree::Literal(literal) => {
                let text = literal.to_string();
                if let Some((method, place)) = METHODS.iter().find(|(name, _)| *name == text) {
                    calls.push(Call {
                        function: function.clone(),
                        method,
                        line: literal.span().start().line,
                        extractable: argument(rest, *place),
                    });
                }
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) => {}
        }
    }
}

/// The findings of one source file.
fn scan_source(path: &str, text: &str) -> Vec<Finding> {
    let Ok(stream) = TokenStream::from_str(text) else {
        return vec![finding(
            path,
            1,
            ID,
            "cannot be read as Rust tokens, so its keys cannot be checked",
        )];
    };
    let mut calls = Vec::new();
    calls_in(&stream.into_iter().collect::<Vec<_>>(), "", &mut calls);
    let mut allowed: Vec<_> = READABLE.iter().filter(|(file, ..)| *file == path).collect();
    let mut found = Vec::new();
    for call in calls {
        let method = call.method;
        let message = match call.extractable.as_deref() {
            Some("JsValue::FALSE") => continue,
            Some("JsValue::TRUE") => {
                let named = allowed
                    .iter()
                    .position(|(_, function, name)| *function == call.function && *name == method);
                if let Some(named) = named {
                    allowed.remove(named);
                    continue;
                }
                format!("{method} makes a key that script can read, and is not listed for it")
            }
            _ => format!(
                "the `extractable` argument of {method} is not written as `JsValue::FALSE` in the \
                 call"
            ),
        };
        found.push(finding(path, call.line, ID, message));
    }
    for (_, function, method) in allowed {
        found.push(finding(
            path,
            1,
            ID,
            format!(
                "`{function}` no longer calls {method} for a key that script can read: remove it \
                 from the list in xtask/src/rules/web_keys.rs"
            ),
        ));
    }
    found
}

/// Runs the check on the repository.
pub fn run() -> Result<Vec<Finding>, String> {
    let files: Vec<String> = repo::files()?
        .into_iter()
        .filter(|path| path.ends_with(".rs"))
        .filter(|path| SOURCES.iter().any(|root| path.starts_with(root)))
        .collect();
    for root in SOURCES {
        if !files.iter().any(|path| path.starts_with(root)) {
            return Err(format!("{root} holds no source to check for its keys"));
        }
    }
    for (listed, ..) in READABLE {
        if !files.iter().any(|path| path == listed) {
            return Err(format!("{listed}, listed for its keys, does not exist"));
        }
    }
    let mut found = Vec::new();
    for path in files {
        found.extend(scan_source(&path, &repo::read(&path)?));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{run, scan_source};
    use firecraft_testkit::covers;

    fn lines(path: &str, text: &str) -> Vec<usize> {
        scan_source(path, text)
            .iter()
            .map(|found| found.line)
            .collect()
    }

    #[test]
    fn a_key_that_script_could_read_is_found() {
        covers!("SEC-003");
        let text = r#"
/// "generateKey" in a comment does not count.
async fn good() {
    run("generateKey", &[parameters(1, 2), JsValue::FALSE, usages]).await;
    call("importKey", &[raw, array.into(), rs256(), JsValue::FALSE, strings(&["sign"])]);
}
async fn bad() {
    run("generateKey", &[parameters, JsValue::TRUE, usages]).await;
    call("importKey", &[raw, JsValue::FALSE, rs256(), JsValue::TRUE, usages]);
    call("importKey", &[raw, bytes, rs256(), JsValue::from_bool(open), usages]);
    call("importKey", &arguments);
}
"#;
        assert_eq!(lines("crates/platform-web/src/x.rs", text), [8, 9, 10, 11]);
    }

    #[test]
    fn a_listed_call_is_allowed_once_and_only_where_it_is_listed() {
        covers!("SEC-003");
        let path = "crates/platform-web/src/vault_web.rs";
        let made = "fn make_wrapped() { run(\"generateKey\", &[a, JsValue::TRUE, u]); }\n";
        let vector = "fn wrap_vector() { run(\"importKey\", &[f, k, a, JsValue::TRUE, u]); }\n";
        assert!(lines(path, &format!("{made}{vector}")).is_empty());
        assert_eq!(lines("crates/platform-web/src/x.rs", made), [1]);
        // Twice, and in another function.
        assert_eq!(lines(path, &format!("{made}{vector}{made}")), [3]);
        let elsewhere = made.replace("make_wrapped", "other");
        assert_eq!(lines(path, &format!("{made}{vector}{elsewhere}")), [3]);
        // An entry whose call is gone.
        assert_eq!(scan_source(path, made).len(), 1);
    }

    #[test]
    fn the_web_adapters_make_no_key_that_script_can_read() {
        covers!("SEC-003");
        let found = run().unwrap();
        assert!(found.is_empty(), "{found:#?}");
    }
}
