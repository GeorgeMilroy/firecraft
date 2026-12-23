//! `--self-test`: start with the window hidden, draw frames of the app through the `wgpu`
//! renderer, read one back from the graphics adapter, check it, and close.
//!
//! A hidden window runs only the app's logic, not its interface, unless the logic asks for a
//! painted frame; the test asks for one frame at a time. Every frame it paints carries a
//! **marker**: a square of [`MARKER`], a colour nothing else in the app uses, in the top-left
//! corner above every other layer. After [`FRAMES`] frames the test asks eframe for a screenshot
//! (`ViewportCommand::Screenshot`). egui-wgpu then renders that frame into a texture of its own on
//! the adapter, copies it back into memory, and hands the pixels to a callback. The test passes
//! only when both of these hold in the pixels that came back:
//!
//! - the pixel at the marker's centre has the marker's colour, so the frame read back is one the
//!   test painted into;
//! - outside the marker, the frame shows the app's own drawing ([`firecraft_host::frame`]): the
//!   canvas colour of the active theme, which the shell paints behind its workspace, covers at
//!   least [`MIN_CANVAS_PERMILLE`](firecraft_host::frame::MIN_CANVAS_PERMILLE) of the pixels, and
//!   at least [`MIN_COLOURS`](firecraft_host::frame::MIN_COLOURS) other colours appear, each
//!   farther than the dithering tolerance from the canvas colour and from one another (the shell's
//!   regions, its borders, text and the accent). The test paints neither, a window the app drew
//!   nothing into holds only the clear colour, and the shades by which dithering varies one flat
//!   colour count as that colour, so neither the marker alone nor a canvas-coloured fill passes.
//!
//! So a pass proves that `wgpu` drew a whole frame of the app, marker included, on the adapter
//! it chose, and that the pixels came back from it. It does not prove that a frame reached the
//! screen: the window is hidden, and a compositor may give a hidden window no surface texture to
//! present to (egui-wgpu captures to its own texture for exactly that case, and eframe tells the
//! app nothing about presentation). Nor does it prove that the adapter is a hardware one: the
//! verdict names the kind of adapter (`device=`), and a runner without a graphics processor
//! passes with a software one.
//!
//! A watchdog ends the process if the test has not decided within a minute, after logging the
//! verdict `timeout`, so that a renderer that never draws cannot hang a pipeline. Each verdict has
//! an exit code of its own ([`Verdict::exit_code`]).

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, Theme, ViewportCommand};
use eframe::wgpu::{Backend, DeviceType};
use firecraft_host::frame::{Evidence, MARKER, MARKER_SIDE, Shot, judge, rgb};
use firecraft_host::self_test::{Decision, Seen, Verdict};
use firecraft_model::{StaticText, text};
use firecraft_ui_core::tokens::color::Palette;

/// How many frames the app draws before it asks for the screenshot.
const FRAMES: u32 = 5;

/// How long the screenshot may take to come back before the test fails.
const READBACK_WAIT: Duration = Duration::from_secs(20);

/// The state of a running self-test.
#[derive(Debug)]
pub struct SelfTest {
    painted: u32,
    /// When the screenshot was asked for, and the scale of the frame it was asked for in.
    asked: Option<(Instant, f32)>,
    /// The screenshot, once egui-wgpu has read it back.
    image: Arc<OnceLock<Arc<ColorImage>>>,
    decision: Decision,
}

impl SelfTest {
    pub fn new(decision: Decision) -> Self {
        Self {
            painted: 0,
            asked: None,
            image: Arc::new(OnceLock::new()),
            decision,
        }
    }

    /// Called before every frame, painted or not.
    pub fn logic(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.decision.verdict().is_some() {
            return;
        }
        let Some(render_state) = frame.wgpu_render_state() else {
            self.decide(ctx, Verdict::NoRenderer, None, Evidence::default());
            return;
        };
        let info = render_state.adapter.get_info();
        let adapter = (backend_name(info.backend), device_name(info.device_type));
        if self.painted < FRAMES {
            paint_next(ctx);
            return;
        }
        let Some((asked, pixels_per_point)) = self.asked else {
            self.asked = Some((Instant::now(), ctx.pixels_per_point()));
            let image = Arc::clone(&self.image);
            let wake = ctx.clone();
            // A screenshot paints the next frame even though the window is hidden.
            ctx.request_screenshot(move |shot| {
                let _ = image.set(shot);
                wake.request_repaint();
            });
            return;
        };
        match self.image.get() {
            Some(image) => {
                // The theme the app drew in: egui's choice from the system and the app's setting.
                let canvas = Palette::of(ctx.theme() == Theme::Dark).canvas;
                let pixels: Vec<[u8; 4]> = image.pixels().iter().map(Color32::to_array).collect();
                let shot = Shot {
                    width: image.width(),
                    pixels: &pixels,
                };
                let (verdict, evidence) = judge(&shot, pixels_per_point, rgb(canvas));
                self.decide(ctx, verdict, Some(adapter), evidence);
            }
            None if asked.elapsed() > READBACK_WAIT => {
                self.decide(
                    ctx,
                    Verdict::NotReadBack,
                    Some(adapter),
                    Evidence::default(),
                );
            }
            None => paint_next(ctx),
        }
    }

    /// Called while the app draws a frame, after it drew its interface: adds the marker and
    /// counts the frame.
    pub fn paint(&mut self, ctx: &egui::Context) {
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Debug,
            egui::Id::unique("firecraft-self-test-marker"),
        ));
        let [red, green, blue] = MARKER;
        painter.rect_filled(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(MARKER_SIDE)),
            0.0,
            Color32::from_rgb(red, green, blue),
        );
        self.painted = self.painted.saturating_add(1);
    }

    /// Keeps the verdict, logs it, and closes the window. A verdict the watchdog already set
    /// wins, and this one is dropped.
    fn decide(
        &self,
        ctx: &egui::Context,
        verdict: Verdict,
        adapter: Option<(StaticText, StaticText)>,
        evidence: Evidence,
    ) {
        let seen = Seen {
            frames: Some(self.painted),
            backend: adapter.map(|(backend, _)| backend),
            device: adapter.map(|(_, device)| device),
            evidence,
        };
        if self.decision.decide(verdict, &seen) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

/// Asks for one more painted frame of the hidden window.
fn paint_next(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
    ctx.request_repaint();
}

/// The kind of graphics adapter `wgpu` chose, as text written in the source (ARC-081). A
/// software adapter is accepted: a runner without a graphics processor has nothing else.
const fn device_name(device: DeviceType) -> StaticText {
    match device {
        DeviceType::IntegratedGpu => text!("integrated"),
        DeviceType::DiscreteGpu => text!("discrete"),
        DeviceType::VirtualGpu => text!("virtual"),
        DeviceType::Cpu => text!("software"),
        DeviceType::Other => text!("other"),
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
