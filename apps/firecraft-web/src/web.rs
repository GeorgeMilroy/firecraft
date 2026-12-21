//! The browser start, in the order the crate documentation gives.

use std::sync::Arc;

use eframe::egui;
use firecraft_engine::{About, BuildInfo, Engine, Notify, Ports, commands};
use firecraft_platform_web::page::{self, Framing, Preferences};
use firecraft_platform_web::{BrowserClock, BrowserSpawner, PLATFORM, capabilities};
use firecraft_ports::{Logger, RingBufferSink, Spawner as _, install_crash_hook};
use firecraft_ui::app::{App, Host, System, page as texts};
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
                        capabilities: capabilities(),
                    })?;
                    let ports = Ports {
                        spawner: Arc::new(BrowserSpawner),
                        clock,
                        logger,
                    };
                    let mut app = App::new(Host {
                        platform: PLATFORM,
                        capabilities: capabilities(),
                        engine: Engine::new(registry, ports, Some(notify)),
                        spawner: Arc::new(BrowserSpawner),
                        files: Some(Arc::new(firecraft_platform_web::WebFilePicker)),
                        // The browser has no opener adapter: addresses are shown to copy.
                        opener: None,
                    });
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
