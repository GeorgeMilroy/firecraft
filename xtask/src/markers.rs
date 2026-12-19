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

use std::path::{Path, PathBuf};
use std::str::FromStr;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

use crate::catalog::{Problem, Verify};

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
}

/// A `mod name;` declaration, to be followed to its file.
struct ModDecl {
    /// The module path of the declared module.
    module: Vec<String>,
    /// Inline modules between the file's own module and the declaration.
    inline: Vec<String>,
    name: String,
    path_attr: Option<String>,
}

struct FileScan {
    markers: Vec<(Option<String>, Verify, Vec<String>, usize)>,
    problems: Vec<(usize, String)>,
    mods: Vec<ModDecl>,
}

/// Scans every target from its root file, following `mod` declarations. `read` returns a file's
/// text, or `None` when it does not exist; `display` turns a path into the form used in reports.
pub fn scan(
    targets: &[Target],
    read: &dyn Fn(&Path) -> Option<String>,
    display: &dyn Fn(&Path) -> String,
) -> Scan {
    let mut result = Scan::default();
    for target in targets {
        // (file, module path, whether the file owns a directory: crate roots and mod.rs)
        let mut queue: Vec<(PathBuf, Vec<String>, bool)> =
            vec![(target.root.clone(), Vec::new(), true)];
        while let Some((file, module, owns_dir)) = queue.pop() {
            let shown = display(&file);
            let Some(text) = read(&file) else {
                result
                    .problems
                    .push(Problem::new(&shown, 0, "cannot read this source file"));
                continue;
            };
            result.files = result.files.saturating_add(1);
            let scanned = match scan_source(&text, &module) {
                Ok(scanned) => scanned,
                Err(message) => {
                    result.problems.push(Problem::new(&shown, 0, message));
                    continue;
                }
            };
            for (line, message) in scanned.problems {
                result.problems.push(Problem::new(&shown, line, message));
            }
            for (test, kind, ids, line) in scanned.markers {
                match test {
                    Some(test) => result.markers.push(Marker {
                        test: format!("{} {test}", target.binary),
                        kind,
                        ids,
                        path: shown.clone(),
                        line,
                    }),
                    None => result.problems.push(Problem::new(
                        &shown,
                        line,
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
                    Some((path, owns)) => queue.push((path.clone(), module, *owns)),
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
fn scan_source(text: &str, module: &[String]) -> Result<FileScan, String> {
    let tokens = TokenStream::from_str(text)
        .map_err(|error| format!("cannot tokenize this file as Rust: {error}"))?;
    let mut scan = FileScan {
        markers: Vec::new(),
        problems: Vec::new(),
        mods: Vec::new(),
    };
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    walk(&tokens, module, &[], None, &mut scan);
    Ok(scan)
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

/// Walks a token sequence. `module` is the module path, `inline` the inline modules opened in
/// this file, `test` the enclosing test function, if any.
fn walk(
    tokens: &[TokenTree],
    module: &[String],
    inline: &[String],
    test: Option<&str>,
    scan: &mut FileScan,
) {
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
                // `#!` starts an inner attribute; its group is skipped below like any other.
            }
            TokenTree::Ident(ident) if ident == "mod" => {
                if let Some(TokenTree::Ident(name)) = tokens.get(next) {
                    let name = name.to_string();
                    let after = next.saturating_add(1);
                    match tokens.get(after) {
                        Some(TokenTree::Group(body)) if body.delimiter() == Delimiter::Brace => {
                            let inner: Vec<TokenTree> = body.stream().into_iter().collect();
                            let mut child = module.to_vec();
                            child.push(name.clone());
                            let mut child_inline = inline.to_vec();
                            child_inline.push(name);
                            walk(&inner, &child, &child_inline, None, scan);
                        }
                        _ => {
                            let mut child = module.to_vec();
                            child.push(name.clone());
                            scan.mods.push(ModDecl {
                                module: child,
                                inline: inline.to_vec(),
                                name,
                                path_attr: attributes.iter().find_map(path_attribute),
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
                        let inner: Vec<TokenTree> = body.stream().into_iter().collect();
                        walk(
                            &inner,
                            module,
                            inline,
                            is_test.then_some(full.as_str()),
                            scan,
                        );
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
                        Ok((kind, ids)) => {
                            scan.markers
                                .push((test.map(str::to_owned), kind, ids, line));
                        }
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
                walk(&inner, module, inline, test, scan);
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
    use super::{Marker, Target, scan, string_literal};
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
        let result = scan(&targets, &read, &display);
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
    fn reads_plain_and_raw_string_literals() {
        covers!("QA-030");
        assert_eq!(string_literal("\"QA-030\"").as_deref(), Some("QA-030"));
        assert_eq!(string_literal("r\"QA-030\"").as_deref(), Some("QA-030"));
        assert_eq!(string_literal("r##\"QA-030\"##").as_deref(), Some("QA-030"));
        assert_eq!(string_literal("\"QA\\x2d030\""), None);
        assert_eq!(string_literal("b\"QA-030\""), None);
    }
}
