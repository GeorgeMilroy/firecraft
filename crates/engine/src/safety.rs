//! The safety policy (ARC-033, spec 003 section 7): one function that every invocation whose
//! effect is `write` or `destructive` passes before its command's body can run, and the rule
//! that interactive-only commands are refused to other callers (ARC-039).
//!
//! The gate is reached only from the engine's dispatch: a command's `run` needs a
//! [`Context`](crate::Context), which only the engine can make, so no caller holding a command
//! can run its body around the gate.
//!
//! The rules, in the order they are applied:
//!
//! 1. the read-only rule of SEC-050: a connection marked read-only refuses every `write` and
//!    `destructive` invocation; a connection the engine does not know refuses them as well,
//!    because whether it is read-only cannot be told. The engine knows the saved connections
//!    once it has read them from the store: an invocation that arrives before that (the one
//!    command of a CLI run, a command sent while the store is still opening) is judged after
//!    they are read, and still before its confirmation and its body.
//!
//! The other rules of spec 003 section 7 join this list in the milestones that spec gives them.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use firecraft_model::{Category, Effect, Error, ErrorCode, error_code, text};

use crate::spec::CommandMeta;

/// The code of an invocation the safety policy refused because its connection is read-only.
pub const READ_ONLY: ErrorCode = error_code!("safety.read_only");
/// The code of a `write` or `destructive` invocation on a connection the engine does not know.
pub const UNKNOWN_CONNECTION: ErrorCode = error_code!("safety.unknown_connection");
/// The code of an interactive-only command invoked by a caller that is not interactive.
pub const INTERACTIVE_ONLY: ErrorCode = error_code!("command.interactive_only");

/// Who invokes a command (ARC-039).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Caller {
    /// The interface, on the user's action.
    Interface,
    /// The command-line interface, run by the user.
    Cli,
    /// A script (spec 014).
    Script,
    /// An automation client (spec 014).
    Automation,
    /// The assistant (spec 016).
    Assistant,
}

impl Caller {
    /// Whether this caller is the user at the interface or the CLI: the only callers of an
    /// interactive-only command.
    #[must_use]
    pub const fn is_interactive(self) -> bool {
        matches!(self, Self::Interface | Self::Cli)
    }

    fn text(self) -> firecraft_model::StaticText {
        match self {
            Self::Interface => text!("interface"),
            Self::Cli => text!("cli"),
            Self::Script => text!("script"),
            Self::Automation => text!("automation"),
            Self::Assistant => text!("assistant"),
        }
    }
}

/// What the safety policy knows of a connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ConnectionMarks {
    /// The connection is marked read-only (SEC-050).
    pub read_only: bool,
}

/// The marks of the connections the engine knows, by connection ID. The connection commands
/// keep it current from the store; until they exist it is empty.
#[derive(Debug, Default)]
pub(crate) struct Marks {
    connections: Mutex<BTreeMap<String, ConnectionMarks>>,
    /// Whether the saved connections are read into the marks. Until they are, a connection
    /// the marks do not know may be a saved one.
    saved_read: AtomicBool,
}

impl Marks {
    /// Whether the saved connections are read into the marks.
    pub(crate) fn saved_read(&self) -> bool {
        self.saved_read.load(Ordering::Acquire)
    }

    /// Says whether the saved connections are read: when the store's connections are attached,
    /// and when they are forgotten.
    pub(crate) fn set_saved_read(&self, read: bool) {
        self.saved_read.store(read, Ordering::Release);
    }

    pub(crate) fn get(&self, connection: &str) -> Option<ConnectionMarks> {
        self.connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(connection)
            .copied()
    }

    pub(crate) fn set(&self, connection: &str, marks: Option<ConnectionMarks>) {
        let mut connections = self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match marks {
            Some(marks) => {
                connections.insert(connection.to_owned(), marks);
            }
            None => {
                connections.remove(connection);
            }
        }
    }
}

/// One invocation as the policy sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Check<'a> {
    pub(crate) meta: &'a CommandMeta,
    pub(crate) caller: Caller,
    /// The connection the invocation acts on, as its parameters name it.
    pub(crate) connection: Option<&'a str>,
}

/// Refuses an interactive-only command to a caller that is not interactive (ARC-039).
pub(crate) fn admit_caller(check: &Check<'_>) -> Result<(), Error> {
    if check.meta.interactive_only && !check.caller.is_interactive() {
        return Err(Error::new(Category::Permission, INTERACTIVE_ONLY)
            .with_fact(text!("caller"), check.caller.text()));
    }
    Ok(())
}

/// The safety gate (ARC-033): every invocation whose effect is `write` or `destructive` passes
/// here before its command's body can run; `local` and `read` invocations are outside it.
pub(crate) fn gate(check: &Check<'_>, marks: &Marks) -> Result<(), Error> {
    if check.meta.effect < Effect::Write {
        return Ok(());
    }
    read_only_rule(check, marks)
}

/// SEC-050: a read-only connection refuses every `write` and `destructive` invocation, before
/// anything is sent.
fn read_only_rule(check: &Check<'_>, marks: &Marks) -> Result<(), Error> {
    let Some(connection) = check.connection else {
        return Ok(());
    };
    match marks.get(connection) {
        Some(ConnectionMarks { read_only: false }) => Ok(()),
        Some(ConnectionMarks { read_only: true }) => {
            Err(Error::new(Category::Permission, READ_ONLY)
                .with_fact(text!("rule"), text!("read_only"))
                .with_fact(text!("effect"), check.meta.effect.text()))
        }
        None => Err(Error::new(Category::NotFound, UNKNOWN_CONNECTION)
            .with_fact(text!("rule"), text!("read_only"))
            .with_fact(text!("effect"), check.meta.effect.text())),
    }
}
