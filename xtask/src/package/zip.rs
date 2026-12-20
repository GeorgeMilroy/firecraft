//! Zip archives, written so that the same files always give the same bytes (REL-010): entries in
//! sorted order, every time stamp the same (1980-01-01 00:00, the earliest a zip can hold), no
//! extra fields, and each entry deflated (miniz_oxide, level 9) unless that would not make it
//! smaller. A program is marked executable for Unix systems; nothing else of the file system is
//! recorded.
//!
//! The reader exists to verify an archive this program wrote: it reads the central directory,
//! refuses a name that would leave the folder it is unpacked into, and checks every entry's
//! CRC-32 and size.

use std::collections::BTreeMap;

/// The files of an archive: the path inside it (with `/`) and the bytes.
pub type Entries = BTreeMap<String, Vec<u8>>;

/// The DOS time and date of every entry: 00:00 on 1980-01-01.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = (1 << 5) | 1;
/// General-purpose flag: the name is UTF-8.
const UTF8_NAME: u16 = 1 << 11;
/// Version needed to extract: 2.0 (deflate).
const VERSION_NEEDED: u16 = 20;
/// Version made by: Unix (3) in the high byte, so that the mode in the external attributes is
/// read, and 2.0.
const VERSION_MADE_BY: u16 = (3 << 8) | 20;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// The largest entry or archive this writer handles: zip64 is not written.
const LIMIT: usize = 0xFFFF_FFFE;
/// The largest unpacked entry the reader accepts.
const READ_LIMIT: usize = 1 << 30;

/// The CRC-32 of zip and PNG (IEEE 802.3, reflected, polynomial 0xEDB88320).
pub fn crc32(bytes: &[u8]) -> u32 {
    crc32_update(0, bytes)
}

/// Continues a CRC-32 over more bytes: `crc32_update(crc32(a), b) == crc32(a ++ b)`.
pub fn crc32_update(previous: u32, bytes: &[u8]) -> u32 {
    let mut crc = !previous;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn push16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn small<T: TryFrom<usize>>(value: usize, what: &str) -> Result<T, String> {
    T::try_from(value).map_err(|_| format!("{what} is too large for a zip archive"))
}

/// Whether an entry is marked executable: the programs of the archive.
fn is_program(name: &str) -> bool {
    name.ends_with(".exe") || name.ends_with("/firecraft") || name.ends_with("/firecraft-cli")
}

/// A name the reader and every unpacking program agree on: relative, with `/`, no empty, `.` or
/// `..` component.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\\')
        && !name.contains(':')
        && !name.starts_with('/')
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The archive of `entries`.
pub fn write(entries: &Entries) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, bytes) in entries {
        if !valid_name(name) {
            return Err(format!("`{name}` cannot be the name of a zip entry"));
        }
        if bytes.len() > LIMIT {
            return Err(format!("{name} is too large for a zip archive"));
        }
        let deflated = miniz_oxide::deflate::compress_to_vec(bytes, 9);
        let (method, data) = if deflated.len() < bytes.len() {
            (DEFLATED, deflated)
        } else {
            (STORED, bytes.clone())
        };
        let crc = crc32(bytes);
        let offset: u32 = small(out.len(), "the archive")?;
        let name_len: u16 = small(name.len(), name)?;
        let packed: u32 = small(data.len(), name)?;
        let unpacked: u32 = small(bytes.len(), name)?;
        // The local file header.
        push32(&mut out, 0x0403_4b50);
        push16(&mut out, VERSION_NEEDED);
        push16(&mut out, UTF8_NAME);
        push16(&mut out, method);
        push16(&mut out, DOS_TIME);
        push16(&mut out, DOS_DATE);
        push32(&mut out, crc);
        push32(&mut out, packed);
        push32(&mut out, unpacked);
        push16(&mut out, name_len);
        push16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&data);
        // Its central directory record.
        let mode: u32 = if is_program(name) {
            0o100_755
        } else {
            0o100_644
        };
        push32(&mut central, 0x0201_4b50);
        push16(&mut central, VERSION_MADE_BY);
        push16(&mut central, VERSION_NEEDED);
        push16(&mut central, UTF8_NAME);
        push16(&mut central, method);
        push16(&mut central, DOS_TIME);
        push16(&mut central, DOS_DATE);
        push32(&mut central, crc);
        push32(&mut central, packed);
        push32(&mut central, unpacked);
        push16(&mut central, name_len);
        push16(&mut central, 0); // extra field
        push16(&mut central, 0); // comment
        push16(&mut central, 0); // disk number
        push16(&mut central, 0); // internal attributes
        push32(&mut central, mode << 16);
        push32(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
    }
    let count: u16 = small(entries.len(), "the number of entries")?;
    let central_offset: u32 = small(out.len(), "the archive")?;
    let central_size: u32 = small(central.len(), "the central directory")?;
    out.extend_from_slice(&central);
    push32(&mut out, 0x0605_4b50);
    push16(&mut out, 0);
    push16(&mut out, 0);
    push16(&mut out, count);
    push16(&mut out, count);
    push32(&mut out, central_size);
    push32(&mut out, central_offset);
    push16(&mut out, 0);
    if out.len() > LIMIT {
        return Err(String::from("the archive is too large for a zip archive"));
    }
    Ok(out)
}

const TRUNCATED: &str = "a truncated archive";

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    let end = at.checked_add(2).ok_or(TRUNCATED)?;
    match bytes.get(at..end) {
        Some(&[low, high]) => Ok(u16::from_le_bytes([low, high])),
        _ => Err(String::from(TRUNCATED)),
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    let low = u16_at(bytes, at)?;
    let high = u16_at(bytes, at.checked_add(2).ok_or(TRUNCATED)?)?;
    Ok(u32::from(low) | (u32::from(high) << 16))
}

fn field32(bytes: &[u8], at: usize, offset: usize) -> Result<usize, String> {
    let at = at.checked_add(offset).ok_or(TRUNCATED)?;
    usize::try_from(u32_at(bytes, at)?).map_err(|_| String::from(TRUNCATED))
}

fn field16(bytes: &[u8], at: usize, offset: usize) -> Result<usize, String> {
    let at = at.checked_add(offset).ok_or(TRUNCATED)?;
    Ok(usize::from(u16_at(bytes, at)?))
}

/// The entries of an archive, each checked against its CRC-32 and size.
pub fn read(bytes: &[u8]) -> Result<Entries, String> {
    // The end of central directory record: 22 bytes, without a comment.
    let end = bytes
        .len()
        .checked_sub(22)
        .ok_or("not a zip archive: too short")?;
    if u32_at(bytes, end)? != 0x0605_4b50 {
        return Err(String::from(
            "not a zip archive this program wrote: no end record without a comment",
        ));
    }
    let count = field16(bytes, end, 10)?;
    let mut at = field32(bytes, end, 16)?;
    let mut entries = Entries::new();
    for _ in 0..count {
        if u32_at(bytes, at)? != 0x0201_4b50 {
            return Err(String::from("a damaged central directory"));
        }
        let method = u16_at(bytes, at.saturating_add(10))?;
        let crc = u32_at(bytes, at.saturating_add(16))?;
        let packed = field32(bytes, at, 20)?;
        let unpacked = field32(bytes, at, 24)?;
        let name_len = field16(bytes, at, 28)?;
        let extra_len = field16(bytes, at, 30)?;
        let comment_len = field16(bytes, at, 32)?;
        let local = field32(bytes, at, 42)?;
        let name_start = at.saturating_add(46);
        let name = bytes
            .get(name_start..name_start.saturating_add(name_len))
            .ok_or("a truncated central directory")?;
        let name = String::from_utf8(name.to_vec())
            .map_err(|_| String::from("an entry name that is not UTF-8"))?;
        if !valid_name(&name) {
            return Err(format!(
                "the entry `{name}` would be unpacked outside its folder"
            ));
        }
        if u32_at(bytes, local)? != 0x0403_4b50 {
            return Err(format!("{name}: no local header where the directory says"));
        }
        let data_start = local
            .saturating_add(30)
            .saturating_add(field16(bytes, local, 26)?)
            .saturating_add(field16(bytes, local, 28)?);
        let data = bytes
            .get(data_start..data_start.saturating_add(packed))
            .ok_or_else(|| format!("{name}: truncated"))?;
        let contents = match method {
            STORED => data.to_vec(),
            DEFLATED => miniz_oxide::inflate::decompress_to_vec_with_limit(data, READ_LIMIT)
                .map_err(|error| format!("{name}: cannot be inflated ({error:?})"))?,
            other => return Err(format!("{name}: unknown compression method {other}")),
        };
        if contents.len() != unpacked || crc32(&contents) != crc {
            return Err(format!("{name}: its size or CRC-32 does not match"));
        }
        if entries.insert(name.clone(), contents).is_some() {
            return Err(format!("{name} is in the archive twice"));
        }
        at = name_start
            .saturating_add(name_len)
            .saturating_add(extra_len)
            .saturating_add(comment_len);
    }
    Ok(entries)
}

/// Unpacks `entries` under `dir`, which must exist.
pub fn unpack(entries: &Entries, dir: &std::path::Path) -> Result<(), String> {
    for (name, bytes) in entries {
        if !valid_name(name) {
            return Err(format!("`{name}` would be unpacked outside its folder"));
        }
        let mut path = dir.to_path_buf();
        path.extend(name.split('/'));
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create the folder of {name}: {error}"))?;
        }
        std::fs::write(&path, bytes).map_err(|error| format!("cannot unpack {name}: {error}"))?;
        #[cfg(unix)]
        if is_program(name) {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .map_err(|error| format!("cannot mark {name} executable: {error}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Entries, crc32, crc32_update, read, valid_name, write};
    use firecraft_testkit::covers;

    fn entries() -> Entries {
        Entries::from([
            (
                String::from("FireCraft/firecraft.exe"),
                b"MZ program".repeat(50),
            ),
            (String::from("FireCraft/NOTICE"), b"notice".to_vec()),
            (String::from("FireCraft/empty"), Vec::new()),
        ])
    }

    #[test]
    fn computes_the_standard_crc_32() {
        covers!("REL-010");
        // The check value of CRC-32/ISO-HDLC.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32_update(crc32(b"1234"), b"56789"), 0xCBF4_3926);
    }

    #[test]
    fn the_same_files_give_the_same_archive_which_reads_back() {
        covers!("REL-010");
        let first = write(&entries()).unwrap();
        assert_eq!(first, write(&entries()).unwrap());
        assert_eq!(read(&first).unwrap(), entries());
        // A repeated program is deflated.
        assert!(first.len() < 400, "{}", first.len());
        // The entries come in sorted order.
        let notice = first.windows(16).position(|w| w == b"FireCraft/NOTICE");
        let program = first.windows(13).position(|w| w == b"FireCraft/fir");
        assert!(notice < program);
    }

    #[test]
    fn a_damaged_archive_or_an_escaping_name_is_refused() {
        covers!("REL-010");
        let mut damaged = write(&entries()).unwrap();
        let at = damaged.windows(6).position(|w| w == b"notice").unwrap();
        damaged[at] = b'N';
        assert!(read(&damaged).unwrap_err().contains("CRC-32"));
        assert!(read(b"not a zip archive at all, not at all").is_err());
        for name in ["../x", "/x", "a//b", "a/./b", "C:x", "a\\b", ""] {
            assert!(!valid_name(name), "{name}");
            assert!(write(&Entries::from([(name.to_owned(), Vec::new())])).is_err());
        }
        assert!(valid_name("FireCraft-0.0.1-web/site/index.html"));
    }
}
