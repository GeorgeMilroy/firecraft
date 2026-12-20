//! `cargo xtask icon [--write]`: FireCraft's app icon (PRD-043), drawn here in code so that it is
//! reproducible and its origin is beyond doubt. It is original: a dark slate tile with a rounded
//! outline, and on it an angular, "forged" capital F in the design system's vivid orange, its
//! corners cut at an angle. It uses no Google or Firebase mark, nothing like the Firebase flame,
//! and nothing of the "Craft" application family. Its two colors are the dark theme's surface
//! and accent tokens (`crates/ui/src/tokens/color.rs`); a test holds them to those tokens.
//!
//! `--write` renders the icon at every size and writes, under `apps/firecraft/assets/icon/`:
//!
//! - `firecraft-<size>.png` for 16 to 1024 pixels;
//! - `firecraft.ico`, the Windows icon: 16 to 64 pixels as 32-bit bitmaps, 256 as PNG, which is
//!   what Windows reads from an icon file and from an executable's icon resource;
//! - `FireCraft.icns`, the macOS icon: PNG images of 16 to 1024 pixels by their `icns` types;
//! - `firecraft-64.rgba`, raw RGBA, which the desktop app embeds as its window icon, so that no
//!   image decoder enters the app.
//!
//! Without `--write` it fails when a committed file differs from what the code renders, so the
//! files cannot drift from the code (a row of `cargo xtask ci`). Each size is rendered from the
//! shapes themselves, not scaled from a larger image. The rasterizer is the exact-area
//! accumulation method: every edge adds the area it covers to the cells it crosses, and a running
//! sum turns that into coverage, which antialiases each edge exactly with no supersampling.
//! It needs no dependency; the PNG files are compressed with `miniz_oxide`.

use std::collections::BTreeMap;

use crate::package::zip::crc32;
use crate::repo;

/// Where the icon files are written.
pub const DIR: &str = "apps/firecraft/assets/icon";
/// The PNG sizes.
pub const PNG_SIZES: &[u32] = &[16, 24, 32, 48, 64, 128, 256, 512, 1024];
/// The sizes of the Windows icon; up to [`ICO_BITMAP_MAX`] they are bitmaps, above PNG.
pub const ICO_SIZES: &[u32] = &[16, 24, 32, 48, 64, 256];
const ICO_BITMAP_MAX: u32 = 64;
/// The images of the macOS icon: type and size.
pub const ICNS_TYPES: &[(&[u8; 4], u32)] = &[
    (b"icp4", 16),
    (b"icp5", 32),
    (b"ic11", 32),
    (b"icp6", 64),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
];
/// The size of the raw window icon.
pub const WINDOW_SIZE: u32 = 64;

/// The tile: the dark theme's surface token (`DARK_SURFACE`).
pub const SLATE: [u8; 3] = [0x18, 0x1B, 0x1F];
/// The tile's outline: the dark theme's border token.
pub const OUTLINE: [u8; 3] = [0x32, 0x38, 0x41];
/// The mark: the dark theme's accent token (`DARK_ACCENT`).
pub const ORANGE: [u8; 3] = [0xFF, 0x8A, 0x3D];

/// The margin around the tile, the tile's corner radius and the outline's width, as shares of
/// the icon's size.
const MARGIN: f32 = 0.0625;
const RADIUS: f32 = 0.19;
const OUTLINE_WIDTH: f32 = 0.014;

/// The F, as one polygon in shares of the icon's size, clockwise from the cut top-left corner:
/// the stem, the top bar with its slanted end, the middle bar with its slanted end.
const MARK: &[(f32, f32)] = &[
    (0.31, 0.30),
    (0.37, 0.24),
    (0.70, 0.24),
    (0.63, 0.37),
    (0.47, 0.37),
    (0.47, 0.45),
    (0.61, 0.45),
    (0.555, 0.56),
    (0.47, 0.56),
    (0.47, 0.78),
    (0.31, 0.78),
];

/// The coverage of closed polygons on a grid of pixels.
struct Coverage {
    width: usize,
    height: usize,
    cells: Vec<f32>,
}

impl Coverage {
    fn new(size: usize) -> Self {
        let cells = size
            .checked_mul(size)
            .and_then(|count| {
                count
                    .checked_add(size)
                    .and_then(|count| count.checked_add(2))
            })
            .unwrap_or(0);
        Self {
            width: size,
            height: size,
            cells: vec![0.0; cells],
        }
    }

    fn add(&mut self, row: usize, column: usize, value: f32) {
        let at = row
            .checked_mul(self.width)
            .and_then(|start| start.checked_add(column));
        if let Some(cell) = at.and_then(|at| self.cells.get_mut(at)) {
            *cell += value;
        }
    }

    /// Adds the edge from `from` to `to`, in pixels. Edges must lie inside the grid.
    fn edge(&mut self, from: (f32, f32), to: (f32, f32)) {
        if (from.1 - to.1).abs() <= f32::EPSILON {
            return;
        }
        let (direction, top, bottom) = if from.1 < to.1 {
            (1.0, from, to)
        } else {
            (-1.0, to, from)
        };
        let dxdy = (bottom.0 - top.0) / (bottom.1 - top.1);
        let mut x = top.0;
        let first = top.1.max(0.0).floor() as usize;
        let end = (bottom.1.ceil().max(0.0) as usize).min(self.height);
        for row in first..end {
            let y = row as f32;
            let dy = (y + 1.0).min(bottom.1) - y.max(top.1);
            let x_next = x + dxdy * dy;
            let d = dy * direction;
            let (x0, x1) = if x < x_next { (x, x_next) } else { (x_next, x) };
            let x0_floor = x0.floor();
            let x0_cell = x0_floor.max(0.0) as usize;
            let x1_ceil = x1.ceil();
            let x1_cell = x1_ceil.max(0.0) as usize;
            if x1_cell <= x0_cell.saturating_add(1) {
                let middle = 0.5 * (x + x_next) - x0_floor;
                self.add(row, x0_cell, d - d * middle);
                self.add(row, x0_cell.saturating_add(1), d * middle);
            } else {
                let slope = (x1 - x0).recip();
                let x0_fraction = x0 - x0_floor;
                let first_area = 0.5 * slope * (1.0 - x0_fraction) * (1.0 - x0_fraction);
                let x1_fraction = x1 - x1_ceil + 1.0;
                let last_area = 0.5 * slope * x1_fraction * x1_fraction;
                self.add(row, x0_cell, d * first_area);
                if x1_cell == x0_cell.saturating_add(2) {
                    self.add(
                        row,
                        x0_cell.saturating_add(1),
                        d * (1.0 - first_area - last_area),
                    );
                } else {
                    let second_area = slope * (1.5 - x0_fraction);
                    self.add(
                        row,
                        x0_cell.saturating_add(1),
                        d * (second_area - first_area),
                    );
                    for column in x0_cell.saturating_add(2)..x1_cell.saturating_sub(1) {
                        self.add(row, column, d * slope);
                    }
                    let inner = x1_cell.saturating_sub(x0_cell).saturating_sub(3) as f32;
                    let before_last = second_area + inner * slope;
                    self.add(
                        row,
                        x1_cell.saturating_sub(1),
                        d * (1.0 - before_last - last_area),
                    );
                }
                self.add(row, x1_cell, d * last_area);
            }
            x = x_next;
        }
    }

    fn polygon(&mut self, points: &[(f32, f32)]) {
        for (index, from) in points.iter().enumerate() {
            let to = points
                .get(index.saturating_add(1))
                .or_else(|| points.first())
                .copied()
                .unwrap_or(*from);
            self.edge(*from, to);
        }
    }

    /// The coverage of each pixel, from 0 to 1, row by row.
    fn finish(&self) -> Vec<f32> {
        let count = self.width.saturating_mul(self.height);
        let mut sum = 0.0_f32;
        self.cells
            .iter()
            .take(count)
            .map(|cell| {
                sum += cell;
                // The running sum carries rounding noise of about 1e-6 from cell to cell.
                let coverage = sum.abs().min(1.0);
                if coverage < NOISE {
                    0.0
                } else if coverage > 1.0 - NOISE {
                    1.0
                } else {
                    coverage
                }
            })
            .collect()
    }
}

/// Coverage this close to 0 or 1 is taken as exactly 0 or 1.
const NOISE: f32 = 1e-4;

/// A rounded square from `low` to `high` (pixels) with corner radius `radius`, as a polygon.
fn rounded_square(low: f32, high: f32, radius: f32) -> Vec<(f32, f32)> {
    const STEPS: usize = 24;
    let corners = [
        (high - radius, low + radius, -90.0_f32),
        (high - radius, high - radius, 0.0),
        (low + radius, high - radius, 90.0),
        (low + radius, low + radius, 180.0),
    ];
    let mut points = Vec::new();
    for (cx, cy, start) in corners {
        for step in 0..=STEPS {
            let angle = (start + 90.0 * step as f32 / STEPS as f32).to_radians();
            points.push((cx + radius * angle.cos(), cy + radius * angle.sin()));
        }
    }
    points
}

/// Lays `color` with coverage `alpha` over the straight-alpha pixel `pixel`.
fn over(pixel: &mut [u8], color: [u8; 3], alpha: f32) {
    let [r, g, b, a] =
        [0, 1, 2, 3].map(|at| f32::from(pixel.get(at).copied().unwrap_or(0)) / 255.0);
    let out_alpha = alpha + a * (1.0 - alpha);
    let mix = |source: u8, below: f32| {
        if out_alpha <= 0.0 {
            0.0
        } else {
            (f32::from(source) / 255.0 * alpha + below * a * (1.0 - alpha)) / out_alpha
        }
    };
    let values = [
        mix(color[0], r),
        mix(color[1], g),
        mix(color[2], b),
        out_alpha,
    ];
    for (channel, value) in pixel.iter_mut().zip(values) {
        *channel = (value * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

/// The icon at `size` pixels, as straight-alpha RGBA rows.
pub fn render(size: u32) -> Vec<u8> {
    let pixels = size as usize;
    let scale = size as f32;
    let layer = |points: Vec<(f32, f32)>| {
        let mut coverage = Coverage::new(pixels);
        coverage.polygon(&points);
        coverage.finish()
    };
    let low = MARGIN * scale;
    let high = (1.0 - MARGIN) * scale;
    let outline = layer(rounded_square(low, high, RADIUS * scale));
    let inset = OUTLINE_WIDTH * scale;
    let tile = layer(rounded_square(
        low + inset,
        high - inset,
        (RADIUS - OUTLINE_WIDTH) * scale,
    ));
    let mark = layer(MARK.iter().map(|(x, y)| (x * scale, y * scale)).collect());
    let mut rgba = vec![0_u8; pixels.saturating_mul(pixels).saturating_mul(4)];
    for (index, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let at = |layer: &[f32]| layer.get(index).copied().unwrap_or(0.0);
        over(pixel, OUTLINE, at(&outline));
        over(pixel, SLATE, at(&tile));
        over(pixel, ORANGE, at(&mark));
        // A pixel that rounds to fully transparent has no color, so that rounding noise in the
        // coverage sums never leaves invisible color behind.
        if pixel[3] == 0 {
            *pixel = [0; 4];
        }
    }
    rgba
}

/// A PNG image of `size`×`size` straight-alpha RGBA pixels.
pub fn png(rgba: &[u8], size: u32) -> Vec<u8> {
    let row = (size as usize).saturating_mul(4);
    let mut raw = Vec::with_capacity(rgba.len().saturating_add(size as usize));
    for line in rgba.chunks(row.max(1)) {
        raw.push(0); // filter type None
        raw.extend_from_slice(line);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(u32::MAX).to_be_bytes());
        let mut checked = kind.to_vec();
        checked.extend_from_slice(data);
        out.extend_from_slice(&checked);
        out.extend_from_slice(&crc32(&checked).to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend_from_slice(&size.to_be_bytes());
    header.extend_from_slice(&size.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA, deflate, adaptive, no interlace
    chunk(b"IHDR", &header);
    chunk(
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9),
    );
    chunk(b"IEND", &[]);
    out
}

/// A 32-bit bitmap of an icon file or icon resource: the header with the doubled height, the
/// pixels bottom-up in BGRA, then the 1-bit mask (set where a pixel is fully transparent).
pub fn bitmap(rgba: &[u8], size: u32) -> Vec<u8> {
    let pixels = size as usize;
    let mask_row = pixels.div_ceil(32).saturating_mul(4);
    let image = pixels.saturating_mul(pixels).saturating_mul(4);
    let mask = mask_row.saturating_mul(pixels);
    let mut out = Vec::new();
    out.extend_from_slice(&40_u32.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&size.saturating_mul(2).to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&32_u16.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(
        &u32::try_from(image.saturating_add(mask))
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    out.extend_from_slice(&[0; 16]);
    let rows: Vec<&[u8]> = rgba.chunks(pixels.saturating_mul(4).max(1)).collect();
    for row in rows.iter().rev() {
        for [r, g, b, a] in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[*b, *g, *r, *a]);
        }
    }
    for row in rows.iter().rev() {
        let mut bits = vec![0_u8; mask_row];
        for (column, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            if pixel.get(3) == Some(&0)
                && let Some(byte) = bits.get_mut(column / 8)
            {
                *byte |= 0x80 >> (column % 8);
            }
        }
        out.extend_from_slice(&bits);
    }
    out
}

/// The image data of each size of the Windows icon, as the icon file and the icon resource hold
/// them.
pub fn ico_images(rendered: &BTreeMap<u32, Vec<u8>>) -> Vec<(u32, Vec<u8>)> {
    ICO_SIZES
        .iter()
        .filter_map(|size| {
            let rgba = rendered.get(size)?;
            Some(if *size <= ICO_BITMAP_MAX {
                (*size, bitmap(rgba, *size))
            } else {
                (*size, png(rgba, *size))
            })
        })
        .collect()
}

/// A Windows icon file of `images` (size and image data).
pub fn ico(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let count = u16::try_from(images.len()).unwrap_or(u16::MAX);
    let mut out = Vec::new();
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset = 6_usize.saturating_add(images.len().saturating_mul(16));
    for (size, data) in images {
        // 256 is written as 0.
        let side = u8::try_from(*size).unwrap_or(0);
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&32_u16.to_le_bytes());
        out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(u32::MAX).to_le_bytes());
        out.extend_from_slice(&u32::try_from(offset).unwrap_or(u32::MAX).to_le_bytes());
        offset = offset.saturating_add(data.len());
    }
    for (_, data) in images {
        out.extend_from_slice(data);
    }
    out
}

/// A macOS icon file of PNG `images` (type and data).
pub fn icns(images: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, data) in images {
        body.extend_from_slice(*kind);
        let length = u32::try_from(data.len().saturating_add(8)).unwrap_or(u32::MAX);
        body.extend_from_slice(&length.to_be_bytes());
        body.extend_from_slice(data);
    }
    let mut out = b"icns".to_vec();
    let total = u32::try_from(body.len().saturating_add(8)).unwrap_or(u32::MAX);
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// Every icon file, by name, as the code renders it.
pub fn files() -> BTreeMap<String, Vec<u8>> {
    let mut sizes: Vec<u32> = PNG_SIZES.to_vec();
    sizes.extend(ICO_SIZES);
    sizes.extend(ICNS_TYPES.iter().map(|(_, size)| *size));
    sizes.push(WINDOW_SIZE);
    sizes.sort_unstable();
    sizes.dedup();
    let rendered: BTreeMap<u32, Vec<u8>> =
        sizes.iter().map(|size| (*size, render(*size))).collect();
    let pngs: BTreeMap<u32, Vec<u8>> = rendered
        .iter()
        .map(|(size, rgba)| (*size, png(rgba, *size)))
        .collect();
    let mut files = BTreeMap::new();
    for size in PNG_SIZES {
        if let Some(data) = pngs.get(size) {
            files.insert(format!("firecraft-{size}.png"), data.clone());
        }
    }
    files.insert(String::from("firecraft.ico"), ico(&ico_images(&rendered)));
    let icns_images: Vec<(&[u8; 4], Vec<u8>)> = ICNS_TYPES
        .iter()
        .filter_map(|(kind, size)| Some((*kind, pngs.get(size)?.clone())))
        .collect();
    files.insert(String::from("FireCraft.icns"), icns(&icns_images));
    if let Some(rgba) = rendered.get(&WINDOW_SIZE) {
        files.insert(format!("firecraft-{WINDOW_SIZE}.rgba"), rgba.clone());
    }
    files
}

/// `cargo xtask icon [--write]`.
pub fn run(write: bool) -> Result<(), String> {
    let dir = repo::path(DIR)?;
    let files = files();
    if write {
        std::fs::create_dir_all(&dir).map_err(|error| format!("cannot create {DIR}: {error}"))?;
        for (name, bytes) in &files {
            std::fs::write(dir.join(name), bytes)
                .map_err(|error| format!("cannot write {DIR}/{name}: {error}"))?;
        }
        println!("wrote {} files to {DIR}", files.len());
        return Ok(());
    }
    let mut stale = Vec::new();
    for (name, bytes) in &files {
        match std::fs::read(dir.join(name)) {
            Ok(committed) if committed == *bytes => {}
            Ok(_) => stale.push(format!("{name} differs")),
            Err(_) => stale.push(format!("{name} is missing")),
        }
    }
    let entries = std::fs::read_dir(&dir).map_err(|error| format!("cannot read {DIR}: {error}"))?;
    for entry in entries {
        let name = entry
            .map_err(|error| format!("cannot read {DIR}: {error}"))?
            .file_name()
            .to_string_lossy()
            .into_owned();
        if !files.contains_key(&name) {
            stale.push(format!("{name} is not a file the icon code writes"));
        }
    }
    if stale.is_empty() {
        println!(
            "{DIR}: the {} icon files are what the code renders",
            files.len()
        );
        Ok(())
    } else {
        Err(format!(
            "{DIR} is stale ({}); run `cargo xtask icon --write` and commit the result",
            stale.join(", ")
        ))
    }
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: offsets into images of at most a few megabytes"
)]
mod tests {
    use super::{
        ICNS_TYPES, ICO_SIZES, MARK, ORANGE, OUTLINE, SLATE, bitmap, files, ico, png, render,
    };
    use firecraft_testkit::covers;

    fn pixel(rgba: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * size + x) * 4) as usize;
        [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
    }

    #[test]
    fn the_colors_are_the_design_systems_tokens() {
        covers!("PRD-043");
        let tokens = crate::repo::read("crates/ui/src/tokens/color.rs").unwrap();
        let hex = |rgb: [u8; 3]| format!("hex(0x{:02X}_{:02X}_{:02X})", rgb[0], rgb[1], rgb[2]);
        assert!(tokens.contains(&format!("const DARK_SURFACE: Color32 = {};", hex(SLATE))));
        assert!(tokens.contains(&format!("const DARK_ACCENT: Color32 = {};", hex(ORANGE))));
        assert!(tokens.contains(&format!("border: {},", hex(OUTLINE))));
    }

    #[test]
    fn the_tile_and_the_mark_are_where_they_are_drawn_at_every_size() {
        covers!("PRD-043");
        for size in [16, 32, 64, 256, 1024] {
            let rgba = render(size);
            assert_eq!(rgba.len(), (size * size * 4) as usize);
            // The corners are outside the rounded tile; the middle of the stem is orange; a
            // point of the tile away from the mark is slate.
            assert_eq!(pixel(&rgba, size, 0, 0)[3], 0, "{size}");
            assert_eq!(pixel(&rgba, size, size - 1, size - 1)[3], 0, "{size}");
            let at = |share: f32| ((share * size as f32) as u32).min(size - 1);
            assert_eq!(
                pixel(&rgba, size, at(0.39), at(0.6)),
                [0xFF, 0x8A, 0x3D, 255],
                "{size}"
            );
            assert_eq!(
                pixel(&rgba, size, at(0.8), at(0.8)),
                [0x18, 0x1B, 0x1F, 255],
                "{size}"
            );
        }
        // Coverage is exact: the mark's area at 1024 pixels is its polygon's area.
        let size = 1024_u32;
        let rgba = render(size);
        // Within the mark's bounding box, with a margin of a few pixels, the mark lies on slate
        // only, so each pixel's green channel tells how much of it the mark covers.
        let inside = |at: usize, low: f64, high: f64| {
            let share = at as f64 / f64::from(size);
            (low..high).contains(&share)
        };
        let orange: f64 = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                let (row, column) = (index / size as usize, index % size as usize);
                inside(column, 0.30, 0.71) && inside(row, 0.23, 0.79)
            })
            .map(|(_, p)| f64::from(p[1].saturating_sub(0x1B)) / f64::from(0x8A_u8 - 0x1B))
            .sum();
        let area: f64 = MARK
            .iter()
            .zip(MARK.iter().cycle().skip(1))
            .map(|(a, b)| f64::from(a.0 * b.1 - b.0 * a.1))
            .sum::<f64>()
            .abs()
            / 2.0
            * f64::from(size * size);
        assert!(
            (orange - area).abs() / area < 0.001,
            "{orange} against {area}"
        );
    }

    #[test]
    fn the_same_code_gives_the_same_files() {
        covers!("PRD-043");
        assert_eq!(files(), files());
    }

    #[test]
    fn writes_valid_png_ico_and_icns_containers() {
        covers!("PRD-043");
        let rgba = render(16);
        let image = png(&rgba, 16);
        assert!(image.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x10\x08\x06"));
        assert!(image.ends_with(b"IEND\xae\x42\x60\x82"));
        // The image data inflates to one filter byte and 64 bytes per row.
        let start = image.windows(4).position(|w| w == b"IDAT").unwrap();
        let length = u32::from_be_bytes(image[start - 4..start].try_into().unwrap()) as usize;
        let raw =
            miniz_oxide::inflate::decompress_to_vec_zlib(&image[start + 4..start + 4 + length])
                .unwrap();
        assert_eq!(raw.len(), 16 * 65);
        assert_eq!(&raw[1..65], &rgba[..64]);

        let bmp = bitmap(&rgba, 16);
        assert_eq!(bmp.len(), 40 + 16 * 16 * 4 + 16 * 4);
        assert_eq!(&bmp[4..12], &[16, 0, 0, 0, 32, 0, 0, 0]);
        // Bottom-up: the first stored pixel is the bottom-left one, in BGRA.
        let bottom_left = pixel(&rgba, 16, 0, 15);
        assert_eq!(
            &bmp[40..44],
            &[
                bottom_left[2],
                bottom_left[1],
                bottom_left[0],
                bottom_left[3]
            ]
        );
        // The corner is transparent, so its mask bit is set.
        assert_eq!(bmp[40 + 1024] & 0x80, 0x80);

        let icon = ico(&[(16, bmp.clone()), (256, image.clone())]);
        assert_eq!(&icon[..6], &[0, 0, 1, 0, 2, 0]);
        assert_eq!(&icon[6..10], &[16, 16, 0, 0]);
        assert_eq!(&icon[22..26], &[0, 0, 0, 0]);
        let first = u32::from_le_bytes(icon[18..22].try_into().unwrap()) as usize;
        assert_eq!(first, 6 + 2 * 16);
        assert_eq!(&icon[first..first + bmp.len()], bmp.as_slice());

        let all = files();
        let mac = &all["FireCraft.icns"];
        assert_eq!(&mac[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(mac[4..8].try_into().unwrap()) as usize,
            mac.len()
        );
        let mut at = 8;
        let mut kinds = Vec::new();
        while at < mac.len() {
            kinds.push(mac[at..at + 4].to_vec());
            assert_eq!(&mac[at + 8..at + 16], b"\x89PNG\r\n\x1a\n");
            at += u32::from_be_bytes(mac[at + 4..at + 8].try_into().unwrap()) as usize;
        }
        assert_eq!(at, mac.len());
        assert_eq!(kinds.len(), ICNS_TYPES.len());
        let windows = &all["firecraft.ico"];
        assert_eq!(usize::from(windows[4]), ICO_SIZES.len());
        assert_eq!(all["firecraft-64.rgba"].len(), 64 * 64 * 4);
    }
}
