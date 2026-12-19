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
//!   (SEC-043). After the note is written, the panic continues as usual.
//! - A `tokio` runtime with two worker threads for the engine's tasks, so that no command runs on
//!   the interface thread (ARC-040), and the engine with a notify that asks the window for a
//!   repaint, so that the window repaints on engine events and never while idle (ARC-043).
//! - The window: a native title bar and native window controls (UX-007), a minimum size that
//!   keeps the narrowest layout width of UX-042, and rendering through `wgpu` (ADR-0001), which
//!   chooses Direct3D 12 or Vulkan on Windows and Metal on macOS.
//! - The theme follows the system live (UX-060): `eframe` passes the window system's theme to
//!   egui with every frame. The toolkit offers neither the system's reduced-motion setting nor the
//!   kind of pointer, so the app passes the defaults (full motion, fine pointer); the user's own
//!   settings for both arrive with the settings screen.
//!
//! ## Exit codes
//!
//! | Code | Meaning |
//! | --- | --- |
//! | 0 | The window was closed, or `--self-test` passed. |
//! | 1 | The app could not start, or `--self-test` found the renderer missing. |
//! | 2 | The command line is not valid: the log says what was wrong (an unknown argument, or more than one), never the argument itself. |
//! | 69 | No window or graphics adapter is available here (`EX_UNAVAILABLE` of BSD's `sysexits.h`): no display, or no adapter that `wgpu` can use. |
//!
//! ## `--self-test`
//!
//! Starts the app as usual with its window hidden, draws a few frames into it through the `wgpu`
//! renderer, reads one back from the graphics adapter and checks a marker painted into it (see
//! `self_test.rs` for what that proves), and exits. It is what QA-054 grows from at M1 (the
//! store, the keychain and a loopback request join it then).

// The app has no console on Windows, in debug builds as in release, so that what is tested is
// what users run; only the unit tests' own harness keeps one. The app prints nothing: its
// messages go to its log. (`not(test)` rather than `not(debug_assertions)` also keeps the unit
// tests below unrestricted for the trace, QA-030.)
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod self_test;

use std::process::ExitCode;
use std::sync::Arc;

use eframe::egui;
use firecraft_engine::{About, BuildInfo, Engine, Notify, Ports, commands};
use firecraft_model::{Level, Record, text};
use firecraft_platform_native::{
    PLATFORM, RotatingFileSink, RotationPolicy, SystemClock, TokioSpawner, capabilities,
    log_directory,
};
use firecraft_ports::{LogSink, Logger, RingBufferSink, install_crash_hook};
use firecraft_ui::app::{self as ui_app, App, Host, System};

use crate::self_test::{SelfTest, Verdict};

/// The exit codes of the table above.
mod exit {
    pub const FAILED: u8 = 1;
    pub const USAGE: u8 = 2;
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
    let (sink, file) = log_sink();
    let code = run(sink);
    // The crash hook keeps the sink alive, so it is never dropped, and its writer thread would
    // end with the process before writing what is queued. Closing it waits for that, so the last
    // records (why the command line was refused, the self-test's verdict) reach the disk.
    if let Some(file) = file {
        file.close();
    }
    ExitCode::from(code)
}

/// The app, from the log on: returns the exit code.
fn run(sink: Arc<dyn LogSink + Send + Sync>) -> u8 {
    let clock = Arc::new(SystemClock::new());
    install_crash_hook(
        Arc::clone(&sink),
        clock.clone(),
        firecraft_model::package_version!(),
        PLATFORM,
        // The note is written; the panic then ends the thread as it would have, and on the main
        // thread the process with it.
        Box::new(|_| {}),
    );
    let logger = Logger::new(sink, clock.clone());
    let mode = match Mode::from_args(std::env::args_os().skip(1)) {
        Ok(mode) => mode,
        Err(usage) => {
            logger.log(usage.record());
            return exit::USAGE;
        }
    };
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("firecraft-engine")
        .build()
    else {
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
        test.watch_deadline();
    }

    let creator_logger = logger.clone();
    let result = eframe::run_native(
        &ui_app::product_name(),
        native_options(mode),
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let notify: Arc<dyn Notify> = Arc::new(move || ctx.request_repaint());
            let registry = commands::registry(About {
                build: BuildInfo::this_build(),
                platform: PLATFORM,
                capabilities: capabilities(),
            })?;
            let ports = Ports {
                spawner: Arc::new(spawner),
                clock,
                logger: creator_logger,
            };
            let mut app = App::new(Host {
                platform: PLATFORM,
                capabilities: capabilities(),
                engine: Engine::new(registry, ports, Some(notify)),
            });
            app.start(&cc.egui_ctx);
            Ok(Box::new(Desktop { app, self_test }))
        }),
    );
    // The engine's tasks are abandoned with the window; nothing waits for them.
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
        (Ok(()), Some(verdict)) => match verdict.get() {
            Some(Verdict::Passed) => 0,
            Some(Verdict::NoRenderer | Verdict::NotReadBack | Verdict::NoMarker) | None => {
                exit::FAILED
            }
        },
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
        Err(_) => (Arc::new(RingBufferSink::default()), None),
    }
}

/// The application identifier (PRD-040), by which a Linux desktop matches a window to the app's
/// desktop entry. Windows and macOS take theirs from the package.
const APP_ID: &str = "io.github.georgemilroy.firecraft";

fn native_options(mode: Mode) -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_title(ui_app::product_name())
        .with_app_id(APP_ID)
        .with_inner_size(ui_app::DEFAULT_WINDOW_SIZE)
        .with_min_inner_size(ui_app::MIN_WINDOW_SIZE)
        // UX-007: the system's own title bar and window controls.
        .with_decorations(true)
        // No icon until the packaging stage brings FireCraft's own: an empty icon keeps the
        // toolkit's default logo out, and the system shows its generic one.
        .with_icon(Arc::new(egui::IconData::default()))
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

/// The desktop host: hands each frame to the app.
struct Desktop {
    app: App,
    self_test: Option<SelfTest>,
}

impl eframe::App for Desktop {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(test) = &mut self.self_test {
            test.logic(ctx, frame);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The toolkit reports neither reduced motion nor the pointer kind on desktop; see the
        // crate documentation.
        self.app.frame(ui, System::default());
        if let Some(test) = &mut self.self_test {
            test.paint(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, Usage};
    use firecraft_testkit::covers;
    use std::ffi::OsString;

    fn mode(args: &[&str]) -> Result<Mode, Usage> {
        Mode::from_args(args.iter().map(OsString::from))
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
}
