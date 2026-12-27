//! The checks that carry QA-050's duties, proven with stand-in CLIs: a script run by `cmd` on
//! Windows and by `sh` elsewhere, which answers `--version` with the pinned version and then plays
//! one scenario, and a stand-in hub served by the test. No Java and no real CLI is needed, so these
//! run in the ordinary test run.
//!
//! Every scenario that fails also starts a detached background process carrying a unique marker,
//! as the CLI starts its Java emulators, and every test checks, with a process listing of its own,
//! that nothing carrying the marker is left and that no suite directory is left.

use std::ffi::OsString;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::config::Ports;
use super::{EmulatorSuite, HarnessError, Launch, Options, READY_LINE, Service, cli};

/// The SHA-256 of `abc`, the content of the stand-in emulator file.
const SHA256_ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

/// A text that occurs nowhere else, for finding the processes a test started.
pub fn marker() -> String {
    format!(
        "firecraftmarker{}x{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

/// The processes whose command line contains `marker`, listed by code of the tests rather than
/// by the harness, so that the check does not share the code it checks. It only reads the list.
pub fn listed_with(marker: &str) -> Vec<String> {
    let output = if cfg!(windows) {
        Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_Process | ForEach-Object { \
                 '{0} {1}' -f $_.ProcessId, $_.CommandLine }",
            ])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    } else {
        Command::new("ps")
            .args(["-A", "-ww", "-o", "pid=,args="])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| line.contains(marker))
        // `ps` and PowerShell themselves do not carry the marker, but be sure.
        .filter(|line| !line.contains("Get-CimInstance") && !line.contains("pid=,args="))
        .map(str::to_owned)
        .collect()
}

/// Waits until no process carries `marker` (Windows ends a job's processes asynchronously) and
/// fails the test if one still does.
fn assert_none_left(marker: &str) {
    let started = Instant::now();
    loop {
        let left = listed_with(marker);
        if left.is_empty() {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "left running: {left:?}"
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// One step of a stand-in CLI's `emulators:start`.
#[derive(Clone, Copy)]
enum Step<'a> {
    /// Appends the suite's `firebase.json` to the log of runs.
    RecordConfig,
    /// Starts a background process that carries the marker and outlives the stand-in.
    Detach,
    /// Prints a line on standard output.
    Print(&'a str),
    /// Prints a line on standard error.
    PrintError(&'a str),
    /// Waits this many seconds.
    Sleep(u32),
    /// Exits with this code.
    Exit(u8),
}

/// A directory of one test: the stand-in's script and logs, its emulator cache, and the
/// directory in which the harness creates suites. Removed when dropped.
struct Scratch {
    root: PathBuf,
    marker: String,
}

impl Scratch {
    fn new() -> Self {
        let marker = marker();
        let root = std::env::temp_dir().join(format!("firecraft-standin-{marker}"));
        for dir in ["cache", "suites"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        Self { root, marker }
    }

    fn runs(&self) -> PathBuf {
        self.root.join("runs.log")
    }

    fn suites(&self) -> PathBuf {
        self.root.join("suites")
    }

    /// The stand-in emulator file, as the harness's list names it.
    fn file() -> cli::EmulatorFile {
        cli::EmulatorFile {
            emulator: "stand-in",
            version: "1",
            file: "stand-in.jar",
            size: 3,
            sha256: SHA256_ABC,
        }
    }

    /// A launch of a stand-in CLI that plays `steps`, with the stand-in emulator file in its
    /// cache when `with_file` holds.
    fn launch(&self, steps: &[Step<'_>], with_file: bool, ports: Option<Ports>) -> Launch {
        if with_file {
            std::fs::write(self.root.join("cache").join("stand-in.jar"), b"abc").unwrap();
        }
        let (program, args) = self.script(steps);
        Launch {
            program,
            args,
            emulators: self.root.join("cache"),
            files: vec![Self::file()],
            temp: self.suites(),
            ports,
        }
    }

    /// Writes the stand-in's script and returns the program and arguments that run it.
    #[cfg(windows)]
    fn script(&self, steps: &[Step<'_>]) -> (PathBuf, Vec<OsString>) {
        let runs = self.runs();
        let runs = runs.display();
        let marker = &self.marker;
        let mut lines = vec![
            String::from("@echo off"),
            format!("echo run %1>> \"{runs}\""),
            String::from("if \"%~1\"==\"--version\" (echo 15.26.0& exit /b 0)"),
            format!("echo standin-output-{marker}"),
        ];
        for step in steps {
            lines.push(match step {
                Step::RecordConfig => {
                    format!("type firebase.json >> \"{runs}\"& echo.>> \"{runs}\"")
                }
                Step::Detach => {
                    format!("start \"\" /b cmd /d /c \"ping -n 300 127.0.0.1 >nul & rem {marker}\"")
                }
                Step::Print(text) => format!("echo {text}"),
                Step::PrintError(text) => format!("echo {text} 1>&2"),
                Step::Sleep(seconds) => {
                    format!("ping -n {} 127.0.0.1 >nul", seconds.saturating_add(1))
                }
                Step::Exit(code) => format!("exit /b {code}"),
            });
        }
        let script = self.root.join("stand-in.cmd");
        std::fs::write(&script, lines.join("\r\n") + "\r\n").unwrap();
        (
            PathBuf::from("cmd.exe"),
            vec![
                OsString::from("/d"),
                OsString::from("/c"),
                script.into_os_string(),
            ],
        )
    }

    #[cfg(not(windows))]
    fn script(&self, steps: &[Step<'_>]) -> (PathBuf, Vec<OsString>) {
        let runs = self.runs();
        let runs = runs.display();
        let marker = &self.marker;
        let mut lines = vec![
            format!("echo \"run $1\" >> '{runs}'"),
            String::from("if [ \"$1\" = --version ]; then echo 15.26.0; exit 0; fi"),
            format!("echo standin-output-{marker}"),
        ];
        for step in steps {
            lines.push(match step {
                Step::RecordConfig => format!("cat firebase.json >> '{runs}'; echo >> '{runs}'"),
                // `set -m` gives the background process a process group of its own where the
                // shell can do so, as Node's `detached: true` does with the Java emulators. It
                // loops on short sleeps, so that no process without the marker outlives it.
                Step::Detach => format!(
                    "set -m 2>/dev/null; sh -c 'while :; do sleep 1; done; : {marker}' & set +m"
                ),
                Step::Print(text) => format!("echo '{text}'"),
                Step::PrintError(text) => format!("echo '{text}' >&2"),
                Step::Sleep(seconds) => format!("sleep {seconds}"),
                Step::Exit(code) => format!("exit {code}"),
            });
        }
        let script = self.root.join("stand-in.sh");
        std::fs::write(&script, lines.join("\n") + "\n").unwrap();
        (PathBuf::from("/bin/sh"), vec![script.into_os_string()])
    }

    /// The lines of the log of runs that start with `prefix`.
    fn runs_starting(&self, prefix: &str) -> Vec<String> {
        std::fs::read_to_string(self.runs())
            .unwrap_or_default()
            .lines()
            .filter(|line| line.trim_start().starts_with(prefix))
            .map(str::to_owned)
            .collect()
    }

    /// Checks that the harness left no suite directory and no process of the stand-in.
    fn assert_nothing_left(&self) {
        let suites: Vec<PathBuf> = std::fs::read_dir(self.suites())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert!(suites.is_empty(), "suite directories left: {suites:?}");
        assert_none_left(&self.marker);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A stand-in for the Emulator Hub: answers `GET /emulators` with every emulator on the port the
/// suite's configuration gives it, but only once `ready_after` has passed since the first
/// request reached it (`503` before). The harness asks the hub only after the CLI has printed
/// its ready line, so the wait is measured from that line and not from the start of the test:
/// how long a loaded machine takes to start the stand-in CLI does not change the outcome.
struct Hub {
    ports: Ports,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Hub {
    fn serve(ready_after: Duration) -> Self {
        let listener = crate::loopback_listener().unwrap();
        let ports = Ports {
            hub: listener.local_addr().unwrap().port(),
            ..Ports::free().unwrap()
        };
        listener.set_nonblocking(true).unwrap();
        let listed: serde_json::Map<String, serde_json::Value> = Service::ALL
            .iter()
            .map(|service| {
                (
                    service.name().to_owned(),
                    serde_json::json!({ "host": "127.0.0.1", "port": ports.of(*service) }),
                )
            })
            .collect();
        let body = serde_json::Value::Object(listed).to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let mut first_request = None;
            while !stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let since = first_request.get_or_insert_with(Instant::now);
                        answer(stream, &body, since.elapsed() >= ready_after);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });
        Self {
            ports,
            stop,
            thread: Some(thread),
        }
    }
}

fn answer(mut stream: TcpStream, body: &str, ready: bool) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut request = Vec::new();
    let mut buffer = [0_u8; 1024];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
        }
    }
    let (status, body) = if ready {
        ("200 OK", body)
    } else {
        ("503 Service Unavailable", "")
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn options(startup_timeout: Duration) -> Options {
    Options {
        startup_timeout,
        stop_grace: Duration::from_secs(1),
        named_database: None,
    }
}

/// The error of a start that must fail.
fn start_error(launch: &Launch, options: Options) -> HarnessError {
    match EmulatorSuite::launch(launch, options) {
        Ok(suite) => {
            let directory = suite.directory().to_path_buf();
            let _ = suite.stop();
            panic!("the start succeeded (suite in {})", directory.display());
        }
        Err(error) => error,
    }
}

/// The steps of a stand-in that would become ready if the harness let it: the scenario a
/// removed check would let through.
fn becomes_ready() -> [Step<'static>; 3] {
    [Step::Detach, Step::Print(READY_LINE), Step::Sleep(60)]
}

#[test]
fn the_contribution_guide_names_the_pinned_cli() {
    crate::covers!("QA-050");
    let guide = include_str!("../../../../CONTRIBUTING.md");
    let version = cli::FIREBASE_CLI_VERSION;
    let rows: Vec<&str> = guide
        .lines()
        .filter(|line| line.starts_with("| Firebase CLI |"))
        .collect();
    let [row] = rows.as_slice() else {
        panic!("one row of CONTRIBUTING.md names the Firebase CLI, not {rows:?}");
    };
    // The version the table gives, and the one its download link leads to.
    assert!(
        row.starts_with(&format!("| Firebase CLI | {version} | ")),
        "{row}"
    );
    assert!(row.contains(&format!("/download/v{version}/")), "{row}");
}

#[test]
fn a_stand_in_that_becomes_ready_starts_and_stops_completely() {
    crate::covers!("QA-050", "QA-055");
    // The control for the tests below: the same stand-in and hub make a suite that starts.
    let scratch = Scratch::new();
    let hub = Hub::serve(Duration::ZERO);
    let launch = scratch.launch(&becomes_ready(), true, Some(hub.ports));
    let suite = EmulatorSuite::launch(&launch, options(Duration::from_secs(20))).unwrap();
    assert!(suite.directory().starts_with(scratch.suites()));
    assert!(!listed_with(&scratch.marker).is_empty());
    suite.stop().unwrap();
    scratch.assert_nothing_left();
}

#[test]
fn missing_emulator_files_refuse_the_start_before_anything_runs() {
    crate::covers!("QA-050");
    let scratch = Scratch::new();
    let hub = Hub::serve(Duration::ZERO);
    let launch = scratch.launch(&becomes_ready(), false, Some(hub.ports));
    let error = start_error(&launch, options(Duration::from_secs(20)));
    assert!(
        matches!(error, HarnessError::EmulatorsMissing { .. }),
        "{error}"
    );
    let message = error.to_string();
    assert!(message.contains("stand-in.jar"), "{message}");
    assert!(message.contains("setup:emulators"), "{message}");
    // The stand-in never ran, not even for `--version`.
    assert!(!scratch.runs().exists(), "the CLI was started");
    scratch.assert_nothing_left();
}

/// A stand-in that shows a download, on `stream`, after `delay` seconds, and would otherwise run
/// on until the start times out.
fn shows_a_download(delay: u32, on_stderr: bool) {
    let scratch = Scratch::new();
    let line = "i  firestore: downloading cloud-firestore-emulator-v1.22.0.jar...";
    let shown = if on_stderr {
        Step::PrintError(line)
    } else {
        Step::Print(line)
    };
    let steps = [Step::Detach, Step::Sleep(delay), shown, Step::Sleep(60)];
    let launch = scratch.launch(&steps, true, None);
    let started = Instant::now();
    let error = start_error(&launch, options(Duration::from_secs(20)));
    assert!(
        matches!(error, HarnessError::Downloaded { .. }),
        "delay {delay}, stderr {on_stderr}: {error}"
    );
    assert!(started.elapsed() < Duration::from_secs(15), "{error}");
    let message = error.to_string();
    // The error quotes the end of the log.
    assert!(
        message.contains(&format!("standin-output-{}", scratch.marker)),
        "{message}"
    );
    assert!(message.contains("downloading cloud-firestore"), "{message}");
    scratch.assert_nothing_left();
}

#[test]
fn a_download_shown_at_once_on_either_stream_fails_the_start() {
    crate::covers!("QA-050");
    shows_a_download(0, false);
    shows_a_download(0, true);
}

#[test]
fn a_download_shown_later_on_either_stream_fails_the_start() {
    crate::covers!("QA-050");
    shows_a_download(2, false);
    shows_a_download(2, true);
}

#[test]
fn a_cli_that_never_prints_the_ready_line_times_out() {
    crate::covers!("QA-050", "QA-055");
    let scratch = Scratch::new();
    // The hub lists every emulator at once: only the missing ready line keeps the suite from
    // being ready.
    let hub = Hub::serve(Duration::ZERO);
    let steps = [Step::Detach, Step::Print("still starting"), Step::Sleep(60)];
    let launch = scratch.launch(&steps, true, Some(hub.ports));
    let error = start_error(&launch, options(Duration::from_secs(3)));
    assert!(
        matches!(error, HarnessError::StartTimeout { .. }),
        "{error}"
    );
    let message = error.to_string();
    assert!(message.contains("still starting"), "{message}");
    scratch.assert_nothing_left();
}

#[test]
fn a_cli_that_prints_the_ready_line_and_exits_is_an_error() {
    crate::covers!("QA-050", "QA-055");
    let scratch = Scratch::new();
    // The hub answers only after the stand-in has printed its ready line and exited, so the
    // only thing that tells the harness the suite is not ready is that the CLI no longer runs.
    // The stand-in lives on for a second after its ready line, as the harness can only record
    // a process that the CLI still holds when the harness looks (see the `process` module).
    let hub = Hub::serve(Duration::from_secs(3));
    let steps = [
        Step::Detach,
        Step::Print(READY_LINE),
        Step::Sleep(1),
        Step::Exit(0),
    ];
    let launch = scratch.launch(&steps, true, Some(hub.ports));
    let error = start_error(&launch, options(Duration::from_secs(20)));
    let HarnessError::CliExited {
        attempts,
        ref output,
        ..
    } = error
    else {
        panic!("{error}");
    };
    assert_eq!(attempts, 1, "{error}");
    assert!(output.contains(READY_LINE), "{error}");
    assert_eq!(scratch.runs_starting("run emulators:start").len(), 1);
    scratch.assert_nothing_left();
}

/// The hub port of each `firebase.json` the stand-in recorded.
fn hub_ports(scratch: &Scratch) -> Vec<u64> {
    scratch
        .runs_starting("{")
        .iter()
        .map(|line| {
            let config: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
            config["emulators"]["hub"]["port"].as_u64().unwrap()
        })
        .collect()
}

#[test]
fn a_cli_that_exits_because_a_port_was_taken_is_retried_on_new_ports_then_fails() {
    crate::covers!("QA-050", "QA-055");
    let scratch = Scratch::new();
    let steps = [
        Step::RecordConfig,
        Step::Detach,
        Step::Print("!  hub: Port 1 is not open on 127.0.0.1, could not start emulator hub."),
        Step::Sleep(1),
        Step::Exit(1),
    ];
    let launch = scratch.launch(&steps, true, None);
    let error = start_error(&launch, options(Duration::from_secs(20)));
    let HarnessError::CliExited { attempts, .. } = error else {
        panic!("{error}");
    };
    assert_eq!(attempts, super::START_ATTEMPTS, "{error}");
    assert!(error.to_string().contains("is not open on"), "{error}");
    let ports = hub_ports(&scratch);
    assert_eq!(ports.len(), 3, "{ports:?}");
    let mut distinct = ports.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(
        distinct.len(),
        3,
        "the same ports were used again: {ports:?}"
    );
    scratch.assert_nothing_left();
}

#[test]
fn a_cli_that_exits_for_another_reason_fails_at_once() {
    crate::covers!("QA-050", "QA-055");
    let scratch = Scratch::new();
    let steps = [
        Step::RecordConfig,
        Step::Detach,
        Step::Print("Error: Invalid or corrupt jarfile stand-in.jar"),
        Step::Sleep(1),
        Step::Exit(1),
    ];
    let launch = scratch.launch(&steps, true, None);
    let error = start_error(&launch, options(Duration::from_secs(20)));
    let HarnessError::CliExited { attempts, .. } = error else {
        panic!("{error}");
    };
    assert_eq!(attempts, 1, "{error}");
    assert!(error.to_string().contains("corrupt jarfile"), "{error}");
    assert_eq!(hub_ports(&scratch).len(), 1);
    scratch.assert_nothing_left();
}

#[test]
fn only_an_exit_over_a_taken_port_is_retried() {
    crate::covers!("QA-055");
    let exited = |output: &str| HarnessError::CliExited {
        status: String::from("exit code: 1"),
        attempts: 1,
        output: output.to_owned(),
    };
    for output in [
        "!  hub: Port 4400 is not open on 127.0.0.1, could not start emulator hub.",
        "!  firestore: Cloud Firestore Emulator has exited because its configured port 8080 is \
         already in use. Are you running another copy of the emulator suite?",
        "Error: listen EADDRINUSE: address already in use 127.0.0.1:9099",
    ] {
        assert!(super::port_was_taken(&exited(output)), "{output}");
    }
    for output in [
        "Error: Invalid or corrupt jarfile cloud-firestore-emulator-v1.22.0.jar",
        "Could not spawn child process for emulator, check that java is installed",
        "",
    ] {
        assert!(!super::port_was_taken(&exited(output)), "{output}");
    }
    let timeout = HarnessError::StartTimeout {
        waited: Duration::from_secs(1),
        output: String::from("Port 1 is not open on 127.0.0.1"),
    };
    assert!(!super::port_was_taken(&timeout));
}
