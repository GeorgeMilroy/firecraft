//! Two processes over one store folder (ARC-045). The app itself is not started, for it would open
//! its window: this test starts itself again as the first and as the second start, which do what the
//! app does before it has a window.

#![cfg(not(target_arch = "wasm32"))]
#![allow(
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "test code: a failed unwrap is the report, and the stand-in tells its parent by its output"
)]

use std::io::{BufRead as _, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use firecraft_platform_native::{Start, SystemClock, begin};
use firecraft_ports::{Logger, RingBufferSink};
use firecraft_testkit::{TempDir, covers, profiles};

const FOLDER: &str = "FIRECRAFT_TEST_SECOND_START";

/// This program again, as one start of the app over `folder`.
fn start(folder: &Path) -> Command {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts this test program again, as another process"
    )]
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "a_start_of_the_app", "--ignored", "--nocapture"])
        .env(FOLDER, folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// The stand-in: it asks, and is the first when no one answers.
#[test]
#[ignore = "run by the test below, as a process of its own"]
fn a_start_of_the_app() {
    let Some(folder) = std::env::var_os(FOLDER) else {
        return;
    };
    let folder = Path::new(&folder);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let sink = Arc::new(RingBufferSink::default());
        let logger = Logger::new(sink, Arc::new(SystemClock::new()));
        let Start::First(first) = begin(folder, &logger).await.unwrap() else {
            println!("\nleaves");
            return;
        };
        println!("\nopens a window");
        let answers = Arc::clone(&first);
        let show = Arc::new(move || {
            answers.answer(|| {
                println!("\nshows its window");
                true
            });
        });
        // The parent ends it; this is for a parent that is gone.
        let long = std::time::Duration::from_secs(60);
        let _ = tokio::time::timeout(long, first.watch(show)).await;
    });
}

#[test]
fn a_second_process_leaves_and_the_first_shows_its_window() {
    covers!("ARC-045");
    let folder = TempDir::new("two-starts").unwrap();
    let mut first = profiles::leaves_none(&mut start(folder.path()))
        .spawn()
        .unwrap();
    let mut said = BufReader::new(first.stdout.take().unwrap()).lines();
    let mut waits_for = |line: &str| {
        let mut said = said.by_ref().map(Result::unwrap);
        assert!(said.any(|it| it == line), "it never said: {line}");
    };
    waits_for("opens a window");
    let second = start(folder.path()).output().unwrap();
    let output = String::from_utf8(second.stdout).unwrap();
    assert!(second.status.success());
    assert!(
        output.contains("leaves") && !output.contains("opens"),
        "{output}"
    );
    waits_for("shows its window");

    // One that was ended, however it ended, answers no more: the next start is the first.
    first.kill().unwrap();
    first.wait().unwrap();
    let mut next = profiles::leaves_none(&mut start(folder.path()))
        .spawn()
        .unwrap();
    let mut said = BufReader::new(next.stdout.take().unwrap()).lines();
    assert!(
        said.by_ref()
            .map(Result::unwrap)
            .any(|it| it == "opens a window")
    );
    next.kill().unwrap();
    next.wait().unwrap();
}
