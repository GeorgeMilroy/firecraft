//! QA-074: property tests take their configuration from the test kit alone, so that the same
//! commit runs the same cases and no run writes failure files into the source tree.
//!
//! proptest's own defaults are the opposite: a seed from the operating system, and failure files
//! (`proptest-regressions/`) written next to the sources. `firecraft_testkit::property::config`
//! fixes both. Every tracked `.rs` file is read as Rust tokens, so comments, doc comments and
//! string literals never count, and nested items, macro bodies and test modules do:
//!
//! - **Every `proptest!` block starts with `#![proptest_config(config(…))]`**, where `config` is
//!   the kit's and is called with nothing after the call. The kit's is written in one of three
//!   ways: `firecraft_testkit::property::config`; `property::config` in a file that imports
//!   `property` from `firecraft_testkit` (`use firecraft_testkit::property;`, or `self` or
//!   `property` in braces after `firecraft_testkit::`) and binds the name `property` to nothing
//!   else; or a bare `config` in a file that imports it from `firecraft_testkit::property` and
//!   binds the name `config` to nothing else. A name is bound to something else by another
//!   `use`, by an item of that name (`mod`, `fn`, `struct`, `enum`, `union`, `trait`, `type`,
//!   `const`, `static`, `macro_rules!`), by `extern crate … as` it, or by `let`. The closure
//!   forms of `proptest!` (`proptest!(|(x in …)| …)`) take proptest's default configuration and
//!   are refused with the rest.
//! - **proptest's macros are called by their names**: a `use` that renames an item of a path
//!   through `proptest` or `test_runner` (`use …::proptest as check;`) is refused, and so are a
//!   macro called through a macro variable (`$m!(…)`, which could be `proptest!`) and `proptest`
//!   passed bare as a macro argument (`call!(proptest)`).
//! - **No configuration or runner is built or used anywhere else**: outside [`KIT_FILE`], the
//!   identifiers `TestRunner` and `ProptestConfig`, the path `test_runner::Config`, the methods
//!   and trait that only a runner serves (`new_tree`, `run_one`, `ValueTree`), and, in a file that
//!   names `proptest`, a `Config { … }` literal, a value whose type is left to inference
//!   (`Default::default()`, `<_>::default()`, any `<…>::default()`) and a `.run(…)` call given a
//!   closure are refused. A runner obtained without naming its type, from a function that returns
//!   one, is useful only through those methods, so refusing them refuses it. A plain test that
//!   draws values from a generator uses the kit's `property::draw`, which runs on the same
//!   configuration.
//! - **No failure file is tracked**: no `proptest-regressions` folder and no
//!   `*.proptest-regressions` file. The check reads tracked files and untracked ones that Git
//!   does not ignore, and `cargo xtask ci` runs it again after the tests (its `failure files`
//!   row), so that a failure file a test run wrote is reported by the same run.
//!
//! What a token scan cannot see: code that a build script or a procedural macro writes, and
//! proptest's `PROPTEST_*` environment variables, which a developer sets on purpose for a deeper
//! local run (`cargo xtask` clears them for the programs it starts).

use std::collections::BTreeSet;
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::{Finding, finding};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "QA-074";

/// The one file that may build a configuration or a runner: the kit's property module.
pub const KIT_FILE: &str = "crates/testkit/src/property.rs";

/// The test kit's crate, as Rust code names it.
const KIT_CRATE: &str = "firecraft_testkit";

/// The name of proptest's failure files and of the folder it keeps them in.
const REGRESSIONS: &str = "proptest-regressions";

/// The methods and the trait that only a runner serves: code that calls them holds a runner.
const RUNNER_ONLY: &[&str] = &["new_tree", "run_one", "ValueTree"];

/// The keywords that bind the identifier after them to a new item or variable.
const BINDERS: &[&str] = &[
    "mod", "fn", "struct", "enum", "union", "trait", "type", "const", "static", "let", "mut",
];

fn is_punct(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == c)
}

fn is_ident(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if unraw(ident) == name)
}

fn line_of(token: &TokenTree) -> usize {
    token.span().start().line
}

fn tokens_of(group: &proc_macro2::Group) -> Vec<TokenTree> {
    group.stream().into_iter().collect()
}

/// One name that a `use` declaration binds.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Imported {
    /// The full path it names, `self` resolved.
    path: Vec<String>,
    /// The name it binds: the one after `as`, else the last segment of the path.
    bound: String,
    /// The line of `as` when it is renamed to a name (`as _` binds no name and renames nothing).
    renamed: Option<usize>,
}

/// The names a `use` tree binds (the tokens after `use`, up to `;`), under `prefix`.
fn use_tree(tokens: &[TokenTree], prefix: &[String], out: &mut Vec<Imported>) {
    for part in tokens.split(|token| is_punct(Some(token), ',')) {
        use_item(part, prefix, out);
    }
}

/// One item of a `use` tree: a path, then `as`, `*` or braces.
fn use_item(tokens: &[TokenTree], prefix: &[String], out: &mut Vec<Imported>) {
    let mut path = prefix.to_vec();
    let mut renamed = None;
    let mut alias = None;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(ident) if unraw(ident) == "as" => {
                if let Some(TokenTree::Ident(name)) = tokens.get(at.saturating_add(1)) {
                    let name = unraw(name);
                    if name != "_" {
                        renamed = Some(line_of(token));
                    }
                    alias = Some(name);
                }
                break;
            }
            TokenTree::Ident(ident) => path.push(unraw(ident)),
            // A glob binds no name this check relies on: an explicit `use` shadows it.
            TokenTree::Punct(punct) if punct.as_char() == '*' => return,
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                use_tree(&tokens_of(group), &path, out);
                return;
            }
            _ => {}
        }
    }
    if path.last().map(String::as_str) == Some("self") {
        path.pop();
    }
    let Some(last) = path.last().cloned() else {
        return;
    };
    out.push(Imported {
        bound: alias.unwrap_or(last),
        path,
        renamed,
    });
}

/// Every name that the `use` declarations of `tokens`, at any depth, bind.
fn imports(tokens: &[TokenTree], out: &mut Vec<Imported>) {
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => imports(&tokens_of(group), out),
            TokenTree::Ident(ident) if unraw(ident) == "use" => {
                let tree: Vec<TokenTree> = tokens
                    .get(at.saturating_add(1)..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|token| !is_punct(Some(token), ';'))
                    .cloned()
                    .collect();
                use_tree(&tree, &[], out);
            }
            _ => {}
        }
    }
}

/// Every name that `tokens`, at any depth, bind otherwise than by `use`: items, `macro_rules!`
/// macros, `extern crate … as` and `let`.
fn local_names(tokens: &[TokenTree], out: &mut BTreeSet<String>) {
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at.saturating_add(1));
        match token {
            TokenTree::Group(group) => local_names(&tokens_of(group), out),
            TokenTree::Ident(ident) => {
                let word = unraw(ident);
                let named = if BINDERS.contains(&word.as_str()) {
                    next
                } else if word == "macro_rules" && is_punct(next, '!') {
                    tokens.get(at.saturating_add(2))
                } else if word == "as"
                    && at >= 2
                    && is_ident(tokens.get(at.saturating_sub(2)), "crate")
                {
                    next
                } else {
                    None
                };
                if let Some(TokenTree::Ident(name)) = named {
                    out.insert(unraw(name));
                }
            }
            _ => {}
        }
    }
}

/// Which of the short forms of the kit's `config` name the kit's in a file.
#[derive(Clone, Copy, Debug, Default)]
struct KitNames {
    /// `config` is bound to `firecraft_testkit::property::config` and to nothing else.
    config: bool,
    /// `property` is bound to `firecraft_testkit::property` and to nothing else.
    property: bool,
}

impl KitNames {
    fn of(tokens: &[TokenTree]) -> Self {
        let mut imported = Vec::new();
        imports(tokens, &mut imported);
        let mut locals = BTreeSet::new();
        local_names(tokens, &mut locals);
        let only = |name: &str, path: &[&str]| {
            let binding: Vec<&Imported> = imported
                .iter()
                .filter(|import| import.bound == name)
                .collect();
            !locals.contains(name)
                && !binding.is_empty()
                && binding.iter().all(|import| import.path == path)
        };
        Self {
            config: only("config", &[KIT_CRATE, "property", "config"]),
            property: only("property", &[KIT_CRATE, "property"]),
        }
    }
}

/// Whether `tokens` are a call of the kit's `config` and nothing more: `config(…)`,
/// `property::config(…)` or `firecraft_testkit::property::config(…)`, the short forms only when
/// the file binds their first name to the kit's.
fn is_kit_config_call(tokens: &[TokenTree], kit: KitNames) -> bool {
    let path = match tokens {
        [path @ .., TokenTree::Group(call)] if call.delimiter() == Delimiter::Parenthesis => path,
        _ => return false,
    };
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
        [config] => config == "config" && kit.config,
        [property, config] => property == "property" && config == "config" && kit.property,
        [krate, property, config] => {
            krate == KIT_CRATE && property == "property" && config == "config"
        }
        _ => false,
    }
}

/// What the scan knows about the whole file.
#[derive(Clone, Copy, Debug)]
struct File<'a> {
    path: &'a str,
    names_proptest: bool,
    kit: KitNames,
}

impl File<'_> {
    fn is_kit(&self) -> bool {
        self.path == KIT_FILE
    }
}

/// Whether `tokens` holds, at any depth, `proptest` other than as a macro name (`proptest!`) or a
/// path segment (`proptest::…`, `…::proptest`).
fn bare_proptest(tokens: &[TokenTree]) -> Option<usize> {
    tokens
        .iter()
        .enumerate()
        .find_map(|(at, token)| match token {
            TokenTree::Group(group) => bare_proptest(&tokens_of(group)),
            TokenTree::Ident(ident) if unraw(ident) == "proptest" => {
                let next = tokens.get(at.saturating_add(1));
                let before = at.checked_sub(1).and_then(|index| tokens.get(index));
                let named = is_punct(next, '!') || is_punct(next, ':') || is_punct(before, ':');
                (!named).then(|| line_of(token))
            }
            _ => None,
        })
}

/// The findings in `tokens` and every group inside them.
fn scan(tokens: &[TokenTree], file: File<'_>, out: &mut Vec<Finding>) {
    let path = file.path;
    let kit = file.is_kit();
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at.saturating_add(1));
        let before = at.checked_sub(1).and_then(|index| tokens.get(index));
        match token {
            TokenTree::Group(group) => scan(&tokens_of(group), file, out),
            TokenTree::Ident(ident) if unraw(ident) == "proptest" && is_punct(next, '!') => {
                if let Some(TokenTree::Group(body)) = tokens.get(at.saturating_add(2))
                    && !starts_with_kit_config(&tokens_of(body), file.kit)
                {
                    out.push(finding(
                        path,
                        line_of(token),
                        ID,
                        "a `proptest!` block that does not start with \
                         `#![proptest_config(config(…))]` naming the kit's \
                         `firecraft_testkit::property::config` runs on proptest's defaults: a \
                         random seed and failure files written into the source tree",
                    ));
                }
            }
            // Another macro's arguments: `proptest` among them could be called as `$m!`.
            TokenTree::Ident(ident)
                if is_punct(next, '!') && !matches!(unraw(ident).as_str(), "macro_rules") =>
            {
                if let Some(TokenTree::Group(arguments)) = tokens.get(at.saturating_add(2))
                    && let Some(line) = bare_proptest(&tokens_of(arguments))
                {
                    out.push(finding(
                        path,
                        line,
                        ID,
                        format!(
                            "`proptest` passed to `{ident}!` as an argument: a macro could call \
                             `proptest!` through it, unseen by this check; write `proptest!` \
                             where it is called"
                        ),
                    ));
                }
            }
            TokenTree::Punct(dollar)
                if dollar.as_char() == '$'
                    && matches!(next, Some(TokenTree::Ident(name)) if unraw(name) != "crate")
                    && is_punct(tokens.get(at.saturating_add(2)), '!')
                    && matches!(tokens.get(at.saturating_add(3)), Some(TokenTree::Group(_))) =>
            {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    "a macro called through a macro variable (`$m!`) could be `proptest!` with \
                     proptest's defaults, which this check cannot see; call the macro by its name",
                ));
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
            TokenTree::Ident(ident) if !kit && RUNNER_ONLY.contains(&unraw(ident).as_str()) => {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    format!(
                        "`{ident}` outside {KIT_FILE} serves only a proptest runner, which the kit \
                         alone builds; draw values with `firecraft_testkit::property::draw`"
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
                    && file.names_proptest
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
            // `Default::default()`, `<_>::default()`, `<T as Default>::default()`.
            TokenTree::Ident(ident)
                if !kit
                    && file.names_proptest
                    && unraw(ident) == "default"
                    && at >= 3
                    && is_punct(before, ':')
                    && is_punct(tokens.get(at.saturating_sub(2)), ':')
                    && (is_ident(tokens.get(at.saturating_sub(3)), "Default")
                        || closes_qualified_self(tokens, at.saturating_sub(3))) =>
            {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    format!(
                        "a value whose type is left to inference, in a file that uses proptest, \
                         outside {KIT_FILE}: it could be a proptest runner on proptest's \
                         defaults; name the type"
                    ),
                ));
            }
            TokenTree::Ident(ident)
                if !kit
                    && file.names_proptest
                    && unraw(ident) == "run"
                    && is_punct(before, '.')
                    && matches!(next, Some(TokenTree::Group(arguments))
                        if arguments.delimiter() == Delimiter::Parenthesis
                            && tokens_of(arguments).iter().any(|token| is_punct(Some(token), '|'))) =>
            {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    format!(
                        "`.run(…)` with a closure, in a file that uses proptest, outside \
                         {KIT_FILE}: that is how a proptest runner runs a test, and a runner comes \
                         from the kit alone; write a `proptest!` block"
                    ),
                ));
            }
            _ => {}
        }
    }
}

/// Whether `tokens[close]` is the `>` of a qualified self type that starts a path (`<_>::…`,
/// `<T as Tr>::…`), not of a turbofish (`Vec::<u8>::…`).
fn closes_qualified_self(tokens: &[TokenTree], close: usize) -> bool {
    if !is_punct(tokens.get(close), '>') {
        return false;
    }
    let mut depth = 0_usize;
    for open in (0..close).rev() {
        match tokens.get(open) {
            Some(TokenTree::Punct(punct)) if punct.as_char() == '>' => {
                depth = depth.saturating_add(1);
            }
            Some(TokenTree::Punct(punct)) if punct.as_char() == '<' => {
                if depth == 0 {
                    let before = open.checked_sub(1).and_then(|index| tokens.get(index));
                    return !is_punct(before, ':') && !matches!(before, Some(TokenTree::Ident(_)));
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    false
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
fn starts_with_kit_config(body: &[TokenTree], kit: KitNames) -> bool {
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
    let inner = tokens_of(attribute);
    let [TokenTree::Ident(name), TokenTree::Group(arguments)] = inner.as_slice() else {
        return false;
    };
    if unraw(name) != "proptest_config" || arguments.delimiter() != Delimiter::Parenthesis {
        return false;
    }
    is_kit_config_call(&tokens_of(arguments), kit)
}

/// Whether any identifier in `tokens`, at any depth, is `proptest`.
fn names_proptest(tokens: &[TokenTree]) -> bool {
    tokens.iter().any(|token| match token {
        TokenTree::Ident(ident) => unraw(ident) == "proptest",
        TokenTree::Group(group) => names_proptest(&tokens_of(group)),
        _ => false,
    })
}

/// The `use` declarations that rename an item of a path through `proptest` or `test_runner`.
fn renamed_imports(tokens: &[TokenTree], path: &str, out: &mut Vec<Finding>) {
    let mut imported = Vec::new();
    imports(tokens, &mut imported);
    for import in imported {
        let Some(line) = import.renamed else {
            continue;
        };
        if import
            .path
            .iter()
            .any(|segment| segment == "proptest" || segment == "test_runner")
        {
            out.push(finding(
                path,
                line,
                ID,
                format!(
                    "`{}` is renamed on import to `{}`: under another name, proptest's macros and \
                     runner are not seen by this check; use them by their names",
                    import.path.join("::"),
                    import.bound
                ),
            ));
        }
    }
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
    let file = File {
        path,
        names_proptest: names_proptest(&tokens),
        kit: KitNames::of(&tokens),
    };
    scan(&tokens, file, &mut out);
    if path != KIT_FILE {
        renamed_imports(&tokens, path, &mut out);
    }
    out
}

/// The failure files among `files`.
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
                "a proptest failure file is in the source tree: property tests store no failure \
                 files (the kit's `config` turns them off); pin a failure with a named unit test \
                 instead (QA-043)",
            )
        })
        .collect()
}

/// The failure files in the working tree, tracked or not (unless Git ignores them): what the
/// `failure files` row of `cargo xtask ci` checks after the tests.
pub fn run_failure_files() -> Result<Vec<Finding>, String> {
    Ok(regression_files(&repo::files()?))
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
use firecraft_testkit::property::{self, config, hostile_text};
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

    /// Four ways past the rule that compiled and ran on proptest's defaults: the macro under
    /// another name, a local `property` module, a runner whose type is never named, and
    /// `proptest!` called through a macro variable.
    #[test]
    fn proptest_under_another_name_or_a_look_alike_configuration_is_refused() {
        covers!("QA-074");
        let renamed = "\
use firecraft_testkit::property::proptest::proptest as zz_check;
use firecraft_testkit::property::proptest::test_runner::{RngAlgorithm as Rng, Config as C};
use firecraft_testkit::property::proptest::{self as pt};
zz_check! { #[test] fn p(x in 0_u8..4) { let _ = x; } }
use firecraft_testkit::property::proptest::prelude::Strategy as _;
";
        assert_eq!(lines(FILE, renamed), [1, 2, 2, 2, 3]);
        let local = "\
use firecraft_testkit::property;
mod property { pub fn config(_: u32) -> Config { Config::default() } }
proptest! { #![proptest_config(property::config(1))] #[test] fn p(x in 0_u8..4) {} }
";
        // Line 2 is the `Config` it builds; line 3, the block that calls it.
        assert_eq!(lines(FILE, local), [2, 3]);
        // Imported from elsewhere, or not imported at all, `property` is not the kit's.
        let elsewhere = "\
use my_own::property;
proptest! { #![proptest_config(property::config(1))] #[test] fn p(x in 0_u8..4) {} }
";
        assert_eq!(lines(FILE, elsewhere), [2]);
        let kit_twice = "\
use firecraft_testkit::property;
use firecraft_testkit::{property as _, covers};
proptest! { #![proptest_config(property::config(1))] #[test] fn p(x in 0_u8..4) {} }
";
        assert_eq!(lines(FILE, kit_twice), Vec::<usize>::new());
        // A bare `config` shadowed by a closure or a function of the file is not the kit's.
        let shadowed = "\
use firecraft_testkit::property::config;
fn f() {
    let config = |_: u32| Default::default();
    proptest! { #![proptest_config(config(1))] #[test] fn p(x in 0_u8..4) {} }
}
";
        assert_eq!(lines(FILE, shadowed), [3, 4]);
        let runner = "\
use firecraft_testkit::property::proptest::prelude::*;
fn draw() -> u8 {
    let mut runner = Default::default();
    let other = <_>::default();
    let third = <_ as Default>::default();
    let tree = (0_u8..4).new_tree(&mut runner).unwrap();
    runner.run(&(0_u8..4), |x| Ok(()));
    proptest::strategy::ValueTree::current(&tree)
}
";
        assert_eq!(lines(FILE, runner), [3, 4, 5, 6, 7, 8]);
        let variable = "\
macro_rules! call { ($m:ident) => { $m! { #[test] fn p(x in 0_u8..4) {} } } }
call!(proptest);
";
        assert_eq!(lines(FILE, variable), [1, 2]);
        // The forms the workspace uses pass: `T::default()` of a named type, `.run()` without a
        // closure, a path through `proptest`.
        let fine = "\
use firecraft_testkit::property::proptest;
use firecraft_testkit::property::config;
fn f() { let v = Vec::<u8>::default(); engine.run(&request); let _ = proptest::bool::ANY; }
proptest! { #![proptest_config(config(1))] #[test] fn p(x in 0_u8..4) {} }
";
        assert_eq!(lines(FILE, fine), Vec::<usize>::new());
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
