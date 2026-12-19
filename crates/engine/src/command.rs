//! The typed command interface: what a command implements, and the context it runs in.

use std::sync::Arc;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{BoxFuture, Clock, Logger, MaybeSend, MaybeSync, Spawner};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::invocation::{Emitter, PartialResult, Progress};
use crate::spec::CommandMeta;

/// A command: a type with typed parameters and output and an asynchronous `run`.
///
/// The parameters arrive already checked: [`Engine::invoke`](crate::Engine::invoke) turns JSON
/// into [`Command::Params`] before the command runs, and refuses what does not fit. The JSON
/// Schemas that `commands list` shows are generated from the same two types, so the description
/// cannot drift from the code.
///
/// `run` is called on a task of the `Spawner` port, never on the caller's thread (ARC-040). It
/// may report progress and partial results through the [`Context`]. Cancellation drops the
/// future at its next `await`, so a command stops between two steps without doing anything
/// itself; one that loops over CPU-bound work yields with [`Context::yield_now`] so that it can
/// be stopped, and so that the browser can render meanwhile (ARC-042).
pub trait Command: MaybeSend + MaybeSync + 'static {
    /// The parameters. Usually a struct with `#[serde(deny_unknown_fields)]`, so that a
    /// misspelt parameter is refused instead of ignored. Without `#[serde(alias)]`, which the
    /// generated schema would not show.
    type Params: DeserializeOwned + JsonSchema + MaybeSend + 'static;
    /// The result.
    type Output: Serialize + JsonSchema + MaybeSend + 'static;

    /// What the command declares about itself.
    const META: CommandMeta;

    /// Runs the command.
    fn run<'a>(
        &'a self,
        params: Self::Params,
        context: Context,
    ) -> BoxFuture<'a, Result<Self::Output, Error>>;
}

/// The ports that commands may use. More are added as the commands that need them arrive.
#[derive(Clone)]
pub struct Ports {
    /// Starts tasks and yields.
    pub spawner: Arc<dyn Spawner>,
    /// The time.
    pub clock: Arc<dyn Clock>,
    /// The log.
    pub logger: Logger,
}

impl std::fmt::Debug for Ports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports")
            .field("logger", &self.logger)
            .finish_non_exhaustive()
    }
}

/// What a running command receives: the ports, a way to report, and the cancellation signal.
#[derive(Clone)]
pub struct Context {
    ports: Ports,
    events: Arc<dyn Emitter>,
}

impl Context {
    pub(crate) fn new(ports: Ports, events: Arc<dyn Emitter>) -> Self {
        Self { ports, events }
    }

    /// The ports.
    #[must_use]
    pub const fn ports(&self) -> &Ports {
        &self.ports
    }

    /// Reports progress, which the caller receives as [`Event::Progress`](crate::Event). Never
    /// waits: an unread progress value is replaced by the newer one. Ignored once the invocation
    /// is cancelled or has ended.
    pub fn progress(&self, progress: Progress) {
        self.events.progress(progress);
    }

    /// Reports a partial result, which the caller receives as
    /// [`Event::PartialResult`](crate::Event), for example a page of documents while the query
    /// continues (ARC-036). The value is turned into JSON at once; the future then waits until
    /// the invocation's queue has room ([`PARTIAL_RESULTS_CAPACITY`](crate::PARTIAL_RESULTS_CAPACITY)
    /// unread results), so a slow consumer slows the command down instead of filling memory.
    ///
    /// # Errors
    ///
    /// `Internal` with code `command.partial.not_serializable` if `value` cannot be turned into
    /// JSON, and `Cancelled` with code [`CANCELLED`](crate::CANCELLED) once the invocation is
    /// cancelled; a command that returns that error ends as cancelled. When the handle has been
    /// dropped, the value is discarded and the future resolves at once with `Ok`, since nobody
    /// can read it.
    ///
    /// Several of these futures may wait at once, from clones of the context; each is woken
    /// when room appears (see the [`invocation` module](crate::Invocation)).
    pub fn partial_result<T: Serialize + ?Sized>(&self, value: &T) -> PartialResult {
        let value = serde_json::to_value(value).map(Some).map_err(|_| {
            Some(Error::new(
                Category::Internal,
                error_code!("command.partial.not_serializable"),
            ))
        });
        PartialResult {
            events: Arc::clone(&self.events),
            value,
            waiter: None,
        }
    }

    /// Whether the caller has asked to stop. A command rarely needs this: cancellation drops its
    /// future at the next `await`.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.events.is_cancelled()
    }

    /// Gives other tasks and, in the browser, rendering a turn (ARC-042).
    #[must_use]
    pub fn yield_now(&self) -> BoxFuture<'static, ()> {
        self.ports.spawner.yield_now()
    }
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}
