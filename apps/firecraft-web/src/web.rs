//! The browser start, in the order the crate documentation gives.

use std::sync::Arc;

use eframe::egui;
use firecraft_engine::{About, BuildInfo, Engine, Notify, Ports, commands};
use firecraft_platform_web::page::{self, Framing, Preferences};
use firecraft_platform_web::{
    BrowserClock, BrowserSpawner, PLATFORM, WebOpener, capabilities_here, session_only,
};
use firecraft_ports::{Logger, Opener, RingBufferSink, Spawner as _, install_crash_hook, shared};
use firecraft_ui::app::{App, Host, PersistentStorage, System, page as texts};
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

    if page::framing() == Framing::OtherOrigin {
        page::refuse(&texts::framed_refusal());
        return;
    }
    page::describe(&texts::accessibility_notice());
    let Ok(canvas) = page::canvas() else {
        page::fail(&texts::start_failed());
        return;
    };

    let logger = Logger::new(sink, clock.clone());
    // What the page offers of what keeping data needs, read once before anything is opened: a
    // page that lacks any of it starts in session-only mode, with no store, and the interface
    // names what is missing from this report (SEC-125).
    let report = capabilities_here();
    let store = session_only(&report).is_none().then(crate::store::ports);
    let network = crate::store::network(&logger);
    let started = BrowserSpawner.spawn(Box::pin(async move {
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
                    let ports = Ports {
                        spawner: Arc::new(BrowserSpawner),
                        clock,
                        logger,
                    };
                    let opens_store = store.is_some();
                    let engine =
                        Engine::with_network(registry, ports, store, Some(network), Some(notify));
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
                    });
                    // What About and the diagnostics bundle say of this page (SEC-073, ARC-082).
                    if let Some(origin) = page::origin() {
                        app = app.with_origin(origin);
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
