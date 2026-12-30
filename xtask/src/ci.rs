//! `cargo xtask ci`: the required checks, run on this machine (QA-093). No other machine runs them
//! (ADR-0020): this is the check before a push, on the exact commit that is pushed.
//!
//! The order puts cheap, deterministic checks first, so that the common mistakes show in
//! seconds: formatting, then the scans of the dependency graph, the sources and the documents,
//! then the secret scan. Clippy and the tests follow, then the check that the tests left no
//! proptest failure file (QA-074), then the tests against the Firebase emulators (QA-058), which
//! need Java and the Firebase CLI; then the WebAssembly build and the release builds, the web
//! smoke tests against that build (QA-053) and the desktop app's self-test against its release
//! binary (PRD-002). The trace comes after every row that writes a test report, so that it judges
//! every proof of this run; the supply-chain check, which fetches the advisory database, comes
//! last, for the workspace and for the fuzz targets' own lock file, and fails when it cannot fetch
//! it.
//!
//! Every check runs, and every failure is reported; `--fail-fast` stops at the first one instead.
//!
//! A check can also **not run**: it could not run here, because a tool is missing (cargo-deny,
//! cargo-nextest, Java, the Firebase CLI, Trunk and its tools), a test report the trace needs is
//! absent because its tests did not run, the Git history it compares against is (no merge base
//! with `origin/main`), or `XTASK_NO_EMULATORS=1` forbids starting the emulators on this machine.
//! It is never counted as passed, and it fails the run: no other machine makes up for it.
//!
//! Two proofs may be missing from a plain run, each for the one cause that [`NOT_PROVEN_HERE`]
//! gives: the contract tests that change this machine, and the web smoke tests where no WebDriver
//! is installed. They are shown as **not proven here** and named again at the end, with the
//! reason. The trace ends the same way when requirements of a completed milestone wait only for
//! the reports of those rows. With `--strict`, for a machine that has every tool and whose keychain and drive letters
//! the contract tests may change, they fail too.
//!
//! A check can also be **not applicable** on this platform: the proof it makes cannot be made
//! here yet, for the reason that `trace::PLATFORM_BOUND` gives (the desktop self-test on Linux,
//! until M11). It is shown as such, is never counted as passed, and never fails, even with
//! `--strict`; the trace does not hold that proof against the requirement on this platform.

use std::ffi::OsString;
use std::time::{Duration, Instant};

use crate::catalog::Milestone;
use crate::date::Date;
use crate::package::third_party::toolchain_version;
use crate::rules::toolchain::TOOLCHAIN;
use crate::{
    e2e, icon, kc, keychain, layers, licenses, parity, paths, process, registries, repo, secrets,
    sources, specs, trace, tracked, wasm, web, workflows,
};

/// How an in-process check ended when it did not fail.
#[derive(Debug, PartialEq, Eq)]
pub enum Ran {
    Passed,
    /// It could not check everything, for the reason given.
    NotRun(String),
    /// It did not run for the one cause that `NOT_PROVEN_HERE` allows its row: the reason.
    NotProvenHere(String),
}

/// What happened to one check.
enum Outcome {
    Passed,
    Failed(String),
    /// Could not run here: a tool or the Git history is missing. [`settle`] makes it a failure.
    NotRun(String),
    /// Did not run, for the cause that [`NOT_PROVEN_HERE`] allows its row: the reason.
    NotProvenHere(String),
    /// Cannot prove anything on this platform yet (`trace::PLATFORM_BOUND`): the reason.
    NotApplicable(String),
    /// Not started, because `--fail-fast` stopped the run.
    Skipped,
}

/// How a check runs.
enum Action {
    /// `cargo <args>`.
    Cargo(&'static [&'static str]),
    /// `cargo <args>` when the cargo subcommand `tool` is installed.
    CargoTool {
        tool: &'static str,
        args: &'static [&'static str],
    },
    /// The tests: nextest with the `ci` profile when it is installed, `cargo test` otherwise.
    Tests,
    /// A check implemented in this program.
    InProcess(fn(&Inputs) -> Result<Ran, String>),
}

/// What the checks run with besides the repository.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub today: Date,
    /// `--strict`: the contract tests that change the machine (the keychain's, and on Windows the
    /// drive letters') run too.
    pub strict: bool,
    /// The revision after which `secrets` scans the history; see `secrets::Range`.
    pub since: Option<String>,
    /// The nextest profiles whose row ended "not proven here" so far, so that the trace knows why
    /// their reports are absent.
    pub unproven: Vec<&'static str>,
    /// The files of the working tree when the run began.
    pub files: tracked::Files,
}

struct Check {
    name: &'static str,
    requirement: &'static str,
    action: Action,
}

fn passed(result: Result<(), String>) -> Result<Ran, String> {
    result.map(|()| Ran::Passed)
}

const CHECKS: &[Check] = &[
    Check {
        name: "format",
        requirement: "QA-093",
        action: Action::Cargo(&["fmt", "--all", "--", "--check"]),
    },
    Check {
        name: "layers",
        requirement: "ARC-010",
        action: Action::InProcess(|_| passed(layers::run())),
    },
    Check {
        // Nothing in the repository runs on GitHub's machines (ADR-0020).
        name: "workflows",
        requirement: "QA-095",
        action: Action::InProcess(|_| passed(workflows::run())),
    },
    Check {
        name: "rust only",
        requirement: "ARC-001",
        action: Action::InProcess(|_| passed(sources::run_rust_only())),
    },
    Check {
        name: "target cfg",
        requirement: "ARC-013",
        action: Action::InProcess(|_| passed(sources::run_target_cfg())),
    },
    Check {
        name: "specs",
        requirement: "QA-036",
        action: Action::InProcess(|_| passed(specs::run())),
    },
    Check {
        name: "registries",
        requirement: "QA-022",
        action: Action::InProcess(|_| registries::run()),
    },
    Check {
        name: "kc",
        requirement: "QA-012",
        action: Action::InProcess(|inputs| passed(kc::run(inputs.today))),
    },
    Check {
        name: "parity",
        requirement: "QA-039",
        action: Action::InProcess(|_| passed(parity::run())),
    },
    Check {
        name: "rules",
        requirement: "QA-042",
        action: Action::InProcess(|_| passed(crate::rules::run())),
    },
    Check {
        name: "licenses",
        requirement: "UX-166",
        action: Action::InProcess(|_| passed(licenses::run(false))),
    },
    Check {
        name: "icon",
        requirement: "PRD-043",
        action: Action::InProcess(|_| passed(icon::run(false))),
    },
    Check {
        name: "secrets",
        requirement: "SEC-086",
        action: Action::InProcess(|inputs| secrets::run(inputs.since.as_deref())),
    },
    Check {
        name: "clippy",
        requirement: "SEC-088",
        // --keep-going: every crate is linted even after one fails, so that a run names every
        // lint error at once, not one crate's.
        action: Action::Cargo(&[
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--locked",
            "--keep-going",
            "--",
            "-D",
            "warnings",
        ]),
    },
    Check {
        name: "tests",
        requirement: "QA-060",
        action: Action::Tests,
    },
    Check {
        // nextest does not run documentation tests, so they run on their own in either case.
        name: "doc tests",
        requirement: "QA-030",
        action: Action::Cargo(&["test", "--workspace", "--doc", "--all-features", "--locked"]),
    },
    Check {
        // After the tests: `rules` runs before them, so it cannot see a file they write.
        name: "failure files",
        requirement: "QA-074",
        action: Action::InProcess(|_| passed(crate::rules::run_failure_files())),
    },
    Check {
        // The same command as `cargo xtask e2e`. It writes the e2e report, from which the trace
        // learns the results of the contract tests against the emulators (Verify code C).
        name: "emulators",
        requirement: "QA-058",
        action: Action::InProcess(|_| e2e::run_in_ci()),
    },
    Check {
        // The contract tests that change this machine: against its keychain, which create and
        // delete items of their own, and on Windows the drive-letter test, which maps letters
        // and removes them. Only under --strict. They write the keychain report (Verify code C).
        name: "keychain",
        requirement: "LOC-017",
        action: Action::InProcess(|inputs| keychain::run_in_ci(inputs.strict)),
    },
    Check {
        name: "wasm",
        requirement: "ARC-012",
        action: Action::InProcess(|_| passed(wasm::run())),
    },
    Check {
        // Builds the browser app with Trunk (once for the rows below), then measures the module.
        name: "wasm size",
        requirement: "ARC-065",
        action: Action::InProcess(|_| web::size_row()),
    },
    Check {
        name: "web hashes",
        requirement: "SEC-072",
        action: Action::InProcess(|_| web::hashes_row()),
    },
    Check {
        // Builds the desktop app for release as well, with the same path remapping.
        name: "build paths",
        requirement: "SEC-089",
        action: Action::InProcess(|_| paths::run()),
    },
    Check {
        // The same command as `cargo xtask wasm smoke`, against the build of `wasm size`, in the
        // browser whose WebDriver the machine has. It writes the web report (Verify code W).
        name: "web smoke",
        requirement: "QA-053",
        action: Action::InProcess(|_| web_smoke()),
    },
    Check {
        // The desktop app's self-test against the release binary of `build paths`. It writes the
        // desktop report (Verify code E).
        name: "desktop",
        requirement: "PRD-002",
        action: Action::InProcess(|_| e2e::desktop_in_ci()),
    },
    Check {
        // After every row that runs tests: one that writes over what it is compared with passes.
        name: "tracked files",
        requirement: "QA-065",
        action: Action::InProcess(|inputs| tracked::row(&inputs.files)),
    },
    Check {
        // After every row that writes a test report.
        name: "trace",
        requirement: "QA-030",
        action: Action::InProcess(run_trace),
    },
    Check {
        // It fetches the advisory database on every run and fails when it cannot; the rule `gate`
        // refuses the options that would keep it from fetching.
        name: "dependencies",
        requirement: "SEC-080",
        action: Action::CargoTool {
            tool: "deny",
            args: &["deny", "--locked", "check"],
        },
    },
    Check {
        // The fuzz targets have a workspace and a lock file of their own, which the row above does
        // not read. The root's `deny.toml` is named, because cargo-deny would take one beside the
        // manifest instead. Only the lock file is judged: the targets need a nightly toolchain to
        // be built, and no row builds them. The three lints that are allowed here say only that an
        // entry of `deny.toml` matches nothing, as most do for so small a tree; the row above
        // still gives them for the workspace. No finding about a dependency is among them.
        name: "fuzz lock",
        requirement: "SEC-080",
        action: Action::CargoTool {
            tool: "deny",
            args: &[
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
        },
    },
];

/// The rows that a plain `cargo xtask ci` may leave unproven, each with why. The row itself says
/// that it stopped for this cause ([`Ran::NotProvenHere`]); for any other, such as a missing tool,
/// it fails like every other row. The trace stops so only for the other rows of this list.
/// `--strict` allows none.
const NOT_PROVEN_HERE: &[(&str, &str)] = &[
    (
        "keychain",
        "these tests change the keychain and the drive letters, so they never run on a \
         maintainer's own machine unasked",
    ),
    (
        "web smoke",
        "these tests drive a browser through a WebDriver, and none is ever downloaded",
    ),
    (
        "trace",
        "requirements of a completed milestone, which its row names, wait only for the tests above",
    ),
];

/// The rows that write a test report, each with the nextest profile it is of.
const REPORTS: &[(&str, &str)] = &[
    ("tests", trace::CI_PROFILE),
    ("emulators", e2e::PROFILE),
    ("web smoke", WEB_PROFILE),
    ("desktop", e2e::DESKTOP_PROFILE),
    ("keychain", keychain::PROFILE),
];

/// The nextest profile whose report is absent because the row `check` is not proven here.
fn unproven_report(check: &str, outcome: &Outcome) -> Option<&'static str> {
    matches!(outcome, Outcome::NotProvenHere(_))
        .then(|| REPORTS.iter().find(|(row, _)| *row == check))
        .flatten()
        .map(|(_, profile)| *profile)
}

/// The nextest profile of the web smoke tests (`.config/nextest.toml`).
const WEB_PROFILE: &str = "web";

/// The web smoke tests, when the browser app was built: without the build they cannot run, and
/// the rows of the build report why. Like the `emulators` and `desktop` rows, the row passes only
/// when the report shows that at least one test ran, whatever nextest was told about a run that
/// selects none.
fn web_smoke() -> Result<Ran, String> {
    let path = trace::junit_path(WEB_PROFILE);
    web_smoke_row(&web::build, &|| web::smoke(&[]), &|| {
        e2e::read_optional(&path)
    })
}

/// The logic of the `web smoke` row, with the build, the tests and the reader of their report
/// given as values, so that its tests start nothing.
fn web_smoke_row(
    build: &dyn Fn() -> Result<Ran, String>,
    smoke: &dyn Fn() -> Result<Ran, String>,
    read_report: &dyn Fn() -> Result<Option<String>, String>,
) -> Result<Ran, String> {
    match build()? {
        Ran::Passed => {}
        Ran::NotRun(reason) | Ran::NotProvenHere(reason) => {
            return Ok(Ran::NotRun(format!(
                "the browser app was not built, so there is nothing to test: {reason}"
            )));
        }
    }
    match smoke()? {
        Ran::Passed => {}
        not_run => return Ok(not_run),
    }
    let path = trace::junit_path(WEB_PROFILE);
    match read_report()? {
        Some(xml) => {
            e2e::check_ran(&path, &xml, "web smoke test", WEB_PROFILE).map(|()| Ran::Passed)
        }
        None => Err(format!(
            "the web smoke tests passed but wrote no report at {path}, so no test is known to have \
             run"
        )),
    }
}

/// The trace reads the reports the test steps wrote. Without the `ci` report (nextest missing),
/// it cannot say which tests passed, so it does not run rather than pass. Without the `e2e`
/// report (the emulator tests did not run), the requirements due that wait only for it are not
/// judged, and the trace reports "not run" rather than a failure; where only rows that are not
/// proven here wrote no report, it reports "not proven here"; see `trace::build`.
fn run_trace(inputs: &Inputs) -> Result<Ran, String> {
    let ci_report = trace::junit_path(trace::CI_PROFILE);
    if !repo::path(&ci_report)?.exists() {
        return Ok(Ran::NotRun(format!(
            "no test report at {ci_report}: cargo-nextest is not installed"
        )));
    }
    // Every report was removed before the tests ran, so whatever exists now is this run's.
    let (results, read) = trace::read_reports(trace::Age::Fresh)?;
    let ran = judge(inputs, |unproven, today| {
        trace::report(results.as_ref(), &read, unproven, today)
    })?;
    // The parity check ran before the trace; now that the trace exists, show its verified rows.
    parity::run()?;
    Ok(ran)
}

/// Has `report` judge the requirements, told which reports are absent because their row is not
/// proven here: those of this run, and no others.
fn judge(
    inputs: &Inputs,
    report: impl Fn(&[&'static str], Date) -> Result<Ran, String>,
) -> Result<Ran, String> {
    report(&inputs.unproven, inputs.today)
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The checks that change this machine run too, and [`NOT_PROVEN_HERE`] allows nothing.
    pub strict: bool,
    /// Stop at the first failure.
    pub fail_fast: bool,
    /// `--since <revision>`, passed to the secret scan.
    pub since: Option<String>,
}

/// The options `flags` give, or why they give none.
pub fn options(flags: &[&str]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        match *flag {
            "--strict" => options.strict = true,
            "--fail-fast" => options.fail_fast = true,
            "--since" => {
                let revision = flags
                    .next()
                    .ok_or_else(|| format!("{flag} needs a value"))?;
                options.since = Some((*revision).to_owned());
            }
            _ => return Err(format!("`{flag}` is not an option here")),
        }
    }
    Ok(options)
}

/// What the run makes of the outcome of the row `check`: "not run" fails, and so does "not proven
/// here" under `--strict` or for a row that [`NOT_PROVEN_HERE`] does not name; "not applicable"
/// stays, because nothing is missing that could be installed.
fn settle(check: &str, outcome: Outcome, strict: bool) -> Outcome {
    match outcome {
        Outcome::NotRun(reason) | Outcome::NotProvenHere(reason) if strict => {
            Outcome::Failed(format!("could not run (--strict): {reason}"))
        }
        Outcome::NotRun(reason) => Outcome::Failed(format!("could not run: {reason}")),
        Outcome::NotProvenHere(reason) if allowed_reason(check).is_none() => {
            Outcome::Failed(format!("could not run: {reason}"))
        }
        outcome => outcome,
    }
}

/// Why the row `check` may be left unproven, if [`NOT_PROVEN_HERE`] names it.
fn allowed_reason(check: &str) -> Option<&'static str> {
    NOT_PROVEN_HERE
        .iter()
        .find(|(name, _)| *name == check)
        .map(|(_, reason)| *reason)
}

/// How the table shows an outcome, with its detail.
fn label(outcome: &Outcome) -> (&'static str, &str) {
    match outcome {
        Outcome::Passed => ("passed", ""),
        Outcome::Failed(detail) => ("FAILED", detail.as_str()),
        Outcome::NotRun(detail) => ("not run", detail.as_str()),
        Outcome::NotProvenHere(detail) => ("not proven here", detail.as_str()),
        Outcome::NotApplicable(detail) => ("not applicable", detail.as_str()),
        Outcome::Skipped => ("not run", "stopped after an earlier failure (--fail-fast)"),
    }
}

/// The counts of a run: failed, not run, not applicable. Only "passed" counts as passed; what is
/// "not proven here" is named one by one instead ([`unproven`]).
fn tally<'a>(outcomes: impl Iterator<Item = &'a Outcome>) -> (usize, usize, usize) {
    let (mut failed, mut not_run, mut not_applicable) = (0_usize, 0_usize, 0_usize);
    for outcome in outcomes {
        let count = match outcome {
            Outcome::Passed | Outcome::NotProvenHere(_) => continue,
            Outcome::Failed(_) => &mut failed,
            Outcome::NotRun(_) | Outcome::Skipped => &mut not_run,
            Outcome::NotApplicable(_) => &mut not_applicable,
        };
        *count = count.saturating_add(1);
    }
    (failed, not_run, not_applicable)
}

/// What the end of a run says of each row that is "not proven here": its name and why that is
/// allowed.
fn unproven<'a>(results: impl Iterator<Item = (&'a str, &'a Outcome)>) -> Vec<String> {
    results
        .filter(|(_, outcome)| matches!(outcome, Outcome::NotProvenHere(_)))
        .map(|(check, _)| {
            let reason = allowed_reason(check).unwrap_or("no reason is listed");
            format!("not proven here: {check}: {reason}")
        })
        .collect()
}

/// How a run with these counts ends. Nothing that did not run lets it pass.
fn verdict(failed: usize, not_run: usize) -> Result<(), String> {
    match (failed, not_run) {
        (0, 0) => Ok(()),
        (0, _) => Err(format!("{not_run} required check(s) did not run")),
        _ => Err(format!("{failed} required check(s) failed")),
    }
}

/// Why `check` is not applicable on `os` with the milestones `completed`, if it is.
pub fn not_applicable(check: &str, os: &str, completed: &[Milestone]) -> Option<String> {
    trace::bound_here(trace::PLATFORM_BOUND, os, completed)
        .into_iter()
        .find(|entry| entry.check == check)
        .map(trace::PlatformBound::describe)
}

impl Inputs {
    fn new(options: &Options, today: Date, files: tracked::Files) -> Self {
        Self {
            today,
            strict: options.strict,
            since: options.since.clone(),
            unproven: Vec::new(),
            files,
        }
    }
}

/// Runs the row `check` and settles its outcome, and notes its report when it is not proven here.
fn run_row(check: &Check, inputs: &mut Inputs) -> Outcome {
    let outcome = settle(check.name, run_check(&check.action, inputs), inputs.strict);
    inputs
        .unproven
        .extend(unproven_report(check.name, &outcome));
    outcome
}

/// Why the gate does not start in the environment `variable` reads, if it does not: it would not
/// prove what it says.
fn refused(variable: impl Fn(&str) -> Option<OsString>, pinned: &str) -> Option<String> {
    if variable("UPDATE_SNAPSHOTS").is_some() {
        return Some(String::from(
            "UPDATE_SNAPSHOTS is set, with which tests write pictures instead of comparing them; \
             unset it and run the gate again",
        ));
    }
    // Rustup sets it for every program it starts. Without rustup nothing does.
    let toolchain = variable("RUSTUP_TOOLCHAIN")?;
    let toolchain = toolchain.to_string_lossy();
    let is_pinned = toolchain
        .strip_prefix(pinned)
        .is_some_and(|host| host.is_empty() || host.starts_with('-'));
    (!is_pinned).then(|| {
        format!(
            "the toolchain in use is `{toolchain}` (RUSTUP_TOOLCHAIN), not {pinned} of \
             rust-toolchain.toml; run the gate with that one"
        )
    })
}

pub fn run(options: Options, today: Date) -> Result<(), String> {
    let pinned = toolchain_version(&repo::read(TOOLCHAIN)?)?;
    if let Some(reason) = refused(|name| std::env::var_os(name), &pinned) {
        return Err(reason);
    }
    // Without this look the row `tracked files` could say nothing, and only at the end.
    let files = tracked::Files::now()
        .map_err(|reason| format!("the state of the working tree is not known: {reason}"))?;
    // The trace of an earlier run must not stand in for this one.
    trace::remove_reports()?;
    for stale in ["target/trace/trace.json", "target/trace/trace.md"] {
        let path = repo::path(stale)?;
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("cannot remove {stale}: {error}"))?;
        }
    }
    let mut inputs = Inputs::new(&options, today, files);
    // Unreadable milestones exempt nothing: every row then runs (the `specs` row reports why).
    let completed = repo::completed().ok();
    let mut results: Vec<(&Check, Outcome, Duration)> = Vec::new();
    let mut stopped = false;
    for check in CHECKS {
        if stopped {
            results.push((check, Outcome::Skipped, Duration::ZERO));
            continue;
        }
        println!("\n==> {} ({})", check.name, check.requirement);
        let started = Instant::now();
        let bound = completed
            .as_deref()
            .and_then(|completed| not_applicable(check.name, std::env::consts::OS, completed));
        let outcome = match bound {
            Some(reason) => {
                println!("{}: {reason}", check.name);
                Outcome::NotApplicable(reason)
            }
            None => run_row(check, &mut inputs),
        };
        if let Outcome::Failed(message) = &outcome {
            println!("{}: FAILED: {message}", check.name);
            stopped = options.fail_fast;
        }
        let elapsed = started.elapsed();
        results.push((check, outcome, elapsed));
    }

    println!(
        "\n{:<14} {:<9} {:<15} {:>8}  Detail",
        "Check", "Covers", "Result", "Time"
    );
    let (failed, not_run, not_applicable) = tally(results.iter().map(|(_, outcome, _)| outcome));
    for (check, outcome, elapsed) in &results {
        let (label, detail) = label(outcome);
        // A reason of several lines was printed whole where the row failed; the table shows the
        // first.
        let detail = detail.lines().next().unwrap_or_default();
        let line = format!(
            "{:<14} {:<9} {:<15} {:>7.1}s  {detail}",
            check.name,
            check.requirement,
            label,
            elapsed.as_secs_f64()
        );
        println!("{}", line.trim_end());
    }
    if not_run > 0 {
        println!("\n{not_run} check(s) did not run; they are not counted as passed.");
    }
    if not_applicable > 0 {
        println!(
            "\n{not_applicable} check(s) are not applicable on this platform; they are not \
             counted as passed."
        );
    }
    let unproven = unproven(
        results
            .iter()
            .map(|(check, outcome, _)| (check.name, outcome)),
    );
    if !unproven.is_empty() {
        println!("\n{}", unproven.join("\n"));
    }
    verdict(failed, not_run)
}

fn run_check(action: &Action, inputs: &Inputs) -> Outcome {
    let result = match action {
        Action::Cargo(args) => process::cargo(args).map(|()| Ran::Passed),
        Action::CargoTool { tool, args } => {
            if !process::cargo_subcommand_installed(tool) {
                return Outcome::NotRun(format!("cargo-{tool} is not installed"));
            }
            process::cargo(args).map(|()| Ran::Passed)
        }
        Action::Tests => {
            if process::cargo_subcommand_installed("nextest") {
                trace::run_nextest().map(|()| Ran::Passed)
            } else {
                println!("cargo-nextest is not installed; running `cargo test` instead");
                process::cargo(&[
                    "test",
                    "--workspace",
                    "--all-targets",
                    "--all-features",
                    "--locked",
                ])
                .map(|()| Ran::Passed)
            }
        }
        Action::InProcess(check) => check(inputs),
    };
    match result {
        Ok(Ran::Passed) => Outcome::Passed,
        Ok(Ran::NotRun(reason)) => Outcome::NotRun(reason),
        Ok(Ran::NotProvenHere(reason)) => Outcome::NotProvenHere(reason),
        Err(message) => Outcome::Failed(message),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Action, CHECKS, Check, Inputs, NOT_PROVEN_HERE, Options, Outcome, REPORTS, judge, label,
        not_applicable, options, refused, run_check, run_row, settle, tally, unproven,
        unproven_report, verdict, web_smoke_row,
    };
    use crate::catalog::Milestone;
    use crate::ci::Ran;
    use crate::trace::{GATE_PROFILES, PLATFORM_BOUND};
    use firecraft_testkit::covers;
    use std::ffi::OsString;

    fn at(name: &str) -> usize {
        CHECKS.iter().position(|check| check.name == name).unwrap()
    }

    #[test]
    fn the_emulator_tests_run_after_the_tests_and_before_the_trace() {
        covers!("QA-093");
        assert!(at("tests") < at("emulators"));
        assert!(at("doc tests") < at("emulators"));
        assert!(at("emulators") < at("trace"));
        assert_eq!(CHECKS[at("emulators")].requirement, "QA-058");
    }

    #[test]
    fn the_keychain_tests_run_after_the_tests_and_before_the_trace() {
        covers!("QA-093", "LOC-017");
        assert!(at("tests") < at("keychain"));
        assert!(at("keychain") < at("trace"));
        assert_eq!(CHECKS[at("keychain")].requirement, "LOC-017");
    }

    #[test]
    fn failure_files_are_looked_for_after_every_row_that_runs_property_tests() {
        covers!("QA-093", "QA-074");
        assert!(at("rules") < at("tests"));
        assert!(at("tests") < at("failure files"));
        assert!(at("doc tests") < at("failure files"));
        assert_eq!(CHECKS[at("failure files")].requirement, "QA-074");
    }

    #[test]
    fn the_tracked_files_are_looked_at_after_every_row_that_runs_tests() {
        covers!("QA-093", "QA-065");
        for row in REPORTS.iter().map(|(row, _)| *row).chain(["doc tests"]) {
            assert!(at(row) < at("tracked files"), "{row}");
        }
        assert!(at("tracked files") < at("trace"));
    }

    #[test]
    fn the_gate_does_not_start_where_it_would_write_pictures_or_use_another_toolchain() {
        covers!("QA-093", "QA-065", "ARC-003");
        let with = |name: &'static str, value: &'static str| {
            refused(
                move |asked| (asked == name).then(|| OsString::from(value)),
                "1.100.1",
            )
        };
        for value in ["1", "force", "0", ""] {
            let said = with("UPDATE_SNAPSHOTS", value).unwrap();
            assert!(said.starts_with("UPDATE_SNAPSHOTS is set"), "{said}");
        }
        for toolchain in ["1.100.1", "1.100.1-x86_64-pc-windows-msvc"] {
            assert_eq!(with("RUSTUP_TOOLCHAIN", toolchain), None);
        }
        for toolchain in [
            "nightly-x86_64-pc-windows-msvc",
            "1.100.10",
            "1.100.0",
            "stable",
            "",
        ] {
            let said = with("RUSTUP_TOOLCHAIN", toolchain).unwrap();
            assert!(said.contains(&format!("`{toolchain}`")), "{said}");
            assert!(said.contains("not 1.100.1 of rust-toolchain.toml"));
        }
        assert_eq!(refused(|_| None, "1.100.1"), None);
    }

    #[test]
    fn every_row_that_writes_a_test_report_runs_before_the_trace() {
        covers!("QA-093", "QA-030");
        // The web build, then the smoke tests against it; the release build, then the self-test
        // against it; then the trace, which reads every report.
        let order = [
            "wasm",
            "wasm size",
            "web hashes",
            "build paths",
            "web smoke",
            "desktop",
            "trace",
            "dependencies",
        ];
        let found: Vec<usize> = order.iter().map(|name| at(name)).collect();
        assert!(found.is_sorted(), "{order:?} at {found:?}");
        assert_eq!(CHECKS[at("web smoke")].requirement, "QA-053");
        assert_eq!(CHECKS[at("desktop")].requirement, "PRD-002");
    }

    #[test]
    fn strict_fails_a_check_that_did_not_run_but_not_one_that_is_not_applicable() {
        covers!("QA-093");
        let reason = || String::from("no WebDriver");
        assert!(matches!(
            settle("web smoke", Outcome::NotRun(reason()), true),
            Outcome::Failed(message) if message == "could not run (--strict): no WebDriver"
        ));
        // The rows that a plain run may leave unproven fail too.
        for (check, _) in NOT_PROVEN_HERE {
            assert!(matches!(
                settle(check, Outcome::NotProvenHere(reason()), true),
                Outcome::Failed(message) if message == "could not run (--strict): no WebDriver"
            ));
        }
        for strict in [true, false] {
            assert!(matches!(
                settle("desktop", Outcome::NotApplicable(reason()), strict),
                Outcome::NotApplicable(_)
            ));
            assert!(matches!(
                settle("desktop", Outcome::Passed, strict),
                Outcome::Passed
            ));
        }
    }

    #[test]
    fn a_missing_tool_fails_the_plain_gate_in_every_row() {
        covers!("QA-093");
        // Also in the rows of the list, where another cause than the listed one is no excuse.
        for check in CHECKS {
            let outcome = settle(
                check.name,
                Outcome::NotRun(String::from("cargo-nextest is not installed")),
                false,
            );
            assert!(
                matches!(&outcome, Outcome::Failed(message)
                    if message == "could not run: cargo-nextest is not installed"),
                "{}",
                check.name
            );
            let (failed, not_run, _) = tally([Outcome::Passed, outcome].iter());
            assert_eq!(
                verdict(failed, not_run),
                Err(String::from("1 required check(s) failed"))
            );
        }
        // From the row's action on: a cargo subcommand that no machine has.
        let action = Action::CargoTool {
            tool: "firecraft-no-such-tool",
            args: &["firecraft-no-such-tool"],
        };
        let inputs = Inputs {
            today: crate::date::Date::today().unwrap(),
            strict: false,
            since: None,
            unproven: Vec::new(),
            files: crate::tracked::Files::default(),
        };
        assert!(matches!(
            settle("dependencies", run_check(&action, &inputs), false),
            Outcome::Failed(message)
                if message == "could not run: cargo-firecraft-no-such-tool is not installed"
        ));
        // What did not run never lets a run pass, whatever it is called.
        assert_eq!(
            verdict(0, 1),
            Err(String::from("1 required check(s) did not run"))
        );
        assert_eq!(verdict(0, 0), Ok(()));
    }

    #[test]
    fn only_the_listed_rows_may_be_left_unproven_and_the_end_names_them() {
        covers!("QA-093");
        let reason = || String::from("the cause of today");
        let names: Vec<&str> = NOT_PROVEN_HERE.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["keychain", "web smoke", "trace"]);
        for check in CHECKS {
            let outcome = settle(check.name, Outcome::NotProvenHere(reason()), false);
            assert_eq!(
                matches!(outcome, Outcome::NotProvenHere(_)),
                names.contains(&check.name),
                "{}",
                check.name
            );
        }
        let results = [
            ("tests", Outcome::Passed),
            ("keychain", Outcome::NotProvenHere(reason())),
            ("web smoke", Outcome::NotProvenHere(reason())),
            ("trace", Outcome::NotProvenHere(reason())),
        ];
        let (failed, not_run, _) = tally(results.iter().map(|(_, outcome)| outcome));
        assert_eq!(verdict(failed, not_run), Ok(()));
        assert_eq!(
            label(&results[1].1),
            ("not proven here", "the cause of today")
        );
        let said = unproven(results.iter().map(|(name, outcome)| (*name, outcome)));
        let wanted: Vec<String> = NOT_PROVEN_HERE
            .iter()
            .map(|(name, why)| format!("not proven here: {name}: {why}"))
            .collect();
        assert_eq!(said, wanted);
        // The trace learns of the reports that are absent for this, and of no others.
        let reports: Vec<&str> = results
            .iter()
            .filter_map(|(name, outcome)| unproven_report(name, outcome))
            .collect();
        assert_eq!(reports, ["keychain", "web"]);
        for outcome in [
            Outcome::Passed,
            Outcome::Failed(reason()),
            Outcome::NotRun(reason()),
            Outcome::NotApplicable(reason()),
        ] {
            assert_eq!(unproven_report("web smoke", &outcome), None);
        }
    }

    #[test]
    fn a_run_tells_each_row_and_the_trace_what_is_not_proven_here() {
        covers!("QA-093", "QA-030");
        let today = crate::date::Date::today().unwrap();
        let row = |name: &'static str| Check {
            name,
            requirement: "QA-093",
            action: Action::InProcess(|_| Ok(Ran::NotProvenHere(String::from("not asked for")))),
        };
        let inputs = |strict: bool| {
            let options = Options {
                strict,
                ..Options::default()
            };
            Inputs::new(&options, today, crate::tracked::Files::default())
        };
        let told = |inputs: &Inputs| {
            let told = std::cell::RefCell::new(Vec::new());
            let ran = judge(inputs, |unproven, _| {
                told.borrow_mut().extend_from_slice(unproven);
                Ok(Ran::Passed)
            });
            assert_eq!(ran, Ok(Ran::Passed));
            told.into_inner()
        };
        // Only the row that ended so is told to the trace, not every row that could.
        let mut plain = inputs(false);
        assert_eq!(told(&plain), Vec::<&str>::new());
        let outcome = run_row(&row("keychain"), &mut plain);
        assert!(matches!(outcome, Outcome::NotProvenHere(_)));
        assert_eq!(told(&plain), ["keychain"]);
        assert!(matches!(
            run_row(&row("web smoke"), &mut plain),
            Outcome::NotProvenHere(_)
        ));
        assert_eq!(told(&plain), ["keychain", "web"]);
        // With --strict both fail, and nothing is excused.
        let mut strict = inputs(true);
        for name in ["keychain", "web smoke"] {
            assert!(matches!(
                run_row(&row(name), &mut strict),
                Outcome::Failed(message) if message == "could not run (--strict): not asked for"
            ));
        }
        assert_eq!(told(&strict), Vec::<&str>::new());
    }

    #[test]
    fn the_gate_has_exactly_these_rows() {
        covers!("QA-093");
        // A row that is added, removed or renamed is written here too, so that none goes unseen.
        let rows: Vec<&str> = CHECKS.iter().map(|check| check.name).collect();
        assert_eq!(
            rows,
            [
                "format",
                "layers",
                "workflows",
                "rust only",
                "target cfg",
                "specs",
                "registries",
                "kc",
                "parity",
                "rules",
                "licenses",
                "icon",
                "secrets",
                "clippy",
                "tests",
                "doc tests",
                "failure files",
                "emulators",
                "keychain",
                "wasm",
                "wasm size",
                "web hashes",
                "build paths",
                "web smoke",
                "desktop",
                "tracked files",
                "trace",
                "dependencies",
                "fuzz lock",
            ]
        );
    }

    #[test]
    fn not_applicable_is_shown_as_such_and_never_counted_as_passed_or_failed() {
        covers!("QA-093");
        let outcomes = [
            Outcome::Passed,
            Outcome::NotApplicable(String::from("no display")),
            Outcome::NotRun(String::from("no tool")),
            Outcome::Skipped,
            Outcome::Failed(String::from("broken")),
        ];
        assert_eq!(tally(outcomes.iter()), (1, 2, 1));
        assert_eq!(tally(outcomes.iter().take(2)), (0, 0, 1));
        assert_eq!(
            label(&Outcome::NotApplicable(String::from("no display"))),
            ("not applicable", "no display")
        );
    }

    #[test]
    fn the_web_smoke_row_passes_only_when_its_report_shows_a_test_that_ran() {
        covers!("QA-093", "QA-053");
        let ran = r#"<testsuites tests="1"><testsuite name="firecraft-testkit::web">
            <testcase name="the_app_starts_in_the_browser"/></testsuite></testsuites>"#;
        let none = r#"<testsuites tests="0"></testsuites>"#;
        let built = || Ok(Ran::Passed);
        let passed = || Ok(Ran::Passed);
        let row = |report: Option<&str>| {
            web_smoke_row(&built, &passed, &|| Ok(report.map(str::to_owned)))
        };
        assert_eq!(row(Some(ran)), Ok(Ran::Passed));
        // `NEXTEST_NO_TESTS=pass`, or a filter that selects nothing, lets nextest pass with no
        // test run; the report shows it.
        let error = row(Some(none)).unwrap_err();
        assert!(error.contains("no web smoke test ran"), "{error}");
        let error = row(None).unwrap_err();
        assert!(
            error.contains("wrote no report at target/nextest/web/junit.xml"),
            "{error}"
        );
        // Without a build or a WebDriver the row does not run, and no report is read.
        let unread = || -> Result<Option<String>, String> { panic!("the report was read") };
        let no_build = || Ok(Ran::NotRun(String::from("no trunk")));
        assert!(matches!(
            web_smoke_row(&no_build, &passed, &unread),
            Ok(Ran::NotRun(reason)) if reason.ends_with("no trunk")
        ));
        let no_driver = || Ok(Ran::NotProvenHere(String::from("no WebDriver")));
        assert_eq!(
            web_smoke_row(&built, &no_driver, &unread),
            Ok(Ran::NotProvenHere(String::from("no WebDriver")))
        );
        // Without a build the row did not run, whatever the build gave as its cause.
        assert!(matches!(
            web_smoke_row(&no_driver, &passed, &unread),
            Ok(Ran::NotRun(_))
        ));
    }

    #[test]
    fn the_desktop_row_is_not_applicable_on_linux_only_until_m11() {
        covers!("QA-093");
        for entry in PLATFORM_BOUND {
            assert!(
                CHECKS.iter().any(|check| check.name == entry.check),
                "PLATFORM_BOUND names the row {}, which ci does not have",
                entry.check
            );
        }
        let reason = not_applicable("desktop", "linux", &[Milestone::Stage(0)]).unwrap();
        assert!(
            reason.starts_with("not applicable on linux until M11: "),
            "{reason}"
        );
        assert!(
            not_applicable("keychain", "linux", &[Milestone::Stage(0)])
                .unwrap()
                .starts_with("not applicable on linux until M11: ")
        );
        assert_eq!(not_applicable("keychain", "windows", &[]), None);
        assert_eq!(not_applicable("keychain", "macos", &[]), None);
        assert_eq!(not_applicable("desktop", "windows", &[]), None);
        assert_eq!(not_applicable("desktop", "macos", &[]), None);
        assert_eq!(not_applicable("trace", "linux", &[]), None);
        let through_m11: Vec<Milestone> = (0..=11).map(Milestone::Stage).collect();
        assert_eq!(not_applicable("desktop", "linux", &through_m11), None);
    }

    #[test]
    fn an_unknown_option_or_a_missing_value_runs_nothing_and_is_an_error() {
        covers!("QA-093");
        let all = options(&["--strict", "--fail-fast", "--since", "abc"]).unwrap();
        assert!(all.strict && all.fail_fast);
        assert_eq!(all.since.as_deref(), Some("abc"));
        assert!(!options(&[]).unwrap().strict);
        for (flags, reason) in [
            (&["--since"][..], "--since needs a value"),
            (&["--stric"], "`--stric` is not an option"),
            (&["--part", "tests"], "`--part` is not an option"),
        ] {
            let error = options(flags).unwrap_err();
            assert!(error.contains(reason), "{flags:?}: {error}");
        }
    }

    #[test]
    fn every_report_of_the_gate_is_written_by_a_row_the_trace_waits_for() {
        covers!("QA-030", "QA-093");
        let mut written: Vec<&str> = REPORTS.iter().map(|(_, profile)| *profile).collect();
        let mut wanted = GATE_PROFILES.to_vec();
        written.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(written, wanted);
        for (row, _) in REPORTS {
            assert!(at(row) < at("trace"), "{row}");
        }
        // A proof bound to a platform names the report of its own row.
        for entry in PLATFORM_BOUND {
            assert!(REPORTS.contains(&(entry.check, entry.profile)));
        }
    }
}
