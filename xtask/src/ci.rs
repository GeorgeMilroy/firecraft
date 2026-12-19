//! `cargo xtask ci`: the required checks, run locally in the order continuous integration runs
//! them (QA-093).
//!
//! The run stops at the first failure. A check whose tool is not installed, or which does not
//! exist yet, is reported as "not run" and never as passed (QA-090).

use std::time::{Duration, Instant};

use crate::{layers, process, wasm};

/// What happened to one check.
enum Outcome {
    Passed,
    Failed(String),
    NotRun(String),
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
    /// The tests: nextest when it is installed, `cargo test` otherwise.
    Tests,
    /// A check implemented in this program.
    InProcess(fn() -> Result<(), String>),
    /// A required check that a later work package adds.
    NotImplemented,
}

struct Check {
    name: &'static str,
    requirement: &'static str,
    action: Action,
}

const CHECKS: &[Check] = &[
    Check {
        name: "format",
        requirement: "QA-093",
        action: Action::Cargo(&["fmt", "--all", "--", "--check"]),
    },
    Check {
        name: "clippy",
        requirement: "SEC-088",
        action: Action::Cargo(&[
            "clippy",
            "--workspace",
            "--all-targets",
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
        action: Action::Cargo(&["test", "--workspace", "--doc", "--locked"]),
    },
    Check {
        name: "layers",
        requirement: "ARC-010",
        action: Action::InProcess(layers::run),
    },
    Check {
        name: "wasm",
        requirement: "ARC-012",
        action: Action::InProcess(wasm::run),
    },
    Check {
        name: "wasm size",
        requirement: "ARC-065",
        action: Action::NotImplemented,
    },
    Check {
        name: "web hashes",
        requirement: "SEC-072",
        action: Action::NotImplemented,
    },
    Check {
        name: "dependencies",
        requirement: "SEC-080",
        action: Action::CargoTool {
            tool: "deny",
            args: &["deny", "check"],
        },
    },
    Check {
        name: "secrets",
        requirement: "SEC-086",
        action: Action::NotImplemented,
    },
    Check {
        name: "specs",
        requirement: "QA-036",
        action: Action::NotImplemented,
    },
    Check {
        name: "trace",
        requirement: "QA-030",
        action: Action::NotImplemented,
    },
];

pub fn run() -> Result<(), String> {
    let mut results: Vec<(&Check, Outcome, Duration)> = Vec::new();
    let mut stopped = false;
    for check in CHECKS {
        if stopped {
            let outcome = Outcome::NotRun(String::from("stopped after an earlier failure"));
            results.push((check, outcome, Duration::ZERO));
            continue;
        }
        println!("\n==> {} ({})", check.name, check.requirement);
        let started = Instant::now();
        let outcome = run_check(&check.action);
        if matches!(outcome, Outcome::Failed(_)) {
            stopped = true;
        }
        results.push((check, outcome, started.elapsed()));
    }

    println!(
        "\n{:<14} {:<9} {:<10} {:>8}  Detail",
        "Check", "Covers", "Result", "Time"
    );
    let mut failed = 0_usize;
    let mut not_run = 0_usize;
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
    if failed > 0 {
        Err(String::from("a required check failed"))
    } else {
        Ok(())
    }
}

fn run_check(action: &Action) -> Outcome {
    let result = match action {
        Action::Cargo(args) => process::cargo(args),
        Action::CargoTool { tool, args } => {
            if !process::cargo_subcommand_installed(tool) {
                return Outcome::NotRun(format!("cargo-{tool} is not installed"));
            }
            process::cargo(args)
        }
        Action::Tests => {
            if process::cargo_subcommand_installed("nextest") {
                process::cargo(&["nextest", "run", "--workspace", "--locked"])
            } else {
                println!("cargo-nextest is not installed; running `cargo test` instead");
                process::cargo(&["test", "--workspace", "--all-targets", "--locked"])
            }
        }
        Action::InProcess(check) => check(),
        Action::NotImplemented => {
            return Outcome::NotRun(String::from("not implemented yet"));
        }
    };
    match result {
        Ok(()) => Outcome::Passed,
        Err(message) => Outcome::Failed(message),
    }
}
