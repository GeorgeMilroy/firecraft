//! The tests against the Firebase emulators (QA-058, contract tests of Verify code C), shared by
//! `cargo xtask e2e` and the `emulators` row of `cargo xtask ci`, and the desktop app's self-test
//! (PRD-002, Verify code E), the `desktop` row of `cargo xtask ci` (see [`desktop_in_ci`]).
//!
//! Both run the same nextest command with the `e2e` profile, which writes
//! `target/nextest/e2e/junit.xml`; the trace reads that report for the tests of Verify code C.
//!
//! `ci` first looks for the prerequisites the way the test harness does, without starting
//! anything (see [`missing_prerequisites`]): a contributor without Java or the Firebase CLI gets
//! the reason in one line, and the row fails as one that could not run. Everything after that,
//! such as a CLI of the wrong version, an emulator that does not start or a failing test, is
//! reported by the harness and is a failure.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::ci::Ran;
use crate::junit::{self, Outcome};
use crate::{paths, process, repo, trace};

/// The nextest profile of the emulator tests (`.config/nextest.toml`).
pub const PROFILE: &str = "e2e";

/// The environment variable that, set to `1`, keeps the emulators from starting on this machine:
/// the `emulators` row of `ci` could not run, and so fails, and `cargo xtask e2e`
/// refuses. It exists for machines where starting the emulators is unsafe or unwanted.
pub const NO_EMULATORS_ENV: &str = "XTASK_NO_EMULATORS";

/// The environment variable that names the Firebase CLI. The harness reads the same one
/// (`CLI_ENV` in `crates/testkit/src/emulators/cli.rs`); it is repeated here because xtask uses
/// the test kit only in its own tests.
pub const CLI_ENV: &str = "FIRECRAFT_FIREBASE_CLI";

/// The file names the Firebase CLI can have in a `PATH` directory, as the harness looks for them:
/// on Windows the npm package installs a `firebase.cmd` shim and the standalone binary is an
/// `.exe`.
const fn cli_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["firebase.cmd", "firebase.exe", "firebase.bat"]
    } else {
        &["firebase"]
    }
}

/// The file names of the Java launcher the emulators start.
const fn java_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["java.exe"]
    } else {
        &["java"]
    }
}

/// What the prerequisite check looks at, as values, so that its tests do not depend on what is
/// installed on the machine that runs them.
pub struct Probe<'a> {
    /// The value of [`NO_EMULATORS_ENV`].
    pub no_emulators: Option<&'a OsStr>,
    /// Whether `cargo nextest` runs.
    pub nextest: bool,
    /// The value of [`CLI_ENV`].
    pub cli_env: Option<&'a OsStr>,
    /// The value of `PATH`.
    pub path: Option<&'a OsStr>,
    /// Whether a file exists.
    pub is_file: &'a dyn Fn(&Path) -> bool,
}

/// The first file among `names` in the directories of `path`.
fn on_path(path: Option<&OsStr>, names: &[&str], is_file: &dyn Fn(&Path) -> bool) -> bool {
    path.map(std::env::split_paths)
        .into_iter()
        .flatten()
        .any(|dir| names.iter().any(|name| is_file(&dir.join(name))))
}

/// Why the emulator tests cannot run here, one reason per missing prerequisite; empty when they
/// can. The Firebase CLI is looked for as the harness looks for it: the file named by
/// [`CLI_ENV`] when it is set and not empty (with no fallback to `PATH`, as in the harness),
/// otherwise a candidate name on `PATH`. Its version is not checked here: the harness checks it
/// and fails, because a wrong version is a broken setup rather than a missing one.
pub fn missing_prerequisites(probe: &Probe<'_>) -> Vec<String> {
    if let Some(refusal) = refused(probe.no_emulators) {
        return vec![refusal];
    }
    let mut missing = Vec::new();
    if !probe.nextest {
        missing.push(String::from("cargo-nextest is not installed"));
    }
    match probe.cli_env.filter(|value| !value.is_empty()) {
        Some(named) => {
            if !(probe.is_file)(Path::new(named)) {
                missing.push(format!(
                    "{CLI_ENV} names {}, which is not a file",
                    PathBuf::from(named).display()
                ));
            }
        }
        None => {
            if !on_path(probe.path, cli_names(), probe.is_file) {
                missing.push(format!(
                    "the Firebase CLI is not on PATH and {CLI_ENV} is not set"
                ));
            }
        }
    }
    if !on_path(probe.path, java_names(), probe.is_file) {
        missing.push(String::from("java is not on PATH"));
    }
    missing
}

/// Why the emulators must not start, when [`NO_EMULATORS_ENV`] is `1`.
fn refused(value: Option<&OsStr>) -> Option<String> {
    (value == Some(OsStr::new("1")))
        .then(|| format!("{NO_EMULATORS_ENV}=1: the emulators must not be started on this machine"))
}

/// Why the emulators must not start here, when [`NO_EMULATORS_ENV`] says so.
pub fn refused_here() -> Option<String> {
    refused(std::env::var_os(NO_EMULATORS_ENV).as_deref())
}

/// [`missing_prerequisites`] for this machine and this process's environment.
pub fn missing_here() -> Vec<String> {
    let no_emulators: Option<OsString> = std::env::var_os(NO_EMULATORS_ENV);
    let cli_env: Option<OsString> = std::env::var_os(CLI_ENV);
    let path: Option<OsString> = std::env::var_os("PATH");
    missing_prerequisites(&Probe {
        no_emulators: no_emulators.as_deref(),
        nextest: process::cargo_subcommand_installed("nextest"),
        cli_env: cli_env.as_deref(),
        path: path.as_deref(),
        is_file: &Path::is_file,
    })
}

/// Runs the emulator tests with nextest's `e2e` profile, with `extra` passed on to nextest.
pub fn run(extra: &[&str]) -> Result<(), String> {
    let mut args = vec![
        "nextest",
        "run",
        "--locked",
        "--package",
        "firecraft-testkit",
        "--features",
        "emulators,gui",
        "--profile",
        PROFILE,
        "--run-ignored",
        "only",
    ];
    args.extend_from_slice(extra);
    process::cargo(&args)
}

/// Fails unless the report `xml` shows at least one test that ran: a run that selected no test,
/// or skipped them all, proves nothing. `what` names the tests, `profile` the nextest profile.
pub fn check_ran(path: &str, xml: &str, what: &str, profile: &str) -> Result<(), String> {
    let results = junit::parse(xml).map_err(|error| format!("{path}: {error}"))?;
    if results.values().any(|outcome| *outcome != Outcome::Skipped) {
        Ok(())
    } else {
        Err(format!(
            "{path} shows that no {what} ran ({} listed, all skipped); the {profile} profile \
             selected nothing",
            results.len()
        ))
    }
}

/// The report at `path`, or `None` when there is none.
pub fn read_optional(path: &str) -> Result<Option<String>, String> {
    if repo::path(path)?.exists() {
        repo::read(path).map(Some)
    } else {
        Ok(None)
    }
}

/// The `emulators` row of `cargo xtask ci`: "not run", which fails the gate, when a prerequisite is missing, otherwise
/// the tests, which must pass and must have run at least one test.
pub fn run_in_ci() -> Result<Ran, String> {
    let path = trace::junit_path(PROFILE);
    row(&missing_here(), &|| run(&[]), &|| read_optional(&path))
}

/// The logic of the row, with the prerequisites found, the command that runs the tests and the
/// reader of their report given as values, so that its tests start nothing.
fn row(
    missing: &[String],
    run: &dyn Fn() -> Result<(), String>,
    read_report: &dyn Fn() -> Result<Option<String>, String>,
) -> Result<Ran, String> {
    if !missing.is_empty() {
        let refused = missing
            .iter()
            .any(|reason| reason.starts_with(NO_EMULATORS_ENV));
        let hint = if refused {
            ""
        } else {
            "; the emulator tests need cargo-nextest, the pinned Firebase CLI and Java 21"
        };
        return Ok(Ran::NotRun(format!("{}{hint}", missing.join("; "))));
    }
    run()?;
    let path = trace::junit_path(PROFILE);
    match read_report()? {
        Some(xml) => check_ran(&path, &xml, "emulator test", PROFILE).map(|()| Ran::Passed),
        None => Err(format!(
            "the emulator tests passed but wrote no report at {path}, so no test is known to have \
             run"
        )),
    }
}

/// The nextest profile of the desktop app's self-test (`.config/nextest.toml`), with a report of
/// its own, so that it never overwrites the emulator tests' report.
pub const DESKTOP_PROFILE: &str = "desktop";

/// The desktop app's package.
const DESKTOP_PACKAGE: &str = "firecraft";

/// The variable that names the binary the self-test starts: the release build (PRD-002).
/// `apps/firecraft/tests/self_test.rs` reads it, and fails without it.
pub const DESKTOP_BINARY_ENV: &str = "FIRECRAFT_DESKTOP_BINARY";

/// The desktop program on GPUI (ADR-0019), which no release holds, and the variable that names
/// its binary to the same tests.
pub const UNRELEASED_PROGRAM: &str = "firecraft-gpui";
pub const UNRELEASED_BINARY_ENV: &str = "FIRECRAFT_GPUI_BINARY";

/// The binaries the `desktop` row tests.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Desktops {
    /// The app that ships, from its release build.
    released: PathBuf,
    /// [`UNRELEASED_PROGRAM`], from a release build of its own.
    unreleased: PathBuf,
}

/// The `desktop` row of `cargo xtask ci`: the self-test (PRD-002) of the desktop app against its
/// release binary, and that of the program that is to replace it against a binary built the same
/// way, with the feature by which its toolkit reads a frame back. The app's binary is the `build paths` row's: the same `cargo build --release` with
/// the same flags, which cargo finds up to date and does not rebuild, so that the row can never
/// start a binary an earlier run left behind. The tests run with nextest's `desktop` profile,
/// which writes `target/nextest/desktop/junit.xml`; they must pass, and at least one must have
/// run.
///
/// Where the proof cannot be made (`trace::PLATFORM_BOUND`), `ci` does not call this.
pub fn desktop_in_ci() -> Result<Ran, String> {
    let path = trace::junit_path(DESKTOP_PROFILE);
    desktop_row(
        process::cargo_subcommand_installed("nextest"),
        &desktops,
        &run_desktop,
        &|| read_optional(&path),
    )
}

/// The logic of the `desktop` row, with the build, the test run and the reader of the report given
/// as values, so that its tests start nothing.
fn desktop_row(
    nextest: bool,
    build: &dyn Fn() -> Result<Desktops, String>,
    run: &dyn Fn(&Desktops) -> Result<(), String>,
    read_report: &dyn Fn() -> Result<Option<String>, String>,
) -> Result<Ran, String> {
    if !nextest {
        return Ok(Ran::NotRun(String::from(
            "cargo-nextest is not installed, and the desktop self-test runs only under it (the \
             `desktop` profile of .config/nextest.toml)",
        )));
    }
    let binaries = build()?;
    run(&binaries)?;
    let path = trace::junit_path(DESKTOP_PROFILE);
    match read_report()? {
        Some(xml) => {
            check_ran(&path, &xml, "desktop self-test", DESKTOP_PROFILE).map(|()| Ran::Passed)
        }
        None => Err(format!(
            "the desktop self-test passed but wrote no report at {path}, so no test is known to \
             have run"
        )),
    }
}

/// Both binaries, each built here.
fn desktops() -> Result<Desktops, String> {
    Ok(Desktops {
        released: release_desktop()?,
        unreleased: paths::build_unreleased()
            .map_err(|error| format!("release build of {UNRELEASED_PROGRAM}: {error}"))?,
    })
}

/// Builds the desktop app for release as `build paths` does, and returns its binary: the path
/// cargo itself reports for it, so that a target triple (`CARGO_BUILD_TARGET`, `build.target`) or
/// another target directory (`CARGO_TARGET_DIR`, `build.target-dir`) can never leave the row
/// testing an older binary at the usual place.
fn release_desktop() -> Result<PathBuf, String> {
    println!("The release build of the `build paths` row again; cargo rebuilds nothing up to date");
    let built = paths::build_programs(None, &[])?;
    let binary = built
        .get(DESKTOP_PACKAGE)
        .cloned()
        .ok_or_else(|| format!("the release build reported no program {DESKTOP_PACKAGE}"))?;
    if binary.is_file() {
        Ok(binary)
    } else {
        Err(format!(
            "the release build of {DESKTOP_PACKAGE} passed, but the binary cargo reported, {}, is \
             not a file",
            binary.display()
        ))
    }
}

/// The executable of the binary target `name` among cargo's JSON messages (`--message-format
/// json`): the `executable` of its one `compiler-artifact` message.
pub fn executable_of(messages: &str, name: &str) -> Result<PathBuf, String> {
    let mut found: Vec<PathBuf> = Vec::new();
    for line in messages.lines() {
        // Cargo writes one JSON object per line; a line that is not one is no artifact.
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let field = |value: &serde_json::Value, key: &str| value.get(key).cloned();
        let target = field(&message, "target").unwrap_or_default();
        let is_binary = target
            .get("kind")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));
        let is_artifact = message
            .get("reason")
            .is_some_and(|reason| reason == "compiler-artifact");
        if is_artifact && target.get("name").is_some_and(|found| found == name) && is_binary {
            match message
                .get("executable")
                .and_then(serde_json::Value::as_str)
            {
                Some(executable) => found.push(PathBuf::from(executable)),
                None => {
                    return Err(format!(
                        "cargo reported no executable for the binary {name}"
                    ));
                }
            }
        }
    }
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!(
            "cargo's messages name no executable for the binary {name}, so the binary to test is \
             unknown"
        )),
        _ => Err(format!(
            "cargo's messages name {} executables for the binary {name}, so the binary to test is \
             ambiguous",
            found.len()
        )),
    }
}

/// Runs the self-tests with nextest's `desktop` profile against `binaries`.
fn run_desktop(binaries: &Desktops) -> Result<(), String> {
    process::cargo_with_env(
        &[
            "nextest",
            "run",
            "--locked",
            "--package",
            DESKTOP_PACKAGE,
            "--profile",
            DESKTOP_PROFILE,
            "--run-ignored",
            "only",
        ],
        &[
            (DESKTOP_BINARY_ENV, binaries.released.as_os_str()),
            (UNRELEASED_BINARY_ENV, binaries.unreleased.as_os_str()),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::{
        CLI_ENV, Desktops, NO_EMULATORS_ENV, Probe, check_ran, cli_names, desktop_row,
        executable_of, java_names, missing_prerequisites, row,
    };
    use crate::ci::Ran;
    use firecraft_testkit::covers;
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    /// Two `PATH` directories that exist only in the probe's synthetic file list.
    fn dirs() -> [PathBuf; 2] {
        let base = std::env::temp_dir().join("xtask-e2e-probe");
        [base.join("tools"), base.join("jdk")]
    }

    fn path_value() -> OsString {
        std::env::join_paths(dirs()).unwrap()
    }

    /// The prerequisites missing when `files` are the only files that exist.
    fn missing(nextest: bool, cli_env: Option<&str>, files: &[PathBuf]) -> Vec<String> {
        refused_or_missing(None, nextest, cli_env, files)
    }

    fn refused_or_missing(
        no_emulators: Option<&str>,
        nextest: bool,
        cli_env: Option<&str>,
        files: &[PathBuf],
    ) -> Vec<String> {
        let no_emulators = no_emulators.map(OsString::from);
        let files: BTreeSet<PathBuf> = files.iter().cloned().collect();
        let is_file = move |path: &Path| files.contains(path);
        let path = path_value();
        let cli_env = cli_env.map(OsString::from);
        missing_prerequisites(&Probe {
            no_emulators: no_emulators.as_deref(),
            nextest,
            cli_env: cli_env.as_deref(),
            path: Some(&path),
            is_file: &is_file,
        })
    }

    fn cli() -> PathBuf {
        dirs()[0].join(cli_names()[0])
    }

    fn java() -> PathBuf {
        dirs()[1].join(java_names()[0])
    }

    #[test]
    fn every_prerequisite_present_means_the_tests_run() {
        covers!("QA-093");
        assert_eq!(missing(true, None, &[cli(), java()]), Vec::<String>::new());
        // An empty variable falls back to PATH, as in the harness.
        assert_eq!(
            missing(true, Some(""), &[cli(), java()]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn each_missing_prerequisite_is_named() {
        covers!("QA-093");
        assert_eq!(
            missing(false, None, &[cli(), java()]),
            ["cargo-nextest is not installed"]
        );
        assert_eq!(
            missing(true, None, &[java()]),
            [format!(
                "the Firebase CLI is not on PATH and {CLI_ENV} is not set"
            )]
        );
        assert_eq!(missing(true, None, &[cli()]), ["java is not on PATH"]);
        assert_eq!(missing(false, None, &[]).len(), 3);
    }

    #[test]
    fn the_variable_names_the_cli_without_falling_back_to_path() {
        covers!("QA-093");
        let named = std::env::temp_dir().join("xtask-e2e-probe/elsewhere/firebase.exe");
        let named_text = named.to_string_lossy().into_owned();
        assert_eq!(
            missing(true, Some(&named_text), &[named.clone(), java()]),
            Vec::<String>::new()
        );
        // The CLI on PATH does not stand in for a variable that names a missing file.
        let found = missing(true, Some(&named_text), &[cli(), java()]);
        assert_eq!(found.len(), 1);
        assert!(
            found[0].starts_with(&format!("{CLI_ENV} names ")),
            "{found:?}"
        );
    }

    #[test]
    fn a_report_in_which_no_test_ran_fails() {
        covers!("QA-093");
        let ran = r#"<testsuites tests="1"><testsuite name="firecraft-testkit::emulators">
            <testcase name="starts" classname="firecraft-testkit::emulators"/>
        </testsuite></testsuites>"#;
        assert_eq!(check_ran("r.xml", ran, "emulator test", "e2e"), Ok(()));
        let skipped = r#"<testsuites tests="1"><testsuite name="firecraft-testkit::emulators">
            <testcase name="starts" classname="firecraft-testkit::emulators"><skipped/></testcase>
        </testsuite></testsuites>"#;
        let empty = r#"<testsuites tests="0"></testsuites>"#;
        for xml in [skipped, empty] {
            let error = check_ran("r.xml", xml, "emulator test", "e2e").unwrap_err();
            assert!(error.contains("no emulator test ran"), "{error}");
            assert!(
                error.contains("the e2e profile selected nothing"),
                "{error}"
            );
        }
        // What is quoted of a broken report starts no line of its own.
        let broken = "<testsuites\n::error::q";
        let error = check_ran("r.xml", broken, "emulator test", "e2e").unwrap_err();
        assert!(error.starts_with(r"r.xml: unterminated `<testsuites\n::"));
        assert!(!error.contains('\n'), "{error:?}");
    }

    #[test]
    fn the_no_emulators_variable_keeps_them_from_starting() {
        covers!("QA-093");
        let refusal =
            format!("{NO_EMULATORS_ENV}=1: the emulators must not be started on this machine");
        assert_eq!(
            refused_or_missing(Some("1"), true, None, &[cli(), java()]),
            [refusal]
        );
        // Any other value, or none, leaves the decision to the prerequisites.
        for value in [None, Some(""), Some("0"), Some("yes")] {
            assert_eq!(
                refused_or_missing(value, true, None, &[cli(), java()]),
                Vec::<String>::new(),
                "{value:?}"
            );
        }
    }

    const RAN: &str = r#"<testsuites tests="1"><testsuite name="firecraft-testkit::emulators">
        <testcase name="starts"/></testsuite></testsuites>"#;

    /// The row with a stand-in for the nextest command: returns its result and whether the
    /// command was started.
    fn stand_in(
        missing: &[String],
        outcome: Result<(), String>,
        report: Option<&str>,
    ) -> (Result<Ran, String>, bool) {
        let started = Cell::new(false);
        let result = row(
            missing,
            &|| {
                started.set(true);
                outcome.clone()
            },
            &|| Ok(report.map(str::to_owned)),
        );
        (result, started.get())
    }

    #[test]
    fn the_row_passes_only_when_the_tests_ran_and_passed() {
        covers!("QA-093");
        assert_eq!(stand_in(&[], Ok(()), Some(RAN)), (Ok(Ran::Passed), true));
        // A missing prerequisite: "not run", and nothing is started.
        let (result, started) = stand_in(&[String::from("java is not on PATH")], Ok(()), Some(RAN));
        assert!(!started);
        assert!(
            matches!(&result, Ok(Ran::NotRun(reason)) if reason.starts_with("java is not on PATH; ")),
            "{result:?}"
        );
        // What the harness reports (a wrong CLI version, an emulator that does not start, a
        // failing test) makes nextest fail, and that is a failure, not "not run".
        let failed = Err(String::from("`cargo nextest run` failed (exit code: 100)"));
        assert_eq!(
            stand_in(&[], failed.clone(), Some(RAN)),
            (failed.map(|()| Ran::Passed), true)
        );
        // No report, or a report in which no test ran, is a failure.
        let (result, _) = stand_in(&[], Ok(()), None);
        assert!(result.unwrap_err().contains("wrote no report"));
        let (result, _) = stand_in(&[], Ok(()), Some(r#"<testsuites tests="0"></testsuites>"#));
        assert!(result.unwrap_err().contains("no emulator test ran"));
    }

    /// The `desktop` row with stand-ins: its result, the binary the tests were started with, and
    /// whether the build ran.
    fn desktop(
        nextest: bool,
        build: Result<&str, &str>,
        outcome: Result<(), String>,
        report: Option<&str>,
    ) -> (Result<Ran, String>, Option<PathBuf>, bool) {
        let built = Cell::new(false);
        let started = std::cell::RefCell::new(None);
        let result = desktop_row(
            nextest,
            &|| {
                built.set(true);
                build
                    .map(|released| Desktops {
                        released: PathBuf::from(released),
                        unreleased: PathBuf::from("target/release/firecraft-gpui"),
                    })
                    .map_err(str::to_owned)
            },
            &|binaries| {
                assert_eq!(
                    binaries.unreleased,
                    PathBuf::from("target/release/firecraft-gpui")
                );
                *started.borrow_mut() = Some(binaries.released.clone());
                outcome.clone()
            },
            &|| Ok(report.map(str::to_owned)),
        );
        (result, started.into_inner(), built.get())
    }

    #[test]
    fn the_desktop_row_tests_the_release_binary_and_passes_only_when_a_test_ran_and_passed() {
        covers!("QA-093");
        let release = "target/release/firecraft";
        let (result, binary, _) = desktop(true, Ok(release), Ok(()), Some(RAN));
        assert_eq!(result, Ok(Ran::Passed));
        assert_eq!(binary, Some(PathBuf::from(release)));
        // Without nextest: "not run", and nothing is built or started.
        let (result, binary, built) = desktop(false, Ok(release), Ok(()), Some(RAN));
        assert!(
            matches!(&result, Ok(Ran::NotRun(reason)) if reason.contains("cargo-nextest")),
            "{result:?}"
        );
        assert_eq!((binary, built), (None, false));
        // A failed release build fails the row, and no test starts.
        let (result, binary, _) = desktop(true, Err("the build failed"), Ok(()), Some(RAN));
        assert_eq!(result, Err(String::from("the build failed")));
        assert_eq!(binary, None);
        // A failed test, no report, or a report in which nothing ran, is a failure.
        let failed = Err(String::from("`cargo nextest run` failed (exit code: 100)"));
        let (result, _, _) = desktop(true, Ok(release), failed.clone(), Some(RAN));
        assert_eq!(result, failed.map(|()| Ran::Passed));
        let (result, _, _) = desktop(true, Ok(release), Ok(()), None);
        assert!(
            result
                .unwrap_err()
                .contains("wrote no report at target/nextest/desktop/")
        );
        let (result, _, _) = desktop(
            true,
            Ok(release),
            Ok(()),
            Some(r#"<testsuites tests="0"></testsuites>"#),
        );
        let error = result.unwrap_err();
        assert!(
            error.contains("no desktop self-test ran") && error.contains("the desktop profile"),
            "{error}"
        );
    }

    #[test]
    fn the_binary_to_test_is_the_one_cargo_reports() {
        covers!("QA-093");
        // A build for an explicit target triple into another target directory: the executable
        // is where cargo put it, not `target/release`.
        let built = "/home/builder/out/x86_64-unknown-linux-gnu/release/firecraft";
        let bin = format!(
            r#"{{"reason":"compiler-artifact","target":{{"name":"firecraft","kind":["bin"]}},"executable":"{built}"}}"#
        );
        let messages = format!(
            "{lib}\nnot json\n{bin}\n{done}\n",
            lib = r#"{"reason":"compiler-artifact","target":{"name":"firecraft_ui","kind":["lib"]},"executable":null}"#,
            done = r#"{"reason":"build-finished","success":true}"#,
        );
        assert_eq!(
            executable_of(&messages, "firecraft"),
            Ok(PathBuf::from(built))
        );
        // No artifact for the binary, or two, leave the binary unknown.
        let none = r#"{"reason":"build-finished","success":true}"#;
        assert!(
            executable_of(none, "firecraft")
                .unwrap_err()
                .contains("name no executable")
        );
        let line = format!(
            r#"{{"reason":"compiler-artifact","target":{{"name":"firecraft","kind":["bin"]}},"executable":"{built}"}}"#
        );
        let twice = format!("{line}\n{line}\n");
        assert!(
            executable_of(&twice, "firecraft")
                .unwrap_err()
                .contains("ambiguous")
        );
        // A library of the same name is not the binary, and does not hide it.
        let library = r#"{"reason":"compiler-artifact","target":{"name":"firecraft","kind":["lib"]},"executable":null}"#;
        assert!(executable_of(library, "firecraft").is_err());
        assert_eq!(
            executable_of(&format!("{library}\n{line}\n"), "firecraft"),
            Ok(PathBuf::from(built))
        );
    }
}
