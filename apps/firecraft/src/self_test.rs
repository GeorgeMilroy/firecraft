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
//! - outside the marker, the frame shows the app's own drawing ([`app_frame`]): the canvas colour
//!   of the active theme, which the shell paints behind its workspace, covers at least
//!   [`MIN_CANVAS_PERMILLE`] of the pixels, and at least [`MIN_COLOURS`] other colours appear,
//!   each farther than [`TOLERANCE`] from the canvas colour and from one another (the shell's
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
//! A watchdog ends the process if the test has not decided within [`DEADLINE`], after logging the
//! verdict `timeout`, so that a renderer that never draws cannot hang a pipeline. Each verdict has
//! an exit code of its own ([`Verdict::exit_code`]).

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, Theme, ViewportCommand};
use eframe::wgpu::{Backend, DeviceType};
use firecraft_model::{Level, Record, StaticText, text};
use firecraft_ports::Logger;
use firecraft_ui::tokens::color::Palette;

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

/// How far a channel of a pixel read back may be from the colour painted there (the marker's,
/// the canvas's, or any flat colour's) and still count as it: egui-wgpu dithers colours
/// by less than one step, which rounding can turn into one.
const TOLERANCE: u8 = 2;

/// The share of the pixels outside the marker, in thousandths, that must have the canvas colour
/// of the active theme. The shell paints it behind the whole workspace, which takes most of the
/// window; a tenth leaves room for any screen drawn over it.
pub const MIN_CANVAS_PERMILLE: u64 = 100;

/// How many colours other than the canvas colour must appear outside the marker, each farther
/// than [`TOLERANCE`] from the canvas colour and from every other one counted ([`distinct`]): the
/// shell's surfaces, its borders, the text and the accent, with the shades of their anti-aliased
/// edges. One screen shows only a handful of the palette's flat colours, so only the shades of
/// anti-aliased text and borders reach this many; the shell's first screen gives several hundred
/// (310 in the dark theme, measured through Vulkan on a discrete adapter on Windows), almost ten
/// times this. Dithering only moves a colour within [`TOLERANCE`], so a canvas-coloured fill
/// counts none (a frame of nothing else read back through Vulkan held four exact colours, all
/// within it), and a window that holds only a clear colour, or one fill, counts one.
pub const MIN_COLOURS: usize = 32;

/// How many colours the evidence counts at most, so that its number in the log shows the margin
/// above [`MIN_COLOURS`] without a frame of noise costing more than a bounded count.
const COUNT_LIMIT: usize = 1_000;

/// How many exact colours off the canvas the count looks at, at most.
const MAX_SEEN: usize = 65_536;

/// The outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// A frame drawn through the `wgpu` renderer was read back, with the marker and the app's
    /// own frame in it.
    Passed,
    /// No `wgpu` renderer is attached to the window.
    NoRenderer,
    /// The screenshot did not come back within [`READBACK_WAIT`].
    NotReadBack,
    /// The frame came back without the marker.
    NoMarker,
    /// The frame came back with the marker but without the app's own frame: the app drew
    /// nothing, or not its shell.
    NoAppFrame,
    /// No verdict within [`DEADLINE`]: the watchdog ended the process.
    TimedOut,
}

impl Verdict {
    /// The verdict as text written in the source (ARC-081).
    pub const fn name(self) -> StaticText {
        match self {
            Self::Passed => text!("app_frame_read_back"),
            Self::NoRenderer => text!("no_renderer"),
            Self::NotReadBack => text!("not_read_back"),
            Self::NoMarker => text!("no_marker"),
            Self::NoAppFrame => text!("no_app_frame"),
            Self::TimedOut => text!("timeout"),
        }
    }

    /// The exit code of the process with this verdict (the table in `main.rs`).
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::Passed => 0,
            Self::NoRenderer => 10,
            Self::NotReadBack => 11,
            Self::NoMarker => 12,
            Self::NoAppFrame => 13,
            Self::TimedOut => 14,
        }
    }
}

/// What the pixels read back showed besides the marker: numbers, never data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    /// The pixel at the marker's centre, if the image reaches it.
    pub pixel: Option<Color32>,
    /// The share of the pixels outside the marker with the active theme's canvas colour, in
    /// thousandths.
    pub canvas_permille: u64,
    /// How many colours other than the canvas colour appear outside the marker, as [`distinct`]
    /// counts them, up to [`COUNT_LIMIT`].
    pub colours: usize,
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

    /// Ends the process if no verdict exists after [`DEADLINE`]: logs the verdict `timeout`,
    /// calls `close_log` so that the record reaches the disk, and exits with its code.
    pub fn watch_deadline(&self, close_log: Box<dyn FnOnce() + Send>) {
        let verdict = Arc::clone(&self.verdict);
        let logger = self.logger.clone();
        // A watchdog that cannot start leaves the test without one; the test still decides.
        let _ = std::thread::Builder::new()
            .name(String::from("firecraft-self-test"))
            .spawn(move || {
                std::thread::sleep(DEADLINE);
                // Setting the verdict decides the race with a test that decides just now: only
                // the first verdict is logged and counts.
                if verdict.set(Verdict::TimedOut).is_ok() {
                    logger.log(record(Verdict::TimedOut, None, None, Evidence::default()));
                    close_log();
                    std::process::exit(i32::from(Verdict::TimedOut.exit_code()));
                }
            });
    }

    /// Called before every frame, painted or not.
    pub fn logic(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.verdict.get().is_some() {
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
                let (verdict, evidence) = judge(image, pixels_per_point, canvas);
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
        painter.rect_filled(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(MARKER_SIDE)),
            0.0,
            MARKER,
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
        if self.verdict.set(verdict).is_err() {
            return;
        }
        self.logger
            .log(record(verdict, Some(self.painted), adapter, evidence));
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

/// The record of a verdict: `self-test finished frames=… renderer=wgpu backend=… device=…
/// result=…`, then on a pass the evidence of the app's frame, and on a failure the colour found
/// where the marker should be. Numbers and words written in the source only (ARC-081).
fn record(
    verdict: Verdict,
    frames: Option<u32>,
    adapter: Option<(StaticText, StaticText)>,
    evidence: Evidence,
) -> Record {
    let level = if verdict == Verdict::Passed {
        Level::Info
    } else {
        Level::Error
    };
    let mut record = Record::new(level, text!("self-test finished"));
    if let Some(frames) = frames {
        record = record.with_fact(text!("frames"), u64::from(frames));
    }
    record = record.with_fact(text!("renderer"), text!("wgpu"));
    if let Some((backend, device)) = adapter {
        record = record
            .with_fact(text!("backend"), backend)
            .with_fact(text!("device"), device);
    }
    if matches!(verdict, Verdict::Passed | Verdict::NoAppFrame) {
        record = record
            .with_fact(text!("canvas_permille"), evidence.canvas_permille)
            .with_fact(
                text!("colours_off_canvas"),
                u64::try_from(evidence.colours).unwrap_or(u64::MAX),
            );
    }
    if let Some(pixel) = evidence.pixel.filter(|_| verdict == Verdict::NoMarker) {
        // The colour that came back instead of the marker.
        let [red, green, blue, _] = pixel.to_array();
        record = record
            .with_fact(text!("red"), u64::from(red))
            .with_fact(text!("green"), u64::from(green))
            .with_fact(text!("blue"), u64::from(blue));
    }
    record.with_fact(text!("result"), verdict.name())
}

/// Asks for one more painted frame of the hidden window.
fn paint_next(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
    ctx.request_repaint();
}

/// The verdict on a screenshot taken at `pixels_per_point` of an app whose theme paints its
/// canvas in `canvas`, with what it rests on.
fn judge(image: &ColorImage, pixels_per_point: f32, canvas: Color32) -> (Verdict, Evidence) {
    let pixel = marker_pixel(image, pixels_per_point);
    let (canvas_permille, colours) = app_frame(image, pixels_per_point, canvas);
    let evidence = Evidence {
        pixel,
        canvas_permille,
        colours,
    };
    let verdict = if !pixel.is_some_and(is_marker) {
        Verdict::NoMarker
    } else if canvas_permille < MIN_CANVAS_PERMILLE || colours < MIN_COLOURS {
        Verdict::NoAppFrame
    } else {
        Verdict::Passed
    };
    (verdict, evidence)
}

/// The evidence of the app's own frame in a screenshot taken at `pixels_per_point`, looking only
/// outside the marker's square: the share of the pixels with the colour `canvas` (within
/// [`TOLERANCE`]), in thousandths, and how many other colours appear, as [`distinct`] counts the
/// first [`MAX_SEEN`] exact ones.
fn app_frame(image: &ColorImage, pixels_per_point: f32, canvas: Color32) -> (u64, usize) {
    // The marker's square and one pixel more, for the edge its anti-aliasing blends.
    let side = (MARKER_SIDE * pixels_per_point).ceil() + 1.0;
    let side = if (0.0..=65_536.0).contains(&side) {
        // In range and whole, so the conversion is exact.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "checked to be a whole number from 0 to 65536 above"
        )]
        let side = side as usize;
        side
    } else {
        image.width().max(image.height())
    };
    let mut seen: BTreeSet<[u8; 3]> = BTreeSet::new();
    let (mut outside, mut on_canvas) = (0_u64, 0_u64);
    let rows = image.pixels().chunks(image.width().max(1));
    for (y, row) in rows.enumerate() {
        for (x, pixel) in row.iter().enumerate() {
            if x < side && y < side {
                continue;
            }
            outside = outside.saturating_add(1);
            if near(*pixel, canvas) {
                on_canvas = on_canvas.saturating_add(1);
            } else if seen.len() < MAX_SEEN {
                let [red, green, blue, _] = pixel.to_array();
                seen.insert([red, green, blue]);
            }
        }
    }
    let permille = on_canvas
        .saturating_mul(1000)
        .checked_div(outside)
        .unwrap_or(0);
    (permille, distinct(&seen))
}

/// How many of `colours` differ from each other by more than [`TOLERANCE`] on some channel,
/// counted up to [`COUNT_LIMIT`]: a colour counts only when it is not near one counted before.
/// Dithering moves a flat colour by at most one step either way, so any two shades it makes of
/// one colour are within [`TOLERANCE`] of each other, and a flat fill counts once.
fn distinct(colours: &BTreeSet<[u8; 3]>) -> usize {
    let mut counted: Vec<Color32> = Vec::new();
    for &[red, green, blue] in colours {
        if counted.len() >= COUNT_LIMIT {
            break;
        }
        let colour = Color32::from_rgb(red, green, blue);
        if !counted.iter().any(|known| near(colour, *known)) {
            counted.push(colour);
        }
    }
    counted.len()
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
    near(pixel, MARKER)
}

/// Whether `pixel` is the colour `wanted`, within [`TOLERANCE`] on each channel.
fn near(pixel: Color32, wanted: Color32) -> bool {
    let [red, green, blue, _] = pixel.to_array();
    let [want_red, want_green, want_blue, _] = wanted.to_array();
    [(red, want_red), (green, want_green), (blue, want_blue)]
        .iter()
        .all(|(found, wanted)| found.abs_diff(*wanted) <= TOLERANCE)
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

#[cfg(test)]
mod tests {
    use super::{
        BTreeSet, COUNT_LIMIT, Color32, ColorImage, Evidence, MARKER, MIN_CANVAS_PERMILLE,
        MIN_COLOURS, Verdict, app_frame, distinct, is_marker, judge, marker_pixel, record,
    };
    use firecraft_model::text;
    use firecraft_testkit::covers;
    use firecraft_ui::tokens::color::{DARK, LIGHT};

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

    /// A frame of the app as the shell draws it, in miniature (200 pixels square): a canvas below
    /// a surface bar, with a border, the shades of anti-aliased text (51 greys, four steps apart)
    /// and the accent on the canvas, and the marker in the corner.
    fn app(canvas: Color32, marker: usize) -> ColorImage {
        let mut image = shot(200, canvas, 0);
        for y in 0..25 {
            for x in 0..200 {
                image[(x, y)] = DARK.surface;
            }
        }
        for x in 0..200 {
            image[(x, 25)] = DARK.border;
        }
        for (x, shade) in (100..).zip((40..=240).step_by(4)) {
            image[(x, 100)] = Color32::from_rgb(shade, shade, shade);
        }
        image[(100, 102)] = DARK.accent;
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
        // The verdict rests on that pixel first.
        let (verdict, evidence) = judge(&app(DARK.canvas, 32), 2.0, DARK.canvas);
        assert_eq!((verdict, evidence.pixel), (Verdict::Passed, Some(MARKER)));
        let (verdict, evidence) = judge(&app(DARK.canvas, 0), 2.0, DARK.canvas);
        assert_eq!(
            (verdict, evidence.pixel),
            (Verdict::NoMarker, Some(DARK.surface))
        );
        assert_eq!(
            judge(&shot(4, MARKER, 4), 1.0, DARK.canvas).0,
            Verdict::NoMarker
        );
        // An image too small to hold the marker's centre has no pixel there.
        assert_eq!(marker_pixel(&shot(4, MARKER, 4), 1.0), None);
        assert_eq!(marker_pixel(&shot(200, MARKER, 200), f32::NAN), None);
    }

    #[test]
    fn the_marker_alone_does_not_pass_without_the_apps_own_frame() {
        covers!("PRD-002");
        // A window the app drew nothing into holds the clear
        // colour and the marker the test painted itself.
        let clear = Color32::from_rgba_unmultiplied(12, 12, 12, 180);
        let (verdict, evidence) = judge(&shot(200, clear, 32), 2.0, DARK.canvas);
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert_eq!((evidence.canvas_permille, evidence.colours), (0, 1));
        // A frame in the canvas colour only, with nothing drawn on it, is not the shell either.
        let (verdict, evidence) = judge(&shot(200, DARK.canvas, 32), 2.0, DARK.canvas);
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert_eq!((evidence.canvas_permille, evidence.colours), (1000, 0));
        // The shell drawn in the other theme's canvas is not the active theme's frame.
        let (verdict, _) = judge(&app(LIGHT.canvas, 32), 2.0, DARK.canvas);
        assert_eq!(verdict, Verdict::NoAppFrame);
        // The light theme's frame passes when the light theme is active.
        let (verdict, evidence) = judge(&app(LIGHT.canvas, 32), 2.0, LIGHT.canvas);
        assert_eq!(verdict, Verdict::Passed, "{evidence:?}");
        assert!(evidence.canvas_permille >= MIN_CANVAS_PERMILLE);
        assert!(evidence.colours >= MIN_COLOURS, "{evidence:?}");
    }

    /// `colour` moved by at most one step on each channel, as dithering moves it: the `pattern`th
    /// of the 27 combinations of -1, 0 and +1 on the three channels.
    fn dithered(colour: Color32, pattern: usize) -> Color32 {
        let [red, green, blue, _] = colour.to_array();
        let step = |value: u8, digit: usize| match digit % 3 {
            0 => value.saturating_sub(1),
            1 => value,
            _ => value.saturating_add(1),
        };
        Color32::from_rgb(
            step(red, pattern),
            step(green, pattern / 3),
            step(blue, pattern / 9),
        )
    }

    /// `image` with every pixel outside the marker's colour dithered, the pixels in turn taking
    /// each of the 27 patterns.
    fn dither_all(mut image: ColorImage) -> ColorImage {
        for (index, pixel) in image.pixels_mut().iter_mut().enumerate() {
            if *pixel != MARKER {
                *pixel = dithered(*pixel, index % 27);
            }
        }
        image
    }

    /// The exact colours `image` holds outside the marker.
    fn exact_colours(image: &ColorImage) -> usize {
        let colours: BTreeSet<[u8; 3]> = image
            .pixels()
            .iter()
            .filter(|pixel| **pixel != MARKER)
            .map(|pixel| {
                let [red, green, blue, _] = pixel.to_array();
                [red, green, blue]
            })
            .collect();
        colours.len()
    }

    #[test]
    fn dithering_of_flat_colours_does_not_count_as_the_shells_colours() {
        covers!("PRD-002");
        // The canvas colour alone, dithered: every shade is within the tolerance of the canvas
        // colour, so none counts, though the frame holds 27 exact colours.
        let flat = dither_all(shot(200, DARK.canvas, 32));
        assert_eq!(exact_colours(&flat), 27);
        let (verdict, evidence) = judge(&flat, 2.0, DARK.canvas);
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert_eq!((evidence.canvas_permille, evidence.colours), (1000, 0));
        // The canvas and one surface, both dithered: more exact colours than the minimum, yet
        // one colour besides the canvas.
        let mut two = shot(200, DARK.canvas, 32);
        for y in 100..200 {
            for x in 0..200 {
                two[(x, y)] = DARK.surface;
            }
        }
        let two = dither_all(two);
        assert!(
            exact_colours(&two) >= MIN_COLOURS,
            "{}",
            exact_colours(&two)
        );
        let (verdict, evidence) = judge(&two, 2.0, DARK.canvas);
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert!(
            evidence.canvas_permille >= MIN_CANVAS_PERMILLE,
            "{evidence:?}"
        );
        assert_eq!(evidence.colours, 1);
        // The shell's regions, border, text and accent count, dithered or not.
        for frame in [app(DARK.canvas, 32), dither_all(app(DARK.canvas, 32))] {
            let (verdict, evidence) = judge(&frame, 2.0, DARK.canvas);
            assert_eq!(verdict, Verdict::Passed, "{evidence:?}");
            assert!(evidence.colours >= MIN_COLOURS, "{evidence:?}");
        }
    }

    #[test]
    fn colours_closer_than_the_tolerance_count_once_and_others_each() {
        covers!("PRD-002");
        let set = |colours: &[[u8; 3]]| colours.iter().copied().collect::<BTreeSet<_>>();
        // One colour and its dithered shades.
        assert_eq!(
            distinct(&set(&[[50, 50, 50], [49, 51, 50], [51, 49, 51]])),
            1
        );
        // Three steps apart on one channel is another colour.
        assert_eq!(
            distinct(&set(&[[50, 50, 50], [53, 50, 50], [50, 50, 47]])),
            3
        );
        // A ramp of anti-aliased shades counts every shade at least the tolerance apart.
        let ramp: Vec<[u8; 3]> = (0..=255).step_by(3).map(|v| [v, v, v]).collect();
        assert_eq!(distinct(&set(&ramp)), ramp.len());
        // The count stops at its limit.
        let many: Vec<[u8; 3]> = (0..=255)
            .step_by(3)
            .flat_map(|r| (0..=255).step_by(3).map(move |g| [r, g, 0]))
            .collect();
        assert_eq!(distinct(&set(&many)), COUNT_LIMIT);
        assert_eq!(distinct(&BTreeSet::new()), 0);
    }

    #[test]
    fn the_marker_is_left_out_of_the_evidence_of_the_apps_frame() {
        covers!("PRD-002");
        // The marker's square (16 points, and its edge) is not counted: only the background is,
        // and it is the canvas colour, not another.
        let (permille, colours) = app_frame(&shot(40, Color32::BLACK, 17), 1.0, Color32::BLACK);
        assert_eq!((permille, colours), (1000, 0));
        // Beyond its square, a colour is the app's, even the marker's own.
        let (permille, colours) = app_frame(&shot(40, Color32::BLACK, 40), 1.0, Color32::BLACK);
        assert_eq!((permille, colours), (0, 1));
        // At a larger scale the marker covers more pixels, and still none of them count.
        let (permille, colours) = app_frame(&shot(100, DARK.canvas, 48), 3.0, DARK.canvas);
        assert_eq!((permille, colours), (1000, 0));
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

    #[test]
    fn each_verdict_has_its_own_word_and_exit_code() {
        covers!("PRD-002");
        let all = [
            Verdict::Passed,
            Verdict::NoRenderer,
            Verdict::NotReadBack,
            Verdict::NoMarker,
            Verdict::NoAppFrame,
            Verdict::TimedOut,
        ];
        let words: Vec<String> = all.iter().map(|v| v.name().as_str().to_owned()).collect();
        assert_eq!(
            words,
            [
                "app_frame_read_back",
                "no_renderer",
                "not_read_back",
                "no_marker",
                "no_app_frame",
                "timeout"
            ]
        );
        let codes: Vec<u8> = all.iter().map(|v| v.exit_code()).collect();
        assert_eq!(codes, [0, 10, 11, 12, 13, 14]);
        // None of them is a code the app uses for anything else (1, 2, 69, 101).
        assert!(codes.iter().all(|code| ![1, 2, 69, 101].contains(code)));
    }

    #[test]
    fn the_record_names_the_adapter_and_the_evidence_in_words_and_numbers() {
        covers!("PRD-002");
        let evidence = Evidence {
            pixel: Some(MARKER),
            canvas_permille: 612,
            colours: 310,
        };
        let adapter = Some((text!("dx12"), text!("software")));
        assert_eq!(
            record(Verdict::Passed, Some(6), adapter, evidence).to_string(),
            "INFO self-test finished frames=6 renderer=wgpu backend=dx12 device=software \
             canvas_permille=612 colours_off_canvas=310 result=app_frame_read_back"
        );
        let missing = Evidence {
            pixel: Some(Color32::from_rgb(1, 2, 3)),
            ..Evidence::default()
        };
        assert_eq!(
            record(Verdict::NoMarker, Some(6), adapter, missing).to_string(),
            "ERROR self-test finished frames=6 renderer=wgpu backend=dx12 device=software red=1 \
             green=2 blue=3 result=no_marker"
        );
        assert_eq!(
            record(Verdict::TimedOut, None, None, Evidence::default()).to_string(),
            "ERROR self-test finished renderer=wgpu result=timeout"
        );
    }
}
