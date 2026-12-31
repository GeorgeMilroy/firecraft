//! ARC-035: what reaches the CLI's standard error is made from typed values.
//!
//! The CLI says there what went wrong, and a script or a terminal log keeps it. An error shows
//! its category, its code and its facts, never a text met at run time (SEC-040, SEC-043). So
//! the functions of `output.rs` that write to standard error each take a value of one type, and
//! the one that writes any text is private to that file, which the compiler enforces. This rule
//! holds the rest:
//!
//! - **Who may write.** Inside `output.rs`, each name of [`NAMED_BY`] is named only in the
//!   functions listed for it: the private function that writes a line to standard error only by
//!   the functions of [`WRITERS`], and the stream itself only by the two functions that open it.
//! - **What they take.** Each function of [`WRITERS`] has exactly the parameters listed, without
//!   type parameters, so that none is widened to take a text.
//! - **No visibility.** The function that writes any text is not `pub` in any form.
//! - **No other way.** No other file of the CLI's source names the standard library's `stderr` or
//!   `Stderr`. The field or method `.stderr` of a child process is another thing and passes.
//!   (`eprintln!` and its kin are denied by the workspace's lints.)
//!
//! Items under `#[cfg(test)]` and `#[test]` are not read. What it cannot see: a type of one of
//! those names declared anew, what a dependency writes, a device opened by its path, and which
//! text `args.rs` puts into its `Usage`; the property tests of the CLI hold the last one to
//! escaped quotations.

use proc_macro2::{Delimiter, Group, TokenTree};

use super::callers::{ident_is, punct_is, tokens, without_test_items};
use super::{Finding, finding};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "ARC-035";

/// The CLI's source, and the file in it that writes.
const SOURCE: &str = "apps/firecraft-cli/src/";
const OUTPUT: &str = "apps/firecraft-cli/src/output.rs";

/// The private function that writes any text to standard error.
const RAW: &str = "write_err_line";

/// The functions that may call [`RAW`], each with its parameters.
pub const WRITERS: &[(&str, &str)] = &[
    ("err_error", "error:&Error"),
    ("err_crash", "note:&CrashNote"),
    ("err_unread", "unread:u64"),
    ("err_goes_on", ""),
    ("err_usage", "usage:&Usage"),
];

/// The names through which `output.rs` reaches standard error, but for [`RAW`], each with the
/// functions that may name it.
pub const NAMED_BY: &[(&str, &[&str])] = &[
    ("write_to", &["out", RAW]),
    ("stderr", &["target", "write_to"]),
    ("Stderr", &[]),
];

/// The functions that may name `name` inside `output.rs`, or `None` when anything may.
fn may_name(name: &str) -> Option<Vec<&'static str>> {
    if name == RAW {
        return Some(WRITERS.iter().map(|(writer, _)| *writer).collect());
    }
    NAMED_BY
        .iter()
        .find(|(named, _)| *named == name)
        .map(|(_, by)| by.to_vec())
}

/// The tokens of `group` as text without white space.
fn compact(group: &Group) -> String {
    group
        .stream()
        .to_string()
        .split_whitespace()
        .collect::<String>()
        .trim_end_matches(',')
        .to_owned()
}

/// Whether the `fn` at `at` has a `pub` before it, past the other words of a signature.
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

/// What the scan of `output.rs` has met.
#[derive(Default)]
struct Met {
    /// Each function, by name.
    functions: Vec<String>,
    findings: Vec<Finding>,
}

/// Reads the tokens of `output.rs` inside the function `within`, if any.
fn scan(tokens: &[TokenTree], within: Option<&str>, met: &mut Met) {
    let tokens = without_test_items(tokens);
    // The function whose body comes next.
    let mut next: Option<String> = None;
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                let body = (group.delimiter() == Delimiter::Brace)
                    .then(|| next.take())
                    .flatten();
                scan(&inner, body.as_deref().or(within), met);
            }
            // A declaration without a body, as in a trait.
            TokenTree::Punct(punct) if punct.as_char() == ';' => next = None,
            TokenTree::Ident(ident) => {
                let name = unraw(ident);
                let line = ident.span().start().line;
                let before = index.checked_sub(1).and_then(|before| tokens.get(before));
                if ident_is(before, "fn") {
                    signature(&tokens, index, &name, line, met);
                    next = Some(name);
                    continue;
                }
                let Some(by) = may_name(&name) else {
                    continue;
                };
                if within.is_some_and(|within| by.contains(&within)) || punct_is(before, '.') {
                    continue;
                }
                met.findings.push(finding(
                    OUTPUT,
                    line,
                    ID,
                    format!(
                        "`{name}` leads to standard error, and only {by:?} may name it: write a \
                         function that takes a value of one type, and list it in \
                         xtask/src/rules/cli_output.rs"
                    ),
                ));
            }
            _ => {}
        }
    }
}

/// Holds the function `name`, whose name is at `at`, to what is listed for it.
fn signature(tokens: &[TokenTree], at: usize, name: &str, line: usize, met: &mut Met) {
    met.functions.push(name.to_owned());
    if name == RAW && is_visible(tokens, at.saturating_sub(1)) {
        met.findings.push(finding(
            OUTPUT,
            line,
            ID,
            format!("`{RAW}` writes any text to standard error, so it stays private to this file"),
        ));
    }
    let Some((_, listed)) = WRITERS.iter().find(|(writer, _)| *writer == name) else {
        return;
    };
    let takes = match tokens.get(at.saturating_add(1)) {
        Some(TokenTree::Group(group)) => Some(compact(group)),
        // Type parameters.
        _ => None,
    };
    if takes.as_deref() != Some(*listed) {
        met.findings.push(finding(
            OUTPUT,
            line,
            ID,
            format!(
                "`{name}` writes to standard error and takes exactly `({listed})`: another \
                 parameter may carry a text met at run time; if it cannot, change the list in \
                 xtask/src/rules/cli_output.rs"
            ),
        ));
    }
}

/// The findings of `output.rs`.
fn check_output(tokens: &[TokenTree]) -> Vec<Finding> {
    let mut met = Met::default();
    scan(tokens, None, &mut met);
    for name in WRITERS.iter().map(|(name, _)| *name).chain([RAW]) {
        let times = met.functions.iter().filter(|met| *met == name).count();
        if times != 1 {
            met.findings.push(finding(
                OUTPUT,
                1,
                ID,
                format!(
                    "`{name}` is listed in xtask/src/rules/cli_output.rs and is here {times} \
                     times, not once"
                ),
            ));
        }
    }
    met.findings
}

/// The findings of another file of the CLI's source.
fn check_other(path: &str, tokens: &[TokenTree], out: &mut Vec<Finding>) {
    let tokens = without_test_items(tokens);
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                check_other(path, &inner, out);
            }
            TokenTree::Ident(ident) if matches!(unraw(ident).as_str(), "stderr" | "Stderr") => {
                let before = index.checked_sub(1).and_then(|before| tokens.get(before));
                if !punct_is(before, '.') {
                    out.push(finding(
                        path,
                        ident.span().start().line,
                        ID,
                        "standard error is written only through the functions of `output.rs`, \
                         which take typed values",
                    ));
                }
            }
            _ => {}
        }
    }
}

/// The findings of one file; none outside the CLI's source.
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
    let mut out = check_file(OUTPUT, &repo::read(OUTPUT)?);
    for path in repo::files()? {
        if path != OUTPUT && path.starts_with(SOURCE) && path.ends_with(".rs") {
            out.extend(check_file(&path, &repo::read(&path)?));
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
fn target(which: Which) -> Target { io::stderr().as_fd() }
fn write_to(which: Which, text: &str) -> Written { write_line(io::stderr().lock(), text) }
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

    #[test]
    fn the_functions_that_take_typed_values_pass() {
        covers!("ARC-035");
        let found = check_file(OUTPUT, GOOD);
        assert!(found.is_empty(), "{found:#?}");
        // Spelling and order of what does not matter: a last comma, and an `Err` of a result.
        assert!(changed("unread: u64)", "\n    unread: u64,\n)").is_empty());
        assert!(
            changed(
                "fn child(",
                "fn other() { if let Err(err) = f() { drop(err); } }\nfn child("
            )
            .is_empty()
        );
    }

    #[test]
    fn another_way_to_standard_error_inside_the_module_is_refused() {
        covers!("ARC-035");
        // A new function that writes any text, at each of the three depths.
        for body in [
            "write_err_line(text)",
            "record(write_to(Which::Err, text))",
            "record(write_line(io::stderr(), text))",
            "let write = write_err_line; write(text)",
        ] {
            let added = format!("pub fn err(text: &str) {{ {body}; }}\nfn child(");
            assert_eq!(changed("fn child(", &added), [11], "{body}");
        }
        // Outside a function, and in a function inside one that may.
        assert_eq!(changed("use std::io;", "use std::io::{self, stderr};"), [1]);
        assert_eq!(
            changed(
                "{ write_err_line(usage.as_str()); }",
                "{ fn any(text: &str) { write_err_line(text); } any(usage.as_str()); }"
            ),
            [10]
        );
    }

    #[test]
    fn a_writer_that_is_widened_or_a_raw_one_that_is_visible_is_refused() {
        covers!("ARC-035");
        assert_eq!(changed("usage: &Usage", "usage: &str"), [10]);
        assert_eq!(
            changed(
                "err_crash(note: &CrashNote)",
                "err_crash<T: Show>(note: &T)"
            ),
            [7]
        );
        assert_eq!(changed("err_goes_on()", "err_goes_on(why: &str)"), [9]);
        for visible in ["pub ", "pub(crate) ", "pub(super) const unsafe "] {
            assert_eq!(
                changed(
                    "fn write_err_line(",
                    &format!("{visible}fn write_err_line(")
                ),
                [5],
                "{visible}"
            );
        }
        // A function that is gone, so that the list would say more than the code.
        assert_eq!(changed("pub fn err_unread(", "pub fn unread("), [8, 1]);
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
fn c(output: &Output) { output.stderr.len(); command.stderr(Stdio::null()); }
/// Writes to stderr.
const D: &str = \"stderr\";
#[cfg(test)]
mod tests { fn e() { std::io::stderr(); } }
";
        assert_eq!(lines("apps/firecraft-cli/src/main.rs", text), [1, 2, 3]);
        assert!(lines("apps/firecraft-cli/tests/cli.rs", text).is_empty());
        assert!(lines("crates/engine/src/lib.rs", text).is_empty());
    }

    #[test]
    fn the_cli_writes_only_typed_values_to_standard_error() {
        covers!("ARC-035");
        let found = run().unwrap();
        assert!(found.is_empty(), "{found:#?}");
    }
}
