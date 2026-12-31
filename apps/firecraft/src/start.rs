//! From the process's first line to its window, and from the window's end to the exit code.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use firecraft_engine::{
    About, BuildInfo, Engine, NetworkPorts, Notify, Ports, StorePorts, commands,
};
use firecraft_model::{Error, Level, Record, StaticText, text};
use firecraft_platform_native::{
    FirstStart, PLATFORM, Ring, RotatingFileSink, RotationPolicy, Start, StoreSetup, SystemClock,
    SystemTimeFormat, TokioSpawner, begin, capabilities, log_directory,
};
use firecraft_ports::{LogSink, Logger, RingBufferSink, Spawner, install_crash_hook};

use crate::closing::Closing;
use crate::command_line::{Mode, exit};
use crate::self_test::{Decision, self_test_code};
use crate::{store, system_check};

/// The application identifier (PRD-040), by which a system that asks a window for one matches it
/// to the app. The packages carry it as well.
pub const APP_ID: &str = "io.github.georgemilroy.firecraft";

/// What differs between the desktop programs outside their windows, in words for the log.
#[derive(Clone, Copy, Debug)]
pub struct Program {
    /// How the program is called.
    pub usage: StaticText,
    /// What draws its window.
    pub renderer: StaticText,
}

/// Why a window could not be shown.
#[derive(Clone, Copy, Debug)]
pub struct Failure {
    pub cause: StaticText,
    /// This machine offers no display or no graphics adapter, rather than the app being at fault.
    pub unavailable: bool,
}

/// What a program's window is built from.
#[derive(Debug)]
pub struct Parts {
    pub mode: Mode,
    pub logger: Logger,
    pub clock: Arc<SystemClock>,
    pub spawner: TokioSpawner,
    /// Where the self-test puts its verdict; `None` in the usual window.
    pub decision: Option<Decision>,
    pub ending: Ending,
    /// The store's ports and the network, for [`Parts::engine`]; `None` in the self-test.
    saved: Saved,
    /// Where a later start asks for this one's window; `None` in the self-test, and where the
    /// store's folder could not be used.
    first: Option<Arc<FirstStart>>,
}

/// The store's ports with the network's, or why there is none.
struct Saved(Option<(StorePorts, Result<NetworkPorts, Error>)>);

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Saved").field(&self.0.is_some()).finish()
    }
}

impl Parts {
    /// Has `ring` called, on a thread that is not the interface's, while a start of the app waits
    /// for this one's window (ARC-045). The interface then shows it and says so with
    /// [`FirstStart::answer`], and calls [`FirstStart::leave`] as it begins to end. `None` where no
    /// other start finds this one.
    pub fn when_started_again(&mut self, ring: Ring) -> Option<Arc<FirstStart>> {
        let first = self.first.clone()?;
        let _ = self.spawner.spawn(Box::pin(Arc::clone(&first).watch(ring)));
        Some(first)
    }

    /// The engine over the desktop adapters, which calls `notify` when the window should look
    /// again, and what is to be done as the window closes. The engine opens the store on one of
    /// its tasks, never on the interface thread (ARC-040); the interface reads the state that
    /// ends in from the engine. The self-test's engine has no store.
    ///
    /// # Errors
    /// The registry of commands refuses one.
    pub fn engine(&mut self, notify: Arc<dyn Notify>) -> Result<(Engine, Closing), Error> {
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PLATFORM,
            capabilities: capabilities(),
        })?;
        let ports = Ports {
            spawner: Arc::new(self.spawner.clone()),
            clock: self.clock.clone(),
            logger: self.logger.clone(),
        };
        let saved = self.saved.0.take();
        let opens_store = saved.is_some();
        let engine = match saved {
            // Logged by `store::network`; the connections say why they are unavailable.
            Some((store, Err(_))) => {
                Engine::with_network_failure(registry, ports, Some(store), Some(notify))
            }
            Some((store, Ok(network))) => {
                Engine::with_network(registry, ports, Some(store), Some(network), Some(notify))
            }
            None => Engine::with_network(registry, ports, None, None, Some(notify)),
        };
        // The days of the usage history follow the system's time zone (ARC-072); told before
        // the store opens, since the history's writer starts with it.
        engine.set_time_format(Arc::new(SystemTimeFormat));
        let closing = Closing::new(
            engine.finish(),
            Arc::new(self.spawner.clone()),
            self.logger.clone(),
        );
        if opens_store {
            let open = engine.open_store();
            let _ = self.spawner.spawn(Box::pin(async move {
                let _ = open.await;
            }));
        }
        Ok((engine, closing))
    }
}

/// How the process ends once its window has. A toolkit may end it from within its own loop, which
/// then never returns to [`main`]: the window does there what `main` would do.
#[derive(Clone, Debug)]
pub struct Ending {
    logger: Logger,
    decision: Option<Decision>,
    file: Option<Arc<RotatingFileSink>>,
}

impl Ending {
    /// The exit code for a window that ended with `result`, whose failure is logged.
    #[must_use]
    pub fn code(&self, result: Result<(), Failure>) -> u8 {
        match (result, &self.decision) {
            (Err(failure), _) => {
                self.logger.log(
                    Record::new(Level::Error, text!("the window could not start"))
                        .with_fact(text!("cause"), failure.cause),
                );
                if failure.unavailable {
                    exit::UNAVAILABLE
                } else {
                    exit::FAILED
                }
            }
            (Ok(()), None) => 0,
            (Ok(()), Some(decision)) => self_test_code(decision.verdict()),
        }
    }

    /// Writes what the log still holds to the disk. Nothing is logged after it.
    pub fn close_log(&self) {
        CloseLog(self.file.clone()).close();
    }
}

/// Runs `program`, whose window `window` shows until it is closed.
pub fn main(program: &Program, window: impl FnOnce(Parts) -> Result<(), Failure>) -> ExitCode {
    #[cfg(feature = "keychain-test")]
    if let Some(code) = hidden_keychain_command() {
        return ExitCode::from(code);
    }
    let (sink, file) = log_sink();
    // The crash hook keeps the sink alive, so it is never dropped, and its writer thread would
    // end with the process before writing what is queued. Closing it waits for that, so the last
    // records (why the command line was refused, the self-test's verdict, the crash note) reach
    // the disk: the guard closes it when `main` returns and when a panic unwinds out of `run`.
    let _close = CloseLog(file.clone());
    let code = run(program, window, sink, file);
    ExitCode::from(code)
}

/// The hidden command of a build with the test-only `keychain-test` feature, before anything
/// else: no log, no window, only the test item named on the command line (LOC-017, see
/// `firecraft_platform_native::vault::test_item`). `None` when the command line does not ask for
/// it. A release build has neither the argument nor this function (ARC-091).
#[cfg(feature = "keychain-test")]
fn hidden_keychain_command() -> Option<u8> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    firecraft_platform_native::vault::test_item::run(&args)
}

/// Closes the log file, if there is one, when dropped. Closing twice is harmless.
struct CloseLog(Option<Arc<RotatingFileSink>>);

impl CloseLog {
    fn close(&self) {
        if let Some(file) = &self.0 {
            file.close();
        }
    }
}

impl Drop for CloseLog {
    fn drop(&mut self) {
        self.close();
    }
}

/// The app, from the log on: returns the exit code. `file` is the log file behind `sink`, if
/// there is one, so that it can be closed on the ways out that do not return here.
fn run(
    program: &Program,
    window: impl FnOnce(Parts) -> Result<(), Failure>,
    sink: Arc<dyn LogSink + Send + Sync>,
    file: Option<Arc<RotatingFileSink>>,
) -> u8 {
    let clock = Arc::new(SystemClock::new());
    let main_thread = std::thread::current().id();
    let crash_log = CloseLog(file.clone());
    install_crash_hook(
        Arc::clone(&sink),
        clock.clone(),
        firecraft_model::package_version!(),
        PLATFORM,
        // The note is written; the panic then ends the thread as it would have, and on the main
        // thread the process with it. In that case the log is closed first, so that the note
        // reaches the disk whatever runs during the unwinding. A panic on another thread (an
        // engine task, which the runtime catches) leaves the log open for the app that goes on.
        Box::new(move |_| {
            if cfg!(panic = "abort") || std::thread::current().id() == main_thread {
                crash_log.close();
            }
        }),
    );
    let logger = Logger::new(sink, clock.clone());
    let mode = match Mode::from_args(std::env::args_os().skip(1)) {
        Ok(mode) => mode,
        Err(usage) => {
            logger.log(usage.record(program.usage));
            return exit::USAGE;
        }
    };
    let Ok(runtime) = task_runtime() else {
        logger.log(Record::new(
            Level::Error,
            text!("the task runtime could not start"),
        ));
        return exit::FAILED;
    };
    let spawner = TokioSpawner::new(runtime.handle().clone());
    let first = match place_among_starts(mode, store_directory(), &runtime, &logger) {
        Some(Among::Later) => return 0,
        Some(Among::First(first)) => Some(first),
        None => None,
    };
    let decision =
        (mode == Mode::SelfTest).then(|| Decision::new(logger.clone(), program.renderer));
    if let Some(decision) = &decision {
        let watchdog_log = CloseLog(file.clone());
        decision.watch_deadline(Box::new(move || watchdog_log.close()));
        // Under the watchdog, so that a hung keychain or socket still ends the test.
        let asked = system_check::asked(std::env::var_os(system_check::ASK).as_deref());
        let report = system_check::run(&runtime, &logger, asked);
        logger.log(report.record());
        if !report.passed() {
            return exit::SYSTEM_CHECK;
        }
    }

    let ending = Ending {
        logger: logger.clone(),
        decision: decision.clone(),
        file,
    };
    // Like the store, the network is the window's only: the self-test sends no request.
    let saved = store_ports(mode, &logger).map(|store| (store, store::network(&logger)));
    // Its place is another start's only once this one has let go of the store.
    let place = first.clone();
    let result = window(Parts {
        mode,
        logger,
        clock,
        spawner,
        decision,
        ending: ending.clone(),
        saved: Saved(saved),
        first,
    });
    // What must be written was written, or given up on, as the window closed ([`Closing`]); the
    // engine's other tasks are abandoned with it.
    runtime.shutdown_background();
    let code = ending.code(result);
    drop(place);
    code
}

/// The folder of this build's store, by which the starts of the app find each other.
fn store_directory() -> Option<PathBuf> {
    StoreSetup::for_this_build().directory().ok()
}

/// Which start of the app this is.
#[derive(Debug)]
enum Among {
    /// The app runs already and showed its window: this start has nothing to do.
    Later,
    /// None ran before. Later ones are answered through this.
    First(Arc<FirstStart>),
}

/// Before there is a window or a store: whether the app runs already over the store in
/// `directory` (ARC-045). `None` when that is not known; the window opens then, and the store's own lock keeps two
/// apps from writing. The self-test is no start of the app, and asks nothing.
fn place_among_starts(
    mode: Mode,
    directory: Option<PathBuf>,
    runtime: &tokio::runtime::Runtime,
    logger: &Logger,
) -> Option<Among> {
    let directory = directory.filter(|_| mode == Mode::Window)?;
    let said = match runtime.block_on(begin(&directory, logger)) {
        Ok(Start::Second) => {
            logger.log(Record::new(
                Level::Info,
                text!("the app runs already and showed its window"),
            ));
            return Some(Among::Later);
        }
        Ok(Start::First(first)) => return Some(Among::First(first)),
        Ok(Start::Unanswered) => text!("the app runs already and did not answer"),
        Err(_) => text!("a later start of the app will not find this window"),
    };
    logger.log(Record::new(Level::Warn, said));
    None
}

/// The runtime the engine's tasks run on: two threads, with the drivers the desktop adapters
/// need. A socket and a wait on the clock (`Clock::sleep`) each need theirs: `tokio` panics when
/// one is polled on a runtime built without it.
pub(crate) fn task_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    builder.worker_threads(2).thread_name("firecraft-engine");
    firecraft_platform_native::enable_drivers(&mut builder).build()
}

/// The store's ports for `mode`. The self-test opens no store and builds no key protector: it
/// runs against release builds, whose store and keychain item are the user's (LOC-017). In the
/// window, nothing is opened here either: the engine opens the store on a task.
fn store_ports(mode: Mode, logger: &Logger) -> Option<StorePorts> {
    match mode {
        Mode::Window => Some(store::ports(logger.clone())),
        Mode::SelfTest => None,
    }
}

/// The rotating log in the log directory, or a ring buffer in memory when there is no such
/// directory or it cannot be opened: the app runs without a log file rather than not at all.
/// The file sink is returned a second time, so that it can be closed before the process ends.
fn log_sink() -> (
    Arc<dyn LogSink + Send + Sync>,
    Option<Arc<RotatingFileSink>>,
) {
    match log_directory().and_then(|dir| RotatingFileSink::open(&dir, RotationPolicy::default())) {
        Ok(sink) => {
            let file = Arc::new(sink);
            (
                Arc::clone(&file) as Arc<dyn LogSink + Send + Sync>,
                Some(file),
            )
        }
        Err(error) => (kept_in_memory(&error), None),
    }
}

/// The log in memory, which begins with why there is no file.
fn kept_in_memory(error: &Error) -> Arc<RingBufferSink> {
    let sink = Arc::new(RingBufferSink::default());
    Logger::new(sink.clone(), Arc::new(SystemClock::new())).log(
        Record::new(
            Level::Warn,
            text!("the log is kept in memory only: no log file could be opened"),
        )
        .with_error(error),
    );
    sink
}

#[cfg(test)]
mod tests {
    use super::{
        Among, Ending, Failure, kept_in_memory, place_among_starts, store_ports, task_runtime,
    };
    use crate::command_line::{Mode, exit};
    use crate::self_test::{Decision, Seen, Verdict};
    use firecraft_model::{Category, Error, error_code, text};
    use firecraft_platform_native::SystemClock;
    use firecraft_ports::{Clock as _, Logger, RingBufferSink};
    use firecraft_testkit::covers;
    use std::sync::Arc;
    use std::time::Duration;

    /// The self-test, which runs against release builds, gets no store and so opens none and
    /// builds no key protector; the window gets the store's ports, and making them opens
    /// nothing (LOC-017).
    #[test]
    fn the_self_test_has_no_store_and_the_window_opens_none_until_the_engine_does() {
        covers!("LOC-017");
        let logger = Logger::new(
            Arc::new(RingBufferSink::default()),
            Arc::new(SystemClock::new()),
        );
        assert!(store_ports(Mode::SelfTest, &logger).is_none());
        assert!(store_ports(Mode::Window, &logger).is_some());
    }

    #[test]
    fn a_log_that_has_no_file_begins_with_why() {
        covers!("ARC-080");
        let error = Error::new(Category::Internal, error_code!("log.open_failed"));
        let entries = kept_in_memory(&error).entries();
        assert_eq!(entries.len(), 1);
        let line = entries[0].to_string();
        assert!(
            line.contains("WARN the log is kept in memory only"),
            "{line}"
        );
        assert!(line.contains("code=log.open_failed"), "{line}");
    }

    /// Whoever starts the app while it runs gets the window there is and no second one; the
    /// self-test, which may run beside the app, asks nothing and is never asked.
    #[test]
    fn a_second_start_asks_for_the_first_window_and_opens_none() {
        covers!("ARC-045");
        let folder = firecraft_testkit::TempDir::new("starts").unwrap();
        let sink = Arc::new(RingBufferSink::default());
        let logger = Logger::new(sink.clone(), Arc::new(SystemClock::new()));
        let runtime = task_runtime().unwrap();
        let start = |mode| {
            let directory = Some(folder.path().to_path_buf());
            place_among_starts(mode, directory, &runtime, &logger)
        };
        assert!(start(Mode::SelfTest).is_none());
        let Some(Among::First(first)) = start(Mode::Window) else {
            panic!("no app ran before");
        };
        let (shows, shown) = std::sync::mpsc::channel();
        let answers = Arc::clone(&first);
        let watch = runtime.spawn(Arc::clone(&first).watch(Arc::new(move || {
            answers.answer(|| shows.send(()).is_ok());
        })));
        assert!(matches!(start(Mode::Window), Some(Among::Later)));
        assert!(shown.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(start(Mode::SelfTest).is_none());
        assert!(shown.try_recv().is_err());
        let logged: Vec<String> = sink.entries().iter().map(ToString::to_string).collect();
        assert_eq!(logged.len(), 1, "{logged:?}");
        assert!(logged[0].contains("showed its window"));
        watch.abort();
    }

    /// A wait on the clock works on the engine's runtime. `tokio` panics when one is polled on
    /// a runtime built without its timer, which nothing shows until the first command that
    /// waits; the adapter's own test shows that the same call turns on the I/O driver.
    #[test]
    fn the_task_runtime_has_the_adapters_drivers() {
        covers!("ARC-004");
        let runtime = task_runtime().unwrap();
        let clock = firecraft_platform_native::SystemClock::new();
        runtime.block_on(async move {
            clock.sleep(Duration::from_millis(1)).await;
        });
    }

    /// A window that failed says why and never passes for one that was closed, and a self-test
    /// passes by its verdict only.
    #[test]
    fn the_exit_code_says_how_the_window_ended() {
        covers!("PRD-002");
        let sink = Arc::new(RingBufferSink::default());
        let logger = Logger::new(sink.clone(), Arc::new(SystemClock::new()));
        let ending = |decision| Ending {
            logger: logger.clone(),
            decision,
            file: None,
        };
        let failure = |unavailable| {
            Err(Failure {
                cause: text!("graphics"),
                unavailable,
            })
        };
        assert_eq!(ending(None).code(Ok(())), 0);
        assert_eq!(ending(None).code(failure(false)), exit::FAILED);
        assert_eq!(ending(None).code(failure(true)), exit::UNAVAILABLE);
        let logged: Vec<String> = sink.entries().iter().map(ToString::to_string).collect();
        assert_eq!(logged.len(), 2, "{logged:?}");
        assert!(logged[0].contains("the window could not start cause=graphics"));

        let decision = Decision::new(logger.clone(), text!("gpui"));
        let test = ending(Some(decision.clone()));
        assert_eq!(test.code(Ok(())), exit::NO_VERDICT);
        decision.decide(Verdict::Passed, &Seen::default());
        assert_eq!(test.code(Ok(())), 0);
        assert_eq!(test.code(failure(true)), exit::UNAVAILABLE);
    }
}
