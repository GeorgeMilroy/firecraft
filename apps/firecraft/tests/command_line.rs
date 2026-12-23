//! Each desktop program refuses a command line it does not know, and its log says what was wrong
//! (the release build on Windows has no console to print to). It needs no display: the app stops
//! before it opens a window.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use firecraft_testkit::{TempDir, covers};

/// The app's exit code for a command line that is not valid.
const USAGE: i32 = 2;

/// The variable that names the data folder of a build with the test-only `testkit` feature.
const TEST_FOLDER: &str = "FIRECRAFT_TEST_DATA_DIR";

/// The desktop programs of this build, each with how it is called: the one that ships, and the one
/// that is to replace it where its feature is on.
const PROGRAMS: &[(&str, &str)] = &[
    (env!("CARGO_BIN_EXE_firecraft"), "firecraft"),
    #[cfg(feature = "gpui-interface")]
    (env!("CARGO_BIN_EXE_firecraft-gpui"), "firecraft-gpui"),
];

/// Runs `program` with `args`, its log in a directory of its own, and returns the exit code and
/// the log's text.
fn run(program: &str, args: &[&str]) -> (Option<i32>, String) {
    let dir = TempDir::new("firecraft-command-line").unwrap();
    let dir = dir.path();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts the app it tests"
    )]
    let status = Command::new(program)
        .args(args)
        // The log goes to this directory on every platform (LOC-005 locations).
        .env("LOCALAPPDATA", dir)
        .env("HOME", dir)
        .env("XDG_STATE_HOME", dir)
        .env_remove(TEST_FOLDER)
        .status()
        .expect("the app could not be started");
    let log = find_log(dir)
        .map(|log| std::fs::read_to_string(log).unwrap())
        .unwrap_or_default();
    (status.code(), log)
}

#[test]
fn an_unknown_argument_is_refused_and_the_log_says_why_without_repeating_it() {
    covers!("ARC-080");
    for (program, name) in PROGRAMS {
        let (code, log) = run(program, &["--open=secret-project-42"]);
        assert_eq!(code, Some(USAGE), "{log}");
        let expected = format!(
            "ERROR the command line is not valid reason=unknown_argument usage={name} [--self-test]"
        );
        assert!(log.lines().any(|line| line.ends_with(&expected)), "{log}");
        assert!(!log.contains("secret-project-42"), "{log}");

        let (code, log) = run(program, &["--self-test", "extra"]);
        assert_eq!(code, Some(USAGE), "{log}");
        assert!(log.contains("reason=more_than_one_argument"), "{log}");
    }
}

/// A test build that is given a data folder leaves nothing in the user's own folders, the log
/// included; any other build does not read the variable, and nothing appears in the folder it
/// names (LOC-017, ARC-091).
#[test]
fn the_log_goes_to_the_trial_folder_in_a_test_build_only() {
    covers!("ARC-080", "ARC-091");
    for (program, _) in PROGRAMS {
        let users = TempDir::new("firecraft-users-folders").unwrap();
        let trial = TempDir::new("firecraft-trial").unwrap();
        #[expect(
            clippy::disallowed_methods,
            reason = "the test starts the app it tests"
        )]
        let status = Command::new(program)
            .arg("--not-an-argument")
            .env("LOCALAPPDATA", users.path())
            .env("HOME", users.path())
            .env("XDG_STATE_HOME", users.path())
            .env(TEST_FOLDER, trial.path())
            .status()
            .expect("the app could not be started");
        assert_eq!(status.code(), Some(USAGE));
        let (used, untouched) = if cfg!(feature = "testkit") {
            (&trial, &users)
        } else {
            (&users, &trial)
        };
        assert!(find_log(used.path()).is_some(), "{program}: no log");
        assert_eq!(
            std::fs::read_dir(untouched.path()).unwrap().count(),
            0,
            "{program}: something was left in the other folder"
        );
    }
}

/// The current log file below `dir`, wherever the platform puts it.
fn find_log(dir: &Path) -> Option<PathBuf> {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|name| name == "firecraft.log") {
                return Some(path);
            }
        }
    }
    None
}
