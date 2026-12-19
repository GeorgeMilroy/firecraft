//! `--self-test`: start with the window hidden, draw frames of the app through the `wgpu`
//! renderer, read one back from the graphics adapter, check it, and close.
//!
//! A hidden window runs only the app's logic, not its interface, unless the logic asks for a
//! painted frame; the test asks for one frame at a time. Every frame it paints carries a
//! **marker**: a square of [`MARKER`], a colour nothing else in the app uses, in the top-left
//! corner above every other layer. After [`FRAMES`] frames the test asks eframe for a screenshot
//! (`ViewportCommand::Screenshot`). egui-wgpu then renders that frame into a texture of its own on
//! the adapter, copies it back into memory, and hands the pixels to a callback. The test passes
//! only when the pixel at the marker's centre has the marker's colour.
//!
//! So a pass proves that `wgpu` drew a whole frame of the app, marker included, on the adapter
//! it chose, and that the pixels came back from it. It does not prove that a frame reached the
//! screen: the window is hidden, and a compositor may give a hidden window no surface texture to
//! present to (egui-wgpu captures to its own texture for exactly that case, and eframe tells the
//! app nothing about presentation).
//!
//! A watchdog ends the process with a failure if the test has not decided within [`DEADLINE`],
//! so that a renderer that never draws cannot hang a pipeline.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, ViewportCommand};
use eframe::wgpu::Backend;
use firecraft_model::{Level, Record, StaticText, text};
use firecraft_ports::Logger;

/// How many frames the app draws before it asks for the screenshot.
const FRAMES: u32 = 5;

/// How long the test may take before the watchdog fails it.
const DEADLINE: Duration = Duration::from_secs(60);

/// How long the screenshot may take to come back before the test fails.
const READBACK_WAIT: Duration = Duration::from_secs(20);

/// The marker's colour: pure magenta, which no theme of the app uses.
pub const MARKER: Color32 = Color32::from_rgb(255, 0, 255);

/// The side of the marker square, in points.
const MARKER_SIDE: f32 = 16.0;

/// How far a channel of the pixel read back may be from the marker's: egui-wgpu dithers colours
/// by less than one step, which rounding can turn into one.
const TOLERANCE: u8 = 2;

/// The outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// A frame drawn through the `wgpu` renderer was read back, with the marker in it.
    Passed,
    /// No `wgpu` renderer is attached to the window.
    NoRenderer,
    /// The screenshot did not come back within [`READBACK_WAIT`].
    NotReadBack,
    /// The frame came back without the marker.
    NoMarker,
}

impl Verdict {
    /// The verdict as text written in the source (ARC-081).
    const fn name(self) -> StaticText {
        match self {
            Self::Passed => text!("marker_read_back"),
            Self::NoRenderer => text!("no_renderer"),
            Self::NotReadBack => text!("not_read_back"),
            Self::NoMarker => text!("no_marker"),
        }
    }
}

/// The state of a running self-test.
#[derive(Debug)]
pub struct SelfTest {
    painted: u32,
    /// When the screenshot was asked for, and the scale of the frame it was asked for in.
    asked: Option<(Instant, f32)>,
    /// The screenshot, once egui-wgpu has read it back.
    image: Arc<OnceLock<Arc<ColorImage>>>,
    verdict: Arc<OnceLock<Verdict>>,
    logger: Logger,
}

impl SelfTest {
    pub fn new(logger: Logger) -> Self {
        Self {
            painted: 0,
            asked: None,
            image: Arc::new(OnceLock::new()),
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
        let Some(render_state) = frame.wgpu_render_state() else {
            self.decide(ctx, Verdict::NoRenderer, None, None);
            return;
        };
        let backend = backend_name(render_state.adapter.get_info().backend);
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
                let (verdict, pixel) = judge(image, pixels_per_point);
                self.decide(ctx, verdict, Some(backend), pixel);
            }
            None if asked.elapsed() > READBACK_WAIT => {
                self.decide(ctx, Verdict::NotReadBack, Some(backend), None);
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
        painter.rect_filled(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(MARKER_SIDE)),
            0.0,
            MARKER,
        );
        self.painted = self.painted.saturating_add(1);
    }

    /// Logs the verdict, keeps it, and closes the window.
    fn decide(
        &self,
        ctx: &egui::Context,
        verdict: Verdict,
        backend: Option<StaticText>,
        pixel: Option<Color32>,
    ) {
        let level = if verdict == Verdict::Passed {
            Level::Info
        } else {
            Level::Error
        };
        let mut record = Record::new(level, text!("self-test finished"))
            .with_fact(text!("frames"), u64::from(self.painted))
            .with_fact(text!("renderer"), text!("wgpu"));
        if let Some(backend) = backend {
            record = record.with_fact(text!("backend"), backend);
        }
        record = record.with_fact(text!("result"), verdict.name());
        if let Some(pixel) = pixel.filter(|_| verdict != Verdict::Passed) {
            // The colour that came back instead of the marker: numbers, never data.
            let [red, green, blue, _] = pixel.to_array();
            record = record
                .with_fact(text!("red"), u64::from(red))
                .with_fact(text!("green"), u64::from(green))
                .with_fact(text!("blue"), u64::from(blue));
        }
        self.logger.log(record);
        let _ = self.verdict.set(verdict);
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

/// Asks for one more painted frame of the hidden window.
fn paint_next(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
    ctx.request_repaint();
}

/// The verdict on a screenshot taken at `pixels_per_point`, with the pixel it rests on.
fn judge(image: &ColorImage, pixels_per_point: f32) -> (Verdict, Option<Color32>) {
    let pixel = marker_pixel(image, pixels_per_point);
    let verdict = if pixel.is_some_and(is_marker) {
        Verdict::Passed
    } else {
        Verdict::NoMarker
    };
    (verdict, pixel)
}

/// The pixel at the centre of the marker in a screenshot taken at `pixels_per_point`, if the
/// image reaches that far.
fn marker_pixel(image: &ColorImage, pixels_per_point: f32) -> Option<Color32> {
    let centre = (MARKER_SIDE / 2.0 * pixels_per_point).floor();
    if !(0.0..=65_536.0).contains(&centre) {
        return None;
    }
    // In range and whole, so the conversion is exact.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked to be a whole number from 0 to 65536 above"
    )]
    let at = centre as usize;
    if at >= image.width() {
        return None;
    }
    let index = at.checked_mul(image.width())?.checked_add(at)?;
    image.pixels().get(index).copied()
}

/// Whether `pixel` is the marker's colour, within [`TOLERANCE`].
fn is_marker(pixel: Color32) -> bool {
    let [red, green, blue, _] = pixel.to_array();
    let [want_red, want_green, want_blue, _] = MARKER.to_array();
    [(red, want_red), (green, want_green), (blue, want_blue)]
        .iter()
        .all(|(found, wanted)| found.abs_diff(*wanted) <= TOLERANCE)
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

#[cfg(test)]
mod tests {
    use super::{Color32, ColorImage, MARKER, Verdict, is_marker, judge, marker_pixel};
    use firecraft_testkit::covers;

    /// A screenshot of `side` by `side` pixels in `background`, with the marker painted over
    /// the first `marker` pixels of each side.
    fn shot(side: usize, background: Color32, marker: usize) -> ColorImage {
        let mut image = ColorImage::filled([side, side], background);
        for y in 0..marker {
            for x in 0..marker {
                image[(x, y)] = MARKER;
            }
        }
        image
    }

    #[test]
    fn the_marker_is_found_at_its_centre_at_every_scale() {
        covers!("PRD-002");
        let dark = Color32::from_rgb(27, 27, 27);
        for pixels_per_point in [1.0, 1.25, 1.5, 2.0, 3.0] {
            // The marker is 16 points wide.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let side = (16.0_f32 * pixels_per_point).ceil() as usize;
            let image = shot(200, dark, side);
            assert_eq!(
                marker_pixel(&image, pixels_per_point),
                Some(MARKER),
                "{pixels_per_point}"
            );
            // A frame without the marker is refused.
            let bare = shot(200, dark, 0);
            assert_eq!(marker_pixel(&bare, pixels_per_point), Some(dark));
            assert!(!is_marker(dark));
        }
        // The verdict rests on that pixel.
        assert_eq!(
            judge(&shot(200, dark, 32), 2.0),
            (Verdict::Passed, Some(MARKER))
        );
        assert_eq!(
            judge(&shot(200, dark, 0), 2.0),
            (Verdict::NoMarker, Some(dark))
        );
        assert_eq!(judge(&shot(4, MARKER, 4), 1.0), (Verdict::NoMarker, None));
        // An image too small to hold the marker's centre has no pixel there.
        assert_eq!(marker_pixel(&shot(4, MARKER, 4), 1.0), None);
        assert_eq!(marker_pixel(&shot(200, MARKER, 200), f32::NAN), None);
    }

    #[test]
    fn dithering_is_tolerated_and_other_colours_are_not() {
        covers!("PRD-002");
        assert!(is_marker(MARKER));
        assert!(is_marker(Color32::from_rgb(253, 2, 254)));
        for other in [
            Color32::from_rgb(252, 0, 255),
            Color32::from_rgb(255, 3, 255),
            Color32::from_rgb(255, 0, 0),
            Color32::WHITE,
            Color32::TRANSPARENT,
        ] {
            assert!(!is_marker(other), "{other:?}");
        }
    }
}
