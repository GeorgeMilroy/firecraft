//! # firecraft (desktop app)
//!
//! The composition root of the desktop app: it wires the `platform-native` adapters into the
//! engine and shows the `ui` crate's [`App`] in a native window.
//!
//! Only this app, `firecraft-cli` and `firecraft-web` may depend on adapters, and only this app
//! and `firecraft-web` may depend on an interface library, `eframe` (ARC-010, ARC-011). It must
//! not depend on `platform-web` or on another app. It holds no interface text and draws nothing
//! itself: the window title and everything inside the window come from `firecraft-ui`.
//!
//! ## What it sets up
//!
//! - The rotating log of `platform-native` (ARC-080), or the in-memory ring buffer when the log
//!   directory cannot be opened, and the crash hook of `firecraft-ports` writing to it
//!   (SEC-043). After the note is written, the panic continues as usual. The log is closed, so
//!   that what is queued reaches the disk, on every way out: when `main` returns, when a panic
//!   unwinds out of it (a guard), after the crash note of a panic that ends the process (the
//!   crash hook), and before the self-test's watchdog ends it.
//! - A `tokio` runtime with two worker threads for the engine's tasks, so that no command runs on
//!   the interface thread (ARC-040), and the engine with a notify that asks the window for a
//!   repaint, so that the window repaints on engine events and never while idle (ARC-043).
//! - The window: a native title bar and native window controls (UX-007), a minimum size that
//!   keeps the narrowest layout width of UX-042, and rendering through `wgpu` (ADR-0001), which
//!   chooses Direct3D 12 or Vulkan on Windows and Metal on macOS.
//! - A window the app minimized itself comes back to life (UX-007): on macOS `eframe` holds a
//!   window minimized from the moment the app asks for it and never asks the window again
//!   (KC-359), and it runs no interface for a minimized window. [`follow_minimized`] withdraws
//!   that once the window has the keyboard focus again, or never lost it.
//! - The theme follows the system live (UX-060): `eframe` passes the window system's theme to
//!   egui with every frame.
//! - Reduced motion follows the system (UX-125): `platform-native` reads the setting when the
//!   window opens, on a thread of its own so that the interface thread does not wait for it
//!   (ARC-040), with motion reduced until the answer arrives. An answer that has not arrived
//!   five seconds after the window opened (a call into the system that hangs) counts as a failed
//!   reading, so Settings says so, and is still taken if it arrives later. The setting is read
//!   again, while frames are drawn,
//!   once at least two seconds have passed since the last reading, by the app's monotonic clock.
//!   The app does not repaint to read it again: a change made while the window is idle shows
//!   with the first frame drawn after it (when the pointer moves over the window or the window
//!   regains focus, say), and while frames are drawn within two seconds. Where the setting has
//!   never been read (Linux at this stage, or a failed call) the reading is unknown, and Settings
//!   says what following the system means then; a reading that fails after one succeeded keeps
//!   the last good one. The toolkit does not report the kind of pointer, so the app passes the
//!   default (fine).
//!
//! ## Exit codes
//!
//! | Code | Meaning |
//! | --- | --- |
//! | 0 | The window was closed, or `--self-test` passed (`result=app_frame_read_back`). |
//! | 1 | The app could not start: the task runtime or the window failed for a reason other than 69. The log says which. |
//! | 2 | The command line is not valid: the log says what was wrong (an unknown argument, or more than one), never the argument itself. |
//! | 10 | `--self-test`: no `wgpu` renderer is attached to the window (`result=no_renderer`). |
//! | 11 | `--self-test`: the frame was not read back from the adapter in time (`result=not_read_back`). |
//! | 12 | `--self-test`: the frame read back lacks the marker (`result=no_marker`). |
//! | 13 | `--self-test`: the frame read back lacks the app's own drawing (`result=no_app_frame`). |
//! | 14 | `--self-test`: no verdict within 60 seconds; the watchdog ended the app (`result=timeout`). |
//! | 15 | `--self-test`: the window closed before the test decided. |
//! | 16 | `--self-test`: a check beyond the renderer failed (`self-test system checks`): the test-kit feature is compiled in, the loopback request, or when asked the store or the keychain round trip. The window is not opened. |
//! | 69 | No window or graphics adapter is available here (`EX_UNAVAILABLE` of BSD's `sysexits.h`): no display, or no adapter that `wgpu` can use. |
//! | 101 | The app panicked (Rust's code for a panic that ends `main`): the log ends with the crash note (version, platform, place in the source). |
//!
//! ## `--self-test`
//!
//! Starts the app as usual with its window hidden, draws a few frames into it through the `wgpu`
//! renderer, reads one back from the graphics adapter and checks both a marker painted into it
//! and the app's own drawing (see `self_test.rs` for what that proves), and exits with the code
//! of its verdict. Before the window opens it checks the rest of QA-054 (`system_check.rs`): that
//! the test kit is absent (the app's `testkit` feature and the test routing of the desktop adapter
//! and the ports), a request over loopback through the app's own HTTP adapter,
//! and, only when continuous integration asks for them through `FIRECRAFT_SELF_TEST_SYSTEM`, a
//! store of its own in a temporary folder and a keychain round trip on an item of its own
//! (`self-test/v1`). It never opens the user's store and never builds a key protector: it runs
//! against the release build, whose store and keychain item are the user's (LOC-017).
//!
//! ## The store
//!
//! In the window, the engine opens the encrypted store on one of its tasks as the app starts,
//! in the data folder of spec 004 with the device key in the system keychain. A build with the
//! test-only `testkit` feature uses the folder `FIRECRAFT_TEST_DATA_DIR` names instead, and no
//! store without it (see `firecraft_platform_native::store_setup`).

// The app has no console on Windows, in debug builds as in release, so that what is tested is
// what users run; only the unit tests' own harness keeps one. The app prints nothing: its
// messages go to its log. (`not(test)` rather than `not(debug_assertions)` also keeps the unit
// tests below unrestricted for the trace, QA-030.)
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod self_test;
mod store;
mod system_check;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use firecraft_engine::{About, BuildInfo, Caller, Engine, Notify, Ports, StorePorts, commands};
use firecraft_model::{Level, MonotonicTime, Record, text};
use firecraft_platform_native::{
    PLATFORM, RotatingFileSink, RotationPolicy, SystemClock, SystemMotion, TokioSpawner,
    capabilities, log_directory,
};
use firecraft_ports::{
    BoxFuture, Clock, LogSink, Logger, RingBufferSink, Spawner, install_crash_hook,
};
use firecraft_ui::app::{self as ui_app, App, Host, System};
use firecraft_ui::appearance::Motion;

use crate::self_test::{SelfTest, Verdict};

/// The exit codes of the table above. Those of the self-test's verdicts are
/// [`Verdict::exit_code`].
mod exit {
    pub const FAILED: u8 = 1;
    pub const USAGE: u8 = 2;
    /// `--self-test`: the window closed before the test decided.
    pub const NO_VERDICT: u8 = 15;
    /// `--self-test`: a check beyond the renderer failed.
    pub const SYSTEM_CHECK: u8 = 16;
    /// `EX_UNAVAILABLE` of BSD's `sysexits.h`: a service the program needs is not available.
    pub const UNAVAILABLE: u8 = 69;
}

/// How the app was asked to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The usual window.
    Window,
    /// `--self-test`.
    SelfTest,
}

impl Mode {
    /// The mode named by the command line, or what is wrong with it.
    fn from_args(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Self, Usage> {
        let mode = match args.next() {
            None => Self::Window,
            Some(arg) if arg == "--self-test" => Self::SelfTest,
            Some(_) => return Err(Usage::UnknownArgument),
        };
        match args.next() {
            None => Ok(mode),
            Some(_) => Err(Usage::TooManyArguments),
        }
    }
}

/// What is wrong with a command line that is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Usage {
    /// The first argument is not `--self-test`.
    UnknownArgument,
    /// More than one argument.
    TooManyArguments,
}

impl Usage {
    /// The record that says what was wrong and what is accepted. It never holds the argument:
    /// the log takes text written in the source only (ARC-081), and the release build on Windows
    /// has no console to print to, so the log is where the reason goes.
    fn record(self) -> Record {
        let reason = match self {
            Self::UnknownArgument => text!("unknown_argument"),
            Self::TooManyArguments => text!("more_than_one_argument"),
        };
        Record::new(Level::Error, text!("the command line is not valid"))
            .with_fact(text!("reason"), reason)
            .with_fact(text!("usage"), text!("firecraft [--self-test]"))
    }
}

fn main() -> ExitCode {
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
    let code = run(sink, file);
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
fn run(sink: Arc<dyn LogSink + Send + Sync>, file: Option<Arc<RotatingFileSink>>) -> u8 {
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
            logger.log(usage.record());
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
    let self_test = (mode == Mode::SelfTest).then(|| SelfTest::new(logger.clone()));
    let verdict = self_test.as_ref().map(SelfTest::verdict);
    if let Some(test) = &self_test {
        let watchdog_log = CloseLog(file);
        test.watch_deadline(Box::new(move || watchdog_log.close()));
        // Under the watchdog, so that a hung keychain or socket still ends the test.
        let asked = system_check::asked(std::env::var_os(system_check::ASK).as_deref());
        let report = system_check::run(&runtime, &logger, asked);
        logger.log(report.record());
        if !report.passed() {
            return exit::SYSTEM_CHECK;
        }
    }

    let store = store_ports(mode, &logger);
    // Like the store, the network is the window's only: the self-test sends no request.
    let network = store.as_ref().map(|_| store::network(&logger));
    let creator_logger = logger.clone();
    let closing_logger = logger.clone();
    let mut system_motion = SystemMotion::new(logger.clone());
    let result = eframe::run_native(
        &ui_app::product_name(),
        native_options(mode),
        Box::new(move |cc| {
            let read: ReadMotion = Box::new(move || system_motion.reduced());
            let wake = cc.egui_ctx.clone();
            let first = read_first_off_thread(read, move || wake.request_repaint());
            let motion = FollowedMotion::new(first, clock.monotonic());
            let frame_clock = Arc::clone(&clock);
            let host_clock: Arc<dyn firecraft_ports::Clock> = clock.clone();
            let ctx = cc.egui_ctx.clone();
            let notify: Arc<dyn Notify> = Arc::new(move || ctx.request_repaint());
            let registry = commands::registry(About {
                build: BuildInfo::this_build(),
                platform: PLATFORM,
                capabilities: capabilities(),
            })?;
            let ports = Ports {
                spawner: Arc::new(spawner.clone()),
                clock,
                logger: creator_logger,
            };
            let opens_store = store.is_some();
            let engine = match network {
                // Logged by `network`; the connections say why they are unavailable.
                Some(Err(_)) => Engine::with_network_failure(registry, ports, store, Some(notify)),
                network => Engine::with_network(
                    registry,
                    ports,
                    store,
                    network.and_then(Result::ok),
                    Some(notify),
                ),
            };
            // The days of the usage history follow the system's time zone (ARC-072); told before
            // the store opens, since the history's writer starts with it.
            engine.set_time_format(Arc::new(firecraft_platform_native::SystemTimeFormat));
            let closing = Closing {
                work: Some(engine.finish()),
                spawner: Arc::new(spawner.clone()),
                logger: closing_logger,
            };
            if opens_store {
                // Opened on an engine task, never on the interface thread (ARC-040); the
                // interface reads the state it ends in from the engine.
                let open = engine.open_store();
                let _ = spawner.spawn(Box::pin(async move {
                    let _ = open.await;
                }));
                // One discovery at start, on loopback only, when **Find emulators at start** is on
                // (CON-117); the command reads the setting, and Home reads what it found. The CLI
                // never runs it. The interface starts it, as the user asked in its settings.
                let _ = engine
                    .by(Caller::Interface)
                    .call::<commands::connections::DiscoverEmulators>(
                        commands::connections::DiscoverParams { at_start: true },
                    );
            }
            // The picker shows its filters under the interface's words for them.
            let labels: firecraft_platform_native::FilterLabels = Arc::new(ui_app::filter_label);
            let mut app = App::new(Host {
                platform: PLATFORM,
                capabilities: capabilities(),
                engine,
                spawner: Arc::new(spawner.clone()),
                files: Some(Arc::new(firecraft_platform_native::NativeFilePicker::new(
                    labels,
                ))),
                // Addresses open in the system browser (CON-100, SEC-032).
                opener: Some(Arc::new(firecraft_platform_native::NativeOpener::new())),
                // The desktop keeps its data in its own folder: no browser to ask (SEC-077).
                storage: None,
                clock: host_clock,
                // The system's time zone and clock (ARC-072).
                time_format: Arc::new(firecraft_platform_native::SystemTimeFormat),
            });
            // What the diagnostics bundle says draws the window (ARC-082).
            if let Some(state) = &cc.wgpu_render_state {
                let backend = state.adapter.get_info().backend;
                app = app.with_renderer(format!("wgpu, {backend:?}"));
            }
            app.start(&cc.egui_ctx);
            Ok(Box::new(Desktop {
                app,
                self_test,
                clock: frame_clock,
                motion,
                minimized: Minimized::No,
                closing,
            }))
        }),
    );
    // What must be written was written, or given up on, as the window closed ([`Closing`]); the
    // engine's other tasks are abandoned with it.
    runtime.shutdown_background();
    match (result, verdict) {
        (Err(error), _) => {
            logger.log(
                Record::new(Level::Error, text!("the window could not start"))
                    .with_fact(text!("cause"), start_error(&error)),
            );
            if is_unavailable(&error) {
                exit::UNAVAILABLE
            } else {
                exit::FAILED
            }
        }
        (Ok(()), None) => 0,
        (Ok(()), Some(verdict)) => self_test_code(verdict.get().copied()),
    }
}

/// The runtime the engine's tasks run on: two threads, with the drivers the desktop adapters
/// need. A socket and a wait on the clock (`Clock::sleep`) each need theirs: `tokio` panics when
/// one is polled on a runtime built without it.
fn task_runtime() -> std::io::Result<tokio::runtime::Runtime> {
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

/// The exit code of a self-test that ended with `verdict`, or with none.
fn self_test_code(verdict: Option<Verdict>) -> u8 {
    verdict.map_or(exit::NO_VERDICT, Verdict::exit_code)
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
        Err(_) => (Arc::new(RingBufferSink::default()), None),
    }
}

/// The application identifier (PRD-040), by which a Linux desktop matches a window to the app's
/// desktop entry. Windows and macOS take theirs from the package.
const APP_ID: &str = "io.github.georgemilroy.firecraft";

/// FireCraft's icon (PRD-043) at 64 by 64 pixels, as the straight-alpha RGBA rows that
/// `cargo xtask icon --write` renders, so that the app needs no image decoder.
const WINDOW_ICON: &[u8] = include_bytes!("../assets/icon/firecraft-64.rgba");

/// The side of [`WINDOW_ICON`], in pixels.
const WINDOW_ICON_SIZE: u32 = 64;

/// The icon of the window and of its taskbar button. On macOS the Dock shows the app bundle's
/// icon, drawn at every size, and a window icon would replace it with this small one, so the
/// window gets none there; an empty icon also keeps the toolkit's own logo out.
fn window_icon() -> egui::IconData {
    if cfg!(target_os = "macos") {
        egui::IconData::default()
    } else {
        egui::IconData {
            rgba: WINDOW_ICON.to_vec(),
            width: WINDOW_ICON_SIZE,
            height: WINDOW_ICON_SIZE,
        }
    }
}

fn native_options(mode: Mode) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_title(ui_app::product_name())
        .with_app_id(APP_ID)
        .with_inner_size(ui_app::DEFAULT_WINDOW_SIZE)
        .with_min_inner_size(ui_app::MIN_WINDOW_SIZE)
        // UX-007: the system's own title bar and window controls.
        .with_decorations(true)
        .with_icon(Arc::new(window_icon()))
        .with_visible(mode == Mode::Window);
    eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        centered: true,
        ..eframe::NativeOptions::default()
    }
}

/// Whether the window could not start because this machine offers no display or no graphics
/// adapter, rather than because of a fault in the app.
fn is_unavailable(error: &eframe::Error) -> bool {
    matches!(
        error,
        eframe::Error::Winit(_)
            | eframe::Error::WinitEventLoop(_)
            | eframe::Error::Wgpu(
                eframe::egui_wgpu::WgpuError::RequestAdapterError(_)
                    | eframe::egui_wgpu::WgpuError::NoSurfaceFormatsAvailable
                    | eframe::egui_wgpu::WgpuError::CreateSurfaceError(_)
            )
    )
}

/// The kind of a start error, as text written in the source (ARC-081).
fn start_error(error: &eframe::Error) -> firecraft_model::StaticText {
    match error {
        eframe::Error::AppCreation(_) => text!("app_creation"),
        eframe::Error::Winit(_) | eframe::Error::WinitEventLoop(_) => text!("window_system"),
        eframe::Error::Wgpu(_) => text!("graphics"),
    }
}

/// How long a reading of the system's reduced-motion setting is used before it is read again.
const MOTION_READ_INTERVAL: Duration = Duration::from_secs(2);

/// How long the frames wait for the first reading before they take it as failed: a call into the
/// system that never returns must not leave motion reduced for good with no word of why.
const FIRST_READING_WAIT: Duration = Duration::from_secs(5);

/// What the frames know of the system's reduced-motion setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    /// The first reading has not arrived yet.
    NotYet,
    /// The last reading that succeeded: whether the system asks for reduced motion.
    Read(bool),
    /// No reading has ever succeeded: the setting cannot be read here.
    Failed,
}

/// The first reading of the setting with the reader that made it, sent back by the thread that
/// made it.
type FirstReading<R> = std::sync::mpsc::Receiver<(Option<bool>, R)>;

/// Makes the first reading of the setting through `read` on a thread of its own, and calls `wake`
/// once it is there. On Windows that first reading loads a Windows Runtime class, which took
/// about 4 ms when measured, as long as a whole frame may take (ARC-040); later readings take
/// microseconds. If the thread cannot start, the reader is lost with it and the reading reads as
/// failed.
fn read_first_off_thread<R>(mut read: R, wake: impl FnOnce() + Send + 'static) -> FirstReading<R>
where
    R: FnMut() -> Option<bool> + Send + 'static,
{
    let (send, receive) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("firecraft-motion".to_owned())
        .spawn(move || {
            let reading = read();
            // The interface may be gone already; then nobody needs the answer.
            if send.send((reading, read)).is_ok() {
                wake();
            }
        });
    receive
}

/// The system's reduced-motion setting as the frames see it. The first reading is made off the
/// interface thread ([`read_first_off_thread`]); until it arrives the frames draw with motion
/// reduced, so that a user who asked for it never sees motion while the app finds out, and
/// Settings says nothing about it; once [`FIRST_READING_WAIT`] has passed without it, the
/// setting reads as never read, as after a failed reading, and the first reading is still taken
/// when it comes. From then on a frame drawn [`MOTION_READ_INTERVAL`] or more
/// after the last reading reads it again, on the interface thread, where it takes microseconds.
/// Reading is a call into the operating system, so it is not made on every frame, and it never
/// asks for a frame itself: an idle window stays idle (ARC-043). A reading that fails after one
/// succeeded keeps the last good one: only a setting never read counts as unreadable.
struct FollowedMotion<R> {
    /// The first reading, until it arrives.
    first: Option<FirstReading<R>>,
    /// When the frames began to wait for the first reading.
    waited_from: MonotonicTime,
    /// The reader, once the first reading has brought it back.
    read: Option<R>,
    read_at: MonotonicTime,
    known: Known,
}

impl<R: FnMut() -> Option<bool>> FollowedMotion<R> {
    /// Waits for `first`, the first reading, without blocking.
    const fn new(first: FirstReading<R>, now: MonotonicTime) -> Self {
        Self {
            first: Some(first),
            waited_from: now,
            read: None,
            read_at: now,
            known: Known::NotYet,
        }
    }

    /// Takes in a reading: a failure changes nothing once a reading has succeeded.
    const fn accept(&mut self, reading: Option<bool>) {
        self.known = match (reading, self.known) {
            (Some(reduced), _) => Known::Read(reduced),
            (None, Known::Read(reduced)) => Known::Read(reduced),
            (None, Known::NotYet | Known::Failed) => Known::Failed,
        };
    }

    /// The setting for a frame drawn at `now`: reduced while the first reading has not arrived,
    /// and `None` when it has never been read, or has not arrived [`FIRST_READING_WAIT`] after
    /// the frames began to wait for it.
    fn at(&mut self, now: MonotonicTime) -> Option<Motion> {
        if let Some(first) = &self.first {
            match first.try_recv() {
                Ok((reading, read)) => {
                    self.first = None;
                    self.read = Some(read);
                    self.read_at = now;
                    self.accept(reading);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if self.known == Known::NotYet
                        && now.saturating_duration_since(self.waited_from) >= FIRST_READING_WAIT
                    {
                        self.known = Known::Failed;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.first = None;
                    self.known = Known::Failed;
                }
            }
        } else if now.saturating_duration_since(self.read_at) >= MOTION_READ_INTERVAL
            && let Some(read) = &mut self.read
        {
            let reading = read();
            self.read_at = now;
            self.accept(reading);
        }
        match self.known {
            Known::NotYet | Known::Read(true) => Some(Motion::Reduced),
            Known::Read(false) => Some(Motion::Full),
            Known::Failed => None,
        }
    }
}

/// How long a window that the app told to minimize may keep the keyboard focus before the app
/// takes it that the system did not minimize the window.
const MINIMIZE_GRACE: Duration = Duration::from_secs(2);

/// Where a window stands that the app minimized itself (Command-M on macOS, UX-007).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Minimized {
    /// The toolkit does not hold the window to be minimized.
    No,
    /// Held to be minimized while it still has the keyboard focus, first seen so at `since`:
    /// on its way to the Dock, or a window that did not go.
    Leaving { since: MonotonicTime },
    /// Held to be minimized and without the keyboard focus: in the Dock, as far as the app can
    /// tell.
    Away,
}

/// One step of following a window the app minimized itself: the next state, and whether to tell
/// the toolkit now that the window is not minimized.
///
/// On macOS `eframe` 0.38.1 holds a window to be minimized from the moment the app sends
/// `ViewportCommand::Minimized(true)`, and reads the window's own state at run time on other
/// systems only (KC-359). While it holds that, it runs no egui pass and paints nothing: after
/// Command-M and a click on the Dock icon the window would show its last frame for good and
/// answer no key and no click. Only `App::logic` still runs, so this is called from there.
///
/// `held` is the toolkit's flag and `key` whether the window has the keyboard focus, which the
/// toolkit does read from the window each time. The app takes it that a minimized window never
/// has the focus, so a window that has it again after losing it is back on screen: the flag is
/// withdrawn at once. A
/// window that never loses it within [`MINIMIZE_GRACE`] did not minimize, and the flag is
/// withdrawn then. Withdrawing it tells the window to restore, which does nothing to a window
/// that is not minimized.
const fn follow_minimized(
    state: Minimized,
    held: bool,
    key: bool,
    now: MonotonicTime,
) -> (Minimized, bool) {
    if !held {
        return (Minimized::No, false);
    }
    if !key {
        return (Minimized::Away, false);
    }
    match state {
        Minimized::Away => (Minimized::No, true),
        Minimized::No => (Minimized::Leaving { since: now }, false),
        Minimized::Leaving { since } => {
            if now.saturating_duration_since(since).as_nanos() >= MINIMIZE_GRACE.as_nanos() {
                (Minimized::No, true)
            } else {
                (Minimized::Leaving { since }, false)
            }
        }
    }
}

/// The desktop host: hands each frame to the app, with the system's reduced-motion setting.
struct Desktop {
    app: App,
    self_test: Option<SelfTest>,
    clock: Arc<SystemClock>,
    motion: FollowedMotion<ReadMotion>,
    minimized: Minimized,
    closing: Closing,
}

/// How long closing the window waits for the engine's last writes: far longer than they take,
/// and shorter than the time a system gives a program that is asked to end.
const FINISH_WAIT: Duration = Duration::from_secs(2);

/// What the app does as its window closes: the engine writes the names and counts still waiting
/// ([`Engine::finish`], PRD-051, UX-026).
struct Closing {
    /// The work, until it was done.
    work: Option<BoxFuture<'static, ()>>,
    /// Runs it, beside the interface thread.
    spawner: Arc<dyn Spawner>,
    logger: Logger,
}

impl Closing {
    /// Does the work, once, and waits for it at most `wait`. It runs as a task and this thread
    /// only waits for word of its end, so that nothing in it, not even a write that blocks,
    /// holds the window open for longer.
    fn run(&mut self, wait: Duration) {
        let Some(work) = self.work.take() else {
            return;
        };
        let (done, ended) = std::sync::mpsc::channel();
        let started = self.spawner.spawn(Box::pin(async move {
            work.await;
            let _ = done.send(());
        }));
        if started.is_err() || ended.recv_timeout(wait).is_err() {
            self.logger.log(Record::new(
                Level::Warn,
                text!("the last names and counts may not have been saved"),
            ));
        }
    }
}

impl Desktop {
    /// [`follow_minimized`] for the app's window, on macOS; elsewhere the toolkit reads the
    /// window's state itself, and a minimized window may still count as focused there.
    fn follow_minimized(&mut self, ctx: &egui::Context) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let (held, key) = ctx.input(|input| {
            let window = input.viewport();
            (window.minimized == Some(true), window.focused == Some(true))
        });
        let now = self.clock.monotonic();
        let (next, withdraw) = follow_minimized(self.minimized, held, key, now);
        self.minimized = next;
        if withdraw {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.request_repaint();
        } else if let Minimized::Leaving { since } = next {
            // Nothing else wakes a window that did not leave: look again when the grace ends.
            let waited = now.saturating_duration_since(since);
            ctx.request_repaint_after(MINIMIZE_GRACE.saturating_sub(waited));
        }
    }
}

/// Reads the system's reduced-motion setting: `platform-native`'s reader in the app.
type ReadMotion = Box<dyn FnMut() -> Option<bool> + Send>;

impl eframe::App for Desktop {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.follow_minimized(ctx);
        if let Some(test) = &mut self.self_test {
            test.logic(ctx, frame);
        }
    }

    fn on_exit(&mut self) {
        self.closing.run(FINISH_WAIT);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The pointer kind is not reported on desktop; see the crate documentation.
        let motion = self.motion.at(self.clock.monotonic());
        self.app.frame(
            ui,
            System {
                motion,
                ..System::default()
            },
        );
        if let Some(test) = &mut self.self_test {
            test.paint(ui.ctx());
        }
    }
}

#[cfg(test)]
#[path = "../build/resources.rs"]
mod resources;

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: offsets into a resource file of a few hundred kilobytes"
)]
mod tests {
    use super::resources::{Product, read16, read32, resources};
    use super::{
        Closing, FINISH_WAIT, FIRST_READING_WAIT, FirstReading, FollowedMotion, MINIMIZE_GRACE,
        MOTION_READ_INTERVAL, Minimized, Mode, Usage, Verdict, WINDOW_ICON, WINDOW_ICON_SIZE, exit,
        follow_minimized, read_first_off_thread, self_test_code, store_ports, task_runtime,
    };
    use firecraft_model::MonotonicTime;
    use firecraft_ports::Clock as _;
    use firecraft_testkit::covers;
    use firecraft_ui::appearance::Motion;
    use std::cell::Cell;
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    fn mode(args: &[&str]) -> Result<Mode, Usage> {
        Mode::from_args(args.iter().map(OsString::from))
    }

    /// The self-test, which runs against release builds, gets no store and so opens none and
    /// builds no key protector; the window gets the store's ports, and making them opens
    /// nothing (LOC-017).
    #[test]
    fn the_self_test_has_no_store_and_the_window_opens_none_until_the_engine_does() {
        covers!("LOC-017");
        let logger = firecraft_ports::Logger::new(
            Arc::new(firecraft_ports::RingBufferSink::default()),
            Arc::new(firecraft_platform_native::SystemClock::new()),
        );
        assert!(store_ports(Mode::SelfTest, &logger).is_none());
        assert!(store_ports(Mode::Window, &logger).is_some());
    }

    /// Closing does the engine's last writes once and waits for them, and stops waiting for work
    /// that does not end, whether it only waits or blocks its thread.
    #[test]
    fn closing_waits_for_the_last_writes_and_never_for_longer_than_its_bound() {
        covers!("PRD-051");
        let runtime = task_runtime().unwrap();
        let sink = Arc::new(firecraft_ports::RingBufferSink::default());
        let closing = |work: firecraft_ports::BoxFuture<'static, ()>| Closing {
            work: Some(work),
            spawner: Arc::new(firecraft_platform_native::TokioSpawner::new(
                runtime.handle().clone(),
            )),
            logger: firecraft_ports::Logger::new(
                sink.clone(),
                Arc::new(firecraft_platform_native::SystemClock::new()),
            ),
        };
        let written = Arc::new(AtomicBool::new(false));
        let writes = Arc::clone(&written);
        let mut done = closing(Box::pin(async move {
            firecraft_platform_native::SystemClock::new()
                .sleep(Duration::from_millis(20))
                .await;
            assert!(!writes.swap(true, Ordering::SeqCst), "done twice");
        }));
        done.run(Duration::from_secs(60));
        assert!(written.load(Ordering::SeqCst), "closed before the end");
        done.run(Duration::from_secs(60));
        assert!(sink.entries().is_empty());

        let bound = Duration::from_millis(50);
        let (release, blocked) = mpsc::channel::<()>();
        let stuck: [firecraft_ports::BoxFuture<'static, ()>; 2] = [
            Box::pin(std::future::pending()),
            Box::pin(async move {
                let _ = blocked.recv();
            }),
        ];
        for (index, work) in stuck.into_iter().enumerate() {
            let began = std::time::Instant::now();
            closing(work).run(bound);
            assert!(began.elapsed() >= bound);
            assert!(began.elapsed() < Duration::from_secs(30), "it hung");
            assert_eq!(sink.entries().len(), index + 1, "it says nothing");
        }
        drop(release);
        assert!(FINISH_WAIT <= Duration::from_secs(2));
        runtime.shutdown_background();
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

    #[test]
    fn the_command_line_names_a_mode_or_says_what_is_wrong() {
        covers!("ARC-080");
        assert_eq!(mode(&[]), Ok(Mode::Window));
        assert_eq!(mode(&["--self-test"]), Ok(Mode::SelfTest));
        assert_eq!(mode(&["--selftest"]), Err(Usage::UnknownArgument));
        assert_eq!(mode(&["--self-test", "x"]), Err(Usage::TooManyArguments));
        assert_eq!(
            Usage::UnknownArgument.record().to_string(),
            "ERROR the command line is not valid reason=unknown_argument usage=firecraft \
             [--self-test]"
        );
        assert_eq!(
            Usage::TooManyArguments.record().to_string(),
            "ERROR the command line is not valid reason=more_than_one_argument \
             usage=firecraft [--self-test]"
        );
    }

    fn at(millis: u64) -> MonotonicTime {
        MonotonicTime::from_nanos(0).saturating_add(Duration::from_millis(millis))
    }

    /// A first reading that has arrived, of `reading`, with `read` as the reader for later ones.
    fn arrived<R>(reading: Option<bool>, read: R) -> FirstReading<R> {
        let (send, receive) = mpsc::channel();
        send.send((reading, read)).unwrap();
        receive
    }

    #[test]
    fn the_reduced_motion_setting_is_read_at_start_and_again_after_two_seconds_of_frames() {
        covers!("UX-125", "ARC-043");
        let system = Cell::new(Some(true));
        let reads = Cell::new(0_u32);
        let read = || {
            reads.set(reads.get() + 1);
            system.get()
        };
        let mut motion = FollowedMotion::new(arrived(Some(true), read), at(0));
        assert_eq!(motion.at(at(0)), Some(Motion::Reduced));
        assert_eq!(reads.get(), 0, "the first reading came from elsewhere");

        // A change is not read before two seconds have passed, however many frames are drawn.
        system.set(Some(false));
        for millis in [16, 500, 1_999] {
            assert_eq!(motion.at(at(millis)), Some(Motion::Reduced), "{millis}");
        }
        assert_eq!(reads.get(), 0);
        let interval = u64::try_from(MOTION_READ_INTERVAL.as_millis()).unwrap();
        assert_eq!(interval, 2_000);
        assert_eq!(motion.at(at(2_000)), Some(Motion::Full), "read again");
        assert_eq!(reads.get(), 1);
        // The next reading waits two seconds from this one.
        system.set(Some(true));
        assert_eq!(motion.at(at(3_999)), Some(Motion::Full));
        assert_eq!(motion.at(at(4_000)), Some(Motion::Reduced));
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn until_the_first_reading_arrives_motion_is_reduced_and_nothing_is_read_on_the_frame() {
        covers!("UX-125", "ARC-040");
        let reads = Cell::new(0_u32);
        let (send, receive) = mpsc::channel();
        let mut motion = FollowedMotion::new(receive, at(0));
        // Not read yet: reduced, not unknown, so that Settings shows no notice, for up to five
        // seconds, and no frame reads the setting itself.
        for millis in [0, 16, 2_000, 4_999] {
            assert_eq!(motion.at(at(millis)), Some(Motion::Reduced), "{millis}");
        }
        // It arrives: full motion from the next frame, read again two seconds after it arrived.
        let read = || {
            reads.set(reads.get() + 1);
            Some(true)
        };
        send.send((Some(false), read)).unwrap();
        assert_eq!(motion.at(at(5_016)), Some(Motion::Full));
        assert_eq!(reads.get(), 0);
        assert_eq!(motion.at(at(7_015)), Some(Motion::Full));
        assert_eq!(motion.at(at(7_016)), Some(Motion::Reduced));
        assert_eq!(reads.get(), 1);

        // Made on a thread of its own: the frame does not wait for it.
        let (release, wait) = mpsc::channel::<()>();
        let woken = Arc::new(AtomicBool::new(false));
        let woke = Arc::clone(&woken);
        let first = read_first_off_thread(
            move || {
                wait.recv().unwrap();
                Some(false)
            },
            move || woke.store(true, Ordering::SeqCst),
        );
        let mut motion = FollowedMotion::new(first, at(0));
        assert_eq!(motion.at(at(16)), Some(Motion::Reduced), "the frame waited");
        assert!(!woken.load(Ordering::SeqCst));
        release.send(()).unwrap();
        // A wake that never comes fails here, rather than holding the test until the runner
        // ends it.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !woken.load(Ordering::SeqCst) {
            assert!(
                std::time::Instant::now() < deadline,
                "the reading thread never woke the frames"
            );
            std::thread::yield_now();
        }
        assert_eq!(motion.at(at(32)), Some(Motion::Full), "the reading arrived");
    }

    #[test]
    fn a_first_reading_that_does_not_arrive_in_five_seconds_reads_as_failed_until_it_comes() {
        covers!("UX-125");
        let interval = u64::try_from(FIRST_READING_WAIT.as_millis()).unwrap();
        assert_eq!(interval, 5_000);
        let system = Cell::new(Some(true));
        let (send, receive) = mpsc::channel();
        let mut motion = FollowedMotion::new(receive, at(1_000));
        assert_eq!(motion.at(at(5_999)), Some(Motion::Reduced));
        // A call into the system that hangs: after five seconds Settings says the setting could
        // not be read, as after a failed reading, rather than keeping motion reduced in silence.
        assert_eq!(motion.at(at(6_000)), None);
        assert_eq!(motion.at(at(60_000)), None);
        // It comes after all: it is taken, and read again two seconds later.
        send.send((Some(false), || system.get())).unwrap();
        assert_eq!(motion.at(at(61_000)), Some(Motion::Full));
        assert_eq!(motion.at(at(63_000)), Some(Motion::Reduced));
        // A late answer that is a failure leaves the setting unknown.
        let (send, receive) = mpsc::channel();
        let mut motion = FollowedMotion::new(receive, at(0));
        assert_eq!(motion.at(at(5_000)), None);
        send.send((None, || None)).unwrap();
        assert_eq!(motion.at(at(6_000)), None);
    }

    /// The whole of Command-M on a Mac, as the toolkit reports it: the flag is set at once, the
    /// window loses the keyboard focus on its way to the Dock, and has it again when the user
    /// brings it back, with the flag still set.
    #[test]
    fn a_window_the_app_minimized_is_taken_as_back_once_it_has_the_focus_again() {
        covers!("UX-007");
        let state = Cell::new(Minimized::No);
        let step = |held, key, millis| {
            let (next, withdraw) = follow_minimized(state.get(), held, key, at(millis));
            state.set(next);
            withdraw
        };
        // Not minimized: nothing to do, focused or not.
        assert!(!step(false, true, 0));
        assert!(!step(false, false, 16));
        // Command-M: still focused while it shrinks into the Dock, then gone.
        assert!(!step(true, true, 1_000));
        assert!(!step(true, true, 1_300));
        assert!(!step(true, false, 1_500));
        // In the Dock for as long as the user likes: the flag stays.
        assert!(!step(true, false, 600_000));
        // Back, with the keyboard focus: the flag is withdrawn at once, and only once.
        assert!(step(true, true, 600_016));
        assert_eq!(state.get(), Minimized::No);
        assert!(!step(false, true, 600_032));
        // The focus was lost before the first look after the key: the same.
        assert!(!step(true, false, 700_000));
        assert!(step(true, true, 700_500));
    }

    #[test]
    fn a_window_that_did_not_minimize_is_taken_as_shown_after_two_seconds() {
        covers!("UX-007");
        let grace = u64::try_from(MINIMIZE_GRACE.as_millis()).unwrap();
        assert_eq!(grace, 2_000);
        let state = Cell::new(Minimized::No);
        let step = |held, key, millis| {
            let (next, withdraw) = follow_minimized(state.get(), held, key, at(millis));
            state.set(next);
            withdraw
        };
        // Told to minimize, and it keeps the focus: it never left.
        assert!(!step(true, true, 5_000));
        assert_eq!(state.get(), Minimized::Leaving { since: at(5_000) });
        assert!(!step(true, true, 6_999));
        assert_eq!(state.get(), Minimized::Leaving { since: at(5_000) });
        assert!(step(true, true, 7_000));
        assert_eq!(state.get(), Minimized::No);
        // The toolkit took the word: nothing more.
        assert!(!step(false, true, 7_016));
        // A flag that goes away by itself while the window leaves is not withdrawn later.
        assert!(!step(true, true, 8_000));
        assert!(!step(false, true, 8_100));
        assert!(!step(true, true, 20_000));
        assert_eq!(state.get(), Minimized::Leaving { since: at(20_000) });
    }

    #[test]
    fn a_setting_never_read_is_unknown_and_a_later_failure_keeps_the_last_good_reading() {
        covers!("UX-125");
        // Never read: the first reading failed, and the later ones fail too.
        let mut motion = FollowedMotion::new(arrived(None, || None), at(0));
        assert_eq!(motion.at(at(0)), None);
        assert_eq!(motion.at(at(2_000)), None);
        // The thread that was to read it never sent anything: the same.
        let (send, receive) = mpsc::channel::<(Option<bool>, fn() -> Option<bool>)>();
        drop(send);
        let mut motion = FollowedMotion::new(receive, at(0));
        assert_eq!(motion.at(at(0)), None);
        assert_eq!(motion.at(at(2_000)), None);
        // A first reading that failed, then one that succeeded: that one is used.
        let system = Cell::new(Some(true));
        let mut motion = FollowedMotion::new(arrived(None, || system.get()), at(0));
        assert_eq!(motion.at(at(0)), None);
        assert_eq!(motion.at(at(2_000)), Some(Motion::Reduced));
        // A reading that fails after one succeeded keeps it: a user who asked for reduced
        // motion is not switched to full motion by a failed call.
        system.set(None);
        assert_eq!(motion.at(at(4_000)), Some(Motion::Reduced));
        assert_eq!(motion.at(at(60_000)), Some(Motion::Reduced));
        system.set(Some(false));
        assert_eq!(motion.at(at(62_000)), Some(Motion::Full));
    }

    #[test]
    fn every_way_the_self_test_ends_has_its_own_exit_code() {
        covers!("PRD-002", "QA-054");
        let codes = [
            self_test_code(Some(Verdict::Passed)),
            self_test_code(Some(Verdict::NoRenderer)),
            self_test_code(Some(Verdict::NotReadBack)),
            self_test_code(Some(Verdict::NoMarker)),
            self_test_code(Some(Verdict::NoAppFrame)),
            self_test_code(Some(Verdict::TimedOut)),
            self_test_code(None),
        ];
        assert_eq!(codes, [0, 10, 11, 12, 13, 14, 15]);
        // A failed check beyond the renderer (QA-054) has a code of its own too.
        assert_eq!(exit::SYSTEM_CHECK, 16);
        assert!(!codes.contains(&exit::SYSTEM_CHECK));
        // None is a code with another meaning in the table.
        for other in [exit::FAILED, exit::USAGE, exit::UNAVAILABLE, 101] {
            assert!(!codes.contains(&other), "{other}");
        }
    }

    #[test]
    fn the_window_icon_is_a_square_of_rgba_pixels() {
        covers!("PRD-043");
        let side = WINDOW_ICON_SIZE as usize;
        assert_eq!(WINDOW_ICON.len(), side * side * 4);
        // The brand's icon is an opaque square: the platform applies any corner mask of its own.
        assert!(
            WINDOW_ICON
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 255)
        );
    }

    /// One resource read back: type, name, language and data.
    type Resource = (u16, u16, u16, Vec<u8>);

    fn read_resources(bytes: &[u8]) -> Vec<Resource> {
        let mut found = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let size = read32(bytes, at).unwrap() as usize;
            let header = read32(bytes, at + 4).unwrap() as usize;
            assert_eq!(header, 32);
            assert_eq!(read16(bytes, at + 8).unwrap(), 0xFFFF);
            assert_eq!(read16(bytes, at + 12).unwrap(), 0xFFFF);
            let kind = read16(bytes, at + 10).unwrap();
            let name = read16(bytes, at + 14).unwrap();
            let language = read16(bytes, at + 22).unwrap();
            found.push((
                kind,
                name,
                language,
                bytes[at + 32..at + 32 + size].to_vec(),
            ));
            at += 32 + size.next_multiple_of(4);
        }
        assert_eq!(at, bytes.len());
        found
    }

    /// The blocks of version information under `at`, depth first: key, type and value.
    fn read_blocks(bytes: &[u8], at: usize, out: &mut Vec<(String, u16, Vec<u8>)>) -> usize {
        let length = read16(bytes, at).unwrap() as usize;
        let value_length = read16(bytes, at + 2).unwrap() as usize;
        let kind = read16(bytes, at + 4).unwrap();
        let mut key = Vec::new();
        let mut cursor = at + 6;
        loop {
            let unit = read16(bytes, cursor).unwrap();
            cursor += 2;
            if unit == 0 {
                break;
            }
            key.push(unit);
        }
        let start = cursor.next_multiple_of(4);
        let value_bytes = if kind == 1 {
            value_length * 2
        } else {
            value_length
        };
        out.push((
            String::from_utf16(&key).unwrap(),
            kind,
            bytes[start..start + value_bytes].to_vec(),
        ));
        let mut child = (start + value_bytes).next_multiple_of(4);
        while child < at + length {
            child = read_blocks(bytes, child, out).next_multiple_of(4);
        }
        at + length
    }

    #[test]
    fn the_windows_resources_hold_the_icon_and_the_version_and_read_back() {
        covers!("PRD-043", "REL-010");
        let ico = include_bytes!("../assets/icon/firecraft.ico");
        let product = Product {
            name: "Example",
            file_name: "example.exe",
            copyright: "Example copyright",
        };
        let res = resources(ico, "1.2.3", &product).unwrap();
        let found = read_resources(&res);
        // The empty first entry, one entry per image, the group, the version.
        let count = read16(ico, 4).unwrap() as usize;
        assert_eq!(found.len(), count + 3);
        assert_eq!(found[0], (0, 0, 0, Vec::new()));
        let group = &found[count + 1];
        assert_eq!((group.0, group.1, group.2), (14, 1, 0x0409));
        assert_eq!(group.3[..6], ico[..6]);
        for index in 0..count {
            let entry = 6 + index * 16;
            let length = read32(ico, entry + 8).unwrap() as usize;
            let offset = read32(ico, entry + 12).unwrap() as usize;
            let (kind, name, language, data) = &found[index + 1];
            assert_eq!((*kind, *name, *language), (3, index as u16 + 1, 0x0409));
            assert_eq!(data.as_slice(), &ico[offset..offset + length]);
            let in_group = 6 + index * 14;
            assert_eq!(group.3[in_group..in_group + 12], ico[entry..entry + 12]);
            assert_eq!(read16(&group.3, in_group + 12).unwrap(), index as u16 + 1);
        }

        let version = &found[count + 2];
        assert_eq!((version.0, version.1, version.2), (16, 1, 0x0409));
        let mut blocks = Vec::new();
        assert_eq!(read_blocks(&version.3, 0, &mut blocks), version.3.len());
        let (key, kind, fixed) = &blocks[0];
        assert_eq!(
            (key.as_str(), *kind, fixed.len()),
            ("VS_VERSION_INFO", 0, 52)
        );
        let word = |at: usize| read32(fixed, at).unwrap();
        assert_eq!(word(0), 0xFEEF_04BD);
        assert_eq!((word(8), word(12)), (0x0001_0002, 0x0003_0000));
        assert_eq!((word(16), word(20)), (0x0001_0002, 0x0003_0000));
        assert_eq!(word(36), 1, "an application");
        let text = |value: &[u8]| {
            let units: Vec<u16> = value
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            String::from_utf16(units.strip_suffix(&[0]).unwrap()).unwrap()
        };
        let strings: Vec<(String, String)> = blocks
            .iter()
            .filter(|(key, kind, value)| *kind == 1 && !value.is_empty() && key != "Translation")
            .map(|(key, _, value)| (key.clone(), text(value)))
            .collect();
        let expected = [
            ("FileDescription", "Example"),
            ("FileVersion", "1.2.3"),
            ("InternalName", "Example"),
            ("LegalCopyright", "Example copyright"),
            ("OriginalFilename", "example.exe"),
            ("ProductName", "Example"),
            ("ProductVersion", "1.2.3"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert_eq!(strings, expected);
        let keys: Vec<&str> = blocks.iter().map(|(key, _, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "VS_VERSION_INFO",
                "StringFileInfo",
                "040904B0",
                "FileDescription",
                "FileVersion",
                "InternalName",
                "LegalCopyright",
                "OriginalFilename",
                "ProductName",
                "ProductVersion",
                "VarFileInfo",
                "Translation",
            ]
        );
        let translation = blocks
            .iter()
            .find(|(key, _, _)| key == "Translation")
            .unwrap();
        assert_eq!(translation.2, [0x09, 0x04, 0xB0, 0x04]);

        assert!(resources(b"not an icon", "1.2.3", &product).is_err());
        assert!(resources(ico, "1.2", &product).is_err());
        assert!(resources(ico, "1.2.x", &product).is_err());
    }
}
