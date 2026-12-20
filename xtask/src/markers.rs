//! Finding the `covers!` markers of QA-030 in the workspace's Rust sources.
//!
//! The sources are tokenized with `proc-macro2`, the lexer that Rust's own procedural macros
//! use, and the token trees are then walked by hand. A real lexer means that text in strings and
//! comments is never taken for a marker, and that raw strings, nested comments, lifetimes and
//! character literals are read correctly. Walking token trees instead of a syntax tree (as `syn`
//! would give) also reaches markers inside macro invocations, such as test functions written
//! inside `proptest! { … }`, which a syntax tree leaves as opaque tokens.
//!
//! A test function is a `fn` item whose attributes include one whose path ends in `test`
//! (`#[test]`, `#[tokio::test]`). Its full name is its module path within the target, as the test
//! harness prints it (`layers::tests::the_intended_graph_passes`).
//!
//! Test results are joined to markers by that name alone, so two things would let a test that
//! never runs take the credit of one that does, and both are reported:
//!
//! - two test functions with the same full name in one target, whatever their `cfg`: one of them
//!   cannot be the test the report names;
//! - a marker in a test function, or in a module, that carries a `cfg` or `cfg_attr` whose
//!   condition is anything other than `test` and `feature = "…"` combined with `all`, `any` and
//!   `not`. Such code may not even compile where the tests run, such as `#[cfg(windows)]` or
//!   `#[cfg(any())]`. The one exception is a binary named in a [`SystemBinary`] table, compiled
//!   on one system only: a marker under exactly its condition is kept apart
//!   ([`Scan::system_markers`]), and the trace counts it only on that system.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

use crate::catalog::{Problem, Verify};

/// A test binary compiled on one system only, whose markers count only there.
#[derive(Debug)]
pub struct SystemBinary {
    /// The binary, as nextest names it (`package::name`).
    pub binary: &'static str,
    /// The `cfg` that restricts every test of it, as the scan writes a condition:
    /// `#[cfg(windows)]`.
    pub condition: &'static str,
    /// The system it is compiled on, as `std::env::consts::OS` names it.
    pub os: &'static str,
}

/// A crate target whose sources are scanned, from `cargo metadata`.
#[derive(Clone, Debug)]
pub struct Target {
    /// The test binary's ID as nextest names it: `pkg`, `pkg::bin/name`, `pkg::name`, …
    pub binary: String,
    pub root: PathBuf,
}

/// One `covers!` marker inside a test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    /// `binary test::path`, the key of the test in the JUnit report.
    pub test: String,
    pub kind: Verify,
    pub ids: Vec<String>,
    pub path: String,
    pub line: usize,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub markers: Vec<Marker>,
    pub problems: Vec<Problem>,
    pub files: usize,
    /// Every test function found, marked or not, as `binary test::path`, with its file and line.
    pub tests: BTreeMap<String, (String, usize)>,
    /// The binaries whose sources were scanned.
    pub binaries: BTreeSet<String>,
    /// The test functions of [`Scan::tests`] that carry `#[ignore]` without a condition, so that
    /// they run only when asked for (`--run-ignored`).
    pub ignored: BTreeSet<String>,
    /// The markers of the binaries of a [`SystemBinary`] table that are under exactly its
    /// condition, with the system they count on.
    pub system_markers: Vec<(Marker, &'static str)>,
}

/// A `mod name;` declaration, to be followed to its file.
struct ModDecl {
    /// The module path of the declared module.
    module: Vec<String>,
    /// Inline modules between the file's own module and the declaration.
    inline: Vec<String>,
    name: String,
    path_attr: Option<String>,
    /// The condition that restricts the module, from its own attributes or an enclosing module.
    condition: Option<String>,
}

/// A marker as one file shows it.
struct FileMarker {
    /// The enclosing test function, if any.
    test: Option<String>,
    /// The `cfg` that restricts the test or a module around it, if any.
    condition: Option<String>,
    kind: Verify,
    ids: Vec<String>,
    line: usize,
}

struct FileScan {
    markers: Vec<FileMarker>,
    problems: Vec<(usize, String)>,
    mods: Vec<ModDecl>,
    /// Test functions by full name within the target, with their line.
    tests: Vec<(String, usize)>,
    /// The test functions of `tests` that carry `#[ignore]` without a condition.
    ignored: Vec<String>,
}

/// Where the walk is: module path, inline modules of this file, the enclosing test, and the
/// condition that restricts the code.
#[derive(Clone, Copy)]
struct Context<'a> {
    module: &'a [String],
    inline: &'a [String],
    test: Option<&'a str>,
    condition: Option<&'a str>,
}

/// Scans every target from its root file, following `mod` declarations. `systems` names the
/// binaries compiled on one system only. `read` returns a file's text, or `None` when it does not
/// exist; `display` turns a path into the form used in reports.
pub fn scan(
    targets: &[Target],
    systems: &[SystemBinary],
    read: &dyn Fn(&Path) -> Option<String>,
    display: &dyn Fn(&Path) -> String,
) -> Scan {
    let mut result = Scan::default();
    for target in targets {
        result.binaries.insert(target.binary.clone());
        let system = systems.iter().find(|system| system.binary == target.binary);
        // Where each test function of this target is defined, to find two with one name.
        let mut defined: BTreeMap<String, (String, usize)> = BTreeMap::new();
        // (file, module path, whether the file owns a directory: crate roots and mod.rs, and the
        // condition restricting the file's module)
        let mut queue: Vec<(PathBuf, Vec<String>, bool, Option<String>)> =
            vec![(target.root.clone(), Vec::new(), true, None)];
        while let Some((file, module, owns_dir, condition)) = queue.pop() {
            let shown = display(&file);
            let Some(text) = read(&file) else {
                result
                    .problems
                    .push(Problem::new(&shown, 0, "cannot read this source file"));
                continue;
            };
            result.files = result.files.saturating_add(1);
            let scanned = match scan_source(&text, &module, condition.as_deref()) {
                Ok(scanned) => scanned,
                Err(message) => {
                    result.problems.push(Problem::new(&shown, 0, message));
                    continue;
                }
            };
            for (line, message) in scanned.problems {
                result.problems.push(Problem::new(&shown, line, message));
            }
            for test in scanned.ignored {
                result.ignored.insert(format!("{} {test}", target.binary));
            }
            for (test, line) in scanned.tests {
                let key = format!("{} {test}", target.binary);
                if let Some((first_path, first_line)) = defined.get(&key) {
                    result.problems.push(Problem::new(
                        &shown,
                        line,
                        format!(
                            "the test {test} is defined again (first at {first_path}:{first_line}); \
                             results are joined to markers by name, so one test could take the \
                             credit of the other (QA-030)"
                        ),
                    ));
                } else {
                    defined.insert(key.clone(), (shown.clone(), line));
                }
                result
                    .tests
                    .entry(key)
                    .or_insert_with(|| (shown.clone(), line));
            }
            for marker in scanned.markers {
                let restricted_to =
                    system.filter(|system| marker.condition.as_deref() == Some(system.condition));
                match (marker.test, marker.condition, restricted_to) {
                    (Some(test), Some(_), Some(system)) => {
                        result.system_markers.push((
                            Marker {
                                test: format!("{} {test}", target.binary),
                                kind: marker.kind,
                                ids: marker.ids,
                                path: shown.clone(),
                                line: marker.line,
                            },
                            system.os,
                        ));
                    }
                    (Some(_), Some(condition), None) => result.problems.push(Problem::new(
                        &shown,
                        marker.line,
                        format!(
                            "covers! is in a test compiled only under `{condition}`; a test that \
                             may not compile where the tests run cannot prove a requirement; only \
                             `test` and `feature = \"…\"` may restrict it, or the condition of a \
                             binary of SYSTEM_BINARIES in xtask/src/trace.rs (QA-030)"
                        ),
                    )),
                    (Some(test), None, _) => result.markers.push(Marker {
                        test: format!("{} {test}", target.binary),
                        kind: marker.kind,
                        ids: marker.ids,
                        path: shown.clone(),
                        line: marker.line,
                    }),
                    (None, _, _) => result.problems.push(Problem::new(
                        &shown,
                        marker.line,
                        "covers! is outside a test function; it must be the first statement of a \
                         #[test] function (QA-030)",
                    )),
                }
            }
            let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
            let base = if owns_dir {
                dir.clone()
            } else {
                dir.join(file.file_stem().unwrap_or_default())
            };
            for declared in scanned.mods {
                let module = declared.module;
                let candidates: Vec<(PathBuf, bool)> = if let Some(path) = declared.path_attr {
                    let mut at = dir.clone();
                    at.extend(declared.inline.iter());
                    let child = at.join(path);
                    let owns = child.file_name().is_some_and(|name| name == "mod.rs");
                    vec![(child, owns)]
                } else {
                    let mut at = base.clone();
                    at.extend(declared.inline.iter());
                    vec![
                        (at.join(format!("{}.rs", declared.name)), false),
                        (at.join(&declared.name).join("mod.rs"), true),
                    ]
                };
                match candidates.iter().find(|(path, _)| read(path).is_some()) {
                    Some((path, owns)) => {
                        queue.push((path.clone(), module, *owns, declared.condition));
                    }
                    None => result.problems.push(Problem::new(
                        &shown,
                        0,
                        format!("cannot find the file of `mod {};`", declared.name),
                    )),
                }
            }
        }
    }
    result.problems.sort();
    result
}

/// Scans one file whose items live in `module`.
fn scan_source(text: &str, module: &[String], condition: Option<&str>) -> Result<FileScan, String> {
    let tokens = TokenStream::from_str(text)
        .map_err(|error| format!("cannot tokenize this file as Rust: {error}"))?;
    let mut scan = FileScan {
        markers: Vec::new(),
        problems: Vec::new(),
        mods: Vec::new(),
        tests: Vec::new(),
        ignored: Vec::new(),
    };
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let context = Context {
        module,
        inline: &[],
        test: None,
        condition,
    };
    walk(&tokens, context, &mut scan);
    Ok(scan)
}

/// An identifier's name without the raw prefix: `r#unix` names `unix`.
pub fn unraw(ident: &proc_macro2::Ident) -> String {
    let text = ident.to_string();
    text.strip_prefix("r#")
        .map_or_else(|| text.clone(), str::to_owned)
}

/// The first `cfg` or `cfg_attr` among `attributes` whose condition is not built from `test` and
/// `feature = "…"` alone, as text.
fn restricting_condition(attributes: &[TokenStream]) -> Option<String> {
    attributes.iter().find_map(|attribute| {
        let tokens: Vec<TokenTree> = attribute.clone().into_iter().collect();
        let [TokenTree::Ident(name), TokenTree::Group(group)] = tokens.as_slice() else {
            return None;
        };
        let name = unraw(name);
        if group.delimiter() != Delimiter::Parenthesis
            || !matches!(name.as_str(), "cfg" | "cfg_attr")
        {
            return None;
        }
        let arguments: Vec<TokenTree> = group.stream().into_iter().collect();
        let parts = split_commas(&arguments);
        // `cfg(predicate)`; `cfg_attr(predicate, attributes…)`.
        let predicate = match (name.as_str(), parts.as_slice()) {
            ("cfg", [only]) => *only,
            ("cfg_attr", [first, _, ..]) => *first,
            _ => &[],
        };
        (!is_test_or_feature(predicate)).then(|| format!("#[{name}({})]", group.stream()))
    })
}

/// Splits tokens at the commas between them; a trailing comma adds no empty part.
fn split_commas(tokens: &[TokenTree]) -> Vec<&[TokenTree]> {
    let mut parts: Vec<&[TokenTree]> = tokens
        .split(|token| matches!(token, TokenTree::Punct(punct) if punct.as_char() == ','))
        .collect();
    if parts.last().is_some_and(|last| last.is_empty()) {
        parts.pop();
    }
    parts
}

/// Whether a `cfg` predicate is `test`, `feature = "…"`, "not WebAssembly", or `all`, `any` or
/// `not` of those. An empty `any()` is never true, so it is refused.
///
/// "Not WebAssembly" (`not(target_arch = "wasm32")` or `not(target_family = "wasm")`) is accepted
/// because it holds on every machine that runs the tests: the desktop adapter is compiled only
/// under it, and its tests are still compiled wherever tests run. Every other platform condition
/// is refused, since a test under it is missing on some of those machines.
fn is_test_or_feature(predicate: &[TokenTree]) -> bool {
    if is_not_wasm(predicate) {
        return true;
    }
    match predicate {
        [TokenTree::Ident(ident)] => unraw(ident) == "test",
        [
            TokenTree::Ident(ident),
            TokenTree::Punct(eq),
            TokenTree::Literal(_),
        ] => unraw(ident) == "feature" && eq.as_char() == '=',
        [TokenTree::Ident(ident), TokenTree::Group(group)]
            if group.delimiter() == Delimiter::Parenthesis =>
        {
            let inner: Vec<TokenTree> = group.stream().into_iter().collect();
            let parts = split_commas(&inner);
            let every = !parts.is_empty() && parts.iter().all(|part| is_test_or_feature(part));
            match unraw(ident).as_str() {
                "all" | "any" => every,
                "not" => every && parts.len() == 1,
                _ => false,
            }
        }
        _ => false,
    }
}

/// Whether a predicate is exactly `not(target_arch = "wasm32")` or `not(target_family = "wasm")`.
fn is_not_wasm(predicate: &[TokenTree]) -> bool {
    let [TokenTree::Ident(not), TokenTree::Group(group)] = predicate else {
        return false;
    };
    if unraw(not) != "not" || group.delimiter() != Delimiter::Parenthesis {
        return false;
    }
    let inner: Vec<TokenTree> = group.stream().into_iter().collect();
    let [
        TokenTree::Ident(key),
        TokenTree::Punct(eq),
        TokenTree::Literal(value),
    ] = inner.as_slice()
    else {
        return false;
    };
    let value = value.to_string();
    eq.as_char() == '='
        && matches!(
            (unraw(key).as_str(), value.as_str()),
            ("target_arch", "\"wasm32\"") | ("target_family", "\"wasm\"")
        )
}

fn line_of(token: &TokenTree) -> usize {
    token.span().start().line
}

fn is_ident(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if ident == name)
}

fn is_punct(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == c)
}

/// Words that start an item which is not a function or module, so that attributes before them
/// do not carry over to a later function.
const OTHER_ITEMS: [&str; 10] = [
    "struct",
    "enum",
    "union",
    "trait",
    "impl",
    "use",
    "static",
    "let",
    "type",
    "macro_rules",
];

/// Walks a token sequence in `context`.
fn walk(tokens: &[TokenTree], context: Context<'_>, scan: &mut FileScan) {
    let Context {
        module,
        inline,
        test,
        ..
    } = context;
    // An inner attribute (`#![cfg(…)]`) restricts the rest of the module or function.
    let mut condition: Option<String> = context.condition.map(str::to_owned);
    let mut attributes: Vec<TokenStream> = Vec::new();
    let mut index = 0_usize;
    while let Some(token) = tokens.get(index) {
        let next = index.saturating_add(1);
        match token {
            // An outer attribute: `#` followed by `[…]`.
            TokenTree::Punct(punct) if punct.as_char() == '#' => {
                if let Some(TokenTree::Group(group)) = tokens.get(next)
                    && group.delimiter() == Delimiter::Bracket
                {
                    attributes.push(group.stream());
                    index = next.saturating_add(1);
                    continue;
                }
                // An inner attribute: `#`, `!`, then `[…]`.
                if is_punct(tokens.get(next), '!')
                    && let Some(TokenTree::Group(group)) = tokens.get(next.saturating_add(1))
                    && group.delimiter() == Delimiter::Bracket
                {
                    if condition.is_none() {
                        condition = restricting_condition(&[group.stream()]);
                    }
                    index = next.saturating_add(2);
                    continue;
                }
            }
            // `pub(crate)` and the other visibilities: the group must not end the attributes.
            TokenTree::Ident(ident) if ident == "pub" => {
                if let Some(TokenTree::Group(group)) = tokens.get(next)
                    && group.delimiter() == Delimiter::Parenthesis
                {
                    index = next.saturating_add(1);
                    continue;
                }
            }
            TokenTree::Ident(ident) if ident == "mod" => {
                if let Some(TokenTree::Ident(name)) = tokens.get(next) {
                    let name = name.to_string();
                    let after = next.saturating_add(1);
                    let child_condition = condition
                        .clone()
                        .or_else(|| restricting_condition(&attributes));
                    match tokens.get(after) {
                        Some(TokenTree::Group(body)) if body.delimiter() == Delimiter::Brace => {
                            let inner: Vec<TokenTree> = body.stream().into_iter().collect();
                            let mut child = module.to_vec();
                            child.push(name.clone());
                            let mut child_inline = inline.to_vec();
                            child_inline.push(name);
                            let child_context = Context {
                                module: &child,
                                inline: &child_inline,
                                test: None,
                                condition: child_condition.as_deref(),
                            };
                            walk(&inner, child_context, scan);
                        }
                        _ => {
                            let mut child = module.to_vec();
                            child.push(name.clone());
                            scan.mods.push(ModDecl {
                                module: child,
                                inline: inline.to_vec(),
                                name,
                                path_attr: attributes.iter().find_map(path_attribute),
                                condition: child_condition,
                            });
                        }
                    }
                    attributes.clear();
                    index = after.saturating_add(1);
                    continue;
                }
            }
            TokenTree::Ident(ident) if ident == "fn" => {
                if let Some(TokenTree::Ident(name)) = tokens.get(next) {
                    // The body is the first brace group after the name.
                    let body = tokens
                        .iter()
                        .enumerate()
                        .skip(next)
                        .take_while(|(_, token)| !is_punct(Some(token), ';'))
                        .find_map(|(position, token)| match token {
                            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                                Some((position, group))
                            }
                            _ => None,
                        });
                    if let Some((position, body)) = body {
                        let is_test = attributes.iter().any(is_test_attribute);
                        let mut full = module.to_vec();
                        full.push(name.to_string());
                        let full = full.join("::");
                        if is_test {
                            scan.tests.push((full.clone(), line_of(token)));
                            if attributes.iter().any(is_ignore_attribute) {
                                scan.ignored.push(full.clone());
                            }
                        }
                        let own_condition = condition
                            .clone()
                            .or_else(|| restricting_condition(&attributes));
                        let inner: Vec<TokenTree> = body.stream().into_iter().collect();
                        let body_context = Context {
                            module,
                            inline,
                            test: is_test.then_some(full.as_str()),
                            condition: own_condition.as_deref(),
                        };
                        walk(&inner, body_context, scan);
                        attributes.clear();
                        index = position.saturating_add(1);
                        continue;
                    }
                }
            }
            TokenTree::Ident(ident) if ident == "covers" && is_punct(tokens.get(next), '!') => {
                if let Some(TokenTree::Group(group)) = tokens.get(next.saturating_add(1)) {
                    let line = line_of(token);
                    match marker_arguments(group.stream()) {
                        Ok((kind, ids)) => scan.markers.push(FileMarker {
                            test: test.map(str::to_owned),
                            condition: condition.clone(),
                            kind,
                            ids,
                            line,
                        }),
                        Err(message) => scan.problems.push((line, message)),
                    }
                    attributes.clear();
                    index = next.saturating_add(2);
                    continue;
                }
            }
            // A macro definition holds patterns and templates, not invocations: `covers!` itself
            // calls `$crate::covers!(@ids …)` in its expansion.
            TokenTree::Ident(ident)
                if ident == "macro_rules" && is_punct(tokens.get(next), '!') =>
            {
                attributes.clear();
                // `macro_rules! name { … }`: skip the name and the body.
                index = next.saturating_add(3);
                continue;
            }
            TokenTree::Ident(ident) if OTHER_ITEMS.iter().any(|item| ident == item) => {
                attributes.clear();
            }
            TokenTree::Punct(punct) if punct.as_char() == ';' => attributes.clear(),
            TokenTree::Group(group) => {
                attributes.clear();
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                let group_context = Context {
                    condition: condition.as_deref(),
                    ..context
                };
                walk(&inner, group_context, scan);
            }
            _ => {}
        }
        index = next;
    }
}

/// Whether an attribute's path ends in `test`: `test`, `tokio::test`, `tokio::test(flavor = …)`.
fn is_test_attribute(attribute: &TokenStream) -> bool {
    let tokens: Vec<TokenTree> = attribute.clone().into_iter().collect();
    let path_end = tokens
        .iter()
        .position(|token| matches!(token, TokenTree::Group(_)))
        .unwrap_or(tokens.len());
    let path = tokens.get(..path_end).unwrap_or_default();
    let is_path = path.iter().all(|token| match token {
        TokenTree::Ident(_) => true,
        TokenTree::Punct(punct) => punct.as_char() == ':',
        _ => false,
    });
    is_path && tokens.len() <= path_end.saturating_add(1) && is_ident(path.last(), "test")
}

/// Whether an attribute is `ignore` or `ignore = "reason"`. `cfg_attr(…, ignore)` is not: it
/// ignores the test only under its condition.
fn is_ignore_attribute(attribute: &TokenStream) -> bool {
    let tokens: Vec<TokenTree> = attribute.clone().into_iter().collect();
    match tokens.as_slice() {
        [TokenTree::Ident(name)] => name == "ignore",
        [
            TokenTree::Ident(name),
            TokenTree::Punct(eq),
            TokenTree::Literal(_),
        ] => name == "ignore" && eq.as_char() == '=',
        _ => false,
    }
}

/// Problems for the tests of `binaries` (`package::binary`) that are not ignored. The `ci`
/// profile leaves those binaries out and every other profile runs only their ignored tests, so a
/// test there that is not ignored would be run by no row of `cargo xtask ci` (QA-030).
pub fn not_ignored(scan: &Scan, binaries: &[String]) -> Vec<Problem> {
    scan.tests
        .iter()
        .filter(|(name, _)| {
            name.split_once(' ')
                .is_some_and(|(binary, _)| binaries.iter().any(|listed| listed == binary))
        })
        .filter(|(name, _)| !scan.ignored.contains(*name))
        .map(|(name, (path, line))| {
            Problem::new(
                path,
                *line,
                format!(
                    "the test {name} is not #[ignore]d, but its binary is left out of the `ci` \
                     profile and the profiles that run it run only ignored tests, so no row of \
                     `cargo xtask ci` would run it; mark it #[ignore = \"…\"] (QA-030)"
                ),
            )
        })
        .collect()
}

/// The value of `#[path = "…"]`.
fn path_attribute(attribute: &TokenStream) -> Option<String> {
    let tokens: Vec<TokenTree> = attribute.clone().into_iter().collect();
    match tokens.as_slice() {
        [
            TokenTree::Ident(name),
            TokenTree::Punct(eq),
            TokenTree::Literal(value),
        ] if name == "path" && eq.as_char() == '=' => string_literal(&value.to_string()),
        _ => None,
    }
}

/// The value of a string literal token, plain (`"…"`) or raw (`r"…"`, `r#"…"#`). Escapes are not
/// interpreted: a requirement ID never needs one, and a literal with one is rejected.
pub fn string_literal(token: &str) -> Option<String> {
    if let Some(raw) = token.strip_prefix('r') {
        let hashes = raw.bytes().take_while(|byte| *byte == b'#').count();
        let fence = "#".repeat(hashes);
        let inner = raw
            .strip_prefix(fence.as_str())?
            .strip_prefix('"')?
            .strip_suffix(fence.as_str())?
            .strip_suffix('"')?;
        return Some(inner.to_owned());
    }
    let inner = token.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains('\\')).then(|| inner.to_owned())
}

/// Reads `"A-001", "B-002"` or `P: "A-001"`, the forms `covers!` accepts.
fn marker_arguments(stream: TokenStream) -> Result<(Verify, Vec<String>), String> {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let (kind, rest) = match tokens.as_slice() {
        [TokenTree::Ident(kind), TokenTree::Punct(colon), rest @ ..]
            if colon.as_char() == ':' && colon.spacing() == Spacing::Alone =>
        {
            let code = kind.to_string();
            match Verify::parse(&code) {
                Some(verify) if verify.is_test() && verify != Verify::U => (verify, rest),
                _ => {
                    return Err(format!(
                        "covers!: unknown test kind {code}; use P, C, UI, E, W or B, or no kind \
                         for a unit test"
                    ));
                }
            }
        }
        rest => (Verify::U, rest),
    };
    let mut ids = Vec::new();
    for (position, token) in rest.iter().enumerate() {
        let expect_comma = position % 2 == 1;
        match token {
            TokenTree::Punct(punct) if expect_comma && punct.as_char() == ',' => {}
            TokenTree::Literal(literal) if !expect_comma => {
                let text = literal.to_string();
                let id = string_literal(&text)
                    .ok_or_else(|| format!("covers!: {text} is not a plain string literal"))?;
                ids.push(id);
            }
            other => return Err(format!("covers!: unexpected `{other}`")),
        }
    }
    if ids.is_empty() {
        return Err(String::from("covers!: names no requirement"));
    }
    Ok((kind, ids))
}

#[cfg(test)]
mod tests {
    use super::{Marker, SystemBinary, Target, not_ignored, scan, string_literal};
    use crate::catalog::Verify;
    use firecraft_testkit::covers;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    fn run(files: &[(&str, &str)], root: &str) -> (Vec<Marker>, Vec<String>) {
        let files: BTreeMap<PathBuf, String> = files
            .iter()
            .map(|(path, text)| (PathBuf::from(path), (*text).to_owned()))
            .collect();
        let read = |path: &Path| files.get(path).cloned();
        let display = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let targets = [Target {
            binary: String::from("pkg"),
            root: PathBuf::from(root),
        }];
        let result = scan(&targets, &[], &read, &display);
        let problems = result.problems.iter().map(ToString::to_string).collect();
        (result.markers, problems)
    }

    fn summary(markers: &[Marker]) -> Vec<(String, Verify, String, usize)> {
        markers
            .iter()
            .map(|marker| {
                (
                    marker.test.clone(),
                    marker.kind,
                    marker.ids.join(","),
                    marker.line,
                )
            })
            .collect()
    }

    #[test]
    fn attributes_markers_to_their_tests_across_modules() {
        covers!("QA-030");
        let lib = r##"
//! covers!("XX-001") in a comment is not a marker.
mod layers;
#[cfg(test)]
mod tests {
    use super::*;
    const TEXT: &str = "covers!(\"XX-002\")";
    #[test]
    fn plain() {
        covers!("ARC-010", "ARC-011",);
        let _ = 'a';
        fn helper<'a>(x: &'a str) -> &'a str { x }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn property() -> Result<(), String> {
        firecraft_testkit::covers!(P: r#"QA-030"#);
        Ok(())
    }
    proptest! {
        #[test]
        fn generated(x in 0..10) { covers!(UI: "UX-001"); }
    }
}
"##;
        // The definition of the macro itself is not a marker.
        let lib = format!(
            "{lib}macro_rules! covers {{\n    (P: $($id:literal),+) => {{ $crate::covers!(@ids $($id),+); }};\n}}\n"
        );
        let lib = lib.as_str();
        let layers = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn deep() {\n        covers!(E: \"ARC-014\");\n    }\n}\n";
        let (markers, problems) = run(
            &[
                ("crate/src/lib.rs", lib),
                ("crate/src/layers/mod.rs", layers),
            ],
            "crate/src/lib.rs",
        );
        assert_eq!(problems, Vec::<String>::new());
        let mut found = summary(&markers);
        found.sort();
        assert_eq!(
            found,
            [
                (
                    "pkg layers::tests::deep".to_owned(),
                    Verify::E,
                    "ARC-014".to_owned(),
                    5
                ),
                (
                    "pkg tests::generated".to_owned(),
                    Verify::Ui,
                    "UX-001".to_owned(),
                    21
                ),
                (
                    "pkg tests::plain".to_owned(),
                    Verify::U,
                    "ARC-010,ARC-011".to_owned(),
                    10
                ),
                (
                    "pkg tests::property".to_owned(),
                    Verify::P,
                    "QA-030".to_owned(),
                    16
                ),
            ]
        );
    }

    #[test]
    fn follows_module_files_of_non_root_files() {
        covers!("QA-030");
        let (markers, problems) = run(
            &[
                ("src/main.rs", "mod a;\n"),
                ("src/a.rs", "mod b;\nmod inner { mod c; }\n"),
                ("src/a/b.rs", "#[test]\nfn t() { covers!(\"QA-030\"); }\n"),
                (
                    "src/a/inner/c.rs",
                    "#[test]\nfn t() { covers!(\"QA-030\"); }\n",
                ),
            ],
            "src/main.rs",
        );
        assert_eq!(problems, Vec::<String>::new());
        let mut tests: Vec<String> = markers.into_iter().map(|marker| marker.test).collect();
        tests.sort();
        assert_eq!(tests, ["pkg a::b::t", "pkg a::inner::c::t"]);
    }

    #[test]
    fn a_marker_outside_a_test_is_an_error() {
        covers!("QA-030");
        let source = "covers!(\"QA-030\");\nfn helper() {\n    covers!(\"QA-030\");\n}\n\
                      #[test]\nfn t() {\n    fn nested() { covers!(\"QA-030\"); }\n    covers!(R: \"QA-030\");\n    covers!(\"QA-030\" \"QA-031\");\n}\nmod missing;\n";
        let (markers, problems) = run(&[("src/lib.rs", source)], "src/lib.rs");
        assert_eq!(markers, []);
        let outside = "covers! is outside a test function; it must be the first statement of a \
                       #[test] function (QA-030)";
        assert_eq!(
            problems,
            [
                "src/lib.rs: cannot find the file of `mod missing;`".to_owned(),
                format!("src/lib.rs:1: {outside}"),
                format!("src/lib.rs:3: {outside}"),
                format!("src/lib.rs:7: {outside}"),
                "src/lib.rs:8: covers!: unknown test kind R; use P, C, UI, E, W or B, or no kind \
                 for a unit test"
                    .to_owned(),
                "src/lib.rs:9: covers!: unexpected `\"QA-031\"`".to_owned(),
            ]
        );
    }

    #[test]
    fn a_second_test_with_the_same_name_is_an_error_whatever_its_cfg() {
        covers!("QA-030");
        // The reviewer's probe: a twin that never compiles must not take the credit of the real
        // test, and neither may platform twins.
        let source = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn real() { covers!(\"QA-030\"); }\n\
                      \n    #[cfg(any())]\n    #[test]\n    fn real() { covers!(\"SEC-089\"); }\n}\n\
                      #[cfg(windows)]\nmod imp {\n    #[test]\n    fn t() {}\n}\n\
                      #[cfg(not(windows))]\nmod imp {\n    #[test]\n    fn t() {}\n}\n";
        let (markers, problems) = run(&[("src/lib.rs", source)], "src/lib.rs");
        assert_eq!(summary(&markers).len(), 1);
        assert_eq!(markers[0].ids, ["QA-030"]);
        assert_eq!(problems.len(), 3, "{problems:#?}");
        assert!(problems.iter().any(|problem| problem.starts_with(
            "src/lib.rs:8: the test tests::real is defined again (first at src/lib.rs:4)"
        )));
        assert!(problems.iter().any(|problem| {
            problem.starts_with("src/lib.rs:8: covers! is in a test compiled only under `#[cfg(any")
        }));
        assert!(problems.iter().any(|problem| problem.starts_with(
            "src/lib.rs:18: the test imp::t is defined again (first at src/lib.rs:13)"
        )));
    }

    #[test]
    fn a_marker_in_code_that_is_only_left_out_of_the_web_build_counts() {
        covers!("QA-030");
        let source = "\
#[cfg(not(target_arch = \"wasm32\"))]
mod desktop {
    #[cfg(test)]
    mod tests {
        #[test]
        fn runs_wherever_tests_run() { covers!(\"QA-030\"); }
    }
}
#[cfg(all(test, not(target_family = \"wasm\")))]
mod also {
    #[test]
    fn fine() { covers!(\"QA-030\"); }
}
#[cfg(target_arch = \"wasm32\")]
mod web {
    #[test]
    fn never_runs_under_the_test_runner() { covers!(\"QA-030\"); }
}
#[cfg(not(target_arch = \"x86_64\"))]
mod other {
    #[test]
    fn missing_on_most_machines() { covers!(\"QA-030\"); }
}
";
        let (markers, problems) = run(&[("src/lib.rs", source)], "src/lib.rs");
        let tests: Vec<String> = markers.iter().map(|marker| marker.test.clone()).collect();
        assert_eq!(
            tests,
            [
                "pkg desktop::tests::runs_wherever_tests_run",
                "pkg also::fine"
            ]
        );
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn a_marker_under_a_platform_cfg_is_an_error() {
        covers!("QA-030");
        let source = "\
#[cfg(all(test, feature = \"fakes\"))]
mod a {
    #[test]
    #[cfg_attr(not(test), ignore)]
    fn ok() { covers!(\"QA-030\"); }
}
#[cfg(r#windows)]
mod b {
    #[test]
    fn on_windows() { covers!(\"QA-030\"); }
}
mod c;
#[cfg(test)]
mod d {
    #[test]
    #[cfg_attr(miri, ignore)]
    fn attr() { covers!(\"QA-030\"); }
    #[test]
    #[cfg(target_os = \"linux\")]
    fn linux() { covers!(\"QA-030\"); }
}
";
        let inner = "#![cfg(unix)]\n#[test]\nfn inner() { covers!(\"QA-030\"); }\n";
        let (markers, problems) = run(&[("src/lib.rs", source), ("src/c.rs", inner)], "src/lib.rs");
        let tests: Vec<String> = markers.iter().map(|marker| marker.test.clone()).collect();
        assert_eq!(tests, ["pkg a::ok"]);
        let lines: Vec<&str> = problems
            .iter()
            .map(|problem| {
                problem
                    .split(": covers! is in a test compiled only under")
                    .next()
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            lines,
            [
                "src/c.rs:3",
                "src/lib.rs:10",
                "src/lib.rs:17",
                "src/lib.rs:20"
            ],
            "{problems:#?}"
        );
    }

    #[test]
    fn a_binary_compiled_on_one_system_only_keeps_its_markers_apart() {
        // The drive-letter test is compiled on Windows only: its markers are kept with their
        // system, never counted with the others, and only under exactly the condition named.
        covers!("QA-030");
        let root = "#![cfg(windows)]\n#![allow(clippy::unwrap_used)]\nmod more;\n\
                    #[test]\n#[ignore]\nfn on_windows() { covers!(C: \"SEC-126\"); }\n";
        let more = "#[test]\n#[ignore]\nfn deeper() { covers!(C: \"SEC-126\"); }\n";
        let other = "#![cfg(unix)]\n#[test]\nfn on_unix() { covers!(C: \"SEC-126\"); }\n";
        let files: BTreeMap<PathBuf, String> = BTreeMap::from([
            (PathBuf::from("tests/drives.rs"), root.to_owned()),
            (PathBuf::from("tests/more.rs"), more.to_owned()),
            (PathBuf::from("tests/other.rs"), other.to_owned()),
        ]);
        let read = |path: &Path| files.get(path).cloned();
        let display = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let targets = [
            Target {
                binary: String::from("pkg::drives"),
                root: PathBuf::from("tests/drives.rs"),
            },
            Target {
                binary: String::from("pkg::other"),
                root: PathBuf::from("tests/other.rs"),
            },
        ];
        let systems = [
            SystemBinary {
                binary: "pkg::drives",
                condition: "#[cfg(windows)]",
                os: "windows",
            },
            // Another binary's condition is not this one's.
            SystemBinary {
                binary: "pkg::other",
                condition: "#[cfg(windows)]",
                os: "windows",
            },
        ];
        let result = scan(&targets, &systems, &read, &display);
        assert!(result.markers.is_empty());
        let kept: Vec<(String, &str)> = result
            .system_markers
            .iter()
            .map(|(marker, os)| (marker.test.clone(), *os))
            .collect();
        assert_eq!(
            kept,
            [
                (String::from("pkg::drives on_windows"), "windows"),
                (String::from("pkg::drives more::deeper"), "windows")
            ]
        );
        let problems: Vec<String> = result.problems.iter().map(ToString::to_string).collect();
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].starts_with(
            "tests/other.rs:3: covers! is in a test compiled only under `#[cfg(unix)]`"
        ));
        // Without the table, the binary is refused as any other.
        let plain = scan(&targets, &[], &read, &display);
        assert!(plain.system_markers.is_empty());
        assert_eq!(plain.problems.len(), 3);
    }

    #[test]
    fn recognizes_tests_with_any_visibility() {
        covers!("QA-030");
        let source = "#[test]\npub(crate) fn a() { covers!(\"QA-030\"); }\n\
                      #[test]\npub(in crate::x) async fn b() { covers!(\"QA-030\"); }\n\
                      #[test]\npub fn c() { covers!(\"QA-030\"); }\n";
        let (markers, problems) = run(&[("src/lib.rs", source)], "src/lib.rs");
        assert_eq!(problems, Vec::<String>::new());
        let tests: Vec<String> = markers.iter().map(|marker| marker.test.clone()).collect();
        assert_eq!(tests, ["pkg a", "pkg b", "pkg c"]);
    }

    #[test]
    fn reads_plain_and_raw_string_literals() {
        covers!("QA-030");
        assert_eq!(string_literal("\"QA-030\"").as_deref(), Some("QA-030"));
        assert_eq!(string_literal("r\"QA-030\"").as_deref(), Some("QA-030"));
        assert_eq!(string_literal("r##\"QA-030\"##").as_deref(), Some("QA-030"));
        assert_eq!(string_literal("\"QA\\x2d030\""), None);
        assert_eq!(string_literal("b\"QA-030\""), None);
    }

    #[test]
    fn every_test_of_a_binary_the_ci_profile_leaves_out_must_be_ignored() {
        covers!("QA-030");
        let source = "#[test]\n#[ignore = \"needs a browser\"]\nfn reasoned() {}\n\
                      #[tokio::test]\n#[ignore]\nasync fn bare() {}\n\
                      #[test]\nfn forgotten() {}\n\
                      #[test]\n#[cfg_attr(not(test), ignore)]\nfn only_sometimes() {}\n";
        let files: BTreeMap<PathBuf, String> =
            BTreeMap::from([(PathBuf::from("tests/web.rs"), source.to_owned())]);
        let read = |path: &Path| files.get(path).cloned();
        let display = |path: &Path| path.to_string_lossy().replace('\\', "/");
        let targets = [Target {
            binary: String::from("pkg::web"),
            root: PathBuf::from("tests/web.rs"),
        }];
        let result = scan(&targets, &[], &read, &display);
        assert_eq!(
            result.ignored.iter().collect::<Vec<_>>(),
            ["pkg::web bare", "pkg::web reasoned"]
        );
        let problems: Vec<String> = not_ignored(&result, &[String::from("pkg::web")])
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(problems.len(), 2, "{problems:#?}");
        assert!(
            problems[0]
                .starts_with("tests/web.rs:8: the test pkg::web forgotten is not #[ignore]d")
                && problems[1].starts_with("tests/web.rs:11: the test pkg::web only_sometimes"),
            "{problems:#?}"
        );
        // A binary the ci profile runs may hold tests that are not ignored.
        assert!(not_ignored(&result, &[String::from("pkg::other")]).is_empty());
    }
}
