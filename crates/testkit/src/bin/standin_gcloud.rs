//! The stand-in `gcloud` of QA-057, as a program: the test kit copies it under a directory a test
//! made, as `gcloud`, or on Windows beside a generated `gcloud.cmd` that starts it, and it plays
//! the scenario file it finds beside itself (see `firecraft_testkit::standins::gcloud`).
//!
//! On each start it first appends one line to the record beside it: its arguments, its working
//! directory and its environment, so that a test can assert exactly what FireCraft passed. Then it
//! writes the scenario's standard output and standard error, floods either stream if asked,
//! sleeps if asked (writing a byte to the record of heartbeats, and one to standard output, every
//! 50 ms, and ending as soon as standard output is closed), and exits with the scenario's status.
//!
//! It is a test program: it never runs in a release build (ARC-091), and it reads nothing but
//! its scenario.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use firecraft_testkit::standins::gcloud::{HEARTBEATS, RECORD, SCENARIO, Scenario, StartRecord};

fn folder() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| io::Error::other("the program has no folder"))
}

fn append(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(bytes)
}

fn record(folder: &Path) -> io::Result<()> {
    let start = StartRecord {
        args: std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect(),
        working_directory: std::env::current_dir()?.to_string_lossy().into_owned(),
        environment: std::env::vars_os()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect(),
    };
    let mut line = start.to_line();
    line.push('\n');
    append(&folder.join(RECORD), line.as_bytes())
}

fn flood(mut stream: impl Write, count: usize) -> io::Result<()> {
    let block = [b'f'; 4096];
    let mut left = count;
    while left > 0 {
        let now = left.min(block.len());
        stream.write_all(block.get(..now).unwrap_or_default())?;
        left = left.saturating_sub(now);
    }
    stream.flush()
}

fn play(folder: &Path) -> io::Result<u8> {
    record(folder)?;
    let scenario = Scenario::from_text(&std::fs::read_to_string(folder.join(SCENARIO))?)?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(&scenario.stdout)?;
    stdout.flush()?;
    let mut stderr = io::stderr().lock();
    stderr.write_all(&scenario.stderr)?;
    stderr.flush()?;
    flood(&mut stdout, scenario.flood_stdout)?;
    flood(&mut stderr, scenario.flood_stderr)?;
    let step = Duration::from_millis(50);
    let mut slept = Duration::ZERO;
    while slept < scenario.sleep {
        std::thread::sleep(step);
        slept = slept.saturating_add(step);
        append(&folder.join(HEARTBEATS), b".")?;
        // A reader that has gone away ends the program: the write fails.
        stdout.write_all(b".")?;
        stdout.flush()?;
    }
    Ok(scenario.exit)
}

fn main() -> ExitCode {
    match folder().and_then(|folder| play(&folder)) {
        Ok(status) => ExitCode::from(status),
        // A closed stream or a missing scenario: a status no scenario uses.
        Err(_) => ExitCode::from(125),
    }
}
