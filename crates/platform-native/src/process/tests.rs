#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: counters and deadlines of a test cannot overflow"
)]

use std::future::Future;
use std::io::{self, Read};
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;
use std::time::{Duration, Instant};

use firecraft_model::Category;
use firecraft_ports::system::process::{
    ALLOWED_ARGUMENTS, HostSystem, PRINT_TOKEN_ARGS, ProgramLocation, Run, VERSION_ARGS,
    check_location, codes,
};
use firecraft_ports::{Process, ProcessOutput};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    Child, Event, NativeProcess, Start, Starter, Stream, host_system, may_name_the_network,
    read_stream,
};
use firecraft_ports::system::process::windows_real_path;

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs a future to completion on this thread, parking while it waits for the watching thread.
fn wait<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::park_timeout(Duration::from_millis(50));
    }
}

/// What a fake child was told, and what it does.
#[derive(Default)]
struct ChildState {
    killed: bool,
    waited: bool,
}

#[derive(Clone, Default)]
struct Shared(Arc<(Mutex<ChildState>, Condvar)>);

impl Shared {
    fn state(&self) -> std::sync::MutexGuard<'_, ChildState> {
        self.0.0.lock().unwrap()
    }

    fn killed(&self) -> bool {
        self.state().killed
    }

    fn waited(&self) -> bool {
        self.state().waited
    }
}

/// A stream that says `data` and then, unless `ends`, stays open until its child is killed, as
/// the pipe of a program that keeps running does.
struct FakeStream {
    data: Vec<u8>,
    at: usize,
    ends: bool,
    shared: Shared,
}

impl Read for FakeStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = self.data.get(self.at..).unwrap_or_default();
        if !rest.is_empty() {
            let count = rest.len().min(buffer.len());
            buffer[..count].copy_from_slice(&rest[..count]);
            self.at += count;
            return Ok(count);
        }
        if !self.ends {
            let (lock, signal) = &*self.shared.0;
            let mut state = lock.lock().unwrap();
            while !state.killed {
                state = signal.wait(state).unwrap();
            }
        }
        Ok(0)
    }
}

/// How a fake program behaves.
#[derive(Clone)]
struct Behaviour {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    /// `Some(code)`: it exits with this code after writing; `None`: it runs until it is killed.
    exits: Option<i32>,
}

struct FakeChild {
    behaviour: Behaviour,
    shared: Shared,
    stdout: bool,
    stderr: bool,
}

impl Child for FakeChild {
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        std::mem::take(&mut self.stdout).then(|| {
            Box::new(FakeStream {
                data: self.behaviour.stdout.clone(),
                at: 0,
                ends: self.behaviour.exits.is_some(),
                shared: self.shared.clone(),
            }) as Box<dyn Read + Send>
        })
    }

    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        std::mem::take(&mut self.stderr).then(|| {
            Box::new(FakeStream {
                data: self.behaviour.stderr.clone(),
                at: 0,
                ends: self.behaviour.exits.is_some(),
                shared: self.shared.clone(),
            }) as Box<dyn Read + Send>
        })
    }

    fn try_wait(&mut self) -> io::Result<Option<Option<i32>>> {
        Ok(match (self.shared.killed(), self.behaviour.exits) {
            (true, _) => Some(None),
            (false, Some(code)) => Some(Some(code)),
            (false, None) => None,
        })
    }

    fn kill(&mut self) -> io::Result<()> {
        self.shared.state().killed = true;
        self.shared.0.1.notify_all();
        Ok(())
    }

    fn wait(&mut self) -> io::Result<Option<i32>> {
        let mut state = self.shared.state();
        state.waited = true;
        Ok(if state.killed {
            None
        } else {
            self.behaviour.exits
        })
    }
}

/// A starter that records what reaches it and starts fake children.
#[derive(Clone)]
struct FakeStarter {
    started: Arc<Mutex<Vec<Start>>>,
    behaviour: Behaviour,
    shared: Shared,
    fails: Option<io::ErrorKind>,
}

impl FakeStarter {
    fn new(behaviour: Behaviour) -> Self {
        Self {
            started: Arc::default(),
            behaviour,
            shared: Shared::default(),
            fails: None,
        }
    }

    fn started(&self) -> Vec<Start> {
        self.started.lock().unwrap().clone()
    }
}

impl Starter for FakeStarter {
    fn start(&self, start: &Start) -> io::Result<Box<dyn Child>> {
        self.started.lock().unwrap().push(start.clone());
        if let Some(kind) = self.fails {
            return Err(io::Error::from(kind));
        }
        Ok(Box::new(FakeChild {
            behaviour: self.behaviour.clone(),
            shared: self.shared.clone(),
            stdout: true,
            stderr: true,
        }))
    }
}

fn exits(code: i32, stdout: &[u8], stderr: &[u8]) -> Behaviour {
    Behaviour {
        stdout: stdout.to_vec(),
        stderr: stderr.to_vec(),
        exits: Some(code),
    }
}

/// A location under this system's rules.
fn here() -> ProgramLocation {
    let path = if cfg!(windows) {
        r"C:\Program Files\Cloud SDK\bin\gcloud.cmd"
    } else {
        "/opt/cloud sdk/bin/gcloud"
    };
    ProgramLocation::new(host_system(), path).unwrap()
}

fn run_of(location: ProgramLocation, args: &'static [&'static str], limit: usize) -> Run {
    Run {
        location,
        args,
        output_limit: limit,
        time_limit: Duration::from_secs(30),
    }
}

fn adapter(starter: &FakeStarter) -> NativeProcess {
    NativeProcess::with_starter(Arc::new(starter.clone()))
}

#[test]
fn the_program_starts_by_its_path_with_the_fixed_arguments_in_its_folder() {
    covers!("SEC-011", "SEC-126");
    let starter = FakeStarter::new(exits(0, b"test-token\n", b"note\n"));
    let output: ProcessOutput =
        wait(adapter(&starter).run(run_of(here(), PRINT_TOKEN_ARGS, 64))).unwrap();
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(output.stdout.expose(), b"test-token\n");
    assert_eq!(output.stderr.expose(), b"note\n");
    let started = starter.started();
    assert_eq!(started.len(), 1);
    assert_eq!(started[0].program, PathBuf::from(here().as_str()));
    assert_eq!(started[0].args, PRINT_TOKEN_ARGS);
    assert_eq!(started[0].working_directory, PathBuf::from(here().folder()));
    // Exactly at the limit is within it.
    let starter = FakeStarter::new(exits(3, &[b'a'; 64], &[b'e'; 64]));
    let output = wait(adapter(&starter).run(run_of(here(), VERSION_ARGS, 64))).unwrap();
    assert_eq!(output.exit_code, Some(3));
    assert_eq!(output.stdout.len(), 64);
    assert!(!starter.shared.killed());
}

#[test]
fn a_stream_past_its_limit_ends_the_program_through_its_handle() {
    covers!("SEC-061", "SEC-119");
    for (stdout, stderr) in [
        (vec![b'a'; 65], Vec::new()),
        (Vec::new(), vec![b'e'; 1_000_000]),
    ] {
        // The program writes past the limit and keeps running: it is ended, not waited out.
        let starter = FakeStarter::new(Behaviour {
            stdout,
            stderr,
            exits: None,
        });
        let error = wait(adapter(&starter).run(run_of(here(), VERSION_ARGS, 64))).unwrap_err();
        assert_eq!(error.code(), codes::OUTPUT_LIMIT);
        assert!(starter.shared.killed() && starter.shared.waited());
    }
}

#[test]
fn the_time_limit_ends_the_program_through_its_handle() {
    covers!("SEC-119");
    let starter = FakeStarter::new(Behaviour {
        stdout: Vec::new(),
        stderr: Vec::new(),
        exits: None,
    });
    let mut run = run_of(here(), PRINT_TOKEN_ARGS, 64);
    run.time_limit = Duration::from_millis(200);
    let started = Instant::now();
    let error = wait(adapter(&starter).run(run)).unwrap_err();
    assert_eq!(error.code(), codes::TIME_LIMIT);
    assert!(started.elapsed() >= Duration::from_millis(200));
    assert!(starter.shared.killed() && starter.shared.waited());
}

#[test]
fn dropping_the_run_cancels_it_and_ends_the_program_through_its_handle() {
    covers!("ARC-037", "SEC-119");
    let starter = FakeStarter::new(Behaviour {
        stdout: b"partial".to_vec(),
        stderr: Vec::new(),
        exits: None,
    });
    let process = adapter(&starter);
    let mut future = process.run(run_of(here(), PRINT_TOKEN_ARGS, 64));
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    assert!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    // Give the watching thread time to start the program, then cancel.
    let deadline = Instant::now() + Duration::from_secs(10);
    while starter.started().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(future);
    while !(starter.shared.killed() && starter.shared.waited()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(starter.shared.killed() && starter.shared.waited());
}

#[test]
fn a_program_that_cannot_be_started_is_not_found_or_failed() {
    covers!("SEC-126");
    for (kind, code) in [
        (io::ErrorKind::NotFound, codes::NOT_FOUND),
        (io::ErrorKind::PermissionDenied, codes::START_FAILED),
        (io::ErrorKind::InvalidInput, codes::START_FAILED),
    ] {
        let mut starter = FakeStarter::new(exits(0, b"", b""));
        starter.fails = Some(kind);
        let error = wait(adapter(&starter).run(run_of(here(), VERSION_ARGS, 64))).unwrap_err();
        assert_eq!(error.code(), code);
    }
}

/// KC-354: the standard library refuses a batch file's name with `"` or a final `\`, and an
/// argument with a carriage return or a line feed. Each is refused before the start call.
#[test]
fn what_the_standard_library_refuses_for_a_batch_file_never_reaches_the_start_call() {
    covers!("SEC-117", "SEC-126", "SEC-011");
    assert!(ProgramLocation::new(HostSystem::Windows, r#"C:\a"b\gcloud.cmd"#).is_err());
    assert!(ProgramLocation::new(HostSystem::Windows, r"C:\a\gcloud.cmd\").is_err());
    let starter = FakeStarter::new(exits(0, b"", b""));
    let process = adapter(&starter);
    for args in [
        &["version", "--format=json\r"][..],
        &["version", "--format=json\n"],
        &["auth", "application-default", "print-access-token\r\n"],
        &["version"],
        &["auth", "application-default", "login"],
    ] {
        let error = wait(process.run(run_of(here(), args, 64))).unwrap_err();
        assert_eq!(error.code(), codes::ARGUMENTS_REFUSED, "{args:?}");
    }
    // A location made under another system's rules is not started either.
    let other = if cfg!(windows) {
        ProgramLocation::new(HostSystem::Linux, "/usr/bin/gcloud").unwrap()
    } else {
        ProgramLocation::new(HostSystem::Windows, r"C:\x\gcloud.cmd").unwrap()
    };
    let error = wait(process.run(run_of(other.clone(), VERSION_ARGS, 64))).unwrap_err();
    assert_eq!(error.code(), codes::WRONG_SYSTEM);
    assert!(!wait(process.is_file(&other)).unwrap());
    assert_eq!(
        wait(process.inspect(&other)).unwrap_err().code(),
        codes::WRONG_SYSTEM
    );
    assert!(starter.started().is_empty());
}

/// A system, this one most often, since only a location made under its rules can be started.
fn system() -> impl Strategy<Value = HostSystem> {
    prop_oneof![
        3 => Just(host_system()),
        1 => Just(HostSystem::Windows),
        1 => Just(HostSystem::MacOs),
        1 => Just(HostSystem::Linux)
    ]
}

/// An argument list: a fixed one half of the time, else any of [`ARGUMENTS`].
fn arguments() -> impl Strategy<Value = &'static [&'static str]> {
    prop_oneof![
        1 => prop::sample::select(&ALLOWED_ARGUMENTS[..]),
        1 => prop::sample::select(ARGUMENTS),
    ]
}

/// Argument lists near the fixed ones, and the fixed ones.
const ARGUMENTS: &[&[&str]] = &[
    PRINT_TOKEN_ARGS,
    VERSION_ARGS,
    &[],
    &["version"],
    &["version", "--format=json", "--verbosity=debug"],
    &["auth", "application-default", "login"],
    &["auth", "print-access-token"],
    &["version", "--format=json\r\n"],
    &[
        "auth",
        "application-default",
        "print-access-token",
        "--lifetime=43200",
    ],
    &[
        "auth",
        "application-default",
        "print-access-token",
        "&",
        "calc",
    ],
];

/// Text shaped like a location of any system, with the characters the rules are about.
fn any_path_text() -> impl Strategy<Value = String> {
    let prefix = prop_oneof![
        3 => Just(String::from(r"C:\")),
        1 => Just(String::from("c:/")),
        1 => Just(String::from(r"\\")),
        1 => Just(String::from(r"\\?\C:\")),
        3 => Just(String::from("/")),
        1 => Just(String::from("//")),
        1 => Just(String::new()),
    ];
    let name = prop_oneof![
        3 => Just("gcloud.cmd"),
        1 => Just("GCLOUD.CMD"),
        3 => Just("gcloud"),
        1 => Just("gcloud.cmd."),
        1 => Just("gcloud.bat"),
    ];
    let middle = prop::collection::vec(
        prop_oneof![
            12 => "[a-zA-Z0-9 ._-]{1,6}",
            1 => Just(String::from("%PATH%")),
            1 => Just(String::from("a&b")),
            1 => Just(String::from("x\u{202e}y")),
            1 => Just(String::from("x\ny")),
            1 => Just(String::from("\"")),
            1 => Just(String::from("!")),
        ],
        0..4,
    );
    (prefix, middle, name).prop_map(|(prefix, middle, name)| {
        let mut text = prefix;
        for part in middle {
            text.push_str(&part);
            text.push('/');
        }
        text.push_str(name);
        text
    })
}

/// Text shaped like a location of this system, with the same parts between its root and name.
fn path_text_here() -> impl Strategy<Value = String> {
    let (root, name) = if cfg!(windows) {
        (r"C:\", "gcloud.cmd")
    } else {
        ("/", "gcloud")
    };
    any_path_text().prop_map(move |text| {
        let middle = text
            .trim_start_matches(['C', 'c', ':', '\\', '/', '?'])
            .rsplit_once('/')
            .map_or("", |(middle, _)| middle);
        let mut path = String::from(root);
        if !middle.is_empty() {
            path.push_str(middle);
            path.push('/');
        }
        path.push_str(name);
        path
    })
}

/// Half shaped for this system, half for any.
fn path_text() -> impl Strategy<Value = String> {
    prop_oneof![1 => path_text_here(), 1 => any_path_text()]
}

proptest! {
    #![proptest_config(config(256))]

    /// Whatever location and arguments are asked for, only a path the rules accept and one of
    /// the fixed argument lists reach the start call, and only as asked.
    #[test]
    fn no_refused_path_or_argument_reaches_the_start_call(
        path in path_text(),
        made_under in system(),
        args in arguments(),
    ) {
        covers!(P: "SEC-117", "SEC-126");
        let starter = FakeStarter::new(exits(0, b"", b""));
        let process = adapter(&starter);
        let accepted = ProgramLocation::new(made_under, &path);
        prop_assert_eq!(accepted.is_ok(), check_location(made_under, &path).is_ok());
        if let Ok(location) = accepted {
            let _ = wait(process.run(run_of(location, args, 64)));
        }
        for start in starter.started() {
            let program = start.program.to_str().unwrap().to_owned();
            prop_assert_eq!(&program, &path);
            prop_assert!(check_location(host_system(), &program).is_ok());
            prop_assert!(ALLOWED_ARGUMENTS.contains(&start.args));
            prop_assert_eq!(start.args, args);
            prop_assert_eq!(made_under, host_system());
        }
    }
}

/// The property above is not empty: its cases reach the start call, and are refused, both often.
#[test]
fn the_generated_runs_both_reach_the_start_call_and_are_refused() {
    covers!("SEC-126");
    let cases = firecraft_testkit::property::draw(&(path_text(), system(), arguments()), 512);
    let reaching = cases
        .iter()
        .filter(|(path, made_under, args)| {
            *made_under == host_system()
                && check_location(*made_under, path).is_ok()
                && ALLOWED_ARGUMENTS.contains(args)
        })
        .count();
    assert!(reaching >= 40, "{reaching} of 512 reach the start call");
    assert!(cases.len() - reaching >= 128, "too few are refused");
}

#[test]
fn a_file_is_looked_at_by_its_metadata_and_fingerprinted() {
    covers!("CON-126", "SEC-126");
    let directory = firecraft_testkit::TempDir::new("process-inspect").unwrap();
    let folder = directory.path().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&folder).unwrap();
    let name = if cfg!(windows) {
        "gcloud.cmd"
    } else {
        "gcloud"
    };
    let file = folder.join(name);
    let location = ProgramLocation::new(host_system(), file.to_str().unwrap()).unwrap();
    let process = NativeProcess::new();
    assert!(!wait(process.is_file(&location)).unwrap());
    assert_eq!(
        wait(process.inspect(&location)).unwrap_err().category(),
        Category::NotFound
    );
    std::fs::write(&file, b"0123456789").unwrap();
    assert!(wait(process.is_file(&location)).unwrap());
    let facts = wait(process.inspect(&location)).unwrap();
    assert_eq!(facts.fingerprint.size, 10);
    assert!(facts.fingerprint.modified.is_some());
    // A change to the file changes its fingerprint.
    std::fs::write(&file, b"01234567890").unwrap();
    let changed = wait(process.inspect(&location)).unwrap();
    assert_ne!(changed.fingerprint, facts.fingerprint);
    if cfg!(windows) {
        // Nothing but the file and its real path is examined on Windows (SEC-126): the real
        // path is the system's final path, on its drive.
        assert_eq!(facts.real_path.as_str(), final_path(&file));
        assert!(facts.ownership.is_none());
    } else {
        let (file_facts, folders) = facts.ownership.unwrap();
        assert_eq!(
            file_facts.owner,
            firecraft_ports::system::process::Owner::User
        );
        // The file, and every folder up to the root.
        assert_eq!(
            folders.len(),
            std::path::Path::new(facts.real_path.as_str())
                .ancestors()
                .count()
                - 1
        );
    }
    // A folder is not a file.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(!wait(process.is_file(&location)).unwrap());
}

/// The account a new pipe belongs to is the one this process runs as, which is the owner of a
/// file it creates. Proven on the macOS and Linux runners.
#[test]
fn the_owner_of_a_new_pipe_is_the_owner_of_a_new_file() {
    covers!("SEC-126");
    // Nothing to prove on Windows, where owners are not examined (SEC-126).
    #[cfg(unix)]
    owner_of_a_pipe();
}

#[cfg(unix)]
fn owner_of_a_pipe() {
    use std::os::unix::fs::MetadataExt as _;
    let directory = firecraft_testkit::TempDir::new("process-owner").unwrap();
    let file = directory.path().join("mine");
    std::fs::write(&file, b"").unwrap();
    let owner = std::fs::metadata(&file).unwrap().uid();
    assert_eq!(super::unix::current_user().unwrap(), owner);
}

/// The real path is judged, read without following a link, and the bits of SEC-126 are read
/// from it. Proven on the macOS and Linux runners.
#[test]
fn the_real_path_is_examined_with_its_owner_and_write_bits() {
    covers!("SEC-126");
    // Nothing to prove on Windows, where the real path is not resolved (SEC-126).
    #[cfg(unix)]
    real_path_and_write_bits();
}

#[cfg(unix)]
fn real_path_and_write_bits() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = firecraft_testkit::TempDir::new("process-real").unwrap();
    // The temporary folder may sit under a link (macOS: /var is /private/var).
    let base = std::fs::canonicalize(directory.path()).unwrap();
    let real_folder = base.join("sdk").join("bin");
    std::fs::create_dir_all(&real_folder).unwrap();
    let real = real_folder.join("gcloud");
    std::fs::write(&real, b"#!/bin/sh\n").unwrap();
    let linked_folder = base.join("bin");
    std::fs::create_dir(&linked_folder).unwrap();
    let link = linked_folder.join("gcloud");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let location = ProgramLocation::new(host_system(), link.to_str().unwrap()).unwrap();
    let process = NativeProcess::new();
    let set = |path: &std::path::Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    set(&real, 0o755);
    set(&real_folder, 0o755);
    let facts = wait(process.inspect(&location)).unwrap();
    assert_eq!(facts.real_path.as_str(), real.to_str().unwrap());
    let (file, folders) = facts.ownership.clone().unwrap();
    assert!(!file.writable_by_group && !file.writable_by_everyone);
    assert!(!folders[0].writable_by_group && !folders[0].writable_by_everyone);
    set(&real, 0o775);
    set(&real_folder, 0o757);
    let facts = wait(process.inspect(&location)).unwrap();
    let (file, folders) = facts.ownership.unwrap();
    assert!(file.writable_by_group && !file.writable_by_everyone);
    assert!(folders[0].writable_by_everyone);
    set(&real_folder, 0o755);
}

thread_local! {
    /// What each output buffer dropped on this thread held after it erased itself: its length,
    /// and whether every byte was zero.
    static DROPPED: std::cell::RefCell<Vec<(usize, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Called by every output buffer as it is dropped, after it erased itself.
pub(super) fn note_dropped(buffer: &[u8]) {
    DROPPED.with(|dropped| {
        dropped
            .borrow_mut()
            .push((buffer.len(), buffer.iter().all(|byte| *byte == 0)));
    });
}

/// A stream that says a token-like text, then fails, or sets the run's abandon flag, as asked.
struct Saying {
    said: bool,
    then_fails: bool,
    abandon: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl Read for Saying {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.said {
            if self.then_fails {
                return Err(io::Error::other("the pipe broke"));
            }
            return Ok(0);
        }
        self.said = true;
        if let Some(abandon) = &self.abandon {
            abandon.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let text = b"token-made-in-the-test";
        let count = text.len().min(buffer.len());
        buffer[..count].copy_from_slice(&text[..count]);
        Ok(count)
    }
}

/// Every way out of reading a stream other than handing the bytes over drops a buffer that has
/// erased its whole allocation: over the limit, a failed read, and a run abandoned (SEC-005,
/// SEC-121).
#[test]
fn output_that_is_not_handed_over_is_erased() {
    covers!("SEC-005", "SEC-121");
    let limit = 64;
    let cases = [
        ("over the limit", 8, false, false),
        ("a failed read", limit, true, false),
        ("abandoned", limit, false, true),
    ];
    for (what, limit, then_fails, abandons) in cases {
        let abandon = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stream = Saying {
            said: false,
            then_fails,
            abandon: abandons.then(|| Arc::clone(&abandon)),
        };
        let (sender, events) = std::sync::mpsc::channel();
        DROPPED.with(|dropped| dropped.borrow_mut().clear());
        read_stream(Box::new(stream), Stream::Out, limit, &abandon, &sender);
        let dropped = DROPPED.with(|dropped| dropped.borrow().clone());
        assert_eq!(dropped, [(limit + 1, true)], "{what}");
        match events.try_recv() {
            Ok(Event::Over) => assert_eq!(what, "over the limit"),
            Ok(Event::ReadFailed) => assert_eq!(what, "a failed read"),
            Err(_) => assert_eq!(what, "abandoned"),
            Ok(_) => panic!("{what}: another event"),
        }
    }
    // Handed over, the bytes leave without a copy, and the buffer left behind is empty.
    let abandon = std::sync::atomic::AtomicBool::new(false);
    let (sender, events) = std::sync::mpsc::channel();
    DROPPED.with(|dropped| dropped.borrow_mut().clear());
    let stream = Saying {
        said: false,
        then_fails: false,
        abandon: None,
    };
    read_stream(Box::new(stream), Stream::Out, limit, &abandon, &sender);
    assert_eq!(
        DROPPED.with(|dropped| dropped.borrow().clone()),
        [(0, true)]
    );
    let Ok(Event::Finished(Stream::Out, bytes)) = events.try_recv() else {
        panic!("the stream finished");
    };
    assert_eq!(bytes.expose(), b"token-made-in-the-test");
}

/// The real path of `file` as the adapter must find it: on Windows the system's final path on its
/// drive, elsewhere the resolved path.
fn final_path(file: &std::path::Path) -> String {
    let resolved = std::fs::canonicalize(file).unwrap();
    let text = resolved.to_str().unwrap();
    if cfg!(windows) {
        windows_real_path(text).unwrap().to_owned()
    } else {
        text.to_owned()
    }
}

/// Makes the folder `link` lead to the folder `target`: a junction on Windows, which this user
/// may make without any privilege, a symbolic link elsewhere.
fn link_folder(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        #[expect(
            clippy::disallowed_methods,
            reason = "the test makes a junction with `mklink /J`, which no safe library call makes"
        )]
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// A location reached through a link is examined at its real path, on every system: the facts
/// name the folder the file is really in, which is what is started (SEC-126, CON-125). A real
/// path the rules refuse refuses the location: here a file name that is not `gcloud`'s.
#[test]
fn a_location_through_a_link_is_examined_at_its_real_path() {
    covers!("SEC-126", "CON-125");
    let directory = firecraft_testkit::TempDir::new("process-real-path").unwrap();
    let target = directory.path().join("sdk").join("bin");
    std::fs::create_dir_all(&target).unwrap();
    let name = if cfg!(windows) {
        "gcloud.cmd"
    } else {
        "gcloud"
    };
    std::fs::write(target.join(name), b"0123456789").unwrap();
    let link = directory.path().join("tools");
    link_folder(&target, &link);
    let file = link.join(name);
    let location = ProgramLocation::new(host_system(), file.to_str().unwrap()).unwrap();
    let process = NativeProcess::new();
    let facts = wait(process.inspect(&location)).unwrap();
    assert_ne!(facts.real_path, location);
    assert_eq!(facts.real_path.as_str(), final_path(&target.join(name)));
    assert_eq!(facts.fingerprint.size, 10);
    // A link to a file of another name: the real path's file name is refused, though the
    // location's passes. Only Unix lets this user link a file.
    #[cfg(unix)]
    {
        let other = directory.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("gcloud-other"), b"x").unwrap();
        let renamed = directory.path().join("renamed");
        std::fs::create_dir_all(&renamed).unwrap();
        std::os::unix::fs::symlink(other.join("gcloud-other"), renamed.join(name)).unwrap();
        let location =
            ProgramLocation::new(host_system(), renamed.join(name).to_str().unwrap()).unwrap();
        let error = wait(process.inspect(&location)).unwrap_err();
        assert_eq!(error.code().as_str(), "auth.gcloud.location_file_name");
    }
}

/// The sign-in files of CON-126 are looked at by their paths: whether each is a file, never what
/// it holds. A test gives the paths, so no variable or file of this machine is read.
#[test]
fn the_sign_in_files_are_looked_at_by_their_paths_only() {
    covers!("CON-126");
    let directory = firecraft_testkit::TempDir::new("process-sign-in-files").unwrap();
    let adc = directory
        .path()
        .join("application_default_credentials.json");
    let named = directory.path().join("named.json");
    let inputs = firecraft_ports::system::process::SearchInputs {
        system: host_system(),
        path: None,
        home: None,
    };
    let text = |path: &std::path::Path| path.to_str().unwrap().to_owned();
    let process = NativeProcess::with_inputs(inputs.clone())
        .with_sign_in_paths(Some(text(&adc)), Some(text(&named)));

    let none = wait(process.sign_in_files()).unwrap();
    assert!(!none.application_default_credentials);
    let file = none.credentials_file.unwrap();
    assert_eq!(file.path, text(&named));
    assert!(!file.exists);

    std::fs::write(&adc, b"synthetic, never read").unwrap();
    std::fs::write(&named, b"synthetic, never read").unwrap();
    let both = wait(process.sign_in_files()).unwrap();
    assert!(both.application_default_credentials);
    assert!(both.credentials_file.unwrap().exists);

    // A folder at either path is not a file.
    std::fs::remove_file(&adc).unwrap();
    std::fs::create_dir(&adc).unwrap();
    assert!(
        !wait(process.sign_in_files())
            .unwrap()
            .application_default_credentials
    );

    // Without the paths given, the adapter of a test finds none.
    let given_none = wait(NativeProcess::with_inputs(inputs).sign_in_files()).unwrap();
    assert!(!given_none.application_default_credentials);
    assert!(given_none.credentials_file.is_none());
}

/// A path to a sign-in file that may name a place on the network is told from its text alone,
/// on every system, so that the check of CON-126 never asks a host for it: on Windows a UNC path
/// and the device, verbatim and object-manager forms that can reach the redirector; elsewhere a
/// path that begins with `//`. A drive path, in its plain or verbatim form, is looked at: a drive
/// letter mapped to a share cannot be told from its text.
#[test]
fn a_sign_in_path_that_may_name_the_network_is_told_from_its_text() {
    covers!("CON-126");
    for network in [
        r"\\server\share\key.json",
        r"//server/share/key.json",
        r"\\server/share/key.json",
        r"/\server\share\key.json",
        r"\\?\UNC\server\share\key.json",
        r"\\.\UNC\server\share\key.json",
        r"\\?\GLOBALROOT\Device\Mup\server\share\key.json",
        r"\\.\C:\..\UNC\server\share\key.json",
        r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\key.json",
        r"\??\UNC\server\share\key.json",
        r"\\",
    ] {
        assert!(
            may_name_the_network(HostSystem::Windows, network),
            "{network}"
        );
    }
    for local in [
        r"C:\Users\someone\AppData\Roaming\gcloud\application_default_credentials.json",
        r"C:/keys/key.json",
        r"\\?\C:\keys\key.json",
        r"\??\D:\keys\key.json",
        r"\keys\key.json",
        r"keys\key.json",
        r"Z:\mapped\key.json",
        "",
    ] {
        assert!(!may_name_the_network(HostSystem::Windows, local), "{local}");
    }
    for system in [HostSystem::MacOs, HostSystem::Linux] {
        assert!(may_name_the_network(system, "//server/share/key.json"));
        for local in ["/home/someone/key.json", "keys/key.json", r"\\server\share"] {
            assert!(!may_name_the_network(system, local), "{local}");
        }
    }
}
