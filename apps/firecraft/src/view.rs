//! What the window holds: the interface, and around it what only the host can do.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_gui::app::AppView;
use firecraft_gui::keys;
use firecraft_host::frame::{MARKER, MARKER_SIDE};
use firecraft_host::motion::{FollowedMotion, ReadMotion};
use firecraft_ports::Clock;
use firecraft_ui_core::app::System;
use firecraft_ui_core::appearance::Motion;
use firecraft_ui_core::shortcuts;
use gpui::prelude::*;
use gpui::{
    App, Context, Entity, IntoElement, KeyDownEvent, Render, Rgba, Window, canvas, div, fill, px,
};

/// What the system asks for, with `motion` as last read. The toolkit does not report the kind of
/// pointer, so it is the default (fine).
pub fn system(motion: Option<Motion>) -> System {
    System {
        motion,
        ..System::default()
    }
}

/// See the module documentation.
pub struct Desktop {
    app: Entity<AppView>,
    clock: Arc<dyn Clock>,
    motion: FollowedMotion<ReadMotion>,
    /// What the interface was last told of the setting.
    told: Option<Motion>,
    /// In the self-test, how many frames were painted with the marker.
    marked: Option<Rc<Cell<u32>>>,
}

impl Desktop {
    /// Around `app`, which was made with `told` as the reduced-motion setting.
    pub const fn new(
        app: Entity<AppView>,
        clock: Arc<dyn Clock>,
        motion: FollowedMotion<ReadMotion>,
        told: Option<Motion>,
        marked: Option<Rc<Cell<u32>>>,
    ) -> Self {
        Self {
            app,
            clock,
            motion,
            told,
            marked,
        }
    }

    /// Closes the window as its own close button does: at once when nothing would be lost, or
    /// after the interface has asked (UX-365), which then closes it itself.
    pub fn close(app: &Entity<AppView>, window: &mut Window, cx: &mut App) {
        if app.update(cx, |app, cx| app.may_close(window, cx)) {
            window.remove_window();
        } else {
            // The question may be asked of a window in the Dock or behind others.
            window.activate_window();
        }
    }

    /// Reads the setting with this frame when it is due, and tells the interface after the frame
    /// when it changed. No frame is asked for to read it: an idle window stays idle (ARC-043).
    fn follow_motion(&mut self, window: &Window, cx: &mut Context<Self>) {
        let motion = self.motion.at(self.clock.monotonic());
        if motion != self.told {
            self.told = motion;
            let app = self.app.clone();
            window.defer(cx, move |_, cx| {
                app.update(cx, |app, cx| app.set_system(system(motion), cx));
            });
        }
    }
}

/// What a key means for the window of a Mac, when the interface had no use for it (UX-007):
/// Command-W closes a tab first. Elsewhere the system has the window's keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WindowKey {
    Minimize,
    Close,
}

fn window_key(event: &KeyDownEvent) -> Option<WindowKey> {
    if !keys::is_mac() || event.is_held {
        None
    } else if keys::is(shortcuts::MINIMIZE_WINDOW, event) {
        Some(WindowKey::Minimize)
    } else if keys::is(shortcuts::CLOSE_WINDOW, event) {
        Some(WindowKey::Close)
    } else {
        None
    }
}

/// The self-test's marker, over everything in the corner; each frame painted with it is counted.
fn marker(painted: Rc<Cell<u32>>) -> impl IntoElement {
    let [r, g, b] = MARKER.map(|channel| f32::from(channel) / f32::from(u8::MAX));
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            window.paint_quad(fill(bounds, Rgba { r, g, b, a: 1.0 }));
            painted.set(painted.get().saturating_add(1));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size(px(MARKER_SIDE))
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_motion(window, cx);
        div()
            .size_full()
            .on_key_down(cx.listener(|this, event, window, cx| {
                let Some(key) = window_key(event) else {
                    return;
                };
                cx.stop_propagation();
                match key {
                    WindowKey::Minimize => window.minimize_window(),
                    WindowKey::Close => Self::close(&this.app, window, cx),
                }
            }))
            .child(self.app.clone())
            .children(self.marked.clone().map(marker))
    }
}

#[cfg(test)]
pub mod tests {
    use super::{Desktop, WindowKey, system, window_key};
    use firecraft_engine::{About, BuildInfo, Caller, Engine, Ports, commands};
    use firecraft_gui::app::{AppView, Wake};
    use firecraft_gui::keys;
    use firecraft_gui::theme::Mode;
    use firecraft_host::frame::{Shot, judge, rgb};
    use firecraft_host::motion::{FollowedMotion, MOTION_READ_INTERVAL, ReadMotion};
    use firecraft_host::self_test::Verdict;
    use firecraft_model::{Error, MonotonicTime, UtcTime};
    use firecraft_platform_native::{PLATFORM, SystemClock, SystemTimeFormat, capabilities};
    use firecraft_ports::{BoxFuture, Clock, Logger, RingBufferSink, Spawner};
    use firecraft_testkit::covers;
    use firecraft_testkit::gui::Setup;
    use firecraft_ui_core::app::front::Host;
    use firecraft_ui_core::app::window::FIRST;
    use firecraft_ui_core::appearance::Motion;
    use firecraft_ui_core::tokens::color::DARK;
    use gpui::{
        App, AppContext as _, Context, Entity, KeyDownEvent, Keystroke, TestAppContext, Window,
        WindowHandle,
    };
    use std::cell::{Cell, RefCell};
    use std::panic::{self, AssertUnwindSafe};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, Once, mpsc};
    use std::time::Duration;

    /// Runs nothing: these tests are about the window, whatever the engine would answer.
    struct Idle;

    impl Spawner for Idle {
        fn spawn(&self, _: BoxFuture<'static, ()>) -> Result<(), Error> {
            Ok(())
        }
        fn yield_now(&self) -> BoxFuture<'static, ()> {
            Box::pin(std::future::ready(()))
        }
    }

    /// An interface over an engine that has no store and no network, as in the self-test.
    pub fn interface(window: &mut Window, cx: &mut Context<AppView>) -> AppView {
        let wake = Wake::new();
        let clock = Arc::new(SystemClock::new());
        let registry = commands::registry(About {
            build: BuildInfo::this_build(),
            platform: PLATFORM,
            capabilities: capabilities(),
        })
        .unwrap();
        let ports = Ports {
            spawner: Arc::new(Idle),
            clock: clock.clone(),
            logger: Logger::new(Arc::new(RingBufferSink::default()), clock.clone()),
        };
        let engine = Engine::with_network(registry, ports, None, None, Some(wake.notify()));
        let host = Host {
            platform: PLATFORM,
            capabilities: capabilities(),
            engine: engine.by(Caller::Interface),
            spawner: Arc::new(Idle),
            files: None,
            opener: None,
            storage: None,
            clock,
            time_format: Arc::new(SystemTimeFormat),
            browser: None,
            not_canonical: None,
            origin: None,
            take_over: None,
        };
        AppView::new(host, wake, system(Some(Motion::Reduced)), window, cx)
    }

    /// The toolkit's stand-in for a system, with the interface installed.
    pub fn started() -> TestAppContext {
        let cx = TestAppContext::single();
        cx.update(firecraft_gui::install).unwrap();
        cx
    }

    /// A setting that was read as `first` and reads as `now` from then on.
    fn setting(first: bool, now: &Arc<Mutex<Option<bool>>>) -> FollowedMotion<ReadMotion> {
        let (send, receive) = mpsc::channel();
        let now = Arc::clone(now);
        let read: ReadMotion = Box::new(move || *now.lock().unwrap());
        send.send((Some(first), read)).unwrap();
        FollowedMotion::new(receive, MonotonicTime::from_nanos(0))
    }

    /// A clock that stands still until it is set.
    struct Hand(Mutex<MonotonicTime>);

    impl Clock for Hand {
        fn now_utc(&self) -> UtcTime {
            SystemClock::new().now_utc()
        }
        fn monotonic(&self) -> MonotonicTime {
            *self.0.lock().unwrap()
        }
        fn sleep(&self, _: Duration) -> firecraft_ports::BoxFuture<'static, ()> {
            Box::pin(std::future::pending())
        }
    }

    fn desktop(
        app: Entity<AppView>,
        clock: Arc<dyn Clock>,
        now: &Arc<Mutex<Option<bool>>>,
        marked: Option<Rc<Cell<u32>>>,
    ) -> Desktop {
        let motion = setting(false, now);
        Desktop::new(app, clock, motion, Some(Motion::Reduced), marked)
    }

    #[test]
    fn the_interface_follows_the_systems_motion_and_no_frame_is_asked_for_to_read_it() {
        covers!("UX-125", "ARC-043", "ARC-062");
        let now = Arc::new(Mutex::new(Some(false)));
        let clock = Arc::new(Hand(Mutex::new(MonotonicTime::from_nanos(0))));
        let painted = Rc::new(Cell::new(0));
        let mut cx = started();
        let window = cx.add_window(|window, cx| {
            let app = cx.new(|cx| interface(window, cx));
            desktop(app, clock.clone(), &now, Some(painted.clone()))
        });
        cx.run_until_parked();
        // The stand-in for a system draws no frame that is only asked for, so they are counted.
        let asked = |cx: &mut TestAppContext| {
            let asked = window
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap();
            cx.run_until_parked();
            asked
        };
        let reduced = |cx: &TestAppContext| cx.read(App::reduce_motion);
        // Told reduced at the start; the first reading, taken with the first frame, was not.
        assert!(!reduced(&cx));
        // It changes: nothing until a frame is drawn two seconds later, and time that passes
        // over an idle window draws none.
        *now.lock().unwrap() = Some(true);
        let frames = painted.get();
        assert!(frames > 0);
        *clock.0.lock().unwrap() =
            MonotonicTime::from_nanos(0).saturating_add(MOTION_READ_INTERVAL);
        cx.executor().advance_clock(Duration::from_secs(60));
        cx.run_until_parked();
        assert_eq!(painted.get(), frames, "an idle window was drawn again");
        assert!(!reduced(&cx));
        cx.update(App::refresh_windows);
        cx.run_until_parked();
        assert!(painted.get() > frames);
        assert!(reduced(&cx));
        // The change was drawn, and then the window is idle again.
        let frames = painted.get();
        cx.executor().advance_clock(Duration::from_secs(60));
        cx.run_until_parked();
        assert_eq!(painted.get(), frames);
        // One can be left of when things moved; it asks for no other.
        asked(&mut cx);
        assert_eq!(asked(&mut cx), 0, "an idle window asks for frames");
    }

    #[test]
    fn closing_with_nothing_unsaved_closes_at_once() {
        covers!("UX-007");
        let mut cx = started();
        let window = cx.add_window(|window, cx| {
            let app = cx.new(|cx| interface(window, cx));
            let now = Arc::new(Mutex::new(Some(true)));
            desktop(app, Arc::new(SystemClock::new()), &now, None)
        });
        window
            .update(&mut cx, |desktop, window, cx| {
                Desktop::close(&desktop.app, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
    }

    /// The interface in a window, with nothing open in it.
    fn window_of_the_app(cx: &mut TestAppContext) -> WindowHandle<Desktop> {
        let window = cx.add_window(|window, cx| {
            let app = cx.new(|cx| interface(window, cx));
            let now = Arc::new(Mutex::new(Some(true)));
            desktop(app, Arc::new(SystemClock::new()), &now, None)
        });
        cx.run_until_parked();
        window
    }

    /// With no tab open Command-W closes the window of a Mac, also while Settings is open; no
    /// other key does, and none does elsewhere.
    #[test]
    fn command_w_closes_the_window_of_a_mac_and_no_other_key_does() {
        covers!(UI: "UX-007");
        for in_settings in [false, true] {
            for (is_mac, keys, is_closed) in [
                (true, "cmd-w", true),
                (true, "w", false),
                (true, "ctrl-w", false),
                (true, "cmd-shift-w", false),
                (true, "cmd-alt-w", false),
                (true, "cmd-ctrl-w", false),
                (false, "ctrl-w", false),
                (false, "cmd-w", false),
                (false, "ctrl-m", false),
            ] {
                let mut cx = started();
                keys::set_mac(is_mac);
                let window = window_of_the_app(&mut cx);
                if in_settings {
                    let open = if is_mac { "cmd-," } else { "ctrl-," };
                    cx.simulate_keystrokes(window.into(), open);
                    cx.run_until_parked();
                }
                cx.simulate_keystrokes(window.into(), keys);
                cx.run_until_parked();
                assert_eq!(
                    cx.windows().is_empty(),
                    is_closed,
                    "{keys}, a Mac: {is_mac}, in Settings: {in_settings}"
                );
            }
        }
        keys::set_mac(false);
    }

    /// Where `act` panics, as file and line, or `None` when it does not.
    fn place_of_the_panic(act: impl FnOnce()) -> Option<(String, u32)> {
        thread_local! {
            static PLACE: RefCell<Option<(String, u32)>> = const { RefCell::new(None) };
        }
        static HOOKED: Once = Once::new();
        HOOKED.call_once(|| {
            let before = panic::take_hook();
            panic::set_hook(Box::new(move |info| {
                let place = info.location().map(|it| (it.file().to_owned(), it.line()));
                PLACE.set(place);
                before(info);
            }));
        });
        PLACE.set(None);
        let result = panic::catch_unwind(AssertUnwindSafe(act));
        result.err().and_then(|_| PLACE.take())
    }

    /// The stand-in for a system can neither minimize nor zoom a window: it panics when it is
    /// asked to, and where it does tells the two apart. The key is pressed with nothing open,
    /// in Settings, and in a field, which types nothing for it.
    #[test]
    fn command_m_asks_the_system_to_minimize_the_window_of_a_mac() {
        covers!(UI: "UX-007");
        let asked = |ask: fn(&Window)| {
            let mut cx = started();
            let window = window_of_the_app(&mut cx);
            place_of_the_panic(|| {
                window.update(&mut cx, |_, window, _| ask(window)).unwrap();
            })
        };
        let minimizes = asked(Window::minimize_window);
        assert!(minimizes.is_some());
        assert_ne!(minimizes, asked(Window::zoom_window));
        for (opens, focused) in [
            ("", ""),
            ("cmd-,", "Main"),
            ("cmd-,", "SearchInput"),
            ("cmd-k", "SearchInput"),
        ] {
            let setup = Setup {
                mac: true,
                ..Setup::new(FIRST[0], FIRST[1])
            };
            let now = Arc::new(Mutex::new(Some(true)));
            let mut stage = setup.mount(|window, cx| {
                let app = cx.new(|cx| interface(window, cx));
                desktop(app, Arc::new(SystemClock::new()), &now, None)
            });
            if !opens.is_empty() {
                stage.press(opens);
                if (opens, focused) == ("cmd-,", "SearchInput") {
                    stage.click_on(focused, "Search settings");
                }
                let tree = stage.tree();
                assert_eq!(
                    tree.focus_owner().map(|it| &*it.role),
                    Some(focused),
                    "{opens}"
                );
            }
            let pressed = place_of_the_panic(|| stage.press("cmd-m"));
            assert_eq!(pressed, minimizes, "after {opens:?} in {focused:?}");
        }
        keys::set_mac(false);
    }

    #[test]
    fn a_frame_of_the_interface_holds_what_the_self_test_looks_for() {
        covers!("PRD-002");
        let now = Arc::new(Mutex::new(Some(true)));
        for marked in [true, false] {
            let marked = marked.then(|| Rc::new(Cell::new(0)));
            let painted = marked.clone();
            let mut stage = Setup::new(FIRST[0], FIRST[1]).mount(|window, cx| {
                let app = cx.new(|cx| interface(window, cx));
                desktop(app, Arc::new(SystemClock::new()), &now, marked)
            });
            // The stand-in for a window is always light.
            stage.change(|desktop, _, cx| {
                desktop
                    .app
                    .update(cx, |app, cx| app.set_system_mode(Mode::Dark, cx));
            });
            let picture = stage.picture();
            let shot = Shot {
                width: usize::try_from(picture.width()).unwrap(),
                pixels: picture.as_raw().as_chunks::<4>().0,
            };
            let (verdict, evidence) = judge(&shot, 1.0, rgb(DARK.canvas));
            if let Some(painted) = painted {
                assert_eq!(verdict, Verdict::Passed, "{evidence:?}");
                assert!(painted.get() > 0);
            } else {
                // The usual window has no marker.
                assert_eq!(verdict, Verdict::NoMarker);
            }
        }
    }

    #[test]
    fn the_window_keys_of_a_mac_are_command_m_and_command_w_and_elsewhere_there_are_none() {
        covers!("UX-007");
        let key = |keys: &'static str, is_held| {
            window_key(&KeyDownEvent {
                keystroke: Keystroke::parse(keys).unwrap(),
                is_held,
                prefer_character_input: false,
            })
        };
        keys::set_mac(true);
        assert_eq!(key("cmd-m", false), Some(WindowKey::Minimize));
        assert_eq!(key("cmd-w", false), Some(WindowKey::Close));
        // Held down it does not close the next window too.
        assert_eq!(key("cmd-w", true), None);
        for other in ["m", "w", "ctrl-w", "cmd-shift-w", "cmd-k"] {
            assert_eq!(key(other, false), None, "{other}");
        }
        keys::set_mac(false);
        for other in ["ctrl-m", "ctrl-w", "cmd-w"] {
            assert_eq!(key(other, false), None, "{other}");
        }
    }
}
