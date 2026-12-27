//! Each link of the QA-042 chain, removed in turn from fixtures that pass.

use super::check;
use firecraft_testkit::covers;

const PR: &str = r#"name: pr
on:
  pull_request:
    branches: [main]
  merge_group:
    types: [checks_requested]
permissions: {}
jobs:
  checks:
    permissions:
      contents: read
    uses: ./.github/workflows/checks.yml
  codeql:
    runs-on: ubuntu-24.04
    steps:
      - uses: github/codeql-action/init@536ab0cf61cdc964bbc218ac93b5274e7c297b2c
        with:
          languages: rust
      - uses: github/codeql-action/analyze@536ab0cf61cdc964bbc218ac93b5274e7c297b2c
  required:
    name: Required checks
    if: always()
    needs: [checks, codeql]
    runs-on: ubuntu-24.04
    steps:
      - run: echo done
"#;

const CHECKS: &str = r#"name: checks
on:
  workflow_call: {}
permissions: {}
jobs:
  ci:
    strategy:
      matrix:
        include:
          - os: windows-2025
            parts: static+tests+contracts
          - os: windows-2025
            parts: browser+desktop
          - os: macos-15
            parts: static+tests+contracts+browser+desktop
          - os: ubuntu-24.04
            parts: static+tests+contracts+browser+desktop
    runs-on: ${{ matrix.os }}
    steps:
      - shell: bash
        run: cargo xtask ci --strict --part "$XTASK_PARTS"
"#;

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
];
"#;

fn found(pr: &str, checks: &str, ci: &str) -> Vec<String> {
    check(pr, checks, ci)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// The findings after replacing `from` with `to` in one of the three fixtures.
fn mutated(which: &str, from: &str, to: &str) -> Vec<String> {
    let edit = |text: &str| {
        let changed = text.replacen(from, to, 1);
        assert_ne!(changed, text, "{from:?} is not in the {which} fixture");
        changed
    };
    match which {
        "pr" => found(&edit(PR), CHECKS, CI),
        "checks" => found(PR, &edit(CHECKS), CI),
        _ => found(PR, CHECKS, &edit(CI)),
    }
}

fn assert_one(found: &[String], expected: &str) {
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0], expected);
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
    ] {
        let renamed = mutated("ci", &format!("name: \"{row}\""), "name: \"other\"");
        assert_one(
            &renamed,
            &format!(
                "xtask/src/ci.rs:2: `cargo xtask ci` has no `{row}` row that runs {covers} [QA-042]"
            ),
        );
    }
    // A row that keeps its name but no longer runs the check counts as removed.
    assert_eq!(
        mutated("ci", "\"--locked\", \"check\"", "\"--locked\", \"fetch\"").len(),
        1
    );
    assert_eq!(
        mutated(
            "ci",
            "action: Action::Tests",
            "action: Action::Cargo(&[\"test\"])"
        )
        .len(),
        1
    );
    assert_eq!(
        found(PR, CHECKS, "fn main() {}"),
        ["xtask/src/ci.rs:1: xtask/src/ci.rs defines no `const CHECKS` [QA-042]"]
    );
}
