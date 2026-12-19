//! Property tests of ARC-004 for the desktop adapters.
//!
//! What reaches them from outside:
//!
//! - the log directory as the disk has it: a current file of any size and content (an incomplete
//!   last line after a crash, bytes that are not UTF-8), older generations that are files or
//!   folders, a generation waiting for deletion; and the environment variables that say where the
//!   directory is;
//! - response headers from the network, through the `http` crate that `reqwest` parses them with;
//! - the URL the HTTP stack sends, which `reqwest` reads again with that crate's parser.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: sizes of a few hundred bytes"
)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use firecraft_model::{Level, Record, UtcTime, text};
use firecraft_ports::{EgressPolicy, Header, LogEntry};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text, url_text};

use crate::log::{
    CURRENT_FILE, DOOMED_FILE, Os, RotatingFiles, RotationPolicy, file_name, log_directory_for,
};

/// What the log directory holds at one name before the log opens it.
#[derive(Clone, Debug)]
enum Found {
    Nothing,
    File(Vec<u8>),
    Folder,
}

fn found() -> impl Strategy<Value = Found> {
    prop_oneof![
        3 => Just(Found::Nothing),
        2 => prop::collection::vec(
            prop_oneof![any::<u8>(), Just(b'\n'), Just(b'a')],
            0..48,
        )
        .prop_map(Found::File),
        1 => Just(Found::Folder),
    ]
}

/// A directory of this test process, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "firecraft-log-properties-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn place(dir: &Path, name: &str, what: &Found) {
    let path = dir.join(name);
    match what {
        Found::Nothing => {}
        Found::File(bytes) => fs::write(path, bytes).unwrap(),
        Found::Folder => fs::create_dir(path).unwrap(),
    }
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

proptest! {
    #![proptest_config(config(64))]

    /// Whatever the log directory holds, opening the log and writing to it returns, never
    /// panics; every entry written is one whole line at the end of the current file, even after a
    /// crash left the file's last line incomplete; and the current file stays within twice its
    /// size limit unless it already was larger or holds one long line alone.
    #[test]
    fn the_log_writes_whole_lines_whatever_it_finds_on_disk(
        current in found(),
        generations in prop::collection::vec(found(), 0..5),
        doomed in found(),
        max_file_bytes in prop_oneof![1_u64..160, 160_u64..1_000],
        max_files in 0_usize..5,
        entries in prop::collection::vec(entry(), 1..12),
    ) {
        covers!(P: "ARC-004");
        let temp = TempDir::new("disk");
        let dir = temp.0.join("logs");
        fs::create_dir_all(&dir).unwrap();
        place(&dir, CURRENT_FILE, &current);
        for (index, what) in generations.iter().enumerate() {
            place(&dir, &file_name(index + 1), what);
        }
        place(&dir, DOOMED_FILE, &doomed);
        let initial = match &current {
            Found::File(bytes) => bytes.len() as u64,
            Found::Nothing | Found::Folder => 0,
        };
        let policy = RotationPolicy { max_file_bytes, max_files };
        let Ok(mut files) = RotatingFiles::open(&dir, policy) else {
            // Only a folder in the current file's place keeps the log from opening.
            prop_assert!(matches!(current, Found::Folder));
            return Ok(());
        };
        let mut longest = 0_u64;
        for entry in &entries {
            let line = entry.to_string();
            prop_assert!(!line.contains('\n') && !line.contains('\r'), "{line:?}");
            longest = longest.max(line.len() as u64 + 1);
            if files.write_entry(entry).is_ok() {
                let content = fs::read(dir.join(CURRENT_FILE)).unwrap();
                let whole = format!("{line}\n");
                prop_assert!(content.ends_with(whole.as_bytes()), "{content:?}");
                let before = &content[..content.len() - whole.len()];
                prop_assert!(
                    before.is_empty() || before.ends_with(b"\n"),
                    "the entry continues an earlier line: {content:?}"
                );
            }
            if let Ok(metadata) = fs::metadata(dir.join(CURRENT_FILE)) {
                let bound = initial.max(2 * max_file_bytes).max(longest);
                prop_assert!(metadata.len() <= bound, "{} > {bound}", metadata.len());
            }
        }
    }
}

proptest! {
    #![proptest_config(config(1_000))]

    /// Any environment gives the documented log directory under an absolute base, or none.
    #[test]
    fn any_environment_gives_an_absolute_log_directory_or_none(
        values in prop::collection::vec(
            prop_oneof![
                Just(None),
                hostile_text(20).prop_map(Some),
                prop::sample::select(&[
                    "/home/u", "C:\\Users\\u\\AppData\\Local", "\\\\server\\share", "relative",
                    "", "/", "C:", "C:relative", "\\\\?\\C:\\x", "~", "/tmp/../x",
                ][..])
                .prop_map(|text| Some(String::from(text))),
            ],
            4,
        ),
        os in prop::sample::select(&[Os::Windows, Os::MacOs, Os::Linux][..]),
    ) {
        covers!(P: "ARC-004");
        let names = ["LOCALAPPDATA", "HOME", "XDG_STATE_HOME", "APPDATA"];
        let env = |name: &str| {
            names
                .iter()
                .position(|known| *known == name)
                .and_then(|index| values[index].clone())
                .map(OsString::from)
        };
        let absolute = |name: &str| env(name).is_some_and(|value| Path::new(&value).is_absolute());
        let found = log_directory_for(os, env);
        let expected_some = match os {
            Os::Windows => absolute("LOCALAPPDATA"),
            Os::MacOs => absolute("HOME"),
            Os::Linux => absolute("XDG_STATE_HOME") || absolute("HOME"),
        };
        prop_assert_eq!(found.is_some(), expected_some);
        if let Some(dir) = found {
            prop_assert!(dir.is_absolute(), "{}", dir.display());
            let tail: &[&str] = match os {
                Os::Windows => &["FireCraft", "logs"],
                Os::MacOs => &["Library", "Logs", "FireCraft"],
                Os::Linux => &["firecraft", "logs"],
            };
            let ends: PathBuf = tail.iter().collect();
            prop_assert!(dir.ends_with(&ends), "{}", dir.display());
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
