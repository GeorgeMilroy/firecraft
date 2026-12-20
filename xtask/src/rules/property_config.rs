//! QA-074: property tests take their configuration from the test kit alone, so that the same
//! commit runs the same cases and no run writes failure files into the source tree.
//!
//! proptest's own defaults are the opposite: a seed from the operating system, and failure files
//! (`proptest-regressions/`) written next to the sources. `firecraft_testkit::property::config`
//! fixes both. Every tracked `.rs` file is read as Rust tokens, so comments, doc comments and
//! string literals never count, and nested items, macro bodies and test modules do:
//!
//! - **Every `proptest!` block starts with `#![proptest_config(config(…))]`**, where `config` is
//!   the kit's: written `firecraft_testkit::property::config` or `property::config`, or a bare
//!   `config` that the file imports from `firecraft_testkit::property`, and called with nothing
//!   after the call. The closure forms of `proptest!` (`proptest!(|(x in …)| …)`) take proptest's
//!   default configuration and are refused with the rest.
//! - **No configuration or runner is built anywhere else**: outside [`KIT_FILE`], the identifiers
//!   `TestRunner` and `ProptestConfig`, the path `test_runner::Config`, and, in a file that names
//!   `proptest`, a `Config { … }` literal are refused. A plain test that draws values from a
//!   generator uses the kit's `property::draw`, which runs on the same configuration.
//! - **No failure file is tracked**: no `proptest-regressions` folder and no
//!   `*.proptest-regressions` file.
//!
//! What a token scan cannot see: a configuration that a declarative macro assembles from its
//! arguments (`#![proptest_config($c)]` is refused, but a macro that writes `proptest!` itself
//! from pieces is read only as the pieces), and proptest's `PROPTEST_*` environment variables,
//! which a developer sets on purpose for a deeper local run.

use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::{Finding, finding};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "QA-074";

/// The one file that may build a configuration or a runner: the kit's property module.
pub const KIT_FILE: &str = "crates/testkit/src/property.rs";

/// The name of proptest's failure files and of the folder it keeps them in.
const REGRESSIONS: &str = "proptest-regressions";

fn is_punct(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == c)
}

fn is_ident(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if unraw(ident) == name)
}

fn line_of(token: &TokenTree) -> usize {
    token.span().start().line
}

/// Whether `tokens` are a call of the kit's `config` and nothing more: `config(…)`,
/// `property::config(…)` or `firecraft_testkit::property::config(…)`, the bare form only when
/// the file imports it.
fn is_kit_config_call(tokens: &[TokenTree], imports_config: bool) -> bool {
    let (path, call) = match tokens {
        [path @ .., TokenTree::Group(call)] if call.delimiter() == Delimiter::Parenthesis => {
            (path, call)
        }
        _ => return false,
    };
    // The arguments are the case count; only the callee matters.
    let _ = call;
    let mut names = Vec::new();
    let mut expect_name = true;
    let mut rest = path;
    while let Some((token, tail)) = rest.split_first() {
        match token {
            TokenTree::Ident(ident) if expect_name => {
                names.push(unraw(ident));
                expect_name = false;
                rest = tail;
            }
            TokenTree::Punct(first) if !expect_name && first.as_char() == ':' => {
                let Some((TokenTree::Punct(second), after)) = tail.split_first() else {
                    return false;
                };
                if second.as_char() != ':' {
                    return false;
                }
                expect_name = true;
                rest = after;
            }
            _ => return false,
        }
    }
    if expect_name {
        return false;
    }
    match names.as_slice() {
        [config] => config == "config" && imports_config,
        [property, config] => property == "property" && config == "config",
        [kit, property, config] => {
            kit == "firecraft_testkit" && property == "property" && config == "config"
        }
        _ => false,
    }
}

/// Whether the file imports the kit's `config` under its own name: `use
/// firecraft_testkit::property::config;` or `use firecraft_testkit::property::{…, config, …};`.
fn imports_kit_config(tokens: &[TokenTree]) -> bool {
    tokens.iter().enumerate().any(|(at, token)| match token {
        TokenTree::Group(group) => {
            imports_kit_config(&group.stream().into_iter().collect::<Vec<_>>())
        }
        TokenTree::Ident(ident) if unraw(ident) == "use" => {
            let tree: Vec<&TokenTree> = tokens
                .get(at.saturating_add(1)..)
                .unwrap_or_default()
                .iter()
                .take_while(|token| !is_punct(Some(token), ';'))
                .collect();
            use_tree_names_config(&tree)
        }
        _ => false,
    })
}

/// Whether a `use` tree (the tokens after `use`) is `firecraft_testkit::property::config` or
/// `firecraft_testkit::property::{…}` with `config` among the braces, not renamed.
fn use_tree_names_config(tree: &[&TokenTree]) -> bool {
    let words: Vec<String> = tree
        .iter()
        .filter_map(|token| match token {
            TokenTree::Ident(ident) => Some(unraw(ident)),
            _ => None,
        })
        .collect();
    let prefix_ok = words.first().map(String::as_str) == Some("firecraft_testkit")
        && words.get(1).map(String::as_str) == Some("property");
    if !prefix_ok {
        return false;
    }
    match tree.last() {
        Some(TokenTree::Ident(ident)) => unraw(ident) == "config" && words.len() == 3,
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace => {
            let inner: Vec<TokenTree> = group.stream().into_iter().collect();
            inner.iter().enumerate().any(|(at, token)| {
                is_ident(Some(token), "config")
                    && !is_ident(inner.get(at.saturating_add(1)), "as")
                    && !is_punct(inner.get(at.saturating_add(1)), ':')
                    && !(at > 0 && is_punct(inner.get(at.saturating_sub(1)), ':'))
            })
        }
        _ => false,
    }
}

/// The findings in `tokens` and every group inside them.
fn scan(
    tokens: &[TokenTree],
    path: &str,
    names_proptest: bool,
    imports_config: bool,
    out: &mut Vec<Finding>,
) {
    let kit = path == KIT_FILE;
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at.saturating_add(1));
        match token {
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                scan(&inner, path, names_proptest, imports_config, out);
            }
            TokenTree::Ident(ident) if unraw(ident) == "proptest" && is_punct(next, '!') => {
                if let Some(TokenTree::Group(body)) = tokens.get(at.saturating_add(2)) {
                    let inner: Vec<TokenTree> = body.stream().into_iter().collect();
                    if !starts_with_kit_config(&inner, imports_config) {
                        out.push(finding(
                            path,
                            line_of(token),
                            ID,
                            "a `proptest!` block that does not start with \
                             `#![proptest_config(config(…))]` naming the kit's \
                             `firecraft_testkit::property::config` runs on proptest's defaults: \
                             a random seed and failure files written into the source tree",
                        ));
                    }
                }
            }
            TokenTree::Ident(ident)
                if !kit && matches!(unraw(ident).as_str(), "TestRunner" | "ProptestConfig") =>
            {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    format!(
                        "`{ident}` outside {KIT_FILE}: a property test's runner and configuration \
                         come from the kit alone; draw values with \
                         `firecraft_testkit::property::draw`, configure with `property::config`"
                    ),
                ));
            }
            TokenTree::Ident(ident)
                if !kit
                    && unraw(ident) == "test_runner"
                    && is_punct(next, ':')
                    && is_punct(tokens.get(at.saturating_add(2)), ':')
                    && names_config(tokens.get(at.saturating_add(3))) =>
            {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    format!(
                        "proptest's `test_runner::Config` outside {KIT_FILE}: the configuration \
                         of a property test comes from `firecraft_testkit::property::config` alone"
                    ),
                ));
            }
            TokenTree::Ident(ident)
                if !kit
                    && names_proptest
                    && unraw(ident) == "Config"
                    && matches!(next, Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace) =>
            {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    format!(
                        "a `Config {{ … }}` literal in a file that uses proptest, outside \
                         {KIT_FILE}: the configuration of a property test comes from \
                         `firecraft_testkit::property::config` alone"
                    ),
                ));
            }
            _ => {}
        }
    }
}

/// Whether a path segment after `test_runner::` is `Config`, or a brace group that imports it.
fn names_config(token: Option<&TokenTree>) -> bool {
    match token {
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace => group
            .stream()
            .into_iter()
            .any(|inner| is_ident(Some(&inner), "Config")),
        other => is_ident(other, "Config"),
    }
}

/// Whether the body of a `proptest!` starts with `#![proptest_config(<the kit's config call>)]`.
fn starts_with_kit_config(body: &[TokenTree], imports_config: bool) -> bool {
    let [
        TokenTree::Punct(hash),
        TokenTree::Punct(bang),
        TokenTree::Group(attribute),
        ..,
    ] = body
    else {
        return false;
    };
    if hash.as_char() != '#' || bang.as_char() != '!' || attribute.delimiter() != Delimiter::Bracket
    {
        return false;
    }
    let inner: Vec<TokenTree> = attribute.stream().into_iter().collect();
    let [TokenTree::Ident(name), TokenTree::Group(arguments)] = inner.as_slice() else {
        return false;
    };
    if unraw(name) != "proptest_config" || arguments.delimiter() != Delimiter::Parenthesis {
        return false;
    }
    let call: Vec<TokenTree> = arguments.stream().into_iter().collect();
    is_kit_config_call(&call, imports_config)
}

/// Whether any identifier in `tokens`, at any depth, is `proptest`.
fn names_proptest(tokens: &[TokenTree]) -> bool {
    tokens.iter().any(|token| match token {
        TokenTree::Ident(ident) => unraw(ident) == "proptest",
        TokenTree::Group(group) => names_proptest(&group.stream().into_iter().collect::<Vec<_>>()),
        _ => false,
    })
}

/// The findings in one source file.
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    let tokens: Vec<TokenTree> = match TokenStream::from_str(text) {
        Ok(tokens) => tokens.into_iter().collect(),
        Err(error) => {
            return vec![finding(
                path,
                1,
                ID,
                format!("cannot read this file as Rust tokens, so it cannot be checked: {error}"),
            )];
        }
    };
    let mut out = Vec::new();
    scan(
        &tokens,
        path,
        names_proptest(&tokens),
        imports_kit_config(&tokens),
        &mut out,
    );
    out
}

/// The tracked failure files among `files`.
pub fn regression_files(files: &[String]) -> Vec<Finding> {
    files
        .iter()
        .filter(|path| {
            path.split('/')
                .any(|part| part == REGRESSIONS || part.ends_with(".proptest-regressions"))
        })
        .map(|path| {
            finding(
                path,
                1,
                ID,
                "a proptest failure file is tracked: property tests store no failure files \
                 (the kit's `config` turns them off); pin a failure with a named unit test \
                 instead (QA-043)",
            )
        })
        .collect()
}

pub fn run() -> Result<Vec<Finding>, String> {
    let files = repo::files()?;
    let mut out = regression_files(&files);
    for path in &files {
        if path.ends_with(".rs") {
            out.extend(check_file(path, &repo::read(path)?));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{KIT_FILE, check_file, regression_files, run};
    use firecraft_testkit::covers;

    fn lines(path: &str, text: &str) -> Vec<usize> {
        let mut lines: Vec<usize> = check_file(path, text)
            .iter()
            .map(|found| found.line)
            .collect();
        lines.sort_unstable();
        lines
    }

    const FILE: &str = "crates/engine/src/properties.rs";

    #[test]
    fn a_block_configured_by_the_kit_passes() {
        covers!("QA-074");
        let source = "\
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};
proptest! {
    #![proptest_config(config(64))]
    #[test]
    fn p(x in hostile_text(4)) { let _ = x; }
}
mod inner {
    proptest! {
        #![proptest_config(firecraft_testkit::property::config(8))]
        #[test]
        fn q(x in 0_u8..4) { let _ = x; }
    }
    proptest! {
        #![proptest_config(property::config(1_000))]
        #[test]
        fn r(x in 0_u8..4) { let _ = x; }
    }
}
/// proptest! { fn s() {} } in a comment
const NOTE: &str = \"proptest! { }\";
";
        assert_eq!(check_file(FILE, source), Vec::new());
    }

    #[test]
    fn a_block_without_the_kits_configuration_is_refused() {
        covers!("QA-074");
        let source = "\
use firecraft_testkit::property::proptest::prelude::*;
proptest! {
    #[test]
    fn p(x in 0_u8..4) { let _ = x; }
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(10))]
    #[test]
    fn q(x in 0_u8..4) { let _ = x; }
}
proptest! {
    #![proptest_config(config(10))]
    #[test]
    fn r(x in 0_u8..4) { let _ = x; }
}
proptest! {
    #![proptest_config(property::config(10).clone())]
    #[test]
    fn s(x in 0_u8..4) { let _ = x; }
}
fn t() { proptest!(|(x in 0_u8..4)| { let _ = x; }); }
macro_rules! m { ($c:expr) => { proptest! { #![proptest_config($c)] fn u() {} } } }
fn v() { proptest::proptest!(firecraft_testkit::property::config(1), |(x in 0_u8..4)| {}); }
";
        // The block at line 6, and `ProptestConfig` itself at line 7. Line 11: `config` is not
        // the kit's, since nothing imports it.
        assert_eq!(lines(FILE, source), [2, 6, 7, 11, 16, 21, 22, 23]);
        // Imported as another name, `config` is not the kit's either.
        let renamed = "\
use firecraft_testkit::property::{config as kit};
use my_own::config;
proptest! { #![proptest_config(config(1))] fn p() {} }
";
        assert_eq!(lines(FILE, renamed), [3]);
    }

    #[test]
    fn runners_and_configurations_are_built_in_the_kit_only() {
        covers!("QA-074");
        let source = "\
use firecraft_testkit::property::proptest::test_runner::{Config, TestRunner};
fn a() {
    let mut runner = TestRunner::new(firecraft_testkit::property::config(1));
    let _ = r#TestRunner::default();
    let config = Config { cases: 1, ..Config::default() };
    let other = proptest::test_runner::Config::default();
    let p = ProptestConfig { cases: 1, ..ProptestConfig::default() };
}
";
        assert_eq!(lines(FILE, source), [1, 1, 3, 4, 5, 6, 7, 7]);
        // The kit itself builds both.
        assert_eq!(check_file(KIT_FILE, source), Vec::new());
        // A `Config` literal in a file that has nothing to do with proptest is someone else's.
        assert_eq!(
            check_file(
                "crates/ui/src/x.rs",
                "fn a() { let c = Config { width: 1 }; }"
            ),
            Vec::new()
        );
    }

    #[test]
    fn failure_files_are_never_tracked() {
        covers!("QA-074");
        let files: Vec<String> = [
            "crates/engine/proptest-regressions/properties.txt",
            "crates/model/src/properties.proptest-regressions",
            "crates/model/src/properties.rs",
            "docs/proptest.md",
        ]
        .iter()
        .map(|path| (*path).to_owned())
        .collect();
        let found: Vec<String> = regression_files(&files)
            .iter()
            .map(|found| found.file.clone())
            .collect();
        assert_eq!(
            found,
            [
                "crates/engine/proptest-regressions/properties.txt",
                "crates/model/src/properties.proptest-regressions",
            ]
        );
    }

    #[test]
    fn the_repository_configures_every_property_test_through_the_kit() {
        covers!("QA-074");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
