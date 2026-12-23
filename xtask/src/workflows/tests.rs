//! Each rule of `cargo xtask workflows` with a fixture that breaks it and one that passes, and
//! the tricks that could hide something from the check.

use super::{
    Pin, SCRIPTS, VERSION_PINS, check_action, check_nextest, check_version_pin, check_workflow,
    context_paths, exact, expressions,
};
use crate::yaml::{Node, Style, Value};
use firecraft_testkit::covers;

const CHECKOUT: &str = "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1";

/// A `main.yml` that follows every rule. The checkout is on line 20 and the script on line 32.
const MAIN: &str = r#"name: main
on:
  push:
    branches: [main]
permissions: {}
jobs:
  checks:
    permissions:
      contents: read
    uses: ./.github/workflows/checks.yml
    with:
      secrets-since: ${{ github.event.before }}
  codeql:
    runs-on: ubuntu-24.04
    timeout-minutes: 30
    permissions:
      contents: read
      security-events: write
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
        with:
          persist-credentials: false
      - uses: github/codeql-action/init@536ab0cf61cdc964bbc218ac93b5274e7c297b2c
        with:
          languages: rust
      - uses: github/codeql-action/analyze@536ab0cf61cdc964bbc218ac93b5274e7c297b2c
      - name: Show
        shell: bash
        env:
          REF: ${{ github.ref_name }}
        run: |
          echo "$REF"
  package:
    permissions:
      contents: read
    uses: ./.github/workflows/package.yml
    with:
      ref: ${{ github.sha }}
      upload: false
"#;

/// A `checks.yml` that follows every rule.
const CHECKS: &str = r#"name: checks
on:
  workflow_call:
    inputs:
      ref:
        type: string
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
    timeout-minutes: 60
    permissions:
      contents: read
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
        with:
          ref: ${{ inputs.ref }}
          persist-credentials: false
      - shell: bash
        env:
          XTASK_PARTS: ${{ matrix.parts }}
        run: cargo xtask ci --strict --part "$XTASK_PARTS"
      - if: always()
        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9
        with:
          path: |
            target/ci/part.json
            target/nextest/ci/junit.xml
            target/nextest/e2e/junit.xml
            target/nextest/web/junit.xml
            target/nextest/desktop/junit.xml
            target/nextest/keychain/junit.xml
  trace:
    needs: ci
    if: always()
    strategy:
      matrix:
        os: [windows-2025, macos-15, ubuntu-24.04]
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
    steps:
      - uses: actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333
        with:
          pattern: ci-report-${{ matrix.os }}-*
          path: target/parts
      - shell: bash
        env:
          XTASK_IMAGE: ${{ matrix.os }}
        run: cargo xtask ci --strict --part trace --of "$XTASK_IMAGE"
      - if: always()
        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9
        with:
          path: target/trace/
"#;

/// A `pr.yml` that follows every rule.
const PR: &str = r#"name: pr
on:
  pull_request:
    branches: [main]
  merge_group:
    types: [checks_requested]
permissions: {}
concurrency:
  group: pr-${{ github.event.pull_request.number || github.ref }}
jobs:
  checks:
    permissions:
      contents: read
    uses: ./.github/workflows/checks.yml
  codeql:
    runs-on: ubuntu-24.04
    timeout-minutes: 30
    permissions:
      contents: read
      security-events: write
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
    timeout-minutes: 5
    permissions: {}
    steps:
      - env:
          CHECKS: ${{ needs.checks.result }}
          CODEQL: ${{ needs.codeql.result }}
        run: test "$CHECKS" = success && test "$CODEQL" = success
"#;

/// A `nightly.yml` that follows every rule.
const NIGHTLY: &str = r#"on:
  schedule:
    - cron: "17 3 * * *"
  workflow_dispatch:
permissions: {}
jobs:
  advisories:
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
    steps:
      - run: cargo deny --locked check advisories
  fuzz:
    runs-on: ubuntu-24.04
    timeout-minutes: 45
    permissions:
      contents: read
    steps:
      - run: cargo fuzz run --fuzz-dir fuzz key_file
      - if: failure()
        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9
        with:
          name: fuzz-reproducers
          path: fuzz/artifacts/
  canary:
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
    steps:
      - run: cargo xtask canary
"#;

/// A `release.yml` that follows every rule.
const RELEASE: &str = r#"on:
  push:
    tags: ["v*.*.*"]
permissions: {}
jobs:
  verify-tag:
    runs-on: ubuntu-24.04
    timeout-minutes: 10
    permissions:
      contents: read
      actions: read
    env:
      TAG: ${{ github.ref_name }}
    steps:
      - run: echo "$TAG"
  checks:
    needs: verify-tag
    permissions:
      contents: read
    uses: ./.github/workflows/checks.yml
  package:
    needs: [verify-tag, checks]
    permissions:
      contents: read
    uses: ./.github/workflows/package.yml
    with:
      ref: ${{ needs.verify-tag.outputs.commit }}
      upload: true
  attest:
    needs: [verify-tag, package]
    runs-on: ubuntu-24.04
    timeout-minutes: 10
    permissions:
      contents: read
    steps:
      - run: cargo xtask package sums
  publish:
    needs: [verify-tag, checks, package, attest]
    runs-on: ubuntu-24.04
    timeout-minutes: 10
    environment: release
    permissions:
      contents: write
    steps:
      - env:
          GH_TOKEN: ${{ github.token }}
        run: |
          gh release create "$TAG" --draft --verify-tag \
            --notes-file notes.md release/*
"#;

/// A `package.yml` that follows every rule.
const PACKAGE: &str = r#"on:
  workflow_call:
    inputs:
      ref:
        type: string
        required: true
      upload:
        type: boolean
        required: true
permissions: {}
jobs:
  web:
    runs-on: ubuntu-24.04
    timeout-minutes: 30
    permissions:
      contents: read
    steps:
      - run: cargo xtask package web
      - run: cargo xtask package verify paths
      - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9
        with:
          name: package-web
          path: target/package/out/FireCraft-*
          retention-days: ${{ inputs.upload && 7 || 1 }}
"#;

/// The install action, reduced to one archive of each tool. The nextest hash is on line 18 and
/// the download on line 35.
const ACTION: &str = r#"name: Install
description: Installs tools.
inputs:
  tools:
    description: The tools.
    required: true
runs:
  using: composite
  steps:
    - shell: bash
      env:
        TOOLS: ${{ inputs.tools }}
      run: |
        for tool in $TOOLS; do
          case "$tool" in
            nextest)
              url=https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.154/cargo-nextest-0.9.154-x86_64-unknown-linux-gnu.tar.gz
              sha=4168dffaa1d41dd9490c7027e4f59fe654d0a139cebcc96bf418d42c7c4b0e31 ;;
            deny)
              url=https://github.com/EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-unknown-linux-musl.tar.gz
              sha=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c ;;
            trunk)
              url=https://github.com/trunk-rs/trunk/releases/download/v0.22.2/trunk-x86_64-unknown-linux-gnu.tar.gz
              sha=26fca8a9952e46cd7d8b8b9a2e2c1786c090fc14b8e10b6678ab4d0f9f1a385f ;;
            wasm-bindgen)
              url=https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-unknown-linux-musl.tar.gz
              sha=9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f ;;
            wasm-opt)
              url=https://github.com/WebAssembly/binaryen/releases/download/version_131/binaryen-version_131-x86_64-linux.tar.gz
              sha=b5bf1f0eaf17c63ee588ff7a5954dc8f6ce2c26989051c66f24dfe9ece3e46db ;;
            inno-setup)
              url=https://github.com/jrsoftware/issrc/releases/download/is-6_7_1/innosetup-6.7.1.exe
              sha=4d11e8050b6185e0d49bd9e8cc661a7a59f44959a621d31d11033124c4e8a7b0 ;;
            fuzz)
              url=https://github.com/rust-fuzz/cargo-fuzz/releases/download/0.13.2/cargo-fuzz-0.13.2-x86_64-unknown-linux-musl.tar.gz
              sha=0000000000000000000000000000000000000000000000000000000000000000 ;;
            llvm-cov)
              url=https://github.com/taiki-e/cargo-llvm-cov/releases/download/v0.9.4/cargo-llvm-cov-x86_64-unknown-linux-gnu.tar.gz
              sha=0000000000000000000000000000000000000000000000000000000000000000 ;;
          esac
          curl --proto '=https' --proto-redir '=https' --fail --location \
            --output "$tool.tar.gz" "$url"
          actual="$(sha256sum "$tool.tar.gz" | cut -d ' ' -f 1)"
          if [ "$actual" != "$sha" ]; then exit 1; fi
          tar -xzf "$tool.tar.gz"
        done
"#;

const ACTION_PATH: &str = ".github/actions/install-tools/action.yml";
const EMULATORS_PATH: &str = ".github/actions/install-emulators/action.yml";

/// The emulator action, reduced: a version variable, the CLI and one JAR per version, and Rosetta.
const EMULATORS: &str = r#"name: Emulators
description: Installs the emulators.
runs:
  using: composite
  steps:
    - shell: bash
      run: |
        version=15.26.0
        fetch() {
          curl --proto '=https' --proto-redir '=https' --location --output "$3.part" "$1"
          actual="$(sha256sum "$3.part" | cut -d ' ' -f 1)"
          if [ "$actual" != "$2" ]; then exit 1; fi
          mv "$3.part" "$3"
        }
        release=https://github.com/firebase/firebase-tools/releases/download/v$version
        cli_sha=d6eb340cb4f06dcf5a3015ff588d826ab3bdce75b25855a25866af182417afe7
        fetch "$release/firebase-tools-linux" "$cli_sha" bin/firebase
        jars=https://storage.googleapis.com/firebase-preview-drop/emulator
        fetch "$jars/cloud-firestore-emulator-v1.22.0.jar" \
          9b6498b7f62714d67f48f59b3818883cd682dbcd46b9f59511de81c97bb5166c \
          cache/cloud-firestore-emulator-v1.22.0.jar
        fetch "$jars/firebase-database-emulator-v4.11.2.jar" \
          b70d99344caf17c98b6f910fa8f6edf32a7c016cb1035e8915f70d38901eb97f \
          cache/firebase-database-emulator-v4.11.2.jar
        fetch "$jars/cloud-storage-rules-runtime-v1.1.3.jar" \
          0cd52db6f6271d62078f805220706377c849220b73bd68aa27078d977df9c900 \
          cache/cloud-storage-rules-runtime-v1.1.3.jar
    - if: runner.os == 'macOS'
      shell: bash
      run: |
        if ! arch -x86_64 /usr/bin/true; then
          sudo softwareupdate --install-rosetta --agree-to-license
        fi
"#;

fn workflow(name: &str, text: &str) -> Vec<String> {
    check_workflow(name, text)
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn action_at(path: &str, text: &str) -> Vec<String> {
    check_action(path, text)
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn action(text: &str) -> Vec<String> {
    action_at(ACTION_PATH, text)
}

/// `text` with `from` replaced by `to`, which must occur.
fn edit(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "the fixture lacks {from:?}");
    text.replacen(from, to, 1)
}

/// Asserts that some finding contains `needle` and names `requirement`.
fn assert_found(found: &[String], needle: &str, requirement: &str) {
    assert!(
        found
            .iter()
            .any(|message| message.contains(needle)
                && message.ends_with(&format!("[{requirement}]"))),
        "expected a finding with {needle:?} [{requirement}], found {found:#?}"
    );
}

#[test]
fn the_fixtures_follow_every_rule() {
    covers!("SEC-083", "QA-090", "QA-093");
    for (name, text) in [
        ("main.yml", MAIN),
        ("checks.yml", CHECKS),
        ("pr.yml", PR),
        ("nightly.yml", NIGHTLY),
        ("release.yml", RELEASE),
        ("package.yml", PACKAGE),
    ] {
        assert_eq!(workflow(name, text), Vec::<String>::new(), "{name}");
    }
    assert_eq!(action(ACTION), Vec::<String>::new());
    assert_eq!(action_at(EMULATORS_PATH, EMULATORS), Vec::<String>::new());
}

// Rule 1.

#[test]
fn every_action_is_pinned_by_a_full_commit_hash_of_an_allowed_owner() {
    covers!("SEC-083");
    let tag = edit(MAIN, CHECKOUT, "actions/checkout@v7");
    assert_found(
        &workflow("main.yml", &tag),
        ".github/workflows/main.yml:20: `uses: actions/checkout@v7` is refused",
        "SEC-083",
    );
    // A tag that looks like a hash but is 39 characters long.
    let short = edit(
        MAIN,
        CHECKOUT,
        "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b",
    );
    assert_found(
        &workflow("main.yml", &short),
        "exactly 40 lower-case",
        "SEC-083",
    );
    // Upper-case hexadecimal can name a branch or a tag rather than a commit.
    let upper = edit(
        MAIN,
        CHECKOUT,
        "actions/checkout@3D3C42E5AAC5BA805825DA76410C181273BA90B1",
    );
    assert_found(
        &workflow("main.yml", &upper),
        "exactly 40 lower-case",
        "SEC-083",
    );
    let owner = edit(
        MAIN,
        CHECKOUT,
        "someone/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
    );
    assert_found(&workflow("main.yml", &owner), "ALLOWED_OWNERS", "SEC-083");
    let docker = edit(MAIN, CHECKOUT, "docker://alpine:3");
    assert_found(
        &workflow("main.yml", &docker),
        "a Docker image is refused",
        "SEC-083",
    );
    let escape = edit(
        MAIN,
        "./.github/workflows/checks.yml",
        "./../other/checks.yml",
    );
    assert_found(
        &workflow("main.yml", &escape),
        "plain path inside",
        "SEC-083",
    );
}

#[test]
fn a_uses_inside_a_composite_action_is_checked_too() {
    covers!("SEC-083");
    let unpinned = edit(
        ACTION,
        "    - shell: bash\n",
        "    - uses: actions/setup-node@v4\n    - shell: bash\n",
    );
    assert_found(
        &action(&unpinned),
        "action.yml:10: `uses: actions/setup-node@v4` is refused",
        "SEC-083",
    );
    let docker = edit(ACTION, "using: composite", "using: docker");
    assert_found(&action(&docker), "only composite actions", "SEC-083");
}

// Rule 2.

#[test]
fn permissions_are_empty_at_the_top_and_stated_by_every_job() {
    covers!("SEC-083");
    let top = edit(
        MAIN,
        "permissions: {}\n",
        "permissions:\n  contents: read\n",
    );
    assert_found(&workflow("main.yml", &top), "must be `{}`", "SEC-083");
    let missing = edit(MAIN, "permissions: {}\n", "");
    assert_found(
        &workflow("main.yml", &missing),
        "no top-level `permissions: {}`",
        "SEC-083",
    );
    let job = edit(
        MAIN,
        "    permissions:\n      contents: read\n    uses:",
        "    uses:",
    );
    assert_found(
        &workflow("main.yml", &job),
        "main.yml:7: the job `checks` does not state its `permissions`",
        "SEC-083",
    );
}

#[test]
fn write_all_read_all_and_unlisted_grants_are_refused() {
    covers!("SEC-083");
    // `permissions` given as the string `write-all`.
    let write_all = edit(
        MAIN,
        "    permissions:\n      contents: read\n    uses:",
        "    permissions: write-all\n    uses:",
    );
    assert_found(
        &workflow("main.yml", &write_all),
        "`write-all` is refused",
        "SEC-083",
    );
    let read_all = edit(
        MAIN,
        "    permissions:\n      contents: read\n    uses:",
        "    permissions: read-all\n    uses:",
    );
    assert_found(
        &workflow("main.yml", &read_all),
        "`read-all` is refused",
        "SEC-083",
    );
    let write = edit(
        MAIN,
        "      contents: read\n    uses:",
        "      contents: write\n    uses:",
    );
    assert_found(
        &workflow("main.yml", &write),
        "main.yml:9: `contents: write` is not granted to the job `checks`",
        "SEC-083",
    );
    // The CodeQL grant belongs to the `codeql` job only.
    let moved = edit(MAIN, "  codeql:\n    runs-on", "  analysis:\n    runs-on");
    assert_found(
        &workflow("main.yml", &moved),
        "`security-events: write` is not granted to the job `analysis`",
        "SEC-083",
    );
    // `actions: read` belongs to `verify-tag` in the release workflow only.
    let actions = edit(
        CHECKS,
        "      contents: read\n    steps",
        "      contents: read\n      actions: read\n    steps",
    );
    assert_found(
        &workflow("checks.yml", &actions),
        "`actions: read` is not granted",
        "SEC-083",
    );
}

// Rule 3.

#[test]
fn each_workflow_has_exactly_the_triggers_of_its_table() {
    covers!("SEC-083", "QA-094");
    let target = edit(PR, "  pull_request:\n", "  pull_request_target:\n");
    let found = workflow("pr.yml", &target);
    assert_found(
        &found,
        "pr.yml:3: the trigger `pull_request_target` is refused",
        "SEC-083",
    );
    assert_found(
        &found,
        "`pull_request` that the TRIGGERS table gives",
        "QA-090",
    );
    let run = edit(
        NIGHTLY,
        "  workflow_dispatch:\n",
        "  workflow_run:\n    workflows: [pr]\n",
    );
    assert_found(
        &workflow("nightly.yml", &run),
        "`workflow_run` is refused",
        "SEC-083",
    );
    let extra = edit(MAIN, "on:\n", "on:\n  workflow_dispatch:\n");
    assert_found(
        &workflow("main.yml", &extra),
        "`workflow_dispatch` is not one",
        "QA-094",
    );
    let branch = edit(MAIN, "branches: [main]", "branches: [main, dev]");
    assert_found(
        &workflow("main.yml", &branch),
        "exactly `branches: [main]`",
        "QA-094",
    );
    let paths = edit(
        MAIN,
        "    branches: [main]\n",
        "    branches: [main]\n    paths: [src]\n",
    );
    assert_found(
        &workflow("main.yml", &paths),
        "may not have `paths`",
        "QA-094",
    );
    let tags = edit(RELEASE, "tags: [\"v*.*.*\"]", "tags: [\"*\"]");
    assert_found(
        &workflow("release.yml", &tags),
        "exactly `tags: [v*.*.*]`",
        "QA-094",
    );
    let unknown = workflow("deploy.yml", MAIN);
    assert_found(&unknown, "not in the TRIGGERS table", "QA-094");
}

// Rule 4.

#[test]
fn no_expression_appears_in_a_script() {
    covers!("SEC-083");
    let inline = edit(MAIN, "echo \"$REF\"", "echo \"${{ github.ref_name }}\"");
    assert_found(
        &workflow("main.yml", &inline),
        "main.yml:32: an expression `${{ … }}` in a `run:` script is refused",
        "SEC-083",
    );
    // Split across lines inside a block scalar.
    let split = edit(
        MAIN,
        "echo \"$REF\"",
        "echo \"$REF\"\n          echo ${{\n            github.sha }}",
    );
    assert_found(
        &workflow("main.yml", &split),
        "main.yml:33: an expression",
        "SEC-083",
    );
    // `run` given as a folded scalar.
    let folded = edit(
        MAIN,
        "run: |\n          echo \"$REF\"",
        "run: >\n          echo\n          ${{ github.sha }}",
    );
    assert_found(
        &workflow("main.yml", &folded),
        "in a `run:` script is refused",
        "SEC-083",
    );
    // And in a composite action.
    let composite = edit(
        ACTION,
        "for tool in $TOOLS; do",
        "for tool in ${{ inputs.tools }}; do",
    );
    assert_found(
        &action(&composite),
        "action.yml:14: an expression",
        "SEC-083",
    );
}

#[test]
fn text_an_outsider_chose_is_refused_outside_scripts_too() {
    covers!("SEC-083");
    let message = edit(
        MAIN,
        "${{ github.ref_name }}",
        "${{ github.event.head_commit.message }}",
    );
    assert_found(
        &workflow("main.yml", &message),
        "main.yml:30: `github.event.head_commit.message` at `jobs.codeql.steps[*].env.REF` is \
         refused",
        "SEC-083",
    );
    for expression in [
        "github.head_ref",
        "github['event']['pull_request']['title']",
        "GITHUB.EVENT.pull_request.body",
        "toJSON(github)",
        "github[format('{0}', 'event')]",
        "github.event.*.title",
    ] {
        let text = edit(MAIN, "github.ref_name", expression);
        let found = workflow("main.yml", &text);
        assert!(
            found.iter().any(|message| message.contains("is refused")),
            "{expression}: {found:#?}"
        );
    }
    // `if:` is an expression without `${{ }}`.
    let condition = edit(
        MAIN,
        "      - name: Show\n",
        "      - name: Show\n        if: github.head_ref == 'x'\n",
    );
    assert_found(
        &workflow("main.yml", &condition),
        "`github.head_ref` at `jobs.codeql.steps[*].if`",
        "SEC-083",
    );
    // The inputs of a manual run are refused; those of a reusable workflow are not (CHECKS).
    let dispatch = edit(
        NIGHTLY,
        "      - run: cargo",
        "      - env:\n          X: ${{ inputs.level }}\n        run: cargo",
    );
    assert_found(
        &workflow("nightly.yml", &dispatch),
        "`inputs.level`",
        "SEC-083",
    );
    // The exception table names one exact place: the title check of QA-102.
    let pr = edit(
        PR,
        "  required:\n",
        "  title:\n    runs-on: ubuntu-24.04\n    timeout-minutes: 5\n    permissions: {}\n    \
         steps:\n      - env:\n          XTASK_PR_TITLE: ${{ github.event.pull_request.title }}\n        \
         run: cargo xtask title\n  required:\n",
    );
    let pr = edit(
        &pr,
        "needs: [checks, codeql]",
        "needs: [checks, codeql, title]",
    );
    let pr = edit(
        &pr,
        "CODEQL: ${{ needs.codeql.result }}",
        "CODEQL: ${{ needs.codeql.result }}\n          TITLE: ${{ needs.title.result }}",
    );
    assert_eq!(workflow("pr.yml", &pr), Vec::<String>::new());
    let elsewhere = pr.replace("XTASK_PR_TITLE:", "OTHER:");
    assert_found(
        &workflow("pr.yml", &elsewhere),
        "`github.event.pull_request.title`",
        "SEC-083",
    );
}

#[test]
fn reads_the_expressions_and_paths_of_a_text() {
    covers!("SEC-083");
    let found = expressions("a ${{ x }} b ${{ format('}}', y) }} ${{ open");
    assert_eq!(
        found.iter().map(|(_, text)| *text).collect::<Vec<_>>(),
        [" x ", " format('}}', y) ", " open"]
    );
    let paths: Vec<String> =
        context_paths("needs.verify-tag.outputs['commit'] && always() && 'github.event'")
            .iter()
            .map(super::ContextPath::text)
            .collect();
    assert_eq!(paths, ["needs.verify-tag.outputs.commit"]);
}

// Rule 5.

#[test]
fn secrets_are_referenced_nowhere() {
    covers!("SEC-083");
    let read = edit(MAIN, "${{ github.ref_name }}", "${{ secrets.TOKEN }}");
    assert_found(
        &workflow("main.yml", &read),
        "`secrets.token` is refused",
        "SEC-083",
    );
    let inherit = edit(
        MAIN,
        "    with:\n      secrets-since",
        "    secrets: inherit\n    with:\n      secrets-since",
    );
    assert_found(
        &workflow("main.yml", &inherit),
        "main.yml:11: the key `secrets` is refused",
        "SEC-083",
    );
}

// Rule 6.

#[test]
fn no_cache_is_used() {
    covers!("SEC-083");
    for cache in [
        "actions/cache@0057852bfaa89a56745cba8c7296529d2fc39830",
        "actions/cache/restore@0057852bfaa89a56745cba8c7296529d2fc39830",
    ] {
        let text = edit(
            MAIN,
            "      - name: Show\n",
            &format!("      - uses: {cache}\n      - name: Show\n"),
        );
        assert_found(
            &workflow("main.yml", &text),
            "`actions/cache` is refused",
            "SEC-083",
        );
    }
    let input = edit(
        MAIN,
        "          languages: rust\n",
        "          languages: rust\n          cache: true\n",
    );
    assert_found(
        &workflow("main.yml", &input),
        "the `cache` input",
        "SEC-083",
    );
}

// Rule 7.

#[test]
fn checkout_does_not_keep_the_token() {
    covers!("SEC-083");
    let kept = edit(
        MAIN,
        "persist-credentials: false",
        "persist-credentials: true",
    );
    assert_found(
        &workflow("main.yml", &kept),
        "main.yml:22: `actions/checkout` must set",
        "SEC-083",
    );
    let quoted = edit(
        MAIN,
        "persist-credentials: false",
        "persist-credentials: 'false'",
    );
    assert_found(
        &workflow("main.yml", &quoted),
        "persist-credentials: false",
        "SEC-083",
    );
    let missing = edit(
        MAIN,
        "        with:\n          persist-credentials: false\n",
        "",
    );
    assert_found(
        &workflow("main.yml", &missing),
        "main.yml:20: `actions/checkout` must set",
        "SEC-083",
    );
}

// Rule 8.

#[test]
fn jobs_have_a_timeout_a_pinned_image_and_never_continue_on_error() {
    covers!("QA-070", "QA-091");
    let no_timeout = edit(MAIN, "    timeout-minutes: 30\n", "");
    assert_found(
        &workflow("main.yml", &no_timeout),
        "has no `timeout-minutes`",
        "QA-070",
    );
    let job = edit(
        MAIN,
        "    timeout-minutes: 30\n",
        "    timeout-minutes: 30\n    continue-on-error: true\n",
    );
    assert_found(
        &workflow("main.yml", &job),
        "main.yml:16: `continue-on-error` is refused",
        "QA-070",
    );
    let step = edit(
        MAIN,
        "      - name: Show\n",
        "      - name: Show\n        continue-on-error: false\n",
    );
    assert_found(
        &workflow("main.yml", &step),
        "`continue-on-error` is refused",
        "QA-070",
    );
    for label in ["ubuntu-latest", "self-hosted", "[self-hosted, linux]"] {
        let text = edit(MAIN, "runs-on: ubuntu-24.04", &format!("runs-on: {label}"));
        let found = workflow("main.yml", &text);
        assert!(
            found
                .iter()
                .any(|message| message.contains("runs-on") && message.ends_with("[QA-091]")),
            "{label}: {found:#?}"
        );
    }
    let matrix = edit(CHECKS, "macos-15", "macos-latest");
    assert_found(
        &workflow("checks.yml", &matrix),
        "`macos-latest` is not a pinned image",
        "QA-091",
    );
}

// Rule 9.

#[test]
fn the_shared_checks_run_the_local_checks_on_three_systems() {
    covers!("QA-091", "QA-093");
    let not_strict = edit(
        CHECKS,
        "cargo xtask ci --strict --part \"$XTASK_PARTS\"",
        "cargo xtask ci",
    );
    assert_found(
        &workflow("checks.yml", &not_strict),
        "no job runs `cargo xtask ci --strict --part \"$XTASK_PARTS\"`",
        "QA-093",
    );
    // Each entry of the matrix taken away leaves its checks unrun on its system, and so does a
    // part left out of an entry; a part spelled wrongly runs nothing.
    for (from, to, finding) in [
        (
            "          - os: windows-2025\n            parts: browser+desktop\n",
            "",
            "the check `web smoke` (part `browser`) is run by 0 jobs on windows-2025",
        ),
        (
            "          - os: macos-15\n            parts: static+tests+contracts+browser+desktop\n",
            "",
            "the check `clippy` (part `static`) is run by 0 jobs on macos-15",
        ),
        (
            "            parts: browser+desktop\n",
            "            parts: browser\n",
            "the check `desktop` (part `desktop`) is run by 0 jobs on windows-2025",
        ),
        (
            "            parts: browser+desktop\n",
            "            parts: browser+desktops\n",
            "`desktops` is not a part",
        ),
        (
            "            parts: browser+desktop\n",
            "            parts: browser+desktop+tests\n",
            "the check `tests` (part `tests`) is run by 2 jobs on windows-2025",
        ),
        (
            "            parts: browser+desktop\n",
            "            parts: browser+desktop+trace\n",
            "runs the part `trace` beside the parts",
        ),
    ] {
        let found = workflow("checks.yml", &edit(CHECKS, from, to));
        assert_found(&found, finding, "QA-091");
    }
}

#[test]
fn the_trace_waits_for_every_part_and_cannot_be_skipped() {
    covers!("QA-030", "QA-091", "QA-093");
    let command = "cargo xtask ci --strict --part trace --of \"$XTASK_IMAGE\"";
    for (from, to, finding, requirement) in [
        (
            "    needs: ci\n",
            "",
            "does not need the job whose reports it reads",
            "QA-030",
        ),
        (
            "    if: always()\n",
            "",
            "it must fail, not be skipped",
            "QA-030",
        ),
        (
            "    if: always()\n",
            "    if: success()\n",
            "it must fail, not be skipped",
            "QA-030",
        ),
        (
            "        os: [windows-2025, macos-15, ubuntu-24.04]\n",
            "        os: [windows-2025, ubuntu-24.04]\n",
            "does not judge macos-15",
            "QA-091",
        ),
        (
            "--of \"$XTASK_IMAGE\"\n",
            "--of \"$XTASK_IMAGE\" || true\n",
            "which requires every check of every part",
            "QA-030",
        ),
        (
            "          XTASK_IMAGE: ${{ matrix.os }}\n",
            "          XTASK_IMAGE: ubuntu-24.04\n",
            "must set `XTASK_IMAGE` to its matrix entry's value",
            "QA-093",
        ),
        (
            "          XTASK_PARTS: ${{ matrix.parts }}\n",
            "          XTASK_PARTS: static\n",
            "must set `XTASK_PARTS` to its matrix entry's value",
            "QA-093",
        ),
        (
            "actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333",
            "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
            "nothing is downloaded before",
            "QA-030",
        ),
        (
            "          path: target/trace/\n",
            "          path: target/\n",
            "does not upload target/trace/",
            "QA-030",
        ),
    ] {
        let found = workflow("checks.yml", &edit(CHECKS, from, to));
        assert_found(&found, finding, requirement);
    }
    let skipped = edit(
        CHECKS,
        &format!("        run: {command}\n"),
        &format!("        if: false\n        run: {command}\n"),
    );
    assert_found(
        &workflow("checks.yml", &skipped),
        "has an `if:` that could skip it",
        "QA-093",
    );
}

#[test]
fn every_test_runs_inside_xtask_and_every_report_of_the_gate_is_uploaded() {
    covers!("QA-030", "QA-093");
    // A test step after the gate is never seen by the trace.
    let step_after = edit(
        CHECKS,
        "      - if: always()",
        "      - shell: bash\n        run: cargo nextest run --package firecraft --profile e2e\n      - if: always()",
    );
    assert_found(
        &workflow("checks.yml", &step_after),
        "this script is not one of CHECKS_SCRIPTS",
        "QA-030",
    );
    for report in [
        "target/nextest/ci/junit.xml",
        "target/nextest/e2e/junit.xml",
        "target/nextest/web/junit.xml",
        "target/nextest/desktop/junit.xml",
        "target/nextest/keychain/junit.xml",
        "target/ci/part.json",
    ] {
        let missing = edit(CHECKS, &format!("            {report}\n"), "");
        assert_found(
            &workflow("checks.yml", &missing),
            &format!("does not upload {report}, which it writes"),
            "QA-030",
        );
    }
    let only_on_success = edit(CHECKS, "      - if: always()\n        uses", "      - uses");
    assert_found(
        &workflow("checks.yml", &only_on_success),
        "must be uploaded with `if: always()`",
        "QA-030",
    );
    // `cargo xtask wasm smoke` runs nextest inside xtask, and is allowed, in a step of its own.
    let smoke = edit(
        CHECKS,
        "      - if: always()",
        "      - shell: bash\n        run: xvfb-run -a cargo xtask wasm smoke --browser firefox\n      - if: always()",
    );
    assert_eq!(workflow("checks.yml", &smoke), Vec::<String>::new());
}

/// `CHECKS` with the gate step's script replaced by `script` (a block scalar when it has more
/// than one line).
fn gate_script(script: &str) -> String {
    let run = if script.contains('\n') {
        let indented: Vec<String> = script
            .lines()
            .map(|line| format!("          {line}"))
            .collect();
        format!("run: |\n{}", indented.join("\n"))
    } else {
        format!("run: {script}")
    };
    edit(
        CHECKS,
        "run: cargo xtask ci --strict --part \"$XTASK_PARTS\"",
        &run,
    )
}

#[test]
fn the_gate_step_cannot_be_neutralised() {
    covers!("QA-093", "QA-030");
    // Each of these discarded the gate's exit status, skipped it or
    // uploaded nothing it wrote, and passed.
    let gate = "cargo xtask ci --strict --part \"$XTASK_PARTS\"";
    for script in [
        format!("{gate} || true"),
        format!("{gate} --fail-fast; exit 0"),
        format!("{gate} & wait"),
        format!("{gate}\nexit 0"),
        format!("true\n{gate}"),
        // Unquoted, an empty value would leave `--part` without one.
        String::from("cargo xtask ci --strict --part $XTASK_PARTS"),
        String::from("cargo xtask ci --strict --part tests"),
    ] {
        let found = workflow("checks.yml", &gate_script(&script));
        assert_found(&found, &format!("no job runs `{gate}`"), "QA-093");
    }
    let skipped = edit(
        CHECKS,
        "      - shell: bash\n        env:\n          XTASK_PARTS",
        "      - shell: bash\n        if: false\n        env:\n          XTASK_PARTS",
    );
    assert_found(
        &workflow("checks.yml", &skipped),
        "the step that runs `cargo xtask ci --strict --part \"$XTASK_PARTS\"` has an `if:`",
        "QA-093",
    );
    let job_skipped = edit(
        CHECKS,
        "    timeout-minutes: 60\n",
        "    timeout-minutes: 60\n    if: false\n",
    );
    assert_found(
        &workflow("checks.yml", &job_skipped),
        "the job that runs `cargo xtask ci --strict --part \"$XTASK_PARTS\"` has an `if:`",
        "QA-093",
    );
    // The upload moved before the gate holds none of its reports.
    let step = concat!(
        "      - shell: bash\n        env:\n          XTASK_PARTS: ${{ matrix.parts }}\n",
        "        run: cargo xtask ci --strict --part \"$XTASK_PARTS\"\n"
    );
    let upload_first = edit(
        &edit(CHECKS, step, ""),
        "  trace:\n",
        &format!("{step}  trace:\n"),
    );
    let found = workflow("checks.yml", &upload_first);
    assert_found(
        &found,
        "uploaded before `cargo xtask ci --strict --part \"$XTASK_PARTS\"` runs",
        "QA-030",
    );
    // An exclusion cancels a listed report.
    let excluded = edit(
        CHECKS,
        "            target/ci/part.json\n",
        "            target/ci/part.json\n            !target/nextest/**\n",
    );
    assert_found(
        &workflow("checks.yml", &excluded),
        "has a `!` exclusion",
        "QA-030",
    );
    // No upload at all.
    let (before, after) = CHECKS.split_once("      - if: always()").unwrap();
    let (_, trace) = after.split_once("  trace:\n").unwrap();
    assert_found(
        &workflow("checks.yml", &format!("{before}  trace:\n{trace}")),
        "uploads no report",
        "QA-030",
    );
}

#[test]
fn every_script_of_the_checks_is_on_the_allow_list() {
    covers!("QA-030", "QA-093");
    // A deny-list let each of these run tests outside xtask.
    for script in [
        "cargo  nextest run",
        "cargo +stable test",
        "RUST_LOG=1 cargo test",
        "cd x && cargo test",
        "bash -c 'cargo test'",
        "cargo t",
        "cargo\ttest",
        "cargo \\\n  test",
        "cargo-nextest nextest run",
        "./scripts/t.sh",
        "cargo xtask e2e",
        "cargo xtask ci",
        "cargo xtask wasm smoke --browser firefox",
        "xvfb-run -a cargo xtask wasm smoke --browser firefox -- --retries 3",
        "cargo xtask wasm smoke --browser safari --test-threads 4",
        "sudo safaridriver --enable",
    ] {
        let text = edit(
            CHECKS,
            "      - if: always()",
            &format!(
                "      - shell: bash\n        run: |\n          {}\n      - if: always()",
                script.replace('\n', "\n          ")
            ),
        );
        assert_found(
            &workflow("checks.yml", &text),
            "this script is not one of CHECKS_SCRIPTS",
            "QA-030",
        );
    }
    // A folded script joins its lines into one, which is not on the list either.
    let folded = edit(
        CHECKS,
        "      - if: always()",
        "      - shell: bash\n        run: >\n          rustup toolchain install\n          rustc --version\n          cargo --version\n      - if: always()",
    );
    assert_found(
        &workflow("checks.yml", &folded),
        "this script is not one of CHECKS_SCRIPTS",
        "QA-030",
    );
    // Every script on the list passes, in a step of its own.
    for script in super::CHECKS_SCRIPTS {
        let text = edit(
            CHECKS,
            "      - if: always()",
            &format!(
                "      - shell: bash\n        run: |\n          {}\n      - if: always()",
                script.replace('\n', "\n          ")
            ),
        );
        if *script == super::TRACE_COMMAND {
            // On the list, but not in a job that itself runs a part.
            let found = workflow("checks.yml", &text);
            assert_found(&found, "does not need the job whose reports", "QA-030");
            assert!(!found.iter().any(|found| found.contains("CHECKS_SCRIPTS")));
            continue;
        }
        assert_eq!(
            workflow("checks.yml", &text),
            Vec::<String>::new(),
            "{script}"
        );
    }
    // Another shell, a default shell or directory, or a working directory, could change what a
    // listed script runs.
    let pwsh = edit(CHECKS, "      - shell: bash\n", "      - shell: pwsh\n");
    assert_found(&workflow("checks.yml", &pwsh), "`shell: bash`", "QA-030");
    let no_shell = edit(CHECKS, "      - shell: bash\n        env", "      - env");
    assert_found(
        &workflow("checks.yml", &no_shell),
        "`shell: bash`",
        "QA-030",
    );
    let defaults = edit(
        CHECKS,
        "permissions: {}\n",
        "permissions: {}\ndefaults:\n  run:\n    shell: pwsh\n",
    );
    assert_found(
        &workflow("checks.yml", &defaults),
        "`defaults` is refused",
        "QA-030",
    );
    let moved = edit(
        CHECKS,
        "      - shell: bash\n",
        "      - shell: bash\n        working-directory: other\n",
    );
    assert_found(
        &workflow("checks.yml", &moved),
        "`working-directory` is refused",
        "QA-030",
    );
    // A variable can turn a listed command into another one.
    // (where, and the indentation of a key there)
    for (at, indent) in [
        ("    timeout-minutes: 60\n", "    "),
        ("          persist-credentials: false\n", "        "),
        ("permissions: {}\n", ""),
    ] {
        let text = edit(
            CHECKS,
            at,
            &format!("{at}{indent}env:\n{indent}  CARGO_ALIAS_XTASK: test\n"),
        );
        assert_found(
            &workflow("checks.yml", &text),
            "the variable `CARGO_ALIAS_XTASK` is not one of CHECKS_ENV",
            "QA-030",
        );
    }
    let allowed = edit(
        CHECKS,
        "    timeout-minutes: 60\n",
        "    timeout-minutes: 60\n    env:\n      RUST_BACKTRACE: \"1\"\n",
    );
    assert_eq!(workflow("checks.yml", &allowed), Vec::<String>::new());
}

#[test]
fn an_action_starts_cargo_only_on_a_line_of_its_list() {
    covers!("QA-030", "SEC-081");
    let shown = "        for tool in $TOOLS; do\n          case \"$tool\" in\n            nextest) cargo nextest --version ;;\n            deny) cargo deny --version ;;\n          esac\n        done\n";
    let script_end = "          tar -xzf \"$tool.tar.gz\"\n        done\n";
    let listed = edit(ACTION, script_end, &format!("{script_end}{shown}"));
    assert_eq!(action(&listed), Vec::<String>::new());
    for line in [
        "cargo nextest run --workspace",
        "\"$HOME/.cargo/bin/cargo\" test",
        "cargo.exe test",
        "\"$bin/cargo-nextest\" nextest run",
        "x=1; cargo t",
        "(cargo test)",
        "c\"ar\"go test",
        "cargo \\",
    ] {
        let text = edit(ACTION, script_end, &format!("{script_end}        {line}\n"));
        assert_found(
            &action(&text),
            "a composite action starts cargo here",
            "QA-030",
        );
    }
    // The listed lines belong to their own action only, and a comment starts nothing.
    let elsewhere = edit(
        EMULATORS,
        "        version=15.26.0\n",
        "        version=15.26.0\n        nextest) cargo nextest --version ;;\n        # cargo test is not run here\n",
    );
    let found = action_at(EMULATORS_PATH, &elsewhere);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_found(&found, "a composite action starts cargo here", "QA-030");
}

#[test]
fn pr_and_main_call_the_checks_and_codeql_for_rust() {
    covers!("SEC-088", "QA-093");
    let no_call = edit(
        MAIN,
        "uses: ./.github/workflows/checks.yml",
        "uses: ./.github/workflows/other.yml",
    );
    assert_found(
        &workflow("main.yml", &no_call),
        "no job calls the shared checks",
        "QA-093",
    );
    let python = edit(MAIN, "languages: rust", "languages: python");
    assert_found(&workflow("main.yml", &python), "CodeQL for Rust", "SEC-088");
    let no_analyze = edit(
        PR,
        "      - uses: github/codeql-action/analyze@536ab0cf61cdc964bbc218ac93b5274e7c297b2c\n",
        "",
    );
    assert_found(
        &workflow("pr.yml", &no_analyze),
        "CodeQL for Rust",
        "SEC-088",
    );
}

#[test]
fn the_required_job_needs_every_job_and_reads_each_result() {
    covers!("QA-090");
    let missing = edit(PR, "needs: [checks, codeql]", "needs: [checks]");
    assert_found(
        &workflow("pr.yml", &missing),
        "does not need the job `codeql`",
        "QA-090",
    );
    let skipped = edit(PR, "    if: always()\n", "");
    assert_found(&workflow("pr.yml", &skipped), "`if: always()`", "QA-090");
    let unread = edit(PR, "          CODEQL: ${{ needs.codeql.result }}\n", "");
    assert_found(
        &workflow("pr.yml", &unread),
        "does not read `needs.codeql.result`",
        "QA-090",
    );
    let unnamed = edit(PR, "name: Required checks", "name: required");
    assert_found(
        &workflow("pr.yml", &unnamed),
        "named `Required checks`",
        "QA-090",
    );
}

#[test]
fn nightly_runs_the_fuzz_targets_and_uploads_their_reproducers() {
    covers!("QA-090", "QA-045");
    assert!(workflow("nightly.yml", NIGHTLY).is_empty());
    let no_run = edit(
        NIGHTLY,
        "cargo fuzz run --fuzz-dir fuzz key_file",
        "cargo fuzz build --fuzz-dir fuzz",
    );
    assert_found(
        &workflow("nightly.yml", &no_run),
        "no job runs the fuzz targets",
        "QA-045",
    );
    let not_cargo = edit(
        NIGHTLY,
        "cargo fuzz run --fuzz-dir fuzz key_file",
        "echo cargo fuzz run",
    );
    assert_found(
        &workflow("nightly.yml", &not_cargo),
        "no job runs the fuzz targets",
        "QA-045",
    );
    let elsewhere = edit(NIGHTLY, "path: fuzz/artifacts/", "path: fuzz/corpus/");
    assert_found(
        &workflow("nightly.yml", &elsewhere),
        "does not upload `fuzz/artifacts/`",
        "QA-045",
    );
    let real = workflow("nightly.yml", REAL_NIGHTLY);
    assert!(
        !real.iter().any(|finding| finding.contains("QA-045")),
        "{real:?}"
    );
}

#[test]
fn nightly_runs_the_cross_origin_canary() {
    covers!("QA-053");
    assert!(workflow("nightly.yml", NIGHTLY).is_empty());
    for changed in ["cargo xtask canary --list", "echo cargo xtask canary"] {
        let not_sent = edit(
            NIGHTLY,
            "run: cargo xtask canary",
            &format!("run: {changed}"),
        );
        assert_found(
            &workflow("nightly.yml", &not_sent),
            "no job runs `cargo xtask canary`",
            "QA-053",
        );
    }
    let real = workflow("nightly.yml", REAL_NIGHTLY);
    assert!(
        !real.iter().any(|finding| finding.contains("QA-053")),
        "{real:?}"
    );
}

#[test]
fn nightly_checks_advisories_and_release_waits_for_approval() {
    covers!("SEC-080", "REL-041");
    let no_deny = edit(
        NIGHTLY,
        "cargo deny --locked check advisories",
        "cargo deny check bans",
    );
    assert_found(&workflow("nightly.yml", &no_deny), "advisories", "SEC-080");
    let no_schedule = edit(NIGHTLY, "  schedule:\n    - cron: \"17 3 * * *\"\n", "");
    assert_found(
        &workflow("nightly.yml", &no_schedule),
        "`schedule`",
        "QA-090",
    );
    let ungated = edit(
        RELEASE,
        "needs: [verify-tag, checks, package, attest]",
        "needs: [checks, package, attest]",
    );
    assert_found(
        &workflow("release.yml", &ungated),
        "does not need `verify-tag`",
        "REL-041",
    );
    let unapproved = edit(RELEASE, "    environment: release\n", "");
    assert_found(
        &workflow("release.yml", &unapproved),
        "`release` environment",
        "REL-041",
    );
}

// Rule 10.

#[test]
fn the_install_action_downloads_pinned_archives_over_https_only() {
    covers!("SEC-081", "QA-094");
    let short = edit(
        ACTION,
        "sha=4168dffaa1d41dd9490c7027e4f59fe654d0a139cebcc96bf418d42c7c4b0e31",
        "sha=4168dffa",
    );
    assert_found(
        &action(&short),
        "action.yml:18: a recorded hash must be a SHA-256",
        "SEC-081",
    );
    let upper = ACTION.replace(
        "4168dffaa1d41dd9490c7027e4f59fe654d0a139cebcc96bf418d42c7c4b0e31",
        "4168DFFAA1D41DD9490C7027E4F59FE654D0A139CEBCC96BF418D42C7C4B0E31",
    );
    assert_found(&action(&upper), "a recorded hash must be", "SEC-081");
    let http = edit(
        ACTION,
        "url=https://github.com/nextest-rs",
        "url=http://github.com/nextest-rs",
    );
    assert_found(&action(&http), "plain HTTP", "SEC-081");
    let elsewhere = edit(
        ACTION,
        "https://github.com/nextest-rs/nextest/releases/download",
        "https://example.com/nextest/releases/download",
    );
    assert_found(
        &action(&elsewhere),
        "is not a place that DOWNLOADS",
        "SEC-081",
    );
    let redirect = edit(ACTION, " --proto-redir '=https'", "");
    assert_found(
        &action(&redirect),
        "action.yml:41: `curl` must pass",
        "SEC-081",
    );
    let version = ACTION.replace("0.22.3", "0.22.4");
    let found = action(&version);
    assert_found(&found, "the version 0.22.4 is not one", "QA-094");
    assert_found(&found, "expects `0.22.3` in this action", "QA-094");
    let unchecked = edit(
        ACTION,
        "          if [ \"$actual\" != \"$sha\" ]; then exit 1; fi\n",
        "",
    );
    assert_found(&action(&unchecked), "not followed by a SHA-256", "SEC-081");
    let early = edit(
        ACTION,
        "          actual=",
        "          tar -xzf \"$tool.tar.gz\"\n          actual=",
    );
    assert_found(
        &action(&early),
        "action.yml:43: a downloaded file is used before",
        "SEC-081",
    );
    let unlisted = action_at(".github/actions/other/action.yml", ACTION);
    assert_found(&unlisted, "does not list what it may download", "SEC-081");
}

#[test]
fn the_emulator_action_downloads_its_pinned_versions_and_runs_one_sudo_command() {
    covers!("SEC-081", "SEC-083", "QA-094");
    let jar = EMULATORS.replace("v1.22.0", "v1.23.0");
    assert_found(
        &action_at(EMULATORS_PATH, &jar),
        "the version 1.23.0 is not one",
        "QA-094",
    );
    let bucket = edit(
        EMULATORS,
        "storage.googleapis.com/firebase-preview-drop",
        "storage.googleapis.com/someone-else",
    );
    assert_found(
        &action_at(EMULATORS_PATH, &bucket),
        "is not a place that DOWNLOADS",
        "SEC-081",
    );
    let hash = edit(
        EMULATORS,
        "9b6498b7f62714d67f48f59b3818883cd682dbcd46b9f59511de81c97bb5166c",
        "9b6498b7f62714d67f48f59b3818883cd682dbcd46b9f59511de81c97bb516",
    );
    assert_found(
        &action_at(EMULATORS_PATH, &hash),
        "action.yml:20: a recorded hash must be",
        "SEC-081",
    );
    let sudo = edit(
        EMULATORS,
        "--agree-to-license",
        "--agree-to-license && sudo rm -rf /tmp/x",
    );
    assert_found(
        &action_at(EMULATORS_PATH, &sudo),
        "action.yml:32: `sudo` is refused here",
        "SEC-083",
    );
    // The same command is not allowed in another file.
    let other = action_at(
        ACTION_PATH,
        &edit(
            ACTION,
            "        done\n",
            "        done\n        sudo softwareupdate --install-rosetta --agree-to-license\n",
        ),
    );
    assert_found(&other, "`sudo` is refused here", "SEC-083");
}

#[test]
fn the_action_and_the_harness_pin_the_same_cli_version() {
    covers!("QA-094");
    let pin = VERSION_PINS.first().unwrap();
    let source = "/// The version.\npub const FIREBASE_CLI_VERSION: &str = \"15.26.0\";\n";
    assert_eq!(check_version_pin(pin, EMULATORS, source), Vec::new());
    let moved = source.replace("15.26.0", "15.27.0");
    let found: Vec<String> = check_version_pin(pin, EMULATORS, &moved)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_found(
        &found,
        "action.yml:8: `version=15.26.0` differs from FIREBASE_CLI_VERSION = \"15.27.0\"",
        "QA-094",
    );
    let gone = check_version_pin(pin, EMULATORS, "pub const OTHER: &str = \"1\";\n");
    assert_eq!(gone.len(), 1);
}

// Rule 11.

#[test]
fn no_nextest_profile_retries() {
    covers!("QA-070");
    let good = format!(
        "[profile.ci]\nfail-fast = false\nretries = 0\ndefault-filter = \"{CI_FILTER}\"\n\n\
         [profile.ci.junit]\npath = \"junit.xml\"\n"
    );
    let good = good.as_str();
    assert_eq!(check_nextest("nextest.toml", good), Vec::new());
    let retried = good.replace("retries = 0", "retries = 2");
    let found = check_nextest("nextest.toml", &retried);
    assert_eq!(found.len(), 1);
    assert!(
        found[0]
            .to_string()
            .starts_with("nextest.toml:3: the profile `ci` retries tests")
    );
    let missing = format!("{good}[profile.web]\nfail-fast = false\n");
    let found = check_nextest("nextest.toml", &missing);
    assert_eq!(found.len(), 1);
    assert!(
        found[0]
            .to_string()
            .starts_with("nextest.toml:8: the profile `web` does not state")
    );
    let table = good.replace(
        "retries = 0",
        "retries = { backoff = \"fixed\", count = 3 }",
    );
    assert_eq!(check_nextest("nextest.toml", &table).len(), 1);
    let overridden = format!("{good}[[profile.ci.overrides]]\nfilter = \"all()\"\nretries = 1\n");
    assert_eq!(check_nextest("nextest.toml", &overridden).len(), 1);
}

/// The `ci` profile's filter, restated: every binary but the emulator tests, the web smoke tests,
/// the desktop self-test and the contract tests of the keychain row (the keychain's and the drive
/// letters').
const CI_FILTER: &str = "not ((package(firecraft-testkit) & binary(emulators)) | \
                         (package(firecraft-testkit) & binary(web)) | \
                         (package(firecraft) & binary(self_test)) | \
                         (package(firecraft-platform-native) & binary(keychain)) | \
                         (package(firecraft-platform-native) & binary(drives)))";

#[test]
fn the_ci_profile_leaves_out_exactly_the_binaries_whose_tests_must_be_ignored() {
    covers!("QA-030");
    assert_eq!(crate::trace::ci_default_filter(), CI_FILTER);
    let good = format!("[profile.ci]\nretries = 0\ndefault-filter = \"{CI_FILTER}\"\n");
    assert_eq!(check_nextest("nextest.toml", &good), Vec::new());
    // A filter that leaves out one binary more, or one fewer, or none at all.
    for filter in [
        CI_FILTER.replace(
            "binary(web))",
            "binary(web)) | (package(firecraft) & binary(gui))",
        ),
        CI_FILTER.replace(" | (package(firecraft) & binary(self_test))", ""),
        String::from("all()"),
    ] {
        let text = format!("[profile.ci]\nretries = 0\ndefault-filter = \"{filter}\"\n");
        let found: Vec<String> = check_nextest("nextest.toml", &text)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(found.len(), 1, "{filter}: {found:?}");
        assert!(
            found[0].starts_with("nextest.toml:1: the `ci` profile must have `default-filter")
                && found[0].ends_with("[QA-030]"),
            "{found:?}"
        );
    }
    let unfiltered = "[profile.ci]\nretries = 0\n";
    assert_eq!(check_nextest("nextest.toml", unfiltered).len(), 1);
    // The profile that coverage is measured with runs the same tests.
    let measured =
        format!("{good}\n[profile.coverage]\nretries = 0\ndefault-filter = \"{CI_FILTER}\"\n");
    assert_eq!(check_nextest("nextest.toml", &measured), Vec::new());
    let narrowed = measured.replace(
        &format!("[profile.coverage]\nretries = 0\ndefault-filter = \"{CI_FILTER}\""),
        "[profile.coverage]\nretries = 0\ndefault-filter = \"package(firecraft-model)\"",
    );
    let found: Vec<String> = check_nextest("nextest.toml", &narrowed)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("nextest.toml:5: the `coverage` profile must have `default-filter"),
        "{found:?}"
    );
}

// The tricks of YAML.

#[test]
fn an_anchor_or_merge_key_cannot_inject_a_step() {
    covers!("SEC-083");
    let anchored = edit(
        MAIN,
        "      - name: Show\n",
        "      - &bad\n        run: echo hi\n      - *bad\n      - name: Show\n",
    );
    assert_found(
        &workflow("main.yml", &anchored),
        "main.yml:27: an anchor (`&name`) is refused",
        "SEC-083",
    );
    let merged = edit(
        MAIN,
        "      - name: Show\n",
        "      - <<: {run: \"echo hi\"}\n        name: Merged\n      - name: Show\n",
    );
    assert_found(
        &workflow("main.yml", &merged),
        "main.yml:27: a merge key (`<<`) is refused",
        "SEC-083",
    );
}

#[test]
fn a_duplicate_key_tag_or_second_document_cannot_hide_a_setting() {
    covers!("SEC-083");
    let twice = edit(
        MAIN,
        "          persist-credentials: false\n",
        "          persist-credentials: false\n          persist-credentials: true\n",
    );
    assert_found(
        &workflow("main.yml", &twice),
        "main.yml:23: the key `persist-credentials` is given twice",
        "SEC-083",
    );
    let second = format!("{MAIN}---\njobs:\n  x:\n    runs-on: ubuntu-latest\n");
    assert_found(
        &workflow("main.yml", &second),
        "a second YAML document",
        "SEC-083",
    );
    let tagged = edit(
        MAIN,
        "persist-credentials: false",
        "persist-credentials: !!bool false",
    );
    assert_found(&workflow("main.yml", &tagged), "a tag", "SEC-083");
}

// Rule 12.

#[test]
fn only_main_and_release_package_and_only_a_release_keeps_the_artifacts_a_week() {
    covers!("SEC-084", "REL-010");
    let call = "  package:\n    permissions:\n      contents: read\n    uses: ./.github/workflows/package.yml\n    with:\n      upload: true\n";
    let pr = format!("{PR}{call}");
    assert_found(
        &workflow("pr.yml", &pr),
        "the job `package` calls `./.github/workflows/package.yml`, which only the workflows on \
         PACKAGE_CALLERS",
        "SEC-084",
    );
    let kept = edit(MAIN, "upload: false", "upload: true");
    assert_found(
        &workflow("main.yml", &kept),
        "must call `./.github/workflows/package.yml` with `upload: false`",
        "SEC-084",
    );
    let unpackaged = edit(MAIN, "    uses: ./.github/workflows/package.yml\n", "");
    assert_found(
        &workflow("main.yml", &unpackaged),
        "exactly one job must call",
        "SEC-084",
    );
    let twice = format!("{RELEASE}{}", call.replace("  package:", "  again:"));
    assert_found(
        &workflow("release.yml", &twice),
        "exactly one job must call",
        "SEC-084",
    );
    let dropped = edit(RELEASE, "upload: true", "upload: false");
    assert_found(
        &workflow("release.yml", &dropped),
        "with `upload: true`",
        "SEC-084",
    );
}

#[test]
fn the_packaging_workflow_uploads_its_checked_output_for_as_long_as_asked() {
    covers!("SEC-084", "SEC-089", "REL-010");
    // Kept a week by a dry run too, or skipped by a condition.
    for (from, to) in [
        ("${{ inputs.upload && 7 || 1 }}", "7"),
        (
            "      - uses: actions/upload-artifact",
            "      - if: inputs.upload\n        uses: actions/upload-artifact",
        ),
    ] {
        let changed = edit(PACKAGE, from, to);
        assert_found(
            &workflow("package.yml", &changed),
            "an upload in `package.yml` has no `if:` and exactly `retention-days: ${{ inputs.upload \
             && 7 || 1 }}`",
            "SEC-084",
        );
    }
    for path in [
        "target/release/firecraft",
        "target/package/out/../../x",
        "./target/package/out/",
    ] {
        let elsewhere = edit(PACKAGE, "target/package/out/FireCraft-*", path);
        assert_found(
            &workflow("package.yml", &elsewhere),
            "takes files from `target/package/out/` only",
            "SEC-084",
        );
    }
    let unscanned = edit(
        PACKAGE,
        "      - run: cargo xtask package verify paths\n",
        "",
    );
    assert_found(
        &workflow("package.yml", &unscanned),
        "uploads artifacts without running `cargo xtask package verify paths`",
        "SEC-089",
    );
    let defaulted = edit(
        PACKAGE,
        "        type: boolean\n        required: true\n",
        "        type: boolean\n        required: false\n        default: true\n",
    );
    assert_found(
        &workflow("package.yml", &defaulted),
        "the input `upload` must be `type: boolean` and `required: true`",
        "SEC-084",
    );
    let text = edit(PACKAGE, "type: boolean", "type: string");
    assert_found(
        &workflow("package.yml", &text),
        "`type: boolean`",
        "SEC-084",
    );
    let nothing = edit(
        PACKAGE,
        "      - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9\n        with:\n          name: package-web\n          path: target/package/out/FireCraft-*\n          retention-days: ${{ inputs.upload && 7 || 1 }}\n",
        "",
    );
    assert_found(
        &workflow("package.yml", &nothing),
        "no job of `package.yml` uploads",
        "REL-010",
    );
    let pushed = edit(PACKAGE, "  workflow_call:", "  push:\n  workflow_call:");
    assert_found(&workflow("package.yml", &pushed), "`push`", "QA-094");
}

#[test]
fn the_release_is_created_as_a_draft_of_the_tag_after_approval_only() {
    covers!("REL-010", "REL-041");
    let published = edit(RELEASE, " --draft", "");
    assert_found(
        &workflow("release.yml", &published),
        "`gh release create` must pass `--draft`",
        "REL-010",
    );
    // The flag on the continuation line counts; one on a later command does not.
    let moved = edit(
        RELEASE,
        "--draft --verify-tag \\\n            --notes-file notes.md release/*\n",
        "--draft \\\n            --notes-file notes.md release/*\n          echo --verify-tag\n",
    );
    assert_found(
        &workflow("release.yml", &moved),
        "`gh release create` must pass `--verify-tag`",
        "REL-010",
    );
    let early = edit(
        RELEASE,
        "      - run: cargo xtask package sums\n",
        "      - run: gh release create \"$TAG\" --draft --verify-tag\n",
    );
    assert_found(
        &workflow("release.yml", &early),
        "the job `attest` creates a release outside the `release` environment",
        "REL-041",
    );
    let none = edit(RELEASE, "gh release create", "gh release view");
    assert_found(
        &workflow("release.yml", &none),
        "no job of `release.yml` creates the draft release",
        "REL-010",
    );
    let unpackaged = edit(
        RELEASE,
        "needs: [verify-tag, checks, package, attest]",
        "needs: [verify-tag, checks]",
    );
    assert_found(
        &workflow("release.yml", &unpackaged),
        "does not need `package`",
        "REL-041",
    );
}

// Rule 13, on the real files: the changes that rules 1 to 12 let through, each now refused.

const REAL_CHECKS: &str = include_str!("../../../.github/workflows/checks.yml");
const REAL_PR: &str = include_str!("../../../.github/workflows/pr.yml");
const REAL_MAIN: &str = include_str!("../../../.github/workflows/main.yml");
const REAL_NIGHTLY: &str = include_str!("../../../.github/workflows/nightly.yml");
const REAL_PACKAGE: &str = include_str!("../../../.github/workflows/package.yml");
const REAL_RELEASE: &str = include_str!("../../../.github/workflows/release.yml");
const REAL_TOOLS: &str = include_str!("../../../.github/actions/install-tools/action.yml");
const REAL_EMULATORS: &str = include_str!("../../../.github/actions/install-emulators/action.yml");
const REAL_NEXTEST: &str = include_str!("../../../.config/nextest.toml");

/// Every finding of every rule for a workflow, as `cargo xtask workflows` reports them.
fn every(name: &str, text: &str) -> Vec<String> {
    check_workflow(name, text)
        .into_iter()
        .chain(exact::check_workflow(name, text))
        .map(|found| found.to_string())
        .collect()
}

/// Every finding of every rule for an action.
fn every_action(path: &str, text: &str) -> Vec<String> {
    check_action(path, text)
        .into_iter()
        .chain(exact::check_action(path, text))
        .map(|found| found.to_string())
        .collect()
}

/// Every finding of every rule for the nextest configuration.
fn every_nextest(text: &str) -> Vec<String> {
    check_nextest("nextest.toml", text)
        .into_iter()
        .chain(exact::check_nextest("nextest.toml", text))
        .map(|found| found.to_string())
        .collect()
}

#[test]
fn the_real_files_follow_every_rule() {
    covers!("SEC-083", "SEC-084", "QA-094");
    for (name, text) in [
        ("checks.yml", REAL_CHECKS),
        ("pr.yml", REAL_PR),
        ("main.yml", REAL_MAIN),
        ("nightly.yml", REAL_NIGHTLY),
        ("package.yml", REAL_PACKAGE),
        ("release.yml", REAL_RELEASE),
    ] {
        assert_eq!(every(name, text), Vec::<String>::new(), "{name}");
    }
    assert_eq!(every_action(ACTION_PATH, REAL_TOOLS), Vec::<String>::new());
    assert_eq!(
        every_action(EMULATORS_PATH, REAL_EMULATORS),
        Vec::<String>::new()
    );
    assert_eq!(every_nextest(REAL_NEXTEST), Vec::<String>::new());
}

#[test]
fn the_safari_job_runs_only_its_listed_command_on_its_pinned_image() {
    covers!("QA-053", "QA-030", "QA-090", "QA-091", "SEC-083");
    let job = "  web-safari:\n";
    assert!(REAL_CHECKS.contains(job));
    let (_, safari) = REAL_CHECKS.split_once(job).unwrap();
    for line in [
        "    name: web (safari, macos-15)\n",
        "    runs-on: macos-15\n",
        "    permissions:\n      contents: read\n",
        "        run: cargo xtask wasm smoke --browser safari\n",
        "          name: web-report-safari\n",
    ] {
        assert!(safari.contains(line), "{line}");
    }
    // Neither sudo, nor a download, nor a cache, nor a secret.
    for word in ["sudo", "curl", "wget", "cache", "secrets"] {
        assert!(!safari.contains(word), "{word}");
    }
    // Each change below to the Safari job is refused.
    for (from, to, finding) in [
        (
            "        run: cargo xtask wasm smoke --browser safari\n",
            "        run: cargo xtask wasm smoke --browser safari -- --retries 3\n",
            "this script is not one of CHECKS_SCRIPTS",
        ),
        (
            "        run: cargo xtask wasm smoke --browser safari\n",
            "        run: |\n          sudo safaridriver --enable\n          cargo xtask wasm smoke --browser safari\n",
            "this script is not one of CHECKS_SCRIPTS",
        ),
        (
            "    name: web (safari, macos-15)\n",
            "    name: web (safari, macos-15)\n    container: evil/cargo:latest\n",
            "the job `web-safari` may not have `container`",
        ),
        // It waits for no other job, and nothing can skip it.
        (
            "    name: web (safari, macos-15)\n",
            "    name: web (safari, macos-15)\n    needs: ci\n",
            "the job `web-safari` may not have `needs`",
        ),
        (
            "    name: web (safari, macos-15)\n",
            "    name: web (safari, macos-15)\n    if: always()\n",
            "the job `web-safari` may not have `if`",
        ),
        (
            "    runs-on: macos-15\n    timeout-minutes: 45\n",
            "    runs-on: macos-latest\n    timeout-minutes: 45\n",
            "is not a pinned image on RUNNER_IMAGES",
        ),
        (
            "          name: web-report-safari\n",
            "          name: web-report-safari\n          overwrite: true\n",
            "`overwrite` may not be given to `actions/upload-artifact` here",
        ),
    ] {
        let changed = edit(REAL_CHECKS, from, to);
        let found = every("checks.yml", &changed);
        assert!(
            found.iter().any(|message| message.contains(finding)),
            "{to:?}: expected {finding:?}, found {found:#?}"
        );
    }
    // The required check waits for the workflow this job is in, whatever its result.
    let needs = "    needs: [checks, codeql, title, cross-pr]\n";
    let without = edit(REAL_PR, needs, "    needs: [codeql, title, cross-pr]\n");
    let found = every("pr.yml", &without);
    assert!(
        found
            .iter()
            .any(|message| message.contains("does not need the job `checks`")),
        "{found:#?}"
    );
}

/// A change to one of the real files, and a finding it must now yield.
struct Bypass {
    number: u32,
    file: &'static str,
    from: &'static str,
    to: &'static str,
    finding: &'static str,
}

const SHOW_VERSIONS: &str = "            nextest) cargo nextest --version ;;\n";

/// The changes that once passed every rule, numbered as they were found, each with what now
/// refuses it.
const BYPASSES: &[Bypass] = &[
    // checks.yml.
    Bypass {
        number: 1,
        file: "checks.yml",
        from: "      - name: Run this job's part of the required checks\n",
        to: "      - uses: actions/github-script@60a0d83039c74a4aee543508d2ffcb1c3799cdea\n        with:\n          script: require('child_process').execSync('cargo test')\n\n      - name: Run this job's part of the required checks\n",
        finding: "`uses: actions/github-script@60a0d83039c74a4aee543508d2ffcb1c3799cdea` is not on USES",
    },
    Bypass {
        number: 2,
        file: "checks.yml",
        from: "    name: web (firefox, ubuntu-24.04)\n",
        to: "    name: web (firefox, ubuntu-24.04)\n    container: evil/cargo:latest\n",
        finding: "the job `web` may not have `container`",
    },
    Bypass {
        number: 3,
        file: "checks.yml",
        from: "      matrix:\n        # Pinned image",
        to: "      matrix:\n        exclude:\n          - os: windows-2025\n        # Pinned image",
        finding: "the strategy of `ci` must be exactly",
    },
    Bypass {
        number: 4,
        file: "checks.yml",
        from: "    runs-on: ${{ matrix.os }}\n",
        to: "    needs: skip\n    runs-on: ${{ matrix.os }}\n",
        finding: "the job `ci` may not have `needs`",
    },
    Bypass {
        number: 5,
        file: "checks.yml",
        from: "    runs-on: ${{ matrix.os }}\n",
        to: "    runs-on: ${{ matrix.os }}\n    services:\n      db:\n        image: postgres:latest\n",
        finding: "the job `ci` may not have `services`",
    },
    // pr.yml.
    Bypass {
        number: 6,
        file: "pr.yml",
        from: "          set -euo pipefail\n          echo \"checks:",
        to: "          set -euo pipefail\n          exit 0\n          echo \"checks:",
        finding: "the script of the step `Fail unless every job passed` is not the one SCRIPTS",
    },
    // A composite action runs tests in spellings that do not read as cargo.
    Bypass {
        number: 7,
        file: ACTION_PATH,
        from: SHOW_VERSIONS,
        to: "            nextest) cargo nextest --version ;;\n            test) ca\\rgo test --workspace ;;\n",
        finding: "the script of the step `Show the installed versions` is not the one SCRIPTS",
    },
    Bypass {
        number: 8,
        file: ACTION_PATH,
        from: SHOW_VERSIONS,
        to: "            nextest) cargo nextest --version ;;\n            test) ${CARGO:-cargo} test ;;\n",
        finding: "the script of the step `Show the installed versions` is not the one SCRIPTS",
    },
    Bypass {
        number: 9,
        file: ACTION_PATH,
        from: SHOW_VERSIONS,
        to: "            nextest) cargo nextest --version ;;\n            test) c=car; ${c}go test ;;\n",
        finding: "the script of the step `Show the installed versions` is not the one SCRIPTS",
    },
    Bypass {
        number: 10,
        file: ACTION_PATH,
        from: SHOW_VERSIONS,
        to: "            nextest) cargo nextest --version ;;\n            test) ./scripts/run-tests.sh ;;\n",
        finding: "the script of the step `Show the installed versions` is not the one SCRIPTS",
    },
    Bypass {
        number: 11,
        file: ACTION_PATH,
        from: SHOW_VERSIONS,
        to: "            nextest) cargo nextest --version ;;\n            test) rustup run stable carg\\o nextest run ;;\n",
        finding: "the script of the step `Show the installed versions` is not the one SCRIPTS",
    },
    // checks.yml uses another local composite action.
    Bypass {
        number: 12,
        file: "checks.yml",
        from: "      - name: Run this job's part of the required checks\n",
        to: "      - uses: ./.github/actions/run-tests\n\n      - name: Run this job's part of the required checks\n",
        finding: "`uses: ./.github/actions/run-tests` is not on USES",
    },
    // package.yml.
    Bypass {
        number: 13,
        file: "package.yml",
        from: "      - name: Install, run and uninstall\n        shell: bash\n        run: cargo xtask package verify installer\n\n",
        to: "",
        finding: "the job `windows` does not run `cargo xtask package verify installer` before it uploads",
    },
    Bypass {
        number: 14,
        file: "package.yml",
        from: "      - name: Search the artifacts for paths of this runner\n        shell: bash\n",
        to: "      - name: Search the artifacts for paths of this runner\n        if: false\n        shell: bash\n",
        finding: "`cargo xtask package verify paths` may not have an `if:`",
    },
    Bypass {
        number: 15,
        file: "package.yml",
        from: "        run: cargo xtask package digests macos\n",
        to: "        run: cargo xtask package digests macos\n\n      - name: Add a file\n        shell: bash\n        run: touch target/package/out/FireCraft-x\n",
        finding: "the step right before the upload must be `cargo xtask package digests macos`",
    },
    Bypass {
        number: 16,
        file: "package.yml",
        from: "          name: package-macos\n",
        to: "          name: package-web\n          overwrite: true\n",
        finding: "`overwrite` may not be given to `actions/upload-artifact` here",
    },
    // release.yml.
    Bypass {
        number: 17,
        file: "release.yml",
        from: "          name: package-web\n          path: target/package/out\n",
        to: "          pattern: '*'\n          merge-multiple: true\n          path: target/package/out\n",
        finding: "`pattern` may not be given to `actions/download-artifact` here",
    },
    Bypass {
        number: 18,
        file: "release.yml",
        from: "            --title \"FireCraft $version\" --notes-file notes/release-notes.md \"${files[@]}\"\n",
        to: "            --title \"FireCraft $version\" --notes-file notes/release-notes.md \"${files[@]}\"\n          gh release edit \"$TAG\" --draft=false\n",
        finding: "nothing in release.yml may publish the draft",
    },
    Bypass {
        number: 19,
        file: "release.yml",
        from: "      - name: Check that the tag still points at the verified commit\n",
        to: "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1\n        with:\n          persist-credentials: false\n\n      - name: Check that the tag still points at the verified commit\n",
        finding: "holds `contents: write` and may not check out the repository",
    },
    Bypass {
        number: 20,
        file: "release.yml",
        from: "          if ! git merge-base --is-ancestor \"$commit\" origin/main; then\n",
        to: "          if false; then\n",
        finding: "the script of the step `Check that the tag is a signed, annotated version tag on main` is not the one SCRIPTS",
    },
    Bypass {
        number: 21,
        file: "release.yml",
        from: "    needs: verify-tag\n",
        to: "    needs: verify-tag\n    if: false\n",
        finding: "the job `checks` may not have `if`",
    },
    Bypass {
        number: 22,
        file: "release.yml",
        from: "    environment: release\n",
        to: "    environment: release\n    if: always()\n",
        finding: "the job `publish` may not have `if`",
    },
    // main.yml.
    Bypass {
        number: 23,
        file: "main.yml",
        from: "    name: package (dry run)\n",
        to: "    name: package (dry run)\n    if: false\n",
        finding: "the job `package` may not have `if`",
    },
    // Values that once passed: the keys were pinned, what they hold was not. Each binds what is
    // checked, built or published to the verified commit and tag, or decides what is kept.
    Bypass {
        number: 28,
        file: "release.yml",
        from: "    uses: ./.github/workflows/checks.yml\n    with:\n      ref: ${{ needs.verify-tag.outputs.commit }}\n",
        to: "    uses: ./.github/workflows/checks.yml\n    with:\n      ref: main\n",
        finding: "`ref` at the job `checks` is `main`, but WITH in xtask/src/workflows.rs gives",
    },
    Bypass {
        number: 29,
        file: "release.yml",
        from: "    uses: ./.github/workflows/package.yml\n    with:\n      ref: ${{ needs.verify-tag.outputs.commit }}\n",
        to: "    uses: ./.github/workflows/package.yml\n    with:\n      ref: main\n",
        finding: "`ref` at the job `package` is `main`, but WITH",
    },
    Bypass {
        number: 30,
        file: "release.yml",
        from: "          ref: ${{ needs.verify-tag.outputs.commit }}\n",
        to: "          ref: ${{ github.sha }}\n",
        finding: "`ref` at the step `Check out the tagged commit` of the job `attest` is",
    },
    Bypass {
        number: 31,
        file: "release.yml",
        from: "      TAG: ${{ github.ref_name }}\n",
        to: "      TAG: v1.0.0\n",
        finding: "`TAG` at the job `verify-tag` is `v1.0.0`, but ENV_VALUES",
    },
    Bypass {
        number: 32,
        file: "release.yml",
        from: "      TAG: ${{ needs.verify-tag.outputs.tag }}\n      COMMIT:",
        to: "      TAG: v1.0.0\n      COMMIT:",
        finding: "`TAG` at the job `publish` is `v1.0.0`, but ENV_VALUES",
    },
    Bypass {
        number: 33,
        file: "release.yml",
        from: "      COMMIT: ${{ needs.verify-tag.outputs.commit }}\n",
        to: "      COMMIT: ${{ github.sha }}\n",
        finding: "`COMMIT` at the job `publish` is",
    },
    Bypass {
        number: 34,
        file: "release.yml",
        from: "      commit: ${{ steps.tag.outputs.commit }}\n",
        to: "      commit: ${{ github.sha }}\n",
        finding: "the job `verify-tag` must have the outputs",
    },
    Bypass {
        number: 35,
        file: "release.yml",
        from: "    environment: release\n",
        to: "    environment: {name: release, deployment: false}\n",
        finding: "the job `publish` must have the environment written as the plain name `release`",
    },
    Bypass {
        number: 36,
        file: "release.yml",
        from: "          name: package-web\n          path: release\n",
        to: "          name: package-web\n          path: release/web\n",
        finding: "`path` at the step `Download the web artifacts` of the job `publish` is",
    },
    Bypass {
        number: 37,
        file: "release.yml",
        from: "          path: target/package/out/SHA256SUMS\n",
        to: "          path: target/package/out/\n",
        finding: "`path` at the step `Upload SHA256SUMS` of the job `attest` is",
    },
    Bypass {
        number: 38,
        file: "release.yml",
        from: "          fetch-depth: 0\n",
        to: "          fetch-depth: 1\n",
        finding: "`fetch-depth` at the step `Check out the tagged commit with full history`",
    },
    Bypass {
        number: 39,
        file: "release.yml",
        from: "  cancel-in-progress: false\n",
        to: "  cancel-in-progress: true\n",
        finding: "the `concurrency` of this workflow must be",
    },
    Bypass {
        number: 40,
        file: "release.yml",
        from: "        id: tag\n",
        to: "        id: other\n",
        finding: "`id: other` of the step",
    },
    Bypass {
        number: 41,
        file: "release.yml",
        from: "    timeout-minutes: 15\n    environment: release\n",
        to: "    timeout-minutes: 360\n    environment: release\n",
        finding: "the job `publish` must have `timeout-minutes:` `15`",
    },
    Bypass {
        number: 42,
        file: "package.yml",
        from: "          ref: ${{ inputs.ref }}\n",
        to: "          ref: main\n",
        finding: "`ref` at the step `Check out` of the job `web` is `main`",
    },
    Bypass {
        number: 43,
        file: "package.yml",
        from: "          path: target/package/out/FireCraft-*\n",
        to: "          path: target/package/out/\n",
        finding: "`path` at the step `Upload the artifacts` of the job `web` is",
    },
    Bypass {
        number: 44,
        file: "package.yml",
        from: "          if-no-files-found: error\n",
        to: "          if-no-files-found: ignore\n",
        finding: "`if-no-files-found` at the step `Upload the artifacts` of the job `web` is `ignore`",
    },
    Bypass {
        number: 45,
        file: "package.yml",
        from: "          retention-days: ${{ inputs.upload && 7 || 1 }}\n",
        to: "          retention-days: 90\n",
        finding: "`retention-days` at the step `Upload the artifacts` of the job `web` is `90`",
    },
    Bypass {
        number: 46,
        file: "package.yml",
        from: "    runs-on: macos-15\n",
        to: "    runs-on: windows-2025\n",
        finding: "the job `macos` must have `runs-on:` `macos-15`",
    },
    Bypass {
        number: 47,
        file: "pr.yml",
        from: "types: [opened, synchronize, reopened, edited]",
        to: "types: [opened, reopened, edited]",
        finding: "the `types` of `pull_request` must be",
    },
    Bypass {
        number: 48,
        file: "pr.yml",
        from: "  cancel-in-progress: ${{ github.event_name == 'pull_request' }}\n",
        to: "  cancel-in-progress: true\n",
        finding: "the `concurrency` of this workflow must be",
    },
    Bypass {
        number: 49,
        file: "checks.yml",
        from: "        default: \"\"\n",
        to: "        default: main\n",
        finding: "the input `ref` must have exactly",
    },
    Bypass {
        number: 50,
        file: "checks.yml",
        from: "          ref: ${{ inputs.ref }}\n",
        to: "          ref: main\n",
        finding: "`ref` at the step `Check out with full history` of the job `ci` is `main`",
    },
    Bypass {
        number: 51,
        file: "checks.yml",
        from: "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
        to: "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b0",
        finding: "is not at the commit ACTION_PINS",
    },
    Bypass {
        number: 52,
        file: "main.yml",
        from: "      secrets-since: ${{ github.event.before }}\n",
        to: "      secrets-since: ${{ github.sha }}\n",
        finding: "`secrets-since` at the job `checks` is",
    },
    Bypass {
        number: 53,
        file: "main.yml",
        from: "          name: package-macos\n          path: release\n",
        to: "          name: package-web\n          path: release\n",
        finding: "`name` at the step `Download the macOS artifacts for the plain comparison`",
    },
    Bypass {
        number: 54,
        file: "nightly.yml",
        from: "    - cron: \"17 3 * * *\"\n",
        to: "    - cron: \"17 3 1 1 *\"\n",
        finding: "the `cron` of `schedule` must be",
    },
    Bypass {
        number: 55,
        file: ACTION_PATH,
        from: "        TOOLS: ${{ inputs.tools }}\n",
        to: "        TOOLS: nextest\n",
        finding: "`TOOLS` at the step `Download, verify and install` is `nextest`",
    },
    // checks.yml, the gate in parts.
    Bypass {
        number: 56,
        file: "checks.yml",
        from: "          path: target/parts\n",
        to: "          path: target/parts\n          merge-multiple: true\n",
        finding: "`merge-multiple` may not be given to `actions/download-artifact` here",
    },
    Bypass {
        number: 57,
        file: "checks.yml",
        from: "          path: target/parts\n",
        to: "          path: target/parts\n          run-id: 1\n",
        finding: "`run-id` may not be given to `actions/download-artifact` here",
    },
    Bypass {
        number: 58,
        file: "checks.yml",
        from: "          - os: macos-15\n            parts: browser+desktop\n",
        to: "",
        finding: "the check `web smoke` (part `browser`) is run by 0 jobs on macos-15",
    },
    Bypass {
        number: 59,
        file: "checks.yml",
        from: "          - os: ubuntu-24.04\n            parts: browser+desktop\n",
        to: "          - os: ubuntu-24.04\n            parts: browser\n          - os: ubuntu-24.04\n            parts: desktop\n",
        finding: "the strategy of `ci` must be exactly",
    },
    Bypass {
        number: 60,
        file: "checks.yml",
        from: "        os: [windows-2025, macos-15, ubuntu-24.04]\n",
        to: "        os: [windows-2025, ubuntu-24.04]\n",
        finding: "the strategy of `trace` must be exactly",
    },
    Bypass {
        number: 61,
        file: "checks.yml",
        from: "    needs: ci\n    if: always()\n    strategy:\n",
        to: "    needs: ci\n    strategy:\n",
        finding: "it must fail, not be skipped",
    },
];

/// The real text of a file the bypasses change.
fn real(file: &str) -> &'static str {
    match file {
        "checks.yml" => REAL_CHECKS,
        "pr.yml" => REAL_PR,
        "main.yml" => REAL_MAIN,
        "nightly.yml" => REAL_NIGHTLY,
        "package.yml" => REAL_PACKAGE,
        "release.yml" => REAL_RELEASE,
        ACTION_PATH => REAL_TOOLS,
        other => panic!("no real text of {other}"),
    }
}

#[test]
fn every_change_that_once_passed_the_rules_is_refused() {
    covers!(
        "SEC-083", "SEC-084", "QA-030", "QA-091", "QA-094", "REL-010", "REL-041"
    );
    for bypass in BYPASSES {
        let changed = edit(real(bypass.file), bypass.from, bypass.to);
        let found = if bypass.file.ends_with("action.yml") {
            every_action(bypass.file, &changed)
        } else {
            every(bypass.file, &changed)
        };
        assert!(
            found.iter().any(|message| message.contains(bypass.finding)),
            "change {} of {}: expected a finding with {:?}, found {found:#?}",
            bypass.number,
            bypass.file,
            bypass.finding
        );
    }
    // 12, continued: the other action itself, wherever it is, has scripts no table pins.
    let other = ".github/actions/run-tests/action.yml";
    let action = "name: Run\ndescription: Runs.\nruns:\n  using: composite\n  steps:\n    - name: Test\n      shell: bash\n      run: cargo test\n";
    assert!(
        every_action(other, action)
            .iter()
            .any(|message| message.contains("the script of the step `Test` is not on SCRIPTS"))
    );
    // 4, continued: the job that would be skipped is no job of the table.
    let skipped = format!(
        "{REAL_CHECKS}\n  skip:\n    if: false\n    runs-on: ubuntu-24.04\n    timeout-minutes: 5\n    permissions:\n      contents: read\n    steps:\n      - shell: bash\n        run: rustup toolchain install\n"
    );
    let found = every("checks.yml", &skipped);
    assert!(
        found
            .iter()
            .any(|message| message.contains("the job `skip` is not on JOBS")),
        "{found:#?}"
    );
    // 15, continued: a step that adds a file before the digests is no pinned script.
    let added = edit(
        REAL_PACKAGE,
        "      - name: Record the SHA-256 of each artifact as an output of this job\n        id: digests\n        shell: bash\n        run: cargo xtask package digests macos\n",
        "      - name: Add a file\n        shell: bash\n        run: touch target/package/out/FireCraft-x\n\n      - name: Record the SHA-256 of each artifact as an output of this job\n        id: digests\n        shell: bash\n        run: cargo xtask package digests macos\n",
    );
    assert!(
        every("package.yml", &added).iter().any(
            |message| message.contains("the script of the step `Add a file` is not on SCRIPTS")
        )
    );
    // 16, continued: the name of another job's artifact.
    let renamed = edit(
        REAL_PACKAGE,
        "          name: package-macos\n",
        "          name: package-web\n",
    );
    assert!(
        every("package.yml", &renamed)
            .iter()
            .any(|message| message.contains("uploads under the name `package-macos` only"))
    );
    // 19, continued: cargo in the job that can write.
    let cargo = edit(
        REAL_RELEASE,
        "          version=\"${TAG#v}\"\n",
        "          cargo xtask package sums\n          version=\"${TAG#v}\"\n",
    );
    assert!(
        every("release.yml", &cargo)
            .iter()
            .any(|message| message.contains("holds `contents: write` and may not start cargo"))
    );
    let gh = edit(
        REAL_RELEASE,
        "          version=\"${TAG#v}\"\n",
        "          gh api -X PATCH \"repos/$GITHUB_REPOSITORY/releases/1\"\n          version=\"${TAG#v}\"\n",
    );
    assert!(
        every("release.yml", &gh)
            .iter()
            .any(|message| message.contains("`gh` runs there only on the lines"))
    );
}

#[test]
fn the_nextest_configuration_has_no_setup_script_experiment_or_other_store() {
    covers!("QA-030", "QA-070");
    for (number, text, finding) in [
        (
            24,
            format!("{REAL_NEXTEST}\n[store]\ndir = \"target/elsewhere\"\n"),
            "`store` is not on NEXTEST_TOP_KEYS",
        ),
        (
            25,
            format!("{REAL_NEXTEST}\n[scripts.setup.prepare]\ncommand = \"sh prepare.sh\"\n"),
            "`scripts` is not on NEXTEST_TOP_KEYS",
        ),
        (
            26,
            format!(
                "{REAL_NEXTEST}\n[[profile.ci.scripts]]\nfilter = \"all()\"\nsetup = \"prepare\"\n"
            ),
            "the profile `ci` may not set `scripts`",
        ),
        (
            27,
            format!("experimental = [\"setup-scripts\"]\n{REAL_NEXTEST}"),
            "`experimental` is not on NEXTEST_TOP_KEYS",
        ),
        (
            0,
            format!("{REAL_NEXTEST}\n[[profile.ci.overrides]]\nfilter = \"all()\"\nretries = 0\n"),
            "the profile `ci` may not set `overrides`",
        ),
        (
            0,
            REAL_NEXTEST.replace(
                "path = \"junit.xml\"",
                "path = \"junit.xml\"\nstore-success-output = true",
            ),
            "the `junit` table of the profile `ci` may set `path` only",
        ),
    ] {
        let found = every_nextest(&text);
        assert!(
            found.iter().any(|message| message.contains(finding)),
            "change {number}: expected {finding:?}, found {found:#?}"
        );
    }
}

#[test]
fn what_is_released_is_checked_against_the_digests_of_the_jobs_that_built_it() {
    covers!("SEC-084", "REL-010");
    // A download that nothing compares with the packaging jobs' outputs.
    let unchecked = edit(
        REAL_RELEASE,
        "      - name: Check the artifacts against the digests of the jobs that built them\n",
        "      - name: Compare later\n",
    );
    assert!(
        every("release.yml", &unchecked)
            .iter()
            .any(|message| message.contains("the first script after the downloads must be"))
    );
    // The comparison fed with something else than the packaging job's output.
    let fed = edit(
        REAL_RELEASE,
        "          PACKAGE_WEB_SHA256: ${{ needs.package.outputs.web-sha256 }}\n",
        "          PACKAGE_WEB_SHA256: ${{ needs.checks.outputs.web-sha256 }}\n",
    );
    assert!(every("release.yml", &fed).iter().any(|message| {
        message.contains("must set `PACKAGE_WEB_SHA256: ${{ needs.package.outputs.web-sha256 }}`")
    }));
    // One artifact no longer downloaded.
    let fewer = edit(
        REAL_RELEASE,
        "      - name: Download the macOS artifacts\n        uses: actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333 # v8.0.2\n        with:\n          name: package-macos\n          path: release\n\n",
        "",
    );
    assert!(
        every("release.yml", &fewer).iter().any(
            |message| message.contains("downloads packaging artifacts but not `package-macos`")
        )
    );
    // A download by any name but an exact one of the list.
    let wildcard = edit(
        REAL_RELEASE,
        "          name: checksums\n          path: release\n",
        "          name: \"*\"\n          path: release\n",
    );
    assert!(
        every("release.yml", &wildcard)
            .iter()
            .any(|message| message.contains("names one artifact of RELEASE_DOWNLOADS exactly"))
    );
    // The release's own uploads may not take a packaging job's name.
    let taken = edit(
        REAL_RELEASE,
        "          name: checksums\n          path: target/package/out/SHA256SUMS\n",
        "          name: package-web\n          path: target/package/out/SHA256SUMS\n",
    );
    assert!(
        every("release.yml", &taken)
            .iter()
            .any(|message| message.contains("`package-web` is not one"))
    );
    // A packaging job without its output, or a workflow output of another value.
    let unbound = edit(
        REAL_PACKAGE,
        "      sha256: ${{ steps.digests.outputs.sha256 }}\n",
        "      sha256: fixed\n",
    );
    assert!(
        every("package.yml", &unbound)
            .iter()
            .any(|message| message.contains("must have exactly the output `sha256:"))
    );
    let rerouted = edit(
        REAL_PACKAGE,
        "        value: ${{ jobs.web.outputs.sha256 }}\n",
        "        value: ${{ jobs.macos.outputs.sha256 }}\n",
    );
    assert!(
        every("package.yml", &rerouted)
            .iter()
            .any(|message| message.contains("`on.workflow_call.outputs` must be exactly"))
    );
    // A workflow-wide variable that could redirect every `cargo xtask` step.
    let aliased = edit(
        REAL_PACKAGE,
        "permissions: {}\n",
        "permissions: {}\nenv:\n  CARGO_ALIAS_XTASK: run --package other\n",
    );
    assert!(
        every("package.yml", &aliased)
            .iter()
            .any(|message| message.contains("the top-level key `env` is not on TOP_KEYS"))
    );
    let job_aliased = edit(
        REAL_PACKAGE,
        "      CARGO_INCREMENTAL: \"0\"\n",
        "      CARGO_INCREMENTAL: \"0\"\n      CARGO_ALIAS_XTASK: run --package other\n",
    );
    assert!(
        every("package.yml", &job_aliased)
            .iter()
            .any(|message| message.contains("the variable `CARGO_ALIAS_XTASK` is not on ENV"))
    );
}

#[test]
fn every_script_is_pinned_and_the_table_can_be_printed_as_the_files_have_it() {
    covers!("QA-094");
    let files: Vec<(String, String)> = [
        ("checks.yml", REAL_CHECKS),
        ("pr.yml", REAL_PR),
        ("main.yml", REAL_MAIN),
        ("nightly.yml", REAL_NIGHTLY),
        ("package.yml", REAL_PACKAGE),
        ("release.yml", REAL_RELEASE),
        (EMULATORS_PATH, REAL_EMULATORS),
        (ACTION_PATH, REAL_TOOLS),
    ]
    .into_iter()
    .map(|(name, text)| (name.to_owned(), text.to_owned()))
    .collect();
    let table = exact::render_table(&files);
    for script in SCRIPTS {
        let pin = match script.pin {
            Pin::Text(_) => String::from("Pin::Text("),
            Pin::Sha256(hash) => format!("Pin::Sha256(\"{hash}\")"),
        };
        assert!(
            table.contains(&format!("step: {:?},\n        pin: {pin}", script.step)),
            "{} {}",
            script.file,
            script.step
        );
    }
    // The scripts of checks.yml are on CHECKS_SCRIPTS, not in this table.
    assert!(!table.contains("\"checks.yml\""));
    // Spaces at the end of a line and empty lines at the end do not change a script.
    assert_eq!(exact::digest("a  \nb\n\n"), exact::digest("a\nb"));
    assert_ne!(exact::digest("a\nb"), exact::digest("a\n b"));
    // A script removed from a file is missed.
    let gone = edit(
        REAL_NIGHTLY,
        "      - name: cargo deny check advisories\n        shell: bash\n        run: cargo deny --locked check advisories\n",
        "",
    );
    assert!(
        every("nightly.yml", &gone)
            .iter()
            .any(|message| message.contains(
                "the step `cargo deny check advisories` of the job `advisories` that SCRIPTS"
            ))
    );
}

#[test]
fn a_condition_stands_only_where_the_table_puts_it() {
    covers!("QA-094");
    // The condition of one step moved to another.
    let moved = edit(
        REAL_PR,
        "      - name: Install the toolchain named in rust-toolchain.toml\n        shell: bash\n",
        "      - name: Install the toolchain named in rust-toolchain.toml\n        if: github.event_name == 'pull_request'\n        shell: bash\n",
    );
    assert!(every("pr.yml", &moved).iter().any(|message| {
        message.contains(
            "the condition `if: github.event_name == \\'pull_request\\'` is not on CONDITIONS",
        )
    }));
    // Written inside `${{ }}`, the listed condition is the same.
    let wrapped = edit(REAL_PR, "    if: always()\n", "    if: ${{ always() }}\n");
    assert_eq!(every("pr.yml", &wrapped), Vec::<String>::new());
    // An input the action has no business with, and a step setting that moves a script.
    let input = edit(
        REAL_CHECKS,
        "          fetch-depth: 0\n",
        "          fetch-depth: 0\n          token: x\n",
    );
    assert!(
        every("checks.yml", &input)
            .iter()
            .any(|message| message.contains("`token` may not be given to `actions/checkout`"))
    );
    let moved_dir = edit(
        REAL_NIGHTLY,
        "        run: cargo deny --locked check advisories\n",
        "        working-directory: elsewhere\n        run: cargo deny --locked check advisories\n",
    );
    assert!(
        every("nightly.yml", &moved_dir)
            .iter()
            .any(|message| message.contains("a step may not have `working-directory`"))
    );
}

// Every value of every real file, changed one at a time.

/// One value of a file changed, and whether every rule still passed.
struct Mutation {
    file: String,
    line: usize,
    place: String,
    value: String,
    accepted: bool,
}

/// Every scalar under `node`, with its place as the tables write it (`[*]` for an item).
fn scalars<'a>(node: &'a Node, place: &mut Vec<String>, out: &mut Vec<(String, &'a Node)>) {
    match &node.value {
        Value::Scalar(..) => out.push((super::render_place(place), node)),
        Value::Sequence(items) => {
            place.push(String::from("[*]"));
            for item in items {
                scalars(item, place, out);
            }
            place.pop();
        }
        Value::Mapping(entries) => {
            for (key, value) in entries {
                place.push(key.text.clone());
                scalars(value, place, out);
                place.pop();
            }
        }
    }
}

/// Whether a byte can stand inside a word of a value, so that a match does not start or end
/// inside a longer word (`opened` inside `reopened`).
fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
}

/// The values a scalar is changed to: `x` added, and where a rule reads the value, one that
/// still passes that rule (another number, the other truth value, another pinned image, another
/// commit hash).
fn variants(value: &str) -> Vec<String> {
    let mut out = vec![format!("{value}x")];
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        out.push(format!("{value}0"));
    }
    match value {
        "true" => out.push(String::from("false")),
        "false" => out.push(String::from("true")),
        _ => {}
    }
    if super::RUNNER_IMAGES.contains(&value) {
        out.extend(
            super::RUNNER_IMAGES
                .iter()
                .filter(|image| **image != value)
                .map(|image| (*image).to_owned()),
        );
    }
    if let Some((action, hash)) = value.split_once('@')
        && hash.len() == 40
    {
        let last = if hash.ends_with('0') { '1' } else { '0' };
        let kept: String = hash.chars().take(39).collect();
        out.push(format!("{action}@{kept}{last}"));
    }
    out
}

/// `text` with the scalar `node` changed to `to`: its last whole occurrence on its line, or, for
/// a block, its first line with `x` added. `None` when it cannot be found as written.
fn mutate(text: &str, node: &Node, to: &str) -> Option<String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let value = node.text()?;
    match node.value {
        Value::Scalar(_, Style::Literal | Style::Folded) => {
            let line = lines.get_mut(node.line)?;
            line.push('x');
        }
        _ => {
            let line = lines.get_mut(node.line.checked_sub(1)?)?;
            if value.is_empty() {
                // An empty quoted value; a key with no value at all is left as it is.
                let at = line.rfind("\"\"")?.checked_add(1)?;
                line.insert_str(at, to);
                return Some(lines.join("\n"));
            }
            let bytes = line.as_bytes();
            let (at, end) = line
                .rmatch_indices(value)
                .filter_map(|(at, _)| Some((at, at.checked_add(value.len())?)))
                .find(|(at, end)| {
                    let before = at.checked_sub(1).and_then(|before| bytes.get(before));
                    !before.is_some_and(|byte| word_byte(*byte))
                        && !bytes.get(*end).is_some_and(|byte| word_byte(*byte))
                })?;
            line.replace_range(at..end, to);
        }
    }
    Some(lines.join("\n"))
}

/// The steps of the job `job` of a parsed file, or of the action when `job` is empty.
fn steps_of<'a>(root: &'a Node, job: &str) -> &'a [Node] {
    let holder = if job.is_empty() {
        root.get("runs")
    } else {
        super::jobs(root)
            .iter()
            .find(|(id, _)| id.text == job)
            .map(|(_, node)| node)
    };
    holder
        .and_then(|holder| holder.get("steps"))
        .map(Node::items)
        .unwrap_or_default()
}

/// The jobs of a file that run steps, by id (the empty id for an action), with their number of
/// steps.
fn step_jobs(root: &Node) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = super::jobs(root)
        .iter()
        .filter(|(_, job)| job.get("steps").is_some())
        .map(|(id, job)| (id.text.clone(), super::steps(job).len()))
        .collect();
    if root.get("runs").is_some() {
        out.push((String::new(), steps_of(root, "").len()));
    }
    out
}

/// The names of the steps of `job`, in the order of the file.
fn step_names(root: &Node, job: &str) -> Vec<String> {
    steps_of(root, job)
        .iter()
        .map(|step| {
            step.get("name")
                .and_then(Node::text)
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

/// `text` with the step at `from` (counted from 0) of the job `job` moved to `to`, the other
/// steps keeping their order: each step's lines, from its `- ` to the next step's, are moved as
/// they are, so that the step is the same and only its place differs. Panics unless the file
/// read back has exactly the steps asked for, so that a move the rules refuse is a move and not
/// a file that no longer parses.
fn move_step(text: &str, job: &str, from: usize, to: usize) -> String {
    let root = crate::yaml::parse(text).expect("the file parses");
    let steps = steps_of(&root, job);
    let lines: Vec<&str> = text.split('\n').collect();
    let starts: Vec<usize> = steps
        .iter()
        .map(|step| {
            let at = step.line.checked_sub(1).expect("a step has a line");
            assert!(
                lines
                    .get(at)
                    .is_some_and(|line| line.trim_start().starts_with("- ")),
                "the step on line {} does not start with `- `",
                step.line
            );
            at
        })
        .collect();
    let first = *starts.first().expect("the job has steps");
    let last = *starts.last().expect("the job has steps");
    let indent = |line: &str| line.len().saturating_sub(line.trim_start().len());
    let dash = indent(lines.get(last).copied().unwrap_or_default());
    // The last step ends at the first line, past its own, that is not inside it.
    let end = lines
        .iter()
        .enumerate()
        .skip(last.saturating_add(1))
        .find(|(_, line)| !line.trim().is_empty() && indent(line) <= dash)
        .map_or(lines.len(), |(at, _)| at);
    let mut blocks: Vec<Vec<&str>> = starts
        .iter()
        .enumerate()
        .map(|(index, start)| {
            let stop = starts.get(index.saturating_add(1)).copied().unwrap_or(end);
            let mut block = lines.get(*start..stop).unwrap_or_default().to_vec();
            while block.last().is_some_and(|line| line.trim().is_empty()) {
                block.pop();
            }
            block
        })
        .collect();
    let moved = blocks.remove(from);
    blocks.insert(to, moved);
    let mut out: Vec<&str> = lines.get(..first).unwrap_or_default().to_vec();
    for block in &blocks {
        out.extend(block);
        out.push("");
    }
    out.extend(lines.get(end..).unwrap_or_default());
    let changed = out.join("\n");
    let mut wanted = step_names(&root, job);
    let name = wanted.remove(from);
    wanted.insert(to, name);
    let reread = crate::yaml::parse(&changed).expect("the moved file parses");
    assert_eq!(step_names(&reread, job), wanted, "{changed}");
    changed
}

/// Every finding of every rule for the file `name`, workflow or action.
fn every_of(name: &str, text: &str) -> Vec<String> {
    if name.ends_with("action.yml") {
        every_action(name, text)
    } else {
        every(name, text)
    }
}

/// Every value of the file `name` (as the tables name it) changed in turn, each to every one of
/// its [`variants`], and every step moved to every other place of its job; and the values that
/// could not be found as written.
fn mutations(name: &str, text: &str) -> (Vec<Mutation>, Vec<String>) {
    let root = crate::yaml::parse(text).expect("the real file parses");
    let mut found = Vec::new();
    scalars(&root, &mut Vec::new(), &mut found);
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    for (place, node) in found {
        let value = node.text().unwrap_or_default();
        for to in variants(value) {
            let Some(changed) = mutate(text, node, &to) else {
                skipped.push(format!("{name}:{} {place}", node.line));
                break;
            };
            out.push(Mutation {
                file: name.to_owned(),
                line: node.line,
                place: place.clone(),
                value: format!("{value} -> {to}"),
                accepted: every_of(name, &changed).is_empty(),
            });
        }
    }
    // A check guards only the steps after it: each step, moved to every other place.
    for (job, count) in step_jobs(&root) {
        let place = if job.is_empty() {
            String::from("runs.steps")
        } else {
            format!("jobs.{job}.steps")
        };
        let names = step_names(&root, &job);
        let lines: Vec<usize> = steps_of(&root, &job).iter().map(|step| step.line).collect();
        for from in 0..count {
            for to in (0..count).filter(|to| *to != from) {
                let changed = move_step(text, &job, from, to);
                out.push(Mutation {
                    file: name.to_owned(),
                    line: lines.get(from).copied().unwrap_or_default(),
                    place: place.clone(),
                    value: format!(
                        "`{}` moved from step {} to step {}",
                        names.get(from).map_or("", String::as_str),
                        from.saturating_add(1),
                        to.saturating_add(1)
                    ),
                    accepted: every_of(name, &changed).is_empty(),
                });
            }
        }
    }
    (out, skipped)
}

#[test]
fn every_value_of_the_real_files_is_held_by_a_table() {
    covers!("SEC-083", "SEC-084", "QA-094");
    let mut changed = 0_usize;
    let mut moved = 0_usize;
    let mut accepted: Vec<String> = Vec::new();
    for (name, text) in [
        ("checks.yml", REAL_CHECKS),
        ("pr.yml", REAL_PR),
        ("main.yml", REAL_MAIN),
        ("nightly.yml", REAL_NIGHTLY),
        ("package.yml", REAL_PACKAGE),
        ("release.yml", REAL_RELEASE),
        (ACTION_PATH, REAL_TOOLS),
        (EMULATORS_PATH, REAL_EMULATORS),
    ] {
        let (all, skipped) = mutations(name, text);
        // Only a trigger with no settings at all (`workflow_dispatch:`) has no value to change.
        assert!(
            skipped
                .iter()
                .all(|place| place.ends_with(" on.workflow_dispatch")),
            "{skipped:#?}"
        );
        changed = changed.saturating_add(all.len());
        moved = moved.saturating_add(
            all.iter()
                .filter(|mutation| mutation.value.contains(" moved from step "))
                .count(),
        );
        for mutation in all {
            if mutation.accepted && !super::is_display_text(&mutation.place) {
                accepted.push(format!(
                    "{}:{} {} ({})",
                    mutation.file, mutation.line, mutation.place, mutation.value
                ));
            }
        }
    }
    // Every scalar of every file, some in several ways: the experiment did not miss the files.
    assert!(changed > 600, "{changed}");
    // Every step of every job and action, each moved to every other place of its job.
    let wanted: usize = super::STEP_ORDER
        .iter()
        .map(|(_, _, names)| names.len().saturating_mul(names.len().saturating_sub(1)))
        .sum();
    assert_eq!(moved, wanted);
    assert_eq!(accepted, Vec::<String>::new());
    // The places of shown text are those, and only those, of DISPLAY_TEXT.
    for place in ["name", "jobs.ci.name", "inputs.tools.description"] {
        assert!(super::is_display_text(place), "{place}");
    }
    // A step's name is held by STEP_ORDER: renaming a step is refused as moving one is.
    for place in [
        "jobs.ci.steps[*].name",
        "runs.steps[*].name",
        "jobs.ci.steps[*].with.name",
        "jobs.ci.steps[*]",
        "jobs.ci.steps[*].name.x",
        "on.workflow_call.inputs.ref.default",
        "jobs.name",
    ] {
        assert!(!super::is_display_text(place), "{place}");
    }
}

#[test]
fn a_check_moved_before_what_it_checks_or_after_what_it_guards_is_refused() {
    covers!("QA-094", "SEC-083", "SEC-084", "SEC-089", "REL-041");
    // (file, job, step, the step it is moved to the place of), each a move that every other
    // rule let through.
    for (file, job, step, place_of) in [
        // The web archive written after the search for paths of the runner: never searched,
        // yet uploaded with its digest recorded.
        (
            "package.yml",
            "web",
            "Search the artifacts for paths of this runner",
            "Write the web archive",
        ),
        // The draft release created before the tag is read again.
        (
            "release.yml",
            "publish",
            "Check that the tag still points at the verified commit",
            "Create the draft release",
        ),
        // Moves that would fail or still be covered when they run, refused all the same.
        (
            "release.yml",
            "attest",
            "Search the artifacts for paths of this attest runner",
            "Download the web artifacts",
        ),
        (
            "package.yml",
            "macos",
            "Search the artifacts for paths of this runner",
            "Mount the disk image and run the app from it",
        ),
        (
            "main.yml",
            "digests",
            "Put SHA256SUMS beside them",
            "Download the web artifacts for the plain comparison",
        ),
    ] {
        let text = real(file);
        let root = crate::yaml::parse(text).unwrap();
        let names = step_names(&root, job);
        let at = |name: &str| names.iter().position(|step| step == name).unwrap();
        let changed = move_step(text, job, at(step), at(place_of));
        let found = every(file, &changed);
        assert!(
            found.iter().any(|message| message.contains("STEP_ORDER")
                && message.contains("passes and guards nothing")),
            "{file} {job}: `{step}` moved to the place of `{place_of}`; found {found:#?}"
        );
    }
    // The table holds every job that runs steps, and only those, in every file.
    for (name, text) in [
        ("checks.yml", REAL_CHECKS),
        ("pr.yml", REAL_PR),
        ("main.yml", REAL_MAIN),
        ("nightly.yml", REAL_NIGHTLY),
        ("package.yml", REAL_PACKAGE),
        ("release.yml", REAL_RELEASE),
        (ACTION_PATH, REAL_TOOLS),
        (EMULATORS_PATH, REAL_EMULATORS),
    ] {
        let root = crate::yaml::parse(text).unwrap();
        let mut held: Vec<&str> = super::STEP_ORDER
            .iter()
            .filter(|(file, _, _)| *file == name)
            .map(|(_, job, _)| *job)
            .collect();
        held.sort_unstable();
        let mut present: Vec<String> = step_jobs(&root).into_iter().map(|(job, _)| job).collect();
        present.sort();
        assert_eq!(held, present, "{name}");
    }
    // A step renamed, or one of an action the table does not know, is refused too: the steps
    // are held by name.
    let renamed = edit(
        REAL_RELEASE,
        "      - name: Create the draft release\n",
        "      - name: Create the release\n",
    );
    assert!(
        every("release.yml", &renamed)
            .iter()
            .any(|message| message.contains("is `Create the release` where STEP_ORDER"))
    );
    let unlisted = "name: Run\ndescription: Runs.\nruns:\n  using: composite\n  steps:\n    - name: Test\n      shell: bash\n      run: cargo test\n";
    assert!(
        every_action(".github/actions/run-tests/action.yml", unlisted)
            .iter()
            .any(|message| message.contains("the steps of this action are not on STEP_ORDER"))
    );
}

#[test]
fn the_rehearsal_on_main_runs_the_release_s_own_comparisons() {
    covers!("SEC-084", "REL-010");
    let step = |text: &str, job: &str, name: &str| -> (String, Vec<(String, String)>) {
        let root = crate::yaml::parse(text).unwrap();
        let job = super::jobs(&root)
            .iter()
            .find(|(id, _)| id.text == job)
            .map(|(_, job)| job.clone())
            .unwrap();
        let step = super::steps(&job)
            .iter()
            .find(|step| step.get("name").and_then(Node::text) == Some(name))
            .cloned()
            .unwrap_or_else(|| panic!("no step {name}"));
        let env = step
            .get("env")
            .map(Node::entries)
            .unwrap_or_default()
            .iter()
            .map(|(key, value)| (key.text.clone(), value.text().unwrap().to_owned()))
            .collect();
        (
            step.get("run").and_then(Node::text).unwrap().to_owned(),
            env,
        )
    };
    for (release_job, name) in [
        (
            "publish",
            "Check every file against the digests of the packaging jobs and SHA256SUMS",
        ),
        (
            "attest",
            "Check the artifacts against the digests of the jobs that built them",
        ),
        ("attest", "Write SHA256SUMS"),
    ] {
        // The same script, byte for byte, fed the same outputs of the called package.yml.
        assert_eq!(
            step(REAL_MAIN, "digests", name),
            step(REAL_RELEASE, release_job, name),
            "{name}"
        );
    }
    // One digest pins the plain comparison in both files.
    let pinned: Vec<&str> = SCRIPTS
        .iter()
        .filter(|script| {
            script.step
                == "Check every file against the digests of the packaging jobs and SHA256SUMS"
        })
        .map(|script| script.file)
        .collect();
    assert_eq!(pinned, ["release.yml", "main.yml"]);
    // The rehearsal says how the outputs arrived, and the release then hands on exactly the
    // files it compared.
    let (script, _) = step(
        REAL_RELEASE,
        "publish",
        "Check every file against the digests of the packaging jobs and SHA256SUMS",
    );
    assert!(script.contains("::notice title=Line ends of the packaging jobs' digests::"));
    assert!(script.contains("tr -d '\\r'"));
    assert!(script.contains("! -type f"));
    let (create, _) = step(REAL_RELEASE, "publish", "Create the draft release");
    assert!(!create.contains("release/*"));
    assert!(create.contains("done < \"$RUNNER_TEMP/release-files\""));
}

/// The script of the step `name` of the job `job` in the workflow `text`.
fn script_of(text: &str, job: &str, name: &str) -> String {
    let root = crate::yaml::parse(text).unwrap();
    let job = super::jobs(&root)
        .iter()
        .find(|(id, _)| id.text == job)
        .map(|(_, job)| job.clone())
        .unwrap();
    super::steps(&job)
        .iter()
        .find(|step| step.get("name").and_then(Node::text) == Some(name))
        .and_then(|step| step.get("run").and_then(Node::text))
        .unwrap_or_else(|| panic!("no script {name}"))
        .to_owned()
}

#[test]
fn the_rehearsal_on_main_writes_the_release_notes_as_the_release_does() {
    // A broken notes step (a missing changelog section or known-problems text, REL-013) shows on
    // the commit of `main` that caused it: the rehearsal runs the release's own command, with
    // `rehearsal` in place of the tag.
    covers!("REL-014");
    let release = script_of(REAL_RELEASE, "attest", "Write the release notes");
    let rehearsed = script_of(
        REAL_MAIN,
        "digests",
        "Write the release notes a release made now would carry",
    );
    assert_eq!(rehearsed, release.replace("\"$TAG\"", "rehearsal"));
    assert!(rehearsed.contains("cargo xtask release-notes rehearsal >"));
}

#[test]
fn the_release_workflow_never_says_to_delete_a_published_release() {
    // REL-053: a published release keeps its files on its page, so a re-run that finds a release
    // of the tag says to delete only a draft, and to release a new version otherwise.
    covers!("REL-041");
    let create = script_of(REAL_RELEASE, "publish", "Create the draft release");
    assert!(!create.contains("as a draft or published. Delete it"));
    assert!(create.contains("If it is a draft that was never published, delete the draft"));
    assert!(create.contains("A published release is never deleted or replaced"));
    assert!(create.contains("release a new version instead"));
    for deleting in ["gh release delete", "delete-asset", "--cleanup-tag"] {
        for text in [REAL_RELEASE, REAL_MAIN, REAL_PR, REAL_NIGHTLY, REAL_PACKAGE] {
            assert!(!text.contains(deleting), "a workflow runs {deleting}");
        }
    }
}
