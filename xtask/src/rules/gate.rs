//! QA-042: what `cargo xtask ci` runs before every push.
//!
//! No other machine runs the checks (ADR-0020), so the `CHECKS` table of `cargo xtask ci`
//! (`xtask/src/ci.rs`) is what decides which run at all. This rule asks for the rows QA-042 lists:
//! `dependencies` running `cargo deny check` (advisories, licenses and sources, SEC-080), and
//! `fuzz lock` running it for the lock file of the fuzz targets,
//! `secrets` (SEC-086), `clippy` (SEC-088) and `tests`, which runs the whole test suite and so the
//! tests of the egress allow list (SEC-020) and of log redaction (SEC-040).
//!
//! `cargo deny check` fetches the advisory database on every run and fails when it cannot, so that
//! a push is never judged by an old copy, and without an argument after `check` it checks all it
//! knows. Each of the two rows therefore passes exactly what [`DENY_ARGS`] gives: an option could
//! keep it from fetching (`--offline`), name another configuration or leave a crate out, and an
//! argument after `check` can narrow what is checked. `fuzz lock` names the root's `deny.toml`,
//! because cargo-deny would take one beside its manifest instead. The arguments that it has after
//! `check` only keep it from warning of entries of that file that match nothing in its small tree.
//!
//! The table is read from the source of `ci.rs` with the Rust tokenizer, so that the rule sees
//! the rows that run, not a copy of them.
//!
//! What it cannot show: that the gate was run on the commit that was pushed, and which tests prove
//! SEC-020 and SEC-040 (the trace shows that).

use std::str::FromStr;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

use super::{Finding, finding};
use crate::markers::string_literal;
use crate::repo;

const CI_SOURCE: &str = "xtask/src/ci.rs";
const ID: &str = "QA-042";

/// What each row of cargo-deny passes to cargo, no more and no less.
const DENY_ARGS: &[(&str, &[&str])] = &[
    ("dependencies", &["deny", "--locked", "check"]),
    (
        "fuzz lock",
        &[
            "deny",
            "--manifest-path",
            "fuzz/Cargo.toml",
            "--config",
            "deny.toml",
            "--locked",
            "check",
            "--allow",
            "license-exception-not-encountered",
            "--allow",
            "unused-wrapper",
            "--allow",
            "advisory-not-detected",
        ],
    ),
];

/// A row that `cargo xtask ci` must have: its name, what it is for, and words its action must
/// contain.
struct Row {
    name: &'static str,
    covers: &'static str,
    action: &'static [&'static str],
}

/// The rows QA-042 asks for.
const ROWS: &[Row] = &[
    Row {
        name: "dependencies",
        covers: "dependency advisories, licenses and sources (SEC-080) with `cargo deny check`",
        action: &["deny", "check"],
    },
    Row {
        name: "fuzz lock",
        covers: "the same for the lock file of the fuzz targets (SEC-080)",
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

/// A row of the `CHECKS` table: its name, the words of its action, and the strings of the one
/// array in it, which are what it passes to cargo.
struct TableRow {
    name: String,
    words: Vec<String>,
    arguments: Vec<String>,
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

/// The words of the arrays in a token stream, at any depth.
fn array_words(tokens: &[TokenTree], out: &mut Vec<String>) {
    for token in tokens {
        if let TokenTree::Group(group) = token {
            let inner: Vec<TokenTree> = group.stream().into_iter().collect();
            if group.delimiter() == Delimiter::Bracket {
                words(&inner, out);
            } else {
                array_words(&inner, out);
            }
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
        let mut arguments = Vec::new();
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
                array_words(value, &mut arguments);
            }
        }
        if let Some(name) = name {
            rows.push(TableRow {
                name,
                words: action,
                arguments,
            });
        }
    }
    Ok((rows, line))
}

fn check(source: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let (rows, line) = match table_rows(source) {
        Ok(found) => found,
        Err(message) => {
            out.push(finding(CI_SOURCE, 1, ID, message));
            return out;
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
        let exact = DENY_ARGS.iter().find(|(name, _)| *name == required.name);
        if let (true, Some(row), Some((name, args))) = (runs, row, exact)
            && row.arguments != *args
        {
            out.push(finding(
                CI_SOURCE,
                line,
                ID,
                format!(
                    "the `{name}` row runs `cargo {}`; it must run exactly `cargo {}`, which \
                     fetches the advisory database, or fails, and checks everything",
                    row.arguments.join(" "),
                    args.join(" ")
                ),
            ));
        }
    }
    out
}

pub fn run() -> Result<Vec<Finding>, String> {
    Ok(check(&repo::read(CI_SOURCE)?))
}

#[cfg(test)]
mod tests {
    use super::{check, run};
    use firecraft_testkit::covers;

    const CI: &str = r#"
const CHECKS: &[Check] = &[
    Check {
        name: "secrets",
        requirement: "SEC-086",
        action: Action::InProcess(|inputs| secrets::run(inputs.since.as_deref())),
    },
    Check {
        name: "clippy",
        requirement: "SEC-088",
        action: Action::Cargo(&["clippy", "--workspace", "--", "-D", "warnings"]),
    },
    Check {
        name: "tests",
        requirement: "QA-060",
        action: Action::Tests,
    },
    Check {
        name: "dependencies",
        requirement: "SEC-080",
        action: Action::CargoTool {
            tool: "deny",
            args: &["deny", "--locked", "check"],
        },
    },
    Check {
        name: "fuzz lock",
        requirement: "SEC-080",
        action: Action::CargoTool {
            tool: "deny",
            args: &[
                "deny", "--manifest-path", "fuzz/Cargo.toml", "--config", "deny.toml", "--locked", "check",
                "--allow", "license-exception-not-encountered", "--allow", "unused-wrapper", "--allow", "advisory-not-detected",
            ],
        },
    },
];
"#;

    fn found(ci: &str) -> Vec<String> {
        check(ci).iter().map(ToString::to_string).collect()
    }

    /// The findings after replacing `from` with `to` in the fixture.
    fn mutated(from: &str, to: &str) -> Vec<String> {
        let changed = CI.replacen(from, to, 1);
        assert_ne!(changed, CI, "{from:?} is not in the fixture");
        found(&changed)
    }

    #[test]
    fn removing_a_row_fails() {
        covers!("QA-042");
        for (row, covers) in [
            ("secrets", "secret scanning (SEC-086)"),
            ("clippy", "static analysis (SEC-088)"),
            (
                "tests",
                "the tests, among them those of SEC-020 and SEC-040",
            ),
            (
                "dependencies",
                "dependency advisories, licenses and sources (SEC-080) with `cargo deny check`",
            ),
            (
                "fuzz lock",
                "the same for the lock file of the fuzz targets (SEC-080)",
            ),
        ] {
            let renamed = mutated(&format!("name: \"{row}\""), "name: \"other\"");
            assert_eq!(
                renamed,
                [format!(
                    "xtask/src/ci.rs:2: `cargo xtask ci` has no `{row}` row that runs {covers} [QA-042]"
                )]
            );
        }
        // A row that keeps its name but no longer runs the check counts as removed.
        assert_eq!(
            mutated("\"--locked\", \"check\"", "\"--locked\", \"fetch\"").len(),
            1
        );
        assert_eq!(
            mutated(
                "action: Action::Tests",
                "action: Action::Cargo(&[\"test\"])"
            )
            .len(),
            1
        );
        assert_eq!(
            found("fn main() {}"),
            ["xtask/src/ci.rs:1: xtask/src/ci.rs defines no `const CHECKS` [QA-042]"]
        );
    }

    #[test]
    fn a_dependency_row_that_reads_an_old_advisory_database_fails() {
        covers!("QA-042");
        assert_eq!(found(CI), Vec::<String>::new());
        for option in ["--offline", "--frozen", "--disable-fetch"] {
            let old = mutated("\"--locked\", ", &format!("\"--locked\", \"{option}\", "));
            assert_eq!(old.len(), 1, "{old:?}");
            assert!(
                old[0].contains(&format!(
                    "the `dependencies` row runs `cargo deny --locked {option} check`; it must run \
                     exactly `cargo deny --locked check`"
                )),
                "{old:?}"
            );
        }
    }

    #[test]
    fn a_dependency_row_that_checks_less_than_everything_fails() {
        covers!("QA-042");
        let args = "\"--locked\", \"check\"";
        for narrowed in [
            // Everything but the advisories.
            "\"--locked\", \"check\", \"bans\", \"licenses\", \"sources\"",
            "\"--locked\", \"check\", \"advisories\"",
            "\"--locked\", \"check\", \"--allow\", \"vulnerability\"",
            "\"--locked\", \"--exclude\", \"zbus\", \"check\"",
            "\"--locked\", \"check\", \"--config\", \"other.toml\"",
            // The lock file could change under the check.
            "\"check\"",
        ] {
            let found = mutated(args, narrowed);
            assert_eq!(found.len(), 1, "{narrowed}: {found:?}");
            assert!(found[0].contains("it must run exactly"), "{found:?}");
        }
        // The fuzz targets' row, narrowed, or pointed at the workspace that is checked already.
        for (from, to) in [
            (
                "\"fuzz/Cargo.toml\", \"--config\", \"deny.toml\", \"--locked\", \"check\"",
                "\"fuzz/Cargo.toml\", \"--config\", \"deny.toml\", \"--locked\", \"check\", \"bans\"",
            ),
            // A lint about a dependency, silenced as those about unused entries are.
            ("\"advisory-not-detected\"", "\"vulnerability\""),
            ("\"fuzz/Cargo.toml\"", "\"Cargo.toml\""),
            // A `deny.toml` beside the lock file would be read in place of the shared one.
            (
                "\"fuzz/Cargo.toml\", \"--config\", \"deny.toml\"",
                "\"fuzz/Cargo.toml\"",
            ),
        ] {
            let found = mutated(from, to);
            assert_eq!(found.len(), 1, "{to}: {found:?}");
            assert!(found[0].contains("the `fuzz lock` row runs"), "{found:?}");
        }
    }

    #[test]
    fn the_gate_runs_the_checks_qa_042_lists() {
        covers!("QA-042");
        assert_eq!(run().unwrap(), Vec::new());
    }
}
