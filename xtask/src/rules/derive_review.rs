//! ARC-081 and SEC-082: the review of what procedural macros generate stays the review of the
//! code that is built.
//!
//! The log facility's guarantee rests in part on code that `serde_derive` and `schemars_derive`
//! generate for the product's types, which no token scan reads: it was reviewed instead, for the
//! versions in the lock file and the attribute keys the product used then. Of the code that the
//! `#[wasm_bindgen]` attribute generates, one form was reviewed: the bare attribute on an exported
//! function, which only the browser test program uses. What it writes for imports, structs and
//! enums was not read in full, and that for the imports of `js-sys` and `web-sys`, which is in
//! the web build, is not covered. Of `gpui-macros`, whose macros run on types of the interface,
//! what `IntoElement` and `Action` write was reviewed. Four checks hold the build to that review:
//!
//! - **The reviewed versions.** The root manifest names the version of each crate of
//!   [`REVIEWED_CRATES`] whose generated code was reviewed, in a comment line that starts with
//!   [`REVIEWED_MARK`] above the dependency it comes with (`serde`, `schemars`, `wasm-bindgen`,
//!   `gpui`).
//!   `Cargo.lock` may hold no other version of those crates: a new one is reviewed again before
//!   the line changes. The manifest is the one place the versions are written; this check reads
//!   them there. Each of those crates is in `Cargo.lock`: a name that is not there any more would
//!   be held to nothing.
//! - **The reviewed attribute keys.** Every key of a `#[serde(…)]` or `#[schemars(…)]`
//!   attribute in the product's crates (every `.rs` file under `crates/` and `apps/` but the
//!   test kit's, tests, benches and examples, and outside items under `#[cfg(test)]`), also
//!   inside `#[cfg_attr(…)]`, is one of [`SERDE_KEYS`] or [`SCHEMARS_KEYS`]: a key changes what
//!   is generated, such as `flatten`, whose unknown-field error carries the field's name in its
//!   message, so a new one is reviewed before it is added to the list.
//! - **No browser binding of our own.** No item of those same files carries `#[wasm_bindgen]`,
//!   with or without arguments and under any path: the product reaches the browser through
//!   `js-sys` and `web-sys`, and only the browser test program (an example of the web app) uses
//!   the attribute. What it generates depends on the item, so the first use in the product is
//!   reviewed before this check lets it in.
//! - **No other macro of the toolkit's.** No item of those same files uses a macro of `gpui-macros`
//!   but `IntoElement` and `Action` ([`TOOLKIT_REVIEWED`]), and `Action` stands on a type without
//!   fields or beside `#[action(no_json)]`: for any other type it writes a builder that reads the
//!   type with `serde_json` and hands on that error, which quotes what was read.
//!
//! What it cannot see: an attribute that a macro of the product writes from pieces. The log text
//! rule refuses a macro variable among a `serde(…)` attribute's arguments, and an attribute
//! named by one. An attribute, a derive or a macro called with `!` that is imported under another
//! name (`use … wasm_bindgen as other`) is not recognized either, nor are `test`, `bench` and
//! `property_test` of `gpui-macros` when they are imported and used without their path.

use std::collections::BTreeMap;
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::dependencies::{LOCK, package_line};
use super::{Finding, ROOT_MANIFEST, finding};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "ARC-081";

/// The crates whose generated code was reviewed: the two derives that run on the product's
/// types, the crate through which `schemars_derive` reads serde's attributes, the attribute
/// macro of `wasm-bindgen` with the crate that writes its code (the first only calls the second),
/// for the one form that the module documentation names, and the macros of `gpui` for the two
/// that it names.
pub const REVIEWED_CRATES: &[&str] = &[
    "serde_derive",
    "serde_derive_internals",
    "schemars_derive",
    "wasm-bindgen-macro",
    "wasm-bindgen-macro-support",
    "gpui-macros",
];

/// The start of a comment line of the root manifest that names a reviewed version, followed by
/// the crate's name and its version.
pub const REVIEWED_MARK: &str = "Generated code reviewed (ARC-081, SEC-082):";

/// The keys of `#[serde(…)]` whose generated code was reviewed.
pub const SERDE_KEYS: &[&str] = &[
    "default",
    "deny_unknown_fields",
    "rename",
    "rename_all",
    "tag",
    "try_from",
    "transparent",
    "skip_serializing_if",
    "serialize_with",
];

/// The keys of `#[schemars(…)]` whose generated code was reviewed.
pub const SCHEMARS_KEYS: &[&str] = &["with"];

/// The attribute that no item of the product carries.
const BINDING: &str = "wasm_bindgen";

/// What a macro of `gpui-macros` is found under, and the names by which its crates are called.
const TOOLKIT: &str = "gpui";
const TOOLKIT_CRATES: &[&str] = &[TOOLKIT, "gpui_macros"];

/// The derives of `gpui-macros` whose generated code was reviewed, `Action` for a type without
/// fields or with `no_json`.
pub const TOOLKIT_REVIEWED: &[&str] = &["IntoElement", ACTION];
const ACTION: &str = "Action";

/// The other macros of `gpui-macros` by the names that no other crate's share: its derives, its
/// attribute and what is called with `!`. `test`, `bench` and `property_test` are found by their
/// path alone. Compare these lists with the crate's exports whenever its reviewed version changes.
const TOOLKIT_DERIVES: &[&str] = &["Render", "AppContext", "VisualContext"];
const TOOLKIT_ATTRIBUTE: &str = "derive_inspector_reflection";
const TOOLKIT_CALLS: &[&str] = &[
    "register_action",
    "style_helpers",
    "visibility_style_methods",
    "margin_style_methods",
    "padding_style_methods",
    "position_style_methods",
    "overflow_style_methods",
    "cursor_style_methods",
    "border_style_methods",
    "box_shadow_style_methods",
];

/// The directories whose files the key check reads, and those inside them it leaves out: the
/// test kit, which no release build holds (ARC-091).
const PRODUCT_DIRS: &[&str] = &["crates/", "apps/"];
const LEFT_OUT_DIRS: &[&str] = &["crates/testkit/"];
const LEFT_OUT_FOLDERS: &[&str] = &["/tests/", "/benches/", "/examples/"];

/// The reviewed versions the root manifest names, by crate, each with its line.
pub fn reviewed_versions(manifest: &str) -> (BTreeMap<String, (String, usize)>, Vec<Finding>) {
    let mut versions = BTreeMap::new();
    let mut out = Vec::new();
    for (index, line) in manifest.lines().enumerate() {
        let number = index.saturating_add(1);
        let Some(rest) = line
            .trim_start()
            .strip_prefix('#')
            .and_then(|comment| comment.trim_start().strip_prefix(REVIEWED_MARK))
        else {
            continue;
        };
        match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
            [name, version] if REVIEWED_CRATES.contains(name) => {
                if versions
                    .insert((*name).to_owned(), ((*version).to_owned(), number))
                    .is_some()
                {
                    out.push(finding(
                        ROOT_MANIFEST,
                        number,
                        ID,
                        format!("`{name}` has a reviewed version named twice; name it once"),
                    ));
                }
            }
            _ => out.push(finding(
                ROOT_MANIFEST,
                number,
                ID,
                format!(
                    "this line should name one of {REVIEWED_CRATES:?} and the version whose \
                     generated code was reviewed, as `{REVIEWED_MARK} <crate> <version>`"
                ),
            )),
        }
    }
    (versions, out)
}

/// The findings of the lock file against the reviewed versions that `manifest` names.
pub fn check_versions(manifest: &str, lock: &str) -> Vec<Finding> {
    let (versions, mut out) = reviewed_versions(manifest);
    for name in REVIEWED_CRATES {
        if !versions.contains_key(*name) {
            out.push(finding(
                ROOT_MANIFEST,
                1,
                ID,
                format!(
                    "no line `{REVIEWED_MARK} {name} <version>` names the version of `{name}` \
                     whose generated code was reviewed"
                ),
            ));
        }
    }
    let table = match lock.parse::<toml::Table>() {
        Ok(table) => table,
        Err(error) => {
            out.push(finding(LOCK, 1, ID, format!("not valid TOML: {error}")));
            return out;
        }
    };
    let packages = table
        .get("package")
        .and_then(toml::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for name in REVIEWED_CRATES {
        let is_locked = packages
            .iter()
            .any(|package| package.get("name").and_then(toml::Value::as_str) == Some(*name));
        if !is_locked {
            out.push(finding(
                LOCK,
                1,
                ID,
                format!(
                    "no package `{name}`, whose generated code was reviewed: if the crate was \
                     renamed or replaced, review the one that generates the code now and change \
                     the list in xtask/src/rules/derive_review.rs"
                ),
            ));
        }
    }
    for package in packages {
        let text = |key: &str| package.get(key).and_then(toml::Value::as_str);
        let (Some(name), Some(version)) = (text("name"), text("version")) else {
            continue;
        };
        let Some((reviewed, line)) = versions.get(name) else {
            continue;
        };
        if version != reviewed {
            out.push(finding(
                LOCK,
                package_line(lock, name, version),
                ID,
                format!(
                    "`{name}` {version} is not the version whose generated code was reviewed \
                     ({reviewed}, named in {ROOT_MANIFEST} line {line}): the code it generates \
                     must be reviewed again against ARC-081 (SEC-082) before the version there \
                     changes"
                ),
            ));
        }
    }
    out
}

/// Whether the key check reads the file at `path`.
fn in_scope(path: &str) -> bool {
    path.ends_with(".rs")
        && PRODUCT_DIRS.iter().any(|dir| path.starts_with(dir))
        && !LEFT_OUT_DIRS.iter().any(|dir| path.starts_with(dir))
        && !LEFT_OUT_FOLDERS.iter().any(|folder| path.contains(folder))
}

/// One key of a `serde` or `schemars` attribute, one `wasm_bindgen` attribute, or one use of a
/// macro of `gpui-macros` that was not reviewed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    /// `serde`, `schemars`, `wasm_bindgen` or `gpui`.
    pub attribute: String,
    /// The key, or `None` when the argument does not start with a name, and for `wasm_bindgen`.
    /// For `gpui` the macro's name.
    pub key: Option<String>,
    pub line: usize,
}

/// Every key of a `serde` or `schemars` attribute, every `wasm_bindgen` attribute and every use of
/// a macro of `gpui-macros` that was not reviewed in `text`, outside items under `#[cfg(test)]`.
pub fn keys(text: &str) -> Result<Vec<Key>, String> {
    let stream = TokenStream::from_str(text).map_err(|error| error.to_string())?;
    let mut found = Vec::new();
    scan(&stream.into_iter().collect::<Vec<_>>(), &mut found);
    Ok(found)
}

fn scan(tokens: &[TokenTree], found: &mut Vec<Key>) {
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        at = at.saturating_add(1);
        match token {
            TokenTree::Punct(punct) if punct.as_char() == '#' => {
                let inner =
                    matches!(tokens.get(at), Some(TokenTree::Punct(bang)) if bang.as_char() == '!');
                let Some(TokenTree::Group(group)) =
                    tokens.get(if inner { at.saturating_add(1) } else { at })
                else {
                    continue;
                };
                if group.delimiter() != Delimiter::Bracket {
                    continue;
                }
                at = at.saturating_add(if inner { 2 } else { 1 });
                let content: Vec<TokenTree> = group.stream().into_iter().collect();
                if is_cfg_test(&content) {
                    if inner {
                        // `#![cfg(test)]`: the rest of the file or module is test code.
                        return;
                    }
                    at = item_end(tokens, at);
                    continue;
                }
                attribute(&content, found);
                toolkit(&content, &|| reads_json(tokens, at), found);
            }
            TokenTree::Ident(name)
                if TOOLKIT_CALLS.contains(&unraw(name).as_str())
                    && is_called(tokens.get(at..).unwrap_or_default()) =>
            {
                found.push(of_toolkit(unraw(name), name.span().start().line));
            }
            TokenTree::Group(group) => {
                scan(&group.stream().into_iter().collect::<Vec<_>>(), found);
            }
            _ => {}
        }
    }
}

/// Whether an attribute's content is exactly `cfg(test)`.
fn is_cfg_test(content: &[TokenTree]) -> bool {
    match content {
        [TokenTree::Ident(cfg), TokenTree::Group(group)] => {
            unraw(cfg) == "cfg"
                && group.delimiter() == Delimiter::Parenthesis
                && group.stream().to_string().trim() == "test"
        }
        _ => false,
    }
}

/// The index after the item that starts at `at`: past its first block or its `;`.
fn item_end(tokens: &[TokenTree], at: usize) -> usize {
    let mut index = at;
    while let Some(token) = tokens.get(index) {
        index = index.saturating_add(1);
        match token {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => return index,
            TokenTree::Punct(punct) if punct.as_char() == ';' => return index,
            _ => {}
        }
    }
    index
}

/// The arguments of `tokens`, split at its top-level commas; empty ones left out.
fn arguments(tokens: Vec<TokenTree>) -> Vec<Vec<TokenTree>> {
    let mut split = vec![Vec::new()];
    for token in tokens {
        match &token {
            TokenTree::Punct(punct) if punct.as_char() == ',' => split.push(Vec::new()),
            _ => {
                if let Some(last) = split.last_mut() {
                    last.push(token);
                }
            }
        }
    }
    split.retain(|argument| !argument.is_empty());
    split
}

/// The line of an attribute whose path ends in `wasm_bindgen`, with or without arguments.
fn binding(content: &[TokenTree]) -> Option<usize> {
    let path = match content {
        [path @ .., TokenTree::Group(_)] => path,
        path => path,
    };
    let [before @ .., TokenTree::Ident(name)] = path else {
        return None;
    };
    // The attribute's own path only, not the value of `#[name = value]`.
    let is_path = before.iter().all(|token| match token {
        TokenTree::Ident(_) => true,
        TokenTree::Punct(punct) => punct.as_char() == ':',
        _ => false,
    });
    (is_path && unraw(name) == BINDING).then(|| name.span().start().line)
}

/// What one attribute's content holds: the keys of `serde(…)` and `schemars(…)`, a
/// `wasm_bindgen`, or each attribute inside `cfg_attr(…)` after its condition.
fn attribute(content: &[TokenTree], found: &mut Vec<Key>) {
    if let Some(line) = binding(content) {
        found.push(Key {
            attribute: BINDING.to_owned(),
            key: None,
            line,
        });
        return;
    }
    let [TokenTree::Ident(name), TokenTree::Group(group)] = content else {
        return;
    };
    if group.delimiter() != Delimiter::Parenthesis {
        return;
    }
    let name = unraw(name);
    let inside: Vec<TokenTree> = group.stream().into_iter().collect();
    match name.as_str() {
        "serde" | "schemars" => {
            for argument in arguments(inside) {
                let (key, line) = match argument.first() {
                    Some(TokenTree::Ident(key)) => (Some(unraw(key)), key.span().start().line),
                    Some(other) => (None, other.span().start().line),
                    None => continue,
                };
                found.push(Key {
                    attribute: name.clone(),
                    key,
                    line,
                });
            }
        }
        "cfg_attr" => {
            for nested in arguments(inside).iter().skip(1) {
                attribute(nested, found);
            }
        }
        _ => {}
    }
}

/// Whether what follows a name makes it the call of a macro.
fn is_called(after: &[TokenTree]) -> bool {
    match after {
        [TokenTree::Punct(bang), TokenTree::Group(_), ..] => bang.as_char() == '!',
        _ => false,
    }
}

/// The use of the macro `name` of `gpui-macros` in `line`.
fn of_toolkit(name: String, line: usize) -> Key {
    Key {
        attribute: TOOLKIT.to_owned(),
        key: Some(name),
        line,
    }
}

/// The names of a path, such as `gpui::Action` or `$crate::Action`, each with its line; none when
/// `tokens` is no path.
fn path_names(tokens: &[TokenTree]) -> Vec<(String, usize)> {
    let mut names = Vec::new();
    for token in tokens {
        match token {
            TokenTree::Ident(name) => names.push((unraw(name), name.span().start().line)),
            TokenTree::Punct(punct) if matches!(punct.as_char(), ':' | '$') => {}
            _ => return Vec::new(),
        }
    }
    names
}

/// The macros of `gpui-macros` that one attribute's content uses and that were not reviewed: an
/// attribute of its own, or a derive, also inside `cfg_attr(…)`. `reads_json` says whether `Action`
/// would read the item that follows with `serde_json`.
fn toolkit(content: &[TokenTree], reads_json: &dyn Fn() -> bool, found: &mut Vec<Key>) {
    let (path, inside) = match content {
        [path @ .., TokenTree::Group(group)] => (path, group.stream().into_iter().collect()),
        path => (path, Vec::new()),
    };
    let names = path_names(path);
    let (Some((first, _)), Some((name, line))) = (names.first(), names.last()) else {
        return;
    };
    if TOOLKIT_CRATES.contains(&first.as_str()) || name == TOOLKIT_ATTRIBUTE {
        found.push(of_toolkit(name.clone(), *line));
        return;
    }
    match name.as_str() {
        "derive" => {
            for derived in arguments(inside) {
                let names = path_names(&derived);
                let (Some((first, _)), Some((name, line))) = (names.first(), names.last()) else {
                    continue;
                };
                let is_refused = if name == ACTION {
                    reads_json()
                } else {
                    TOOLKIT_DERIVES.contains(&name.as_str())
                        || (TOOLKIT_CRATES.contains(&first.as_str())
                            && !TOOLKIT_REVIEWED.contains(&name.as_str()))
                };
                if is_refused {
                    found.push(of_toolkit(name.clone(), *line));
                }
            }
        }
        "cfg_attr" => {
            for nested in arguments(inside).iter().skip(1) {
                toolkit(nested, reads_json, found);
            }
        }
        _ => {}
    }
}

/// Whether the builder that `derive(Action)` writes for the item at `at`, before which more
/// attributes may stand, reads it with `serde_json`: it is not a struct without fields, and no
/// `#[action(…)]` says `no_json`. One under a condition (`cfg_attr`) or before the derive does not
/// count.
fn reads_json(tokens: &[TokenTree], at: usize) -> bool {
    let mut rest = tokens.get(at..).unwrap_or_default();
    while let [TokenTree::Punct(hash), TokenTree::Group(group), after @ ..] = rest {
        if hash.as_char() != '#' || group.delimiter() != Delimiter::Bracket {
            break;
        }
        if is_no_json(&group.stream().into_iter().collect::<Vec<_>>()) {
            return false;
        }
        rest = after;
    }
    let mut item = rest.iter();
    let is_struct = item.find_map(|token| match token {
        TokenTree::Ident(word) => match unraw(word).as_str() {
            "struct" => Some(true),
            "enum" | "union" => Some(false),
            _ => None,
        },
        _ => None,
    });
    let is_empty = item.find_map(|token| match token {
        TokenTree::Punct(end) if end.as_char() == ';' => Some(true),
        TokenTree::Group(fields) if fields.delimiter() != Delimiter::Bracket => {
            Some(fields.stream().is_empty())
        }
        _ => None,
    });
    is_struct != Some(true) || is_empty != Some(true)
}

/// Whether an attribute's content is an `action(…)` with the argument `no_json`.
fn is_no_json(content: &[TokenTree]) -> bool {
    let [TokenTree::Ident(name), TokenTree::Group(group)] = content else {
        return false;
    };
    unraw(name) == "action"
        && arguments(group.stream().into_iter().collect())
            .iter()
            .any(|argument| match argument.as_slice() {
                [TokenTree::Ident(key)] => unraw(key) == "no_json",
                _ => false,
            })
}

/// Why the use of the macro `name` of `gpui-macros` is refused.
fn toolkit_refusal(name: &str) -> String {
    if name == ACTION {
        return String::from(
            "`derive(Action)` on a type with fields and without `#[action(no_json)]`: what it \
             writes reads the type with `serde_json`, whose error quotes what it read, and was not \
             reviewed against ARC-081 (SEC-082); add `no_json`, or review it and change the check \
             in xtask/src/rules/derive_review.rs",
        );
    }
    format!(
        "`{name}` of `gpui-macros` on an item of the product: of that crate only what \
         {TOOLKIT_REVIEWED:?} write was reviewed against ARC-081 (SEC-082); do without it, or \
         review what it generates and change the check in xtask/src/rules/derive_review.rs"
    )
}

/// The findings of one source file of the product.
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    if !in_scope(path) {
        return Vec::new();
    }
    let found = match keys(text) {
        Ok(found) => found,
        Err(error) => {
            return vec![finding(
                path,
                1,
                ID,
                format!(
                    "cannot read this file as Rust tokens, so its attributes cannot be checked: {error}"
                ),
            )];
        }
    };
    found
        .into_iter()
        .filter_map(
            |Key {
                 attribute,
                 key,
                 line,
             }| {
                if attribute == BINDING {
                    return Some(finding(
                        path,
                        line,
                        ID,
                        String::from(
                            "`#[wasm_bindgen]` on an item of the product: what it generates was \
                             reviewed against ARC-081 (SEC-082) only for the browser test \
                             program, which has the bare attribute on exported functions; use \
                             `js-sys` or `web-sys`, or review what it generates for this item and \
                             change the check in xtask/src/rules/derive_review.rs",
                        ),
                    ));
                }
                if attribute == TOOLKIT {
                    let name = key.unwrap_or_default();
                    return Some(finding(path, line, ID, toolkit_refusal(&name)));
                }
                let reviewed = if attribute == "serde" {
                    SERDE_KEYS
                } else {
                    SCHEMARS_KEYS
                };
                match key {
                    Some(key) if reviewed.contains(&key.as_str()) => None,
                    Some(key) => Some(finding(
                        path,
                        line,
                        ID,
                        format!(
                            "`#[{attribute}({key} …)]` is not among the attribute keys whose \
                         generated code was reviewed against ARC-081 (SEC-082): review what the \
                         derive generates for it, then add it to the list in \
                         xtask/src/rules/derive_review.rs"
                        ),
                    )),
                    None => Some(finding(
                        path,
                        line,
                        ID,
                        format!(
                            "an argument of `#[{attribute}(…)]` does not start with a key, so it \
                         cannot be held to the reviewed keys; write the key out"
                        ),
                    )),
                }
            },
        )
        .collect()
}

/// Runs the checks on the repository.
pub fn run() -> Result<Vec<Finding>, String> {
    let mut out = check_versions(&repo::read(ROOT_MANIFEST)?, &repo::read(LOCK)?);
    for path in repo::files()? {
        if in_scope(&path) {
            out.extend(check_file(&path, &repo::read(&path)?));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{REVIEWED_MARK, check_file, check_versions, run};
    use firecraft_testkit::covers;

    const MANIFEST: &str = "\
# Generated code reviewed (ARC-081, SEC-082): serde_derive 1.0.230
#   Generated code reviewed (ARC-081, SEC-082): serde_derive_internals 0.30.0
serde = \"1\"
# Generated code reviewed (ARC-081, SEC-082): schemars_derive 1.2.3
schemars = \"1\"
# Generated code reviewed (ARC-081, SEC-082): wasm-bindgen-macro 0.2.130
# Generated code reviewed (ARC-081, SEC-082): wasm-bindgen-macro-support 0.2.130
wasm-bindgen = \"0.2\"
# Generated code reviewed (ARC-081, SEC-082): gpui-macros 0.3.0
gpui = \"=0.3.0\"
";

    fn lock(serde_derive: &str) -> String {
        lock_with(serde_derive, "0.2.130", "0.3.0")
    }

    fn lock_with(serde_derive: &str, macro_support: &str, gpui_macros: &str) -> String {
        format!(
            "version = 4\n\n[[package]]\nname = \"serde_derive\"\nversion = \"{serde_derive}\"\n\n\
             [[package]]\nname = \"serde_derive_internals\"\nversion = \"0.30.0\"\n\n\
             [[package]]\nname = \"schemars_derive\"\nversion = \"1.2.3\"\n\n\
             [[package]]\nname = \"wasm-bindgen-macro\"\nversion = \"0.2.130\"\n\n\
             [[package]]\nname = \"wasm-bindgen-macro-support\"\nversion = \"{macro_support}\"\n\n\
             [[package]]\nname = \"gpui-macros\"\nversion = \"{gpui_macros}\"\n"
        )
    }

    fn found(path: &str, text: &str) -> Vec<(usize, String)> {
        check_file(path, text)
            .into_iter()
            .map(|finding| (finding.line, finding.message))
            .collect()
    }

    #[test]
    fn a_lock_file_with_another_version_of_a_reviewed_derive_is_refused() {
        covers!("ARC-081");
        assert!(check_versions(MANIFEST, &lock("1.0.230")).is_empty());
        let refused = check_versions(MANIFEST, &lock("1.0.231"));
        assert_eq!(refused.len(), 1, "{refused:#?}");
        assert_eq!(refused[0].file, "Cargo.lock");
        assert_eq!(refused[0].line, 4);
        assert!(
            refused[0].message.contains("`serde_derive` 1.0.231")
                && refused[0]
                    .message
                    .contains("(1.0.230, named in Cargo.toml line 1)")
                && refused[0]
                    .message
                    .contains("reviewed again against ARC-081 (SEC-082)"),
            "{}",
            refused[0].message
        );
        // The attribute macro's code comes from its support crate, which has its own line.
        let refused = check_versions(MANIFEST, &lock_with("1.0.230", "0.2.131", "0.3.0"));
        assert_eq!(refused.len(), 1, "{refused:#?}");
        assert!(
            refused[0]
                .message
                .contains("`wasm-bindgen-macro-support` 0.2.131")
                && refused[0]
                    .message
                    .contains("(0.2.130, named in Cargo.toml line 7)"),
            "{}",
            refused[0].message
        );
        // The macros that run on the types of the interface.
        let refused = check_versions(MANIFEST, &lock_with("1.0.230", "0.2.130", "0.3.1"));
        assert_eq!(refused.len(), 1, "{refused:#?}");
        assert!(
            refused[0].message.contains("`gpui-macros` 0.3.1")
                && refused[0]
                    .message
                    .contains("(0.3.0, named in Cargo.toml line 9)"),
            "{}",
            refused[0].message
        );
        // A crate with no reviewed version named, and a line that names something else.
        let missing = MANIFEST.replace(
            &format!("# {REVIEWED_MARK} schemars_derive 1.2.3\n"),
            &format!("# {REVIEWED_MARK} schemars 1.2.3\n"),
        );
        let refused = check_versions(&missing, &lock("1.0.230"));
        assert_eq!(refused.len(), 2, "{refused:#?}");
        assert!(refused.iter().any(|found| found.line == 4));
        assert!(
            refused
                .iter()
                .any(|found| found.message.contains("`schemars_derive`"))
        );
    }

    #[test]
    fn a_lock_file_without_a_reviewed_crate_is_refused() {
        covers!("ARC-081");
        let whole = lock("1.0.230");
        let without = whole.replace(
            "[[package]]\nname = \"schemars_derive\"\nversion = \"1.2.3\"\n\n",
            "",
        );
        assert_ne!(without, whole);
        let refused = check_versions(MANIFEST, &without);
        assert_eq!(refused.len(), 1, "{refused:#?}");
        assert_eq!(refused[0].file, "Cargo.lock");
        assert!(
            refused[0].message.contains("no package `schemars_derive`"),
            "{}",
            refused[0].message
        );
    }

    #[test]
    fn serde_and_schemars_keys_off_the_reviewed_list_are_refused_in_every_spelling() {
        covers!("ARC-081");
        let text = r#"
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct A {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    a: Option<u8>,
    #[serde(rename(serialize = "b"), flatten)]
    b: B,
    #[cfg_attr(feature = "x", serde(default), serde(alias = "c"))]
    c: u8,
    #[cfg_attr(all(), cfg_attr(unix, serde(r#untagged)))]
    d: u8,
    #[schemars(range(min = 1))]
    e: u8,
    #[serde(bound = "T: X")]
    f: u8,
}
mod inner {
    #[serde(with = "module")]
    struct G;
}
#[cfg(test)]
mod tests {
    #[serde(flatten)]
    struct Test;
}
#[cfg(test)]
#[serde(other)]
struct AlsoTest;
"#;
        let lines: Vec<(usize, String)> = found("crates/x/src/lib.rs", text)
            .into_iter()
            .map(|(line, message)| {
                let key = message
                    .split('(')
                    .nth(1)
                    .and_then(|rest| rest.split(' ').next())
                    .unwrap_or_default()
                    .to_owned();
                (line, key)
            })
            .collect();
        assert_eq!(
            lines,
            [
                (8, String::from("flatten")),
                (10, String::from("alias")),
                (12, String::from("untagged")),
                (14, String::from("range")),
                (16, String::from("bound")),
                (20, String::from("with")),
            ]
        );
        // Each key on the list, alone, passes.
        assert!(found("apps/x/src/main.rs", "#[serde(transparent)] struct T(u8);").is_empty());
        // An argument that is not a key cannot be held to the list.
        assert_eq!(
            found("crates/x/src/lib.rs", "#[serde(\"text\")] struct T;").len(),
            1
        );
        // Outside the product's crates, in the test kit and in tests nothing is refused.
        for path in [
            "xtask/src/x.rs",
            "crates/testkit/src/x.rs",
            "crates/x/tests/x.rs",
            "apps/x/benches/x.rs",
        ] {
            assert!(
                found(path, "#[serde(flatten)] struct T;").is_empty(),
                "{path}"
            );
        }
        assert!(
            found(
                "crates/x/src/lib.rs",
                "#![cfg(test)]\n#[serde(flatten)] struct T;"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_browser_binding_in_the_product_is_refused_in_every_spelling() {
        covers!("ARC-081");
        let text = r#"
#[wasm_bindgen]
pub fn bare() {}
#[wasm_bindgen(js_name = other)]
pub fn with_arguments() {}
#[::wasm_bindgen::prelude::wasm_bindgen]
pub fn with_a_path() {}
#[cfg_attr(target_arch = "wasm32", r#wasm_bindgen(start))]
pub fn under_a_condition() {}
mod inner {
    #[wasm_bindgen]
    extern "C" {}
}
#[cfg(test)]
mod tests {
    #[wasm_bindgen]
    pub fn test() {}
}
"#;
        let lines: Vec<usize> = found("crates/x/src/lib.rs", text)
            .into_iter()
            .map(|(line, message)| {
                assert!(message.starts_with("`#[wasm_bindgen]`"), "{message}");
                line
            })
            .collect();
        assert_eq!(lines, [2, 4, 6, 8, 11]);
        // The crate's name elsewhere is no attribute, and an example is no product code.
        assert!(
            found(
                "crates/x/src/lib.rs",
                "use wasm_bindgen::JsValue;\n#[doc = wasm_bindgen]\n\
                 #[wasm_bindgen::other]\n#[cfg(feature = \"wasm_bindgen\")]\n\
                 fn f(v: wasm_bindgen::JsValue) {}"
            )
            .is_empty()
        );
        assert!(
            found(
                "apps/x/examples/probe.rs",
                "#[wasm_bindgen]\npub fn probe() {}"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_macro_of_the_toolkit_that_was_not_reviewed_is_refused_in_every_spelling() {
        covers!("ARC-081");
        let text = r#"
#[derive(Clone, PartialEq, Action)]
#[action(namespace = a)]
pub struct Fields { pub a: u8 }
#[derive(gpui::Action)]
pub(crate) struct Tuple(pub(crate) String);
#[cfg_attr(unix, derive(Clone, ::gpui::Action))]
enum Kinds { A, B }
#[derive(Render)]
struct View;
#[derive(Clone, AppContext, gpui::VisualContext)]
struct Both { a: u8 }
#[gpui::property_test]
fn tested() {}
mod inner {
    gpui::register_action!(Other);
}
#[derive(Action)]
#[cfg_attr(unix, action(no_json))]
struct Sometimes(u8);
#[derive(gpui::Later)]
struct New;
#[derive_inspector_reflection]
trait Styled {}
"#;
        let lines: Vec<(usize, String)> = found("crates/x/src/lib.rs", text)
            .into_iter()
            .map(|(line, message)| {
                assert!(message.contains("ARC-081"), "{message}");
                let name = message.split('`').nth(1).unwrap_or_default();
                (line, name.to_owned())
            })
            .collect();
        let expected = [
            (2, "derive(Action)"),
            (5, "derive(Action)"),
            (7, "derive(Action)"),
            (9, "Render"),
            (11, "AppContext"),
            (11, "VisualContext"),
            (13, "property_test"),
            (16, "register_action"),
            (18, "derive(Action)"),
            (21, "Later"),
            (23, "derive_inspector_reflection"),
        ]
        .map(|(line, name)| (line, name.to_owned()));
        assert_eq!(lines, expected);
    }

    #[test]
    fn the_reviewed_macros_of_the_toolkit_pass_as_they_were_reviewed() {
        covers!("ARC-081");
        let text = r#"
actions!(a, [One, Two]);
#[derive(IntoElement)]
struct Element { a: u8 }
#[derive(Clone, PartialEq, gpui::Action)]
/// What it does.
#[action(namespace = a, no_json)]
pub(crate) struct Insert(pub(crate) String);
#[derive(Action)]
#[action(namespace = a)]
pub struct Unit;
#[derive(Action)]
struct Empty {}
impl Render for Element {}
fn f(cx: &mut impl AppContext) -> bool { register_action != style_helpers }
#[test]
fn plain() {}
#[cfg(test)]
mod tests {
    #[derive(Render)]
    struct View;
    #[gpui::test]
    fn test() {}
}
"#;
        let refused = found("crates/x/src/lib.rs", text);
        assert!(refused.is_empty(), "{refused:#?}");
        assert!(found("crates/testkit/src/x.rs", "#[derive(Render)] struct T;").is_empty());
    }

    #[test]
    fn the_derives_and_their_attributes_are_the_reviewed_ones() {
        covers!("ARC-081");
        let found = run().unwrap();
        assert!(found.is_empty(), "{found:#?}");
    }
}
