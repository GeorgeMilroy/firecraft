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
//! A check can also not run, for one of two reasons, which the table keeps apart:
//!
//! - **not yet**: its subject does not exist yet, such as the web build. It does not fail, in
//!   any mode (QA-090). Whether the subject exists is decided from the repository each time (see
//!   [`subject_exists`]): once it exists and the check is still not written, the check fails,
//!   so that "not yet" cannot outlive its reason.
//! - **not run**: it could not run here, because a tool is missing (cargo-deny, cargo-nextest,
//!   Java, the Firebase CLI), a test report the trace needs is absent because its tests did not
//!   run, the Git history it compares against is (no merge base with `origin/main`), or
//!   `XTASK_NO_EMULATORS=1` forbids starting the emulators on this machine. It is never counted
//!   as passed. With `--strict`, which the workflows use, it fails.

use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, Instant};

use proc_macro2::{TokenStream, TokenTree};

use crate::date::Date;
use crate::{
    annotations, e2e, kc, layers, parity, process, registries, repo, secrets, sources, specs,
    trace, wasm, workflows,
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
    InProcess(fn(&Inputs) -> Result<Ran, String>),
    /// A required check whose subject a later work package adds, and that is not written yet:
    /// "not yet" while the subject is absent, failed once it exists.
    Pending(Subject),
}

/// What a check that is not written yet waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    /// The browser app's build: ARC-065 (size) and SEC-072 (hashes).
    WebBuild,
    /// A build that ships: SEC-089 (no build paths in the binaries).
    ReleaseBuild,
}

/// What the checks run with besides the repository.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub today: Date,
    /// The revision after which `secrets` scans the history; see `secrets::Range`.
    pub since: Option<String>,
}

/// The browser app's page: the web build exists once this file does (trunk builds from it).
const WEB_PAGE: &str = "apps/firecraft-web/index.html";
/// The desktop app's entry point: the release build exists once it starts the frame.
const DESKTOP_MAIN: &str = "apps/firecraft/src/main.rs";

/// Whether a pending check's subject exists in the repository at `root`.
///
/// These conditions stand in until the checks are written. The work package that adds the trunk
/// build of the browser app replaces the `WebBuild` rows with the ARC-065 and SEC-072 checks, and
/// the one that adds the release pipeline replaces the `ReleaseBuild` row with the SEC-089 check;
/// each removes its condition here. Until then, a subject that appears turns its row into a
/// failure, so the gap cannot pass unnoticed.
pub fn subject_exists(subject: Subject, root: &Path) -> bool {
    let web_page = root.join(WEB_PAGE).is_file();
    match subject {
        Subject::WebBuild => web_page,
        // The desktop app ships once it uses `eframe` (ARC-011): an identifier in the code, not a
        // word in a comment.
        Subject::ReleaseBuild => {
            web_page
                || std::fs::read_to_string(root.join(DESKTOP_MAIN)).is_ok_and(|text| {
                    TokenStream::from_str(&text).is_ok_and(|tokens| names(tokens, "eframe"))
                })
        }
    }
}

/// Whether a token stream names the identifier `name` anywhere.
fn names(tokens: TokenStream, name: &str) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => ident == name,
        TokenTree::Group(group) => names(group.stream(), name),
        _ => false,
    })
}

/// The outcome of a pending check, from whether its subject exists.
fn pending_outcome(subject: Subject, exists: bool) -> Outcome {
    let what = match subject {
        Subject::WebBuild => format!("the web build ({WEB_PAGE})"),
        Subject::ReleaseBuild => {
            format!("the release build ({WEB_PAGE}, or `eframe` used in {DESKTOP_MAIN})")
        }
    };
    if exists {
        Outcome::Failed(format!(
            "{what} exists, but this check is not implemented yet; add it to xtask"
        ))
    } else {
        Outcome::NotYet(format!("needs {what}, which does not exist yet"))
    }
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
        name: "secrets",
        requirement: "SEC-086",
        action: Action::InProcess(|inputs| secrets::run(inputs.since.as_deref())),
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
        name: "wasm size",
        requirement: "ARC-065",
        action: Action::Pending(Subject::WebBuild),
    },
    Check {
        name: "web hashes",
        requirement: "SEC-072",
        action: Action::Pending(Subject::WebBuild),
    },
    Check {
        name: "build paths",
        requirement: "SEC-089",
        action: Action::Pending(Subject::ReleaseBuild),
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
    let root = process::workspace_root()?;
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
        let outcome = match run_check(&check.action, &inputs, &root) {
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
    if not_yet > 0 {
        println!("{not_yet} check(s) wait for a subject that does not exist yet (QA-090).");
    }
    if failed > 0 {
        Err(format!("{failed} required check(s) failed"))
    } else {
        Ok(())
    }
}

fn run_check(action: &Action, inputs: &Inputs, root: &Path) -> Outcome {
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
        Action::Pending(subject) => {
            return pending_outcome(*subject, subject_exists(*subject, root));
        }
    };
    match result {
        Ok(Ran::Passed) => Outcome::Passed,
        Ok(Ran::NotRun(reason)) => Outcome::NotRun(reason),
        Err(message) => Outcome::Failed(message),
    }
}

#[cfg(test)]
mod tests {
    use super::{CHECKS, Outcome, Subject, pending_outcome, subject_exists};
    use firecraft_testkit::covers;
    use std::path::PathBuf;

    /// A directory of its own under the system's temporary directory, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("xtask-ci-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, path: &str, text: &str) {
            let file = self.0.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn label(outcome: &Outcome) -> &'static str {
        match outcome {
            Outcome::Passed => "passed",
            Outcome::Failed(_) => "failed",
            Outcome::NotRun(_) => "not run",
            Outcome::NotYet(_) => "not yet",
            Outcome::Skipped => "skipped",
        }
    }

    fn outcomes(root: &Scratch) -> [&'static str; 2] {
        [Subject::WebBuild, Subject::ReleaseBuild]
            .map(|subject| label(&pending_outcome(subject, subject_exists(subject, &root.0))))
    }

    #[test]
    fn a_pending_check_fails_once_its_subject_exists() {
        covers!("QA-093");
        let root = Scratch::new("pending");
        root.write(
            "apps/firecraft/src/main.rs",
            "//! Starts eframe later.\nfn main() {}\n",
        );
        assert_eq!(outcomes(&root), ["not yet", "not yet"]);
        root.write(
            "apps/firecraft/src/main.rs",
            "fn main() { let _ = eframe::run_native; }\n",
        );
        assert_eq!(outcomes(&root), ["not yet", "failed"]);
        root.write("apps/firecraft-web/index.html", "<!DOCTYPE html>\n");
        assert_eq!(outcomes(&root), ["failed", "failed"]);
    }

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
