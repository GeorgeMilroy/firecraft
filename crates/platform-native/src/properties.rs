//! Property tests of ARC-004 for the desktop adapters.
//!
//! What reaches them from outside:
//!
//! - the log directory as the disk has it: a current file of any size and content (an incomplete
//!   last line after a crash, bytes that are not UTF-8), one the user may not write or may not
//!   read, older generations that are files or folders, a generation waiting for deletion, a file
//!   where the log directory or its parent should be; and the environment variables that say
//!   where the directory is;
//! - the system clock, which may be set to any time before or after 1970;
//! - response headers from the network, through the `http` crate that `reqwest` parses them with;
//! - the URL the HTTP stack sends, which `reqwest` reads again with that crate's parser.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "test code: sizes of a few hundred bytes, slots of a fixed table"
)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use firecraft_model::{Level, Record, UtcTime, text};
use firecraft_ports::{EgressPolicy, Header, LogEntry};
use firecraft_testkit::TempDir;
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, draw, hostile_text, url_text};

use crate::log::{
    CURRENT_FILE, DOOMED_FILE, Os, RotatingFiles, RotationPolicy, file_name, log_directory_for,
};
use crate::system::utc_time;

/// What the log directory holds at one name before the log opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    File(Vec<u8>),
    Folder,
}

/// What is found where the current file goes: as for any name, or a file the user may only read,
/// or (on Unix, where a mode can say so) only write.
#[derive(Clone, Debug)]
enum Current {
    Plain(Found),
    ReadOnly(Vec<u8>),
    WriteOnly(Vec<u8>),
}

/// Where the log directory is to be created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// Nothing is in the way.
    Free,
    /// A file has the directory's name.
    FileAtDirectory,
    /// A file has the name of the directory's parent.
    FileAtParent,
}

/// The content of a file a crash or an older build left: any bytes, line breaks among them, but
/// no empty line, so that an empty line on disk afterwards can only be one the log wrote. Its
/// last line is as often incomplete as not.
fn content() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(prop_oneof![any::<u8>(), Just(b'\n'), Just(b'a')], 0..48).prop_map(
        |bytes| {
            let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
            for byte in bytes {
                let starts_line = out.last().is_none_or(|last| *last == b'\n');
                if !(byte == b'\n' && starts_line) {
                    out.push(byte);
                }
            }
            out
        },
    )
}

fn found(nothing: u32, file: u32, folder: u32) -> impl Strategy<Value = Found> {
    prop_oneof![
        nothing => Just(Found::Nothing),
        file => content().prop_map(Found::File),
        folder => Just(Found::Folder),
    ]
}

fn current() -> impl Strategy<Value = Current> {
    prop_oneof![
        6 => found(3, 4, 1).prop_map(Current::Plain),
        1 => content().prop_map(Current::ReadOnly),
        1 => content().prop_map(Current::WriteOnly),
    ]
}

fn place() -> impl Strategy<Value = Place> {
    prop_oneof![
        10 => Just(Place::Free),
        1 => Just(Place::FileAtDirectory),
        1 => Just(Place::FileAtParent),
    ]
}

/// An entry whose line length depends on its numbers.
fn entry() -> impl Strategy<Value = LogEntry> {
    (
        any::<i64>(),
        any::<u64>(),
        any::<i64>(),
        any::<bool>(),
        0_u8..4,
    )
        .prop_map(|(time, size, delta, flag, level)| LogEntry {
            time: UtcTime::from_millis_since_epoch(time),
            record: Record::new(Level::ALL[usize::from(level)], text!("request\nsent"))
                .with_fact(text!("size"), size)
                .with_fact(text!("delta"), delta)
                .with_fact(text!("retried"), flag),
        })
}

/// One case of the log property: the disk before, the policy, and the entries written.
#[derive(Clone, Debug)]
struct Disk {
    place: Place,
    current: Current,
    generations: Vec<Found>,
    doomed: Found,
    policy: RotationPolicy,
    entries: Vec<LogEntry>,
}

/// The entry the property writes as the `index`th: `entry` with its own number, so that its line
/// is found again on disk.
fn numbered(entry: &LogEntry, index: usize) -> LogEntry {
    LogEntry {
        time: entry.time,
        record: entry.record.clone().with_fact(text!("n"), index as u64),
    }
}

/// The size limit at which the `last`th entry fills the current file exactly, the file starting
/// with `initial`: the bytes already there, every line before it, and its own line, each with
/// its line break, and the line break that ends an incomplete last line. No line before it
/// rotates, since each leaves the file smaller than that; the `last`th fits without rotating,
/// and one byte less would rotate.
fn filled_exactly_by(initial: &[u8], entries: &[LogEntry], last: usize) -> u64 {
    let unterminated = initial.last().is_some_and(|byte| *byte != b'\n');
    let lines: u64 = entries[..=last]
        .iter()
        .enumerate()
        .map(|(index, entry)| numbered(entry, index).to_string().len() as u64 + 1)
        .sum();
    initial.len() as u64 + u64::from(unterminated) + lines
}

fn disk() -> impl Strategy<Value = Disk> {
    prop_oneof![7 => any_disk(), 1 => stuck_disk()]
}

/// A disk on which every rotation fails before the current file moves, while the current file
/// cannot be read back: every kept generation is present and a folder is where the oldest would
/// be moved aside. Each failed rotation reopens the current file, which must not gain a blank
/// line each time. The limit lets an entry or more fit before the first rotation is tried, so
/// that the file is reopened after the log has written to it.
fn stuck_disk() -> impl Strategy<Value = Disk> {
    (
        content(),
        2_usize..5,
        200_u64..600,
        prop::collection::vec(entry(), 2..12),
    )
        .prop_map(|(bytes, max_files, max_file_bytes, entries)| Disk {
            place: Place::Free,
            current: Current::WriteOnly(bytes),
            generations: vec![Found::File(b"older\n".to_vec()); max_files - 1],
            doomed: Found::Folder,
            policy: RotationPolicy {
                max_file_bytes,
                max_files,
            },
            entries,
        })
}

fn any_disk() -> impl Strategy<Value = Disk> {
    (
        place(),
        current(),
        prop::collection::vec(found(4, 3, 1), 0..5),
        found(6, 2, 1),
        prop_oneof![1_u64..160, 160_u64..1_000],
        0_usize..5,
        prop::collection::vec(entry(), 1..12),
        // A limit that one of the entries fills exactly: the boundary between fitting and
        // rotating, which a limit drawn at random almost never meets.
        prop_oneof![3 => Just(None), 1 => (0_usize..12).prop_map(Some)],
    )
        .prop_map(
            |(place, current, generations, doomed, drawn_limit, max_files, entries, filled)| {
                let initial: &[u8] = match &current {
                    Current::Plain(Found::File(bytes))
                    | Current::ReadOnly(bytes)
                    | Current::WriteOnly(bytes) => bytes,
                    Current::Plain(_) => &[],
                };
                let max_file_bytes = filled.map_or(drawn_limit, |last| {
                    filled_exactly_by(initial, &entries, last % entries.len())
                });
                Disk {
                    place,
                    current,
                    generations,
                    doomed,
                    policy: RotationPolicy {
                        max_file_bytes,
                        max_files,
                    },
                    entries,
                }
            },
        )
}

/// The highest generation the property looks at: past every generation it places and every one a
/// policy of up to five files keeps.
const SLOTS: usize = 8;

/// The log directory of a case, as the documentation of `crate::log` describes it, with an
/// independent list of the lines written: a reference that predicts every generation's content.
///
/// The rotation it follows is the documented one: when a line would take the current file past
/// the limit, the first missing generation is the gap (or, with none missing, the oldest kept
/// generation is moved aside to be deleted); the generations below the gap move one up, the
/// current file starts empty, and the generation moved aside is deleted. With one file kept, the
/// current file is emptied instead. A line after an incomplete last line starts with a line
/// break, and that byte counts towards the limit. Where a folder makes the outcome depend on the
/// system (moving a folder aside onto a file, deleting a folder as a file), the reference stops
/// predicting, and only the rules that hold everywhere are checked.
#[derive(Clone, Debug)]
struct Reference {
    slots: Vec<Found>,
    doomed: Found,
    size: u64,
    unterminated: bool,
    exact: bool,
}

impl Reference {
    fn write(&mut self, line: &str, policy: RotationPolicy) {
        if !self.exact {
            return;
        }
        let added = line.len() as u64 + 1 + u64::from(self.unterminated);
        if self.size > 0 && self.size + added > policy.max_file_bytes {
            if policy.max_files <= 1 {
                self.slots[0] = Found::File(Vec::new());
            } else {
                let oldest = policy.max_files - 1;
                let gap = (1..=oldest).find(|generation| self.slots[*generation] == Found::Nothing);
                let gap = match gap {
                    Some(_) if self.doomed == Found::Folder => {
                        self.exact = false;
                        return;
                    }
                    Some(gap) => gap,
                    None if self.slots[oldest] == Found::Folder || self.doomed == Found::Folder => {
                        self.exact = false;
                        return;
                    }
                    None => {
                        self.doomed = std::mem::replace(&mut self.slots[oldest], Found::Nothing);
                        oldest
                    }
                };
                for generation in (0..gap).rev() {
                    self.slots[generation + 1] =
                        std::mem::replace(&mut self.slots[generation], Found::Nothing);
                }
                self.doomed = Found::Nothing;
                self.slots[0] = Found::File(Vec::new());
            }
            self.size = 0;
            self.unterminated = false;
        }
        let Found::File(bytes) = &mut self.slots[0] else {
            self.exact = false;
            return;
        };
        if self.unterminated {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        self.size = bytes.len() as u64;
        self.unterminated = false;
    }
}

/// Puts `what` at `path`.
fn place_found(path: &Path, what: &Found) {
    match what {
        Found::Nothing => {}
        Found::File(bytes) => fs::write(path, bytes).unwrap(),
        Found::Folder => fs::create_dir(path).unwrap(),
    }
}

/// Lets the test read, write and delete everything in `dir` again, whatever a case made read-
/// or write-only: on drop, so that a failing case leaves nothing behind either.
struct Restore(PathBuf);

impl Restore {
    fn now(&self) {
        let Ok(entries) = fs::read_dir(&self.0) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                make_ordinary(&entry.path());
            }
        }
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        self.now();
    }
}

/// Makes a file readable and writable by its owner only.
fn make_ordinary(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    if let Ok(metadata) = fs::metadata(path) {
        let mut permissions = metadata.permissions();
        #[allow(
            clippy::permissions_set_readonly_false,
            reason = "Windows: clears the read-only attribute, which grants no one else anything"
        )]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

/// Makes a file read-only for everyone.
fn make_read_only(path: &Path) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions).unwrap();
}

/// On Unix, makes a file writable but not readable by its owner (mode 0200). Other systems have
/// no such mode in the standard library, so the file stays ordinary there, and the property has
/// the log read it through a stand-in that fails as reading such a file does.
fn make_write_only(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o200)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Every file in the log directory that the case can name, with its content.
fn snapshot(dir: &Path) -> BTreeMap<String, Found> {
    (0..=SLOTS)
        .map(file_name)
        .chain([String::from(DOOMED_FILE)])
        .map(|name| {
            let path = dir.join(&name);
            let found = match fs::symlink_metadata(&path) {
                Err(_) => Found::Nothing,
                Ok(metadata) if metadata.is_dir() => Found::Folder,
                Ok(_) => Found::File(fs::read(&path).unwrap()),
            };
            (name, found)
        })
        .collect()
}

/// The lines of `bytes`, split at line breaks.
fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    if bytes.ends_with(b"\n") {
        lines.pop();
    }
    lines
}

proptest! {
    #![proptest_config(config(96))]

    /// Whatever the log directory holds, opening the log and writing to it returns, never
    /// panics, and the log opens exactly when the system lets it write the current file in its
    /// directory. Every entry written is one whole line, even after a crash left the file's last
    /// line incomplete, and even when the file cannot be read back; no empty line appears that
    /// was not there, but for the one a file that cannot be read back may gain at its end; the
    /// entries on disk are, oldest first, an unbroken run that ends with the last one written, so
    /// no generation is lost; the current file stays within twice its size limit unless it
    /// already was larger or holds one long line alone; and wherever the outcome does not depend
    /// on the system, every generation holds exactly what the reference above predicts.
    #[test]
    fn the_log_writes_whole_lines_whatever_it_finds_on_disk(case in disk()) {
        covers!(P: "ARC-004");
        let temp = TempDir::new("firecraft-log-properties").unwrap();
        let parent = temp.path().join("state");
        let dir = parent.join("logs");
        match case.place {
            Place::Free => fs::create_dir_all(&dir).unwrap(),
            Place::FileAtDirectory => {
                fs::create_dir_all(&parent).unwrap();
                fs::write(&dir, b"in the way").unwrap();
            }
            Place::FileAtParent => fs::write(&parent, b"in the way").unwrap(),
        }
        let restore = Restore(dir.clone());
        let mut reference = Reference {
            slots: vec![Found::Nothing; SLOTS + 1],
            doomed: case.doomed.clone(),
            size: 0,
            unterminated: false,
            exact: true,
        };
        if case.place == Place::Free {
            let current_path = dir.join(CURRENT_FILE);
            match &case.current {
                Current::Plain(found) => place_found(&current_path, found),
                Current::ReadOnly(bytes) | Current::WriteOnly(bytes) => {
                    fs::write(&current_path, bytes).unwrap();
                }
            }
            for (index, what) in case.generations.iter().enumerate() {
                place_found(&dir.join(file_name(index + 1)), what);
                reference.slots[index + 1] = what.clone();
            }
            place_found(&dir.join(DOOMED_FILE), &case.doomed);
        }
        // The snapshot reads every file, so it is taken while each can still be read: a file
        // that the case makes write-only next cannot be read back on Unix. Taking a file's
        // permissions away changes no content.
        let before = snapshot(&dir);
        let current_path = dir.join(CURRENT_FILE);
        if case.place == Place::Free {
            match &case.current {
                Current::Plain(_) => {}
                Current::ReadOnly(_) => make_read_only(&current_path),
                Current::WriteOnly(_) => make_write_only(&current_path),
            }
        }
        // What the system allows, asked of the system itself before the log opens the file.
        let writable = case.place == Place::Free
            && match &case.current {
                Current::Plain(Found::Folder) => false,
                Current::Plain(_) => true,
                Current::ReadOnly(_) | Current::WriteOnly(_) => fs::OpenOptions::new()
                    .append(true)
                    .open(&current_path)
                    .is_ok(),
            };
        // Where no mode makes a file write-only, the log reads a write-only current file through
        // a stand-in that fails as reading such a file does, so that every system checks it.
        let stand_in = matches!(case.current, Current::WriteOnly(_)) && !cfg!(unix);
        let readable = !stand_in && fs::File::open(&current_path).is_ok();
        let initial: Vec<u8> = match &case.current {
            Current::Plain(Found::File(bytes)) | Current::ReadOnly(bytes) | Current::WriteOnly(bytes) => {
                bytes.clone()
            }
            Current::Plain(_) => Vec::new(),
        };

        let opened = if stand_in {
            let cannot_read =
                |_: &Path| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            RotatingFiles::open_reading_with(&dir, case.policy, cannot_read)
        } else {
            RotatingFiles::open(&dir, case.policy)
        };
        prop_assert_eq!(opened.is_ok(), writable, "{:?}", case.place);
        let Ok(mut files) = opened else {
            // Refused: nothing on disk changed.
            restore.now();
            prop_assert_eq!(snapshot(&dir), before);
            if case.place != Place::Free {
                let blocker = if case.place == Place::FileAtDirectory { &dir } else { &parent };
                prop_assert_eq!(fs::read(blocker).unwrap(), b"in the way");
            }
            return Ok(());
        };
        // The current file as the reference starts it: what was there, or a new empty file.
        reference.slots[0] = Found::File(initial.clone());
        reference.size = initial.len() as u64;
        // A file whose last byte cannot be read gets a line break before the first entry,
        // whether or not its last line was whole (see `crate::log`).
        reference.unterminated =
            !initial.is_empty() && (!readable || initial.last().is_some_and(|last| *last != b'\n'));
        // The blank line that break leaves after a whole last line, the only one allowed.
        let blank_after = (!readable && initial.ends_with(b"\n")).then_some(initial.len());

        let mut written: Vec<(usize, String)> = Vec::new();
        let mut longest = 0_u64;
        for (index, entry) in case.entries.iter().enumerate() {
            // Each line carries its own number, so that it is found again on disk.
            let entry = numbered(entry, index);
            let line = entry.to_string();
            prop_assert!(!line.contains('\n') && !line.contains('\r'), "{line:?}");
            longest = longest.max(line.len() as u64 + 1);
            let ok = files.write_entry(&entry).is_ok();
            if reference.exact {
                prop_assert!(ok, "the reference expects {line:?} written");
                reference.write(&line, case.policy);
            }
            if ok {
                written.push((index, line.clone()));
                if let Ok(content) = fs::read(&current_path) {
                    let whole = format!("{line}\n");
                    prop_assert!(content.ends_with(whole.as_bytes()), "{content:?}");
                    let earlier = &content[..content.len() - whole.len()];
                    prop_assert!(
                        earlier.is_empty() || earlier.ends_with(b"\n"),
                        "the entry continues an earlier line: {content:?}"
                    );
                }
            }
            if let Ok(metadata) = fs::metadata(&current_path) {
                let bound = (initial.len() as u64).max(2 * case.policy.max_file_bytes).max(longest);
                prop_assert!(metadata.len() <= bound, "{} > {bound}", metadata.len());
            }
        }
        drop(files);
        restore.now();
        let after = snapshot(&dir);

        // No empty line that was not there: what the case placed has none, and no entry is empty.
        // A file that could not be read back may have one right after what it held.
        for (name, found) in &after {
            if let Found::File(bytes) = found {
                let mut bytes = bytes.clone();
                if let Some(at) = blank_after
                    && bytes.starts_with(&initial)
                    && bytes.get(at) == Some(&b'\n')
                {
                    bytes.remove(at);
                }
                prop_assert!(
                    !bytes.starts_with(b"\n") && !bytes.windows(2).any(|pair| pair == b"\n\n"),
                    "an empty line in {name}: {:?}", String::from_utf8_lossy(&bytes)
                );
            }
        }

        // The entries on disk, oldest generation first: an unbroken run of the entries written,
        // ending with the last one.
        let numbers: BTreeMap<&[u8], usize> = written
            .iter()
            .map(|(index, line)| (line.as_bytes(), *index))
            .collect();
        let mut on_disk: Vec<usize> = Vec::new();
        let order = std::iter::once(String::from(DOOMED_FILE))
            .chain((0..=SLOTS).rev().map(file_name));
        for name in order {
            if let Some(Found::File(bytes)) = after.get(&name) {
                on_disk.extend(lines(bytes).iter().filter_map(|line| numbers.get(line).copied()));
            }
        }
        let expected_run: Vec<usize> = written
            .iter()
            .map(|(index, _)| *index)
            .skip(written.len() - on_disk.len().min(written.len()))
            .collect();
        prop_assert_eq!(&on_disk, &expected_run, "entries lost or out of order");
        if let Some((last, _)) = written.last() {
            prop_assert_eq!(on_disk.last(), Some(last), "the last entry is not on disk");
        }

        // Where the outcome does not depend on the system, every generation is as predicted.
        if reference.exact {
            for (generation, expected) in reference.slots.iter().enumerate() {
                let name = file_name(generation);
                prop_assert_eq!(
                    after.get(&name),
                    Some(expected),
                    "{} after {:?}", name, case.policy
                );
            }
            prop_assert_eq!(after.get(DOOMED_FILE), Some(&reference.doomed));
        }
    }

    /// Any reading of the system clock, years before or after 1970 and beyond what milliseconds
    /// in an `i64` count, gives the millisecond that holds it: the reading's nanoseconds divided
    /// by a million and rounded down, computed here in `i128`, and the nearest end of the range
    /// past it.
    #[test]
    fn any_clock_reading_gives_the_millisecond_that_holds_it(
        seconds in prop_oneof![
            any::<u64>(),
            0_u64..4_000_000_000,
            Just(u64::MAX),
            Just(i64::MAX as u64 / 1_000),
            Just(i64::MAX as u64 / 1_000 + 1),
        ],
        nanos in prop_oneof![0_u32..1_000_000_000, Just(0_u32), Just(999_999_999_u32), Just(1_000_000_u32)],
        after in any::<bool>(),
    ) {
        covers!(P: "ARC-004");
        let distance = Duration::new(seconds, nanos);
        let total = i128::from(seconds) * 1_000_000_000 + i128::from(nanos);
        let signed = if after { total } else { -total };
        let expected = signed
            .div_euclid(1_000_000)
            .clamp(i128::from(i64::MIN), i128::from(i64::MAX));
        let reading = if after { Ok(distance) } else { Err(distance) };
        let time = utc_time(reading);
        prop_assert_eq!(i128::from(time.millis_since_epoch()), expected, "{:?} {}", distance, after);
    }
}

/// Values of the environment variables a log directory is read from, in the order of
/// [`ENVIRONMENT`], and the system to resolve for. The last arm draws paths that are absolute on
/// this system, so that two variables are often set at once and the order between them is
/// tested, not only whether one is set.
fn environment() -> impl Strategy<Value = (Vec<Option<String>>, Os)> {
    let absolute_here: &'static [&'static str] = if cfg!(windows) {
        &["C:\\home\\u", "D:\\state", "\\\\server\\share\\s"]
    } else {
        &["/home/u", "/state", "/var/x"]
    };
    (
        prop::collection::vec(
            prop_oneof![
                1 => Just(None),
                1 => hostile_text(20).prop_map(Some),
                1 => prop::sample::select(&[
                    "/home/u", "C:\\Users\\u\\AppData\\Local", "\\\\server\\share", "relative",
                    "", "/", "C:", "C:relative", "\\\\?\\C:\\x", "~", "/tmp/../x",
                ][..])
                .prop_map(|text| Some(String::from(text))),
                2 => prop::sample::select(absolute_here).prop_map(|text| Some(String::from(text))),
            ],
            4,
        ),
        prop::sample::select(&[Os::Windows, Os::MacOs, Os::Linux][..]),
    )
}

/// The environment variables [`environment`] gives values to, in its order.
const ENVIRONMENT: [&str; 4] = ["LOCALAPPDATA", "HOME", "XDG_STATE_HOME", "APPDATA"];

proptest! {
    #![proptest_config(config(1_000))]

    /// Any environment gives the documented log directory under an absolute base, or none.
    #[test]
    fn any_environment_gives_an_absolute_log_directory_or_none(
        (values, os) in environment(),
    ) {
        covers!(P: "ARC-004");
        let env = |name: &str| {
            ENVIRONMENT
                .iter()
                .position(|known| *known == name)
                .and_then(|index| values[index].clone())
                .map(OsString::from)
        };
        let absolute = |name: &str| env(name).is_some_and(|value| Path::new(&value).is_absolute());
        let found = log_directory_for(os, env);
        // Spec 004, section 3, and LOC-050 on Linux: the state directory when it is set, which
        // wins over the home directory, and `~/.local/state` otherwise.
        let under = |name: &str, tail: &[&str]| {
            absolute(name).then(|| {
                let mut dir = PathBuf::from(env(name).unwrap_or_default());
                dir.extend(tail);
                dir
            })
        };
        let expected = match os {
            Os::Windows => under("LOCALAPPDATA", &["FireCraft", "logs"]),
            Os::MacOs => under("HOME", &["Library", "Logs", "FireCraft"]),
            Os::Linux => under("XDG_STATE_HOME", &["firecraft", "logs"])
                .or_else(|| under("HOME", &[".local", "state", "firecraft", "logs"])),
        };
        prop_assert_eq!(&found, &expected);
        if let Some(dir) = found {
            prop_assert!(dir.is_absolute(), "{}", dir.display());
        }
    }

    /// Every response header that the HTTP stack accepts becomes a header of the port, with its
    /// name and its value unchanged: no server can make a response fail by sending one.
    #[test]
    fn every_header_the_http_stack_accepts_is_accepted(
        name in prop_oneof![
            3 => "[A-Za-z0-9!#$%&'*+.^_`|~-]{1,16}".prop_map(String::into_bytes),
            1 => prop::collection::vec(any::<u8>(), 1..16),
        ],
        value in prop::collection::vec(
            prop_oneof![
                4 => 0x20_u8..0x7f,
                1 => Just(b'\t'),
                1 => 0x80_u8..=0xff,
                1 => any::<u8>(),
            ],
            0..32,
        ),
    ) {
        covers!(P: "ARC-004");
        let (Ok(name), Ok(value)) = (
            http::HeaderName::from_bytes(&name),
            http::HeaderValue::from_bytes(&value),
        ) else {
            return Ok(());
        };
        let header = Header::new(name.as_str(), value.as_bytes());
        prop_assert!(header.is_ok(), "{name:?}: {value:?}");
        let header = header.unwrap();
        prop_assert_eq!(header.name(), name.as_str());
        prop_assert_eq!(header.value(), value.as_bytes());
    }

    /// For every URL the egress policy admits, the `http` crate's parser, which `reqwest` uses
    /// below the `url` crate, reads the URL that is sent with the same scheme, host and port: the
    /// host that was checked is the host that is contacted.
    #[test]
    fn the_http_stack_reads_the_admitted_host_as_the_policy_does(text in url_text()) {
        covers!(P: "ARC-004");
        if let Ok((url, _)) = EgressPolicy::fixed().parse(&text) {
            let uri: http::Uri = url.as_str().parse().unwrap();
            prop_assert_eq!(uri.scheme_str(), Some(url.scheme()));
            prop_assert_eq!(uri.host(), url.host_str(), "{:?}", text);
            prop_assert_eq!(uri.port_u16(), url.port(), "{:?}", text);
            prop_assert!(!uri.authority().unwrap().as_str().contains('@'), "{text:?}");
        }
    }
}

/// The log property's generator is only as strong as the disks it makes: over the property's own
/// cases (the same seed and count), it must reach every shape of the directory, of the current
/// file and of the older generations, policies that keep one file and several, and entries that
/// make the log rotate, pass twice its limit, or exceed the limit alone; and enough of them must be
/// cases the reference predicts exactly, rotation included.
#[test]
fn the_generated_disks_reach_every_shape() {
    covers!("ARC-004");
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for case in draw(&disk(), 96) {
        let mut hit = |shape: &'static str| *counts.entry(shape).or_default() += 1;
        hit(match case.place {
            Place::Free => "a free place",
            Place::FileAtDirectory => "a file where the directory goes",
            Place::FileAtParent => "a file where its parent goes",
        });
        hit(match &case.current {
            Current::Plain(Found::Nothing) => "no current file",
            Current::Plain(Found::File(bytes)) if bytes.is_empty() => "an empty current file",
            Current::Plain(Found::File(bytes)) if bytes.ends_with(b"\n") => {
                "a current file that ends its last line"
            }
            Current::Plain(Found::File(_)) => "a current file with an incomplete last line",
            Current::Plain(Found::Folder) => "a folder where the current file goes",
            Current::ReadOnly(_) => "a read-only current file",
            Current::WriteOnly(_) => "a write-only current file",
        });
        if case.generations.contains(&Found::Folder) {
            hit("a folder among the generations");
        }
        if case
            .generations
            .iter()
            .any(|found| matches!(found, Found::File(_)))
        {
            hit("an older generation");
        }
        if let Some(last) = case
            .generations
            .iter()
            .rposition(|found| *found != Found::Nothing)
            && case.generations[..last].contains(&Found::Nothing)
        {
            hit("a gap among the generations");
        }
        // Every kept generation present and a folder where the oldest would go: no rotation can
        // move the current file, which is reopened after each attempt.
        let kept = case.policy.max_files.saturating_sub(1);
        if matches!(case.current, Current::WriteOnly(_))
            && case.policy.max_files > 1
            && case.doomed == Found::Folder
            && case.generations.len() >= kept
            && case.generations[..kept]
                .iter()
                .all(|found| matches!(found, Found::File(_)))
        {
            hit("a write-only current file that can never rotate");
        }
        match case.doomed {
            Found::File(_) => hit("a generation waiting for deletion"),
            Found::Folder => hit("a folder waiting for deletion"),
            Found::Nothing => {}
        }
        hit(if case.policy.max_files <= 1 {
            "one file kept"
        } else {
            "several files kept"
        });
        let lengths: Vec<u64> = case
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| numbered(entry, index).to_string().len() as u64 + 1)
            .collect();
        let total: u64 = lengths.iter().sum();
        if lengths
            .iter()
            .any(|length| *length > case.policy.max_file_bytes)
        {
            hit("an entry longer than the limit");
        }
        if total > 2 * case.policy.max_file_bytes {
            hit("entries past twice the limit");
        }
        // The cases the reference predicts exactly, and among them those that rotate.
        if case.place == Place::Free
            && let Current::Plain(Found::Nothing | Found::File(_)) = &case.current
        {
            let mut slots = vec![Found::Nothing; SLOTS + 1];
            for (index, found) in case.generations.iter().enumerate() {
                slots[index + 1] = found.clone();
            }
            let initial = match &case.current {
                Current::Plain(Found::File(bytes)) => bytes.clone(),
                _ => Vec::new(),
            };
            slots[0] = Found::File(initial.clone());
            let mut reference = Reference {
                slots,
                doomed: case.doomed.clone(),
                size: initial.len() as u64,
                unterminated: initial.last().is_some_and(|last| *last != b'\n'),
                exact: true,
            };
            let mut rotations = 0_usize;
            for (index, entry) in case.entries.iter().enumerate() {
                let line = numbered(entry, index).to_string();
                let added = line.len() as u64 + 1 + u64::from(reference.unterminated);
                if reference.exact
                    && reference.size > 0
                    && reference.size + added == case.policy.max_file_bytes
                {
                    hit("a line that fills the limit exactly");
                }
                let before = reference.slots[0].clone();
                reference.write(&line, case.policy);
                if let (Found::File(old), Found::File(new)) = (&before, &reference.slots[0])
                    && !new.starts_with(old)
                {
                    rotations += 1;
                }
            }
            if reference.exact {
                hit("predicted exactly");
                if rotations > 0 && case.policy.max_files > 1 {
                    hit("predicted exactly, with a rotation that shifts");
                }
                if rotations > 0 && case.policy.max_files <= 1 {
                    hit("predicted exactly, with a rotation that starts over");
                }
            } else {
                hit("not predicted: a folder in the way of a rotation");
            }
        }
    }
    eprintln!("{counts:#?}");
    for (shape, floor) in [
        ("a free place", 40),
        ("a line that fills the limit exactly", 5),
        ("a file where the directory goes", 2),
        ("a file where its parent goes", 2),
        ("no current file", 5),
        ("an empty current file", 1),
        ("a current file that ends its last line", 2),
        ("a current file with an incomplete last line", 5),
        ("a folder where the current file goes", 2),
        ("a read-only current file", 2),
        ("a write-only current file", 2),
        ("a write-only current file that can never rotate", 5),
        ("a folder among the generations", 5),
        ("an older generation", 10),
        ("a gap among the generations", 5),
        ("a generation waiting for deletion", 5),
        ("a folder waiting for deletion", 2),
        ("one file kept", 10),
        ("several files kept", 30),
        ("an entry longer than the limit", 10),
        ("entries past twice the limit", 20),
        ("predicted exactly", 20),
        ("predicted exactly, with a rotation that shifts", 10),
        ("predicted exactly, with a rotation that starts over", 3),
        ("not predicted: a folder in the way of a rotation", 2),
    ] {
        let count = counts.get(shape).copied().unwrap_or(0);
        assert!(count >= floor, "{shape}: {count} < {floor}: {counts:#?}");
    }
}

/// On Linux, the environments drawn have the state directory and the home directory both set to
/// absolute paths, each alone, and neither, so the order between them is decided by the property
/// and not left to chance.
#[test]
fn the_generated_environments_reach_every_order_of_the_linux_variables() {
    covers!("ARC-004");
    let mut counts = std::collections::BTreeMap::<(bool, bool), usize>::new();
    for (values, os) in draw(&environment(), 1_000) {
        if os != Os::Linux {
            continue;
        }
        let absolute = |index: usize| {
            values[index]
                .as_ref()
                .is_some_and(|value| Path::new(value).is_absolute())
        };
        *counts.entry((absolute(2), absolute(1))).or_default() += 1;
    }
    for both in [(true, true), (true, false), (false, true), (false, false)] {
        assert!(
            counts.get(&both).copied().unwrap_or(0) >= 20,
            "{both:?}: {counts:?}"
        );
    }
}
