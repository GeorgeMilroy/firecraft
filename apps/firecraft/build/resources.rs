//! The Windows resources of `firecraft.exe` (PRD-043, REL-010): the app's icon, which Explorer,
//! the taskbar and the Start menu show, and the version information that the file's properties
//! show. They are written as a compiled resource file (`.res`), which the MSVC linker takes as an
//! input like an object file, so no resource compiler runs at build time.
//!
//! The format is Microsoft's "resource file format": an empty entry first, then one entry per
//! resource, each a header (size of the data, size of the header, type, name, flags, language)
//! followed by the data, both padded to four bytes. The icon arrives as the `.ico` file that
//! `cargo xtask icon --write` renders; its images become `RT_ICON` resources and its directory an
//! `RT_GROUP_ICON` resource. No manifest is written: the window sets its DPI awareness itself at
//! run time, and a 64-bit program gets no installer detection or file virtualization to opt out
//! of.
//!
//! This file is compiled twice: into the build script, which writes the resources, and into the
//! app's unit tests, which read them back.

/// `RT_ICON`, one image of the icon.
const RT_ICON: u16 = 3;
/// `RT_GROUP_ICON`, the icon's directory of images.
const RT_GROUP_ICON: u16 = 14;
/// `RT_VERSION`, the version information.
const RT_VERSION: u16 = 16;
/// The name (an ordinal) of the icon group and of the version information.
const FIRST: u16 = 1;
/// English (United States), the language `rc` gives resources by default.
const LANGUAGE: u16 = 0x0409;
/// The code page of the strings: Unicode (UTF-16).
const CODE_PAGE: u16 = 0x04B0;
/// `MOVEABLE | PURE | DISCARDABLE`, the flags `rc` gives these resources.
const FLAGS: u16 = 0x1030;

/// What the version information says besides the version itself.
pub struct Product<'a> {
    pub name: &'a str,
    pub file_name: &'a str,
    pub copyright: &'a str,
}

/// The resource file for the icon file `ico` and the program version `version` (`X.Y.Z`).
pub fn resources(ico: &[u8], version: &str, product: &Product<'_>) -> Result<Vec<u8>, String> {
    let images = icon_images(ico)?;
    let mut out = Vec::new();
    entry(&mut out, 0, 0, 0, 0, &[])?;
    let mut group = Vec::new();
    push16(&mut group, 0);
    push16(&mut group, 1);
    push16(
        &mut group,
        u16_of(images.len(), "the number of icon images")?,
    );
    for (index, (directory_entry, image)) in images.iter().enumerate() {
        let id = u16_of(index.saturating_add(1), "an icon image's number")?;
        entry(&mut out, RT_ICON, id, FLAGS, LANGUAGE, image)?;
        group.extend_from_slice(directory_entry);
        push16(&mut group, id);
    }
    entry(&mut out, RT_GROUP_ICON, FIRST, FLAGS, LANGUAGE, &group)?;
    let info = version_info(version, product)?;
    entry(&mut out, RT_VERSION, FIRST, FLAGS, LANGUAGE, &info)?;
    Ok(out)
}

/// An image of an icon file and the first 12 bytes of its directory entry.
type IconImage<'a> = ([u8; 12], &'a [u8]);

/// The images of an icon file, each with the first 12 bytes of its directory entry (sizes,
/// colors, planes, bits per pixel and length), which the icon group repeats.
fn icon_images(ico: &[u8]) -> Result<Vec<IconImage<'_>>, String> {
    let header = ico
        .get(..6)
        .ok_or("the icon file is shorter than its header")?;
    if header.get(..4) != Some(&[0, 0, 1, 0][..]) {
        return Err(String::from(
            "the icon file does not start with an icon header",
        ));
    }
    let count = usize::from(read16(ico, 4)?);
    if count == 0 {
        return Err(String::from("the icon file holds no image"));
    }
    let mut images = Vec::new();
    for index in 0..count {
        let at = index.saturating_mul(16).saturating_add(6);
        let entry: [u8; 12] = ico
            .get(at..at.saturating_add(12))
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or("the icon file's directory is cut short")?;
        let length = usize::try_from(read32(ico, at.saturating_add(8))?)
            .map_err(|_| "an icon image is too long")?;
        let offset = usize::try_from(read32(ico, at.saturating_add(12))?)
            .map_err(|_| "an icon image's offset is too large")?;
        let image = ico
            .get(offset..offset.saturating_add(length))
            .ok_or("an icon image lies outside the icon file")?;
        images.push((entry, image));
    }
    Ok(images)
}

/// Appends one resource: its header, then its data, each padded to four bytes.
fn entry(
    out: &mut Vec<u8>,
    kind: u16,
    name: u16,
    flags: u16,
    language: u16,
    data: &[u8],
) -> Result<(), String> {
    push32(out, u32_of(data.len(), "a resource")?);
    push32(out, 32); // the header's size, with an ordinal type and an ordinal name
    for ordinal in [kind, name] {
        push16(out, 0xFFFF);
        push16(out, ordinal);
    }
    push32(out, 0); // data version
    push16(out, flags);
    push16(out, language);
    push32(out, 0); // version
    push32(out, 0); // characteristics
    out.extend_from_slice(data);
    pad(out);
    Ok(())
}

/// The `VS_VERSIONINFO` structure: the fixed information, then the strings in English
/// (United States) and Unicode, then the translation they are in.
fn version_info(version: &str, product: &Product<'_>) -> Result<Vec<u8>, String> {
    let parts: Vec<u16> = version
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(|_| format!("the version {version} is not X.Y.Z"))?;
    let &[major, minor, patch] = parts.as_slice() else {
        return Err(format!("the version {version} is not X.Y.Z"));
    };
    let most = (u32::from(major) << 16) | u32::from(minor);
    let least = u32::from(patch) << 16;
    let mut fixed = Vec::new();
    for value in [
        0xFEEF_04BD, // signature
        0x0001_0000, // structure version 1.0
        most,        // file version
        least,
        most, // product version
        least,
        0x3F,        // the flags that are defined
        0,           // no flag set: not a debug, patched, pre-release or private build
        0x0004_0004, // VOS_NT_WINDOWS32
        1,           // VFT_APP
        0,           // no subtype
        0,           // no file date
        0,
    ] {
        push32(&mut fixed, value);
    }
    let strings = [
        ("FileDescription", product.name),
        ("FileVersion", version),
        ("InternalName", product.name),
        ("LegalCopyright", product.copyright),
        ("OriginalFilename", product.file_name),
        ("ProductName", product.name),
        ("ProductVersion", version),
    ];
    let mut table = Vec::new();
    for (key, value) in strings {
        let text = utf16(value);
        let length = u16_of(text.len() / 2, "a version string")?;
        table.push(node(key, 1, length, &text, &[])?);
    }
    let table_key = format!("{LANGUAGE:04X}{CODE_PAGE:04X}");
    let string_table = node(&table_key, 1, 0, &[], &table)?;
    let string_file_info = node("StringFileInfo", 1, 0, &[], &[string_table])?;
    let mut translation = Vec::new();
    push16(&mut translation, LANGUAGE);
    push16(&mut translation, CODE_PAGE);
    let var = node("Translation", 0, 4, &translation, &[])?;
    let var_file_info = node("VarFileInfo", 1, 0, &[], &[var])?;
    node(
        "VS_VERSION_INFO",
        0,
        52,
        &fixed,
        &[string_file_info, var_file_info],
    )
}

/// One block of the version information: its length, the length of its value (in bytes for
/// binary values, in characters for text), its type (1 for text), its key, its value and its
/// children, each starting on a four-byte boundary.
fn node(
    key: &str,
    kind: u16,
    value_length: u16,
    value: &[u8],
    children: &[Vec<u8>],
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    push16(&mut out, 0); // the length, filled in below
    push16(&mut out, value_length);
    push16(&mut out, kind);
    out.extend_from_slice(&utf16(key));
    pad(&mut out);
    out.extend_from_slice(value);
    for child in children {
        pad(&mut out);
        out.extend_from_slice(child);
    }
    let length = u16_of(out.len(), "a version block")?.to_le_bytes();
    if let Some(first) = out.get_mut(..2) {
        first.copy_from_slice(&length);
    }
    Ok(out)
}

/// `text` in UTF-16, little-endian, with its terminating zero.
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn push16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn u16_of(value: usize, what: &str) -> Result<u16, String> {
    u16::try_from(value).map_err(|_| format!("{what} is too long for a resource"))
}

fn u32_of(value: usize, what: &str) -> Result<u32, String> {
    u32::try_from(value).map_err(|_| format!("{what} is too long for a resource"))
}

/// The little-endian `u16` at `at`.
pub fn read16(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at.saturating_add(2))
        .and_then(|b| b.try_into().ok())
        .map(u16::from_le_bytes)
        .ok_or_else(|| format!("no two bytes at {at}"))
}

/// The little-endian `u32` at `at`.
pub fn read32(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at.saturating_add(4))
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| format!("no four bytes at {at}"))
}
