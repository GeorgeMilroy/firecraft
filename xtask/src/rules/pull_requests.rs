//! QA-042: what continuous integration runs on every pull request.
//!
//! The chain from a pull request to each check of QA-042, link by link:
//!
//! 1. `.github/workflows/pr.yml` runs on `pull_request` to `main`, with no path or branch filter
//!    that could skip it, and on `merge_group`, so that a merge-queue entry runs it too.
//! 2. One of its jobs calls the reusable `checks.yml`, and one runs CodeQL for Rust (static
//!    analysis beside Clippy, SEC-088). Neither has an `if:` that could skip it.
//! 3. The `Required checks` job, the one check branch protection requires, needs both, so that a
//!    failure in either blocks merging.
//! 4. A job of `checks.yml` runs `cargo xtask ci --strict` in parts, unconditionally, and its
//!    matrix runs every row of it on Windows, macOS and Linux.
//! 5. The `CHECKS` table of `cargo xtask ci` (`xtask/src/ci.rs`) has the rows QA-042 lists:
//!    `dependencies` running `cargo deny check` (advisories, licenses and sources, SEC-080),
//!    `secrets` (SEC-086), `clippy` (SEC-088) and `tests`, which runs the whole test suite and so
//!    the tests of the egress allow list (SEC-020) and of log redaction (SEC-040).
//!
//! The table is read from the source of `ci.rs` with the Rust tokenizer, so that the rule sees
//! the rows that run, not a copy of them.
//!
//! What it cannot show: that branch protection requires `Required checks` (a repository
//! setting, QA-090's R part), and which tests prove SEC-020 and SEC-040 (the trace shows that).

use std::str::FromStr;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

use super::{Finding, finding};
use crate::markers::string_literal;
use crate::repo;
use crate::workflows::{
    GATE_COMMAND as CI_COMMAND, jobs, matrix_jobs, matrix_problems, runs_command, uses_action,
};
use crate::yaml::{self, Key, Node};

pub const PR: &str = ".github/workflows/pr.yml";
pub const CHECKS: &str = ".github/workflows/checks.yml";
pub const CI_SOURCE: &str = "xtask/src/ci.rs";
const CHECKS_CALL: &str = "./.github/workflows/checks.yml";
const REQUIRED_JOB: &str = "Required checks";
const ID: &str = "QA-042";

/// The three operating systems, by the prefix of their runner image.
const SYSTEMS: &[(&str, &str)] = &[
    ("windows-", "Windows"),
    ("macos-", "macOS"),
    ("ubuntu-", "Linux"),
];

/// A row that `cargo xtask ci` must have: its name, what it is for, and words its action must
/// contain.
pub struct Row {
    pub name: &'static str,
    pub covers: &'static str,
    pub action: &'static [&'static str],
}

/// The rows QA-042 asks for.
pub const ROWS: &[Row] = &[
    Row {
        name: "dependencies",
        covers: "dependency advisories, licenses and sources (SEC-080) with `cargo deny check`",
        action: &["deny", "check"],
    },
    Row {
        name: "secrets",
        covers: "secret scanning (SEC-086)",
        action: &["secrets", "run"],
    },
    Row {
        name: "clippy",
        covers: "static analysis (SEC-088)",
        action: &["clippy"],
    },
    Row {
        name: "tests",
        covers: "the tests, among them those of SEC-020 and SEC-040",
        action: &["Tests"],
    },
];

fn parse(path: &str, text: &str, out: &mut Vec<Finding>) -> Option<Node> {
    match yaml::parse(text) {
        Ok(root) => Some(root),
        Err(error) => {
            out.push(finding(path, error.line, ID, error.message));
            None
        }
    }
}

/// The key and node of the first job that `matches`.
fn find_job(root: &Node, matches: impl Fn(&Node) -> bool) -> Option<(&Key, &Node)> {
    jobs(root)
        .iter()
        .find(|(_, job)| matches(job))
        .map(|(key, job)| (key, job))
}

/// The line of the `if:` of a job or step, when it has one.
fn condition_line(node: &Node) -> Option<usize> {
    node.key("if").map(|key| key.line)
}

fn runs_codeql_for_rust(job: &Node) -> bool {
    let rust = uses_action(job, "github/codeql-action/init@").is_some_and(|init| {
        init.get("with")
            .and_then(|with| with.get("languages"))
            .and_then(Node::text)
            .is_some_and(|languages| {
                languages
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .any(|language| language == "rust")
            })
    });
    rust && uses_action(job, "github/codeql-action/analyze@").is_some()
}

fn check_pr(text: &str, out: &mut Vec<Finding>) {
    let Some(root) = parse(PR, text, out) else {
        return;
    };
    let jobs_line = root.key("jobs").map_or(1, |key| key.line);
    let on = root.get("on");
    let on_line = root.key("on").map_or(1, |key| key.line);
    match on.and_then(|on| on.get("pull_request")) {
        None => out.push(finding(
            PR,
            on_line,
            ID,
            "the workflow does not run on `pull_request`",
        )),
        Some(trigger) => {
            let branches = trigger
                .get("branches")
                .and_then(Node::scalar_list)
                .unwrap_or_default();
            if !branches.contains(&"main") {
                out.push(finding(
                    PR,
                    trigger.line,
                    ID,
                    "`pull_request` is not filtered to `branches: [main]`, the pull requests \
                     QA-042 is about",
                ));
            }
            for filter in ["paths", "paths-ignore", "branches-ignore"] {
                if let Some(key) = trigger.key(filter) {
                    out.push(finding(
                        PR,
                        key.line,
                        ID,
                        format!(
                            "`pull_request` has `{filter}`, which would skip the checks for some \
                             pull requests"
                        ),
                    ));
                }
            }
        }
    }
    if on.and_then(|on| on.get("merge_group")).is_none() {
        out.push(finding(
            PR,
            on_line,
            ID,
            "the workflow does not run on `merge_group`, so a merge-queue entry would merge \
             unchecked",
        ));
    }
    let checks = find_job(&root, |job| {
        job.get("uses").and_then(Node::text) == Some(CHECKS_CALL)
    });
    let codeql = find_job(&root, runs_codeql_for_rust);
    for (job, what) in [
        (checks, format!("calls `{CHECKS_CALL}`")),
        (
            codeql,
            String::from("runs CodeQL for Rust (`init` with `languages: rust`, then `analyze`)"),
        ),
    ] {
        match job {
            None => out.push(finding(PR, jobs_line, ID, format!("no job {what}"))),
            Some((key, node)) => {
                if let Some(line) = condition_line(node) {
                    out.push(finding(
                        PR,
                        line,
                        ID,
                        format!(
                            "the job `{}`, which {what}, has an `if:` that could skip it",
                            key.text
                        ),
                    ));
                }
            }
        }
    }
    let Some((required_key, required)) = find_job(&root, |job| {
        job.get("name").and_then(Node::text) == Some(REQUIRED_JOB)
    }) else {
        out.push(finding(
            PR,
            jobs_line,
            ID,
            format!("no job is named `{REQUIRED_JOB}`, the check branch protection requires"),
        ));
        return;
    };
    let needs = required
        .get("needs")
        .and_then(Node::scalar_list)
        .unwrap_or_default();
    for (key, _) in [checks, codeql].into_iter().flatten() {
        if !needs.contains(&key.text.as_str()) {
            out.push(finding(
                PR,
                required_key.line,
                ID,
                format!(
                    "`{REQUIRED_JOB}` (`{}`) does not need `{}`, so a failure there would not \
                     block merging",
                    required_key.text, key.text
                ),
            ));
        }
    }
}

fn check_checks(text: &str, out: &mut Vec<Finding>) {
    let Some(root) = parse(CHECKS, text, out) else {
        return;
    };
    let Some((key, job)) = find_job(&root, |job| runs_command(job, CI_COMMAND)) else {
        out.push(finding(
            CHECKS,
            root.key("jobs").map_or(1, |key| key.line),
            ID,
            format!("no job runs `{CI_COMMAND}`"),
        ));
        return;
    };
    let id = key.text.as_str();
    if let Some(line) = condition_line(job) {
        out.push(finding(
            CHECKS,
            line,
            ID,
            format!("the job `{id}`, which runs `{CI_COMMAND}`, has an `if:` that could skip it"),
        ));
    }
    let conditional_step = job
        .get("steps")
        .map(Node::items)
        .unwrap_or_default()
        .iter()
        .filter(|step| {
            step.get("run")
                .and_then(Node::text)
                .is_some_and(|script| script.contains(CI_COMMAND))
        })
        .find_map(condition_line);
    if let Some(line) = conditional_step {
        out.push(finding(
            CHECKS,
            line,
            ID,
            format!("the step that runs `{CI_COMMAND}` has an `if:` that could skip it"),
        ));
    }
    let matrix = matrix_jobs(job);
    let mut missing = false;
    for (prefix, system) in SYSTEMS {
        if !matrix.iter().any(|(image, _)| image.starts_with(prefix)) {
            missing = true;
            out.push(finding(
                CHECKS,
                key.line,
                ID,
                format!("the job `{id}`, which runs `{CI_COMMAND}`, does not run on {system}"),
            ));
        }
    }
    // A system without any job is named above, not once for each check.
    if !missing {
        for problem in matrix_problems(job) {
            out.push(finding(
                CHECKS,
                key.line,
                ID,
                format!("the job `{id}`: {problem}"),
            ));
        }
    }
}

/// A row of the `CHECKS` table: its name and the words of its action.
struct TableRow {
    name: String,
    words: Vec<String>,
}

/// The identifiers and string values of a token stream, in order.
fn words(tokens: &[TokenTree], out: &mut Vec<String>) {
    for token in tokens {
        match token {
            TokenTree::Ident(ident) => out.push(ident.to_string()),
            TokenTree::Literal(literal) => {
                if let Some(text) = string_literal(&literal.to_string()) {
                    out.push(text);
                }
            }
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                words(&inner, out);
            }
            TokenTree::Punct(_) => {}
        }
    }
}

/// Splits tokens at the commas of their own level.
fn split_commas(tokens: &[TokenTree]) -> Vec<&[TokenTree]> {
    tokens
        .split(|token| matches!(token, TokenTree::Punct(punct) if punct.as_char() == ','))
        .filter(|part| !part.is_empty())
        .collect()
}

/// The rows of `const CHECKS: &[Check] = &[ Check { … }, … ];` in the source of `ci.rs`, with
/// the line of the table.
fn table_rows(source: &str) -> Result<(Vec<TableRow>, usize), String> {
    let tokens: Vec<TokenTree> = TokenStream::from_str(source)
        .map_err(|error| format!("{CI_SOURCE}: cannot tokenize as Rust: {error}"))?
        .into_iter()
        .collect();
    let start = tokens
        .windows(2)
        .position(|pair| {
            matches!(pair, [TokenTree::Ident(keyword), TokenTree::Ident(name)]
                if keyword == "const" && name == "CHECKS")
        })
        .ok_or_else(|| format!("{CI_SOURCE} defines no `const CHECKS`"))?;
    let line = tokens
        .get(start)
        .map_or(1, |token| token.span().start().line);
    // The array after `=`: the type, `&[Check]`, is in brackets too.
    let table = tokens
        .iter()
        .skip(start)
        .skip_while(|token| !matches!(token, TokenTree::Punct(punct) if punct.as_char() == '='))
        .find_map(|token| match token {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Bracket => {
                Some(group.stream())
            }
            _ => None,
        })
        .ok_or_else(|| format!("{CI_SOURCE}: `CHECKS` is not an array"))?;
    let mut rows = Vec::new();
    for token in table {
        let TokenTree::Group(row) = token else {
            continue;
        };
        if row.delimiter() != Delimiter::Brace {
            continue;
        }
        let fields: Vec<TokenTree> = row.stream().into_iter().collect();
        let mut name = None;
        let mut action = Vec::new();
        for field in split_commas(&fields) {
            let [TokenTree::Ident(key), TokenTree::Punct(colon), value @ ..] = field else {
                continue;
            };
            if colon.as_char() != ':' || colon.spacing() != Spacing::Alone {
                continue;
            }
            if key == "name" {
                name = value
                    .first()
                    .and_then(|literal| string_literal(&literal.to_string()));
            } else if key == "action" {
                words(value, &mut action);
            }
        }
        if let Some(name) = name {
            rows.push(TableRow {
                name,
                words: action,
            });
        }
    }
    Ok((rows, line))
}

fn check_ci_table(source: &str, out: &mut Vec<Finding>) {
    let (rows, line) = match table_rows(source) {
        Ok(found) => found,
        Err(message) => {
            out.push(finding(CI_SOURCE, 1, ID, message));
            return;
        }
    };
    for required in ROWS {
        let row = rows.iter().find(|row| row.name == required.name);
        let runs = row.is_some_and(|row| {
            required
                .action
                .iter()
                .all(|word| row.words.iter().any(|found| found == word))
        });
        if !runs {
            out.push(finding(
                CI_SOURCE,
                line,
                ID,
                format!(
                    "`cargo xtask ci` has no `{}` row that runs {}",
                    required.name, required.covers
                ),
            ));
        }
    }
}

pub fn check(pr: &str, checks: &str, ci_source: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    check_pr(pr, &mut out);
    check_checks(checks, &mut out);
    check_ci_table(ci_source, &mut out);
    out
}

pub fn run() -> Result<Vec<Finding>, String> {
    Ok(check(
        &repo::read(PR)?,
        &repo::read(CHECKS)?,
        &repo::read(CI_SOURCE)?,
    ))
}

#[cfg(test)]
mod tests;
