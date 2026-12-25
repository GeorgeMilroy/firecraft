//! The stand-in `gcloud` of QA-057, as a program: the test kit copies it under a directory a test
//! made, as `gcloud`, or on Windows beside a generated `gcloud.cmd` that starts it, and it plays
//! the scenario file it finds beside itself (see `firecraft_testkit::standins::gcloud`), or, for
//! a start whose first argument is `version`, the version scenario when there is one.
//!
//! On each start it first appends one line to the record beside it: its arguments, its working
//! directory and the names of its environment's variables, never their values, so that a test
//! can assert exactly what FireCraft passed and nothing of the machine's environment is written.
//! When the test gave a salt beside it, the line also holds, for each variable, the SHA-256 digest
//! of the salt followed by the value, which the test compares with its own (SEC-120).
//! Then it writes the scenario's standard output and standard error, floods either stream if asked,
//! sleeps if asked (writing a byte to the record of heartbeats, and one to standard output, every
//! 50 ms, and ending as soon as standard output is closed), and exits with the scenario's status.
//!
//! When the scenario asks for a grandchild, it first starts a copy of itself with
//! [`GRANDCHILD_ARG`], which inherits its standard output and standard error, takes an exclusive
//! lock on a file beside it, writes its process id and then waits without writing anything,
//! until the test's guard asks it to exit, its folder is gone, or [`GRANDCHILD_LIFETIME`] has
//! passed. A process that writes would end by itself once the pipe closed and prove nothing; this
//! one ends only when the whole tree is ended (SEC-119). The stand-in waits for the process id
//! before it goes on, so that the run cannot end before the grandchild runs.
//!
//! The code under test ends it, often just as it exits, so it leaves no coverage profile: where it
//! was started to write one, it first replaces itself with a copy that writes none
//! ([`profiles::leave_none`]), and records the environment as it was given.
//!
//! It is a test program: it never runs in a release build (ARC-091), and it reads nothing but
//! its scenario.

use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use std::process::{Command, Stdio};
use std::time::Instant;

use firecraft_testkit::profiles;
use firecraft_testkit::standins::gcloud::{
    GRANDCHILD_ARG, GRANDCHILD_LIFETIME, GRANDCHILD_LOCK, GRANDCHILD_PID, GRANDCHILD_STOP,
    HEARTBEATS, RECORD, SALT, SCENARIO, Scenario, StartRecord, VERSION_SCENARIO, value_digest,
};

/// How often the grandchild looks for its stop file, and the stand-in for the grandchild's id.
const LOOK: Duration = Duration::from_millis(50);

/// How long the stand-in waits for its grandchild to run.
const GRANDCHILD_START: Duration = Duration::from_secs(20);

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
    let salt = match std::fs::read(folder.join(SALT)) {
        Ok(salt) => Some(salt),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let environment = profiles::given(std::env::vars_os().collect());
    let start = StartRecord {
        args: std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect(),
        working_directory: std::env::current_dir()?.to_string_lossy().into_owned(),
        // The names only: a value of the environment never reaches the record (SEC-120).
        variables: environment
            .iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect(),
        // A salted digest of each value, for the test to compare with its own; never the value.
        digests: salt.map_or_else(Vec::new, |salt| {
            environment
                .iter()
                .map(|(_, value)| value_digest(&salt, value))
                .collect()
        }),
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

/// Starts the grandchild, with standard output and standard error inherited, and waits until it
/// has written its process id.
fn start_grandchild(folder: &Path) -> io::Result<()> {
    // The child is not waited for: it is meant to outlive this program.
    #[expect(
        clippy::disallowed_methods,
        reason = "the stand-in for gcloud starts a grandchild, to show that the whole tree is ended"
    )]
    let _child = Command::new(std::env::current_exe()?)
        .arg(GRANDCHILD_ARG)
        .stdin(Stdio::null())
        .spawn()?;
    let started = Instant::now();
    while started.elapsed() < GRANDCHILD_START {
        if std::fs::metadata(folder.join(GRANDCHILD_PID)).is_ok_and(|m| m.len() > 0) {
            return Ok(());
        }
        std::thread::sleep(LOOK);
    }
    Err(io::Error::other("the grandchild did not start"))
}

/// The grandchild: holds its lock, says that it runs, and waits without writing to its streams.
fn grandchild(folder: &Path) -> io::Result<u8> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(folder.join(GRANDCHILD_LOCK))?;
    lock.lock()?;
    // Written whole under another name and then renamed, so that a reader never sees part of it.
    let partial = folder.join(format!("{GRANDCHILD_PID}.partial"));
    std::fs::write(&partial, std::process::id().to_string())?;
    std::fs::rename(&partial, folder.join(GRANDCHILD_PID))?;
    let started = Instant::now();
    while started.elapsed() < GRANDCHILD_LIFETIME
        && folder.is_dir()
        && !folder.join(GRANDCHILD_STOP).exists()
    {
        std::thread::sleep(LOOK);
    }
    drop(lock);
    Ok(0)
}

fn play(folder: &Path) -> io::Result<u8> {
    if std::env::args_os().nth(1).as_deref() == Some(GRANDCHILD_ARG.as_ref()) {
        return grandchild(folder);
    }
    record(folder)?;
    let version = folder.join(VERSION_SCENARIO);
    let file =
        if std::env::args_os().nth(1).as_deref() == Some("version".as_ref()) && version.is_file() {
            version
        } else {
            folder.join(SCENARIO)
        };
    let scenario = Scenario::from_text(&std::fs::read_to_string(file)?)?;
    if scenario.grandchild {
        start_grandchild(folder)?;
    }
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
    let played = profiles::leave_none()
        .and_then(|()| folder())
        .and_then(|folder| play(&folder));
    match played {
        Ok(status) => ExitCode::from(status),
        // A closed stream or a missing scenario: a status no scenario uses.
        Err(_) => ExitCode::from(125),
    }
}
