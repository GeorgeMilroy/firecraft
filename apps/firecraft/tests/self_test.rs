//! End-to-end test of the desktop app: the built binary starts, draws frames through its
//! renderer in a hidden window, and exits with success (`--self-test`).
//!
//! It needs a display and a graphics adapter, which not every machine that runs the tests has:
//! the Linux runner of continuous integration has neither a display server nor a Vulkan or
//! OpenGL driver. It is therefore marked ignored on every platform, so that an ordinary test run
//! lists it as skipped, never as passed, and it runs only where it is asked for:
//! `cargo nextest run --locked --package firecraft --profile e2e --ignore-default-filter
//! -E 'binary(self_test)' --run-ignored only`. The `ci` job of `.github/workflows/checks.yml`
//! does that on Windows (which offers its software Direct3D 12 adapter where there is no GPU)
//! and macOS (Metal).
//!
//! Where it runs and the app reports that no display or adapter is available (exit code 69), the
//! test fails and says so: a machine that cannot show the window cannot prove that it works.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use firecraft_testkit::covers;

/// The app's exit code when no display or graphics adapter is available.
const UNAVAILABLE: i32 = 69;

/// A directory of its own for the app's log, removed when dropped, so that the test leaves
/// nothing in the user's profile.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("firecraft-self-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "needs a display and a graphics adapter; run it with --run-ignored only (see the module \
            documentation)"]
fn the_desktop_app_starts_draws_through_its_renderer_and_exits() {
    covers!(E: "PRD-002");
    let scratch = Scratch::new();
    let started = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_firecraft"))
        .arg("--self-test")
        // The log goes to the scratch directory on every platform (LOC-005 locations).
        .env("LOCALAPPDATA", &scratch.0)
        .env("HOME", &scratch.0)
        .env("XDG_STATE_HOME", &scratch.0)
        .output()
        .expect("the app could not be started");
    let elapsed = started.elapsed();
    match output.status.code() {
        Some(0) => {}
        Some(UNAVAILABLE) => panic!(
            "the app found no display or graphics adapter on this machine (exit code 69), so \
             this test cannot prove that it works here"
        ),
        other => panic!("the self-test failed with {other:?}"),
    }
    assert!(
        elapsed < Duration::from_secs(60),
        "the self-test took {elapsed:?}"
    );
    // The app logged the verdict, with the renderer, to its own log in the scratch directory.
    let log = find_log(&scratch.0).expect("the app wrote no log");
    let text = std::fs::read_to_string(log).unwrap();
    assert!(
        text.lines()
            .any(|line| line.contains("INFO self-test finished frames=5 renderer=wgpu backend=")),
        "{text}"
    );
}

/// The current log file below `dir`, wherever the platform puts it.
fn find_log(dir: &std::path::Path) -> Option<PathBuf> {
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
