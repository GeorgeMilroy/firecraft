//! `cargo xtask icon [--write]`: FireCraft's app icon (PRD-043) in the form each platform wants,
//! built from the square images of the brand kit (`brand/icons/`, the Fire Stack). The artwork is
//! the kit's and is used as it is: square and opaque, with no corner cut here, as the guidelines
//! ask (`brand/FireCraft-Brand.pdf`, page 4).
//!
//! `--write` reads the kit's numbered images and writes, under `apps/firecraft/assets/icon/`:
//!
//! - `firecraft-<size>.png` for 16 to 1024 pixels;
//! - `firecraft.ico`, the Windows icon: 16 to 64 pixels as 32-bit bitmaps, 256 as PNG, which is
//!   what Windows reads from an icon file and from an executable's icon resource;
//! - `FireCraft.icns`, the macOS icon: PNG images of 16 to 1024 pixels by their `icns` types;
//! - `firecraft-64.rgba`, raw RGBA, which the desktop app embeds as its window icon, so that no
//!   image decoder enters the app.
//!
//! Without `--write` it fails when a committed file differs from what the kit's images give, so
//! the app and the kit cannot drift apart (a row of `cargo xtask ci`). Every size is the kit's own
//! image of that size. The kit has none of 24 pixels, which Windows shows in the taskbar at a
//! scale of 150%: that one is the 48 pixel image with each square of four pixels averaged.
//!
//! The images are decoded and written again without their text and time chunks, so the files
//! depend on the pixels alone. The reader takes the kinds of PNG the kit holds (8 bits a channel,
//! not interlaced) and refuses any other. It needs no image library: `miniz_oxide` does the
//! compression.

use std::collections::BTreeMap;

use crate::package::zip::crc32;
use crate::repo;

/// The brand kit's numbered square images, `<size>.png`.
pub const SOURCE_DIR: &str = "brand/icons";
/// The sizes taken from [`SOURCE_DIR`].
pub const SOURCE_SIZES: &[u32] = &[16, 32, 48, 64, 128, 256, 512, 1024];
/// The size the kit does not have, and the one twice as large it is averaged from.
const HALVED: (u32, u32) = (24, 48);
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

/// The eight bytes every PNG file starts with.
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The predictor of the Paeth filter: the neighbor nearest to `left + up - corner`.
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
    let estimate = a.saturating_add(b).saturating_sub(c);
    let (to_left, to_up, to_corner) = (
        estimate.abs_diff(a),
        estimate.abs_diff(b),
        estimate.abs_diff(c),
    );
    if to_left <= to_up && to_left <= to_corner {
        left
    } else if to_up <= to_corner {
        up
    } else {
        corner
    }
}

/// What filter `kind` predicts for a byte from its three neighbors, or `None` for a filter PNG
/// does not have.
fn predict(kind: u8, left: u8, up: u8, corner: u8) -> Option<u8> {
    Some(match kind {
        0 => 0,
        1 => left,
        2 => up,
        3 => u8::midpoint(left, up),
        4 => paeth(left, up, corner),
        _ => return None,
    })
}

/// The pixels of a PNG image of `size`×`size`, as straight-alpha RGBA rows. Takes 8 bits a
/// channel, as RGB, RGBA or a palette without transparency, not interlaced.
pub fn decode(file: &[u8], size: u32) -> Result<Vec<u8>, String> {
    let mut rest = file.strip_prefix(SIGNATURE).ok_or("it is not a PNG file")?;
    let (mut header, mut palette, mut packed) = (None, Vec::new(), Vec::new());
    loop {
        let (length, after) = rest.split_first_chunk::<4>().ok_or("it is cut short")?;
        let (kind, after) = after.split_first_chunk::<4>().ok_or("it is cut short")?;
        let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|e| e.to_string())?;
        let (data, after) = after.split_at_checked(length).ok_or("it is cut short")?;
        let (_checksum, after) = after.split_first_chunk::<4>().ok_or("it is cut short")?;
        match kind {
            b"IHDR" => header = data.first_chunk::<13>().copied(),
            b"PLTE" => palette = data.as_chunks::<3>().0.to_vec(),
            b"IDAT" => packed.extend_from_slice(data),
            b"tRNS" => return Err(String::from("it has a transparency chunk")),
            b"IEND" => break,
            _ => {}
        }
        rest = after;
    }
    let [
        w0,
        w1,
        w2,
        w3,
        h0,
        h1,
        h2,
        h3,
        depth,
        color,
        _,
        _,
        interlace,
    ] = header.ok_or("it has no header")?;
    let (width, height) = (
        u32::from_be_bytes([w0, w1, w2, w3]),
        u32::from_be_bytes([h0, h1, h2, h3]),
    );
    if (width, height) != (size, size) {
        return Err(format!(
            "it is {width} by {height} pixels, not {size} by {size}"
        ));
    }
    let channels = match color {
        2 => 3_usize,
        3 => 1,
        6 => 4,
        _ => {
            return Err(format!(
                "its color type {color} is not one this reader takes"
            ));
        }
    };
    if depth != 8 || interlace != 0 {
        return Err(String::from("it is interlaced or not 8 bits a channel"));
    }
    let side = usize::try_from(size).map_err(|e| e.to_string())?;
    let row = side.saturating_mul(channels);
    let expected = row.saturating_add(1).saturating_mul(side);
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&packed, expected)
        .map_err(|error| format!("its image data cannot be unpacked: {error}"))?;
    if raw.len() != expected {
        return Err(String::from("its image data has the wrong length"));
    }
    let mut above = vec![0_u8; row];
    let mut rgba = Vec::with_capacity(side.saturating_mul(side).saturating_mul(4));
    for line in raw.chunks(row.saturating_add(1)) {
        let (filter, coded) = line.split_first().ok_or("it has an empty row")?;
        let mut current = Vec::with_capacity(row);
        for (index, byte) in coded.iter().enumerate() {
            let before = index.checked_sub(channels);
            let left = before.and_then(|at| current.get(at)).copied().unwrap_or(0);
            let corner = before.and_then(|at| above.get(at)).copied().unwrap_or(0);
            let up = above.get(index).copied().unwrap_or(0);
            let guess = predict(*filter, left, up, corner).ok_or("it has an unknown filter")?;
            current.push(byte.wrapping_add(guess));
        }
        for pixel in current.chunks(channels) {
            match *pixel {
                [r, g, b, a] => rgba.extend_from_slice(&[r, g, b, a]),
                [r, g, b] => rgba.extend_from_slice(&[r, g, b, 255]),
                [index] => {
                    let [r, g, b] = *palette
                        .get(usize::from(index))
                        .ok_or("it names a color outside its palette")?;
                    rgba.extend_from_slice(&[r, g, b, 255]);
                }
                _ => return Err(String::from("it has a row of the wrong length")),
            }
        }
        above = current;
    }
    Ok(rgba)
}

/// An image of half the side of `rgba` (`size` pixels, even): each pixel is the average of a
/// square of four, rounded to the nearest value.
pub fn halve(rgba: &[u8], size: u32) -> Vec<u8> {
    let row = (size as usize).saturating_mul(4).max(8);
    let mut out = Vec::with_capacity(rgba.len() / 4);
    for pair in rgba.chunks_exact(row.saturating_mul(2)) {
        let (top, bottom) = pair.split_at(row);
        for (top, bottom) in top.as_chunks::<8>().0.iter().zip(bottom.as_chunks::<8>().0) {
            let [a0, a1, a2, a3, b0, b1, b2, b3] = *top;
            let [c0, c1, c2, c3, d0, d1, d2, d3] = *bottom;
            for four in [
                [a0, b0, c0, d0],
                [a1, b1, c1, d1],
                [a2, b2, c2, d2],
                [a3, b3, c3, d3],
            ] {
                let sum: u16 = four.into_iter().map(u16::from).sum();
                out.push(u8::try_from(sum.saturating_add(2) / 4).unwrap_or(u8::MAX));
            }
        }
    }
    out
}

/// One row of pixels under the filter that leaves the smallest differences, which is the usual
/// guess at what compresses best: the filter's number, then the bytes.
fn filtered(line: &[u8], above: &[u8]) -> Vec<u8> {
    (0..=4_u8)
        .map(|kind| {
            let mut coded = vec![kind];
            for (index, byte) in line.iter().enumerate() {
                let before = index.checked_sub(4);
                let left = before.and_then(|at| line.get(at)).copied().unwrap_or(0);
                let corner = before.and_then(|at| above.get(at)).copied().unwrap_or(0);
                let up = above.get(index).copied().unwrap_or(0);
                coded.push(byte.wrapping_sub(predict(kind, left, up, corner).unwrap_or(0)));
            }
            coded
        })
        .min_by_key(|coded| {
            coded
                .iter()
                .skip(1)
                .map(|byte| u32::from(byte.cast_signed().unsigned_abs()))
                .sum::<u32>()
        })
        .unwrap_or_default()
}

/// A PNG image of `size`×`size` straight-alpha RGBA pixels.
pub fn png(rgba: &[u8], size: u32) -> Vec<u8> {
    let row = (size as usize).saturating_mul(4);
    let mut raw = Vec::with_capacity(rgba.len().saturating_add(size as usize));
    let mut above: &[u8] = &[];
    for line in rgba.chunks(row.max(1)) {
        raw.extend_from_slice(&filtered(line, above));
        above = line;
    }
    let mut out = SIGNATURE.to_vec();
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

/// The kit's images, decoded, with the size it does not have ([`HALVED`]).
fn images() -> Result<BTreeMap<u32, Vec<u8>>, String> {
    let dir = repo::path(SOURCE_DIR)?;
    let mut images = BTreeMap::new();
    for size in SOURCE_SIZES {
        let name = format!("{size}.png");
        let file = std::fs::read(dir.join(&name))
            .map_err(|error| format!("cannot read {SOURCE_DIR}/{name}: {error}"))?;
        let rgba = decode(&file, *size).map_err(|error| format!("{SOURCE_DIR}/{name}: {error}"))?;
        images.insert(*size, rgba);
    }
    let (half, whole) = HALVED;
    if let Some(rgba) = images.get(&whole) {
        let rgba = halve(rgba, whole);
        images.insert(half, rgba);
    }
    Ok(images)
}

/// Every icon file, by name, as the kit's images give it.
pub fn files() -> Result<BTreeMap<String, Vec<u8>>, String> {
    let images = images()?;
    let pngs: BTreeMap<u32, Vec<u8>> = images
        .iter()
        .map(|(size, rgba)| (*size, png(rgba, *size)))
        .collect();
    let mut files = BTreeMap::new();
    for size in PNG_SIZES {
        if let Some(data) = pngs.get(size) {
            files.insert(format!("firecraft-{size}.png"), data.clone());
        }
    }
    files.insert(String::from("firecraft.ico"), ico(&ico_images(&images)));
    let icns_images: Vec<(&[u8; 4], Vec<u8>)> = ICNS_TYPES
        .iter()
        .filter_map(|(kind, size)| Some((*kind, pngs.get(size)?.clone())))
        .collect();
    files.insert(String::from("FireCraft.icns"), icns(&icns_images));
    if let Some(rgba) = images.get(&WINDOW_SIZE) {
        files.insert(format!("firecraft-{WINDOW_SIZE}.rgba"), rgba.clone());
    }
    Ok(files)
}

/// `cargo xtask icon [--write]`.
pub fn run(write: bool) -> Result<(), String> {
    let dir = repo::path(DIR)?;
    let files = files()?;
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
            "{DIR}: the {} icon files are what the brand kit's images give",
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
        ICNS_TYPES, ICO_SIZES, PNG_SIZES, SIGNATURE, bitmap, decode, files, halve, ico, images, png,
    };
    use firecraft_testkit::covers;

    fn pixel(rgba: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * size + x) * 4) as usize;
        [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
    }

    /// An image with every kind of change between neighbors, and a transparent first pixel.
    fn sample(size: u32) -> Vec<u8> {
        let mut rgba: Vec<u8> = (0..size * size)
            .flat_map(|at| {
                let (x, y) = (at % size, at / size);
                [x * 9, y * 13, x * y * 31, 255].map(|value| (value % 256) as u8)
            })
            .collect();
        rgba[..4].fill(0);
        rgba
    }

    /// A PNG file of `color` type from unfiltered rows, with `extra` chunks before the pixels.
    fn file(
        size: u32,
        color: u8,
        interlace: u8,
        extra: &[(&[u8; 4], &[u8])],
        raw: &[u8],
    ) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        let mut header = [size.to_be_bytes(), size.to_be_bytes()].concat();
        header.extend_from_slice(&[8, color, 0, 0, interlace]);
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(raw, 6);
        let mut chunks: Vec<(&[u8; 4], &[u8])> = vec![(b"IHDR", &header)];
        chunks.extend_from_slice(extra);
        chunks.push((b"IDAT", &packed));
        chunks.push((b"IEND", &[]));
        for (kind, data) in chunks {
            out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            out.extend_from_slice(&[0; 4]);
        }
        out
    }

    /// The brand kit's icon, at every size the app uses: the whole square is painted, its corners
    /// are the guidelines' Coal, and the stack is in it from the gold top to the red base.
    #[test]
    fn every_size_is_the_brand_kits_opaque_square_with_the_stack_in_it() {
        covers!("PRD-043");
        let images = images().unwrap();
        for size in PNG_SIZES {
            let rgba = &images[size];
            assert_eq!(rgba.len(), (size * size * 4) as usize, "{size}");
            assert!(
                rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
                "{size}"
            );
            let edge = size - 1;
            for (x, y) in [(0, 0), (edge, 0), (0, edge), (edge, edge)] {
                let corner = pixel(rgba, *size, x, y);
                for (channel, coal) in corner.into_iter().zip([0x10_u8, 0x11, 0x16]) {
                    assert!(channel.abs_diff(coal) <= 12, "{size}: {corner:?}");
                }
            }
            let at = |share: f32| ((share * *size as f32) as u32).min(edge);
            let [r, g, b, _] = pixel(rgba, *size, at(0.5), at(0.45));
            assert!(
                r > 220 && g > 150 && b < 100,
                "{size}: gold, not {r} {g} {b}"
            );
            let [r, g, b, _] = pixel(rgba, *size, at(0.42), at(0.83));
            assert!(r > 140 && g < 90 && b < 90, "{size}: red, not {r} {g} {b}");
        }
    }

    #[test]
    fn a_png_written_here_reads_back_as_the_same_pixels() {
        covers!("PRD-043");
        for size in [2, 16, 24, 33] {
            let rgba = sample(size);
            assert_eq!(decode(&png(&rgba, size), size).unwrap(), rgba);
        }
    }

    #[test]
    fn reads_rgb_and_palette_images_and_refuses_what_it_does_not_take() {
        covers!("PRD-043");
        let rgb = [0, 1, 2, 3, 4, 5, 6, 0, 7, 8, 9, 10, 11, 12];
        assert_eq!(
            decode(&file(2, 2, 0, &[], &rgb), 2).unwrap(),
            [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
        let palette: (&[u8; 4], &[u8]) = (b"PLTE", &[9, 8, 7, 6, 5, 4]);
        let indexed = [0, 1, 0, 0, 0, 1];
        assert_eq!(
            decode(&file(2, 3, 0, &[palette], &indexed), 2).unwrap(),
            [6, 5, 4, 255, 9, 8, 7, 255, 9, 8, 7, 255, 6, 5, 4, 255]
        );
        for (what, bytes) in [
            ("not a PNG", b"GIF89a".to_vec()),
            ("another size", file(3, 2, 0, &[], &rgb)),
            ("interlaced", file(2, 2, 1, &[], &rgb)),
            ("gray", file(2, 0, 0, &[], &rgb)),
            ("transparency", file(2, 2, 0, &[(b"tRNS", &[0; 6])], &rgb)),
            (
                "no such color",
                file(2, 3, 0, &[palette], &[0, 2, 0, 0, 0, 1]),
            ),
            (
                "no such filter",
                file(2, 3, 0, &[palette], &[5, 1, 0, 0, 0, 1]),
            ),
            ("too few rows", file(2, 2, 0, &[], &rgb[..7])),
            ("too many rows", file(2, 2, 0, &[], &[rgb, rgb].concat())),
        ] {
            assert!(decode(&bytes, 2).is_err(), "{what}");
        }
        let whole = file(2, 2, 0, &[], &rgb);
        for length in 0..whole.len() {
            assert!(decode(&whole[..length], 2).is_err(), "cut at {length}");
        }
    }

    #[test]
    fn halving_averages_each_square_of_four_pixels() {
        covers!("PRD-043");
        let rgba: Vec<u8> = [0_u8, 10, 20, 31, 100, 100, 100, 101]
            .into_iter()
            .flat_map(|value| [value, 0, value, 255])
            .collect();
        // Two rows of four: the squares are 0, 10, 100, 100 and 20, 31, 100, 101.
        assert_eq!(halve(&rgba, 4), [53, 0, 53, 255, 63, 0, 63, 255]);
    }

    #[test]
    fn writes_valid_png_ico_and_icns_containers() {
        covers!("PRD-043");
        let rgba = sample(16);
        let image = png(&rgba, 16);
        assert!(image.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x10\0\0\0\x10\x08\x06"));
        assert!(image.ends_with(b"IEND\xae\x42\x60\x82"));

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
        // The mask is bottom-up too. Only the top left pixel is transparent, so the first bit of
        // the last row is the one that is set.
        let mask = &bmp[40 + 1024..];
        assert_eq!(mask[15 * 4], 0x80);
        assert_eq!(mask.iter().map(|byte| byte.count_ones()).sum::<u32>(), 1);

        let icon = ico(&[(16, bmp.clone()), (256, image.clone())]);
        assert_eq!(&icon[..6], &[0, 0, 1, 0, 2, 0]);
        assert_eq!(&icon[6..10], &[16, 16, 0, 0]);
        assert_eq!(&icon[22..26], &[0, 0, 0, 0]);
        let first = u32::from_le_bytes(icon[18..22].try_into().unwrap()) as usize;
        assert_eq!(first, 6 + 2 * 16);
        assert_eq!(&icon[first..first + bmp.len()], bmp.as_slice());

        assert_eq!(png(&rgba, 16), image, "the same pixels give the same file");
    }

    /// One test for everything read from the full set of files, because building the large ones
    /// takes seconds without optimization.
    #[test]
    fn the_files_hold_the_kits_pixels_in_each_platforms_container_and_no_metadata() {
        covers!("PRD-043");
        let all = files().unwrap();
        let images = images().unwrap();
        for size in PNG_SIZES {
            let image = &all[&format!("firecraft-{size}.png")];
            assert_eq!(decode(image, *size).unwrap(), images[size], "{size}");
            for kind in [b"tEXt", b"tIME", b"caBX"] {
                assert!(!image.windows(4).any(|window| window == kind), "{size}");
            }
        }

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
        assert_eq!(all["firecraft-64.rgba"], images[&64]);
    }
}
