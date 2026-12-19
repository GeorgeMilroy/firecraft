//! End-to-end test of the desktop app (PRD-002): its release binary starts, draws frames of the
//! app through its `wgpu` renderer in a hidden window, reads one back from the graphics adapter
//! with the self-test's marker in it, and exits with success (`--self-test`).
//!
//! It needs a display and a graphics adapter, which not every machine that runs the tests has:
//! the Linux runner of continuous integration has neither a display server nor a Vulkan or
//! OpenGL driver. It is therefore marked ignored on every platform, so that an ordinary test run
//! never lists it as passed, and it runs in the `desktop` row of `cargo xtask ci`, which builds
//! the release binary, names it in `FIRECRAFT_DESKTOP_BINARY` and runs nextest's `desktop`
//! profile. On Linux that row is "not applicable" until M11 (`PLATFORM_BOUND` in
//! `xtask/src/trace.rs`); Windows offers its software Direct3D 12 adapter where there is no GPU,
//! and macOS Metal.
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

/// The variable that names the binary to test: the release build, as PRD-002 asks. A debug build
/// (`CARGO_BIN_EXE_firecraft`) is not the program users run, so it never stands in.
const BINARY_ENV: &str = "FIRECRAFT_DESKTOP_BINARY";

fn binary() -> PathBuf {
    let Some(path) = std::env::var_os(BINARY_ENV).filter(|path| !path.is_empty()) else {
        panic!(
            "{BINARY_ENV} is not set: this test runs against the release binary, which the \
             `desktop` row of `cargo xtask ci` builds and names there"
        );
    };
    let path = PathBuf::from(path);
    assert!(
        path.is_file(),
        "{BINARY_ENV} names {}, which is not a file",
        path.display()
    );
    path
}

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
    let binary = binary();
    let scratch = Scratch::new();
    let started = Instant::now();
    let output = Command::new(&binary)
        .arg("--self-test")
        // The log goes to the scratch directory on every platform (LOC-005 locations).
        .env("LOCALAPPDATA", &scratch.0)
        .env("HOME", &scratch.0)
        .env("XDG_STATE_HOME", &scratch.0)
        .output()
        .expect("the app could not be started");
    let elapsed = started.elapsed();
    // The app logs its verdict, with the renderer, to its own log in the scratch directory.
    let log = find_log(&scratch.0)
        .and_then(|log| std::fs::read_to_string(log).ok())
        .unwrap_or_default();
    let verdict = log
        .lines()
        .find(|line| line.contains("self-test finished"))
        .unwrap_or("(the app logged no verdict)");
    match output.status.code() {
        Some(0) => {}
        Some(UNAVAILABLE) => panic!(
            "the app found no display or graphics adapter on this machine (exit code 69), so \
             this test cannot prove that it works here"
        ),
        other => panic!(
            "the self-test of {} failed with {other:?}: {verdict}",
            binary.display()
        ),
    }
    assert!(
        elapsed < Duration::from_secs(60),
        "the self-test took {elapsed:?}"
    );
    // Five frames or more were drawn, and the one read back from the adapter held the marker.
    assert!(
        verdict.contains("INFO self-test finished frames=")
            && verdict.contains(" renderer=wgpu backend=")
            && verdict.ends_with(" result=marker_read_back"),
        "{verdict}"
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
