//! `cargo xtask ci`: the required checks, run locally in the order continuous integration runs
//! them (QA-093).
//!
//! The order puts cheap, deterministic checks first, so that the common mistakes show in
//! seconds: formatting, then the scans of the dependency graph, the sources and the documents,
//! then the secret scan. Clippy and the tests follow, then the check that the tests left no
//! proptest failure file (QA-074), then the tests against the Firebase emulators (QA-058), which need Java and the Firebase CLI; then the WebAssembly build and the
//! release builds, the web smoke tests against that build (QA-053) and the desktop app's
//! self-test against its release binary (PRD-002). The trace comes after every row that writes a
//! test report, so that it judges every proof of this run; the supply-chain check, which may
//! download, comes last.
//!
//! Every check runs, and every failure is reported; `--fail-fast` stops at the first one instead.
//!
//! A check can also **not run**: it could not run here, because a tool is missing (cargo-deny,
//! cargo-nextest, Java, the Firebase CLI, Trunk and its tools), a test report the trace needs is
//! absent because its tests did not run, the Git history it compares against is (no merge base
//! with `origin/main`), or `XTASK_NO_EMULATORS=1` forbids starting the emulators on this machine.
//! It is never counted as passed. With `--strict`, which the workflows use, it fails.
//!
//! A check can also be **not applicable** on this platform: the proof it makes cannot be made
//! here yet, for the reason that `trace::PLATFORM_BOUND` gives (the desktop self-test on Linux,
//! until M11). It is shown as such, is never counted as passed, and never fails, even with
//! `--strict`; the trace does not hold that proof against the requirement on this platform.
//!
//! Every row belongs to a part (`parts.rs`). `--part` runs the rows of the parts it names only,
//! and leaves a record of how each ended; continuous integration runs the parts in jobs side by
//! side, and then `--part trace --of <image>`, which first requires a record of every other row
//! (the row `parts`) and then judges the reports those jobs wrote.

use std::time::{Duration, Instant};

use crate::catalog::Milestone;
use crate::date::Date;
use crate::parts::{self, Part};
use crate::{
    annotations, e2e, icon, kc, keychain, layers, licenses, parity, paths, process, registries,
    repo, secrets, sources, specs, trace, wasm, web, workflows,
};

/// How an in-process check ended when it did not fail.
#[derive(Debug, PartialEq, Eq)]
pub enum Ran {
    Passed,
    /// It could not check everything, for the reason given.
    NotRun(String),
}

/// What happened to one check.
enum Outcome {
    Passed,
    Failed(String),
    /// Could not run here: a tool or the Git history is missing.
    NotRun(String),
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
    /// `--strict`: the rows that run only in continuous integration (the contract tests that
    /// change the machine: the keychain's, and on Windows the drive letters') run.
    pub strict: bool,
    /// The revision after which `secrets` scans the history; see `secrets::Range`.
    pub since: Option<String>,
    /// `--of <image>`: the runner image whose downloaded reports the trace judges.
    pub of: Option<String>,
}

struct Check {
    name: &'static str,
    requirement: &'static str,
    /// The part of the checks it belongs to, which decides the job that runs it.
    part: Part,
    action: Action,
}

fn passed(result: Result<(), String>) -> Result<Ran, String> {
    result.map(|()| Ran::Passed)
}

/// A row that takes this long is named in the annotations as soon as it ends.
const SLOW: Duration = Duration::from_secs(300);

const CHECKS: &[Check] = &[
    Check {
        name: "format",
        requirement: "QA-093",
        part: Part::Static,
        action: Action::Cargo(&["fmt", "--all", "--", "--check"]),
    },
    Check {
        name: "layers",
        requirement: "ARC-010",
        part: Part::Static,
        action: Action::InProcess(|_| passed(layers::run())),
    },
    Check {
        name: "workflows",
        requirement: "SEC-083",
        part: Part::Static,
        action: Action::InProcess(|_| passed(workflows::run())),
    },
    Check {
        name: "rust only",
        requirement: "ARC-001",
        part: Part::Static,
        action: Action::InProcess(|_| passed(sources::run_rust_only())),
    },
    Check {
        name: "target cfg",
        requirement: "ARC-013",
        part: Part::Static,
        action: Action::InProcess(|_| passed(sources::run_target_cfg())),
    },
    Check {
        name: "specs",
        requirement: "QA-036",
        part: Part::Static,
        action: Action::InProcess(|_| passed(specs::run())),
    },
    Check {
        name: "registries",
        requirement: "QA-022",
        part: Part::Static,
        action: Action::InProcess(|_| registries::run()),
    },
    Check {
        name: "kc",
        requirement: "QA-012",
        part: Part::Static,
        action: Action::InProcess(|inputs| passed(kc::run(inputs.today))),
    },
    Check {
        name: "parity",
        requirement: "QA-039",
        part: Part::Static,
        action: Action::InProcess(|_| passed(parity::run())),
    },
    Check {
        name: "rules",
        requirement: "QA-090",
        part: Part::Static,
        action: Action::InProcess(|_| passed(crate::rules::run())),
    },
    Check {
        name: "licenses",
        requirement: "UX-166",
        part: Part::Static,
        action: Action::InProcess(|_| passed(licenses::run(false))),
    },
    Check {
        name: "icon",
        requirement: "PRD-043",
        part: Part::Static,
        action: Action::InProcess(|_| passed(icon::run(false))),
    },
    Check {
        name: "secrets",
        requirement: "SEC-086",
        part: Part::Static,
        action: Action::InProcess(|inputs| secrets::run(inputs.since.as_deref())),
    },
    Check {
        name: "clippy",
        requirement: "SEC-088",
        part: Part::Static,
        // --keep-going: every crate is linted even after one fails, so that a run on a platform
        // nobody has at hand (a workflow run) names every lint error at once, not one crate's.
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
        part: Part::Tests,
        action: Action::Tests,
    },
    Check {
        // nextest does not run documentation tests, so they run on their own in either case.
        name: "doc tests",
        requirement: "QA-030",
        part: Part::Tests,
        action: Action::Cargo(&["test", "--workspace", "--doc", "--all-features", "--locked"]),
    },
    Check {
        // After the tests: `rules` runs before them, so it cannot see a file they write.
        name: "failure files",
        requirement: "QA-074",
        part: Part::Tests,
        action: Action::InProcess(|_| passed(crate::rules::run_failure_files())),
    },
    Check {
        // The same command as `cargo xtask e2e`. It writes the e2e report, from which the trace
        // learns the results of the contract tests against the emulators (Verify code C).
        name: "emulators",
        requirement: "QA-058",
        part: Part::Contracts,
        action: Action::InProcess(|_| e2e::run_in_ci()),
    },
    Check {
        // The contract tests that change this machine: against its keychain, which create and
        // delete items of their own, and on Windows the drive-letter test, which maps letters
        // and removes them. Only under --strict (continuous integration). They write the
        // keychain report (Verify code C).
        name: "keychain",
        requirement: "LOC-017",
        part: Part::Contracts,
        action: Action::InProcess(|inputs| keychain::run_in_ci(inputs.strict)),
    },
    Check {
        name: "wasm",
        requirement: "ARC-012",
        part: Part::Static,
        action: Action::InProcess(|_| passed(wasm::run())),
    },
    Check {
        // Builds the browser app with Trunk (once for the rows below), then measures the module.
        name: "wasm size",
        requirement: "ARC-065",
        part: Part::Browser,
        action: Action::InProcess(|_| web::size_row()),
    },
    Check {
        name: "web hashes",
        requirement: "SEC-072",
        part: Part::Browser,
        action: Action::InProcess(|_| web::hashes_row()),
    },
    Check {
        // Builds the desktop app for release as well, with the same path remapping.
        name: "build paths",
        requirement: "SEC-089",
        part: Part::Browser,
        action: Action::InProcess(|_| paths::run()),
    },
    Check {
        // The same command as `cargo xtask wasm smoke`, against the build of `wasm size`, in the
        // browser whose WebDriver the machine has. It writes the web report (Verify code W).
        name: "web smoke",
        requirement: "QA-053",
        part: Part::Browser,
        action: Action::InProcess(|_| web_smoke()),
    },
    Check {
        // The desktop app's self-test against the release binary of `build paths`. It writes the
        // desktop report (Verify code E).
        name: "desktop",
        requirement: "PRD-002",
        part: Part::Desktop,
        action: Action::InProcess(|_| e2e::desktop_in_ci()),
    },
    Check {
        // After every row that writes a test report.
        name: "trace",
        requirement: "QA-030",
        part: Part::Trace,
        action: Action::InProcess(run_trace),
    },
    Check {
        name: "dependencies",
        requirement: "SEC-080",
        part: Part::Static,
        action: Action::CargoTool {
            tool: "deny",
            args: &["deny", "--locked", "check"],
        },
    },
];

/// The row before the trace of `--part trace --of <image>`: every other row passed, each in the
/// job that runs its part. `cargo xtask ci` without a part ran them itself, and has no such row.
const PARTS_CHECK: Check = Check {
    name: "parts",
    requirement: "QA-093",
    part: Part::Trace,
    action: Action::InProcess(|inputs| match &inputs.of {
        Some(image) => parts::run(image),
        None => Err(String::from("no image was named")),
    }),
};

/// Every row with its part.
pub fn rows() -> Vec<(&'static str, Part)> {
    CHECKS
        .iter()
        .map(|check| (check.name, check.part))
        .collect()
}

/// The rows that write a test report, each with the nextest profile it is of.
pub const REPORTS: &[(&str, &str)] = &[
    ("tests", trace::CI_PROFILE),
    ("emulators", e2e::PROFILE),
    ("web smoke", WEB_PROFILE),
    ("desktop", e2e::DESKTOP_PROFILE),
    ("keychain", keychain::PROFILE),
];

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
        Ran::NotRun(reason) => {
            return Ok(Ran::NotRun(format!(
                "the browser app was not built, so there is nothing to test: {reason}"
            )));
        }
    }
    match smoke()? {
        Ran::Passed => {}
        not_run @ Ran::NotRun(_) => return Ok(not_run),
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
/// judged, and the trace reports "not run" rather than a failure; see `trace::build`.
///
/// With `--of <image>` the reports are those the jobs on that image uploaded, and they are judged
/// as on that image's system.
fn run_trace(inputs: &Inputs) -> Result<Ran, String> {
    let os = judged_os(inputs.of.as_deref())?;
    let (results, read) = if let Some(image) = &inputs.of {
        let (results, read) = trace::read_downloaded(&parts::reports(image)?)?;
        if !read.contains(&trace::junit_path(trace::CI_PROFILE)) {
            return Ok(Ran::NotRun(format!(
                "the job that runs the tests on {image} uploaded no report of them"
            )));
        }
        (results, read)
    } else {
        let ci_report = trace::junit_path(trace::CI_PROFILE);
        if !repo::path(&ci_report)?.exists() {
            return Ok(Ran::NotRun(format!(
                "no test report at {ci_report}: cargo-nextest is not installed"
            )));
        }
        // Every report was removed before the tests ran, so whatever exists now is this run's.
        trace::read_reports(trace::Age::Fresh)?
    };
    let ran = trace::report(results.as_ref(), &read, os, inputs.today)?;
    // The parity check ran before the trace; now that the trace exists, show its verified rows.
    parity::run()?;
    Ok(ran)
}

/// The system the trace judges the reports as: that of the image named, whose jobs wrote them,
/// whatever this machine is; without one, this machine's.
fn judged_os(of: Option<&str>) -> Result<&'static str, String> {
    match of {
        Some(image) => parts::os_of(image).ok_or_else(|| format!("`{image}` is no runner image")),
        None => Ok(std::env::consts::OS),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// A check that could not run because a tool or the Git history is missing fails.
    pub strict: bool,
    /// Stop at the first failure.
    pub fail_fast: bool,
    /// `--since <revision>`, passed to the secret scan.
    pub since: Option<String>,
    /// `--part <names>`: only the rows of these parts; every row without it.
    pub parts: Option<Vec<Part>>,
    /// `--of <image>`, with `--part trace`: the image whose jobs' reports are judged.
    pub of: Option<String>,
}

/// The options `flags` give, or why they give none. The trace reads what other parts wrote, so
/// as a part it stands alone and names the image whose downloaded reports it judges.
pub fn options(flags: &[&str]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        let mut value = || {
            flags
                .next()
                .copied()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match *flag {
            "--strict" => options.strict = true,
            "--fail-fast" => options.fail_fast = true,
            "--since" => options.since = Some(value()?.to_owned()),
            "--part" if options.parts.is_none() => {
                options.parts = Some(parts::parse(value()?, &rows())?);
            }
            "--of" => options.of = Some(value()?.to_owned()),
            _ => return Err(format!("`{flag}` is not an option here")),
        }
    }
    let trace = options
        .parts
        .as_ref()
        .is_some_and(|parts| parts.contains(&Part::Trace));
    match (&options.of, trace) {
        (None, true) => Err(String::from(
            "the part `trace` judges the reports that other jobs uploaded, so it needs `--of \
             <image>`; for the reports on this machine run `cargo xtask trace`",
        )),
        (Some(_), false) => Err(String::from("`--of` goes with `--part trace` only")),
        (Some(_), true) if options.parts.as_ref().is_some_and(|parts| parts.len() != 1) => Err(
            String::from("the part `trace` runs alone, after every other part"),
        ),
        (Some(image), true) if !parts::JOBS.iter().any(|job| job.image == image) => {
            Err(format!("no job runs the checks on `{image}`"))
        }
        _ => Ok(options),
    }
}

/// The rows a run with these options has, in order.
fn selected(options: &Options) -> Vec<&'static Check> {
    let before = options.of.as_ref().map(|_| &PARTS_CHECK);
    let rows = CHECKS.iter().filter(|check| {
        options
            .parts
            .as_ref()
            .is_none_or(|parts| parts.contains(&check.part))
    });
    before.into_iter().chain(rows).collect()
}

/// What `--strict` makes of an outcome: "not run" fails; "not applicable" stays, because nothing
/// is missing that could be installed.
fn settle(outcome: Outcome, strict: bool) -> Outcome {
    match outcome {
        Outcome::NotRun(reason) if strict => {
            Outcome::Failed(format!("could not run (--strict): {reason}"))
        }
        outcome => outcome,
    }
}

/// How the table shows an outcome, with its detail.
fn label(outcome: &Outcome) -> (&'static str, &str) {
    match outcome {
        Outcome::Passed => (parts::PASSED, ""),
        Outcome::Failed(detail) => (parts::FAILED, detail.as_str()),
        Outcome::NotRun(detail) => (parts::NOT_RUN, detail.as_str()),
        Outcome::NotApplicable(detail) => (parts::NOT_APPLICABLE, detail.as_str()),
        Outcome::Skipped => (
            parts::NOT_RUN,
            "stopped after an earlier failure (--fail-fast)",
        ),
    }
}

/// The counts of a run: failed, not run, not applicable. Only "passed" counts as passed.
fn tally<'a>(outcomes: impl Iterator<Item = &'a Outcome>) -> (usize, usize, usize) {
    let (mut failed, mut not_run, mut not_applicable) = (0_usize, 0_usize, 0_usize);
    for outcome in outcomes {
        let count = match outcome {
            Outcome::Passed => continue,
            Outcome::Failed(_) => &mut failed,
            Outcome::NotRun(_) | Outcome::Skipped => &mut not_run,
            Outcome::NotApplicable(_) => &mut not_applicable,
        };
        *count = count.saturating_add(1);
    }
    (failed, not_run, not_applicable)
}

/// Why `check` is not applicable on `os` with the milestones `completed`, if it is.
pub fn not_applicable(check: &str, os: &str, completed: &[Milestone]) -> Option<String> {
    trace::bound_here(trace::PLATFORM_BOUND, os, completed)
        .into_iter()
        .find(|entry| entry.check == check)
        .map(trace::PlatformBound::describe)
}

pub fn run(options: Options, today: Date) -> Result<(), String> {
    // The trace of an earlier run must not stand in for this one.
    trace::remove_reports()?;
    parts::remove_record()?;
    for stale in ["target/trace/trace.json", "target/trace/trace.md"] {
        let path = repo::path(stale)?;
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("cannot remove {stale}: {error}"))?;
        }
    }
    let inputs = Inputs {
        today,
        strict: options.strict,
        since: options.since.clone(),
        of: options.of.clone(),
    };
    // Unreadable milestones exempt nothing: every row then runs (the `specs` row reports why).
    let completed = repo::completed().ok();
    let mut results: Vec<(&Check, Outcome, Duration)> = Vec::new();
    let mut stopped = false;
    for check in selected(&options) {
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
            None => {
                // In a workflow, nothing the row prints, nor any program it starts, is read as a
                // workflow command; the annotations below are printed after every region closed.
                let _commands_off = process::CommandsOff::start();
                settle(run_check(&check.action, &inputs), options.strict)
            }
        };
        if let Outcome::Failed(message) = &outcome {
            // The reason may quote files or a program's output, so it too is only text here; on
            // standard output, which alone keeps it inside the region.
            let _commands_off = process::CommandsOff::start();
            println!("{}: FAILED: {message}", check.name);
            stopped = options.fail_fast;
        }
        let elapsed = started.elapsed();
        if elapsed >= SLOW && annotations::in_a_workflow() {
            // Said at once: a job that is ended at its time limit prints no table.
            println!(
                "{}",
                annotations::notice_command(
                    &format!("{} took its time", check.name),
                    &format!("{:.1} minutes", elapsed.as_secs_f64() / 60.0),
                )
            );
        }
        results.push((check, outcome, elapsed));
    }

    let commands_off = process::CommandsOff::start();
    println!(
        "\n{:<14} {:<9} {:<14} {:>8}  Detail",
        "Check", "Covers", "Result", "Time"
    );
    let (failed, not_run, not_applicable) = tally(results.iter().map(|(_, outcome, _)| outcome));
    for (check, outcome, elapsed) in &results {
        let (label, detail) = label(outcome);
        // A failed command's reason may carry its diagnostic lines after the first line; the
        // table shows the first, and the annotations below show the rest.
        let detail = detail.lines().next().unwrap_or_default();
        let line = format!(
            "{:<14} {:<9} {:<14} {:>7.1}s  {detail}",
            check.name,
            check.requirement,
            label,
            elapsed.as_secs_f64()
        );
        println!("{}", line.trim_end());
    }
    // The annotations below are commands again.
    drop(commands_off);
    let mut recorded = Ok(());
    if let Some(parts) = &options.parts {
        let times: Vec<String> = results
            .iter()
            .map(|(check, _, elapsed)| {
                format!(
                    "{}: {:.1} minutes",
                    check.name,
                    elapsed.as_secs_f64() / 60.0
                )
            })
            .collect();
        annotations::defer_notice(
            &format!("Times of the part {}", parts::label(parts)),
            &times.join("\n"),
        );
        if options.of.is_none() {
            let ended = results
                .iter()
                .map(|(check, outcome, _)| (check.name.to_owned(), label(outcome).0))
                .collect();
            recorded = parts::write_record(options.strict, parts, ended);
        }
    }
    if failed > 0 && annotations::in_a_workflow() {
        // The job log is not public but annotations are, so say there what failed and why.
        let failed_checks: Vec<(String, String)> = results
            .iter()
            .filter_map(|(check, outcome, _)| match outcome {
                Outcome::Failed(reason) => Some((
                    format!("{} ({})", check.name, check.requirement),
                    reason.clone(),
                )),
                _ => None,
            })
            .collect();
        for command in annotations::build(&failed_checks, &annotations::failed_tests()) {
            println!("{command}");
        }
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
    if failed > 0 {
        Err(format!("{failed} required check(s) failed"))
    } else {
        // Without its record the part would count for nothing in the trace: say so here.
        recorded
    }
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
        Err(message) => Outcome::Failed(message),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CHECKS, Options, Outcome, REPORTS, judged_os, label, not_applicable, options, selected,
        settle, tally, web_smoke_row,
    };
    use crate::catalog::Milestone;
    use crate::ci::Ran;
    use crate::parts::Part;
    use crate::trace::{GATE_PROFILES, PLATFORM_BOUND};
    use firecraft_testkit::covers;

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
            settle(Outcome::NotRun(reason()), true),
            Outcome::Failed(message) if message == "could not run (--strict): no WebDriver"
        ));
        assert!(matches!(
            settle(Outcome::NotRun(reason()), false),
            Outcome::NotRun(_)
        ));
        for strict in [true, false] {
            assert!(matches!(
                settle(Outcome::NotApplicable(reason()), strict),
                Outcome::NotApplicable(_)
            ));
            assert!(matches!(settle(Outcome::Passed, strict), Outcome::Passed));
        }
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
        let no_driver = || Ok(Ran::NotRun(String::from("no WebDriver")));
        assert_eq!(
            web_smoke_row(&built, &no_driver, &unread),
            Ok(Ran::NotRun(String::from("no WebDriver")))
        );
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
    fn names(options: &Options) -> Vec<&'static str> {
        selected(options).iter().map(|check| check.name).collect()
    }

    #[test]
    fn without_a_part_every_row_runs_and_the_parts_together_run_each_once() {
        covers!("QA-093");
        let all: Vec<&str> = CHECKS.iter().map(|check| check.name).collect();
        assert_eq!(names(&options(&["--strict"]).unwrap()), all);
        let mut together: Vec<&str> = [
            &["--part", "static+tests"][..],
            &["--part", "contracts"],
            &["--part", "browser+desktop"],
            &["--part", "trace", "--of", "macos-15"],
        ]
        .iter()
        .flat_map(|flags| names(&options(flags).unwrap()))
        .collect();
        // The row that looks at the other jobs' records exists only where there are other jobs.
        let parts = together.iter().position(|name| *name == "parts").unwrap();
        together.remove(parts);
        assert_eq!(together.get(parts), Some(&"trace"));
        let mut sorted = all.clone();
        sorted.sort_unstable();
        together.sort_unstable();
        assert_eq!(together, sorted);
    }

    #[test]
    fn a_part_keeps_the_rows_that_need_each_other_together_and_in_order() {
        covers!("QA-093", "QA-074");
        let run = |part: &str| names(&options(&["--part", part]).unwrap());
        // The look for failure files sees only the files of the tests that ran beside it.
        assert_eq!(run("tests"), ["tests", "doc tests", "failure files"]);
        assert_eq!(run("contracts"), ["emulators", "keychain"]);
        assert_eq!(
            run("browser"),
            ["wasm size", "web hashes", "build paths", "web smoke"]
        );
        assert_eq!(run("desktop"), ["desktop"]);
        // The order is that of the whole run, however the parts are named.
        assert_eq!(run("tests+static"), run("static+tests"));
    }

    #[test]
    fn a_misspelt_empty_or_repeated_part_runs_nothing_and_is_an_error() {
        covers!("QA-093");
        for (flags, reason) in [
            (&["--part", "test"][..], "`test` is not a part"),
            (&["--part", ""], "`` is not a part"),
            (&["--part", "tests+"], "`` is not a part"),
            (&["--part", "Tests"], "`Tests` is not a part"),
            (&["--part", "tests,static"], "`tests,static` is not a part"),
            (&["--part", "tests+tests"], "named twice"),
            (&["--part"], "--part needs a value"),
            (&["--part", "tests", "--part", "static"], "not an option"),
            (&["--parts", "tests"], "not an option"),
            (&["--part", "trace"], "needs `--of"),
            (&["--of", "macos-15"], "with `--part trace` only"),
            (
                &["--part", "tests", "--of", "macos-15"],
                "with `--part trace` only",
            ),
            (&["--part", "tests+trace", "--of", "macos-15"], "runs alone"),
            (&["--part", "trace", "--of", "macos-99"], "no job runs"),
        ] {
            let error = options(flags).unwrap_err();
            assert!(error.contains(reason), "{flags:?}: {error}");
        }
    }

    #[test]
    fn the_trace_judges_the_reports_of_an_image_as_on_its_system() {
        covers!("QA-030", "QA-093");
        assert_eq!(judged_os(Some("windows-2025")), Ok("windows"));
        assert_eq!(judged_os(Some("macos-15")), Ok("macos"));
        assert_eq!(judged_os(Some("ubuntu-24.04")), Ok("linux"));
        assert_eq!(judged_os(None), Ok(std::env::consts::OS));
        assert!(judged_os(Some("solaris-11")).is_err());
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
            assert!(CHECKS[at(row)].part != Part::Trace, "{row}");
        }
        // A proof bound to a platform names the report of its own row.
        for entry in PLATFORM_BOUND {
            assert!(REPORTS.contains(&(entry.check, entry.profile)));
        }
    }
}
