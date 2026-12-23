//! What the self-test looks for in the pixels of a frame that was read back from the graphics
//! adapter: the marker it painted, and the app's own drawing.

use std::collections::BTreeSet;

use firecraft_ui_core::tokens::color::Color;

use crate::self_test::Verdict;

/// Red, green and blue.
pub type Rgb = [u8; 3];

/// `color` without its opacity.
#[must_use]
pub const fn rgb(color: Color) -> Rgb {
    [color.r(), color.g(), color.b()]
}

/// A frame read back: its rows from the top, each `width` pixels of red, green, blue and alpha.
#[derive(Clone, Copy, Debug)]
pub struct Shot<'a> {
    pub width: usize,
    pub pixels: &'a [[u8; 4]],
}

/// The marker's colour: pure magenta, which no theme of the app uses.
pub const MARKER: Rgb = [255, 0, 255];

/// The side of the marker square, in points.
pub const MARKER_SIDE: f32 = 16.0;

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

/// What the pixels read back showed besides the marker: numbers, never data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    /// The pixel at the marker's centre, if the image reaches it.
    pub pixel: Option<Rgb>,
    /// The share of the pixels outside the marker with the active theme's canvas colour, in
    /// thousandths.
    pub canvas_permille: u64,
    /// How many colours other than the canvas colour appear outside the marker, as [`distinct`]
    /// counts them, up to [`COUNT_LIMIT`].
    pub colours: usize,
}

/// The verdict on a screenshot taken at `pixels_per_point` of an app whose theme paints its
/// canvas in `canvas`, with what it rests on.
#[must_use]
pub fn judge(shot: &Shot<'_>, pixels_per_point: f32, canvas: Rgb) -> (Verdict, Evidence) {
    let pixel = marker_pixel(shot, pixels_per_point);
    let (canvas_permille, colours) = app_frame(shot, pixels_per_point, canvas);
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
fn app_frame(shot: &Shot<'_>, pixels_per_point: f32, canvas: Rgb) -> (u64, usize) {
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
        // Everything: a scale that is no number leaves nothing to count.
        usize::MAX
    };
    let mut seen: BTreeSet<Rgb> = BTreeSet::new();
    let (mut outside, mut on_canvas) = (0_u64, 0_u64);
    let rows = shot.pixels.chunks(shot.width.max(1));
    for (y, row) in rows.enumerate() {
        for (x, pixel) in row.iter().enumerate() {
            if x < side && y < side {
                continue;
            }
            outside = outside.saturating_add(1);
            let [red, green, blue, _] = *pixel;
            if near([red, green, blue], canvas) {
                on_canvas = on_canvas.saturating_add(1);
            } else if seen.len() < MAX_SEEN {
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
fn distinct(colours: &BTreeSet<Rgb>) -> usize {
    let mut counted: Vec<Rgb> = Vec::new();
    for &colour in colours {
        if counted.len() >= COUNT_LIMIT {
            break;
        }
        if !counted.iter().any(|known| near(colour, *known)) {
            counted.push(colour);
        }
    }
    counted.len()
}

/// The pixel at the centre of the marker in a screenshot taken at `pixels_per_point`, if the
/// image reaches that far.
fn marker_pixel(shot: &Shot<'_>, pixels_per_point: f32) -> Option<Rgb> {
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
    if at >= shot.width {
        return None;
    }
    let index = at.checked_mul(shot.width)?.checked_add(at)?;
    let [red, green, blue, _] = shot.pixels.get(index).copied()?;
    Some([red, green, blue])
}

/// Whether `pixel` is the marker's colour, within [`TOLERANCE`].
fn is_marker(pixel: Rgb) -> bool {
    near(pixel, MARKER)
}

/// Whether `pixel` is the colour `wanted`, within [`TOLERANCE`] on each channel.
fn near(pixel: Rgb, wanted: Rgb) -> bool {
    pixel
        .iter()
        .zip(wanted)
        .all(|(found, wanted)| found.abs_diff(wanted) <= TOLERANCE)
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: offsets into a small picture"
)]
mod tests {
    use super::{
        COUNT_LIMIT, Evidence, MARKER, MIN_CANVAS_PERMILLE, MIN_COLOURS, Rgb, Shot, distinct,
        is_marker, rgb,
    };
    use crate::self_test::Verdict;
    use firecraft_testkit::covers;
    use firecraft_ui_core::tokens::color::{DARK, LIGHT};
    use std::collections::BTreeSet;

    /// A frame under construction.
    struct Image {
        width: usize,
        pixels: Vec<Rgb>,
    }

    impl Image {
        /// What `look` makes of the frame.
        fn seen<T>(&self, look: impl FnOnce(&Shot<'_>) -> T) -> T {
            let pixels: Vec<[u8; 4]> = self
                .pixels
                .iter()
                .map(|&[r, g, b]| [r, g, b, 255])
                .collect();
            look(&Shot {
                width: self.width,
                pixels: &pixels,
            })
        }
    }

    impl std::ops::IndexMut<(usize, usize)> for Image {
        fn index_mut(&mut self, (x, y): (usize, usize)) -> &mut Rgb {
            &mut self.pixels[y * self.width + x]
        }
    }

    impl std::ops::Index<(usize, usize)> for Image {
        type Output = Rgb;
        fn index(&self, (x, y): (usize, usize)) -> &Rgb {
            &self.pixels[y * self.width + x]
        }
    }

    fn judge(image: &Image, scale: f32, canvas: Rgb) -> (Verdict, Evidence) {
        image.seen(|shot| super::judge(shot, scale, canvas))
    }

    fn marker_pixel(image: &Image, scale: f32) -> Option<Rgb> {
        image.seen(|shot| super::marker_pixel(shot, scale))
    }

    fn app_frame(image: &Image, scale: f32, canvas: Rgb) -> (u64, usize) {
        image.seen(|shot| super::app_frame(shot, scale, canvas))
    }

    /// A screenshot of `side` by `side` pixels in `background`, with the marker painted over
    /// the first `marker` pixels of each side.
    fn shot(side: usize, background: Rgb, marker: usize) -> Image {
        let mut image = Image {
            width: side,
            pixels: vec![background; side * side],
        };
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
    fn app(canvas: Rgb, marker: usize) -> Image {
        let mut image = shot(200, canvas, 0);
        for y in 0..25 {
            for x in 0..200 {
                image[(x, y)] = rgb(DARK.surface);
            }
        }
        for x in 0..200 {
            image[(x, 25)] = rgb(DARK.border);
        }
        for (x, shade) in (100..).zip((40..=240).step_by(4)) {
            image[(x, 100)] = [shade, shade, shade];
        }
        image[(100, 102)] = rgb(DARK.accent);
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
        let dark = [27, 27, 27];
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
        let (verdict, evidence) = judge(&app(rgb(DARK.canvas), 32), 2.0, rgb(DARK.canvas));
        assert_eq!((verdict, evidence.pixel), (Verdict::Passed, Some(MARKER)));
        let (verdict, evidence) = judge(&app(rgb(DARK.canvas), 0), 2.0, rgb(DARK.canvas));
        assert_eq!(
            (verdict, evidence.pixel),
            (Verdict::NoMarker, Some(rgb(DARK.surface)))
        );
        assert_eq!(
            judge(&shot(4, MARKER, 4), 1.0, rgb(DARK.canvas)).0,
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
        let clear = [8, 8, 8];
        let (verdict, evidence) = judge(&shot(200, clear, 32), 2.0, rgb(DARK.canvas));
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert_eq!((evidence.canvas_permille, evidence.colours), (0, 1));
        // A frame in the canvas colour only, with nothing drawn on it, is not the shell either.
        let (verdict, evidence) = judge(&shot(200, rgb(DARK.canvas), 32), 2.0, rgb(DARK.canvas));
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert_eq!((evidence.canvas_permille, evidence.colours), (1000, 0));
        // The shell drawn in the other theme's canvas is not the active theme's frame.
        let (verdict, _) = judge(&app(rgb(LIGHT.canvas), 32), 2.0, rgb(DARK.canvas));
        assert_eq!(verdict, Verdict::NoAppFrame);
        // The light theme's frame passes when the light theme is active.
        let (verdict, evidence) = judge(&app(rgb(LIGHT.canvas), 32), 2.0, rgb(LIGHT.canvas));
        assert_eq!(verdict, Verdict::Passed, "{evidence:?}");
        assert!(evidence.canvas_permille >= MIN_CANVAS_PERMILLE);
        assert!(evidence.colours >= MIN_COLOURS, "{evidence:?}");
    }

    /// `colour` moved by at most one step on each channel, as dithering moves it: the `pattern`th
    /// of the 27 combinations of -1, 0 and +1 on the three channels.
    fn dithered(colour: Rgb, pattern: usize) -> Rgb {
        let [red, green, blue] = colour;
        let step = |value: u8, digit: usize| match digit % 3 {
            0 => value.saturating_sub(1),
            1 => value,
            _ => value.saturating_add(1),
        };
        [
            step(red, pattern),
            step(green, pattern / 3),
            step(blue, pattern / 9),
        ]
    }

    /// `image` with every pixel outside the marker's colour dithered, the pixels in turn taking
    /// each of the 27 patterns.
    fn dither_all(mut image: Image) -> Image {
        for (index, pixel) in image.pixels.iter_mut().enumerate() {
            if *pixel != MARKER {
                *pixel = dithered(*pixel, index % 27);
            }
        }
        image
    }

    /// The exact colours `image` holds outside the marker.
    fn exact_colours(image: &Image) -> usize {
        let colours: BTreeSet<Rgb> = image
            .pixels
            .iter()
            .filter(|pixel| **pixel != MARKER)
            .copied()
            .collect();
        colours.len()
    }

    #[test]
    fn dithering_of_flat_colours_does_not_count_as_the_shells_colours() {
        covers!("PRD-002");
        // The canvas colour alone, dithered: every shade is within the tolerance of the canvas
        // colour, so none counts, though the frame holds 27 exact colours.
        let flat = dither_all(shot(200, rgb(DARK.canvas), 32));
        assert_eq!(exact_colours(&flat), 27);
        let (verdict, evidence) = judge(&flat, 2.0, rgb(DARK.canvas));
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert_eq!((evidence.canvas_permille, evidence.colours), (1000, 0));
        // The canvas and one surface, both dithered: more exact colours than the minimum, yet
        // one colour besides the canvas.
        let mut two = shot(200, rgb(DARK.canvas), 32);
        for y in 100..200 {
            for x in 0..200 {
                two[(x, y)] = rgb(DARK.surface);
            }
        }
        let two = dither_all(two);
        assert!(
            exact_colours(&two) >= MIN_COLOURS,
            "{}",
            exact_colours(&two)
        );
        let (verdict, evidence) = judge(&two, 2.0, rgb(DARK.canvas));
        assert_eq!(verdict, Verdict::NoAppFrame);
        assert!(
            evidence.canvas_permille >= MIN_CANVAS_PERMILLE,
            "{evidence:?}"
        );
        assert_eq!(evidence.colours, 1);
        // The shell's regions, border, text and accent count, dithered or not.
        for frame in [
            app(rgb(DARK.canvas), 32),
            dither_all(app(rgb(DARK.canvas), 32)),
        ] {
            let (verdict, evidence) = judge(&frame, 2.0, rgb(DARK.canvas));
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
        let (permille, colours) = app_frame(&shot(40, [0, 0, 0], 17), 1.0, [0, 0, 0]);
        assert_eq!((permille, colours), (1000, 0));
        // Beyond its square, a colour is the app's, even the marker's own.
        let (permille, colours) = app_frame(&shot(40, [0, 0, 0], 40), 1.0, [0, 0, 0]);
        assert_eq!((permille, colours), (0, 1));
        // At a larger scale the marker covers more pixels, and still none of them count.
        let (permille, colours) =
            app_frame(&shot(100, rgb(DARK.canvas), 48), 3.0, rgb(DARK.canvas));
        assert_eq!((permille, colours), (1000, 0));
    }

    #[test]
    fn dithering_is_tolerated_and_other_colours_are_not() {
        covers!("PRD-002");
        assert!(is_marker(MARKER));
        assert!(is_marker([253, 2, 254]));
        for other in [
            [252, 0, 255],
            [255, 3, 255],
            [255, 0, 0],
            [255, 255, 255],
            [0, 0, 0],
        ] {
            assert!(!is_marker(other), "{other:?}");
        }
    }
}
