//! The `gcloud` sign-in as a contract test (QA-057): the sign-in logic of `firecraft-auth`
//! through the desktop `Process` adapter, against the stand-in program built with this kit,
//! copied under a folder whose path holds a space. The real `gcloud` is never looked for or
//! started: the search is given a `PATH` that names only folders these tests made.
//!
//! Nothing a test prints holds a variable of the machine's environment: the stand-in's record of
//! its environment is compared in memory and only counted in a message.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use firecraft_auth::gcloud::outcome::GcloudFailure;
use firecraft_auth::gcloud::run::{PrintFailure, confirm, examine, find, print_token};
use firecraft_auth::gcloud::{PRINT_TOKEN_ARGS, VERSION_ARGS};
use firecraft_model::{Error, UtcTime};
use firecraft_platform_native::process::host_system;
use firecraft_platform_native::{NativeProcess, OsRandom};
use firecraft_ports::fakes::FakeClock;
use firecraft_ports::system::process::{Run, SearchInputs, codes};
use firecraft_ports::{Process, ProgramLocation, Random as _};
use firecraft_testkit::standins::gcloud::{Scenario, StandinGcloud};
use firecraft_testkit::{TempDir, covers, profiles};

/// A tree of the test's own, under the build's own temporary folder: the system's shared one is
/// writable by everyone on Linux, which SEC-126 refuses.
struct Installed {
    _directory: TempDir,
    folder: PathBuf,
    standin: StandinGcloud,
    location: ProgramLocation,
}

fn install(name: &str) -> Installed {
    let directory = TempDir::new_in(Path::new(env!("CARGO_TARGET_TMPDIR")), name).unwrap();
    let folder = directory.path().join("Cloud SDK").join("bin");
    std::fs::create_dir_all(&folder).unwrap();
    let standin =
        StandinGcloud::install(&folder, Path::new(env!("CARGO_BIN_EXE_standin-gcloud"))).unwrap();
    let location =
        ProgramLocation::new(host_system(), standin.program().to_str().unwrap()).unwrap();
    Installed {
        _directory: directory,
        folder,
        standin,
        location,
    }
}

/// The search sees only the folders the test names.
fn process(path: &str, home: Option<&Path>) -> NativeProcess {
    NativeProcess::with_inputs(SearchInputs {
        system: host_system(),
        path: Some(path.to_owned()),
        home: home.map(|home| home.to_str().unwrap().to_owned()),
    })
}

fn delimiter() -> char {
    if cfg!(windows) { ';' } else { ':' }
}

fn clock() -> FakeClock {
    FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000))
}

const VERSION: &[u8] = br#"{"Google Cloud SDK": "500.0.0", "core": "2026.01.01"}"#;

/// The names of this test's own environment, as the stand-in records names.
fn my_variables() -> Vec<String> {
    std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect()
}

/// A salt of 32 bytes from the system's secure generator, new for each test, under which the
/// stand-in records a digest of each variable's value (SEC-120).
fn salt() -> Vec<u8> {
    let mut salt = vec![0; 32];
    OsRandom.fill(&mut salt).unwrap();
    salt
}

/// Whether the stand-in stops writing heartbeats within a few seconds: whether it is gone.
fn stops(standin: &StandinGcloud) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = standin.heartbeats().unwrap();
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(400));
        let now = standin.heartbeats().unwrap();
        if now == last {
            return true;
        }
        last = now;
    }
    false
}

#[tokio::test]
async fn a_first_run_finds_the_standin_without_starting_it() {
    covers!(C: "CON-126");
    let installed = install("gcloud-search");
    let empty = installed.folder.parent().unwrap().join("empty");
    std::fs::create_dir(&empty).unwrap();
    // An entry of another drive or host is never asked about; a folder without it is passed by.
    let unc = if cfg!(windows) {
        r"\\host.invalid\share"
    } else {
        "//host.invalid/share"
    };
    let path = [
        unc,
        empty.to_str().unwrap(),
        installed.folder.to_str().unwrap(),
    ]
    .join(&delimiter().to_string());
    let process = process(&path, None);
    let found = find(&process).await.unwrap();
    assert_eq!(found, Some(installed.location.clone()));
    // Nothing was started: the stand-in records every start.
    assert!(installed.standin.starts().unwrap().is_empty());
}

#[tokio::test]
async fn the_confirmed_standin_is_started_by_its_path_with_the_fixed_arguments_only() {
    covers!(C: "CON-021", "SEC-011", "SEC-118", "SEC-120", "SEC-126");
    let installed = install("gcloud-confirm");
    let salt = salt();
    installed.standin.salt(&salt).unwrap();
    let process = process(installed.folder.to_str().unwrap(), None);
    let examined = examine(&process, installed.location.clone()).await.unwrap();
    assert!(!examined.group_can_write() || cfg!(unix));
    // Nothing runs before the confirmation, and a confirmation of another text runs nothing.
    assert!(confirm(&process, &examined, "yes").await.is_err());
    assert!(installed.standin.starts().unwrap().is_empty());
    installed
        .standin
        .play(&Scenario::prints(VERSION, 0))
        .unwrap();
    let confirmed = confirm(&process, &examined, installed.location.as_str())
        .await
        .unwrap();
    installed
        .standin
        .play(&Scenario::prints(b"standin-token-1\n", 0))
        .unwrap();
    let printed = print_token(&process, &clock(), &confirmed).await.unwrap();
    assert_eq!(printed.token.expose(), b"standin-token-1");

    let starts = installed.standin.starts().unwrap();
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert_eq!(starts[0].args, VERSION_ARGS);
    assert_eq!(starts[1].args, PRINT_TOKEN_ARGS);
    for start in &starts {
        // The working directory is the folder that holds it (SEC-126).
        assert_eq!(
            std::fs::canonicalize(&start.working_directory).unwrap(),
            std::fs::canonicalize(&installed.folder).unwrap()
        );
        // FireCraft's environment, unchanged (SEC-120): the program received the names of this
        // process's variables, no fewer and no more, beyond what the command interpreter of
        // Windows sets for itself. The record holds names only, never a value.
        let (added, missing) = start.variables_against(&my_variables());
        assert_eq!(
            (added.len(), missing.len()),
            (0, 0),
            "variables added, missing, by count"
        );
        // And each with this process's value: the record holds a digest of each value under
        // this test's salt, never the value, and every one equals the digest of the test's own.
        let changed = start.values_against(&salt, &std::env::vars_os().collect::<Vec<_>>());
        assert_eq!(changed.len(), 0, "variables whose value changed, by count");
    }
}

/// Under coverage measurement the stand-in starts itself again without a profile, which the test
/// above would take for a changed environment if the record did not hold what was given.
#[test]
fn the_record_holds_the_environment_given_where_coverage_is_measured() {
    covers!(C: "SEC-120");
    let installed = install("gcloud-measured");
    let salt = salt();
    installed.standin.salt(&salt).unwrap();
    installed
        .standin
        .play(&Scenario::prints(b"token", 3))
        .unwrap();
    let measured = installed.folder.join("run-%p.profraw").into_os_string();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the stand-in gcloud it installed"
    )]
    let output = std::process::Command::new(installed.standin.program())
        .args(PRINT_TOKEN_ARGS)
        .env(profiles::VARIABLE, &measured)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(output.stdout, b"token");
    let starts = installed.standin.starts().unwrap();
    assert_eq!(starts.len(), 1, "one start is recorded once");
    assert_eq!(starts[0].args, PRINT_TOKEN_ARGS);
    let mut given: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| name != profiles::VARIABLE)
        .collect();
    given.push((profiles::VARIABLE.into(), measured));
    let names: Vec<_> = given
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    let (added, missing) = starts[0].variables_against(&names);
    assert_eq!((added.len(), missing.len()), (0, 0), "by count");
    assert_eq!(starts[0].values_against(&salt, &given).len(), 0, "by count");
    // An instrumented stand-in would have written its profile here.
    let left = std::fs::read_dir(&installed.folder).unwrap();
    let profiles = left
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|it| it == "profraw"));
    assert!(cfg!(windows) || profiles.count() == 0);
}

#[tokio::test]
async fn each_outcome_of_the_standin_is_read_as_con_022_says() {
    covers!(C: "CON-022", "SEC-121", "SEC-061");
    let installed = install("gcloud-outcomes");
    let process = process(installed.folder.to_str().unwrap(), None);
    let examined = examine(&process, installed.location.clone()).await.unwrap();
    installed
        .standin
        .play(&Scenario::prints(VERSION, 0))
        .unwrap();
    let confirmed = confirm(&process, &examined, installed.location.as_str())
        .await
        .unwrap();
    let secret = b"ERROR: standin-secret-material-0123456789\n";
    let cases = [
        // Not signed in (KC-282 is open: every non-zero status reads alike).
        (
            Scenario {
                stderr: secret.to_vec(),
                exit: 1,
                ..Scenario::default()
            },
            Err(PrintFailure::Gcloud(GcloudFailure::NotSignedIn)),
        ),
        (
            Scenario {
                exit: 2,
                ..Scenario::default()
            },
            Err(PrintFailure::Gcloud(GcloudFailure::NotSignedIn)),
        ),
        // Exit 0 without a token.
        (
            Scenario::prints(b"", 0),
            Err(PrintFailure::Gcloud(GcloudFailure::NoToken)),
        ),
        // Writing to standard error does not matter when it succeeded.
        (
            Scenario {
                stdout: b"standin-token-2\n".to_vec(),
                stderr: b"WARNING: standin\n".to_vec(),
                ..Scenario::default()
            },
            Ok(&b"standin-token-2"[..]),
        ),
        // More than the limit on either stream (SEC-061).
        (
            Scenario {
                flood_stdout: 64 * 1024 + 1,
                ..Scenario::default()
            },
            Err(PrintFailure::Gcloud(GcloudFailure::NoToken)),
        ),
        (
            Scenario {
                flood_stderr: 1024 * 1024,
                exit: 1,
                ..Scenario::default()
            },
            Err(PrintFailure::Gcloud(GcloudFailure::NoToken)),
        ),
    ];
    for (scenario, expected) in cases {
        installed.standin.play(&scenario).unwrap();
        let result = print_token(&process, &clock(), &confirmed).await;
        match (result, expected) {
            (Ok(printed), Ok(token)) => assert_eq!(printed.token.expose(), token),
            (Err(failure), Err(expected)) => {
                assert_eq!(failure, expected, "{scenario:?}");
                let shown = format!("{failure:?} {}", failure.to_error());
                assert!(!shown.contains("secret"), "{shown}");
            }
            (result, expected) => panic!("{:?} where {expected:?} was expected", result.err()),
        }
    }
}

#[tokio::test]
async fn a_change_to_the_confirmed_file_stops_it_from_being_started() {
    covers!(C: "SEC-126");
    let installed = install("gcloud-changed");
    let process = process(installed.folder.to_str().unwrap(), None);
    let examined = examine(&process, installed.location.clone()).await.unwrap();
    installed
        .standin
        .play(&Scenario::prints(VERSION, 0))
        .unwrap();
    let confirmed = confirm(&process, &examined, installed.location.as_str())
        .await
        .unwrap();
    // The file is replaced by one of another size.
    let mut bytes = std::fs::read(installed.standin.program()).unwrap();
    bytes.extend_from_slice(if cfg!(windows) { b"\r\n" } else { b"\0" });
    std::fs::write(installed.standin.program(), bytes).unwrap();
    let failure = print_token(&process, &clock(), &confirmed)
        .await
        .unwrap_err();
    assert_eq!(failure, PrintFailure::LocationChanged);
    assert!(failure.needs_attention());
    assert_eq!(installed.standin.starts().unwrap().len(), 1);
}

/// The time of a run, which passes only when the test says so.
struct HeldTime {
    began: Instant,
    passed: Arc<AtomicU64>,
}

impl HeldTime {
    fn new() -> Self {
        Self {
            began: Instant::now(),
            passed: Arc::default(),
        }
    }

    /// `process`, with the time limits of its runs measured by this time.
    fn of(&self, process: NativeProcess) -> NativeProcess {
        let (began, passed) = (self.began, Arc::clone(&self.passed));
        process
            .measuring_time_by(move || began + Duration::from_millis(passed.load(Ordering::SeqCst)))
    }

    fn pass(&self, millis: u64) {
        self.passed.fetch_add(millis, Ordering::SeqCst);
    }

    /// Runs `run` with `process`, lets its time limit pass once `runs` says that the program it
    /// is about runs, and gives the error it ends with. The run goes on until the last
    /// millisecond of the limit.
    async fn limits(&self, process: NativeProcess, run: Run, runs: impl Fn() -> bool) -> Error {
        let process = self.of(process);
        let limit = u64::try_from(run.time_limit.as_millis()).unwrap();
        let mut running = process.run(run);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !runs() {
            assert!(Instant::now() < deadline, "the program never ran");
            let polled = tokio::time::timeout(Duration::from_millis(100), &mut running).await;
            assert!(polled.is_err(), "the run ended before its time limit");
        }
        self.pass(limit - 1);
        let polled = tokio::time::timeout(Duration::from_millis(200), &mut running).await;
        assert!(polled.is_err(), "the run ended before its time limit");
        self.pass(1);
        bounded(running).await.unwrap_err()
    }
}

#[tokio::test]
async fn the_time_limit_and_cancellation_end_the_standin() {
    covers!(C: "SEC-119", "ARC-037");
    let installed = install("gcloud-time");
    let process = process(installed.folder.to_str().unwrap(), None);
    let sleeping = Scenario {
        sleep: Duration::from_secs(60),
        ..Scenario::default()
    };
    installed.standin.play(&sleeping).unwrap();
    let run = Run {
        location: installed.location.clone(),
        args: PRINT_TOKEN_ARGS,
        output_limit: 64 * 1024,
        time_limit: Duration::from_secs(2),
    };
    let started = Instant::now();
    let error = process.run(run.clone()).await.unwrap_err();
    assert_eq!(error.code(), codes::TIME_LIMIT);
    let took = started.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(20),
        "{took:?}"
    );
    assert!(stops(&installed.standin), "the stand-in kept running");

    // The two seconds count from before the program is started, and a busy machine may take longer
    // than that to start it. So once more, with a limit that passes while the stand-in sleeps.
    let beats = installed.standin.heartbeats().unwrap();
    let sleeps = || installed.standin.heartbeats().unwrap() > beats;
    let held = HeldTime::new();
    let error = held.limits(process.clone(), run.clone(), sleeps).await;
    assert_eq!(error.code(), codes::TIME_LIMIT);
    assert!(stops(&installed.standin), "the stand-in kept running");

    // Cancelled: the run's future is dropped while the stand-in sleeps, which its heartbeats say.
    let before = installed.standin.starts().unwrap().len();
    let beats = installed.standin.heartbeats().unwrap();
    let mut running = process.run(Run {
        time_limit: Duration::from_secs(60),
        ..run
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while installed.standin.heartbeats().unwrap() == beats {
        assert!(Instant::now() < deadline, "the stand-in never ran");
        let polled = tokio::time::timeout(Duration::from_millis(100), &mut running).await;
        assert!(polled.is_err(), "the run ended before it was cancelled");
    }
    drop(running);
    assert_eq!(installed.standin.starts().unwrap().len(), before + 1);
    assert!(stops(&installed.standin), "the stand-in kept running");
}

/// Asks the stand-in's grandchild to exit when the test ends, whatever its outcome, and waits for
/// it to be gone: a test that fails, because the tree was not ended, still leaves no process
/// behind. It ends nothing by itself; the grandchild exits when it sees the stop file.
struct GrandchildGuard<'a>(&'a StandinGcloud);

impl Drop for GrandchildGuard<'_> {
    fn drop(&mut self) {
        let gone = self.0.stop_grandchild(Duration::from_secs(20));
        if !matches!(gone, Ok(true)) && !std::thread::panicking() {
            panic!("the stand-in's grandchild did not exit when asked: {gone:?}");
        }
    }
}

/// How long the grandchild may take to be gone after the run has returned or been dropped. On
/// Windows the run waits for the job to be empty; on macOS and Linux the group is killed and the
/// grandchild, no child of this process, is reaped by another.
const GONE_WITHIN: Duration = Duration::from_secs(5);

/// The result of a run that must end within its time limit and the time it takes to end the
/// tree. A run that is still waiting for the tree to empty after that fails the test, rather than
/// waiting with it.
async fn bounded(
    run: firecraft_ports::BoxFuture<
        '_,
        Result<firecraft_ports::ProcessOutput, firecraft_model::Error>,
    >,
) -> Result<firecraft_ports::ProcessOutput, firecraft_model::Error> {
    tokio::time::timeout(Duration::from_secs(30) + GONE_WITHIN, run)
        .await
        .unwrap_or_else(|_| panic!("the run did not end after its limit"))
}

fn with_grandchild(scenario: Scenario) -> Scenario {
    Scenario {
        grandchild: true,
        ..scenario
    }
}

fn assert_gone(standin: &StandinGcloud, case: &str) {
    assert!(
        standin.grandchild_started().unwrap(),
        "{case}: the grandchild never ran"
    );
    let gone = standin.grandchild_gone_within(GONE_WITHIN).unwrap();
    assert!(
        gone,
        "{case}: the stand-in's grandchild (process {}) outlived the run",
        standin.grandchild_pid().unwrap_or_default()
    );
}

#[tokio::test]
async fn the_time_limit_ends_every_process_the_standin_started() {
    covers!(C: "SEC-119");
    let installed = install("gcloud-tree-time");
    let _guard = GrandchildGuard(&installed.standin);
    let process = process(installed.folder.to_str().unwrap(), None);
    // The stand-in exits at once; its grandchild keeps both streams open and writes nothing, so
    // the run can only end at its time limit.
    installed
        .standin
        .play(&with_grandchild(Scenario::default()))
        .unwrap();
    let run = Run {
        location: installed.location.clone(),
        args: PRINT_TOKEN_ARGS,
        output_limit: 64 * 1024,
        time_limit: Duration::from_secs(3),
    };
    let runs = || installed.standin.grandchild_started().unwrap();
    let error = HeldTime::new().limits(process, run, runs).await;
    assert_eq!(error.code(), codes::TIME_LIMIT);
    assert_gone(&installed.standin, "time limit");
}

#[tokio::test]
async fn the_output_limit_ends_every_process_the_standin_started() {
    covers!(C: "SEC-119", "SEC-061");
    let installed = install("gcloud-tree-output");
    let _guard = GrandchildGuard(&installed.standin);
    let process = process(installed.folder.to_str().unwrap(), None);
    installed
        .standin
        .play(&with_grandchild(Scenario {
            flood_stdout: 1024 * 1024,
            ..Scenario::default()
        }))
        .unwrap();
    let error = bounded(process.run(Run {
        location: installed.location.clone(),
        args: PRINT_TOKEN_ARGS,
        output_limit: 64 * 1024,
        time_limit: Duration::from_secs(30),
    }))
    .await
    .unwrap_err();
    assert_eq!(error.code(), codes::OUTPUT_LIMIT);
    assert_gone(&installed.standin, "output limit");
}

#[tokio::test]
async fn a_dropped_run_ends_every_process_the_standin_started() {
    covers!(C: "SEC-119", "ARC-037");
    let installed = install("gcloud-tree-drop");
    let _guard = GrandchildGuard(&installed.standin);
    let process = process(installed.folder.to_str().unwrap(), None);
    installed
        .standin
        .play(&with_grandchild(Scenario {
            sleep: Duration::from_secs(60),
            ..Scenario::default()
        }))
        .unwrap();
    let mut run = process.run(Run {
        location: installed.location.clone(),
        args: PRINT_TOKEN_ARGS,
        output_limit: 64 * 1024,
        time_limit: Duration::from_secs(60),
    });
    // The run is polled until the grandchild runs, and then dropped: that is a cancellation.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !installed.standin.grandchild_started().unwrap() {
        assert!(Instant::now() < deadline, "the grandchild never ran");
        let polled = tokio::time::timeout(Duration::from_millis(100), &mut run).await;
        assert!(polled.is_err(), "the run ended before it was dropped");
    }
    drop(run);
    assert_gone(&installed.standin, "dropped run");
}
