//! What a log record can hold (ARC-081, SEC-040).
//!
//! A [`Record`] is built from a level, a message, an optional error code, an optional command ID
//! and [`Fact`]s, the same facts that [`Error`] carries. Every piece of text in it is
//! `&'static str`: text written in the program's source, never text produced while it runs. So a
//! credential, a token, a header value, a document value or an identifier read at run time
//! cannot be logged, because there is no way to pass one. A caller that needs to say *which*
//! thing was involved names it with a static word and leaves its value out.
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
//!
//! let header = String::from("Bearer ya29.a0Af");
//! let _ = Record::new(Level::Info, "request sent").with_fact("authorization", header.as_str());
//! ```
//!
//! Static text, numbers and flags are accepted:
//!
//! ```
//! use firecraft_model::log::{Level, Record};
//!
//! let record = Record::new(Level::Info, "request sent")
//!     .with_fact("method", "GET")
//!     .with_fact("status", 200_u16)
//!     .with_fact("retried", false);
//! assert_eq!(record.to_string(), "INFO request sent method=GET status=200 retried=false");
//! ```
//!
//! Writing records somewhere is the job of the `LogSink` port in `firecraft-ports`; this module
//! only describes them, so that every layer, `model` included, builds them the same way.

use std::fmt;

use crate::error::{Error, ErrorCode, Fact, FactValue};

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

/// One log record. See the [module documentation](self) for why it holds static text only.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Record {
    level: Level,
    message: &'static str,
    code: Option<ErrorCode>,
    command: Option<&'static str>,
    facts: Vec<Fact>,
}

impl Record {
    /// A record at `level` with `message` and nothing else yet.
    #[must_use]
    pub const fn new(level: Level, message: &'static str) -> Self {
        Self {
            level,
            message,
            code: None,
            command: None,
            facts: Vec::new(),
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
    pub const fn with_command(mut self, command: &'static str) -> Self {
        self.command = Some(command);
        self
    }

    /// Adds a fact. Facts keep the order in which they were added.
    #[must_use]
    pub fn with_fact(mut self, name: &'static str, value: impl Into<FactValue>) -> Self {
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
        self = self.with_fact("category", error.category().as_str());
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
    pub const fn message(&self) -> &'static str {
        self.message
    }

    /// The error code, if any.
    #[must_use]
    pub const fn code(&self) -> Option<ErrorCode> {
        self.code
    }

    /// The command ID, if any.
    #[must_use]
    pub const fn command(&self) -> Option<&'static str> {
        self.command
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
            .map(|fact| fact.value)
    }
}

/// `LEVEL message command=… code=… name=value …`, on one line. Static text cannot hold a line
/// break that a run-time value smuggled in, so a record is always exactly one line as long as the
/// source contains none.
impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.level, self.message)?;
        if let Some(command) = self.command {
            write!(f, " command={command}")?;
        }
        if let Some(code) = self.code {
            write!(f, " code={code}")?;
        }
        for fact in &self.facts {
            write!(f, " {}={}", fact.name, fact.value)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Level, Record};
    use crate::error::{Category, Error, FactValue};
    use crate::error_code;
    use firecraft_testkit::covers;

    #[test]
    fn a_record_shows_its_parts_on_one_line_in_order() {
        covers!("ARC-081", "SEC-040");
        let record = Record::new(Level::Info, "command finished")
            .with_command("app.info")
            .with_fact("effect", "local")
            .with_fact("duration_ms", 12_u64);
        assert_eq!(
            record.to_string(),
            "INFO command finished command=app.info effect=local duration_ms=12"
        );
        assert_eq!(record.level(), Level::Info);
        assert_eq!(record.message(), "command finished");
        assert_eq!(record.command(), Some("app.info"));
        assert_eq!(record.code(), None);
        assert_eq!(record.fact("duration_ms"), Some(FactValue::Unsigned(12)));
        assert_eq!(record.facts().len(), 2);
    }

    #[test]
    fn a_record_takes_an_errors_code_category_and_facts() {
        covers!("ARC-081", "SEC-040");
        let error = Error::new(Category::Network, error_code!("network.timeout"))
            .with_fact("phase", "connect");
        let record = Record::new(Level::Warn, "command failed").with_error(&error);
        assert_eq!(record.code(), Some(error_code!("network.timeout")));
        assert_eq!(
            record.to_string(),
            "WARN command failed code=network.timeout category=network phase=connect"
        );
        let coded = Record::new(Level::Error, "x").with_code(error_code!("a.b"));
        assert_eq!(coded.code(), Some(error_code!("a.b")));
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
