//! ARC-039: only the interface says it is the interface. The engine runs a command only for a
//! caller that the invoking code names (`engine.by(caller)`), and refuses an interactive-only
//! command to every caller but the interface and the CLI; that refusal is worth only as much as
//! the names are true. So `Caller::Interface` may be written only by the interface crate, by the
//! two apps that hand the engine to it, and by tests (the browser tests' probe page among them):
//! anywhere else, code that is not the interface would be claiming to be it.
//!
//! Every tracked `.rs` file is read as Rust tokens, so comments, doc comments and string
//! literals never count, and macro bodies do. Outside [`ALLOWED`] and outside tests, the check
//! refuses:
//!
//! - the path `Caller::Interface`, however it is qualified (`firecraft_engine::Caller::Interface`);
//! - a `use` of `Caller`'s variants, by a glob (`Caller::*`) or in braces (`Caller::{Interface}`),
//!   which would let the variant be written alone;
//! - `Caller` renamed (`Caller as Who`, in a `use` or a type alias), which would hide the path.
//!
//! Tests are the files under a `tests/` folder, the files that a `#[cfg(test)] mod name;`
//! declaration brings in (and the modules those declare in turn), and the items marked
//! `#[cfg(test)]` or `#[test]` (also `#[tokio::test]`) in any file. A file that is declared without
//! the mark as well ships, so it is none. Declarations inside a module body in braces and files
//! named by `#[path]` are not followed.
//!
//! What a token scan does not see: code that a build script or a procedural macro writes, and a
//! caller chosen at run time from data, such as `match name { "interface" => … }` in a file that
//! is allowed to name it. Those remain for review.

use std::collections::BTreeSet;
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use super::{Finding, finding};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "ARC-039";

/// Where `Caller::Interface` may be written, by path prefix, each with the reason.
pub const ALLOWED: &[(&str, &str)] = &[
    (
        "crates/engine/src/safety.rs",
        "the module that defines the callers",
    ),
    ("crates/ui/", "the interface itself"),
    (
        "apps/firecraft/src/",
        "the desktop app's wiring, which starts what the interface's settings ask for",
    ),
    (
        "apps/firecraft-web/src/",
        "the web app's wiring, which hands the engine to the interface",
    ),
    (
        "apps/firecraft-web/examples/browser_probe.rs",
        "the page the browser tests drive: test code built as an example, which runs commands \
         as the interface does and is in no release build",
    ),
];

/// Whether `path` may name the interface as a caller.
fn allowed(path: &str) -> bool {
    ALLOWED.iter().any(|(prefix, _)| path.starts_with(prefix))
}

/// Whether `path` is a test file by where it is: an integration test or its support code.
fn in_tests_folder(path: &str) -> bool {
    path.starts_with("tests/") || path.contains("/tests/")
}

pub(super) fn tokens(text: &str) -> Option<Vec<TokenTree>> {
    TokenStream::from_str(text)
        .ok()
        .map(|stream| stream.into_iter().collect())
}

pub(super) fn ident_is(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if unraw(ident) == name)
}

pub(super) fn punct_is(token: Option<&TokenTree>, ch: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == ch)
}

/// Whether the attribute group `#[…]` marks its item as test code: `cfg(test)`, `test`, or a
/// path that ends in `test` (`tokio::test`).
fn is_test_attribute(group: &proc_macro2::Group) -> bool {
    let inner: Vec<TokenTree> = group.stream().into_iter().collect();
    if ident_is(inner.first(), "cfg")
        && let Some(TokenTree::Group(condition)) = inner.get(1)
    {
        let condition: Vec<TokenTree> = condition.stream().into_iter().collect();
        return condition.len() == 1 && ident_is(condition.first(), "test");
    }
    ident_is(inner.last(), "test")
        && inner
            .iter()
            .all(|token| !matches!(token, TokenTree::Group(_)))
}

/// The words an item or a `let` begins with, after its visibility. A comma does not end one: it
/// may stand between type parameters.
const BEGINS_ITEM: &[&str] = &[
    "async", "const", "enum", "extern", "fn", "impl", "let", "mod", "static", "struct", "trait",
    "type", "unsafe", "use",
];

/// Whether an item or a `let` starts at `start`, and not a match arm, a field, a variant, an
/// argument or an expression.
fn begins_item(tokens: &[TokenTree], start: usize) -> bool {
    let mut index = start;
    if ident_is(tokens.get(index), "pub") {
        index = index.saturating_add(1);
        if matches!(tokens.get(index), Some(TokenTree::Group(group))
            if group.delimiter() == Delimiter::Parenthesis)
        {
            index = index.saturating_add(1);
        }
    }
    BEGINS_ITEM
        .iter()
        .any(|word| ident_is(tokens.get(index), word))
}

/// The index just past what an attribute before `start` belongs to: its `;` or its first brace
/// group, and for what is no item also its comma. The braces of a match arm's pattern do not end
/// the arm. Where this ends too early, more is read than has to be.
fn item_end(tokens: &[TokenTree], start: usize) -> usize {
    let item = begins_item(tokens, start);
    let mut index = start;
    while let Some(token) = tokens.get(index) {
        index = index.saturating_add(1);
        match token {
            TokenTree::Punct(punct) if punct.as_char() == ';' => return index,
            TokenTree::Punct(punct) if punct.as_char() == ',' && !item => return index,
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                let pattern = punct_is(tokens.get(index), '=')
                    && punct_is(tokens.get(index.saturating_add(1)), '>');
                if item || !pattern {
                    return index;
                }
            }
            _ => {}
        }
    }
    index
}

/// The tokens of `tokens` that are not test items: every item marked by a test attribute is left
/// out, with its attributes. The result keeps groups whole; [`scan`] skips test items inside them
/// by calling this again.
pub(super) fn without_test_items(tokens: &[TokenTree]) -> Vec<TokenTree> {
    let mut out = Vec::new();
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        if punct_is(Some(token), '#') {
            // A run of outer attributes, and the item they belong to.
            let mut cursor = index;
            let mut test = false;
            while punct_is(tokens.get(cursor), '#') {
                let Some(TokenTree::Group(group)) = tokens.get(cursor.saturating_add(1)) else {
                    break;
                };
                if group.delimiter() != Delimiter::Bracket {
                    break;
                }
                test |= is_test_attribute(group);
                cursor = cursor.saturating_add(2);
            }
            if test {
                index = item_end(tokens, cursor);
                continue;
            }
        }
        out.push(token.clone());
        index = index.saturating_add(1);
    }
    out
}

/// Whether the brace group of a `use` names a variant of `Caller`'s: `Interface`, or a glob.
fn names_interface_or_glob(group: &proc_macro2::Group) -> bool {
    group.stream().into_iter().any(|token| match &token {
        TokenTree::Ident(ident) => unraw(ident) == "Interface",
        TokenTree::Punct(punct) => punct.as_char() == '*',
        TokenTree::Group(inner) => names_interface_or_glob(inner),
        TokenTree::Literal(_) => false,
    })
}

/// The findings of one token sequence, test items left out, groups read recursively.
fn scan(path: &str, tokens: &[TokenTree], out: &mut Vec<Finding>) {
    let tokens = without_test_items(tokens);
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                scan(path, &inner, out);
            }
            TokenTree::Ident(ident) if unraw(ident) == "Caller" => {
                let line = ident.span().start().line;
                let next = |offset: usize| tokens.get(index.saturating_add(offset));
                if ident_is(next(1), "as") {
                    out.push(finding(
                        path,
                        line,
                        ID,
                        "`Caller` is renamed, which hides who a call names as its caller; \
                         write `Caller` by its name",
                    ));
                    continue;
                }
                if !(punct_is(next(1), ':') && punct_is(next(2), ':')) {
                    continue;
                }
                let names = match next(3) {
                    Some(TokenTree::Ident(variant)) => unraw(variant) == "Interface",
                    Some(TokenTree::Punct(punct)) => punct.as_char() == '*',
                    Some(TokenTree::Group(group)) => {
                        group.delimiter() == Delimiter::Brace && names_interface_or_glob(group)
                    }
                    _ => false,
                };
                if names {
                    out.push(finding(
                        path,
                        line,
                        ID,
                        "only the interface calls the engine as `Caller::Interface`; name the \
                         caller this code is (`Caller::Cli`, …), or add a reviewed entry to \
                         ALLOWED in xtask/src/rules/callers.rs",
                    ));
                }
            }
            _ => {}
        }
    }
}

/// The findings of one file. `test` says the whole file is test code.
pub fn check_file(path: &str, text: &str, test: bool) -> Vec<Finding> {
    if test || allowed(path) || in_tests_folder(path) {
        return Vec::new();
    }
    let Some(tokens) = tokens(text) else {
        // A file that does not tokenize does not compile either; the compiler reports it.
        return Vec::new();
    };
    let mut out = Vec::new();
    scan(path, &tokens, &mut out);
    out
}

/// The modules that `text` declares as `mod name;`, each with whether it is marked
/// `#[cfg(test)]`. Only the top level of the file is read: a module body in braces declares
/// its children relative to itself, which this check does not follow.
fn declared_modules(text: &str) -> Vec<(String, bool)> {
    let Some(tokens) = tokens(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut test = false;
    let mut index = 0;
    while let Some(token) = tokens.get(index) {
        match token {
            TokenTree::Punct(punct) if punct.as_char() == '#' => {
                if let Some(TokenTree::Group(group)) = tokens.get(index.saturating_add(1)) {
                    test |= is_test_attribute(group);
                    index = index.saturating_add(2);
                    continue;
                }
            }
            TokenTree::Ident(ident) if unraw(ident) == "pub" => {
                // `pub` and `pub(crate)` keep the attributes before them.
                index = index.saturating_add(1);
                if let Some(TokenTree::Group(group)) = tokens.get(index)
                    && group.delimiter() == Delimiter::Parenthesis
                {
                    index = index.saturating_add(1);
                }
                continue;
            }
            TokenTree::Ident(ident) if unraw(ident) == "mod" => {
                if let (Some(TokenTree::Ident(name)), true) = (
                    tokens.get(index.saturating_add(1)),
                    punct_is(tokens.get(index.saturating_add(2)), ';'),
                ) {
                    out.push((unraw(name), test));
                }
            }
            _ => {}
        }
        test = false;
        index = index.saturating_add(1);
    }
    out
}

/// The files a module `name` declared in `path` may be in.
fn module_files(path: &str, name: &str) -> [String; 2] {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let base = match file {
        "lib.rs" | "main.rs" | "mod.rs" => dir.to_owned(),
        _ => format!("{dir}/{}", file.trim_end_matches(".rs")),
    };
    [format!("{base}/{name}.rs"), format!("{base}/{name}/mod.rs")]
}

/// The files that are test code because a `#[cfg(test)] mod name;` brings them in, or a module
/// of such a file declares them. A file that is declared elsewhere without the mark is not one.
pub fn test_files(sources: &[(String, String)]) -> BTreeSet<String> {
    let known: BTreeSet<&str> = sources.iter().map(|(path, _)| path.as_str()).collect();
    let mut declared: Vec<(&str, String, bool)> = Vec::new();
    for (path, text) in sources {
        for (name, marked) in declared_modules(text) {
            for file in module_files(path, &name) {
                if known.contains(file.as_str()) {
                    declared.push((path.as_str(), file, marked));
                }
            }
        }
    }
    let mut tests: BTreeSet<String> = BTreeSet::new();
    loop {
        // What ships as far as is known: a declaration without the mark, in a file that is not
        // known to be test code.
        let ships: BTreeSet<&str> = declared
            .iter()
            .filter(|(by, _, marked)| !marked && !tests.contains(*by))
            .map(|(_, file, _)| file.as_str())
            .collect();
        let found: BTreeSet<String> = declared
            .iter()
            .filter(|(_, file, _)| !ships.contains(file.as_str()))
            .map(|(_, file, _)| file.clone())
            .collect();
        if found == tests {
            return tests;
        }
        tests = found;
    }
}

pub fn run() -> Result<Vec<Finding>, String> {
    let mut sources = Vec::new();
    for path in repo::files()? {
        if path.ends_with(".rs") {
            let text = repo::read(&path)?;
            sources.push((path, text));
        }
    }
    let tests = test_files(&sources);
    let mut out = Vec::new();
    for (path, text) in &sources {
        out.extend(check_file(path, text, tests.contains(path)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{check_file, run, test_files};
    use firecraft_testkit::covers;

    fn lines(path: &str, text: &str) -> Vec<usize> {
        check_file(path, text, false)
            .iter()
            .map(|found| found.line)
            .collect()
    }

    #[test]
    fn naming_the_interface_outside_it_is_refused_in_every_form() {
        covers!("ARC-039");
        let text = "\
use firecraft_engine::Caller;
fn a(engine: &Engine) {
    engine.by(Caller::Interface).invoke(\"app.info\", &json!({}));
    engine.by(firecraft_engine::Caller::Interface);
}
use firecraft_engine::Caller::*;
use firecraft_engine::Caller::{Cli, Interface};
use firecraft_engine::Caller as Who;
type Who = Caller as Other;
macro_rules! m { () => { Caller::Interface } }
";
        assert_eq!(
            lines("crates/engine/src/commands/x.rs", text),
            [3, 4, 6, 7, 8, 9, 10]
        );
        let found = check_file("apps/firecraft-cli/src/main.rs", text, false);
        assert_eq!(
            found.first().map(ToString::to_string).as_deref(),
            Some(
                "apps/firecraft-cli/src/main.rs:3: only the interface calls the engine as \
                 `Caller::Interface`; name the caller this code is (`Caller::Cli`, …), or add \
                 a reviewed entry to ALLOWED in xtask/src/rules/callers.rs [ARC-039]"
            )
        );
    }

    #[test]
    fn other_callers_comments_and_text_pass() {
        covers!("ARC-039");
        let text = "\
// Caller::Interface is the interface.
/// `Caller::Interface`
fn a(engine: &Engine) {
    engine.by(Caller::Cli).invoke(\"Caller::Interface\", &json!({}));
    let _ = Caller::Script;
    use firecraft_engine::Caller::{Cli, Script};
    let _ = Options::Interface;
}
";
        assert_eq!(lines("crates/engine/src/x.rs", text), Vec::<usize>::new());
    }

    #[test]
    fn the_interface_the_apps_and_tests_may_name_it() {
        covers!("ARC-039");
        let text = "fn a() { let _ = Caller::Interface; }\n";
        for path in [
            "crates/engine/src/safety.rs",
            "crates/ui/src/app.rs",
            "crates/ui/tests/common/home.rs",
            "apps/firecraft/src/main.rs",
            "apps/firecraft-web/src/web.rs",
            "crates/testkit/tests/connections.rs",
        ] {
            assert_eq!(lines(path, text), Vec::<usize>::new(), "{path}");
        }
        assert_eq!(lines("crates/engine/src/tests.rs", text), [1]);
        assert!(check_file("crates/engine/src/tests.rs", text, true).is_empty());
        assert_eq!(lines("apps/firecraft-cli/src/main.rs", text), [1]);
        assert_eq!(lines("crates/testkit/src/lib.rs", text), [1]);
        let marked = "\
#[cfg(test)]
mod tests { fn a() { let _ = Caller::Interface; } }
#[test]
#[ignore]
fn b() { let _ = Caller::Interface; }
#[tokio::test]
async fn c() { let _ = Caller::Interface; }
#[cfg(not(test))]
fn d() { let _ = Caller::Interface; }
";
        assert_eq!(lines("crates/engine/src/x.rs", marked), [9]);
    }

    #[test]
    fn a_test_mark_on_an_arm_or_a_field_covers_nothing_after_it() {
        covers!("ARC-039");
        let text = "\
fn a(x: X) {
    match x {
        #[cfg(test)]
        X::A => Caller::Interface,
        X::B => Caller::Interface,
        #[cfg(test)]
        X::C { y } => run(y, Caller::Interface),
        X::D => Caller::Interface,
    }
}
fn b() -> S {
    S {
        #[cfg(test)]
        c: Caller::Interface,
        d: Caller::Interface,
    }
}
#[cfg(test)]
pub(crate) fn e<A, B>() { let _ = Caller::Interface; }
";
        assert_eq!(lines("crates/engine/src/x.rs", text), [5, 8, 15]);
    }

    #[test]
    fn a_file_that_is_also_declared_without_the_mark_is_no_test_file() {
        covers!("ARC-039");
        let root =
            "#[cfg(test)]\nmod rig;\n#[cfg(not(test))]\nmod rig;\n#[cfg(test)]\nmod tests;\n";
        let sources: Vec<(String, String)> = [
            ("crates/engine/src/lib.rs", root),
            ("crates/engine/src/rig.rs", "mod part;\n"),
            ("crates/engine/src/rig/part.rs", ""),
            ("crates/engine/src/tests.rs", ""),
        ]
        .into_iter()
        .map(|(path, text)| (path.to_owned(), text.to_owned()))
        .collect();
        assert_eq!(
            test_files(&sources).into_iter().collect::<Vec<_>>(),
            ["crates/engine/src/tests.rs"]
        );
    }

    #[test]
    fn a_module_declared_for_tests_is_a_test_file_and_so_are_its_own_modules() {
        covers!("ARC-039");
        let sources = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
                .collect()
        };
        let found = test_files(&sources(&[
            (
                "crates/engine/src/lib.rs",
                "mod engine;\n#[cfg(test)]\nmod tests;\n#[cfg(test)]\npub(crate) mod rig;\n",
            ),
            ("crates/engine/src/engine.rs", ""),
            ("crates/engine/src/tests.rs", "mod more;\n"),
            ("crates/engine/src/tests/more.rs", ""),
            ("crates/engine/src/rig/mod.rs", ""),
            (
                "crates/engine/src/connections.rs",
                "#[cfg(test)]\nmod tests;\nmod view;\n",
            ),
            ("crates/engine/src/connections/tests.rs", ""),
            ("crates/engine/src/connections/view.rs", ""),
        ]));
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            [
                "crates/engine/src/connections/tests.rs",
                "crates/engine/src/rig/mod.rs",
                "crates/engine/src/tests.rs",
                "crates/engine/src/tests/more.rs",
            ]
        );
    }

    #[test]
    fn the_repository_names_the_interface_only_where_it_may() {
        covers!("ARC-039");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
