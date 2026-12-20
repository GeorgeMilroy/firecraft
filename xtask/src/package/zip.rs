//! Zip archives, written so that the same files always give the same bytes (REL-010): entries in
//! sorted order, every time stamp the same (1980-01-01 00:00, the earliest a zip can hold), no
//! extra fields, and each entry deflated (miniz_oxide, level 9) unless that would not make it
//! smaller. A program is marked executable for Unix systems; nothing else of the file system is
//! recorded.
//!
//! The reader exists to verify an archive this program wrote, and it reads it the way every
//! unpacking program must agree with: by the central directory, and by the local headers in
//! order. Each local header must repeat its directory entry (name, method, flags, CRC-32 and
//! sizes); the local entries must fill the file from offset zero up to the central directory,
//! in the directory's order, with no gap, overlap or byte that no entry claims; the directory must
//! end where the end record starts, and the end record must end the file, with no comment. So an
//! unpacking program that reads the local headers one after another finds the same files as one
//! that reads the directory. Encryption, data descriptors, extra fields and comments, which this
//! writer never writes, are refused, and so is a name that would leave the folder it is unpacked
//! into; every entry's CRC-32 and size are checked against its unpacked bytes. An entry is never
//! inflated past the size its headers declare, which may not pass a limit for one entry, and the
//! declared sizes of all entries together may not pass a limit for the archive, checked before
//! the entry that would pass it is unpacked: what reading takes in memory is bounded by those
//! limits, not by what a small archive could expand to. Names that would
//! land on one path where case is ignored, or that end in `.` or a space, are refused by both.
//! Last, the files read are written again, and the archive must be, byte for byte, what the
//! writer makes of them: the reader accepts exactly the writer's output, so no field it does not
//! compare one by one (attributes, versions, time stamps, bytes after a deflated stream) can
//! carry anything.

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
/// The most the reader unpacks from one archive, all entries together. Every entry is held in
/// memory until the archive is written again and compared, so the sizes the headers declare are
/// added up and the entry that would pass this is refused before it is unpacked.
const TOTAL_READ_LIMIT: usize = 1 << 31;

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
/// `..` component, and no component that ends in `.` or a space, which Windows drops when it
/// creates the file, so that two names could land on one file.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\\')
        && !name.contains(':')
        && !name.starts_with('/')
        && name.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with('.')
                && !part.ends_with(' ')
        })
}

/// Refuses names that land on one path where the file system ignores case (Windows and macOS by
/// default), and a file that is also a folder of another entry: unpacked there, one would
/// replace or hide the other.
pub fn distinct_names<'a>(names: impl IntoIterator<Item = &'a String>) -> Result<(), String> {
    // Every path an entry needs, the folders above it and itself, by its case-folded form.
    let mut paths: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for name in names {
        let parts: Vec<&str> = name.split('/').collect();
        for end in 1..=parts.len() {
            let path = parts.get(..end).unwrap_or_default().join("/");
            let is_file = end == parts.len();
            match paths.get(&path.to_lowercase()) {
                Some((seen, seen_file)) if *seen != path || (*seen_file || is_file) => {
                    return Err(format!(
                        "`{seen}` and `{path}` would be one path where the file system ignores \
                         case, or a file and a folder at once"
                    ));
                }
                Some(_) => {}
                None => {
                    paths.insert(path.to_lowercase(), (path, is_file));
                }
            }
        }
    }
    Ok(())
}

/// The archive of `entries`.
pub fn write(entries: &Entries) -> Result<Vec<u8>, String> {
    distinct_names(entries.keys())?;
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

/// General-purpose flags: bit 0, the entry is encrypted; bit 3, its CRC-32 and sizes follow the
/// data in a data descriptor; bit 6, strong encryption; bit 13, the central directory is
/// encrypted.
const ENCRYPTED: u16 = 1 | (1 << 6) | (1 << 13);
const DATA_DESCRIPTOR: u16 = 1 << 3;
/// The flags the reader accepts: the UTF-8 name, and bits 1 and 2, which only say how hard a
/// deflated entry was compressed.
const ACCEPTED_FLAGS: u16 = UTF8_NAME | (1 << 1) | (1 << 2);

/// The fields of a central directory record or a local header that must agree.
#[derive(Debug, PartialEq, Eq)]
struct Header<'a> {
    flags: u16,
    method: u16,
    crc: u32,
    packed: usize,
    unpacked: usize,
    name: &'a [u8],
}

/// Refuses the flags of an entry that this reader does not read as plain data.
fn check_flags(flags: u16, what: &str) -> Result<(), String> {
    if flags & ENCRYPTED != 0 {
        return Err(format!("{what} is encrypted"));
    }
    if flags & DATA_DESCRIPTOR != 0 {
        return Err(format!(
            "{what} has a data descriptor: its CRC-32 and sizes are not in its header"
        ));
    }
    if flags & !ACCEPTED_FLAGS != 0 {
        return Err(format!("{what} has the unknown flags {flags:#06x}"));
    }
    Ok(())
}

/// The entries of an archive: see the module documentation for what is checked.
pub fn read(bytes: &[u8]) -> Result<Entries, String> {
    read_within(bytes, READ_LIMIT, TOTAL_READ_LIMIT)
}

/// Inflates one entry to at most one byte past `declared`, the size its headers give, so that
/// what it takes in memory is bounded by what it declares and not by what its data would
/// expand to (deflate expands about a thousand times at most).
fn inflate(data: &[u8], declared: usize, name: &str) -> Result<Vec<u8>, String> {
    let past = || format!("{name}: inflates to more than the {declared} bytes its headers declare");
    match miniz_oxide::inflate::decompress_to_vec_with_limit(data, declared.saturating_add(1)) {
        Ok(contents) if contents.len() > declared => Err(past()),
        Ok(contents) => Ok(contents),
        Err(error) if error.status == miniz_oxide::inflate::TINFLStatus::HasMoreOutput => {
            Err(past())
        }
        Err(error) => Err(format!("{name}: cannot be inflated ({:?})", error.status)),
    }
}

/// [`read`], with the largest entry and the most that all entries together may unpack to.
fn read_within(bytes: &[u8], entry_limit: usize, total_limit: usize) -> Result<Entries, String> {
    // The end of central directory record: 22 bytes, without a comment, at the very end.
    let end = bytes
        .len()
        .checked_sub(22)
        .ok_or("not a zip archive: too short")?;
    if u32_at(bytes, end)? != 0x0605_4b50 {
        return Err(String::from(
            "not a zip archive this program wrote: the file does not end with an end record \
             without a comment",
        ));
    }
    if field16(bytes, end, 20)? != 0 {
        return Err(String::from("the archive has a comment"));
    }
    if field16(bytes, end, 4)? != 0 || field16(bytes, end, 6)? != 0 {
        return Err(String::from("the archive spans more than one disk"));
    }
    let count = field16(bytes, end, 10)?;
    if field16(bytes, end, 8)? != count {
        return Err(String::from(
            "the end record gives two different numbers of entries",
        ));
    }
    let directory_size = field32(bytes, end, 12)?;
    let directory = field32(bytes, end, 16)?;
    if directory.checked_add(directory_size) != Some(end) {
        return Err(String::from(
            "the central directory does not end where the end record starts",
        ));
    }
    let mut at = directory;
    // Where the next local entry must start: the first at offset zero, each right after the one
    // before, in the directory's order.
    let mut next_local = 0_usize;
    // What the entries read so far declare, unpacked: every one of them stays in memory.
    let mut unpacked_total = 0_usize;
    let mut entries = Entries::new();
    for _ in 0..count {
        if at >= end || u32_at(bytes, at)? != 0x0201_4b50 {
            return Err(String::from("a damaged central directory"));
        }
        let name_len = field16(bytes, at, 28)?;
        let name_start = at.saturating_add(46);
        let central = Header {
            flags: u16_at(bytes, at.saturating_add(8))?,
            method: u16_at(bytes, at.saturating_add(10))?,
            crc: u32_at(bytes, at.saturating_add(16))?,
            packed: field32(bytes, at, 20)?,
            unpacked: field32(bytes, at, 24)?,
            name: bytes
                .get(name_start..name_start.saturating_add(name_len))
                .ok_or("a truncated central directory")?,
        };
        let name = String::from_utf8(central.name.to_vec())
            .map_err(|_| String::from("an entry name that is not UTF-8"))?;
        if !valid_name(&name) {
            return Err(format!(
                "the entry `{name}` would be unpacked outside its folder"
            ));
        }
        check_flags(central.flags, &name)?;
        if field16(bytes, at, 30)? != 0 || field16(bytes, at, 32)? != 0 {
            return Err(format!(
                "{name}: its directory entry has an extra field or a comment, which this \
                 program never writes"
            ));
        }
        if field16(bytes, at, 34)? != 0 {
            return Err(format!("{name}: on another disk"));
        }
        let local = field32(bytes, at, 42)?;
        if local != next_local {
            return Err(format!(
                "{name}: its local header is at byte {local}, but the entry before it ends at \
                 byte {next_local}: the local entries must follow one another with nothing \
                 between, around or over them"
            ));
        }
        if u32_at(bytes, local)? != 0x0403_4b50 {
            return Err(format!("{name}: no local header where the directory says"));
        }
        let local_name_len = field16(bytes, local, 26)?;
        let local_name_start = local.saturating_add(30);
        let local_header = Header {
            flags: u16_at(bytes, local.saturating_add(6))?,
            method: u16_at(bytes, local.saturating_add(8))?,
            crc: u32_at(bytes, local.saturating_add(14))?,
            packed: field32(bytes, local, 18)?,
            unpacked: field32(bytes, local, 22)?,
            name: bytes
                .get(local_name_start..local_name_start.saturating_add(local_name_len))
                .ok_or_else(|| format!("{name}: a truncated local header"))?,
        };
        if local_header != central {
            return Err(format!(
                "{name}: its local header does not repeat its directory entry (name, method, \
                 flags, CRC-32 and sizes)"
            ));
        }
        if field16(bytes, local, 28)? != 0 {
            return Err(format!(
                "{name}: its local header has an extra field, which this program never writes"
            ));
        }
        let data_start = local_name_start.saturating_add(local_name_len);
        let data_end = data_start.saturating_add(central.packed);
        if data_end > directory {
            return Err(format!("{name}: its data runs into the central directory"));
        }
        let data = bytes
            .get(data_start..data_end)
            .ok_or_else(|| format!("{name}: truncated"))?;
        // The sizes are compared before anything is unpacked: an entry is never inflated past
        // what it declares, nor an archive past what all its entries declare together.
        if central.unpacked > entry_limit {
            return Err(format!(
                "{name}: its headers declare {} bytes unpacked, more than the {entry_limit} the \
                 reader accepts for one entry",
                central.unpacked
            ));
        }
        unpacked_total = unpacked_total
            .checked_add(central.unpacked)
            .filter(|total| *total <= total_limit)
            .ok_or_else(|| {
                format!(
                    "{name}: with its {} bytes, the entries would unpack to more than the \
                     {total_limit} bytes the reader accepts for one archive",
                    central.unpacked
                )
            })?;
        let contents = match central.method {
            STORED => data.to_vec(),
            DEFLATED => inflate(data, central.unpacked, &name)?,
            other => return Err(format!("{name}: unknown compression method {other}")),
        };
        if contents.len() != central.unpacked || crc32(&contents) != central.crc {
            return Err(format!("{name}: its size or CRC-32 does not match"));
        }
        if entries.insert(name.clone(), contents).is_some() {
            return Err(format!("{name} is in the archive twice"));
        }
        next_local = data_end;
        at = name_start.saturating_add(name_len);
    }
    if next_local != directory {
        return Err(format!(
            "bytes {next_local} to {directory}, before the central directory, belong to no entry"
        ));
    }
    if at != end {
        return Err(String::from(
            "the central directory holds more than its entries",
        ));
    }
    distinct_names(entries.keys())?;
    // The writer gives one archive for one set of files, so the reader accepts exactly that
    // archive: whatever the checks above do not compare (the attributes, such as a symbolic link
    // in the mode, the versions, the time stamps, or bytes hidden after a deflated stream inside
    // its packed size) differs from it.
    if write(&entries)? != bytes {
        return Err(String::from(
            "the archive is not the one this program writes for the files it holds: a field the \
             writer sets (attributes, versions, time stamps) or the compressed data differs",
        ));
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
    #![allow(
        clippy::arithmetic_side_effects,
        reason = "test code; a wrong offset fails the test"
    )]

    use super::{Entries, READ_LIMIT, crc32, crc32_update, read, read_within, valid_name, write};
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

    /// The local and directory offsets of the archive's entries, and the directory's offset.
    fn layout(archive: &[u8]) -> (Vec<usize>, Vec<usize>, usize) {
        let end = archive.len() - 22;
        let count = usize::from(u16::from_le_bytes([archive[end + 10], archive[end + 11]]));
        let directory = u32::from_le_bytes(archive[end + 16..end + 20].try_into().unwrap());
        let directory = usize::try_from(directory).unwrap();
        let (mut locals, mut records) = (Vec::new(), Vec::new());
        let mut at = directory;
        for _ in 0..count {
            records.push(at);
            let offset = u32::from_le_bytes(archive[at + 42..at + 46].try_into().unwrap());
            locals.push(usize::try_from(offset).unwrap());
            let name_len = usize::from(u16::from_le_bytes([archive[at + 28], archive[at + 29]]));
            at += 46 + name_len;
        }
        (locals, records, directory)
    }

    fn put32(archive: &mut [u8], at: usize, value: usize) {
        archive[at..at + 4].copy_from_slice(&u32::try_from(value).unwrap().to_le_bytes());
    }

    /// `archive` with `junk` inserted at byte `at`, and every offset past it moved, so that only
    /// the inserted bytes are wrong.
    fn with_inserted(archive: &[u8], at: usize, junk: &[u8]) -> Vec<u8> {
        let (locals, records, directory) = layout(archive);
        let mut out = archive[..at].to_vec();
        out.extend_from_slice(junk);
        out.extend_from_slice(&archive[at..]);
        let moved = |offset: usize| {
            if offset >= at {
                offset + junk.len()
            } else {
                offset
            }
        };
        for (local, record) in locals.iter().zip(&records) {
            put32(&mut out, moved(*record) + 42, moved(*local));
        }
        let end = out.len() - 22;
        put32(&mut out, end + 16, moved(directory));
        out
    }

    #[test]
    fn the_local_headers_must_repeat_the_directory() {
        covers!("REL-010");
        let archive = write(&entries()).unwrap();
        let (locals, _, _) = layout(&archive);
        let first = locals[0];
        // Name, method, flags, CRC-32, packed and unpacked size of the first local header.
        for (field, at, value) in [
            ("name", first + 30, b'x'),
            ("method", first + 8, 9),
            ("flags", first + 7, 0),
            ("CRC-32", first + 14, 0x55),
            ("packed size", first + 18, 0x55),
            ("unpacked size", first + 22, 0x55),
        ] {
            let mut changed = archive.clone();
            assert_ne!(changed[at], value, "{field}");
            changed[at] = value;
            let problem = read(&changed).unwrap_err();
            assert!(
                problem.contains("does not repeat its directory entry"),
                "{field}: {problem}"
            );
        }
    }

    #[test]
    fn every_byte_before_the_directory_belongs_to_one_entry_in_order() {
        covers!("REL-010");
        let archive = write(&entries()).unwrap();
        let (locals, records, directory) = layout(&archive);
        // Bytes before the first entry, between two entries, and before the directory.
        for at in [0, locals[1], directory] {
            let changed = with_inserted(&archive, at, b"hidden");
            let problem = read(&changed).unwrap_err();
            assert!(
                problem.contains("nothing between") || problem.contains("belong to no entry"),
                "at {at}: {problem}"
            );
        }
        // Two directory entries for one local entry: the second overlaps the first.
        let mut overlapping = archive.clone();
        put32(&mut overlapping, records[1] + 42, locals[0]);
        assert!(read(&overlapping).unwrap_err().contains("nothing between"));
        // A local entry the directory leaves out: the archive's last entry, dropped from the
        // directory alone, is data no entry claims.
        let mut unlisted = archive[..records[2]].to_vec();
        unlisted.extend_from_slice(&archive[archive.len() - 22..]);
        let end = unlisted.len() - 22;
        unlisted[end + 8] -= 1;
        unlisted[end + 10] -= 1;
        put32(&mut unlisted, end + 12, records[2] - directory);
        assert!(read(&unlisted).unwrap_err().contains("belong to no entry"));
    }

    #[test]
    fn data_after_the_end_record_a_comment_or_a_wrong_directory_size_is_refused() {
        covers!("REL-010");
        let archive = write(&entries()).unwrap();
        let mut after = archive.clone();
        after.extend_from_slice(b"appended");
        assert!(
            read(&after)
                .unwrap_err()
                .contains("does not end with an end record")
        );
        let mut comment = archive.clone();
        let end = comment.len() - 22;
        comment[end + 20] = 2;
        comment.extend_from_slice(b"hi");
        // With its comment the end record no longer ends the file; without the comment's
        // bytes it says it has one.
        assert!(read(&comment).is_err());
        let mut said = archive.clone();
        said[end + 20] = 2;
        assert!(read(&said).unwrap_err().contains("has a comment"));
        let mut size = archive.clone();
        size[end + 12] = size[end + 12].wrapping_add(1);
        assert!(
            read(&size)
                .unwrap_err()
                .contains("does not end where the end record")
        );
    }

    #[test]
    fn encryption_and_data_descriptors_are_refused() {
        covers!("REL-010");
        let archive = write(&entries()).unwrap();
        let (locals, records, _) = layout(&archive);
        for (flag, found) in [
            (1_u8, "is encrypted"),
            (1 << 3, "data descriptor"),
            (1 << 6, "is encrypted"),
            (1 << 4, "unknown flags"),
        ] {
            let mut changed = archive.clone();
            // In the directory and in the local header alike, so that they still agree.
            changed[records[0] + 8] |= flag;
            changed[locals[0] + 6] |= flag;
            let problem = read(&changed).unwrap_err();
            assert!(problem.contains(found), "{flag:#x}: {problem}");
        }
    }

    #[test]
    fn a_damaged_archive_or_an_escaping_name_is_refused() {
        covers!("REL-010");
        let mut damaged = write(&entries()).unwrap();
        let at = damaged.windows(6).position(|w| w == b"notice").unwrap();
        damaged[at] = b'N';
        assert!(read(&damaged).unwrap_err().contains("CRC-32"));
        assert!(read(b"not a zip archive at all, not at all").is_err());
        for name in [
            "../x", "/x", "a//b", "a/./b", "C:x", "a\\b", "", "a/b.", "a/b ", "a./b", "a /b",
        ] {
            assert!(!valid_name(name), "{name}");
            assert!(write(&Entries::from([(name.to_owned(), Vec::new())])).is_err());
        }
        assert!(valid_name("FireCraft-0.0.1-web/site/index.html"));
    }

    /// `archive` with the four bytes at each of `places` set to `value`.
    fn with32(archive: &[u8], places: &[usize], value: usize) -> Vec<u8> {
        let mut out = archive.to_vec();
        for at in places {
            put32(&mut out, *at, value);
        }
        out
    }

    /// The name of the program, the archive's last entry and its only deflated one.
    const PROGRAM: &str = "FireCraft/firecraft.exe";

    #[test]
    fn an_entry_is_never_inflated_past_the_size_it_declares() {
        covers!("REL-010");
        let archive = write(&entries()).unwrap();
        let (locals, records, _) = layout(&archive);
        // The program's 500 bytes, declared as 100 in its local header and its directory entry
        // alike, so that the two still agree.
        let small = with32(&archive, &[locals[2] + 22, records[2] + 24], 100);
        let problem = read(&small).unwrap_err();
        assert_eq!(
            problem,
            format!("{PROGRAM}: inflates to more than the 100 bytes its headers declare")
        );
        // Declared as nothing at all.
        let none = with32(&archive, &[locals[2] + 22, records[2] + 24], 0);
        assert!(
            read(&none)
                .unwrap_err()
                .starts_with(&format!("{PROGRAM}: inflates"))
        );
        // A declared size above the limit for one entry is refused before anything is inflated.
        let problem = read_within(&archive, 400, usize::MAX).unwrap_err();
        assert_eq!(
            problem,
            format!(
                "{PROGRAM}: its headers declare 500 bytes unpacked, more than the 400 the reader \
                 accepts for one entry"
            )
        );
        // An entry that inflates to exactly its declared size reads back, large or small.
        let varied: Vec<u8> = (0_u32..300_000)
            .map(|at| u8::try_from((at * 7 + at / 13) % 251).unwrap())
            .collect();
        let large = Entries::from([(String::from("FireCraft/data"), varied)]);
        let written = write(&large).unwrap();
        assert!(written.len() < 300_000, "{}", written.len());
        assert_eq!(read(&written).unwrap(), large);
    }

    #[test]
    fn the_entries_of_one_archive_together_unpack_to_no_more_than_a_limit() {
        covers!("REL-010");
        let archive = write(&entries()).unwrap();
        // NOTICE (6 bytes), empty (0) and the program (500): 506 in all.
        assert_eq!(read_within(&archive, READ_LIMIT, 506).unwrap(), entries());
        let problem = read_within(&archive, READ_LIMIT, 505).unwrap_err();
        assert_eq!(
            problem,
            format!(
                "{PROGRAM}: with its 500 bytes, the entries would unpack to more than the 505 \
                 bytes the reader accepts for one archive"
            )
        );
        // The sum is taken before the entry is inflated: with its deflated data damaged, the
        // program is still refused for its declared size, not for its data.
        let (locals, _, _) = layout(&archive);
        let mut damaged = archive.clone();
        let data = locals[2] + 30 + PROGRAM.len();
        damaged[data] ^= 0xFF;
        assert!(read(&damaged).is_err());
        let problem = read_within(&damaged, READ_LIMIT, 505).unwrap_err();
        assert!(problem.contains("for one archive"), "{problem}");
    }

    #[test]
    fn the_reader_accepts_exactly_what_the_writer_makes() {
        covers!("REL-010");
        let archive = write(&entries()).unwrap();
        let (locals, records, directory) = layout(&archive);
        // An entry marked as a Unix symbolic link: the mode in its external attributes.
        let link = with32(&archive, &[records[1] + 38], 0o120_777 << 16);
        let problem = read(&link).unwrap_err();
        assert!(
            problem.contains("not the one this program writes"),
            "{problem}"
        );
        // Another time stamp, internal attribute or version, each in the directory alone.
        for (at, bytes) in [
            (records[0] + 12, [0x21_u8, 0x00]),
            (records[0] + 36, [1, 0]),
            (records[0] + 4, [20, 0]),
        ] {
            let mut changed = archive.clone();
            changed[at..at + 2].copy_from_slice(&bytes);
            assert_ne!(changed, archive);
            assert!(read(&changed).is_err(), "at {at}");
        }
        // A deflated stream followed, inside its packed size, by bytes nobody reads: the
        // program is the last entry, so its data ends where the directory starts.
        let hidden = b"hidden";
        let mut padded = with_inserted(&archive, directory, hidden);
        let packed =
            u32::from_le_bytes(archive[locals[2] + 18..locals[2] + 22].try_into().unwrap());
        let packed = usize::try_from(packed).unwrap() + hidden.len();
        let (_, moved_records, _) = layout(&padded);
        put32(&mut padded, locals[2] + 18, packed);
        put32(&mut padded, moved_records[2] + 20, packed);
        let problem = read(&padded).unwrap_err();
        assert!(
            problem.contains("not the one this program writes"),
            "{problem}"
        );
        // Two entries whose names differ only in case: written as two names, then one renamed
        // in its local header and its directory entry alike.
        let pair = Entries::from([
            (String::from("FireCraft/Notice"), b"one".to_vec()),
            (String::from("FireCraft/xotice"), b"two".to_vec()),
        ]);
        let mut cased = write(&pair).unwrap();
        let (cased_locals, cased_records, _) = layout(&cased);
        cased[cased_locals[1] + 30 + 10] = b'n';
        cased[cased_records[1] + 46 + 10] = b'n';
        let problem = read(&cased).unwrap_err();
        assert!(problem.contains("ignores case"), "{problem}");
        // The writer refuses such names too, and a file that is also a folder.
        for names in [["a/README", "a/readme"], ["A/x", "a/y"], ["a", "a/b"]] {
            let entries: Entries = names
                .iter()
                .map(|name| ((*name).to_owned(), Vec::new()))
                .collect();
            let problem = write(&entries).unwrap_err();
            assert!(problem.contains("ignores case"), "{names:?}: {problem}");
        }
    }
}
