//! Property tests of ARC-004 for the CLI: everything it takes from outside before the engine
//! sees it.
//!
//! - The command line: any list of arguments, Unicode or not, is a request, a help text or a
//!   description of the mistake that quotes the user's text safely (two lines, nothing that drives
//!   a terminal or reorders text).
//! - The parameters: any bytes from a file or standard input, of any size up to and past the
//!   limit, in any encoding, and any path.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: sizes near a 16 MiB limit"
)]

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::PathBuf;

use firecraft_model::must_escape;
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text, json_value};

use crate::args::{NotARequest, ParamsSource, Request, parse};
use crate::output::printable;
use crate::params::{LIMIT, NOT_UTF8, TOO_LARGE, UNREADABLE, decode, read, read_limited};

/// An argument that is not Unicode: an unpaired surrogate on Windows, a byte that is not UTF-8
/// elsewhere.
#[cfg(windows)]
fn not_unicode(tail: &str) -> OsString {
    use std::os::windows::ffi::OsStringExt;
    let mut wide: Vec<u16> = tail.encode_utf16().collect();
    wide.insert(0, 0xD800);
    OsString::from_wide(&wide)
}

#[cfg(unix)]
fn not_unicode(tail: &str) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    let mut bytes = tail.as_bytes().to_vec();
    bytes.insert(0, 0xFF);
    OsString::from_vec(bytes)
}

#[cfg(not(any(windows, unix)))]
fn not_unicode(tail: &str) -> OsString {
    OsString::from(tail)
}

/// One argument: a word of the grammar, an option in any form, or any text.
fn argument() -> impl Strategy<Value = OsString> {
    prop_oneof![
        4 => prop::sample::select(&[
            "commands", "list", "run", "--json", "--params", "--params-file", "-", "--help", "-h",
            "--version", "-V", "app.info", "{}", "--", "--params=", "--params={}",
            "--params-file=-", "--json=yes", "-Vh", "-x", "help",
        ][..])
        .prop_map(OsString::from),
        2 => hostile_text(16).prop_map(OsString::from),
        1 => hostile_text(4).prop_map(|text| OsString::from(format!("--{text}"))),
        1 => hostile_text(4).prop_map(|text| not_unicode(&text)),
        1 => json_value(2).prop_map(|value| OsString::from(value.to_string())),
    ]
}

/// A reader of `length` bytes of `fill`, handed out in pieces of at most `piece` bytes, that is
/// interrupted now and then and may fail at the end.
struct Stream {
    left: u64,
    fill: u8,
    piece: usize,
    interrupt_every: u32,
    calls: u32,
    fail_at_end: bool,
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        if self.interrupt_every > 0 && self.calls.is_multiple_of(self.interrupt_every) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        if self.left == 0 {
            return if self.fail_at_end {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            } else {
                Ok(0)
            };
        }
        let count = buffer
            .len()
            .min(self.piece)
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        buffer[..count].fill(self.fill);
        self.left -= count as u64;
        Ok(count)
    }
}

/// A directory of this test process, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "firecraft-cli-properties-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

proptest! {
    #![proptest_config(config(3_000))]

    /// Text quoted back to the user holds nothing that must be escaped, keeps at most 120 of the
    /// user's characters, and is the user's text itself when that is short and harmless.
    #[test]
    fn quoted_input_is_always_safe_to_print(text in hostile_text(160)) {
        covers!(P: "ARC-004");
        let shown = printable(&text);
        prop_assert!(!shown.chars().any(must_escape), "{shown:?}");
        let count = text.chars().count();
        if count <= 120 && !text.chars().any(must_escape) {
            prop_assert_eq!(&shown, &text);
        }
        // Each of the first 120 characters is shown as itself or as its escape, in order, and a
        // longer text is cut with an ellipsis.
        let mut expected = String::new();
        for c in text.chars().take(120) {
            if must_escape(c) {
                expected.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
            } else {
                expected.push(c);
            }
        }
        if count > 120 {
            expected.push('…');
        }
        prop_assert_eq!(shown, expected);
    }
}

proptest! {
    #![proptest_config(config(2_000))]

    /// Any command line, Unicode or not, gives a request, a help text, or a description of the
    /// mistake in two lines that holds no control character, no bidirectional control and no
    /// other character that must be escaped.
    #[test]
    fn any_command_line_is_a_request_help_or_a_safe_description(
        args in prop::collection::vec(argument(), 0..7),
    ) {
        covers!(P: "ARC-004");
        let line: Vec<OsString> = std::iter::once(OsString::from("firecraft-cli"))
            .chain(args.iter().cloned())
            .collect();
        match parse(line) {
            Ok(Request::Run { id, params }) => {
                        // The ID and the parameters text are the user's own arguments, unchanged.
                prop_assert!(args.iter().any(|arg| arg.to_str() == Some(id.as_str())), "{id:?}");
                if let ParamsSource::Text(text) = params {
                    prop_assert!(args.iter().any(|arg| arg.to_str()
                        .is_some_and(|arg| arg.ends_with(&*text))), "{text:?}");
                }
            }
            Ok(Request::List { .. } | Request::Version) | Err(NotARequest::Help(_)) => {}
            Err(NotARequest::Invalid(text)) => {
                prop_assert!(
                    !text.chars().any(|c| c != '\n' && must_escape(c)),
                    "{args:?}: {text:?}"
                );
                prop_assert_eq!(text.lines().count(), 2, "{:?}: {:?}", args, text);
            }
        }
    }

    /// Any bytes decode as UTF-8 text, without a leading byte-order mark, or are refused as not
    /// UTF-8; and text that decodes reads as JSON or is refused with a line and column.
    #[test]
    fn any_bytes_decode_and_parse_or_are_refused(
        bom in any::<bool>(),
        bytes in prop_oneof![
            prop::collection::vec(any::<u8>(), 0..64),
            hostile_text(32).prop_map(String::into_bytes),
            json_value(3).prop_map(|value| value.to_string().into_bytes()),
            json_value(3).prop_map(|value| {
                // The same JSON in UTF-16, as Windows PowerShell 5.1 writes it.
                let mut wide = vec![0xFF, 0xFE];
                for unit in value.to_string().encode_utf16() {
                    wide.extend_from_slice(&unit.to_le_bytes());
                }
                wide
            }),
        ],
    ) {
        covers!(P: "ARC-004");
        let mut input = if bom { vec![0xEF, 0xBB, 0xBF] } else { Vec::new() };
        input.extend_from_slice(&bytes);
        // One byte-order mark is skipped; a second one is text.
        let body = input.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&input);
        match decode(&input) {
            Ok(text) => {
                prop_assert_eq!(Some(text.as_str()), std::str::from_utf8(body).ok());
                if let Err(error) = firecraft_engine::params::parse_json(&text) {
                    prop_assert!(error.fact("line").is_some());
                }
            }
            Err(error) => {
                prop_assert!(std::str::from_utf8(body).is_err());
                prop_assert_eq!(error.code(), NOT_UTF8);
            }
        }
    }
}

proptest! {
    #![proptest_config(config(24))]

    /// A stream of any length, in pieces of any size and interrupted on the way, is read whole up
    /// to the limit and refused beyond it, without reading more than one byte past the limit; a
    /// stream that fails is unreadable.
    #[test]
    fn a_stream_is_read_up_to_the_limit_and_refused_beyond(
        length in prop_oneof![
            0_u64..5_000,
            (LIMIT - 3)..=(LIMIT + 3),
            Just(LIMIT * 4),
        ],
        piece in prop_oneof![1_usize..16, 4_096_usize..1_048_576],
        interrupt_every in prop_oneof![Just(0_u32), 2_u32..9],
        fail_at_end in any::<bool>(),
    ) {
        covers!(P: "ARC-004");
        // Pieces of a few bytes over 16 MiB would take minutes; long streams come in big pieces.
        let piece = if length > 100_000 { piece.max(65_536) } else { piece };
        let mut stream = Stream {
            left: length,
            fill: b' ',
            piece,
            interrupt_every,
            calls: 0,
            fail_at_end,
        };
        let result = read_limited(&mut stream);
        // At most one byte past the limit was taken from the stream.
        prop_assert!(length - stream.left <= LIMIT + 1);
        match result {
            Ok(bytes) => {
                prop_assert!(length <= LIMIT && !fail_at_end);
                prop_assert_eq!(bytes.len() as u64, length);
            }
            Err(error) if length > LIMIT => prop_assert_eq!(error.code(), TOO_LARGE),
            Err(error) => {
                prop_assert!(fail_at_end);
                prop_assert_eq!(error.code(), UNREADABLE);
            }
        }
    }
}

proptest! {
    #![proptest_config(config(64))]

    /// A parameters file of any content, and a path of any text, gives parameters or a refusal:
    /// the file's JSON as the reader reads it, or the reason it cannot be used.
    #[test]
    fn any_parameters_file_or_path_gives_parameters_or_a_refusal(
        content in prop_oneof![
            prop::collection::vec(any::<u8>(), 0..64),
            json_value(4).prop_map(|value| value.to_string().into_bytes()),
        ],
        name in prop_oneof![
            Just(String::from("params.json")),
            // Relative names only: the test reads what it names, and must not name a device.
            hostile_text(12).prop_map(|name| name.replace([':', '/', '\\'], "_")),
            Just(String::new()),
            Just(String::from(".")),
            Just(String::from("..")),
            Just(String::from("missing/params.json")),
        ],
    ) {
        covers!(P: "ARC-004");
        let dir = TempDir::new("file");
        let path = dir.0.join("params.json");
        std::fs::write(&path, &content).unwrap();
        let read_back = read(&ParamsSource::File(path));
        let expected = decode(&content).and_then(|text| firecraft_engine::params::parse_json(&text));
        prop_assert_eq!(read_back, expected);
        // Any other path, a folder or one that does not exist included, is read or refused.
        match read(&ParamsSource::File(dir.0.join(&name))) {
            Ok(_) => {}
            Err(error) => prop_assert!(matches!(
                error.code().as_str(),
                "cli.params_file.unreadable"
                    | "cli.params.not_utf8"
                    | "command.params.malformed"
                    | "command.params.duplicate_key"
            ), "{name:?}: {error}"),
        }
    }
}

/// A regular file past the limit is refused before it is read.
#[test]
fn a_file_past_the_limit_is_refused_before_it_is_read() {
    covers!("ARC-004");
    let dir = TempDir::new("large");
    let path = dir.0.join("params.json");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(LIMIT + 1).unwrap();
    drop(file);
    assert_eq!(
        read(&ParamsSource::File(path.clone())).unwrap_err().code(),
        TOO_LARGE
    );
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(LIMIT).unwrap();
    drop(file);
    // Exactly the limit is read: 16 MiB of NUL bytes, which are UTF-8 but not JSON.
    assert_eq!(
        read(&ParamsSource::File(path)).unwrap_err().code().as_str(),
        "command.params.malformed"
    );
}
