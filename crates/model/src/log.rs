//! What a log record can hold (ARC-081, SEC-040).
//!
//! A [`Record`] is built from a level, a message, an optional error code, an optional command ID,
//! [`Fact`]s (the same facts that [`Error`] carries) and, for the note of a crash, a
//! [`SourceLocation`]. Every piece of text in it is a [`StaticText`]: text written in the
//! program's source, which nothing produced while the program runs can become (see
//! [`crate::literal`]). So a credential, a token, a header value, a document value or an
//! identifier read at run time cannot be logged, because there is no way to pass one. A caller
//! that needs to say *which* thing was involved names it with a static word and leaves its value
//! out.
//!
//! The message must be text fixed at compile time:
//!
//! ```compile_fail
//! use firecraft_model::log::{Level, Record};
//!
//! let token = String::from("ya29.a0Af");
//! let _ = Record::new(Level::Info, &token);
//! ```
//!
//! and so must the value of a fact:
//!
//! ```compile_fail
//! use firecraft_model::log::{Level, Record};
//! use firecraft_model::text;
//!
//! let header = String::from("Bearer ya29.a0Af");
//! let _ = Record::new(Level::Info, text!("request sent"))
//!     .with_fact(text!("authorization"), header.as_str());
//! ```
//!
//! and a `&'static str` is not enough, since run-time text can be made static:
//!
//! ```compile_fail
//! use std::sync::OnceLock;
//! use firecraft_model::log::{Level, Record};
//!
//! static PROJECT: OnceLock<String> = OnceLock::new();
//! let project: &'static str = PROJECT.get_or_init(|| String::from("shop-prod")).as_str();
//! let _ = Record::new(Level::Info, project);
//! ```
//!
//! Static text, numbers and flags are accepted:
//!
//! ```
//! use firecraft_model::log::{Level, Record};
//! use firecraft_model::text;
//!
//! let record = Record::new(Level::Info, text!("request sent"))
//!     .with_fact(text!("method"), text!("GET"))
//!     .with_fact(text!("status"), 200_u16)
//!     .with_fact(text!("retried"), false);
//! assert_eq!(record.to_string(), "INFO request sent method=GET status=200 retried=false");
//! ```
//!
//! As a second line of defence, a record shows every control character escaped, so it is always
//! exactly one line and cannot drive a terminal, whatever its text holds.
//!
//! Writing records somewhere is the job of the `LogSink` port in `firecraft-ports`; this module
//! only describes them, so that every layer, `model` included, builds them the same way.

use std::fmt;

use crate::error::{Error, ErrorCode, Fact, FactValue};
use crate::literal::{Escaped, StaticText};

/// How important a record is. Ordered from most to least severe, so a sink that keeps records
/// up to a level keeps those that compare `<=` to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Level {
    /// Something failed and was not recovered.
    Error,
    /// Something failed and was recovered, or may need attention.
    Warn,
    /// A normal event worth keeping: a command started or finished.
    Info,
    /// Detail for diagnosing a problem.
    Debug,
}

impl Level {
    /// Every level, from most to least severe.
    pub const ALL: [Self; 4] = [Self::Error, Self::Warn, Self::Info, Self::Debug];

    /// The level's name as it appears in a log line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where in the source something happened: a file, a line and a column, taken from a
/// [`std::panic::Location`], which only the compiler creates, so it cannot carry run-time data.
///
/// The file keeps no folder of the machine that built the program (SEC-043, SEC-089): a file of
/// the workspace keeps its path from the workspace, a file of a crate from a registry or of the
/// standard library its path from that crate's folder, and any other file its name alone.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SourceLocation {
    file: String,
    line: u32,
    column: u32,
}

impl SourceLocation {
    /// The location `location` names.
    #[must_use]
    pub fn new(location: &std::panic::Location<'_>) -> Self {
        Self {
            file: shorten(location.file()),
            line: location.line(),
            column: location.column(),
        }
    }

    /// The file: relative to the workspace or to its crate's directory, or its name alone.
    #[must_use]
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The line, counted from 1.
    #[must_use]
    pub const fn line(&self) -> u32 {
        self.line
    }

    /// The column, counted from 1.
    #[must_use]
    pub const fn column(&self) -> u32 {
        self.column
    }
}

/// `file:line:column`.
impl fmt::Display for SourceLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", Escaped(&self.file), self.line, self.column)
    }
}

/// The part of `file` that names no folder of the machine that built the program (SEC-043),
/// with `/` as the separator. Only a path that is recognisably inside a crate keeps more than
/// its file name:
///
/// - a relative path without `.` or `..` steps: the compiler gives the files of the workspace's
///   own crates relative to the workspace, so every folder in it is a folder of the repository;
/// - a file of a crate from a registry, `…/registry/src/<index>/<name>-<version>/<path>`, keeps
///   `<name>-<version>/<path>`. Where the path has more than one such place, the last one counts:
///   what comes before it may be folders of the machine, one that only looks like a registry
///   crate among them, while what comes after it is inside the crate;
/// - a file of the standard library, `/rustc/<commit>/library/<crate>/<path>`, keeps
///   `<crate>/<path>`.
///
/// Anything else, whatever it looks like (generated code under `target`, a path dependency, a
/// `src` folder in a user's home), keeps its file name alone: the rule never guesses where a
/// crate starts.
fn shorten(file: &str) -> String {
    let unified = file.replace('\\', "/");
    let parts: Vec<&str> = unified.split('/').filter(|part| !part.is_empty()).collect();
    let file_name = || parts.last().copied().unwrap_or_default().to_owned();
    let plain = |steps: &[&str]| {
        !steps.is_empty()
            && steps
                .iter()
                .all(|step| *step != "." && *step != ".." && !step.contains(':'))
    };
    let absolute = unified.starts_with('/') || unified.contains(':');
    if !absolute && plain(&parts) {
        return parts.join("/");
    }
    // `…/registry/src/<index>/<name>-<version>/<path>`, the last such place in the path.
    let registry = (0..parts.len()).rev().find_map(|start| {
        let (Some(&"registry"), Some(&"src"), Some(_index), Some(krate)) = (
            parts.get(start),
            parts.get(start.saturating_add(1)),
            parts.get(start.saturating_add(2)),
            parts.get(start.saturating_add(3)),
        ) else {
            return None;
        };
        let inside = parts.get(start.saturating_add(4)..)?;
        (is_released_crate(krate) && plain(inside)).then(|| start.saturating_add(3))
    });
    // `/rustc/<commit>/library/<crate>/<path>`, from the start of the path only.
    let library = match parts.as_slice() {
        ["rustc", commit, "library", krate, inside @ ..]
            if unified.starts_with("/rustc/")
                && commit.len() >= 7
                && commit.bytes().all(|byte| byte.is_ascii_hexdigit())
                && !krate.is_empty()
                && krate
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                && plain(inside) =>
        {
            Some(3)
        }
        _ => None,
    };
    match registry.or(library).and_then(|start| parts.get(start..)) {
        Some(inside) => inside.join("/"),
        None => file_name(),
    }
}

/// Whether `folder` is named as a registry names a downloaded crate: `<name>-<version>`, with a
/// name of letters, digits, `-` and `_`, and a version that starts `<major>.<minor>.<patch>`.
fn is_released_crate(folder: &str) -> bool {
    folder.match_indices('-').any(|(dash, _)| {
        let (Some(name), Some(version)) =
            (folder.get(..dash), folder.get(dash.saturating_add(1)..))
        else {
            return false;
        };
        let name_ok = !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
        let mut numbers = version.splitn(3, '.');
        let digits = |part: Option<&str>| {
            part.is_some_and(|part| {
                !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
            })
        };
        let patch_ok = numbers.clone().nth(2).is_some_and(|patch| {
            let number_end = patch
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(patch.len());
            number_end > 0
                && patch.get(number_end..).is_some_and(|rest| {
                    rest.is_empty()
                        || ((rest.starts_with('-') || rest.starts_with('+'))
                            && rest.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'+' | b'.')
                            }))
                })
        });
        name_ok && digits(numbers.next()) && digits(numbers.next()) && patch_ok
    })
}

/// One log record. See the [module documentation](self) for why it holds static text only.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Record {
    level: Level,
    message: StaticText,
    code: Option<ErrorCode>,
    command: Option<StaticText>,
    facts: Vec<Fact>,
    location: Option<SourceLocation>,
}

impl Record {
    /// A record at `level` with `message` and nothing else yet.
    #[must_use]
    pub const fn new(level: Level, message: StaticText) -> Self {
        Self {
            level,
            message,
            code: None,
            command: None,
            facts: Vec::new(),
            location: None,
        }
    }

    /// Sets the error code.
    #[must_use]
    pub const fn with_code(mut self, code: ErrorCode) -> Self {
        self.code = Some(code);
        self
    }

    /// Sets the ID of the command the record is about. It is static text: the engine logs the
    /// IDs that commands declare in the source, never an ID a caller typed.
    #[must_use]
    pub const fn with_command(mut self, command: StaticText) -> Self {
        self.command = Some(command);
        self
    }

    /// Sets the place in the source the record is about, for the note of a crash (SEC-043).
    #[must_use]
    pub fn with_location(mut self, location: SourceLocation) -> Self {
        self.location = Some(location);
        self
    }

    /// Adds a fact. Facts keep the order in which they were added.
    #[must_use]
    pub fn with_fact(mut self, name: StaticText, value: impl Into<FactValue>) -> Self {
        self.facts.push(Fact {
            name,
            value: value.into(),
        });
        self
    }

    /// Takes the code of `error`, and its category and facts as facts. An [`Error`] holds static
    /// text only, so nothing that it carries can break the rule of this module.
    #[must_use]
    pub fn with_error(mut self, error: &Error) -> Self {
        self.code = Some(error.code());
        self = self.with_fact(crate::text!("category"), error.category().text());
        self.facts.extend_from_slice(error.facts());
        self
    }

    /// The level.
    #[must_use]
    pub const fn level(&self) -> Level {
        self.level
    }

    /// The message.
    #[must_use]
    pub const fn message(&self) -> StaticText {
        self.message
    }

    /// The error code, if any.
    #[must_use]
    pub const fn code(&self) -> Option<ErrorCode> {
        self.code
    }

    /// The command ID, if any.
    #[must_use]
    pub const fn command(&self) -> Option<StaticText> {
        self.command
    }

    /// The source location, if any.
    #[must_use]
    pub const fn location(&self) -> Option<&SourceLocation> {
        self.location.as_ref()
    }

    /// The facts, in the order they were added.
    #[must_use]
    pub fn facts(&self) -> &[Fact] {
        &self.facts
    }

    /// The first fact called `name`, if any.
    #[must_use]
    pub fn fact(&self, name: &str) -> Option<FactValue> {
        self.facts
            .iter()
            .find(|fact| fact.name == name)
            .map(|fact| fact.value.clone())
    }
}

/// `LEVEL message command=… code=… name=value … at=file:line:column`, on one line. Every control
/// character is escaped, so a record is exactly one line even if its source text held a line
/// break.
impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.level, Escaped(self.message.as_str()))?;
        if let Some(command) = self.command {
            write!(f, " command={}", Escaped(command.as_str()))?;
        }
        if let Some(code) = self.code {
            write!(f, " code={}", Escaped(code.as_str()))?;
        }
        for fact in &self.facts {
            write!(f, " {}={}", Escaped(fact.name.as_str()), fact.value)?;
        }
        if let Some(location) = &self.location {
            write!(f, " at={location}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod properties;

#[cfg(test)]
mod tests {
    use super::{Level, Record, SourceLocation, shorten};
    use crate::error::{Category, Error, FactValue};
    use crate::{error_code, text};
    use firecraft_testkit::covers;

    #[test]
    fn a_record_shows_its_parts_on_one_line_in_order() {
        covers!("ARC-081", "SEC-040");
        let record = Record::new(Level::Info, text!("command finished"))
            .with_command(text!("app.info"))
            .with_fact(text!("effect"), text!("local"))
            .with_fact(text!("duration_ms"), 12_u64);
        assert_eq!(
            record.to_string(),
            "INFO command finished command=app.info effect=local duration_ms=12"
        );
        assert_eq!(record.level(), Level::Info);
        assert_eq!(record.message(), "command finished");
        assert_eq!(record.command(), Some(text!("app.info")));
        assert_eq!(record.code(), None);
        assert_eq!(record.fact("duration_ms"), Some(FactValue::Unsigned(12)));
        assert_eq!(record.facts().len(), 2);
    }

    #[test]
    fn a_record_takes_an_errors_code_category_and_facts() {
        covers!("ARC-081", "SEC-040");
        let error = Error::new(Category::Network, error_code!("network.timeout"))
            .with_fact(text!("phase"), text!("connect"));
        let record = Record::new(Level::Warn, text!("command failed")).with_error(&error);
        assert_eq!(record.code(), Some(error_code!("network.timeout")));
        assert_eq!(
            record.to_string(),
            "WARN command failed code=network.timeout category=network phase=connect"
        );
        let coded = Record::new(Level::Error, text!("x")).with_code(error_code!("a.b"));
        assert_eq!(coded.code(), Some(error_code!("a.b")));
    }

    #[test]
    fn a_line_break_in_a_fact_cannot_start_a_new_log_line() {
        covers!("ARC-081", "SEC-040");
        let record = Record::new(Level::Info, text!("a\nWARN forged"))
            .with_fact(text!("note\r\n"), text!("one\nINFO forged line\u{1b}[31m"));
        let line = record.to_string();
        assert_eq!(line.lines().count(), 1, "{line}");
        assert!(!line.chars().any(char::is_control), "{line}");
        assert_eq!(
            line,
            "INFO a\\nWARN forged note\\r\\n=one\\nINFO forged line\\u{1b}[31m"
        );
    }

    #[test]
    fn a_source_location_keeps_no_folder_of_the_build_machine() {
        covers!("SEC-043");
        let here = SourceLocation::new(std::panic::Location::caller());
        assert_eq!(here.file(), "crates/model/src/log.rs");
        assert!(here.line() > 0 && here.column() > 0);
        assert_eq!(
            shorten("crates/engine/src/lib.rs"),
            "crates/engine/src/lib.rs"
        );
        assert_eq!(
            shorten("/home/b/.cargo/registry/src/index.crates.io-1/tokio-1.54.2/src/runtime/x.rs"),
            "tokio-1.54.2/src/runtime/x.rs"
        );
        assert_eq!(
            shorten(r"C:\Users\b\.cargo\registry\src\i\serde-1.0.230\src\de.rs"),
            "serde-1.0.230/src/de.rs"
        );
        assert_eq!(
            shorten("/rustc/17067e9ac6d7e98f18d4a1a4c1a0b1e2d9f1c3a4/library/std/src/thread.rs"),
            "std/src/thread.rs"
        );
        assert_eq!(shorten("/x.rs"), "x.rs");
        // The review's cases: a `src` folder above generated code, and one at the root.
        assert_eq!(
            shorten(r"C:\Users\alice\src\firecraft\target\release\build\foo-1234\out\gen.rs"),
            "gen.rs"
        );
        assert_eq!(shorten("/src/alice/firecraft/crates/x/tests/t.rs"), "t.rs");
        // A folder named like a released crate, but not in a registry's layout.
        assert_eq!(shorten("/home/alice/serde-1.0.0/src/de.rs"), "de.rs");
        assert_eq!(shorten("/home/alice/work/serde-1.0.0/src/de.rs"), "de.rs");
        assert_eq!(
            shorten("/home/alice/registry/serde-1.0.0/src/de.rs"),
            "de.rs"
        );
        assert_eq!(shorten("/rustc/abc/library/std/src/thread.rs"), "thread.rs");
        assert_eq!(shorten("/home/rustc/0123abcd/library/std/src/x.rs"), "x.rs");
        // A relative path that climbs out of the workspace.
        assert_eq!(shorten("../../alice/project/src/lib.rs"), "lib.rs");
        assert_eq!(
            shorten(r"crates\engine\src\lib.rs"),
            "crates/engine/src/lib.rs"
        );
        assert_eq!(
            shorten("C:relative.rs"),
            "C:relative.rs".rsplit('/').next().unwrap()
        );
        assert_eq!(shorten(""), "");
        let record = Record::new(Level::Error, text!("crashed")).with_location(here.clone());
        assert_eq!(record.location(), Some(&here));
        assert!(
            record
                .to_string()
                .starts_with("ERROR crashed at=crates/model/src/log.rs:")
        );
    }

    /// A step with a colon inside a registry crate or the standard library is no folder of the
    /// crate: on Windows `D:` starts a path of its own, so what follows a registry's layout can
    /// be a second, absolute path of the machine. Such a path keeps its file name alone.
    #[test]
    fn a_crate_path_with_a_step_that_has_a_colon_keeps_its_file_name_alone() {
        covers!("SEC-043");
        assert_eq!(
            shorten(r"C:\Users\b\.cargo\registry\src\i\serde-1.0.230\D:\Users\alice\de.rs"),
            "de.rs"
        );
        assert_eq!(
            shorten("/home/b/.cargo/registry/src/i/serde-1.0.230/src/x:y/de.rs"),
            "de.rs"
        );
        assert_eq!(
            shorten("/rustc/17067e9ac6d7e98f18d4a1a4c1a0b1e2d9f1c3a4/library/std/D:/x.rs"),
            "x.rs"
        );
        // Without the colon, the same paths keep the crate and the path inside it.
        assert_eq!(
            shorten("/home/b/.cargo/registry/src/i/serde-1.0.230/src/xy/de.rs"),
            "serde-1.0.230/src/xy/de.rs"
        );
    }

    /// Builds hostile paths from the folders of an imagined build machine, named `SECRET…`,
    /// mixed with names that look like parts of a crate, on both path styles, and checks that no
    /// such folder survives.
    #[test]
    fn no_folder_of_the_build_machine_survives_whatever_the_path_looks_like() {
        covers!("SEC-043", "SEC-089");
        const FOLDERS: &[&str] = &[
            "SECRET",
            "SECRETuser",
            "src",
            "tests",
            "examples",
            "registry",
            "library",
            "rustc",
            "..",
            ".",
            "target",
            "out",
            "crates",
            "apps",
            "index.crates.io-1",
            "0123456789abcdef",
            "std",
            "build",
            "home",
            "Users",
        ];
        const ROOTS: &[&str] = &[
            "/",
            r"C:\",
            r"\\?\C:\",
            r"\\server\share\",
            "C:/",
            "../",
            r"..\",
        ];
        // Each tail ends the path; none holds a folder of the machine.
        const TAILS: &[(&str, Option<&str>)] = &[
            ("f.rs", None),
            ("src/f.rs", None),
            ("out/gen.rs", None),
            ("tests/t.rs", None),
            (
                "registry/src/index.crates.io-1/foo-1.2.3/src/de.rs",
                Some("foo-1.2.3/src/de.rs"),
            ),
        ];
        // A fixed pseudo-random sequence, so that a failure repeats.
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |bound: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed.checked_rem(u64::try_from(bound).unwrap()).unwrap()).unwrap()
        };
        for _ in 0..20_000 {
            let root = ROOTS[next(ROOTS.len())];
            let (tail, kept) = TAILS[next(TAILS.len())];
            let separator = if next(2) == 0 { "/" } else { r"\" };
            let mut steps: Vec<&str> = (0..next(7)).map(|_| FOLDERS[next(FOLDERS.len())]).collect();
            steps.extend(tail.split('/'));
            let path = format!("{root}{}", steps.join(separator));
            let shown = shorten(&path);
            assert!(!shown.contains("SECRET"), "{path} gave {shown}");
            assert!(
                !shown.starts_with('/') && !shown.contains(':'),
                "{path} gave {shown}"
            );
            assert!(
                !shown.split('/').any(|step| step == ".."),
                "{path} gave {shown}"
            );
            let file = tail.rsplit('/').next().unwrap();
            assert!(shown.ends_with(file), "{path} gave {shown}");
            if let Some(kept) = kept {
                assert_eq!(shown, kept, "{path}");
            }
        }
    }

    /// SEC-043's note names the source file, the line and the column, in that order, as
    /// `file:line:column`, the form editors and the compiler use to open a place in a file.
    #[test]
    fn a_source_location_shows_as_file_line_column() {
        covers!("SEC-043");
        let location = SourceLocation {
            file: String::from("crates/model/src/log.rs"),
            line: 12,
            column: 345,
        };
        assert_eq!(location.to_string(), "crates/model/src/log.rs:12:345");
        let record = Record::new(Level::Error, text!("crashed")).with_location(location);
        assert_eq!(
            record.to_string(),
            "ERROR crashed at=crates/model/src/log.rs:12:345"
        );
    }

    #[test]
    fn levels_are_ordered_from_most_to_least_severe() {
        covers!("ARC-081");
        assert!(Level::ALL.is_sorted());
        assert!(Level::Error < Level::Debug);
        let names: Vec<_> = Level::ALL.iter().map(ToString::to_string).collect();
        assert_eq!(names, ["ERROR", "WARN", "INFO", "DEBUG"]);
    }
}
