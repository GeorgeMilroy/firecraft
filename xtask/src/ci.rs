//! `cargo xtask ci`: the required checks, run locally in the order continuous integration runs
//! them (QA-093).
//!
//! The order puts cheap, deterministic checks first, so that the common mistakes show in
//! seconds: formatting, then the scans of the dependency graph, the sources and the documents,
//! then the secret scan. Clippy and the tests follow; the trace needs the tests' report; the
//! WebAssembly build and the supply-chain check, which may download, come last.
//!
//! Every check runs, and every failure is reported; `--fail-fast` stops at the first one instead.
//!
//! A check can also not run, for one of two reasons, which the table keeps apart:
//!
//! - **not yet**: its subject does not exist yet, such as the web build. It does not fail, in
//!   any mode (QA-090).
//! - **not run**: it could not run here, because a tool is missing (cargo-deny, cargo-nextest) or
//!   the Git history it compares against is (no merge base with `origin/main`). It is never
//!   counted as passed. With `--strict`, which the workflows use, it fails.

use std::time::{Duration, Instant};

use crate::date::Date;
use crate::{kc, layers, parity, process, registries, repo, secrets, sources, specs, trace, wasm};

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
    /// Its subject does not exist yet (QA-090).
    NotYet(String),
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
    InProcess(fn(Date) -> Result<Ran, String>),
    /// A required check whose subject a later work package adds.
    NotYet(&'static str),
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
        action: Action::InProcess(|today| passed(kc::run(today))),
    },
    Check {
        name: "parity",
        requirement: "QA-039",
        action: Action::InProcess(|_| passed(parity::run())),
    },
    Check {
        name: "secrets",
        requirement: "SEC-086",
        action: Action::InProcess(|_| secrets::run()),
    },
    Check {
        name: "clippy",
        requirement: "SEC-088",
        action: Action::Cargo(&[
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--locked",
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
        name: "trace",
        requirement: "QA-030",
        action: Action::InProcess(|_| run_trace()),
    },
    Check {
        name: "wasm",
        requirement: "ARC-012",
        action: Action::InProcess(|_| passed(wasm::run())),
    },
    Check {
        name: "wasm size",
        requirement: "ARC-065",
        action: Action::NotYet("needs the web build, which does not exist yet"),
    },
    Check {
        name: "web hashes",
        requirement: "SEC-072",
        action: Action::NotYet("needs the web build, which does not exist yet"),
    },
    Check {
        name: "build paths",
        requirement: "SEC-089",
        action: Action::NotYet("needs the release build, which does not exist yet"),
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

/// The trace reads the report the tests step wrote. Without one (nextest missing), it cannot say
/// which tests passed, so it does not run rather than pass.
fn run_trace() -> Result<Ran, String> {
    let Ok(xml) = repo::read(trace::JUNIT) else {
        return Ok(Ran::NotRun(format!(
            "no test report at {}: cargo-nextest is not installed",
            trace::JUNIT
        )));
    };
    let results =
        crate::junit::parse(&xml).map_err(|error| format!("{}: {error}", trace::JUNIT))?;
    trace::report(Some(&results))?;
    // The parity check ran before the trace; now that the trace exists, show its verified rows.
    parity::run()?;
    Ok(Ran::Passed)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// A check that could not run because a tool or the Git history is missing fails.
    pub strict: bool,
    /// Stop at the first failure.
    pub fail_fast: bool,
}

pub fn run(options: Options, today: Date) -> Result<(), String> {
    // The trace of an earlier run must not stand in for this one.
    for stale in [
        trace::JUNIT,
        "target/trace/trace.json",
        "target/trace/trace.md",
    ] {
        let path = repo::path(stale)?;
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("cannot remove {stale}: {error}"))?;
        }
    }
    let mut results: Vec<(&Check, Outcome, Duration)> = Vec::new();
    let mut stopped = false;
    for check in CHECKS {
        if stopped {
            results.push((check, Outcome::Skipped, Duration::ZERO));
            continue;
        }
        println!("\n==> {} ({})", check.name, check.requirement);
        let started = Instant::now();
        let outcome = match run_check(&check.action, today) {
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
    let (mut failed, mut not_run, mut not_yet) = (0_usize, 0_usize, 0_usize);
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
            Outcome::NotYet(detail) => {
                not_yet = not_yet.saturating_add(1);
                ("not yet", detail.as_str())
            }
            Outcome::Skipped => {
                not_run = not_run.saturating_add(1);
                ("not run", "stopped after an earlier failure (--fail-fast)")
            }
        };
        let line = format!(
            "{:<14} {:<9} {:<10} {:>7.1}s  {detail}",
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
    if not_yet > 0 {
        println!("{not_yet} check(s) wait for a subject that does not exist yet (QA-090).");
    }
    if failed > 0 {
        Err(format!("{failed} required check(s) failed"))
    } else {
        Ok(())
    }
}

fn run_check(action: &Action, today: Date) -> Outcome {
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
        Action::InProcess(check) => check(today),
        Action::NotYet(reason) => return Outcome::NotYet((*reason).to_owned()),
    };
    match result {
        Ok(Ran::Passed) => Outcome::Passed,
        Ok(Ran::NotRun(reason)) => Outcome::NotRun(reason),
        Err(message) => Outcome::Failed(message),
    }
}
