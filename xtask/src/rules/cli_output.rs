//! ARC-035: what reaches the CLI's standard error is made from typed values.
//!
//! The CLI says there what went wrong, and a script or a terminal log keeps it. An error shows
//! its category, its code and its facts, never a text met at run time (SEC-040, SEC-043). So
//! `output.rs` has one function for each thing that is said there ([`WRITERS`]), and each takes a
//! value of one type. The compiler keeps the rest of the CLI from what is private to that file;
//! that it is private, and that the file has no other way out, is held here:
//!
//! - **The items.** Each item of [`ITEMS`] is declared in `output.rs` exactly as often as listed,
//!   counting those in functions and `impl` blocks, and is private where listed. So no second
//!   item can borrow a name that may do more.
//! - **Who names what.** Each name of [`GUARDED`] stands only in the items listed for it: the
//!   stream, the two values that lead to it, and the function that writes any text.
//! - **What they do.** Each function of [`BODIES`] has exactly the parameters and the body listed,
//!   without type parameters. So a writer hands on what its value gives and nothing else, and
//!   standard output's function does not write to standard error.
//! - **No module inside.** `output.rs` declares no module but its tests: a child module sees what
//!   is private to its parent.
//! - **No other file.** The other files of the CLI's source name none of [`ELSEWHERE`]. A field or
//!   method after a dot, such as `.stderr` of a child process, is another thing and passes.
//! - **Nowhere.** No file of the CLI's source names one of [`NOWHERE`]: `eprintln!` and its kin,
//!   which the workspace's lints deny too, but an `#[expect]` lifts a lint; and `take_hook`, which
//!   brings back the panic hook that prints a panic's message. Nor does one bring in code with
//!   `include!` or `#[path]`, which may name a file that this rule does not read.
//! - **`main` returns an `ExitCode`.** The standard library prints the error of a `main` that
//!   returns a `Result`.
//!
//! The rule goes by names and by layout, so it also refuses honest code: a pattern that takes the
//! `stderr` out of a child's output, a type `Which` or a function `write_to` of another meaning,
//! `fn main() -> std::process::ExitCode`, and a writer whose body is broken into other statements.
//! Such code is written another way, or the lists here are changed in review.
//!
//! Test code is not read: items under `#[cfg(test)]` and `#[test]`, and files such a module
//! brings in. What the rule cannot see: a type or an imported name that is given another meaning
//! under the same name, what the functions that make the JSON put into it, which text `args.rs`
//! puts into its `Usage` (the CLI's property tests hold that one to escaped quotations), what
//! `target` and `write_to` do with the stream beyond naming it, what a dependency or a child
//! process that inherits the stream writes, what the standard library prints of a panic before the
//! CLI has set its own hook, a device opened by its path, and code that a macro writes from pieces.

use std::collections::BTreeMap;

use proc_macro2::{Delimiter, Group, TokenTree};

use super::callers::{ident_is, punct_is, test_files, tokens, without_test_items};
use super::{Finding, finding};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "ARC-035";

/// The CLI's source, and the file in it that writes.
const SOURCE: &str = "apps/firecraft-cli/src/";
const OUTPUT: &str = "apps/firecraft-cli/src/output.rs";

/// The items of `output.rs` that lead to standard error and are private: each with how often it
/// is declared (`target` once for each system).
pub const ITEMS: &[(&str, usize)] = &[
    ("Which", 1),
    ("Target", 1),
    ("TARGETS", 1),
    ("target", 3),
    ("write_to", 1),
    ("write_err_line", 1),
];

/// The names that lead to standard error, each with the items whose declaration may hold it. The
/// writers may name the function that writes any text too. The function `target` needs no entry:
/// it is called with a `Which`.
pub const GUARDED: &[(&str, &[&str])] = &[
    ("stderr", &["target", "write_to"]),
    ("Stderr", &[]),
    (
        "Which",
        &["init", "target", "write_to", "out", "write_err_line"],
    ),
    ("Target", &["TARGETS", "target", "write_to"]),
    ("TARGETS", &["init", "write_to"]),
    ("write_to", &["out", "write_err_line"]),
    ("write_err_line", &[]),
];

/// The functions that may call the one that writes any text.
pub const WRITERS: &[&str] = &[
    "err_error",
    "err_crash",
    "err_unread",
    "err_goes_on",
    "err_usage",
];

/// Functions of `output.rs` with their parameters and their body, without white space. Each is
/// declared once.
pub const BODIES: &[(&str, &str, &str)] = &[
    (
        "init",
        "",
        "let_=TARGETS.set((target(Which::Out),target(Which::Err)));",
    ),
    ("out", "text:&str", "record(write_to(Which::Out,text));"),
    (
        "write_err_line",
        "text:&str",
        "record(write_to(Which::Err,text));",
    ),
    (
        "err_error",
        "error:&Error",
        "write_err_line(&pretty(&error_json(error)));",
    ),
    (
        "err_crash",
        "note:&CrashNote",
        "write_err_line(&pretty(&crash_json(note)));",
    ),
    (
        "err_unread",
        "unread:u64",
        "write_err_line(&pretty(&unread_json(unread)));",
    ),
    (
        "err_goes_on",
        "",
        "write_err_line(&pretty(&goes_on_json()));",
    ),
    (
        "err_usage",
        "usage:&Usage",
        "write_err_line(usage.as_str());",
    ),
];

/// What no other file of the CLI's source names.
pub const ELSEWHERE: &[&str] = &[
    "stderr",
    "Stderr",
    "Which",
    "TARGETS",
    "write_to",
    "write_err_line",
];

/// What no file of the CLI's source names, `output.rs` included: each writes to standard error by
/// itself or, for `take_hook`, has the standard library do it.
pub const NOWHERE: &[&str] = &["eprintln", "eprint", "dbg", "take_hook"];

/// The words that declare an item with a name after them.
const DECLARES: &[&str] = &[
    "fn", "static", "const", "enum", "struct", "union", "trait", "type",
];

/// Whether the item `within` may name `name` inside `output.rs`; true for a name that is free.
fn may_name(name: &str, within: Option<&str>) -> bool {
    let Some((_, by)) = GUARDED.iter().find(|(guarded, _)| *guarded == name) else {
        return true;
    };
    within.is_some_and(|within| {
        by.contains(&within) || (name == "write_err_line" && WRITERS.contains(&within))
    })
}

/// The tokens of `group` as text without white space and without a last comma.
fn compact(group: &Group) -> String {
    let text: String = group.stream().to_string().split_whitespace().collect();
    text.trim_end_matches(',').to_owned()
}

/// Whether the word that declares an item, at `at`, has a `pub` before it, past the other words
/// of a declaration.
fn is_visible(tokens: &[TokenTree], at: usize) -> bool {
    tokens
        .get(..at)
        .unwrap_or_default()
        .iter()
        .rev()
        .take_while(|token| match token {
            TokenTree::Ident(_) | TokenTree::Literal(_) => true,
            TokenTree::Group(group) => group.delimiter() == Delimiter::Parenthesis,
            TokenTree::Punct(_) => false,
        })
        .any(|token| ident_is(Some(token), "pub"))
}

/// Whether the token at `at` is a word that declares an item, with the item's name after it:
/// not the `static` of a lifetime nor the `const` of a pointer.
fn declares(tokens: &[TokenTree], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|before| tokens.get(before));
    let name = tokens.get(at.saturating_add(1));
    DECLARES.iter().any(|word| ident_is(tokens.get(at), word))
        && !punct_is(before, '\'')
        && !punct_is(before, '*')
        && matches!(name, Some(TokenTree::Ident(_)))
        && !["fn", "unsafe", "async", "extern"]
            .iter()
            .any(|word| ident_is(name, word))
}

/// Whether the token at `at` is a field or a method: a dot stands before it, and not the two of a
/// range.
fn is_member(tokens: &[TokenTree], at: usize) -> bool {
    let dot = |back: usize| punct_is(at.checked_sub(back).and_then(|at| tokens.get(at)), '.');
    dot(1) && !dot(2)
}

/// Whether an attribute, or a `cfg_attr` in it, sets the `path` of a module.
fn sets_path(attribute: &Group) -> bool {
    let inner: Vec<TokenTree> = attribute.stream().into_iter().collect();
    inner.iter().enumerate().any(|(index, token)| match token {
        TokenTree::Group(group) => sets_path(group),
        _ => ident_is(Some(token), "path") && punct_is(inner.get(index.saturating_add(1)), '='),
    })
}

/// Why the token at `at` is refused in every file of the CLI's source, if it is.
fn refused_anywhere(tokens: &[TokenTree], at: usize) -> Option<String> {
    let token = tokens.get(at);
    let next = tokens.get(at.saturating_add(1));
    if punct_is(token, '#')
        && let Some(TokenTree::Group(attribute)) = next
        && attribute.delimiter() == Delimiter::Bracket
        && sets_path(attribute)
    {
        return Some(String::from(
            "`#[path]` may bring in a file that this rule does not read: put the module where \
             its name says",
        ));
    }
    if ident_is(token, "include") && punct_is(next, '!') {
        return Some(String::from(
            "`include!` may bring in code that this rule does not read",
        ));
    }
    let name = NOWHERE.iter().find(|name| ident_is(token, name))?;
    (!is_member(tokens, at)).then(|| {
        format!(
            "`{name}` has a text written to standard error past the functions of `output.rs` \
             that take typed values"
        )
    })
}

/// The item whose declaration the scan is in.
struct Open {
    name: String,
    /// A function, whose body is the next group in braces.
    function: bool,
    /// Whether a group in braces ends it: a `static` or a `const` ends only at its `;`.
    ends_at_braces: bool,
}

/// What the scan of `output.rs` has met.
#[derive(Default)]
struct Met {
    /// How often each item name is declared.
    declared: BTreeMap<String, usize>,
    findings: Vec<Finding>,
}

impl Met {
    fn refuse(&mut self, line: usize, message: String) {
        self.findings.push(finding(OUTPUT, line, ID, message));
    }
}

/// Reads the tokens of `output.rs` inside the item `within`, if any.
fn scan(tokens: &[TokenTree], within: Option<&str>, met: &mut Met) {
    let tokens = without_test_items(tokens);
    let mut open: Option<Open> = None;
    for (index, token) in tokens.iter().enumerate() {
        let before = index.checked_sub(1).and_then(|before| tokens.get(before));
        if let Some(message) = refused_anywhere(&tokens, index) {
            met.refuse(token.span().start().line, message);
        }
        match token {
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                let holder = open.as_ref().map(|open| open.name.as_str()).or(within);
                scan(&inner, holder, met);
                if group.delimiter() == Delimiter::Brace
                    && let Some(ended) = open.take_if(|open| open.ends_at_braces)
                    && ended.function
                {
                    body(&ended.name, group, met);
                }
            }
            TokenTree::Punct(punct) if punct.as_char() == ';' => open = None,
            TokenTree::Ident(ident) => {
                let name = unraw(ident);
                let line = ident.span().start().line;
                if index
                    .checked_sub(1)
                    .is_some_and(|word| declares(&tokens, word))
                {
                    declaration(&tokens, index, &name, line, met);
                    open = Some(Open {
                        name,
                        function: ident_is(before, "fn"),
                        ends_at_braces: !["static", "const"]
                            .iter()
                            .any(|word| ident_is(before, word)),
                    });
                    continue;
                }
                let next = tokens.get(index.saturating_add(1));
                if name == "mod" && matches!(next, Some(TokenTree::Ident(_))) {
                    met.refuse(
                        line,
                        String::from(
                            "a module inside `output.rs` sees what is private to it, so it could \
                             write any text to standard error: put it beside `output.rs`",
                        ),
                    );
                }
                let holder = open.as_ref().map(|open| open.name.as_str()).or(within);
                if !may_name(&name, holder) && !is_member(&tokens, index) {
                    met.refuse(
                        line,
                        format!(
                            "`{name}` leads to standard error and may not be named here: write a \
                             function that takes a value of one type, and list it in \
                             xtask/src/rules/cli_output.rs"
                        ),
                    );
                }
            }
            _ => {}
        }
    }
}

/// Counts the item whose name is at `at`, and holds it to being private and to its parameters.
fn declaration(tokens: &[TokenTree], at: usize, name: &str, line: usize, met: &mut Met) {
    let times = met.declared.entry(name.to_owned()).or_default();
    *times = times.saturating_add(1);
    if ITEMS.iter().any(|(item, _)| *item == name) && is_visible(tokens, at.saturating_sub(1)) {
        met.refuse(
            line,
            format!("`{name}` leads to standard error, so it stays private to this file"),
        );
    }
    let Some((_, listed, _)) = BODIES.iter().find(|(function, _, _)| *function == name) else {
        return;
    };
    let takes = match tokens.get(at.saturating_add(1)) {
        Some(TokenTree::Group(group)) => Some(compact(group)),
        // Type parameters, or no function.
        _ => None,
    };
    if takes.as_deref() != Some(*listed) {
        met.refuse(
            line,
            format!(
                "`{name}` takes exactly `({listed})`: another parameter may carry a text met at \
                 run time; if it cannot, change the list in xtask/src/rules/cli_output.rs"
            ),
        );
    }
}

/// Holds the body of the function `name` to the one listed for it.
fn body(name: &str, group: &Group, met: &mut Met) {
    let Some((_, _, listed)) = BODIES.iter().find(|(function, _, _)| *function == name) else {
        return;
    };
    if compact(group) != *listed {
        met.refuse(
            group.span_open().start().line,
            format!(
                "the body of `{name}` is not the one listed, `{listed}`: when what it writes is \
                 still made from its value alone, change the list in \
                 xtask/src/rules/cli_output.rs"
            ),
        );
    }
}

/// The findings of `output.rs`.
fn check_output(tokens: &[TokenTree]) -> Vec<Finding> {
    let mut met = Met::default();
    scan(tokens, None, &mut met);
    let once = BODIES
        .iter()
        .map(|(name, _, _)| (*name, 1))
        .filter(|(name, _)| ITEMS.iter().all(|(item, _)| item != name));
    for (name, times) in ITEMS.iter().copied().chain(once) {
        let found = met.declared.get(name).copied().unwrap_or_default();
        if found != times {
            met.refuse(
                1,
                format!(
                    "`{name}` is declared {found} times here, and xtask/src/rules/cli_output.rs \
                     lists it {times} times: another item of the name could write what this one \
                     may"
                ),
            );
        }
    }
    met.findings
}

/// Whether the function `main`, whose name is at `at`, takes nothing and returns an `ExitCode`.
fn returns_exit_code(tokens: &[TokenTree], at: usize) -> bool {
    let next = |offset: usize| tokens.get(at.saturating_add(offset));
    matches!(next(1), Some(TokenTree::Group(group)) if group.stream().is_empty())
        && punct_is(next(2), '-')
        && punct_is(next(3), '>')
        && ident_is(next(4), "ExitCode")
        && matches!(next(5), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace)
}

/// The findings of another file of the CLI's source.
fn check_other(path: &str, tokens: &[TokenTree], out: &mut Vec<Finding>) {
    let tokens = without_test_items(tokens);
    for (index, token) in tokens.iter().enumerate() {
        if let Some(message) = refused_anywhere(&tokens, index) {
            out.push(finding(path, token.span().start().line, ID, message));
        }
        let ident = match token {
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                check_other(path, &inner, out);
                continue;
            }
            TokenTree::Ident(ident) => ident,
            _ => continue,
        };
        let name = unraw(ident);
        let line = ident.span().start().line;
        let before = index.checked_sub(1).and_then(|before| tokens.get(before));
        if ELSEWHERE.contains(&name.as_str()) && !is_member(&tokens, index) {
            out.push(finding(
                path,
                line,
                ID,
                format!(
                    "`{name}` leads to standard error, which is written only through the \
                     functions of `output.rs` that take typed values"
                ),
            ));
        }
        if name == "main" && ident_is(before, "fn") && !returns_exit_code(&tokens, index) {
            out.push(finding(
                path,
                line,
                ID,
                "`main` returns an `ExitCode`: of a `Result` the standard library would print the \
                 error to standard error",
            ));
        }
    }
}

/// The findings of one file that is not test code; none outside the CLI's source.
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    if !path.starts_with(SOURCE) || !path.ends_with(".rs") {
        return Vec::new();
    }
    let Some(tokens) = tokens(text) else {
        return vec![finding(
            path,
            1,
            ID,
            "cannot read this file as Rust tokens, so what it writes cannot be checked",
        )];
    };
    if path == OUTPUT {
        return check_output(&tokens);
    }
    let mut out = Vec::new();
    check_other(path, &tokens, &mut out);
    out
}

/// Runs the rule on the repository.
pub fn run() -> Result<Vec<Finding>, String> {
    // Read by its name, so that a file that was moved is an error and no silence.
    let mut out = check_file(OUTPUT, &repo::read(OUTPUT)?);
    let mut sources = Vec::new();
    for path in repo::files()? {
        if path.starts_with(SOURCE) && path.ends_with(".rs") {
            let text = repo::read(&path)?;
            sources.push((path, text));
        }
    }
    let tests = test_files(&sources);
    for (path, text) in &sources {
        if path != OUTPUT && !tests.contains(path) {
            out.extend(check_file(path, text));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{OUTPUT, check_file, run};
    use firecraft_testkit::covers;

    const GOOD: &str = "\
use std::io;
enum Which { Out, Err }
enum Target { Standard, Duplicate(Mutex<File>) }
static TARGETS: OnceLock<(Target, Target)> = OnceLock::new();
pub fn init() { let _ = TARGETS.set((target(Which::Out), target(Which::Err))); }
#[cfg(unix)] fn target(which: Which) -> Target { io::stderr().as_fd() }
#[cfg(windows)] fn target(which: Which) -> Target { io::stderr().as_raw_handle() }
#[cfg(not(any(unix, windows)))] fn target(_: Which) -> Target { Target::Standard }
fn write_to(which: Which, text: &str) -> Written { let target = TARGETS.get(); match target { None => write_line(io::stderr().lock(), text), Some(Target::Duplicate(file)) => write_line(file, text) } }
pub fn out(text: &str) { record(write_to(Which::Out, text)); }
fn write_err_line(text: &str) { record(write_to(Which::Err, text)); }
pub fn err_error(error: &Error) { write_err_line(&pretty(&error_json(error))); }
pub fn err_crash(note: &CrashNote) { write_err_line(&pretty(&crash_json(note))); }
pub fn err_unread(unread: u64) { write_err_line(&pretty(&unread_json(unread))); }
pub fn err_goes_on() { write_err_line(&pretty(&goes_on_json())); }
pub fn err_usage(usage: &Usage) { write_err_line(usage.as_str()); }
fn child(output: &Output) -> usize { output.stderr.len() }
#[cfg(test)]
mod tests { fn any() { super::write_err_line(\"x\"); } }
";

    /// The lines of the findings, once `from` in the good file is `to`.
    fn changed(from: &str, to: &str) -> Vec<usize> {
        assert_eq!(GOOD.matches(from).count(), 1, "{from}");
        check_file(OUTPUT, &GOOD.replace(from, to))
            .iter()
            .map(|found| found.line)
            .collect()
    }

    /// The same with `item` added on line 17, before the function `child`.
    fn added(item: &str) -> Vec<usize> {
        changed("fn child(", &format!("{item} fn child("))
    }

    #[test]
    fn the_functions_that_take_typed_values_pass() {
        covers!("ARC-035");
        let found = check_file(OUTPUT, GOOD);
        assert!(found.is_empty(), "{found:#?}");
        // Layout does not matter, nor what only looks like one of the names.
        assert!(changed("unread: u64)", "\n    unread: u64,\n)").is_empty());
        for item in [
            "fn other() { if let Err(err) = f() { drop(err); } }",
            "fn other(text: &'static str, at: *const u8) -> &'static str { text }",
            "const LIMIT: usize = 3; const fn other() {}",
            "fn other() { let target = 3; drop(target); }",
        ] {
            assert_eq!(added(item), Vec::<usize>::new(), "{item}");
        }
    }

    #[test]
    fn an_item_that_leads_to_the_stream_is_private() {
        covers!("ARC-035");
        for (item, line) in [
            ("enum Which ", 2),
            ("enum Target ", 3),
            ("static TARGETS", 4),
            ("fn write_to(", 9),
            ("fn write_err_line(", 11),
        ] {
            for visible in ["pub ", "pub(crate) ", "pub(super) "] {
                assert_eq!(
                    changed(item, &format!("{visible}{item}")),
                    [line],
                    "{visible}{item}"
                );
            }
        }
        assert_eq!(
            changed("#[cfg(unix)] fn", "#[cfg(unix)] pub(crate) fn"),
            [6]
        );
    }

    #[test]
    fn a_new_function_that_reaches_the_stream_is_refused() {
        covers!("ARC-035");
        for body in [
            "write_err_line(text)",
            "record(write_line(io::stderr(), text))",
            "let write = write_err_line; write(text)",
            // The handle that is kept, without a name of the stream.
            "if let Some((_, kept)) = TARGETS.get() { write_kept(kept, text) }",
        ] {
            assert_eq!(
                added(&format!("pub fn err(text: &str) {{ {body}; }}")),
                [17],
                "{body}"
            );
        }
        // Through the function of both streams: it and the value that chooses are both named.
        assert_eq!(
            added("pub fn err(text: &str) { record(write_to(Which::Err, text)); }"),
            [17, 17]
        );
        // Outside a function: an import, a constant, an `impl`, a macro.
        assert_eq!(changed("use std::io;", "use std::io::{self, stderr};"), [1]);
        assert_eq!(added("const ANY: fn(&str) = write_err_line;"), [17]);
        assert_eq!(added("impl Which { fn other(self) {} }"), [17]);
        assert_eq!(
            added("macro_rules! any { ($t:expr) => { write_err_line($t) } }"),
            [17]
        );
    }

    #[test]
    fn a_second_item_of_a_listed_name_is_refused() {
        covers!("ARC-035");
        // In an `impl`, where the name is another function's, and in a function.
        for item in [
            "impl Any { fn target(text: &str) { write_line(io::stderr(), text); } }",
            "impl Any { fn write_to(text: &str) { write_line(io::stderr(), text); } }",
            "fn any() { fn write_to(text: &str) { write_line(io::stderr(), text); } }",
        ] {
            assert_eq!(added(item), [1], "{item}");
        }
        // One whose parameters or body are listed is refused for those as well.
        assert_eq!(
            added("impl Any { fn out(text: &str) { record(write_to(Which::Err, text)); } }"),
            [17, 1]
        );
        assert_eq!(added("static out: u8 = 0;"), [17, 1]);
        // One that is gone, so that the list would say more than the code.
        assert_eq!(changed("pub fn err_unread(", "pub fn unread("), [14, 1]);
    }

    #[test]
    fn a_module_or_an_included_file_inside_the_module_is_refused() {
        covers!("ARC-035");
        // A child module sees what is private: declared here, whatever its file holds.
        assert_eq!(added("mod child;"), [17]);
        assert_eq!(
            added("mod child { pub fn any(text: &str) { super::write_err_line(text); } }"),
            [17, 17]
        );
        // A second function of a listed name in one.
        assert_eq!(
            added("mod child { pub fn target(t: &str) { write_line(std::io::stderr(), t); } }"),
            [17, 17, 1]
        );
        assert_eq!(added("include!(\"more.rs\");"), [17]);
    }

    #[test]
    fn a_function_whose_parameters_or_body_change_is_refused() {
        covers!("ARC-035");
        assert_eq!(changed("usage: &Usage", "usage: &str"), [16]);
        assert_eq!(
            changed(
                "err_crash(note: &CrashNote)",
                "err_crash<T: Show>(note: &T)"
            ),
            [13]
        );
        assert_eq!(changed("err_goes_on()", "err_goes_on(why: &str)"), [15]);
        // A writer that writes something else than its value.
        assert_eq!(
            changed(
                "write_err_line(usage.as_str());",
                "write_err_line(&std::env::args().collect::<String>());"
            ),
            [16]
        );
        // Standard output's function that writes to standard error.
        assert_eq!(
            changed(
                "record(write_to(Which::Out, text));",
                "record(write_to(Which::Err, text));"
            ),
            [10]
        );
        // The two streams kept the wrong way round.
        assert_eq!(
            changed(
                "(target(Which::Out), target(Which::Err))",
                "(target(Which::Err), target(Which::Err))"
            ),
            [5]
        );
    }

    #[test]
    fn the_other_files_of_the_cli_do_not_name_the_stream() {
        covers!("ARC-035");
        let lines = |path: &str, text: &str| -> Vec<usize> {
            check_file(path, text)
                .iter()
                .map(|found| found.line)
                .collect()
        };
        let text = "\
use std::io::{Write, stderr};
fn a() { let _ = std::io::stderr().write_all(b\"x\"); }
fn b(stream: std::io::Stderr) {}
fn c(output: &Output) { output.stderr.len(); command.stderr(Stdio::null()); x.write_to(y); }
/// Writes to stderr.
const D: &str = \"stderr\";
fn e() { crate::output::write_err_line(\"x\"); }
fn f() { crate::output::write_to(crate::output::Which::Err, \"x\"); }
use crate::output::TARGETS;
#[cfg(test)]
mod tests { fn g() { std::io::stderr(); } }
";
        for path in [
            "apps/firecraft-cli/src/main.rs",
            // A child module of `output.rs`.
            "apps/firecraft-cli/src/output/child.rs",
        ] {
            assert_eq!(lines(path, text), [1, 2, 3, 7, 8, 8, 9], "{path}");
        }
        assert!(lines("apps/firecraft-cli/tests/cli.rs", text).is_empty());
        assert!(lines("crates/engine/src/lib.rs", text).is_empty());
    }

    #[test]
    fn what_writes_to_standard_error_by_itself_is_refused_in_every_file() {
        covers!("ARC-035");
        for item in [
            "#[expect(clippy::print_stderr, reason = \"x\")] fn a(t: &str) { eprintln!(\"{t}\"); }",
            "fn a(t: &str) { std::eprint!(\"{t}\"); }",
            "fn a(t: &str) { dbg!(t); }",
            "use std::eprintln as say;",
            "fn a() { drop(std::panic::take_hook()); }",
            "include!(\"../../shared/err.rs\");",
            // The dots of a range are not the dot before a field.
            "fn a(t: &str) { (..write_err_line).end(t); }",
        ] {
            assert_eq!(added(item), [17], "{item}");
            let found = check_file("apps/firecraft-cli/src/main.rs", item);
            assert_eq!(found.len(), 1, "{item}: {found:#?}");
        }
        for item in [
            "#[path = \"../../shared/err.rs\"] mod err;",
            "#[cfg_attr(unix, path = \"../../shared/err.rs\")] mod err;",
        ] {
            // In `output.rs` the module is refused as well.
            assert_eq!(added(item), [17, 17], "{item}");
            let found = check_file("apps/firecraft-cli/src/main.rs", item);
            assert_eq!(found.len(), 1, "{item}: {found:#?}");
        }
        // In tests, in texts and as a field they pass.
        let text = "\
/// Not `eprintln!`.
fn a(x: &X) { let path = \"dbg\"; x.dbg.len(); }
#[cfg(test)]
mod tests { fn b() { eprintln!(\"x\"); } }
";
        assert!(check_file("apps/firecraft-cli/src/main.rs", text).is_empty());
    }

    #[test]
    fn a_main_that_returns_a_result_is_refused() {
        covers!("ARC-035");
        let found = |text: &str| check_file("apps/firecraft-cli/src/main.rs", text).len();
        assert_eq!(found("fn main() -> ExitCode { run() }"), 0);
        for text in [
            "fn main() -> Result<(), Error> { run() }",
            "fn main() -> Result<ExitCode, Error> { run() }",
            "fn main() -> std::io::Result<ExitCode> { run() }",
            "fn main() { run() }",
        ] {
            assert_eq!(found(text), 1, "{text}");
        }
    }

    #[test]
    fn the_cli_writes_only_typed_values_to_standard_error() {
        covers!("ARC-035");
        let found = run().unwrap();
        assert!(found.is_empty(), "{found:#?}");
    }
}
