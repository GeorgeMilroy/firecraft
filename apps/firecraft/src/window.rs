//! The native window: the interface over the engine, and the end.
//!
//! ## How the window ends
//!
//! The close button, and on a Mac Command-W without a tab and Quit of the application menu, ask
//! about unsaved documents first (UX-365); the program ends with its window. Then, before
//! anything else goes, the engine writes the names and counts still waiting ([`Closing`]) and the
//! log is closed, and the process ends with its code. All of that is done inside the toolkit's
//! notice that the app quits, because on a Mac, and on Windows when the session ends, the toolkit
//! ends the process right after it, with code 0, and nothing after the event loop runs. The notice
//! is asked for before anything that can fail ([`supervise`]), so that a window that never opened
//! says why and has its code too.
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
    FirstStart, NativeFilePicker, NativeOpener, PLATFORM, SystemMotion, SystemTimeFormat,
    capabilities,
};
use firecraft_ports::Clock;
use firecraft_ui_core::app::data::filter_label;
use firecraft_ui_core::app::front::Host;
use firecraft_ui_core::app::window::{
    FIRST, Frame, Kept, SMALLEST, Screen, around, is_seen, kept, name, place,
};
use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, Pixels, PlatformDisplay, QuitMode,
    Size, TitlebarOptions, Window, WindowBounds, WindowOptions, point, px, size,
};

use crate::platform::{self, NO_WINDOW};
use crate::view::{Desktop, system};
use crate::{menu, reading};

/// Where the place of the window is kept from one start to the next (UX-368). It is read before
/// there is a window, and so before the store is open.
trait Memory {
    fn last(&self) -> Option<Kept>;
    fn keep(&self, kept: &Kept);
}

/// Keeps nothing: spec 004 names no place yet for what is read before the store is open.
struct Forgets;

impl Memory for Forgets {
    fn last(&self) -> Option<Kept> {
        None
    }

    fn keep(&self, _: &Kept) {}
}

/// The place of the window as it was last, for the memory that it is kept in.
struct Place {
    memory: Box<dyn Memory>,
    now: Rc<RefCell<Option<Kept>>>,
}

/// What the app does as it quits.
#[derive(Default)]
struct Last {
    place: Option<Place>,
    /// What is to be written, once there is an engine that has something to write.
    writes: Option<Closing>,
    /// Where later starts of the app ask for this one's window.
    first: Option<Arc<FirstStart>>,
}

type AtTheEnd = Rc<RefCell<Last>>;

const NO_APP: Failure = Failure {
    cause: text!("app_creation"),
    unavailable: false,
};

/// Shows the window until it is closed.
pub fn show(parts: Parts) -> Result<(), Failure> {
    let app = platform::application()?.with_quit_mode(QuitMode::LastWindowClosed);
    let ending = parts.ending.clone();
    let end = move |result| {
        let code = ending.code(result);
        ending.close_log();
        std::process::exit(i32::from(code));
    };
    app.run(move |cx| supervise(cx, end, async move |last, cx| open(parts, &last, cx).await));
    // Reached only if the event loop ends without the notice.
    Ok(())
}

/// Runs `work`, which opens the window, and calls `end` inside the notice that the app quits, with
/// how `work` failed if it did, after the last writes that `work` left. The notice is asked for
/// before `work` starts, so that no failure of it can come too early to be told.
///
/// First of all, no later start of the app is answered any more: it waits for this one's end and
/// takes its place (ARC-045).
///
/// The writes and `end` run without leaving the notice: work that goes on beside it gets a fifth
/// of a second from the toolkit.
fn supervise(
    cx: &App,
    end: impl Fn(Result<(), Failure>) + 'static,
    work: impl AsyncFnOnce(AtTheEnd, &mut AsyncApp) -> Result<(), Failure> + 'static,
) {
    let last = AtTheEnd::default();
    let at_the_end = Rc::clone(&last);
    let failed: Rc<Cell<Option<Failure>>> = Rc::default();
    let failure = Rc::clone(&failed);
    cx.on_app_quit(move |_| {
        let Last {
            place,
            writes,
            first,
        } = at_the_end.take();
        if let Some(first) = &first {
            first.leave();
        }
        if let Some(Place { memory, now }) = &place
            && let Some(kept) = now.borrow().as_ref()
        {
            memory.keep(kept);
        }
        if let Some(mut closing) = writes {
            closing.run(FINISH_WAIT);
        }
        end(failure.take().map_or(Ok(()), Err));
        drop(first);
        std::future::ready(())
    })
    .detach();
    cx.spawn(async move |cx| {
        if let Err(failure) = work(last, cx).await {
            failed.set(Some(failure));
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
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

/// The window's own properties (UX-007, UX-042, UX-367). The toolkit takes the smallest size once,
/// when the window is made, and has no call to change it while the window is open (`gpui` 0.3.0).
/// So it holds for an interface scale of 100% and does not grow with the scale, which UX-042 asks
/// of the host: to be settled before this program replaces the one that ships.
///
/// It opens where it was `last`, on a screen that is there now.
fn options(mode: Mode, last: Option<&Kept>, cx: &App) -> WindowOptions {
    let displays = cx.displays();
    let screens: Vec<Screen> = displays.iter().map(|it| screen(it.as_ref())).collect();
    let main = cx.primary_display().map(|main| main.id());
    let main = displays.iter().position(|it| Some(it.id()) == main);
    let placed = place(last, &screens, main.unwrap_or_default());
    let bounds = placed.map_or_else(
        || WindowBounds::Windowed(Bounds::centered(None, points(FIRST), cx)),
        |placed| {
            let [x, y] = placed.frame.at;
            let bounds = Bounds::new(point(px(x), px(y)), points(placed.frame.size));
            if placed.maximized {
                WindowBounds::Maximized(bounds)
            } else {
                WindowBounds::Windowed(bounds)
            }
        },
    );
    let display = placed.and_then(|placed| displays.get(placed.screen));
    WindowOptions {
        window_bounds: Some(bounds),
        display_id: display.map(|display| display.id()),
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

/// `display` as the interface judges it.
fn screen(display: &dyn PlatformDisplay) -> Screen {
    Screen::new(
        display.uuid().ok().map(|name| name.to_string()),
        frame(display.visible_bounds()),
        around(cfg!(windows)),
    )
}

fn frame(bounds: Bounds<Pixels>) -> Frame {
    let (at, size) = (bounds.origin, bounds.size);
    Frame {
        at: [f32::from(at.x), f32::from(at.y)],
        size: [f32::from(size.width), f32::from(size.height)],
    }
}

/// What the system says of the window's place.
struct Said {
    /// Its place when it is neither maximized nor minimized, and whether it is maximized.
    bounds: WindowBounds,
    /// Where it is now.
    seen: Frame,
    /// The screens that are there, whole.
    screens: Vec<Frame>,
    /// The one it is on.
    screen: Option<Screen>,
}

impl Said {
    fn of(window: &Window, cx: &App) -> Self {
        let screens = cx.displays();
        Self {
            bounds: window.window_bounds(),
            seen: frame(window.bounds()),
            screens: screens.iter().map(|it| frame(it.bounds())).collect(),
            screen: window.display(cx).map(|it| screen(it.as_ref())),
        }
    }

    /// Has `now` say what is to be kept of it. One that fills a whole screen opens again as the
    /// window that it was before. While the window is minimized `now` stays as it is: it comes
    /// back as it was, and Windows does not say then that it was maximized.
    fn note(&self, now: &RefCell<Option<Kept>>) {
        let Some(screen) = &self.screen else {
            return;
        };
        if is_seen(self.seen, &self.screens) {
            let maximized = matches!(self.bounds, WindowBounds::Maximized(_));
            now.replace(Some(kept(
                frame(self.bounds.get_bounds()),
                maximized,
                screen,
            )));
        }
    }
}

/// Has `now` say the place of `window`, wherever it goes and whatever its size becomes.
fn follow<T: 'static>(now: Rc<RefCell<Option<Kept>>>, window: &mut Window, cx: &mut Context<T>) {
    Said::of(window, cx).note(&now);
    cx.observe_window_bounds(window, move |_, window, cx| Said::of(window, cx).note(&now))
        .detach();
}

/// Opens the window over the engine, and in the self-test runs that.
async fn open(mut parts: Parts, last: &AtTheEnd, cx: &mut AsyncApp) -> Result<(), Failure> {
    platform::graphics(cx).await?;
    let wake = Wake::new();
    let (engine, closing) = parts.engine(wake.notify()).map_err(|_| NO_APP)?;
    last.borrow_mut().writes = Some(closing);
    let mode = parts.mode;
    // Rung while a later start of the app waits for this window (ARC-045).
    let again = Wake::new();
    let bell = again.notify();
    let first = parts.when_started_again(Arc::new(move || bell.notify()));
    last.borrow_mut().first.clone_from(&first);
    let memory = Forgets;
    let before = memory.last();
    let now: Rc<RefCell<Option<Kept>>> = Rc::default();
    last.borrow_mut().place = Some(Place {
        memory: Box::new(memory),
        now: Rc::clone(&now),
    });
    let decision = parts.decision.take();
    let marked = decision.as_ref().map(|_| Rc::new(Cell::new(0)));
    let painted = marked.clone();

    let mut system_motion = SystemMotion::new(parts.logger.clone());
    let read: ReadMotion = Box::new(move || system_motion.reduced());
    let ring = wake.notify();
    let reduced = read_first_off_thread(read, move || ring.notify());
    let mut motion = FollowedMotion::new(reduced, parts.clock.monotonic());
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
        take_over: None,
    };
    let clock: Arc<dyn Clock> = parts.clock;
    let shown: Rc<RefCell<Option<Entity<AppView>>>> = Rc::default();
    let kept = Rc::clone(&shown);
    let opening = cx.update(|cx| {
        firecraft_gui::install(cx).map_err(|_| NO_APP)?;
        cx.set_app_identity(APP_ID, &name());
        let options = options(mode, before.as_ref(), cx);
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
            cx.new(|cx| {
                follow(now, window, cx);
                Desktop::new(app, clock, motion, told, marked)
            })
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
    let handle = AnyWindowHandle::from(window);
    if let Some(first) = first {
        cx.spawn(async move |cx| {
            loop {
                again.rung().await;
                cx.update(|cx| first.answer(|| bring_forward(handle, cx)));
            }
        })
        .detach();
    }
    if let (Some(decision), Some(painted)) = (decision, painted) {
        reading::run(window.into(), decision, painted, cx).await;
    }
    Ok(())
}

/// Shows the window where the user is. Whether there is one to show.
fn bring_forward(window: AnyWindowHandle, cx: &mut App) -> bool {
    cx.activate(true);
    let shown = window.update(cx, |_, window, _| window.activate_window());
    shown.is_ok()
}

/// What the diagnostics bundle says draws the window (ARC-082).
fn renderer(backend: &str, software: bool) -> String {
    let kind = if software { ", in software" } else { "" };
    format!("gpui, {backend}{kind}")
}

#[cfg(test)]
mod tests {
    use super::{
        Last, Memory, NO_APP, Place, Said, bring_forward, follow, options, renderer, screen,
        supervise,
    };
    use firecraft_host::closing::Closing;
    use firecraft_host::command_line::Mode;
    use firecraft_host::start::Failure;
    use firecraft_platform_native::{Start, SystemClock, TokioSpawner, begin};
    use firecraft_ports::{Clock as _, Logger, RingBufferSink};
    use firecraft_testkit::{TempDir, covers};
    use firecraft_ui_core::app::window::{Frame, Kept, Screen, around};
    use gpui::{AppContext as _, DisplayId, Empty, TestAppContext, WindowBounds, px, size};
    use std::cell::{Cell, RefCell};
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
            let end = move |result: Result<(), Failure>| {
                assert!(result.is_ok());
                seen.set(Some(written.load(Ordering::SeqCst)));
            };
            supervise(cx, end, async move |last, _| {
                last.borrow_mut().writes = Some(closing);
                Ok(())
            });
        });
        cx.run_until_parked();
        assert_eq!(after.get(), None);
        cx.quit();
        assert_eq!(
            after.get(),
            Some(true),
            "what follows came before the writes"
        );
    }

    /// A start of the app that asks while this one still writes gets no answer, and has its place
    /// once it ended.
    #[test]
    fn an_app_that_quits_answers_no_other_start_and_leaves_it_its_place() {
        covers!("ARC-045");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let folder = TempDir::new("quits").unwrap();
        let logger = || {
            let sink = Arc::new(RingBufferSink::default());
            Logger::new(sink, Arc::new(SystemClock::new()))
        };
        let start = async |folder: std::path::PathBuf, logger| begin(&folder, &logger).await;
        let path = folder.path().to_path_buf();
        let Start::First(first) = runtime.block_on(start(path.clone(), logger())).unwrap() else {
            panic!("no app runs");
        };
        let (asks, asked) = std::sync::mpsc::channel();
        let (answers, ask) = (Arc::clone(&first), path.join("window.ask"));
        let closing = Closing::new(
            Box::pin(async move {
                let next = tokio::spawn(start(path, logger()));
                let _ = asks.send(next);
                while !ask.exists() {
                    SystemClock::new().sleep(Duration::from_millis(10)).await;
                }
                // As the interface would, if it still ran.
                answers.answer(|| true);
                // Long enough for the other start to see an answer, if that was one.
                SystemClock::new().sleep(Duration::from_millis(500)).await;
            }),
            Arc::new(TokioSpawner::new(runtime.handle().clone())),
            logger(),
        );
        let cx = TestAppContext::single();
        cx.update(|cx| {
            supervise(
                cx,
                |_| {},
                async move |last, _| {
                    let mut last = last.borrow_mut();
                    last.writes = Some(closing);
                    last.first = Some(first);
                    Ok(())
                },
            );
        });
        cx.run_until_parked();
        cx.quit();
        let next = asked.recv_timeout(Duration::from_secs(5)).unwrap();
        let next = runtime.block_on(next).unwrap().unwrap();
        assert!(matches!(next, Start::First(_)), "{next:?}");
    }

    #[test]
    fn a_window_that_is_closed_is_not_said_to_be_shown() {
        covers!("ARC-045");
        let mut cx = TestAppContext::single();
        let window = cx.add_window(|_, _| gpui::Empty).into();
        assert!(cx.update(|cx| bring_forward(window, cx)));
        let _ = cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()));
        assert!(!cx.update(|cx| bring_forward(window, cx)));
    }

    /// A memory that a test reads.
    #[derive(Clone, Default)]
    struct Remembers(Rc<RefCell<Option<Kept>>>);

    impl Memory for Remembers {
        fn last(&self) -> Option<Kept> {
            self.0.borrow().clone()
        }

        fn keep(&self, kept: &Kept) {
            self.0.replace(Some(kept.clone()));
        }
    }

    #[test]
    fn the_window_opens_again_where_it_was_when_the_app_quit() {
        covers!("UX-367");
        let memory = Remembers::default();
        let cx = TestAppContext::single();
        let mut open = cx.update(|cx| options(Mode::Window, None, cx));
        // As the user moved it.
        let moved = gpui::bounds(gpui::point(px(100.0), px(80.0)), size(px(900.0), px(600.0)));
        open.window_bounds = Some(WindowBounds::Windowed(moved));
        let keeps = memory.clone();
        let work = async move |last: super::AtTheEnd, cx: &mut gpui::AsyncApp| {
            let now = Rc::default();
            let followed = Rc::clone(&now);
            last.replace(Last {
                place: Some(Place {
                    memory: Box::new(keeps),
                    now,
                }),
                ..Last::default()
            });
            let opened = cx.update(|cx| {
                cx.open_window(open, move |window, cx| {
                    cx.new(|cx| {
                        follow(followed, window, cx);
                        Empty
                    })
                })
            });
            assert!(opened.await.is_ok());
            Ok(())
        };
        cx.update(|cx| supervise(cx, |_| {}, work));
        cx.run_until_parked();
        assert_eq!(memory.last(), None, "nothing is written while it is open");
        let window = cx.windows()[0];
        cx.simulate_window_resize(window, size(px(1_000.0), px(650.0)));
        cx.run_until_parked();
        cx.quit();
        let kept = memory.last().unwrap();
        let [beside, above] = around(cfg!(windows));
        let was = Frame {
            at: [100.0 - beside, 80.0 - above],
            size: [1_000.0, 650.0],
        };
        assert_eq!((kept.frame, kept.maximized), (was, false));
        assert!(kept.screen.is_some());
        // The next start asks for the same.
        let cx = TestAppContext::single();
        let main = cx.update(|cx| screen(cx.primary_display().unwrap().as_ref()));
        let last = Kept {
            screen: main.name,
            ..kept
        };
        let again = cx.update(|cx| options(Mode::Window, Some(&last), cx));
        let there = gpui::bounds(moved.origin, size(px(1_000.0), px(650.0)));
        assert_eq!(again.window_bounds, Some(WindowBounds::Windowed(there)));
    }

    /// Windows moves a window that is minimized far off every screen and says of it that it is not
    /// maximized. Closed from the taskbar it opens again as it was before that.
    #[test]
    fn a_maximized_window_that_is_minimized_and_closed_opens_maximized_again() {
        covers!("UX-367");
        let whole = Frame {
            at: [0.0, 0.0],
            size: [1_920.0, 1_080.0],
        };
        let was = gpui::bounds(gpui::point(px(100.0), px(80.0)), size(px(900.0), px(600.0)));
        let said = |bounds, at| Said {
            bounds,
            seen: Frame {
                at,
                size: whole.size,
            },
            screens: vec![whole],
            screen: Some(Screen::new(Some(String::from("main")), whole, [0.0; 2])),
        };
        let now = RefCell::default();
        said(WindowBounds::Maximized(was), [0.0, 0.0]).note(&now);
        let before = now.borrow().clone().unwrap();
        assert!(before.maximized);
        said(WindowBounds::Windowed(was), [-32_000.0, -32_000.0]).note(&now);
        assert_eq!(now.borrow().as_ref(), Some(&before));
        // Back on a screen and no larger than it was, it is no longer maximized.
        said(WindowBounds::Windowed(was), [100.0, 80.0]).note(&now);
        let after = now.borrow().clone().unwrap();
        assert!(!after.maximized && after.frame == before.frame);
    }

    #[test]
    fn the_window_opens_on_a_screen_that_is_there() {
        covers!("UX-367");
        let cx = TestAppContext::single();
        let second = DisplayId::new(7);
        cx.simulate_display_added(second, None);
        let name = cx.update(|cx| screen(cx.find_display(second).unwrap().as_ref()).name);
        let last = Kept {
            screen: name,
            frame: Frame {
                at: [10.0, 20.0],
                size: [800.0, 500.0],
            },
            maximized: true,
        };
        let there = cx.update(|cx| options(Mode::Window, Some(&last), cx));
        assert_eq!(there.display_id, Some(second));
        let [beside, above] = around(cfg!(windows));
        let at = gpui::point(px(10.0 + beside), px(20.0 + above));
        let was = gpui::bounds(at, size(px(800.0), px(500.0)));
        assert_eq!(there.window_bounds, Some(WindowBounds::Maximized(was)));
        cx.simulate_display_removed(second);
        let main = cx.update(|cx| cx.primary_display().unwrap().id());
        let there = cx.update(|cx| options(Mode::Window, Some(&last), cx));
        assert_eq!(there.display_id, Some(main));
        let middle = gpui::bounds(
            gpui::point(px(560.0), px(290.0)),
            size(px(800.0), px(500.0)),
        );
        assert_eq!(there.window_bounds, Some(WindowBounds::Maximized(middle)));
    }

    /// The notice is asked for before the work that can fail, so that a failure which comes before
    /// there is an engine is told too: on a Mac the process ends with 0 where nobody listens. The
    /// code and the log line are `the_exit_code_says_how_the_window_ended`.
    #[test]
    fn a_failure_before_there_is_an_engine_or_a_window_is_told_as_the_app_quits() {
        covers!("PRD-002");
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&told);
        let cx = TestAppContext::single();
        cx.update(|cx| {
            let end = move |result: Result<(), Failure>| {
                seen.borrow_mut().push(result.unwrap_err().cause.as_str());
            };
            supervise(cx, end, async |_, _| Err(NO_APP));
        });
        cx.run_until_parked();
        cx.quit();
        assert_eq!(*told.borrow(), ["app_creation"]);
    }

    /// An app that is told to quit before its work has even begun still ends through `end`.
    #[test]
    fn the_end_is_told_however_early_the_app_quits() {
        covers!("PRD-002");
        let told = Rc::new(Cell::new(0_u32));
        let seen = Rc::clone(&told);
        let cx = TestAppContext::single();
        cx.update(|cx| {
            let end = move |_| seen.set(seen.get().saturating_add(1));
            supervise(cx, end, async |_, _| std::future::pending().await);
        });
        cx.quit();
        assert_eq!(told.get(), 1);
    }

    #[test]
    fn the_window_has_the_systems_title_bar_and_the_self_tests_is_never_shown() {
        covers!("UX-007", "PRD-002");
        let cx = TestAppContext::single();
        let [usual, test] =
            [Mode::Window, Mode::SelfTest].map(|mode| cx.update(|cx| options(mode, None, cx)));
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
