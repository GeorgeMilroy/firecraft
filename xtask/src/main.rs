//! # xtask (project automation, outside the layers)
//!
//! `cargo xtask <command>` runs the project's checks, so that they are written in Rust and need
//! no shell, Python or JavaScript (ARC-001). Run `cargo xtask help` for the list of commands.
//!
//! No crate may depend on this one, and it depends on no FireCraft crate except
//! `firecraft-testkit`, as a dev-dependency. Its external dependencies are `serde_json`, to read
//! `cargo metadata` and write the trace, `proc-macro2`, to tokenize Rust sources, `toml`, to read the nextest configuration, and `sha2`, `base64` and
//! `brotli`, to name, admit and measure the files of the web build; arguments are parsed by hand
//! to keep it that way.
//!
//! Each check is a pure function over values (file contents, a date, a dependency graph), with a
//! thin shell that reads the files and runs the processes, so that its tests use synthetic inputs
//! only (QA-060). Today's date is read from the clock here, in `main`, and nowhere else.

// Printing to the terminal is this program's whole interface, so the workspace's ban on printing
// (which exists to route application output through the logging facility) does not apply here.
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "xtask is a terminal program whose output is its interface"
)]
// Running other programs (cargo, git, rustup, the packaging tools, the browsers' drivers) is what
// this program is for; SEC-011 governs FireCraft, and no release build contains xtask.
#![allow(
    clippy::disallowed_methods,
    reason = "xtask starts the build and packaging tools; SEC-011's ban on starting programs is               FireCraft's, and no release build contains xtask"
)]

mod canary;
mod catalog;
mod checklist;
mod ci;
mod coverage;
mod cross_pr;
mod date;
mod e2e;
mod evidence;
mod icon;
mod junit;
mod kc;
mod keychain;
mod layers;
mod licenses;
mod markdown;
mod markers;
mod package;
mod parity;
mod paths;
mod pe;
mod process;
mod registries;
mod repo;
mod reviews;
mod rules;
// QA-033: a check that runs as a unit test only, over the specifications and the sources.
#[cfg(test)]
mod scenarios;
#[cfg(test)]
mod scratch_repository;
mod secrets;
mod sources;
mod specs;
mod title;
mod trace;
mod tracked;
mod wasm;
mod web;
mod workflows;

use std::process::ExitCode;

use crate::ci::Ran;
use crate::date::Date;

const USAGE: &str = "\
Usage: cargo xtask <command>

Commands:
  ci [--strict] [--fail-fast] [--since <revision>]
                Run every required check and print a summary (QA-093). This is the check before a
                push, on the exact commit that is pushed: no other machine runs it (ADR-0020). It
                does not start while UPDATE_SNAPSHOTS is set or under another toolchain than that of
                rust-toolchain.toml, and fails when a file of the working tree changes meanwhile.
                It removes the five test reports first, and runs the emulator tests (row
                `emulators`, as `e2e` below) when cargo-nextest, the Firebase CLI
                (FIRECRAFT_FIREBASE_CLI or PATH) and java are present; otherwise that row fails.
                XTASK_NO_EMULATORS=1 keeps the emulators from starting, for machines where they
                must not be started: the row fails, and `e2e` refuses. After the
                web and release builds, it runs the web smoke tests (row `web smoke`, as `wasm
                smoke` below) and the desktop app's self-test against its release binary (row
                `desktop`, nextest profile `desktop`), then the trace, which reads every report.
                A row whose proof cannot be made on this platform (the desktop self-test on Linux
                until M11) is not applicable: never passed, never failed. The contract tests that
                change this machine, its keychain and on Windows its drive letters (row
                `keychain`, as `keychain` below), run only with --strict. The last rows,
                `dependencies` and `fuzz lock`, fetch the advisory database and fail when they
                cannot. A check
                that could not run, for a missing tool, report or Git history, or
                XTASK_NO_EMULATORS, fails. A plain run allows two proofs to be missing and names
                them at the end as not proven here: `keychain`, and `web smoke` where no WebDriver
                is installed; the trace then names the requirements of a completed milestone that
                wait only for these. --strict allows none. --fail-fast stops at the first failure;
                --since is passed to the secret scan
  fmt           Format the workspace
  fmt --check   Check formatting without changing files
  layers        Check the crate layering rules and workspace lints (ARC-010, ARC-011, ARC-014)
  rust-only     Check for JavaScript, TypeScript and webviews (ARC-001)
  target-cfg    Check layers L0 to L4 for platform conditions (ARC-013)
  specs         Check the specifications, and the links of every Markdown file (QA-036).
                Inline, titled and reference-style links are checked; links written as HTML
                (<a href>) are not. Also checks that docs/release-checklist.md has an entry for
                every due requirement verified by manual script (M), and names no other
                requirement (REL-042)
  registries    Check the append-only registries (QA-022)
  kc            Report on the knowledge register (QA-012)
  parity        Check the parity matrix (QA-039)
  licenses [--write]
                Check that crates/ui-core/assets/rust-libraries.tsv lists every Rust library the
                shipped apps compile in, with its license (UX-166); --write regenerates it
  icon [--write]
                Check that the app icon files in apps/firecraft/assets/icon are what the brand
                kit's images in brand/icons give (PRD-043); --write builds them: PNG at 16 to
                1024 pixels, the Windows .ico, the macOS .icns and the window icon's raw pixels
  rules         Check the rules about the repository itself (ARC-003, ARC-005, ARC-039, ARC-081,
                PRD-005, QA-011, QA-030, QA-042, QA-070, QA-071, QA-074)
  secrets [--since <revision>]
                Scan every file, and the lines added by each commit of a range, for credentials
                (SEC-086). Without --since, the range is the commits since the merge base with
                origin/main. With --since, or the environment variable XTASK_SECRETS_SINCE when
                --since is not given, it is <revision>..HEAD; an all-zero hash or a revision this
                clone does not know means the whole history reachable from HEAD, as the output
                states. Merge commits are scanned against their first parent
  trace         Build the requirement trace matrix from the test reports (QA-030):
                target/nextest/<profile>/junit.xml for the profiles ci, web, bench, e2e,
                desktop and keychain, each read when it exists. A report older than the newest Rust
                source is refused. A due requirement that lacks only E, C, W or B proof whose report
                is absent (E: ci, e2e or desktop; C: e2e or keychain, each test by its binary; W:
                web, B: bench) is not judged: the check does not run (exit code 3) rather than
                fail. Nor is one with a passing test of every kind while another of its tests
                waits for an absent report. A proof that cannot be made on this platform (PRD-002's
                E and LOC-017's C proof on Linux until M11) is not applicable: not held against the
                requirement, and never counted as verified. Each committed evidence record is
                compared, through git, with the content the commit that added it gave it; one that
                differs or was removed fails. The review records in docs/reviews are held to the
                same, and a completed stage fails while a commit made before it was completed is
                covered by none of them (ADR-0016). Without the whole history (a shallow clone, no
                git) these comparisons do not run (exit code 3)
  trace --run   Run the tests of the ci profile first, then build the trace matrix
  wasm          Lint the web crates for wasm32-unknown-unknown (ARC-012), then build the browser
                app into apps/firecraft-web/dist with Trunk (release, offline, locked, build
                paths remapped), name its files by the hash of their final bytes, write their
                integrity values and the content security policy, verify them (SEC-070,
                SEC-071, SEC-072), measure the module (ARC-065) and fail if a file holds a path
                of this machine (SEC-089). Needs trunk, wasm-bindgen and wasm-opt on PATH at the
                versions in apps/firecraft-web/Trunk.toml
  wasm verify   Verify and measure the build in apps/firecraft-web/dist without rebuilding it
  wasm paths    Build the browser app and the desktop app for release, and fail if either holds
                a path of this machine (SEC-089)
  wasm smoke [--browser chrome|edge|firefox|safari] [<nextest arguments>]
                Run the web smoke tests against apps/firecraft-web/dist (QA-053): `cargo nextest
                run --locked --package firecraft-testkit --features web --profile web
                --run-ignored only`, in the browser named, or in the first whose WebDriver is
                installed (CHROMEWEBDRIVER, EDGEWEBDRIVER, GECKOWEBDRIVER or PATH); none is
                downloaded, and without one the tests do not run (exit code 3). A variable that is
                set but leads to no driver is an error. Safari runs only
                when named (safaridriver on PATH or at /usr/bin/safaridriver), one test at a
                time, without the tests it cannot carry out, which the output names. What the
                tests saw of the browser is printed
  workflows     Check that the repository holds no workflow, no action and no Dependabot
                configuration (QA-095): nothing runs on GitHub's machines, by the owner's decision
                of 2026-12-27 (ADR-0020)
  cross-pr [--pulls <file>]
                List the open pull requests to main that touch the same crates or files as the
                current branch, and the registries that more than one change appends to (QA-021,
                QA-022); fail when another open pull request claims an identifier this branch
                appends. The pull requests are read from api.github.com through curl, with a
                generic client name and the token in GH_TOKEN if set, or
                from <file>: the API's list of pull requests, each with a `files` key holding
                the API's list of its files. XTASK_PR_NUMBER names this pull request. An error or
                the rate limit of the API is said, and the command does not run (exit code 3)
  coverage [--report <lcov file>]
                Measure line and branch coverage with cargo-llvm-cov over the tests of the `ci`
                profile into target/coverage/lcov.info, or read the LCOV report given, and report
                the figures of layers L0 to L4 and of the parts QA-069 names against their floors
                and against xtask/coverage-baseline.txt (QA-069). The
                kinds of figure the baseline lists after `enforce:` fail the command; the others
                are reported, not enforced. Without cargo-llvm-cov the command does not run
                (exit code 3). Not part of `ci`: it runs only when started by hand
  title         Check that the pull request title in the environment variable XTASK_PR_TITLE
                is a Conventional Commits title (QA-102). Not part of `ci`, which has no title:
                run it by hand on the title of an outside pull request before merging
  e2e [<nextest arguments>]
                Run the end-to-end tests against the Firebase emulators (QA-058): `cargo nextest
                run --locked --package firecraft-testkit --features emulators,gui --profile
                e2e --run-ignored only`, with any further arguments passed on. Needs
                cargo-nextest, Java 21 and the pinned Firebase CLI. `ci` runs the same command
  keychain      Run the contract tests that change this machine: those of the desktop vault
                against its keychain (LOC-017), and on Windows the one that maps two free drive
                letters with subst and net use (SEC-126): `cargo nextest run --locked --package
                firecraft-platform-native --features keychain-test --profile keychain
                --run-ignored only --no-capture`. They create, read and delete keychain items of
                their own under test-only service names, map and remove the letters, and print
                what the system answered (KC-358, KC-327, KC-093, KC-398)
  package <what>
                Build and check the release artifacts into target/package/out (REL-010):
                  licenses       the third-party license bundle
                  windows        the portable zip and the Inno Setup installer (Windows;
                                 ISCC from FIRECRAFT_ISCC or PATH)
                  macos          the universal FireCraft.app in a disk image (macOS)
                  web [--origin https://<host>]
                                 the web archive from apps/firecraft-web/dist (run `wasm`
                                 first), with header samples for that origin
                  hosting --origin https://<host> [--archive <web archive>]
                                 the files of a deployment of the web app for that origin, its
                                 one canonical origin (REL-034), into
                                 target/package/work/hosting: site/ (the web archive's site, or
                                 apps/firecraft-web/dist), site/canonical-origin.txt and
                                 firebase.json with the headers for that origin (REL-032). The
                                 origin must be one the web app reads as exactly itself. Deploys
                                 nothing
                  sums           SHA256SUMS over every artifact there
                  digests web|windows|macos
                                 the SHA-256 of exactly the files that packaging job
                                 uploads (SEC-084)
                  verify portable|installer|dmg|web|digests|sums|paths
                                 unpack, install or mount an artifact and check its files, run
                                 the self-test from it (SEC-084); compare the downloaded
                                 artifacts with the digests their jobs recorded, in the
                                 variables PACKAGE_<JOB>_SHA256; check SHA256SUMS; scan every
                                 artifact for paths of this machine (SEC-089)
                  verify mac-app start the app from the disk image and drive its window, menu
                                 bar and shortcuts through System Events (UX-007; macOS);
                                 only with --on-this-machine, as its
                                 keys go to whatever program is frontmost
                Programs are built for release with build paths remapped, as `build paths` does
  release-notes <X.Y.Z|vX.Y.Z|unreleased|rehearsal>
                Print the release notes: the changelog section of that version, the known
                problems of packaging/known-problems.md (REL-013), what the unsigned builds
                make the operating systems say (REL-014), what the desktop app keeps in the
                keychain (REL-015), and how to check a download against SHA256SUMS;
                `rehearsal` writes the notes a release made now would carry
  canary [--list]
                Send a credential-free cross-origin preflight to every host of the egress allow
                list that the web build reaches, through curl, from the origin
                https://canary.invalid, and judge the CORS headers of each answer (QA-053,
                KC-003, KC-014, KC-497). A probe not reached is tried once more and then reported
                apart from one answered without the headers. Exit code 1 when a probe failed,
                2 when curl could not be run. It runs only when started by hand; --list prints the
                probes and sends nothing
  help          Show this message";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let today = match Date::today() {
        Ok(today) => today,
        Err(message) => {
            eprintln!("error: {message}");
            return ExitCode::FAILURE;
        }
    };
    let result = match args.as_slice() {
        ["ci", flags @ ..] => match ci::options(flags) {
            Ok(options) => ci::run(options, today).map(|()| Ran::Passed),
            Err(message) => {
                eprintln!("error: {message}\n");
                return usage();
            }
        },
        ["fmt"] => process::cargo(&["fmt", "--all"]).map(|()| Ran::Passed),
        ["fmt", "--check"] => {
            process::cargo(&["fmt", "--all", "--", "--check"]).map(|()| Ran::Passed)
        }
        ["layers"] => layers::run().map(|()| Ran::Passed),
        ["rust-only"] => sources::run_rust_only().map(|()| Ran::Passed),
        ["target-cfg"] => sources::run_target_cfg().map(|()| Ran::Passed),
        ["specs"] => specs::run().map(|()| Ran::Passed),
        ["registries"] => registries::run(),
        ["kc"] => kc::run(today).map(|()| Ran::Passed),
        ["parity"] => parity::run().map(|()| Ran::Passed),
        ["licenses"] => licenses::run(false).map(|()| Ran::Passed),
        ["licenses", "--write"] => licenses::run(true).map(|()| Ran::Passed),
        ["rules"] => rules::run().map(|()| Ran::Passed),
        ["secrets"] => secrets::run(None),
        ["secrets", "--since", revision] => secrets::run(Some(*revision)),
        ["trace"] => trace::run(false, today),
        ["trace", "--run"] => trace::run(true, today),
        ["wasm"] => web::run_all(),
        ["wasm", "verify"] => web::verify().and_then(|_| web::measure()),
        ["wasm", "paths"] => paths::run(),
        ["wasm", "smoke", extra @ ..] => web::smoke(extra),
        ["workflows"] => workflows::run().map(|()| Ran::Passed),
        ["package", rest @ ..] => package::run(rest),
        ["release-notes", rest @ ..] => package::release_notes(rest).map(|()| Ran::Passed),
        ["icon"] => icon::run(false).map(|()| Ran::Passed),
        ["icon", "--write"] => icon::run(true).map(|()| Ran::Passed),
        ["title"] => title::run().map(|()| Ran::Passed),
        ["cross-pr", rest @ ..] => cross_pr::run(rest),
        ["coverage", rest @ ..] => coverage::run(rest),
        ["e2e", extra @ ..] => e2e(extra).map(|()| Ran::Passed),
        ["keychain"] => keychain::run(),
        ["canary", rest @ ..] => {
            // The probes report their own failures, and exit with 2 when curl could not be run.
            return canary::run(rest);
        }
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(Ran::Passed)
        }
        _ => return usage(),
    };
    match result {
        Ok(Ran::Passed) => ExitCode::SUCCESS,
        Ok(Ran::NotRun(reason) | Ran::NotProvenHere(reason)) => {
            // Exit code 3 tells a caller that the check is incomplete, which is not a pass.
            eprintln!("not run: {reason}");
            ExitCode::from(3)
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// The end-to-end tests against the emulators, with nextest's `e2e` profile (QA-058).
fn e2e(extra: &[&str]) -> Result<(), String> {
    if !process::cargo_subcommand_installed("nextest") {
        return Err(String::from(
            "cargo-nextest is not installed, and the emulator tests run only under it (the `e2e` \
             profile of .config/nextest.toml); install it, for example with `cargo install \
             cargo-nextest --locked` (CONTRIBUTING.md names the version)",
        ));
    }
    if let Some(refusal) = e2e::refused_here() {
        return Err(refusal);
    }
    e2e::run(extra)
}
