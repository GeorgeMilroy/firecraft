//! The native window: the interface over the engine, and the end.
//!
//! ## How the window ends
//!
//! The close button, and on a Mac Command-W without a tab and Quit of the application menu, ask
//! about unsaved documents first (UX-365); the program ends with its window. Then, before
//! anything else goes, the engine writes the names and counts still waiting ([`Closing`]) and the
//! log is closed. That is done inside the toolkit's notice that the app quits and without
//! leaving it, because on a Mac, and on Windows when the session ends, the process ends there and
//! nothing after the event loop runs.
//!
//! The toolkit gives no way to hold up what the system itself ends: on Windows the end of the
//! session (it answers the system's question with yes), and on a Mac Quit in the Dock's menu and
//! the end of the session. Unsaved documents are lost then, without a question; what the engine
//! has waiting is written all the same.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use firecraft_engine::Caller;
use firecraft_gui::app::{AppView, Wake};
use firecraft_host::closing::{Closing, FINISH_WAIT};
use firecraft_host::command_line::Mode;
use firecraft_host::motion::{FollowedMotion, ReadMotion, read_first_off_thread};
use firecraft_host::start::{APP_ID, Failure, Parts};
use firecraft_model::text;
use firecraft_platform_native::{
    NativeFilePicker, NativeOpener, PLATFORM, SystemMotion, SystemTimeFormat, capabilities,
};
use firecraft_ports::Clock;
use firecraft_ui_core::app::data::filter_label;
use firecraft_ui_core::app::front::Host;
use firecraft_ui_core::app::window::{FIRST, SMALLEST, name};
use gpui::prelude::*;
use gpui::{
    App, AsyncApp, Bounds, Entity, Pixels, QuitMode, Size, TitlebarOptions, WindowBounds,
    WindowOptions, px, size,
};

use crate::platform::{self, NO_WINDOW};
use crate::view::{Desktop, system};
use crate::{menu, reading};

/// How the window ended, for the exit code.
type Outcome = Rc<RefCell<Result<(), Failure>>>;

const NO_APP: Failure = Failure {
    cause: text!("app_creation"),
    unavailable: false,
};

/// Shows the window until it is closed.
pub fn show(parts: Parts) -> Result<(), Failure> {
    let app = platform::application()?.with_quit_mode(QuitMode::LastWindowClosed);
    let outcome: Outcome = Rc::new(RefCell::new(Ok(())));
    let ended = Rc::clone(&outcome);
    app.run(move |cx| {
        cx.spawn(async move |cx| {
            if let Err(failure) = open(parts, &outcome, cx).await {
                *outcome.borrow_mut() = Err(failure);
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    ended.take_result()
}

/// Takes the result out of the shared cell.
trait TakeResult {
    fn take_result(&self) -> Result<(), Failure>;
}

impl TakeResult for Outcome {
    fn take_result(&self) -> Result<(), Failure> {
        std::mem::replace(&mut self.borrow_mut(), Ok(()))
    }
}

/// The graphics interface the toolkit draws with on this system, as Settings names it (ARC-082).
const BACKEND: &str = if cfg!(windows) {
    "Direct3D 11"
} else {
    "Metal"
};

pub fn points([width, height]: [f32; 2]) -> Size<Pixels> {
    size(px(width), px(height))
}

/// The window's own properties (UX-007, UX-042). The toolkit takes the smallest size once, when
/// the window is made, so it does not follow the interface scale.
fn options(mode: Mode, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            points(FIRST),
            cx,
        ))),
        // The system's own title bar and window controls.
        titlebar: Some(TitlebarOptions {
            title: Some(name().into()),
            ..TitlebarOptions::default()
        }),
        focus: mode == Mode::Window,
        show: mode == Mode::Window,
        window_min_size: Some(points(SMALLEST)),
        app_id: Some(APP_ID.to_owned()),
        ..WindowOptions::default()
    }
}

/// Opens the window over the engine, and in the self-test runs that.
async fn open(mut parts: Parts, outcome: &Outcome, cx: &mut AsyncApp) -> Result<(), Failure> {
    platform::graphics(cx).await?;
    let wake = Wake::new();
    let (engine, closing) = parts.engine(wake.notify()).map_err(|_| NO_APP)?;
    let mode = parts.mode;
    let decision = parts.decision.take();
    let marked = decision.as_ref().map(|_| Rc::new(Cell::new(0)));
    let painted = marked.clone();
    let ending = parts.ending.clone();
    let ended = Rc::clone(outcome);

    let mut system_motion = SystemMotion::new(parts.logger.clone());
    let read: ReadMotion = Box::new(move || system_motion.reduced());
    let ring = wake.notify();
    let first = read_first_off_thread(read, move || ring.notify());
    let mut motion = FollowedMotion::new(first, parts.clock.monotonic());
    let told = motion.at(parts.clock.monotonic());

    let host = Host {
        platform: PLATFORM,
        capabilities: capabilities(),
        engine: engine.by(Caller::Interface),
        spawner: Arc::new(parts.spawner),
        // The picker shows its filters under the interface's words for them.
        files: Some(Arc::new(NativeFilePicker::new(Arc::new(filter_label)))),
        // Addresses open in the system browser (CON-100, SEC-032).
        opener: Some(Arc::new(NativeOpener::new())),
        // The desktop keeps its data in its own folder: no browser to ask (SEC-077).
        storage: None,
        clock: parts.clock.clone(),
        // The system's time zone and clock (ARC-072).
        time_format: Arc::new(SystemTimeFormat),
        browser: None,
        not_canonical: None,
        origin: None,
    };
    let clock: Arc<dyn Clock> = parts.clock;
    let shown: Rc<RefCell<Option<Entity<AppView>>>> = Rc::default();
    let kept = Rc::clone(&shown);
    let opening = cx.update(|cx| {
        firecraft_gui::install(cx).map_err(|_| NO_APP)?;
        cx.set_app_identity(APP_ID, &name());
        close_with(cx, closing, move || {
            let result = ended.take_result();
            if cfg!(target_os = "macos") {
                // The event loop never returns here.
                let code = ending.code(result);
                ending.close_log();
                std::process::exit(i32::from(code));
            } else if result.is_ok() {
                ending.close_log();
            } else {
                // `main` has yet to log why.
                *ended.borrow_mut() = result;
            }
        });
        let options = options(mode, cx);
        Ok(cx.open_window(options, move |window, cx| {
            let app = cx.new(|cx| {
                let mut app = AppView::new(host, wake, system(told), window, cx);
                let software = window
                    .gpu_specs()
                    .is_some_and(|specs| specs.is_software_emulated);
                app.set_renderer(renderer(BACKEND, software));
                app
            });
            *kept.borrow_mut() = Some(app.clone());
            cx.new(|_| Desktop::new(app, clock, motion, told, marked))
        }))
    })?;
    let window = opening.await.map_err(|_| NO_WINDOW)?;
    let app = shown.take();
    if let (Some(app), true) = (&app, cfg!(target_os = "macos")) {
        cx.update(|cx| menu::install(window.into(), app, cx));
    }
    if mode == Mode::Window {
        cx.update(|cx| cx.activate(true));
    }
    if let (Some(decision), Some(painted)) = (decision, painted) {
        reading::run(window.into(), decision, painted, cx).await;
    }
    Ok(())
}

/// What the diagnostics bundle says draws the window (ARC-082).
fn renderer(backend: &str, software: bool) -> String {
    let kind = if software { ", in software" } else { "" };
    format!("gpui, {backend}{kind}")
}

/// Has the last writes done when the app quits, and `then` whatever comes after them. All of it
/// runs inside the toolkit's notice, which gives work that goes on beside it a fifth of a second
/// only.
fn close_with(cx: &App, mut closing: Closing, then: impl Fn() + 'static) {
    cx.on_app_quit(move |_| {
        closing.run(FINISH_WAIT);
        then();
        std::future::ready(())
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{close_with, options, renderer};
    use firecraft_host::closing::Closing;
    use firecraft_host::command_line::Mode;
    use firecraft_platform_native::{SystemClock, TokioSpawner};
    use firecraft_ports::{Clock as _, Logger, RingBufferSink};
    use firecraft_testkit::covers;
    use gpui::{TestAppContext, WindowBounds, px, size};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    /// On a Mac, and on Windows when the session ends, the process ends right after the notice, so
    /// the writes are done when it returns, however long they take beyond the fifth of a second
    /// that the toolkit gives to work beside it.
    #[test]
    fn the_last_writes_are_done_inside_the_notice_that_the_app_quits() {
        covers!("PRD-051");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let written = Arc::new(AtomicBool::new(false));
        let writes = Arc::clone(&written);
        let closing = Closing::new(
            Box::pin(async move {
                SystemClock::new().sleep(Duration::from_millis(400)).await;
                writes.store(true, Ordering::SeqCst);
            }),
            Arc::new(TokioSpawner::new(runtime.handle().clone())),
            Logger::new(
                Arc::new(RingBufferSink::default()),
                Arc::new(SystemClock::new()),
            ),
        );
        let after = Rc::new(Cell::new(None));
        let seen = Rc::clone(&after);
        let cx = TestAppContext::single();
        cx.update(|cx| {
            close_with(cx, closing, move || {
                seen.set(Some(written.load(Ordering::SeqCst)));
            });
        });
        assert_eq!(after.get(), None);
        cx.quit();
        assert_eq!(
            after.get(),
            Some(true),
            "what follows came before the writes"
        );
    }

    #[test]
    fn the_window_has_the_systems_title_bar_and_the_self_tests_is_never_shown() {
        covers!("UX-007", "PRD-002");
        let cx = TestAppContext::single();
        let [usual, test] =
            [Mode::Window, Mode::SelfTest].map(|mode| cx.update(|cx| options(mode, cx)));
        assert!(usual.show && usual.focus);
        assert!(!test.show && !test.focus);
        for options in [usual, test] {
            let bar = options.titlebar.unwrap();
            assert_eq!(bar.title.unwrap().as_ref(), "FireCraft");
            assert!(!bar.appears_transparent, "the app would have to draw it");
            assert!(options.is_resizable && options.is_minimizable && options.is_movable);
            assert_eq!(options.window_min_size, Some(size(px(360.0), px(320.0))));
            assert!(matches!(
                options.window_bounds,
                Some(WindowBounds::Windowed(_))
            ));
        }
    }

    #[test]
    fn the_diagnostics_name_the_toolkit_and_the_graphics_interface() {
        covers!("ARC-082");
        assert_eq!(renderer("Metal", false), "gpui, Metal");
        assert_eq!(
            renderer("Direct3D 11", true),
            "gpui, Direct3D 11, in software"
        );
    }
}
