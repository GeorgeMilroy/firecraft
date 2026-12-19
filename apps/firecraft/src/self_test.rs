//! `--self-test`: start, draw a few frames into the hidden window, check that the renderer came
//! up, and close.
//!
//! A hidden window runs only the app's logic, not its interface, unless the logic asks for a
//! painted frame; the test asks for one frame at a time until it has [`FRAMES`] of them. A
//! watchdog ends the process with a failure if the test has not decided within [`DEADLINE`], so
//! that a renderer that never presents cannot hang a pipeline.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use eframe::egui::{self, ViewportCommand};
use eframe::wgpu::Backend;
use firecraft_model::{Level, Record, StaticText, text};
use firecraft_ports::Logger;

/// How many frames the app draws before the verdict.
const FRAMES: u32 = 5;

/// How long the test may take before the watchdog fails it.
const DEADLINE: Duration = Duration::from_secs(60);

/// The outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The frames were drawn through the `wgpu` renderer.
    Passed,
    /// The frames ran, but no `wgpu` renderer is attached to the window.
    NoRenderer,
}

/// The state of a running self-test.
#[derive(Debug)]
pub struct SelfTest {
    painted: u32,
    verdict: Arc<OnceLock<Verdict>>,
    logger: Logger,
}

impl SelfTest {
    pub fn new(logger: Logger) -> Self {
        Self {
            painted: 0,
            verdict: Arc::new(OnceLock::new()),
            logger,
        }
    }

    /// Where the verdict appears once the test has decided.
    pub fn verdict(&self) -> Arc<OnceLock<Verdict>> {
        Arc::clone(&self.verdict)
    }

    /// Fails the process if no verdict exists after [`DEADLINE`].
    pub fn watch_deadline(&self) {
        let verdict = Arc::clone(&self.verdict);
        // A watchdog that cannot start leaves the test without one; the test still decides.
        let _ = std::thread::Builder::new()
            .name(String::from("firecraft-self-test"))
            .spawn(move || {
                std::thread::sleep(DEADLINE);
                if verdict.get().is_none() {
                    std::process::exit(i32::from(super::exit::FAILED));
                }
            });
    }

    /// Called before every frame, painted or not.
    pub fn logic(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.verdict.get().is_some() {
            return;
        }
        if self.painted < FRAMES {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
            return;
        }
        let backend = frame
            .wgpu_render_state()
            .map(|state| backend_name(state.adapter.get_info().backend));
        let verdict = if backend.is_some() {
            Verdict::Passed
        } else {
            Verdict::NoRenderer
        };
        let mut record = Record::new(
            if verdict == Verdict::Passed {
                Level::Info
            } else {
                Level::Error
            },
            text!("self-test finished"),
        )
        .with_fact(text!("frames"), u64::from(self.painted))
        .with_fact(text!("renderer"), text!("wgpu"));
        if let Some(backend) = backend {
            record = record.with_fact(text!("backend"), backend);
        }
        self.logger.log(record);
        let _ = self.verdict.set(verdict);
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    /// Called after the app drew a frame.
    pub fn painted(&mut self) {
        self.painted = self.painted.saturating_add(1);
    }
}

/// The graphics interface `wgpu` chose, as text written in the source (ARC-081).
const fn backend_name(backend: Backend) -> StaticText {
    match backend {
        Backend::Noop => text!("none"),
        Backend::Vulkan => text!("vulkan"),
        Backend::Metal => text!("metal"),
        Backend::Dx12 => text!("dx12"),
        Backend::Gl => text!("gl"),
        Backend::BrowserWebGpu => text!("webgpu"),
    }
}
