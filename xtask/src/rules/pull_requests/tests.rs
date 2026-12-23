//! Each link of the QA-042 chain, removed in turn from fixtures that pass.

use super::{check, run};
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
fn the_whole_chain_passes() {
    covers!("QA-042");
    assert_eq!(found(PR, CHECKS, CI), Vec::<String>::new());
}

#[test]
fn removing_a_job_fails() {
    covers!("QA-042");
    assert_one(
        &mutated("pr", "    uses: ./.github/workflows/checks.yml\n", ""),
        ".github/workflows/pr.yml:8: no job calls `./.github/workflows/checks.yml` [QA-042]",
    );
    let found = mutated(
        "pr",
        "          languages: rust\n",
        "          languages: go\n",
    );
    assert_one(
        &found,
        ".github/workflows/pr.yml:8: no job runs CodeQL for Rust (`init` with `languages: rust`, \
         then `analyze`) [QA-042]",
    );
    assert_one(
        &mutated(
            "checks",
            "        run: cargo xtask ci --strict --part \"$XTASK_PARTS\"\n",
            "        run: cargo xtask ci\n",
        ),
        ".github/workflows/checks.yml:5: no job runs `cargo xtask ci --strict --part \"$XTASK_PARTS\"` [QA-042]",
    );
    assert_one(
        &mutated("pr", "    name: Required checks\n", "    name: done\n"),
        ".github/workflows/pr.yml:8: no job is named `Required checks`, the check branch \
         protection requires [QA-042]",
    );
}

#[test]
fn a_condition_that_could_skip_a_job_fails() {
    covers!("QA-042");
    assert_one(
        &mutated(
            "pr",
            "  checks:\n    permissions:",
            "  checks:\n    if: github.actor != 'x'\n    permissions:",
        ),
        ".github/workflows/pr.yml:10: the job `checks`, which calls \
         `./.github/workflows/checks.yml`, has an `if:` that could skip it [QA-042]",
    );
    assert_one(
        &mutated(
            "checks",
            "      - shell: bash\n",
            "      - shell: bash\n        if: github.event_name == 'push'\n",
        ),
        ".github/workflows/checks.yml:21: the step that runs `cargo xtask ci --strict --part \
         \"$XTASK_PARTS\"` has an `if:` that could skip it [QA-042]",
    );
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

#[test]
fn removing_an_operating_system_fails() {
    covers!("QA-042");
    let all = "static+tests+contracts+browser+desktop";
    for (entries, system) in [
        (
            String::from(
                "          - os: windows-2025\n            parts: static+tests+contracts\n          \
                 - os: windows-2025\n            parts: browser+desktop\n",
            ),
            "Windows",
        ),
        (
            format!("          - os: macos-15\n            parts: {all}\n"),
            "macOS",
        ),
        (
            format!("          - os: ubuntu-24.04\n            parts: {all}\n"),
            "Linux",
        ),
    ] {
        assert_one(
            &mutated("checks", &entries, ""),
            &format!(
                ".github/workflows/checks.yml:6: the job `ci`, which runs `cargo xtask ci \
                 --strict --part \"$XTASK_PARTS\"`, does not run on {system} [QA-042]"
            ),
        );
    }
}

#[test]
fn a_part_that_no_job_runs_on_a_system_fails() {
    covers!("QA-042");
    // The desktop row on Windows: the other jobs there still run, and so does every other system.
    assert_one(
        &mutated("checks", "parts: browser+desktop\n", "parts: browser\n"),
        ".github/workflows/checks.yml:6: the job `ci`: the check `desktop` (part `desktop`) is run \
         by 0 jobs on windows-2025, not by one [QA-042]",
    );
    // The lints and the scans, on macOS.
    let found = mutated(
        "checks",
        "macos-15\n            parts: static+",
        "macos-15\n            parts: ",
    );
    for row in ["dependencies", "secrets", "clippy"] {
        assert!(
            found
                .iter()
                .any(|problem| problem.contains(&format!("the check `{row}` (part `static`)"))),
            "{row}: {found:#?}"
        );
    }
}

#[test]
fn removing_a_needs_entry_fails() {
    covers!("QA-042");
    for (needs, missing) in [("needs: [checks]", "codeql"), ("needs: [codeql]", "checks")] {
        assert_one(
            &mutated("pr", "needs: [checks, codeql]", needs),
            &format!(
                ".github/workflows/pr.yml:20: `Required checks` (`required`) does not need \
                 `{missing}`, so a failure there would not block merging [QA-042]"
            ),
        );
    }
}

#[test]
fn every_pull_request_and_merge_queue_entry_triggers_it() {
    covers!("QA-042");
    assert_one(
        &mutated("pr", "  merge_group:\n    types: [checks_requested]\n", ""),
        ".github/workflows/pr.yml:2: the workflow does not run on `merge_group`, so a merge-queue \
         entry would merge unchecked [QA-042]",
    );
    assert_one(
        &mutated("pr", "branches: [main]", "branches: [release]"),
        ".github/workflows/pr.yml:4: `pull_request` is not filtered to `branches: [main]`, the \
         pull requests QA-042 is about [QA-042]",
    );
    assert_one(
        &mutated(
            "pr",
            "branches: [main]\n",
            "branches: [main]\n    paths: ['src/**']\n",
        ),
        ".github/workflows/pr.yml:5: `pull_request` has `paths`, which would skip the checks \
         for some pull requests [QA-042]",
    );
    let found = mutated(
        "pr",
        "  pull_request:\n    branches: [main]\n",
        "  push:\n    branches: [main]\n",
    );
    assert_one(
        &found,
        ".github/workflows/pr.yml:2: the workflow does not run on `pull_request` [QA-042]",
    );
}

#[test]
fn every_pull_request_runs_the_checks_qa_042_lists() {
    covers!("QA-042");
    let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
    assert_eq!(found, Vec::<String>::new());
}
