//! The browser start, in the order the crate documentation gives.

use std::sync::Arc;

use eframe::egui;
use firecraft_engine::{About, BuildInfo, Engine, Notify, Place, Ports, commands};
use firecraft_platform_web::agent;
use firecraft_platform_web::canonical::{self, Canonical};
use firecraft_platform_web::leaving;
use firecraft_platform_web::page::{self, Framing, Preferences};
use firecraft_platform_web::{
    BrowserClock, BrowserSpawner, PLATFORM, WebOpener, capabilities_here, session_only,
};
use firecraft_ports::{Logger, Opener, RingBufferSink, Spawner as _, install_crash_hook, shared};
use firecraft_ui::app::capability::{Browser as BrowserKind, NotCanonical};
use firecraft_ui::app::{App, ClipboardWriter, Host, PersistentStorage, System, page as texts};
use firecraft_ui::appearance::{Motion, Pointer};

pub fn start() {
    // The runner installs the toolkit's panic hook, which prints the panic's message; the crash
    // hook installed next replaces it, so that no message is printed or kept (SEC-043).
    let runner = eframe::WebRunner::new();
    let sink = Arc::new(RingBufferSink::default());
    let clock = Arc::new(BrowserClock);
    install_crash_hook(
        sink.clone(),
        clock.clone(),
        firecraft_model::package_version!(),
        PLATFORM,
        Box::new(|_| page::crashed(&texts::crashed())),
    );

    // A page shown again out of the browser's back/forward cache had its store closed and its
    // lock let go when it was left (LOC-069): it loads again, and opens the store as any start.
    leaving::web::reload_when_shown_again();

    if page::framing() == Framing::OtherOrigin {
        page::refuse(&texts::framed_refusal());
        return;
    }
    page::describe(&texts::accessibility_notice());
    // The release this origin serves, readable from the page (REL-031).
    page::mark_version(env!("CARGO_PKG_VERSION"));
    let Ok(canvas) = page::canvas() else {
        page::fail(&texts::start_failed());
        return;
    };

    let logger = Logger::new(sink, clock.clone());
    // What the page offers of what keeping data needs, read once before anything is opened: a
    // page that lacks any of it starts in session-only mode, with no store, and the interface
    // names what is missing from this report (SEC-125).
    let report = capabilities_here();
    let signer = crate::store::signer();
    let network = crate::store::network(&logger, Arc::clone(&signer));
    let started = BrowserSpawner.spawn(Box::pin(async move {
        // At an origin that is not the deployment's canonical one the page reads and saves no
        // local data, and sends the user to the canonical origin; it decides before anything is
        // opened (REL-034). Without the deployment's file, this origin is canonical.
        // The interface says which of the two reasons kept it from saving (REL-034).
        let not_canonical = match canonical::check().await {
            (Canonical::Here, _) => None,
            (Canonical::Elsewhere(origin), path) => {
                page::mark_not_canonical("elsewhere");
                if page::go_to(&canonical::target(&origin, &path)).is_ok() {
                    return;
                }
                Some(NotCanonical::Elsewhere)
            }
            (Canonical::Unreadable, _) => {
                page::mark_not_canonical("unreadable");
                Some(NotCanonical::Unreadable)
            }
        };
        let keeps_data = not_canonical.is_none();
        let store =
            (keeps_data && session_only(&report).is_none()).then(|| crate::store::ports(&signer));
        // Whether this browser lets an HTTPS page reach this computer's emulators (CON-030):
        // read from what the browser says of itself, and decided by the interface.
        let (kind, secure) = agent::here();
        let browser = match kind {
            agent::Kind::Safari => BrowserKind::Safari,
            agent::Kind::AsksOrAllows => BrowserKind::AsksOrAllows,
        };
        let result = runner
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(move |cc| {
                    let ctx = cc.egui_ctx.clone();
                    let notify: Arc<dyn Notify> = Arc::new(move || ctx.request_repaint());
                    let registry = commands::registry(About {
                        build: BuildInfo::this_build(),
                        platform: PLATFORM,
                        capabilities: report.clone(),
                    })?;
                    let host_clock: Arc<dyn firecraft_ports::Clock> = clock.clone();
                    let ports = Ports {
                        spawner: Arc::new(BrowserSpawner),
                        clock,
                        logger,
                    };
                    let opens_store = store.is_some();
                    let engine =
                        Engine::with_network(registry, ports, store, Some(network), Some(notify));
                    // Whether this page is at the root of its origin: below it, nothing that other
                    // content of the origin could use is saved or read (SEC-079).
                    engine.set_place(if canonical::at_root(&page::path()) {
                        Place::Root
                    } else {
                        Place::BelowRoot
                    });
                    // The days of the usage history follow the browser's time zone (ARC-072); told
                    // before the store opens, since the history's writer starts with it.
                    engine.set_time_format(shared(firecraft_platform_web::BrowserTimeFormat));
                    if opens_store {
                        // Opened on a task, as on desktop: the interface reads the state it ends
                        // in from the engine. The web never looks for emulators at start
                        // (CON-117).
                        let open = engine.open_store();
                        let _ = BrowserSpawner.spawn(Box::pin(async move {
                            let _ = open.await;
                        }));
                    }
                    // An address opens in a new tab only from the user's own click; when the
                    // browser blocks it, the address stays shown to copy (CON-100, SEC-011).
                    let opener: Arc<dyn Opener> = shared(WebOpener::new());
                    let mut app = App::new(Host {
                        platform: PLATFORM,
                        capabilities: report,
                        engine,
                        spawner: Arc::new(BrowserSpawner),
                        files: Some(Arc::new(firecraft_platform_web::WebFilePicker)),
                        opener: Some(opener),
                        // Asked to keep the data at the first save, and shown in Settings → Data
                        // (SEC-077); a page that keeps nothing has nothing to ask about.
                        storage: opens_store.then(|| {
                            shared(crate::store::BrowserStorage) as Arc<dyn PersistentStorage>
                        }),
                        clock: host_clock,
                        // The browser's time zone and clock (ARC-072).
                        time_format: shared(firecraft_platform_web::BrowserTimeFormat),
                    });
                    // What About and the diagnostics bundle say of this page (SEC-073, ARC-082).
                    if let Some(origin) = page::origin() {
                        app = app.with_origin(origin);
                    }
                    app = app.with_browser(browser, secure);
                    // Emptying the clipboard says whether the browser did it (SEC-033).
                    app = app.with_clipboard(shared(BrowserClipboard) as Arc<dyn ClipboardWriter>);
                    if let Some(why) = not_canonical {
                        app = app.with_not_canonical(why);
                    }
                    if let Some(state) = &cc.wgpu_render_state {
                        let backend = state.adapter.get_info().backend;
                        app = app.with_renderer(format!("wgpu, {backend:?}"));
                    }
                    app.start(&cc.egui_ctx);
                    Ok(Box::new(Browser {
                        app,
                        preferences: Preferences::new(),
                    }))
                }),
            )
            .await;
        match result {
            Ok(()) => page::mark_started(),
            Err(_) => page::fail(&texts::start_failed()),
        }
    }));
    if started.is_err() {
        page::fail(&texts::start_failed());
    }
}

/// The browser's clipboard, written through `navigator.clipboard` so that the interface hears
/// whether the browser wrote it (SEC-033).
struct BrowserClipboard;

impl ClipboardWriter for BrowserClipboard {
    fn write_text(
        &self,
        text: String,
    ) -> firecraft_ports::BoxFuture<'static, Result<(), firecraft_model::Error>> {
        Box::pin(async move { firecraft_platform_web::clipboard::write_text(&text).await })
    }
}

/// The browser host: hands each frame to the app, with the browser's preferences.
struct Browser {
    app: App,
    preferences: Preferences,
}

impl eframe::App for Browser {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The browser reports reduced motion through `prefers-reduced-motion`, read here. A
        // browser without `matchMedia` cannot say, and Settings then says what following the
        // system means.
        let system = System {
            motion: self.preferences.reduced_motion().map(|reduced| {
                if reduced {
                    Motion::Reduced
                } else {
                    Motion::Full
                }
            }),
            pointer: if self.preferences.coarse_pointer() {
                Pointer::Coarse
            } else {
                Pointer::Fine
            },
        };
        self.app.frame(ui, system);
    }
}
