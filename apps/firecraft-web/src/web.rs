//! The browser app on egui: the toolkit's part of the start, around the steps of
//! [`firecraft_web_host::start`].

use std::sync::Arc;

use eframe::egui;
use firecraft_engine::Notify;
use firecraft_platform_web::page::{self, Preferences};
use firecraft_platform_web::{BrowserSpawner, PLATFORM, clipboard};
use firecraft_ports::{Spawner as _, shared};
use firecraft_ui::app::{App, ClipboardWriter, Host, page as texts};
use firecraft_web_host::start::{self, Running};

pub fn start() {
    // The runner installs the toolkit's panic hook, which prints the panic's message; the crash
    // hook that the start installs next replaces it (SEC-043).
    let runner = eframe::WebRunner::new();
    let Some(opened) = start::open() else {
        return;
    };
    let Ok(canvas) = page::canvas() else {
        page::fail(&texts::start_failed());
        return;
    };
    let started = BrowserSpawner.spawn(Box::pin(async move {
        let Some(settled) = opened.settle().await else {
            return;
        };
        let result = runner
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(move |cc| {
                    let ctx = cc.egui_ctx.clone();
                    let notify: Arc<dyn Notify> = Arc::new(move || ctx.request_repaint());
                    let mut app = app(settled.run(notify)?);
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

/// The interface over what the start made.
fn app(running: Running) -> App {
    let (browser, secure) = running.browser;
    let mut app = App::new(Host {
        platform: PLATFORM,
        capabilities: running.capabilities,
        engine: running.engine,
        spawner: running.spawner,
        files: Some(running.files),
        opener: Some(running.opener),
        storage: running.storage,
        clock: running.clock,
        time_format: running.time_format,
    });
    if let Some(origin) = running.origin {
        app = app.with_origin(origin);
    }
    app = app.with_browser(browser, secure);
    // Emptying the clipboard says whether the browser did it (SEC-033).
    app = app.with_clipboard(shared(BrowserClipboard) as Arc<dyn ClipboardWriter>);
    if let Some(why) = running.not_canonical {
        app = app.with_not_canonical(why);
    }
    app
}

/// The browser's clipboard, written through `navigator.clipboard` so that the interface hears
/// whether the browser wrote it (SEC-033).
struct BrowserClipboard;

impl ClipboardWriter for BrowserClipboard {
    fn write_text(
        &self,
        text: String,
    ) -> firecraft_ports::BoxFuture<'static, Result<(), firecraft_model::Error>> {
        Box::pin(async move { clipboard::write_text(&text).await })
    }
}

/// The browser host: hands each frame to the app, with the browser's preferences.
struct Browser {
    app: App,
    preferences: Preferences,
}

impl eframe::App for Browser {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // `prefers-reduced-motion` and the pointer are read at every frame.
        self.app.frame(ui, start::system(&self.preferences));
    }
}
