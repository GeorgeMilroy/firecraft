//! The page on GPUI (ADR-0019): the interface of `firecraft-gui` in the page's canvas, and around
//! it what only the page can do.
//!
//! The program that calls [`start`] hands over the toolkit's platform, so that this library names
//! no browser platform. The steps are those of [`crate::start`]. Then the page is asked whether it
//! has graphics at all, since the toolkit would say that there are none in words of its own
//! (PRD-002, `firecraft_platform_web::graphics`), and the toolkit starts on a canvas that it makes
//! itself. What the browser tells the page afterwards goes to the interface, and what the
//! interface asks of the page goes to the browser, for as long as [`Page`] lives, which is as long
//! as the page.

use std::rc::Rc;
use std::sync::Arc;

use firecraft_engine::Caller;
use firecraft_gui::app::{AppView, Wake};
use firecraft_gui::clipboard::{self, Writer};
use firecraft_gui::dragging::{Dragged, Dragging};
use firecraft_model::Error;
use firecraft_platform_web::drops::web::{self as drops, Drops};
use firecraft_platform_web::graphics::web::{self as graphics, Loss};
use firecraft_platform_web::online::web::{Connection, is_online};
use firecraft_platform_web::page::{self, PreferenceChanges, Preferences};
use firecraft_platform_web::unsaved::Unsaved;
use firecraft_platform_web::unsaved::web::BeforeUnload;
use firecraft_platform_web::{BrowserSpawner, PLATFORM, WebClipboard};
use firecraft_ports::{BoxFuture, Spawner as _, shared};
use firecraft_ui_core::app::front::Host;
use firecraft_ui_core::app::page as texts;
use gpui::prelude::*;
use gpui::{
    App, Application, Context, Entity, IntoElement, Platform, PlatformInput, Render, Window,
    WindowOptions, point, px,
};

use crate::start::{self, Running, Settled};

/// Starts the page with the toolkit over what `platform` gives, which is asked for once the page
/// is known to run the app and to have graphics.
///
/// The platform that is handed over must be made in this way:
///
/// - It draws with WebGL 2 and does not try WebGPU first (`WebPlatform::new_with_backend` with
///   `WebBackendPreference::WebGl`), until the toolkit tells its host that the graphics were lost.
///   When a WebGPU device is lost the toolkit only writes a line to the console and stops drawing:
///   the page would show a picture that no longer changes and still takes the keys. The browser
///   itself says when WebGL 2 is lost.
/// - It installs no panic hook, neither while it is made nor later: the toolkit's `init_logging`,
///   and what calls it, prints a panic's message to the console and takes the place of the crash
///   hook that is installed by then (SEC-043).
pub fn start(platform: impl FnOnce() -> Rc<dyn Platform> + 'static) {
    let Some(opened) = start::open() else {
        return;
    };
    let started = BrowserSpawner.spawn(Box::pin(async move {
        let Some(settled) = opened.settle().await else {
            return;
        };
        if !graphics::offered().await {
            cannot_start();
            return;
        }
        // The toolkit makes a canvas of its own, which gets the ID of this one.
        page::remove_canvas();
        graphics::watch(cannot_start);
        Application::with_platform(platform()).run(move |cx| {
            graphics::began();
            if open(settled, cx).is_err() {
                cannot_start();
            }
        });
    }));
    if started.is_err() {
        cannot_start();
    }
}

/// The page's one message that the app did not start.
fn cannot_start() {
    page::fail(&texts::start_failed());
}

/// Why the interface did not open. The page says the same of each.
struct NotOpened;

/// Makes the engine and opens the page's one window over it.
fn open(settled: Settled, cx: &mut App) -> Result<(), NotOpened> {
    let wake = Wake::new();
    let running = settled.run(wake.notify()).map_err(|_| NotOpened)?;
    firecraft_gui::install(cx).map_err(|_| NotOpened)?;
    // Emptying the clipboard says whether the browser did it (SEC-033).
    clipboard::set_writer(shared(PageClipboard) as Arc<dyn Writer>, cx);
    let preferences = Preferences::new();
    let opening = cx.open_window(WindowOptions::default(), move |window, cx| {
        let system = start::system(&preferences);
        let app = cx.new(|cx| {
            let mut app = AppView::new(host(running), wake, system, window, cx);
            if let Some(backend) = graphics::backend() {
                app.set_renderer(format!("gpui, {backend}"));
            }
            app
        });
        cx.new(|cx| Page::new(app, preferences, window, cx))
    });
    cx.spawn(async move |_| match opening.await {
        Ok(_) => page::mark_started(),
        Err(_) => cannot_start(),
    })
    .detach();
    Ok(())
}

/// What the interface gets of what the start made.
fn host(running: Running) -> Host {
    let take_over = running.takes_over();
    Host {
        platform: PLATFORM,
        capabilities: running.capabilities,
        engine: running.engine.by(Caller::Interface),
        spawner: running.spawner,
        files: Some(running.files),
        opener: Some(running.opener),
        storage: running.storage,
        clock: running.clock,
        time_format: running.time_format,
        browser: Some(running.browser),
        not_canonical: running.not_canonical,
        origin: running.origin,
        take_over: Some(take_over),
    }
}

/// The browser's clipboard, written through `navigator.clipboard`, so that the interface hears
/// whether the browser wrote it (SEC-033).
struct PageClipboard;

impl Writer for PageClipboard {
    fn write_text(&self, text: String) -> BoxFuture<'static, Result<(), Error>> {
        WebClipboard.write_text(&text)
    }
}

/// What the window holds: the interface, and what listens to the browser for it.
struct Page {
    app: Entity<AppView>,
    _drops: Drops,
    _connection: Connection,
    _preferences: PreferenceChanges,
    _loss: Loss,
}

impl Page {
    fn new(
        app: Entity<AppView>,
        preferences: Preferences,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // The browser asks before the page is left, for as long as something is unsaved (UX-365).
        let mut asks = Unsaved::new(BeforeUnload::new(texts::unsaved_edits()));
        app.update(cx, |app, cx| {
            app.tell_unsaved(move |unsaved| asks.tell(unsaved), cx);
        });
        let online = is_online();
        app.update(cx, |app, cx| app.set_offline(!online, cx));
        Self {
            _drops: take_drops(&app, window, cx),
            _connection: follow_connection(&app, online, cx),
            _preferences: follow_preferences(&app, preferences, cx),
            _loss: end_when_lost(window, cx),
            app,
        }
    }
}

/// Ends the app when the browser takes the graphics away: nobody could see what it does with the
/// keys. The page says so and takes them from it at once; then the window closes, and with it goes
/// all that listens to the page for it. That is a task of its own, since what hears of the loss is
/// among it. A request that was sent is not taken back.
fn end_when_lost(window: &Window, cx: &App) -> Loss {
    let (window, cx) = (window.window_handle(), cx.to_async());
    Loss::watch(move || {
        page::crashed(&texts::graphics_lost());
        cx.spawn(async move |cx| {
            let _ = window.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    })
}

/// Passes the files dragged over the page on to the window (CON-010), and lets go of those of a
/// drop of which the interface opens none.
fn take_drops(app: &Entity<AppView>, window: &Window, cx: &App) -> Drops {
    let app = app.downgrade();
    let (window, mut cx) = (window.window_handle(), cx.to_async());
    let mut dragging = Dragging::default();
    Drops::watch(move |dragged| {
        // The page's corner is the canvas's, and its points are the browser's.
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a place on a page is far inside what a single holds"
        )]
        let at = |x: f64, y: f64| point(px(x as f32), px(y as f32));
        let (dragged, is_drop) = match dragged {
            drops::Dragged::Over { x, y } => (Dragged::Over(at(x, y)), false),
            drops::Dragged::Left => (Dragged::Left, false),
            drops::Dragged::Dropped { x, y, paths } => {
                let at = at(x, y);
                (Dragged::Dropped { at, paths }, true)
            }
        };
        let events = dragging.events(dragged);
        // An app that stopped has no canvas any more, and takes nothing.
        let runs = page::canvas().is_ok();
        let opened = runs
            && window
                .update(&mut cx, |_, window, cx| {
                    for event in events {
                        window.dispatch_event(PlatformInput::FileDrop(event), cx);
                    }
                    app.update(cx, |app, _| app.opened_of_drop())
                        .unwrap_or(false)
                })
                .unwrap_or(false);
        if is_drop && !opened {
            drops::forget();
        }
    })
}

/// Tells the interface when the browser loses its network and has one again (PRD-017).
fn follow_connection(app: &Entity<AppView>, online: bool, cx: &App) -> Connection {
    let (app, mut cx) = (app.downgrade(), cx.to_async());
    Connection::watch(online, move |online| {
        let _ = app.update(&mut cx, |app, cx| app.set_offline(!online, cx));
    })
}

/// Tells the interface when reduced motion or the kind of pointer changes (UX-125, UX-044).
fn follow_preferences(
    app: &Entity<AppView>,
    preferences: Preferences,
    cx: &App,
) -> PreferenceChanges {
    let (app, cx) = (app.downgrade(), cx.to_async());
    let preferences = Rc::new(preferences);
    let read = Rc::clone(&preferences);
    preferences.watch(move || {
        let system = start::system(&read);
        let _ = app.update(&mut cx.clone(), |app, cx| app.set_system(system, cx));
    })
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::div().size_full().child(self.app.clone())
    }
}
