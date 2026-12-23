//! End-to-end test of the desktop app (PRD-002): its release binary starts, draws frames of the
//! app through its `wgpu` renderer in a hidden window, reads one back from the graphics adapter
//! with the self-test's marker and the app's own drawing in it, and exits with success
//! (`--self-test`).
//!
//! The same is asked of `firecraft-gpui`, the desktop program on the interface that is to replace
//! it (ADR-0019), against a release build of its own, which no release holds. That build has the
//! feature `gpui-readback`, without which its toolkit reads no frame back.
//!
//! It needs a display and a graphics adapter, which not every machine that runs the tests has: the
//! Linux runner of continuous integration has neither a display server nor a Vulkan or OpenGL
//! driver. It is therefore marked ignored on every platform, so that an ordinary test run never
//! lists it as passed, and it runs in the `desktop` row of `cargo xtask ci`, which builds the
//! release binaries, names them in `FIRECRAFT_DESKTOP_BINARY` and `FIRECRAFT_GPUI_BINARY` and runs
//! nextest's `desktop` profile. On Linux that row is "not applicable" until M11 (`PLATFORM_BOUND`
//! in `xtask/src/trace.rs`); Windows offers its software Direct3D 12 adapter where there is no GPU,
//! and macOS Metal.
//!
//! Where it runs and the app reports that no display or adapter is available (exit code 69), the
//! test fails and says so: a machine that cannot show the window cannot prove that it works.
//!
//! The self-test also checks, before its window opens, that the test-kit feature is absent and a
//! request over loopback (QA-054). On a runner of continuous integration (`GITHUB_ACTIONS` is
//! `true`) the test asks it to check a store of its own and a keychain round trip on its own item
//! as well, as `cargo xtask package verify` does from each packaged artifact; anywhere else it
//! does not ask, so that this machine's keychain is never touched, and the app reports those two
//! checks as not asked.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use firecraft_testkit::{TempDir, covers};

/// The app's exit code when no display or graphics adapter is available.
const UNAVAILABLE: i32 = 69;

/// How long the test waits for the app at most. The app's own watchdog ends it after 60 seconds
/// with the verdict `timeout` (exit code 14), so the app's verdict, not this bound, says why a
/// slow run failed; nextest ends the test after three minutes (`.config/nextest.toml`).
const BOUND: Duration = Duration::from_secs(120);

/// What the app names of its renderer, the graphics interface and the kind of adapter. A software
/// one is accepted: a runner without a graphics processor has nothing else.
const WGPU: &[&str] = &[
    " device=integrated ",
    " device=discrete ",
    " device=virtual ",
    " device=software ",
    " device=other ",
];

/// The same for the new interface, whose toolkit does not tell the kind of adapter on a Mac.
const GPUI: &[&str] = if cfg!(windows) {
    &[
        " backend=d3d11 device=software ",
        " backend=d3d11 device=hardware ",
    ]
} else {
    &[" backend=metal "]
};

/// The variable that asks the self-test for the store and keychain checks, and its value
/// (`apps/firecraft/src/system_check.rs`).
const ASK: (&str, &str) = ("FIRECRAFT_SELF_TEST_SYSTEM", "store-and-keychain");

/// Whether this run is on a runner of continuous integration, the only place where the store and
/// keychain checks are asked for.
fn on_a_runner() -> bool {
    std::env::var_os("GITHUB_ACTIONS").is_some_and(|value| value == "true")
}

/// The variable that names the binary to test: the release build, as PRD-002 asks. A debug build
/// (`CARGO_BIN_EXE_firecraft`) is not the program users run, so it never stands in.
const BINARY_ENV: &str = "FIRECRAFT_DESKTOP_BINARY";

/// The same for the program on the new interface.
const GPUI_BINARY_ENV: &str = "FIRECRAFT_GPUI_BINARY";

fn binary(variable: &str) -> PathBuf {
    let Some(path) = std::env::var_os(variable).filter(|path| !path.is_empty()) else {
        panic!(
            "{variable} is not set: this test runs against the release binary, which the \
             `desktop` row of `cargo xtask ci` builds and names there"
        );
    };
    let path = PathBuf::from(path);
    assert!(
        path.is_file(),
        "{variable} names {}, which is not a file",
        path.display()
    );
    path
}

#[test]
#[ignore = "needs a display and a graphics adapter; run it with --run-ignored only (see the module \
            documentation)"]
fn the_desktop_app_starts_draws_through_its_renderer_and_exits() {
    covers!(E: "PRD-002", "QA-054");
    draws_and_exits(&binary(BINARY_ENV), "wgpu", WGPU);
}

/// The same proof for the program that is to replace the app, ahead of it. QA-054 is about what is
/// packaged, and this is not.
#[test]
#[ignore = "needs a display and a graphics adapter; run it with --run-ignored only (see the module \
            documentation)"]
fn the_program_on_the_new_interface_draws_through_its_renderer_and_exits() {
    covers!(E: "PRD-002");
    draws_and_exits(&binary(GPUI_BINARY_ENV), "gpui", GPUI);
}

/// Runs the self-test of `binary`, which draws with `renderer` on one of `adapters`.
fn draws_and_exits(binary: &Path, renderer: &str, adapters: &[&str]) {
    // A directory of its own for the app's log, so that the test leaves nothing in the user's
    // profile.
    let scratch = TempDir::new("firecraft-self-test").unwrap();
    let asked = on_a_runner();
    // macOS finds the keychain of the user's login through HOME, so the keychain round trip
    // needs the runner's own: with another HOME there is no keychain to write to, and the check
    // fails at once. The app's log then goes to the runner's own Library, and is read there.
    let own_home = (asked && cfg!(target_os = "macos"))
        .then(|| std::env::var_os("HOME").map(PathBuf::from))
        .flatten();
    let started = Instant::now();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts the app it tests"
    )]
    let mut command = Command::new(binary);
    command
        .arg("--self-test")
        // The log goes to the scratch directory on every platform (LOC-005 locations).
        .env("LOCALAPPDATA", scratch.path())
        .env("XDG_STATE_HOME", scratch.path())
        // So does the temporary folder, where the store check makes and removes its store.
        .env("TMP", scratch.path())
        .env("TEMP", scratch.path())
        .env("TMPDIR", scratch.path())
        .env_remove(ASK.0);
    if own_home.is_none() {
        command.env("HOME", scratch.path());
    }
    if asked {
        command.env(ASK.0, ASK.1);
    }
    let output = command.output().expect("the app could not be started");
    let elapsed = started.elapsed();
    // The app logs its verdict, with the renderer, to its own log: in the scratch directory, or
    // under the runner's Library where its HOME was kept. The last lines are this run's.
    let logs = own_home.as_deref().map_or_else(
        || scratch.path().to_path_buf(),
        |home| home.join("Library").join("Logs").join("FireCraft"),
    );
    let log = find_log(&logs)
        .and_then(|log| std::fs::read_to_string(log).ok())
        .unwrap_or_default();
    let verdict = log
        .lines()
        .rev()
        .find(|line| line.contains("self-test finished"))
        .unwrap_or("(the app logged no verdict)");
    let checks = log
        .lines()
        .rev()
        .find(|line| line.contains("self-test system checks"))
        .unwrap_or("(the app logged no system checks)");
    match output.status.code() {
        Some(0) => {}
        Some(UNAVAILABLE) => panic!(
            "the app found no display or graphics adapter on this machine (exit code 69), so \
             this test cannot prove that it works here"
        ),
        // 10 to 16: the self-test's own verdicts, which the log names (see the exit codes in
        // apps/firecraft/src/lib.rs); 101: the app panicked, and the log ends with the note.
        other => panic!(
            "the self-test of {} failed with {other:?}: {checks}; {verdict}",
            binary.display()
        ),
    }
    assert!(elapsed < BOUND, "the self-test took {elapsed:?}");
    // QA-054: no test kit in the release build, a request over loopback, and on a runner the
    // store and the keychain round trip; elsewhere those two are not asked for.
    let expected = if asked {
        "testkit_absent=passed loopback=passed store=passed keychain=passed"
    } else {
        "testkit_absent=passed loopback=passed store=not_asked keychain=not_asked"
    };
    assert!(
        checks.contains("INFO self-test system checks ") && checks.ends_with(expected),
        "{checks}"
    );
    // Five frames or more were drawn, on an adapter of a kind the app names, and the one read
    // back from it held the marker and the app's own drawing.
    assert!(
        verdict.contains("INFO self-test finished frames=")
            && verdict.contains(&format!(" renderer={renderer} backend="))
            && adapters.iter().any(|adapter| verdict.contains(adapter))
            && verdict.contains(" canvas_permille=")
            && verdict.ends_with(" result=app_frame_read_back"),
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
