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

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};

use firecraft_model::must_escape;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text, json_value};
use firecraft_testkit::{TempDir, covers};
use serde_json::Value;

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

/// A command line the grammar admits, or nearly so: `commands list` with or without `--json`,
/// `--version`, or `run` with an ID and one way of giving parameters, each value any text. Lines
/// of random arguments seldom form a request, so these make sure every request is checked.
fn built_line() -> impl Strategy<Value = Vec<OsString>> {
    let value = || {
        prop_oneof![
            2 => prop::sample::select(&["{}", "[1]", "params.json", "-", ""][..]).prop_map(String::from),
            1 => hostile_text(8),
        ]
    };
    let params = prop_oneof![
        Just(vec![]),
        value().prop_map(|text| vec![String::from("--params"), text]),
        value().prop_map(|text| vec![format!("--params={text}")]),
        value().prop_map(|path| vec![String::from("--params-file"), path]),
        value().prop_map(|path| vec![format!("--params-file={path}")]),
        Just(vec![String::from("--params-file"), String::from("-")]),
    ];
    let id = prop_oneof![
        3 => Just(String::from("app.info")),
        1 => hostile_text(8),
    ];
    let line = prop_oneof![
        any::<bool>().prop_map(|json| {
            let mut line = vec![String::from("commands"), String::from("list")];
            if json {
                line.push(String::from("--json"));
            }
            line
        }),
        prop::sample::select(&["--version", "-V"][..]).prop_map(|flag| vec![String::from(flag)]),
        (id, params, any::<bool>()).prop_map(|(id, params, early)| {
            // Options may come before the ID as well as after it.
            let mut line = vec![String::from("run")];
            if early {
                line.extend(params);
                line.push(id);
            } else {
                line.push(id);
                line.extend(params);
            }
            line
        }),
    ];
    line.prop_map(|line| line.into_iter().map(OsString::from).collect())
}

/// Any command line: random arguments, or one built by the grammar.
fn command_line() -> impl Strategy<Value = Vec<OsString>> {
    prop_oneof![prop::collection::vec(argument(), 0..7), built_line(),]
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

/// A new directory of this test's own, removed when dropped.
fn temp_dir() -> TempDir {
    TempDir::new("firecraft-cli-properties").unwrap()
}

/// Whether `args` give the option `name` with the value `value`, as `name value` or
/// `name=value`, before any `--`.
fn gives(args: &[OsString], name: &str, value: &OsStr) -> bool {
    let options = options(args);
    let joined = value
        .to_str()
        .map(|value| OsString::from(format!("{name}={value}")));
    options
        .windows(2)
        .any(|pair| pair[0] == name && pair[1] == value)
        || options.iter().any(|arg| Some(arg) == joined.as_ref())
}

/// The arguments before the first `--`, which alone can be options.
fn options(args: &[OsString]) -> &[OsString] {
    let end = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    &args[..end]
}

/// Whether some option names `name`, alone or with `=` and a value.
fn names(args: &[OsString], name: &str) -> bool {
    options(args).iter().any(|arg| {
        arg.to_str()
            .is_some_and(|arg| arg == name || arg.starts_with(&format!("{name}=")))
    })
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
        args in command_line(),
    ) {
        covers!(P: "ARC-004");
        let line: Vec<OsString> = std::iter::once(OsString::from("firecraft-cli"))
            .chain(args.iter().cloned())
            .collect();
        // What each request must have been asked with, read from the arguments themselves.
        let position = |word: &str| args.iter().position(|arg| arg == word);
        match parse(line) {
            Ok(Request::Run { id, params, .. }) => {
                let run = position("run");
                prop_assert!(run.is_some(), "{args:?}");
                // The ID is the user's own argument after `run`, unchanged.
                prop_assert!(
                    args[run.unwrap() + 1..].iter().any(|arg| arg.to_str() == Some(id.as_str())),
                    "{id:?} in {args:?}"
                );
                match &params {
                    ParamsSource::Text(text) => {
                        prop_assert!(gives(&args, "--params", OsStr::new(text)), "{text:?} in {args:?}");
                    }
                    ParamsSource::File(path) => {
                        prop_assert!(path.as_os_str() != "-");
                        prop_assert!(gives(&args, "--params-file", path.as_os_str()), "{path:?} in {args:?}");
                    }
                    ParamsSource::Stdin => {
                        prop_assert!(gives(&args, "--params-file", OsStr::new("-")), "{args:?}");
                    }
                    ParamsSource::Empty => {
                        prop_assert!(
                            !names(&args, "--params") && !names(&args, "--params-file"),
                            "{args:?}"
                        );
                    }
                }
            }
            Ok(Request::List { json }) => {
                let commands = position("commands");
                prop_assert!(
                    commands.is_some_and(|commands| args[commands..].iter().any(|arg| arg == "list")),
                    "{args:?}"
                );
                // `--json` asks for JSON, and nothing else does.
                prop_assert_eq!(json, options(&args).iter().any(|arg| arg == "--json"), "{:?}", args);
            }
            Ok(Request::Version) => {
                let asked = options(&args).iter().any(|arg| {
                    arg == "--version"
                        || arg.to_str().is_some_and(|arg| {
                            arg.starts_with('-') && !arg.starts_with("--") && arg.contains('V')
                        })
                });
                prop_assert!(asked, "{args:?}");
            }
            Err(NotARequest::Help(_)) => {}
            Err(NotARequest::Invalid(usage)) => {
                let text = usage.as_str();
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
                prop_assert_eq!(Some(text), std::str::from_utf8(body).ok());
                if let Err(error) = firecraft_engine::params::parse_json(text) {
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

/// The command lines drawn by the property above reach every outcome: each request, each way
/// of giving parameters, `--json` both given and not, help and mistakes.
#[test]
fn the_generated_command_lines_reach_every_outcome() {
    covers!("ARC-004");
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for args in firecraft_testkit::property::draw(&command_line(), 2_000) {
        let line = std::iter::once(OsString::from("firecraft-cli")).chain(args);
        let outcome = match parse(line) {
            Ok(Request::Run {
                params: ParamsSource::Text(_),
                ..
            }) => "run, text",
            Ok(Request::Run {
                params: ParamsSource::File(_),
                ..
            }) => "run, file",
            Ok(Request::Run {
                params: ParamsSource::Stdin,
                ..
            }) => "run, input",
            Ok(Request::Run {
                params: ParamsSource::Empty,
                ..
            }) => "run, none",
            Ok(Request::List { json: true }) => "list as JSON",
            Ok(Request::List { json: false }) => "list as a table",
            Ok(Request::Version) => "version",
            Err(NotARequest::Help(_)) => "help",
            Err(NotARequest::Invalid(_)) => "mistake",
        };
        *counts.entry(outcome).or_default() += 1;
    }
    println!("{counts:?}");
    for outcome in [
        "run, text",
        "run, file",
        "run, input",
        "run, none",
        "list as JSON",
        "list as a table",
        "version",
        "help",
        "mistake",
    ] {
        let count = counts.get(outcome).copied().unwrap_or(0);
        assert!(count >= 20, "{outcome}: {count} of 2000 in {counts:?}");
    }
}

/// What the parameters file's content must give, worked out here from the rules of
/// `crate::params`: one UTF-8 byte-order mark is skipped, the rest must be UTF-8, and then JSON
/// as serde_json reads it; or the code of the refusal (the reader of `firecraft_engine` may also
/// refuse JSON that serde_json refuses for a repeated key first).
fn expected_from(content: &[u8]) -> Result<Value, &'static [&'static str]> {
    let body = content
        .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
        .unwrap_or(content);
    let Ok(text) = std::str::from_utf8(body) else {
        return Err(&["cli.params.not_utf8"]);
    };
    serde_json::from_str::<Value>(text)
        .map_err(|_| &["command.params.malformed", "command.params.duplicate_key"][..])
}

proptest! {
    #![proptest_config(config(64))]

    /// A parameters file of any content gives the JSON it holds or the reason it cannot be used,
    /// as worked out from the content itself; and any other path, a folder, one that does not
    /// exist or one of any name, is refused as unreadable. The names cannot spell a device of
    /// Windows (`con`, `nul`, `aux`, `prn`, `com1`, `lpt1`, …, with or without an extension)
    /// whatever the seed, since every one starts with `x-`.
    #[test]
    fn any_parameters_file_or_path_gives_parameters_or_a_refusal(
        content in prop_oneof![
            prop::collection::vec(any::<u8>(), 0..64),
            json_value(4).prop_map(|value| value.to_string().into_bytes()),
            json_value(4).prop_map(|value| {
                let mut bytes = vec![0xEF, 0xBB, 0xBF];
                bytes.extend_from_slice(value.to_string().as_bytes());
                bytes
            }),
        ],
        name in prop_oneof![
            Just(String::from("params.json")),
            // Relative names only, in the test's own folder.
            hostile_text(12).prop_map(|name| format!("x-{}", name.replace([':', '/', '\\'], "_"))),
            Just(String::new()),
            Just(String::from(".")),
            Just(String::from("..")),
            Just(String::from("missing/params.json")),
        ],
    ) {
        covers!(P: "ARC-004");
        let dir = temp_dir();
        let path = dir.path().join("params.json");
        std::fs::write(&path, &content).unwrap();
        let read_back = read(&ParamsSource::File(path));
        match (expected_from(&content), &read_back) {
            (Ok(expected), Ok(value)) => prop_assert_eq!(value, &expected),
            (Err(codes), Err(error)) => {
                prop_assert!(codes.contains(&error.code().as_str()), "{error}");
            }
            (expected, _) => {
                return Err(TestCaseError::fail(format!(
                    "{content:?}: expected {expected:?}, read {read_back:?}"
                )));
            }
        }
        // The same file by another spelling of its path is the same file; anything else is
        // refused as unreadable, never read as something else.
        let other = read(&ParamsSource::File(dir.path().join(&name)));
        if name == "params.json" {
            prop_assert_eq!(&other, &read_back);
        } else {
            prop_assert_eq!(
                other.as_ref().map_err(|error| error.code().as_str()),
                Err("cli.params_file.unreadable"),
                "{:?}", name
            );
        }
    }
}

/// A regular file past the limit is refused before it is read.
#[test]
fn a_file_past_the_limit_is_refused_before_it_is_read() {
    covers!("ARC-004");
    let dir = temp_dir();
    let path = dir.path().join("params.json");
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
