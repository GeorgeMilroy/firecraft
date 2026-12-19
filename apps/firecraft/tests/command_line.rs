//! The desktop app refuses a command line it does not know, and its log says what was wrong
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

use firecraft_testkit::covers;

/// The app's exit code for a command line that is not valid.
const USAGE: i32 = 2;

/// Runs the app with `args`, its log in a directory of its own, and returns the exit code and
/// the log's text.
fn run(args: &[&str]) -> (Option<i32>, String) {
    let dir = std::env::temp_dir().join(format!(
        "firecraft-command-line-{}-{}",
        std::process::id(),
        args.len()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_firecraft"))
        .args(args)
        // The log goes to this directory on every platform (LOC-005 locations).
        .env("LOCALAPPDATA", &dir)
        .env("HOME", &dir)
        .env("XDG_STATE_HOME", &dir)
        .status()
        .expect("the app could not be started");
    let log = find_log(&dir)
        .map(|log| std::fs::read_to_string(log).unwrap())
        .unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    (status.code(), log)
}

#[test]
fn an_unknown_argument_is_refused_and_the_log_says_why_without_repeating_it() {
    covers!("ARC-080");
    let (code, log) = run(&["--open=secret-project-42"]);
    assert_eq!(code, Some(USAGE), "{log}");
    assert!(
        log.lines().any(|line| line.contains(
            "ERROR the command line is not valid reason=unknown_argument usage=firecraft \
             [--self-test]"
        )),
        "{log}"
    );
    assert!(!log.contains("secret-project-42"), "{log}");

    let (code, log) = run(&["--self-test", "extra"]);
    assert_eq!(code, Some(USAGE), "{log}");
    assert!(log.contains("reason=more_than_one_argument"), "{log}");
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
