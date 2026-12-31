//! Everything the CLI prints goes through here.
//!
//! The workspace denies `println!` and `eprintln!` (output belongs to the log facility), and they
//! panic when the reader has gone away, as with `firecraft-cli commands list | head -1`. This
//! module writes to the standard streams directly instead. A closed pipe is not an error: there
//! is nobody left to tell. Any other failure to write is remembered, and the CLI then ends with
//! an exit code of its own, so that a script can tell a truncated output from a complete one. It
//! writes no colour or other terminal codes at all, so nothing changes when the output is a file
//! or a pipe.
//!
//! # What counts as a failure to write
//!
//! The standard library's own `Stdout` and `Stderr` swallow a write to a stream that is not
//! there: on Windows a missing handle, on Unix a descriptor that answers `EBADF`, which is also
//! what a descriptor open for reading only answers. So [`init`] looks at both streams first
//! thing:
//!
//! - on Unix it duplicates each descriptor and writes through the duplicate, which reports every
//!   error; a descriptor that cannot be duplicated is written through the standard library;
//! - on Windows a missing handle fails every write; any other handle is written through the
//!   standard library, which reports a refused write (a handle open for reading only, a full
//!   disk) and converts text for the console.
//!
//! So a full disk and a handle that refuses writes are failures on every platform, and a stream
//! the CLI was started without is one on Windows.
//!
//! On Unix a closed stream (`>&-`) is not, and cannot be: before `main` runs, the Rust runtime
//! opens `/dev/null` on each of the three standard descriptors that is closed, so that a file
//! opened later cannot take its number. The CLI then cannot tell a closed stream from output
//! sent to `/dev/null`, and what it writes is discarded the same way.
//!
//! Text that quotes what the user typed passes through [`printable`] first.
//!
//! # What standard error says
//!
//! Only what these functions make of a value of a type of its own: an error's typed facts
//! ([`err_error`]), the note of a crash ([`err_crash`]), a count ([`err_unread`]), a fixed text
//! ([`err_goes_on`]), and what to tell of an invalid command line ([`err_usage`]). The function
//! that writes any text is private, so the compiler keeps the other files of the CLI from it.
//! `cargo xtask rules` holds that it and what else leads to the stream stay private, which
//! functions here use them, and the parameters and bodies of the functions above. It does not
//! read what the functions that make the JSON put into it, nor how `args.rs` makes a [`Usage`]:
//! that no text of a server or a document gets there rests on their types and on review.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use firecraft_model::{Error, FactItem, FactValue, must_escape};
use firecraft_ports::CrashNote;
use serde_json::{Map, Value, json};

use crate::args::Usage;

/// Set when a write failed for a reason other than a closed pipe.
static FAILED: AtomicBool = AtomicBool::new(false);

/// What became of one write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    /// It was written.
    Done,
    /// The reader has gone away: nothing more to do.
    ReaderGone,
    /// It could not be written.
    Failed,
}

/// Writes `text` and a line break to `stream` in one piece and flushes it.
pub fn write_line(mut stream: impl Write, text: &str) -> Written {
    let mut line = String::with_capacity(text.len().saturating_add(1));
    line.push_str(text);
    line.push('\n');
    match stream
        .write_all(line.as_bytes())
        .and_then(|()| stream.flush())
    {
        Ok(()) => Written::Done,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Written::ReaderGone,
        Err(_) => Written::Failed,
    }
}

fn record(written: Written) {
    if written == Written::Failed {
        FAILED.store(true, Ordering::SeqCst);
    }
}

/// Whether a write to standard output or standard error has failed.
pub fn failed() -> bool {
    FAILED.load(Ordering::SeqCst)
}

/// One of the two standard streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Out,
    Err,
}

/// Where one standard stream's lines go, as [`init`] found it.
enum Target {
    /// Through the standard library's handle.
    Standard,
    /// Through a duplicate of the descriptor, which reports every error (Unix).
    #[cfg_attr(
        not(unix),
        expect(dead_code, reason = "only Unix duplicates the descriptor")
    )]
    Duplicate(Mutex<std::fs::File>),
    /// The stream is not there: every write fails (Windows).
    #[cfg_attr(
        not(windows),
        expect(
            dead_code,
            reason = "only Windows starts a program without a standard stream"
        )
    )]
    Closed,
}

/// The targets of standard output and standard error.
static TARGETS: OnceLock<(Target, Target)> = OnceLock::new();

/// Looks at both standard streams, as the module documentation describes. Called first thing in
/// `main`, before anything opens a file. Without it, lines go through the standard library.
pub fn init() {
    let _ = TARGETS.set((target(Which::Out), target(Which::Err)));
}

#[cfg(unix)]
fn target(which: Which) -> Target {
    use std::os::fd::AsFd;
    let duplicate = match which {
        Which::Out => io::stdout().as_fd().try_clone_to_owned(),
        Which::Err => io::stderr().as_fd().try_clone_to_owned(),
    };
    match duplicate {
        Ok(descriptor) => Target::Duplicate(Mutex::new(std::fs::File::from(descriptor))),
        // Out of descriptors: the stream itself is still there.
        Err(_) => Target::Standard,
    }
}

#[cfg(windows)]
fn target(which: Which) -> Target {
    use std::os::windows::io::AsRawHandle;
    // The standard library gives a null handle for a stream the process was started without.
    let missing = match which {
        Which::Out => io::stdout().as_raw_handle().is_null(),
        Which::Err => io::stderr().as_raw_handle().is_null(),
    };
    if missing {
        Target::Closed
    } else {
        Target::Standard
    }
}

#[cfg(not(any(unix, windows)))]
fn target(_which: Which) -> Target {
    Target::Standard
}

fn write_to(which: Which, text: &str) -> Written {
    let target = TARGETS.get().map(|(out, err)| match which {
        Which::Out => out,
        Which::Err => err,
    });
    match target {
        None | Some(Target::Standard) => match which {
            Which::Out => write_line(io::stdout().lock(), text),
            Which::Err => write_line(io::stderr().lock(), text),
        },
        Some(Target::Duplicate(file)) => {
            let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
            write_line(&mut *file, text)
        }
        Some(Target::Closed) => Written::Failed,
    }
}

/// Writes `text` and a line break to standard output.
pub fn out(text: &str) {
    record(write_to(Which::Out, text));
}

/// Writes `text` and a line break to standard error. Private: see the module documentation.
fn write_err_line(text: &str) {
    record(write_to(Which::Err, text));
}

/// Writes `value` to standard output as indented JSON.
pub fn out_json(value: &Value) {
    out(&pretty(value));
}

/// Writes `error` to standard error as JSON (see [`error_json`]).
pub fn err_error(error: &Error) {
    write_err_line(&pretty(&error_json(error)));
}

/// Writes the note of a crash to standard error as JSON (see [`crash_json`]).
pub fn err_crash(note: &CrashNote) {
    write_err_line(&pretty(&crash_json(note)));
}

/// Writes to standard error that `unread` documents of a result could not be read (see
/// [`unread_json`]).
pub fn err_unread(unread: u64) {
    write_err_line(&pretty(&unread_json(unread)));
}

/// Writes to standard error that the command goes on after an interrupt (see [`goes_on_json`]).
pub fn err_goes_on() {
    write_err_line(&pretty(&goes_on_json()));
}

/// Writes to standard error what is wrong with the command line.
pub fn err_usage(usage: &Usage) {
    write_err_line(usage.as_str());
}

/// The longest quotation of user input that a message shows, in characters.
const QUOTE_LIMIT: usize = 120;

/// `text` with every character that [`must_escape`] names (control characters, the
/// bidirectional controls and other format characters, the line and paragraph separators)
/// replaced by its `\u{…}` escape, and cut to [`QUOTE_LIMIT`] characters, so that a message
/// quoting what the user typed cannot drive the terminal, break into several lines, or reorder
/// or hide part of itself.
pub fn printable(text: &str) -> String {
    let mut shown = String::new();
    for (count, character) in text.chars().enumerate() {
        if count >= QUOTE_LIMIT {
            shown.push('…');
            break;
        }
        if must_escape(character) {
            shown.push_str(&format!("\\u{{{:x}}}", u32::from(character)));
        } else {
            shown.push(character);
        }
    }
    shown
}

/// An error as JSON: its category, its code and its facts, in order. A fact name can occur more
/// than once (a parameter path has one `path` fact per step), so the facts are a list. A fact's
/// value is a text, a number, a flag, or a list of texts and numbers (the confirmations an
/// invocation still needs, SEC-059).
///
/// ```json
/// {"error": {"category": "invalid_input", "code": "command.params.invalid",
///            "facts": [{"name": "problem", "value": "invalid_type"},
///                      {"name": "path", "value": "to"}]}}
/// ```
fn error_json(error: &Error) -> Value {
    let facts = error
        .facts()
        .iter()
        .map(|fact| {
            let value = match &fact.value {
                FactValue::Static(text) => Value::from(text.as_str()),
                FactValue::Declared(name) => Value::from(name.as_str()),
                FactValue::Unsigned(number) => Value::from(*number),
                FactValue::Signed(number) => Value::from(*number),
                FactValue::Flag(flag) => Value::from(*flag),
                FactValue::List(items) => items
                    .iter()
                    .map(|item| match item {
                        FactItem::Static(text) => Value::from(text.as_str()),
                        FactItem::Unsigned(number) => Value::from(*number),
                    })
                    .collect(),
            };
            fact_json(fact.name.as_str(), value)
        })
        .collect();
    wrap(
        error.category().as_str(),
        error.code().as_str(),
        Value::Array(facts),
    )
}

/// The note of a crash in the form of an error: category `internal`, code `app.crashed`, and the
/// facts `version`, `platform` and `location` (`file:line:column`, or null when unknown).
fn crash_json(note: &CrashNote) -> Value {
    let location = note
        .location
        .as_ref()
        .map_or(Value::Null, |location| Value::from(location.to_string()));
    let facts = vec![
        fact_json("version", Value::from(note.version.as_str())),
        fact_json("platform", Value::from(note.platform.as_str())),
        fact_json("location", location),
    ];
    wrap("internal", "app.crashed", Value::Array(facts))
}

fn fact_json(name: &str, value: Value) -> Value {
    let mut object = Map::new();
    object.insert(String::from("name"), Value::from(name));
    object.insert(String::from("value"), value);
    Value::Object(object)
}

fn wrap(category: &str, code: &str, facts: Value) -> Value {
    let mut inner = Map::new();
    inner.insert(String::from("category"), Value::from(category));
    inner.insert(String::from("code"), Value::from(code));
    inner.insert(String::from("facts"), facts);
    let mut outer = Map::new();
    outer.insert(String::from("error"), Value::Object(inner));
    Value::Object(outer)
}

/// The JSON that says beside a result that `unread` of its documents could not be read (SEC-061).
/// It holds their number and nothing else of them.
fn unread_json(unread: u64) -> Value {
    json!({"warning": {
        "code": "firestore.documents_unread",
        "facts": [{"name": "unread", "value": unread}],
    }})
}

/// The JSON that says after an interrupt that the command goes on, since what it has begun cannot be
/// stopped (ARC-037, SEC-092).
fn goes_on_json() -> Value {
    json!({"warning": {"code": "cli.interrupt.command_goes_on", "facts": []}})
}

/// `value` as indented JSON.
fn pretty(value: &Value) -> String {
    // Serializing a `Value` to a string cannot fail: its keys are strings and the writer is
    // memory. The fallback keeps the program total anyway.
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::{self, Write};

    use firecraft_testkit::covers;

    use super::{Written, printable, write_line};

    /// A stream that fails every write with `kind`.
    struct Broken(io::ErrorKind);

    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(self.0))
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from(self.0))
        }
    }

    #[test]
    fn a_closed_pipe_is_quiet_and_any_other_write_error_is_a_failure() {
        covers!("ARC-035");
        let mut buffer = Vec::new();
        assert_eq!(write_line(&mut buffer, "ok"), Written::Done);
        assert_eq!(buffer, b"ok\n");
        assert_eq!(
            write_line(Broken(io::ErrorKind::BrokenPipe), "x"),
            Written::ReaderGone
        );
        for kind in [
            io::ErrorKind::StorageFull,
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::Other,
        ] {
            assert_eq!(write_line(Broken(kind), "x"), Written::Failed, "{kind:?}");
        }
    }

    #[test]
    fn quoted_input_shows_no_control_character_and_has_a_limit() {
        covers!("ARC-035");
        let shown = printable("--x\u{1b}[31mRED\u{1b}]0;title\u{7}\nline2\r\u{9b}");
        assert_eq!(
            shown,
            "--x\\u{1b}[31mRED\\u{1b}]0;title\\u{7}\\u{a}line2\\u{d}\\u{9b}"
        );
        assert!(!shown.chars().any(char::is_control));
        let long = "a".repeat(500);
        assert_eq!(printable(&long).chars().count(), 121);
        assert_eq!(printable("plain"), "plain");
    }

    #[test]
    fn quoted_input_shows_no_character_that_can_reorder_or_hide_text() {
        covers!("ARC-035");
        let hidden = [
            '\u{202A}',
            '\u{202B}',
            '\u{202C}',
            '\u{202D}',
            '\u{202E}',
            '\u{2066}',
            '\u{2067}',
            '\u{2068}',
            '\u{2069}',
            '\u{200E}',
            '\u{200F}',
            '\u{61C}',
            '\u{2028}',
            '\u{2029}',
            '\u{200B}',
            '\u{200C}',
            '\u{200D}',
            '\u{2060}',
            '\u{FEFF}',
            '\u{AD}',
            '\u{E0041}',
        ];
        for c in hidden {
            let shown = printable(&format!("--x{c}y"));
            assert!(!shown.contains(c), "U+{:04X}: {shown:?}", u32::from(c));
            assert_eq!(shown, format!("--x\\u{{{:x}}}y", u32::from(c)));
        }
        assert_eq!(printable("--naïve-日本"), "--naïve-日本");
    }
}
