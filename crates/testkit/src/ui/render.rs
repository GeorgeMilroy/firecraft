//! A software renderer for interface snapshots.
//!
//! egui's test library renders through wgpu, which picks whatever graphics adapter the machine
//! offers: a software one on most CI runners, the real GPU on a Mac. Their results differ in the last bits of anti-aliasing and blending, which makes snapshots flaky
//! across machines, and it pulls a large graphics stack into the build.
//!
//! This renderer does the same job on the CPU with plain arithmetic: it tessellates the frame
//! with egui's own tessellator and fills each triangle, sampling textures bilinearly and
//! blending premultiplied colors in gamma space, the way egui's wgpu renderer does. It uses only
//! addition, multiplication and division of `f32` values, which IEEE 754 defines exactly, and no
//! GPU, threads or platform library, so it gives the same pixels on every platform for the same
//! tessellated frame.
//!
//! What can still differ between platforms is upstream of it: egui rasterizes glyphs on the
//! CPU too, with code that may pick SIMD paths by processor, and a few shapes go through `sin`
//! and `cos`, whose last bit is the platform's. The snapshot comparison tolerates that much.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use egui::epaint::{ClippedPrimitive, ImageData, Primitive, Vertex};
use egui::{Color32, Rect, TextureFilter, TextureId, TexturesDelta};
use egui_kittest::TestRenderer;

/// Renders egui output to an image on the CPU. See the module documentation.
#[derive(Default)]
pub struct CpuRenderer {
    textures: HashMap<TextureId, Texture>,
}

/// A [`CpuRenderer`] shared between a test harness, which feeds it texture changes as frames
/// run, and the test kit, which renders from it when a test asks for an image.
///
/// egui's test library can only return images through its own snapshot feature, which brings
/// an image comparison crate under a copyleft license; sharing the renderer keeps rendering
/// and comparison here instead.
#[derive(Clone, Default)]
pub struct SharedRenderer(Arc<Mutex<CpuRenderer>>);

impl SharedRenderer {
    /// Renders `output` of `ctx` with the textures received so far.
    ///
    /// # Errors
    /// The frame holds a paint callback, which a software renderer cannot run.
    pub fn render(
        &self,
        ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<image::RgbaImage, String> {
        // A panic in another test thread cannot leave the textures half-written: every change
        // is applied whole, so a poisoned lock still holds usable data.
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .render(ctx, output)
    }
}

impl TestRenderer for SharedRenderer {
    fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .handle_delta(delta);
    }
}

struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<Color32>,
    filter: TextureFilter,
}

impl Texture {
    fn texel(&self, x: usize, y: usize) -> [f32; 4] {
        let index = y.saturating_mul(self.width).saturating_add(x);
        let color = self
            .pixels
            .get(index)
            .copied()
            .unwrap_or(Color32::TRANSPARENT);
        color.to_array().map(f32::from)
    }

    /// Samples at normalized coordinates, clamping to the edge as egui's renderers do.
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        if self.width == 0 || self.height == 0 {
            return [0.0; 4];
        }
        let max_x = self.width.saturating_sub(1);
        let max_y = self.height.saturating_sub(1);
        let x = u * to_f32(self.width) - HALF;
        let y = v * to_f32(self.height) - HALF;
        match self.filter {
            TextureFilter::Nearest => {
                let x = clamp_index(x.round(), max_x);
                let y = clamp_index(y.round(), max_y);
                self.texel(x, y)
            }
            TextureFilter::Linear => {
                let left = x.floor();
                let top = y.floor();
                let across = x - left;
                let down = y - top;
                let x0 = clamp_index(left, max_x);
                let y0 = clamp_index(top, max_y);
                let x1 = clamp_index(left + 1.0, max_x);
                let y1 = clamp_index(top + 1.0, max_y);
                let upper = lerp(self.texel(x0, y0), self.texel(x1, y0), across);
                let lower = lerp(self.texel(x0, y1), self.texel(x1, y1), across);
                lerp(upper, lower, down)
            }
        }
    }
}

const HALF: f32 = 0.5;
const FULL: f32 = 255.0;

fn lerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let mut out = [0.0; 4];
    for ((out, a), b) in out.iter_mut().zip(a).zip(b) {
        *out = a + (b - a) * t;
    }
    out
}

/// A float index clamped to `0..=max`. Float-to-int `as` saturates and maps NaN to zero.
fn clamp_index(value: f32, max: usize) -> usize {
    (value.max(0.0) as usize).min(max)
}

/// Sizes and coordinates here stay far below 2^24, where `f32` holds every integer exactly.
fn to_f32(value: usize) -> f32 {
    value as f32
}

impl CpuRenderer {
    /// Applies the texture changes of a frame, as egui's renderers do before drawing it.
    pub fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        let set = core::mem::take(&mut delta.set);
        for (id, change) in set
            .into_iter()
            .flat_map(|(id, changes)| changes.into_iter().map(move |change| (id, change)))
        {
            let ImageData::Color(image) = change.image;
            let filter = change.options.magnification;
            match change.pos {
                None => {
                    self.textures.insert(
                        id,
                        Texture {
                            width: image.width(),
                            height: image.height(),
                            pixels: image.pixels().to_vec(),
                            filter,
                        },
                    );
                }
                Some([left, top]) => {
                    let Some(texture) = self.textures.get_mut(&id) else {
                        continue;
                    };
                    texture.filter = filter;
                    for (row, line) in image.pixels().chunks(image.width().max(1)).enumerate() {
                        let y = top.saturating_add(row);
                        let start = y.saturating_mul(texture.width).saturating_add(left);
                        let end = start.saturating_add(line.len());
                        if let Some(target) = texture.pixels.get_mut(start..end) {
                            target.copy_from_slice(line);
                        }
                    }
                }
            }
        }
        for id in core::mem::take(&mut delta.free) {
            self.textures.remove(&id);
        }
    }

    /// Renders `output` of `ctx` to an image the size of the window, in physical pixels.
    ///
    /// # Errors
    /// The frame holds a paint callback, which a software renderer cannot run.
    pub fn render(
        &self,
        ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<image::RgbaImage, String> {
        let scale = ctx.pixels_per_point();
        let size = ctx.content_rect().size();
        let width = (size.x * scale).round().max(0.0) as u32;
        let height = (size.y * scale).round().max(0.0) as u32;
        let mut canvas = Canvas::new(width, height);
        for primitive in ctx.tessellate(output.shapes.clone(), scale) {
            let ClippedPrimitive {
                clip_rect,
                primitive,
            } = primitive;
            let clip = canvas.pixel_rect(clip_rect, scale);
            match primitive {
                Primitive::Mesh(mesh) => {
                    let texture = self.textures.get(&mesh.texture_id);
                    let vertex = |index: u32| mesh.vertices.get(usize::try_from(index).ok()?);
                    for [a, b, c] in mesh.indices.as_chunks::<3>().0 {
                        if let (Some(a), Some(b), Some(c)) = (vertex(*a), vertex(*b), vertex(*c)) {
                            canvas.triangle([a, b, c], scale, clip, texture);
                        }
                    }
                }
                Primitive::Clear(rect) => {
                    let area = canvas.pixel_rect(rect, scale);
                    canvas.clear(intersect(area, clip));
                }
                Primitive::Callback(_) => {
                    return Err(String::from(
                        "the software renderer cannot run paint callbacks",
                    ));
                }
            }
        }
        canvas.into_image()
    }
}

/// A pixel rectangle: columns `x0..x1` and rows `y0..y1`.
#[derive(Clone, Copy)]
struct Area {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

fn intersect(a: Area, b: Area) -> Area {
    Area {
        x0: a.x0.max(b.x0),
        y0: a.y0.max(b.y0),
        x1: a.x1.min(b.x1),
        y1: a.y1.min(b.y1),
    }
}

/// Premultiplied gamma-space colors, one per pixel, from 0 to 255.
struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Self {
        let width = usize::try_from(width).unwrap_or(0);
        let height = usize::try_from(height).unwrap_or(0);
        Self {
            width,
            height,
            pixels: vec![[0.0; 4]; width.saturating_mul(height)],
        }
    }

    /// The pixels a rectangle in points covers, rounded to whole pixels as a GPU scissor is.
    fn pixel_rect(&self, rect: Rect, scale: f32) -> Area {
        let column = |value: f32| clamp_index((value * scale).round(), self.width);
        let row = |value: f32| clamp_index((value * scale).round(), self.height);
        Area {
            x0: column(rect.min.x),
            y0: row(rect.min.y),
            x1: column(rect.max.x),
            y1: row(rect.max.y),
        }
    }

    fn clear(&mut self, area: Area) {
        for y in area.y0..area.y1 {
            let start = y.saturating_mul(self.width).saturating_add(area.x0);
            let end = y.saturating_mul(self.width).saturating_add(area.x1);
            if let Some(row) = self.pixels.get_mut(start..end) {
                row.fill([0.0; 4]);
            }
        }
    }

    /// Fills one triangle, sampling each pixel at its center.
    ///
    /// A pixel center exactly on an edge belongs to only one of the two triangles that share
    /// that edge (the "top-left" rule of GPUs), so the diagonal of a translucent rectangle is
    /// not blended twice.
    fn triangle(
        &mut self,
        corners: [&Vertex; 3],
        scale: f32,
        clip: Area,
        texture: Option<&Texture>,
    ) {
        let [a, b, c] = corners;
        let point = |vertex: &Vertex| [vertex.pos.x * scale, vertex.pos.y * scale];
        let (pa, mut pb, mut pc) = (point(a), point(b), point(c));
        let (va, mut vb, mut vc) = (a, b, c);
        let mut area = edge(pa, pb, pc);
        if area == 0.0 || !area.is_finite() {
            return;
        }
        // Wind every triangle the same way, so that "inside" has one sign.
        if area < 0.0 {
            core::mem::swap(&mut pb, &mut pc);
            core::mem::swap(&mut vb, &mut vc);
            area = -area;
        }
        let low_x = pa[0].min(pb[0]).min(pc[0]).floor();
        let low_y = pa[1].min(pb[1]).min(pc[1]).floor();
        let high_x = pa[0].max(pb[0]).max(pc[0]).ceil();
        let high_y = pa[1].max(pb[1]).max(pc[1]).ceil();
        let bounds = intersect(
            Area {
                x0: clamp_index(low_x, self.width),
                y0: clamp_index(low_y, self.height),
                x1: clamp_index(high_x, self.width),
                y1: clamp_index(high_y, self.height),
            },
            clip,
        );
        let owns = [owns_edge(pb, pc), owns_edge(pc, pa), owns_edge(pa, pb)];
        for y in bounds.y0..bounds.y1 {
            let center_y = to_f32(y) + HALF;
            for x in bounds.x0..bounds.x1 {
                let center = [to_f32(x) + HALF, center_y];
                let weights = [
                    edge(pb, pc, center),
                    edge(pc, pa, center),
                    edge(pa, pb, center),
                ];
                let inside = weights
                    .iter()
                    .zip(owns)
                    .all(|(weight, owned)| *weight > 0.0 || (*weight == 0.0 && owned));
                if !inside {
                    continue;
                }
                let [wa, wb, wc] = weights.map(|weight| weight / area);
                let color = blend3(va.color, vb.color, vc.color, [wa, wb, wc]);
                let source = match texture {
                    Some(texture) => {
                        let u = va.uv.x * wa + vb.uv.x * wb + vc.uv.x * wc;
                        let v = va.uv.y * wa + vb.uv.y * wb + vc.uv.y * wc;
                        let texel = texture.sample(u, v);
                        let mut out = [0.0; 4];
                        for ((out, color), texel) in out.iter_mut().zip(color).zip(texel) {
                            *out = color * texel / FULL;
                        }
                        out
                    }
                    None => color,
                };
                let index = y.saturating_mul(self.width).saturating_add(x);
                if let Some(pixel) = self.pixels.get_mut(index) {
                    let keep = 1.0 - source[3] / FULL;
                    for (channel, source) in pixel.iter_mut().zip(source) {
                        *channel = source + *channel * keep;
                    }
                }
            }
        }
    }

    fn into_image(self) -> Result<image::RgbaImage, String> {
        let mut bytes = Vec::with_capacity(self.pixels.len().saturating_mul(4));
        for pixel in &self.pixels {
            let alpha = pixel[3].clamp(0.0, FULL);
            // The image is straight alpha; the canvas is premultiplied.
            let unmultiply = if alpha > 0.0 { FULL / alpha } else { 0.0 };
            for channel in pixel.iter().take(3) {
                bytes.push(to_byte(channel * unmultiply));
            }
            bytes.push(to_byte(alpha));
        }
        let width = u32::try_from(self.width).map_err(|error| error.to_string())?;
        let height = u32::try_from(self.height).map_err(|error| error.to_string())?;
        image::RgbaImage::from_raw(width, height, bytes)
            .ok_or_else(|| String::from("the image buffer has the wrong size"))
    }
}

/// Twice the signed area of the triangle `a`, `b`, `p`: positive when `p` is on the inner side
/// of the edge from `a` to `b`, for the winding this renderer uses.
fn edge(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

/// Whether a pixel center lying exactly on the edge from `a` to `b` belongs to this triangle.
/// The two triangles sharing an edge run along it in opposite directions, so exactly one of
/// them owns it.
fn owns_edge(a: [f32; 2], b: [f32; 2]) -> bool {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    dy > 0.0 || (dy == 0.0 && dx < 0.0)
}

fn blend3(a: Color32, b: Color32, c: Color32, weights: [f32; 3]) -> [f32; 4] {
    let [wa, wb, wc] = weights;
    let (a, b, c) = (a.to_array(), b.to_array(), c.to_array());
    let mut out = [0.0; 4];
    for (index, out) in out.iter_mut().enumerate() {
        let channel = |color: [u8; 4]| f32::from(color.get(index).copied().unwrap_or(0));
        *out = channel(a) * wa + channel(b) * wb + channel(c) * wc;
    }
    out
}

fn to_byte(value: f32) -> u8 {
    // `as` saturates, so values a rounding error outside 0..=255 land on the ends.
    value.round() as u8
}
