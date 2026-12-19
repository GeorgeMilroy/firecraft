//! `cargo xtask ci`: the required checks, run locally in the order continuous integration runs
//! them (QA-093).
//!
//! The order puts cheap, deterministic checks first, so that the common mistakes show in
//! seconds: formatting, then the scans of the dependency graph, the sources and the documents,
//! then the secret scan. Clippy and the tests follow, then the tests against the Firebase
//! emulators (QA-058), which need Java and the Firebase CLI; the trace needs the reports of both;
//! the WebAssembly build and the supply-chain check, which may download, come last.
//!
//! Every check runs, and every failure is reported; `--fail-fast` stops at the first one instead.
//!
//! A check can also **not run**: it could not run here, because a tool is missing (cargo-deny,
//! cargo-nextest, Java, the Firebase CLI, Trunk and its tools), a test report the trace needs is
//! absent because its tests did not run, the Git history it compares against is (no merge base
//! with `origin/main`), or `XTASK_NO_EMULATORS=1` forbids starting the emulators on this machine.
//! It is never counted as passed. With `--strict`, which the workflows use, it fails.

use std::time::{Duration, Instant};

use crate::date::Date;
use crate::{
    annotations, e2e, kc, layers, licenses, parity, paths, process, registries, repo, secrets,
    sources, specs, trace, wasm, web, workflows,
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
    /// The revision after which `secrets` scans the history; see `secrets::Range`.
    pub since: Option<String>,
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
        name: "workflows",
        requirement: "SEC-083",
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
        requirement: "QA-090",
        action: Action::InProcess(|_| passed(crate::rules::run())),
    },
    Check {
        name: "licenses",
        requirement: "UX-166",
        action: Action::InProcess(|_| passed(licenses::run(false))),
    },
    Check {
        name: "secrets",
        requirement: "SEC-086",
        action: Action::InProcess(|inputs| secrets::run(inputs.since.as_deref())),
    },
    Check {
        name: "clippy",
        requirement: "SEC-088",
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
        action: Action::Tests,
    },
    Check {
        // nextest does not run documentation tests, so they run on their own in either case.
        name: "doc tests",
        requirement: "QA-030",
        action: Action::Cargo(&["test", "--workspace", "--doc", "--all-features", "--locked"]),
    },
    Check {
        // The same command as `cargo xtask e2e`. It writes the e2e report, from which the trace
        // learns the results of the tests of Verify code E.
        name: "emulators",
        requirement: "QA-058",
        action: Action::InProcess(|_| e2e::run_in_ci()),
    },
    Check {
        name: "trace",
        requirement: "QA-030",
        action: Action::InProcess(|inputs| run_trace(inputs.today)),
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
        name: "dependencies",
        requirement: "SEC-080",
        action: Action::CargoTool {
            tool: "deny",
            args: &["deny", "--locked", "check"],
        },
    },
];

/// The trace reads the reports the test steps wrote. Without the `ci` report (nextest missing),
/// it cannot say which tests passed, so it does not run rather than pass. Without the `e2e`
/// report (the emulator tests did not run), the requirements due that wait only for it are not
/// judged, and the trace reports "not run" rather than a failure; see `trace::build`.
fn run_trace(today: Date) -> Result<Ran, String> {
    let ci_report = trace::junit_path(trace::CI_PROFILE);
    if !repo::path(&ci_report)?.exists() {
        return Ok(Ran::NotRun(format!(
            "no test report at {ci_report}: cargo-nextest is not installed"
        )));
    }
    // Every report was removed before the tests ran, so whatever exists now is this run's.
    let (results, read) = trace::read_reports(trace::Age::Fresh)?;
    let ran = trace::report(results.as_ref(), &read, today)?;
    // The parity check ran before the trace; now that the trace exists, show its verified rows.
    parity::run()?;
    Ok(ran)
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// A check that could not run because a tool or the Git history is missing fails.
    pub strict: bool,
    /// Stop at the first failure.
    pub fail_fast: bool,
    /// `--since <revision>`, passed to the secret scan.
    pub since: Option<String>,
}

pub fn run(options: Options, today: Date) -> Result<(), String> {
    // The trace of an earlier run must not stand in for this one.
    trace::remove_reports()?;
    for stale in ["target/trace/trace.json", "target/trace/trace.md"] {
        let path = repo::path(stale)?;
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("cannot remove {stale}: {error}"))?;
        }
    }
    let inputs = Inputs {
        today,
        since: options.since.clone(),
    };
    let mut results: Vec<(&Check, Outcome, Duration)> = Vec::new();
    let mut stopped = false;
    for check in CHECKS {
        if stopped {
            results.push((check, Outcome::Skipped, Duration::ZERO));
            continue;
        }
        println!("\n==> {} ({})", check.name, check.requirement);
        let started = Instant::now();
        let outcome = match run_check(&check.action, &inputs) {
            Outcome::NotRun(reason) if options.strict => {
                Outcome::Failed(format!("could not run (--strict): {reason}"))
            }
            outcome => outcome,
        };
        if let Outcome::Failed(message) = &outcome {
            eprintln!("{}: FAILED: {message}", check.name);
            stopped = options.fail_fast;
        }
        results.push((check, outcome, started.elapsed()));
    }

    println!(
        "\n{:<14} {:<9} {:<10} {:>8}  Detail",
        "Check", "Covers", "Result", "Time"
    );
    let (mut failed, mut not_run) = (0_usize, 0_usize);
    for (check, outcome, elapsed) in &results {
        let (label, detail) = match outcome {
            Outcome::Passed => ("passed", ""),
            Outcome::Failed(detail) => {
                failed = failed.saturating_add(1);
                ("FAILED", detail.as_str())
            }
            Outcome::NotRun(detail) => {
                not_run = not_run.saturating_add(1);
                ("not run", detail.as_str())
            }
            Outcome::Skipped => {
                not_run = not_run.saturating_add(1);
                ("not run", "stopped after an earlier failure (--fail-fast)")
            }
        };
        // A failed command's reason may carry its diagnostic lines after the first line; the
        // table shows the first, and the annotations below show the rest.
        let detail = detail.lines().next().unwrap_or_default();
        let line = format!(
            "{:<14} {:<9} {:<10} {:>7.1}s  {detail}",
            check.name,
            check.requirement,
            label,
            elapsed.as_secs_f64()
        );
        println!("{}", line.trim_end());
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
    if failed > 0 {
        Err(format!("{failed} required check(s) failed"))
    } else {
        Ok(())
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
    use super::CHECKS;
    use firecraft_testkit::covers;

    #[test]
    fn the_emulator_tests_run_after_the_tests_and_before_the_trace() {
        covers!("QA-093");
        let names: Vec<&str> = CHECKS.iter().map(|check| check.name).collect();
        let at = |name: &str| names.iter().position(|found| *found == name).unwrap();
        assert!(at("tests") < at("emulators"));
        assert!(at("doc tests") < at("emulators"));
        assert!(at("emulators") < at("trace"));
        assert_eq!(CHECKS[at("emulators")].requirement, "QA-058");
    }
}
