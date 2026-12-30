//! A software renderer for pictures of the GPUI interface.
//!
//! GPUI draws a window's scene (rectangles, shadows, glyphs) on a graphics adapter, and its own
//! renderer for tests asks for one too. A machine that runs the tests may have none, and two
//! adapters differ in the last bits. This renderer draws the same scene on the CPU, on one
//! thread, with the shapes the toolkit's shaders draw: anti-aliased rounded rectangles with
//! borders, blurred shadows, and sprites from the atlas, blended in gamma space.
//!
//! It uses addition, multiplication, division and square roots, which IEEE 754 defines exactly;
//! the exponential function a blur needs is computed here from those. So the same scene gives
//! the same pixels on every machine, in every process and on every thread. What lies before it
//! is the toolkit's: layout, and the text system, which shapes and rasterizes glyphs on the CPU
//! from the embedded fonts alone.
//!
//! What the components do not draw is refused rather than drawn wrong: paths, dashed borders,
//! gradients, pictures, wavy underlines, transformed sprites and native views. A component that
//! needs one of them adds it here first.
//!
//! While it draws it measures how well each glyph, icon and outline can be told from what lies
//! under it, for the check of [`contrast`](super::contrast).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use firecraft_ui_core::tokens::color::Color as Shade;
use gpui::{
    AtlasBackend, AtlasInvalidationFlag, AtlasKey, AtlasState, AtlasTextureId, AtlasTextureKind,
    AtlasTile, Background, BorderStyle, Bounds, Corners, DevicePixels, FontId, Hsla, PlatformAtlas,
    PlatformHeadlessRenderer, Point, PolychromeSprite, PrimitiveBatch, Quad, Rgba, ScaledPixels,
    Scene, Shadow, Size, TileId, TransformationMatrix, Underline, get_gamma_correction_ratios,
};
use image::RgbaImage;

use super::contrast::{Blind, Kind, Seen, Sort};

/// The most physical pixels that a line is wide.
const THICKEST: f32 = 8.0;

/// The gamma and the contrast the toolkit's own renderer corrects glyph coverage with.
const TEXT_GAMMA: f32 = 1.8;
const TEXT_CONTRAST: f32 = 1.0;

/// The atlas of a window that is drawn here: each tile keeps its own pixels.
pub(super) struct Atlas {
    state: Mutex<AtlasState<Tiles>>,
    invalidated: AtlasInvalidationFlag,
}

#[derive(Default)]
struct Tiles {
    next: u32,
    bytes: HashMap<AtlasTextureId, (usize, Vec<u8>)>,
    /// The font of those that hold a glyph; the others hold a vector picture.
    fonts: HashMap<AtlasTextureId, FontId>,
}

impl Default for Atlas {
    fn default() -> Self {
        let state = AtlasState::<Tiles>::default();
        let invalidated = state.glyphs_invalidated_flag();
        Self {
            state: Mutex::new(state),
            invalidated,
        }
    }
}

impl Atlas {
    fn lock(&self) -> std::sync::MutexGuard<'_, AtlasState<Tiles>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl AtlasBackend for Tiles {
    fn insert(
        &mut self,
        kind: AtlasTextureKind,
        _is_image: bool,
        size: Size<DevicePixels>,
        bytes: &[u8],
    ) -> gpui::Result<AtlasTile> {
        self.next = self.next.saturating_add(1);
        let texture_id = AtlasTextureId {
            index: self.next,
            kind,
        };
        let width = usize::try_from(size.width.0).unwrap_or(0);
        self.bytes.insert(texture_id, (width, bytes.to_vec()));
        Ok(AtlasTile {
            texture_id,
            tile_id: TileId(self.next),
            padding: 0,
            bounds: Bounds {
                origin: Point::default(),
                size,
            },
        })
    }

    fn remove(&mut self, tile: AtlasTile) {
        self.bytes.remove(&tile.texture_id);
        self.fonts.remove(&tile.texture_id);
    }

    fn texture_bytes(&self, texture: AtlasTextureId) -> usize {
        self.bytes.get(&texture).map_or(0, |(_, bytes)| bytes.len())
    }
}

impl PlatformAtlas for Atlas {
    fn get_or_insert_with<'a>(
        &self,
        key: AtlasKey,
        build: &mut dyn FnMut() -> gpui::Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> gpui::Result<Option<AtlasTile>> {
        let font = match &key {
            AtlasKey::Glyph(glyph) => Some(glyph.font_id),
            _ => None,
        };
        let mut state = self.lock();
        let tile = state.get_or_insert_with(key, build)?;
        if let (Some(tile), Some(font)) = (&tile, font) {
            state.backend.fonts.insert(tile.texture_id, font);
        }
        Ok(tile)
    }

    fn remove(&self, key: &AtlasKey) {
        self.lock().remove(key);
    }

    fn remove_where(&self, predicate: &mut dyn FnMut(&AtlasKey) -> bool) {
        self.lock().remove_where(predicate);
    }

    fn texture_bytes(&self, texture: AtlasTextureId) -> usize {
        self.lock().texture_bytes(texture)
    }

    fn take_glyphs_invalidated(&self) -> bool {
        self.invalidated.take()
    }

    fn contains(&self, key: &AtlasKey) -> bool {
        self.lock().contains(key)
    }
}

/// Draws scenes on the CPU. See the module documentation.
#[derive(Default)]
pub(super) struct CpuRenderer {
    atlas: Arc<Atlas>,
    seen: Rc<RefCell<Seen>>,
}

impl CpuRenderer {
    /// One that leaves in `seen` what it measured of the last picture.
    pub(super) fn telling(seen: Rc<RefCell<Seen>>) -> Self {
        Self {
            seen,
            ..Self::default()
        }
    }
}

impl PlatformHeadlessRenderer for CpuRenderer {
    fn render_scene_to_image(
        &mut self,
        scene: &Scene,
        size: Size<DevicePixels>,
    ) -> gpui::Result<RgbaImage> {
        let mut seen = self.seen.borrow_mut();
        draw(scene, size, &self.atlas, &mut seen)
            .map_err(|error| std::io::Error::other(error).into())
    }

    fn render_scene(&mut self, _scene: &Scene, _size: Size<DevicePixels>) -> gpui::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }
}

fn draw(
    scene: &Scene,
    size: Size<DevicePixels>,
    atlas: &Atlas,
    seen: &mut Seen,
) -> Result<RgbaImage, String> {
    seen.begin();
    let mut canvas = Canvas::new(size);
    let state = atlas.lock();
    let ratios = get_gamma_correction_ratios(TEXT_GAMMA);
    for batch in scene.batches() {
        match batch {
            PrimitiveBatch::Shadows(range) => {
                for shadow in scene.shadows.get(range).unwrap_or_default() {
                    if shadow.color.a > 0.0 {
                        seen.skip(Blind::Shadow, Frame::new(shadow.shape_bounds).edges());
                    }
                    canvas.shadow(shadow);
                }
            }
            PrimitiveBatch::Quads(range) => {
                for quad in scene.quads.get(range).unwrap_or_default() {
                    canvas.measure_outline(quad, seen);
                    canvas.quad(quad)?;
                }
            }
            PrimitiveBatch::Underlines(range) => {
                for line in scene.underlines.get(range).unwrap_or_default() {
                    if line.wavy.as_bool() {
                        return refuse("a wavy underline");
                    }
                    canvas.measure_underline(line, seen);
                    canvas.fill(
                        line.bounds,
                        line.content_mask.bounds,
                        &Corners::default(),
                        premultiplied(line.color),
                    );
                }
            }
            PrimitiveBatch::MonochromeSprites { range, .. } => {
                for sprite in scene.monochrome_sprites.get(range).unwrap_or_default() {
                    if sprite.transformation != TransformationMatrix::unit() {
                        return refuse("a transformed sprite");
                    }
                    let texture = &sprite.tile.texture_id;
                    if let Some((width, bytes)) = state.backend.bytes.get(texture) {
                        let kind = seen.kind_of(state.backend.fonts.get(texture).copied());
                        let clip = sprite.content_mask.bounds;
                        canvas.measure(
                            kind,
                            sprite.bounds,
                            clip,
                            sprite.color,
                            (*width, bytes),
                            seen,
                        );
                        canvas.glyph(
                            sprite.bounds,
                            sprite.content_mask.bounds,
                            sprite.color,
                            *width,
                            bytes,
                            ratios,
                        );
                    }
                }
            }
            PrimitiveBatch::PolychromeSprites { range, .. } => {
                for sprite in scene.polychrome_sprites.get(range).unwrap_or_default() {
                    if sprite.grayscale.as_bool() {
                        return refuse("a picture without its colors");
                    }
                    if let Some((width, bytes)) = state.backend.bytes.get(&sprite.tile.texture_id) {
                        seen.skip(Blind::Picture, Frame::new(sprite.bounds).edges());
                        canvas.picture(sprite, *width, bytes);
                    }
                }
            }
            PrimitiveBatch::SubpixelSprites { .. } => return refuse("subpixel text"),
            PrimitiveBatch::Paths(_) => return refuse("a path"),
            PrimitiveBatch::Surfaces(_) | PrimitiveBatch::NativeViews(_) => {
                return refuse("a native view");
            }
        }
    }
    canvas.into_image()
}

fn refuse<T>(what: &str) -> Result<T, String> {
    Err(format!("the software renderer does not draw {what}"))
}

type Color = [f32; 4];

/// A color with its channels multiplied by its opacity.
fn premultiplied(color: Hsla) -> Color {
    let Rgba { r, g, b, a } = color.to_rgb();
    [r * a, g * a, b * a, a]
}

fn solid(background: &Background) -> Result<Color, String> {
    background
        .as_solid()
        .map(premultiplied)
        .ok_or_else(|| String::from("the software renderer does not draw a gradient or a pattern"))
}

/// A color of the canvas as a screen is given it.
fn shade([r, g, b, _]: Color) -> Shade {
    // The cast saturates.
    let [r, g, b] = [r, g, b].map(|channel| (channel * 255.0).round() as u8);
    Shade::rgb(r, g, b)
}

fn scaled(color: Color, share: f32) -> Color {
    color.map(|channel| channel * share)
}

fn over(top: Color, bottom: Color) -> Color {
    let keep = 1.0 - top[3];
    let mut out = top;
    for (out, bottom) in out.iter_mut().zip(bottom) {
        *out += bottom * keep;
    }
    out
}

/// A rectangle by its edges, in physical pixels.
#[derive(Clone, Copy)]
struct Frame {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Frame {
    fn new(bounds: Bounds<ScaledPixels>) -> Self {
        let (left, top) = (bounds.origin.x.0, bounds.origin.y.0);
        Self {
            left,
            top,
            right: left + bounds.size.width.0,
            bottom: top + bounds.size.height.0,
        }
    }

    fn edges(self) -> [f32; 4] {
        [self.left, self.top, self.right, self.bottom]
    }

    /// How far `(x, y)` is outside the rectangle with these corner radii; negative inside.
    fn distance(&self, radii: &Corners<ScaledPixels>, x: f32, y: f32) -> f32 {
        let (half_width, half_height) = (
            (self.right - self.left) / 2.0,
            (self.bottom - self.top) / 2.0,
        );
        let (dx, dy) = (x - self.left - half_width, y - self.top - half_height);
        let radius = match (dx < 0.0, dy < 0.0) {
            (true, true) => radii.top_left,
            (true, false) => radii.bottom_left,
            (false, true) => radii.top_right,
            (false, false) => radii.bottom_right,
        }
        .0;
        let (px, py) = (
            dx.abs() - half_width + radius,
            dy.abs() - half_height + radius,
        );
        let (ox, oy) = (px.max(0.0), py.max(0.0));
        (ox * ox + oy * oy).sqrt() + px.max(py).min(0.0) - radius
    }
}

/// How much of a pixel lies inside an edge `distance` away from its center.
fn coverage(distance: f32) -> f32 {
    (0.5 - distance).clamp(0.0, 1.0)
}

/// What `at` gives between the four places around `u`, `v`, each by its share.
fn between(u: f32, v: f32, at: impl Fn(f32, f32) -> f32) -> f32 {
    let (left, top) = (u.floor(), v.floor());
    let (right, low) = (u - left, v - top);
    at(left, top) * (1.0 - right) * (1.0 - low)
        + at(left + 1.0, top) * right * (1.0 - low)
        + at(left, top + 1.0) * (1.0 - right) * low
        + at(left + 1.0, top + 1.0) * right * low
}

/// `e` to the power `x`, for `x` up to 0, from multiplications alone, so that it is the same
/// everywhere: (1 + x / 2^10) ^ 2^10.
fn exp(x: f32) -> f32 {
    let mut value = (1.0 + x / 1024.0).max(0.0);
    for _ in 0..10 {
        value *= value;
    }
    value
}

/// The share of a bell curve of width `sigma` around zero that lies below `x`.
fn below(x: f32, sigma: f32) -> f32 {
    let x = x / (sigma * core::f32::consts::SQRT_2);
    let a = x.abs();
    // Abramowitz and Stegun, 7.1.27: within 0.0005 of the error function.
    let d = 1.0 + (0.278_393 + (0.230_389 + (0.000_972 + 0.078_108 * a) * a) * a) * a;
    let square = d * d;
    let erf = 1.0 - 1.0 / (square * square);
    if x < 0.0 {
        (1.0 - erf) / 2.0
    } else {
        f32::midpoint(1.0, erf)
    }
}

/// How dark a blurred rounded rectangle is at `(x, y)`: the blur is exact across, and summed
/// over the rows the bell curve reaches down.
fn blurred(frame: Frame, radii: &Corners<ScaledPixels>, sigma: f32, x: f32, y: f32) -> f32 {
    const STEPS: u8 = 12;
    let reach = sigma * 3.0;
    let low = (y - reach).max(frame.top);
    let high = (y + reach).min(frame.bottom);
    if low >= high {
        return 0.0;
    }
    let step = (high - low) / f32::from(STEPS);
    let mut sum = 0.0;
    for index in 0..STEPS {
        let row = low + (f32::from(index) + 0.5) * step;
        let inset = |radius: f32, from_edge: f32| {
            let inside = (radius - from_edge).max(0.0);
            radius - (radius * radius - inside * inside).max(0.0).sqrt()
        };
        let (down, up) = (row - frame.top, frame.bottom - row);
        let left = frame.left + inset(radii.top_left.0, down).max(inset(radii.bottom_left.0, up));
        let right =
            frame.right - inset(radii.top_right.0, down).max(inset(radii.bottom_right.0, up));
        let across = below(right - x, sigma) - below(left - x, sigma);
        let away = (row - y) / sigma;
        sum += across.max(0.0) * exp(-away * away / 2.0);
    }
    // The height of a bell curve of area 1.
    (sum * step * 0.398_942_3 / sigma).clamp(0.0, 1.0)
}

/// Glyph coverage as the toolkit corrects it for a text color: thin strokes of light text on
/// dark are kept from looking heavy, and of dark text from looking faint.
fn corrected(sample: f32, color: &Rgba, ratios: [f32; 4]) -> f32 {
    let brightness = color.r * 0.30 + color.g * 0.59 + color.b * 0.11;
    let contrast = TEXT_CONTRAST * (4.0 * (0.75 - brightness)).clamp(0.0, 1.0);
    let sample = sample * (contrast + 1.0) / (sample * contrast + 1.0);
    let [a, b, c, d] = ratios;
    let correction = (a * brightness + b) * sample + (c * brightness + d);
    (sample + sample * (1.0 - sample) * correction).clamp(0.0, 1.0)
}

/// Premultiplied colors, one per pixel.
struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<Color>,
}

impl Canvas {
    fn new(size: Size<DevicePixels>) -> Self {
        let width = usize::try_from(size.width.0).unwrap_or(0);
        let height = usize::try_from(size.height.0).unwrap_or(0);
        Self {
            width,
            height,
            pixels: vec![[0.0; 4]; width.saturating_mul(height)],
        }
    }

    /// The columns and the rows of the pixels whose centers are inside both `frame`, which is
    /// `margin` pixels wider on each side, and `clip`.
    fn region(
        &self,
        frame: Frame,
        margin: f32,
        clip: Bounds<ScaledPixels>,
    ) -> (Range<usize>, Range<usize>) {
        let clip = Frame::new(clip);
        // The first pixel whose center is not before `edge`. The cast saturates.
        let first = |edge: f32, most: usize| ((edge - 0.5).ceil().max(0.0) as usize).min(most);
        let columns = first((frame.left - margin).max(clip.left), self.width)
            ..first((frame.right + margin).min(clip.right), self.width);
        let rows = first((frame.top - margin).max(clip.top), self.height)
            ..first((frame.bottom + margin).min(clip.bottom), self.height);
        (columns, rows)
    }

    /// Measures a glyph or an icon that is about to be drawn in `ink` against what is there. When
    /// it lies on several colors, such as at the end of a selection, the one it is told from
    /// worst counts, of those that lie under a quarter of its ink or more.
    fn measure(
        &self,
        kind: Kind,
        bounds: Bounds<ScaledPixels>,
        clip: Bounds<ScaledPixels>,
        ink: Hsla,
        (width, bytes): (usize, &[u8]),
        seen: &mut Seen,
    ) {
        let frame = Frame::new(bounds);
        let (columns, rows) = self.region(frame, 0.0, clip);
        let mut grounds: Vec<(Color, usize)> = Vec::new();
        let mut all = 0_usize;
        for y in rows {
            // The first pixel of this row in the shape of the glyph.
            let row = (y as f32 + 0.5 - frame.top).max(0.0) as usize;
            let column = (columns.start as f32 + 0.5 - frame.left).max(0.0) as usize;
            let shape = row.saturating_mul(width).saturating_add(column);
            let start = y.saturating_mul(self.width);
            let line = start.saturating_add(columns.start)..start.saturating_add(columns.end);
            let shape = bytes.get(shape..).unwrap_or_default();
            for (pixel, ink) in self.pixels.get(line).unwrap_or_default().iter().zip(shape) {
                let ink = usize::from(*ink);
                if ink == 0 {
                    continue;
                }
                all = all.saturating_add(ink);
                match grounds.iter_mut().find(|(ground, _)| ground == pixel) {
                    Some((_, count)) => *count = count.saturating_add(ink),
                    None => grounds.push((*pixel, ink)),
                }
            }
        }
        let alpha = ink.a;
        let ink = premultiplied(ink);
        let worst = grounds
            .iter()
            .filter(|(_, count)| count.saturating_mul(4) >= all)
            .map(|(ground, _)| {
                let (ink, ground) = (shade(over(ink, *ground)), shade(*ground));
                (seen.ratio(ink, ground), ink, ground)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((ratio, ink, ground)) = worst {
            let places = (frame.edges(), Frame::new(clip).edges());
            seen.note(kind, (ink, ground), ratio, alpha, places);
        } else if all > 0 {
            seen.skip(Blind::Grounds, frame.edges());
        }
    }

    /// Measures a line under a text as a glyph that is all ink.
    fn measure_underline(&self, line: &Underline, seen: &mut Seen) {
        let size = line.bounds.size;
        // The casts saturate.
        let [width, height] =
            [size.width.0, size.height.0].map(|side| (side.max(0.0).ceil() as usize).max(1));
        let ink = vec![u8::MAX; width.saturating_mul(height)];
        let clip = line.content_mask.bounds;
        let shape = (width, ink.as_slice());
        self.measure(Kind::Underline, line.bounds, clip, line.color, shape, seen);
    }

    /// Measures a part of an outline that is about to be drawn, against what is just outside of it.
    /// What lies inside may tell it apart in place of its line.
    ///
    /// The toolkit draws an outline as strips, one along each side: with round corners as the whole
    /// rectangle, clipped to the strip, and with square ones as a plain rectangle, clipped as well.
    /// What fills an outline comes before it, without a border: with round corners in strips too,
    /// which keep the corners, and the part between them as a plain rectangle.
    fn measure_outline(&self, quad: &Quad, seen: &mut Seen) {
        let frame = Frame::new(quad.bounds);
        let clip = Frame::new(quad.content_mask.bounds);
        let widths = &quad.border_widths;
        let widths = [widths.left, widths.top, widths.right, widths.bottom].map(|width| width.0);
        let touches = [
            clip.left <= frame.left,
            clip.top <= frame.top,
            clip.right >= frame.right,
            clip.bottom >= frame.bottom,
        ];
        let is_whole = widths.iter().all(|width| *width > 0.0);
        let (across, down) = (clip.right - clip.left, clip.bottom - clip.top);
        let is_thin = across.min(down) <= THICKEST;
        let is_large = (frame.right - frame.left).min(frame.bottom - frame.top) > THICKEST;
        let is_round = quad.corner_radii != Corners::default();
        let is_fill = !is_whole && is_large && (is_round || !is_thin);
        let is_in_sight = || {
            let (columns, rows) = self.region(frame, 0.0, quad.content_mask.bounds);
            !columns.is_empty() && !rows.is_empty()
        };
        let (line, width, sides) = if is_whole {
            (quad.border_color, widths, touches)
        } else {
            let Some(fill) = quad.background.as_solid() else {
                return;
            };
            if widths.iter().any(|width| *width > 0.0) {
                if quad.border_color.a > 0.0 && is_in_sight() {
                    seen.skip(Blind::Side, frame.edges());
                }
                return;
            }
            // A dot, or a bar that is no strip of anything larger.
            let is_mark = !is_large && (is_round || touches == [true; 4]);
            if is_mark {
                if fill.a > 0.0 && is_in_sight() {
                    seen.skip(Blind::Mark, frame.edges());
                }
                return;
            }
            if !(is_fill || (is_thin && !is_round)) {
                return;
            }
            if is_fill {
                (fill, widths, touches)
            } else {
                // The strips at the top and the bottom are as wide as the outline, corners included.
                let lies = across >= down;
                let sides = [
                    touches[0] && !lies,
                    touches[1] && lies && !touches[3],
                    touches[2] && !lies && !touches[0],
                    touches[3] && lies && !touches[1],
                ];
                (fill, [across.min(down); 4], sides)
            }
        };
        if line.a <= 0.0 {
            return;
        }
        let along = |from: f32, to: f32, least: f32, most: f32| {
            f32::midpoint(from, to).clamp(least.max(from), most.min(to).max(least.max(from)))
        };
        let x = along(frame.left, frame.right, clip.left, clip.right);
        let y = along(frame.top, frame.bottom, clip.top, clip.bottom);
        let points = [
            ((frame.left - 1.5, y), (frame.left + width[0] + 1.5, y)),
            ((x, frame.top - 1.5), (x, frame.top + width[1] + 1.5)),
            ((frame.right + 1.5, y), (frame.right - width[2] - 1.5, y)),
            ((x, frame.bottom + 1.5), (x, frame.bottom - width[3] - 1.5)),
        ];
        if is_fill && points.iter().all(|((x, y), _)| self.at(*x, *y).is_none()) {
            seen.sheet(frame.edges());
        }
        let alpha = line.a;
        let line = premultiplied(line);
        for (side, (outside, inside)) in points.into_iter().enumerate() {
            if sides.get(side) != Some(&true) {
                continue;
            }
            let Some(ground) = self.at(outside.0, outside.1) else {
                continue;
            };
            let filled = self.at(inside.0, inside.1).unwrap_or(ground);
            let (line, filled) = (shade(over(line, filled)), shade(filled));
            let ground = shade(ground);
            let ratio = seen.ratio(line, ground).max(seen.ratio(filled, ground));
            let sort = match (is_fill, is_whole) {
                (true, _) => Sort::Fill,
                (false, true) => Sort::Whole,
                (false, false) => Sort::Sides,
            };
            let place = frame.edges();
            seen.outline(side, sort, (line, ground), ratio, alpha, place);
        }
    }

    /// The pixel that `(x, y)` lies in, if the canvas has it.
    fn at(&self, x: f32, y: f32) -> Option<Color> {
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (column, row) = (x as usize, y as usize);
        if column >= self.width {
            return None;
        }
        let at = row.saturating_mul(self.width).saturating_add(column);
        self.pixels.get(at).copied()
    }

    /// Blends what `color` gives for each pixel whose center is inside both `frame`, which is
    /// `margin` pixels wider on each side, and `clip`.
    fn each(
        &mut self,
        frame: Frame,
        margin: f32,
        clip: Bounds<ScaledPixels>,
        mut color: impl FnMut(f32, f32) -> Color,
    ) {
        let (columns, rows) = self.region(frame, margin, clip);
        for y in rows {
            let start = y.saturating_mul(self.width);
            let line = start.saturating_add(columns.start)..start.saturating_add(columns.end);
            for (x, pixel) in columns
                .clone()
                .zip(self.pixels.get_mut(line).unwrap_or_default())
            {
                let source = color(x as f32 + 0.5, y as f32 + 0.5);
                if source[3] > 0.0 {
                    *pixel = over(source, *pixel);
                }
            }
        }
    }

    fn fill(
        &mut self,
        bounds: Bounds<ScaledPixels>,
        clip: Bounds<ScaledPixels>,
        radii: &Corners<ScaledPixels>,
        color: Color,
    ) {
        let frame = Frame::new(bounds);
        self.each(frame, 0.5, clip, |x, y| {
            scaled(color, coverage(frame.distance(radii, x, y)))
        });
    }

    fn quad(&mut self, quad: &Quad) -> Result<(), String> {
        let fill = solid(&quad.background)?;
        let edges = &quad.border_widths;
        let clip = quad.content_mask.bounds;
        if [edges.left, edges.top, edges.right, edges.bottom].map(|edge| edge.0) == [0.0; 4] {
            self.fill(quad.bounds, clip, &quad.corner_radii, fill);
            return Ok(());
        }
        if quad.border_style != BorderStyle::Solid {
            return refuse("a dashed border");
        }
        let border = over(premultiplied(quad.border_color), fill);
        let outer = Frame::new(quad.bounds);
        let inner = Frame {
            left: outer.left + edges.left.0,
            top: outer.top + edges.top.0,
            right: outer.right - edges.right.0,
            bottom: outer.bottom - edges.bottom.0,
        };
        let shrink = |radius: ScaledPixels, a: ScaledPixels, b: ScaledPixels| {
            ScaledPixels((radius.0 - a.0.max(b.0)).max(0.0))
        };
        let radii = quad.corner_radii;
        let inner_radii = Corners {
            top_left: shrink(radii.top_left, edges.top, edges.left),
            top_right: shrink(radii.top_right, edges.top, edges.right),
            bottom_right: shrink(radii.bottom_right, edges.bottom, edges.right),
            bottom_left: shrink(radii.bottom_left, edges.bottom, edges.left),
        };
        self.each(outer, 0.5, clip, |x, y| {
            let inside = coverage(inner.distance(&inner_radii, x, y));
            let mut color = scaled(border, 1.0 - inside);
            for (color, fill) in color.iter_mut().zip(fill) {
                *color += fill * inside;
            }
            scaled(color, coverage(outer.distance(&radii, x, y)))
        });
        Ok(())
    }

    fn shadow(&mut self, shadow: &Shadow) {
        let color = premultiplied(shadow.color);
        let shape = Frame::new(shadow.shape_bounds);
        let radii = shadow.shape_corner_radii;
        let sigma = shadow.blur_radius.0;
        let clip = shadow.content_mask.bounds;
        let darkness = move |x: f32, y: f32| {
            if sigma > 0.0 {
                blurred(shape, &radii, sigma, x, y)
            } else {
                coverage(shape.distance(&radii, x, y))
            }
        };
        if shadow.inset.as_bool() {
            let element = Frame::new(shadow.bounds);
            let corners = shadow.corner_radii;
            self.each(element, 0.5, clip, |x, y| {
                let inside = coverage(element.distance(&corners, x, y));
                scaled(color, (1.0 - darkness(x, y)) * inside)
            });
        } else {
            self.each(shape, sigma * 3.0 + 0.5, clip, |x, y| {
                scaled(color, darkness(x, y))
            });
        }
    }

    /// A glyph, or a vector picture in one color, sampled between the four nearest places. A glyph
    /// lies on whole pixels at its own size, where that is one sample; a vector picture is kept
    /// at twice the size it is drawn at.
    fn glyph(
        &mut self,
        bounds: Bounds<ScaledPixels>,
        clip: Bounds<ScaledPixels>,
        color: Hsla,
        width: usize,
        bytes: &[u8],
        ratios: [f32; 4],
    ) {
        let frame = Frame::new(bounds);
        let ink = color.to_rgb();
        let color = premultiplied(color);
        let height = bytes.len().checked_div(width).unwrap_or(0);
        let across = width as f32 / (frame.right - frame.left).max(1.0);
        let down = height as f32 / (frame.bottom - frame.top).max(1.0);
        let texel = |column: f32, row: f32| -> f32 {
            let column = (column.max(0.0) as usize).min(width.saturating_sub(1));
            let row = (row.max(0.0) as usize).min(height.saturating_sub(1));
            let at = row.saturating_mul(width).saturating_add(column);
            f32::from(bytes.get(at).copied().unwrap_or(0))
        };
        self.each(frame, 0.0, clip, |x, y| {
            let sample = between(
                (x - frame.left) * across - 0.5,
                (y - frame.top) * down - 0.5,
                texel,
            );
            if sample <= 0.0 {
                return [0.0; 4];
            }
            scaled(color, corrected(sample / 255.0, &ink, ratios))
        });
    }

    /// A picture, sampled between the four pixels nearest to each point as the toolkit does.
    fn picture(&mut self, sprite: &PolychromeSprite, width: usize, bytes: &[u8]) {
        let frame = Frame::new(sprite.bounds);
        let height = bytes
            .len()
            .checked_div(width.saturating_mul(4))
            .unwrap_or(0);
        let across = width as f32 / (frame.right - frame.left).max(1.0);
        let down = height as f32 / (frame.bottom - frame.top).max(1.0);
        let texel = |column: f32, row: f32| -> Color {
            let column = (column.max(0.0) as usize).min(width.saturating_sub(1));
            let row = (row.max(0.0) as usize).min(height.saturating_sub(1));
            let at = row
                .saturating_mul(width)
                .saturating_add(column)
                .saturating_mul(4);
            // The toolkit keeps a picture's channels as blue, green, red and alpha.
            let channel = |place: usize| {
                let sample = bytes.get(at.saturating_add(place)).copied().unwrap_or(0);
                f32::from(sample) / 255.0
            };
            let alpha = channel(3);
            [
                channel(2) * alpha,
                channel(1) * alpha,
                channel(0) * alpha,
                alpha,
            ]
        };
        self.each(frame, 0.0, sprite.content_mask.bounds, |x, y| {
            let (u, v) = (
                (x - frame.left) * across - 0.5,
                (y - frame.top) * down - 0.5,
            );
            let (left, top) = (u.floor(), v.floor());
            let (right, low) = (u - left, v - top);
            let mut sum = [0.0; 4];
            for (column, row, share) in [
                (left, top, (1.0 - right) * (1.0 - low)),
                (left + 1.0, top, right * (1.0 - low)),
                (left, top + 1.0, (1.0 - right) * low),
                (left + 1.0, top + 1.0, right * low),
            ] {
                for (total, part) in sum.iter_mut().zip(texel(column, row)) {
                    *total += part * share;
                }
            }
            let inside = coverage(frame.distance(&sprite.corner_radii, x, y));
            scaled(sum, sprite.opacity * inside)
        });
    }

    fn into_image(self) -> Result<RgbaImage, String> {
        let mut bytes = Vec::with_capacity(self.pixels.len().saturating_mul(4));
        for [r, g, b, a] in self.pixels {
            let straight = if a > 0.0 { 1.0 / a } else { 0.0 };
            for channel in [r * straight, g * straight, b * straight, a] {
                // The cast saturates.
                bytes.push((channel * 255.0).round() as u8);
            }
        }
        let width = u32::try_from(self.width).map_err(|error| error.to_string())?;
        let height = u32::try_from(self.height).map_err(|error| error.to_string())?;
        RgbaImage::from_raw(width, height, bytes)
            .ok_or_else(|| String::from("the image buffer has the wrong size"))
    }
}

#[cfg(test)]
mod tests {
    use super::{Blind, Canvas, Frame, Seen, below, blurred, coverage, exp};
    use gpui::{Bounds, Corners, DevicePixels, Quad, ScaledPixels, point, size};

    /// A mark kept at twice its size is drawn whole, not its first quarter.
    #[test]
    fn a_mark_kept_larger_than_it_is_drawn_is_scaled_down() {
        covers!(UI: "QA-065");
        let mut canvas = Canvas::new(size(DevicePixels(2), DevicePixels(2)));
        let place = Bounds {
            origin: point(ScaledPixels(0.0), ScaledPixels(0.0)),
            size: size(ScaledPixels(2.0), ScaledPixels(2.0)),
        };
        // Four by four, inked in its last quarter alone.
        let mut kept = [0_u8; 16];
        for at in [10, 11, 14, 15] {
            kept[at] = 255;
        }
        canvas.glyph(place, place, gpui::black(), 4, &kept, [0.0; 4]);
        let inked: Vec<bool> = canvas.pixels.iter().map(|pixel| pixel[3] > 0.5).collect();
        assert_eq!(inked, [false, false, false, true]);
    }

    /// A line along some of the sides, which the toolkit may hand over as one rectangle.
    #[test]
    fn a_border_along_some_sides_in_one_piece_is_told_as_not_measured() {
        covers!(UI: "UX-064", "QA-065");
        let place = Bounds {
            origin: point(ScaledPixels(10.0), ScaledPixels(10.0)),
            size: size(ScaledPixels(20.0), ScaledPixels(20.0)),
        };
        let canvas = Canvas::new(size(DevicePixels(40), DevicePixels(40)));
        for (ink, wanted) in [
            (gpui::black(), &[Blind::Side][..]),
            (gpui::transparent_black(), &[]),
        ] {
            let mut quad = Quad {
                bounds: place,
                border_color: ink,
                ..Quad::default()
            };
            quad.content_mask.bounds = place;
            quad.border_widths.bottom = ScaledPixels(1.0);
            let mut seen = Seen::default();
            canvas.measure_outline(&quad, &mut seen);
            assert_eq!(seen.blinds(), wanted);
        }
    }

    #[test]
    fn the_curves_are_close_to_the_real_ones() {
        covers!(UI: "QA-065");
        for step in 0..60_u8 {
            let x = -f32::from(step) / 10.0;
            assert!((exp(x) - x.exp()).abs() < 0.002, "{x}");
        }
        assert!((below(0.0, 3.0) - 0.5).abs() < 0.001);
        assert!((below(3.0, 3.0) - 0.8413).abs() < 0.001);
        assert!((below(-3.0, 3.0) - 0.1587).abs() < 0.001);
    }

    #[test]
    fn a_shadow_is_full_inside_half_at_an_edge_and_gone_far_away() {
        covers!(UI: "QA-065");
        let frame = Frame::new(Bounds {
            origin: point(ScaledPixels(100.0), ScaledPixels(100.0)),
            size: size(ScaledPixels(200.0), ScaledPixels(200.0)),
        });
        let radii = Corners::all(ScaledPixels(8.0));
        let at = |x: f32, y: f32| blurred(frame, &radii, 6.0, x, y);
        assert!(at(200.0, 200.0) > 0.98);
        assert!((at(100.0, 200.0) - 0.5).abs() < 0.02);
        assert!((at(200.0, 100.0) - 0.5).abs() < 0.03);
        assert!(at(70.0, 200.0) < 0.001);
        assert!((coverage(frame.distance(&radii, 100.0, 200.0)) - 0.5).abs() < 0.001);
        assert!(coverage(frame.distance(&radii, 100.5, 100.5)) < 0.001);
    }
}
