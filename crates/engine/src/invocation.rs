//! An invocation's events and the handle that delivers them (ARC-036, ARC-040).
//!
//! # The order of events
//!
//! Every invocation delivers events in this order, as a regular expression:
//!
//! ```text
//! (Started (Progress | PartialResult)*)? (Finished | Failed | Cancelled)
//! ```
//!
//! - Exactly one terminal event (`Finished`, `Failed` or `Cancelled`) ends every invocation, and
//!   nothing follows it.
//! - `Started` comes when the command begins to run on its task. An invocation refused before
//!   that (an unknown command, parameters that do not fit, a spawner that is shutting down) has
//!   only `Failed`. One cancelled before it began has only `Cancelled`.
//! - `Finished` always follows `Started`.
//! - `Cancelled` follows [`Invocation::cancel`] once the command's work has been dropped, so no
//!   further step of it runs. A command that finishes before it notices the cancellation ends
//!   with `Finished` or `Failed` instead.
//! - If the task is dropped without finishing (the runtime shuts down), the invocation ends with
//!   `Failed`, category `Internal`, code `command.abandoned`, so a caller never waits forever.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context as TaskContext, Poll, Waker};

use firecraft_model::{Category, Effect, Error, Level, MonotonicTime, Record, error_code};
use firecraft_ports::{BoxFuture, Clock, Logger, MaybeSend, MaybeSync};
use serde_json::Value;

/// Something the engine calls whenever an event becomes available, so that the interface can
/// repaint then, and only then (ARC-043). Any `Fn()` that may be shared is one.
///
/// It is called on whichever thread produced the event, while no lock is held. It must return
/// quickly; asking the interface to repaint is the intended use.
pub trait Notify: MaybeSend + MaybeSync {
    /// An event is waiting.
    fn notify(&self);
}

impl<F: Fn() + MaybeSend + MaybeSync> Notify for F {
    fn notify(&self) {
        self();
    }
}

/// How far a command has got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Progress {
    /// Units done so far: items, bytes, steps, as the command defines.
    pub done: u64,
    /// The total, when it is known.
    pub total: Option<u64>,
}

/// One event of an invocation. See the [module documentation](self) for their order.
#[derive(Clone, Debug, PartialEq)]
pub enum Event<T> {
    /// The command began to run.
    Started,
    /// The command reported progress.
    Progress(Progress),
    /// The command delivered part of its result.
    PartialResult(Value),
    /// The command finished with this result. Terminal.
    Finished(T),
    /// The command failed, or was refused before it ran. Terminal.
    Failed(Error),
    /// The command was cancelled and its work dropped. Terminal.
    Cancelled,
}

impl<T> Event<T> {
    /// Whether this event ends the invocation.
    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        matches!(self, Self::Finished(_) | Self::Failed(_) | Self::Cancelled)
    }
}

/// The code of the error that [`Invocation::outcome`] returns for a cancelled invocation.
pub const CANCELLED: firecraft_model::ErrorCode = error_code!("command.cancelled");

/// How a running command reports, without knowing the type of its result.
pub(crate) trait Emitter: MaybeSend + MaybeSync {
    fn progress(&self, progress: Progress);
    fn partial(&self, value: Value);
    fn is_cancelled(&self) -> bool;
}

struct State<T> {
    queue: VecDeque<Event<T>>,
    /// A terminal event has been queued; nothing more is accepted.
    closed: bool,
    /// Wakes whoever awaits the next event.
    consumer: Option<Waker>,
    /// Wakes the task, so that it notices a cancellation while it waits.
    task: Option<Waker>,
}

/// The queue between a running command and its [`Invocation`] handle.
pub(crate) struct Channel<T> {
    state: Mutex<State<T>>,
    cancelled: AtomicBool,
    notify: Option<Arc<dyn Notify>>,
}

impl<T> Channel<T> {
    pub(crate) fn new(notify: Option<Arc<dyn Notify>>) -> Self {
        Self {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                closed: false,
                consumer: None,
                task: None,
            }),
            cancelled: AtomicBool::new(false),
            notify,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        // Nothing panics while the lock is held, and a queue is never left half-changed, so a
        // poisoned lock is used as it is.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `event` unless the invocation has already ended. Wakes the consumer and calls the
    /// engine's [`Notify`], after releasing the lock.
    pub(crate) fn push(&self, event: Event<T>) -> bool {
        let consumer = {
            let mut state = self.lock();
            if state.closed {
                return false;
            }
            state.closed = event.is_terminal();
            state.queue.push_back(event);
            if state.closed {
                state.task = None;
            }
            state.consumer.take()
        };
        if let Some(waker) = consumer {
            waker.wake();
        }
        if let Some(notify) = &self.notify {
            notify.notify();
        }
        true
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let task = self.lock().task.take();
        if let Some(task) = task {
            task.wake();
        }
    }

    fn set_task_waker(&self, waker: &Waker) {
        let mut state = self.lock();
        if !state.closed
            && !state
                .task
                .as_ref()
                .is_some_and(|known| known.will_wake(waker))
        {
            state.task = Some(waker.clone());
        }
    }
}

impl<T: MaybeSend> Emitter for Channel<T> {
    fn progress(&self, progress: Progress) {
        if !self.is_cancelled() {
            self.push(Event::Progress(progress));
        }
    }

    fn partial(&self, value: Value) {
        if !self.is_cancelled() {
            self.push(Event::PartialResult(value));
        }
    }

    fn is_cancelled(&self) -> bool {
        Self::is_cancelled(self)
    }
}

/// The handle to one invocation: poll it without blocking, await it, or cancel it.
///
/// Dropping the handle does not cancel the invocation; call [`Invocation::cancel`] for that.
pub struct Invocation<T> {
    channel: Arc<Channel<T>>,
}

impl<T> Invocation<T> {
    pub(crate) const fn new(channel: Arc<Channel<T>>) -> Self {
        Self { channel }
    }

    /// The next event, if one is waiting. Never blocks: the interface calls it once per frame.
    #[must_use]
    pub fn try_next(&self) -> Option<Event<T>> {
        self.channel.lock().queue.pop_front()
    }

    /// Waits for the next event. Resolves to `None` once the terminal event has been taken.
    #[must_use]
    pub fn next(&self) -> Next<'_, T> {
        Next {
            channel: &self.channel,
        }
    }

    /// Asks the invocation to stop. Its work is dropped at its next `await`, and it ends with
    /// [`Event::Cancelled`], unless it has already ended. Calling it again does nothing.
    pub fn cancel(&self) {
        self.channel.cancel();
    }

    /// A handle that can cancel this invocation from elsewhere, such as a Ctrl+C handler or a
    /// Cancel button, while this handle is being awaited.
    #[must_use]
    pub fn canceller(&self) -> Canceller
    where
        T: MaybeSend + 'static,
    {
        let channel: Arc<dyn Cancel> = self.channel.clone();
        Canceller { channel }
    }

    /// Whether the terminal event has been queued (it may not have been taken yet).
    #[must_use]
    pub fn is_ended(&self) -> bool {
        self.channel.lock().closed
    }

    /// Waits for the end and returns the result, skipping progress and partial results.
    ///
    /// # Errors
    ///
    /// The command's error; for a cancelled invocation, an error of category `Cancelled` with
    /// code [`CANCELLED`].
    pub async fn outcome(self) -> Result<T, Error> {
        while let Some(event) = self.next().await {
            match event {
                Event::Finished(output) => return Ok(output),
                Event::Failed(error) => return Err(error),
                Event::Cancelled => return Err(Error::new(Category::Cancelled, CANCELLED)),
                Event::Started | Event::Progress(_) | Event::PartialResult(_) => {}
            }
        }
        // The terminal event was taken earlier through `try_next` or `next`.
        Err(Error::new(
            Category::Internal,
            error_code!("command.outcome_already_taken"),
        ))
    }
}

impl<T> std::fmt::Debug for Invocation<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invocation")
            .field("ended", &self.is_ended())
            .finish_non_exhaustive()
    }
}

/// Cancels one invocation, as [`Invocation::cancel`] does. Cheap to clone.
#[derive(Clone)]
pub struct Canceller {
    channel: Arc<dyn Cancel>,
}

impl Canceller {
    /// Asks the invocation to stop; see [`Invocation::cancel`].
    pub fn cancel(&self) {
        self.channel.cancel();
    }
}

impl std::fmt::Debug for Canceller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Canceller").finish_non_exhaustive()
    }
}

/// Cancellation without the type of the result.
trait Cancel: MaybeSend + MaybeSync {
    fn cancel(&self);
}

impl<T: MaybeSend> Cancel for Channel<T> {
    fn cancel(&self) {
        Self::cancel(self);
    }
}

/// The future of [`Invocation::next`].
#[derive(Debug)]
pub struct Next<'a, T> {
    channel: &'a Channel<T>,
}

impl<T> std::fmt::Debug for Channel<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Channel").finish_non_exhaustive()
    }
}

impl<T> Future for Next<'_, T> {
    type Output = Option<Event<T>>;

    fn poll(self: Pin<&mut Self>, context: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut state = self.channel.lock();
        if let Some(event) = state.queue.pop_front() {
            return Poll::Ready(Some(event));
        }
        if state.closed {
            return Poll::Ready(None);
        }
        state.consumer = Some(context.waker().clone());
        Poll::Pending
    }
}

/// What the engine logs about one invocation (ARC-081): the command ID, its effect, how long it
/// ran and how it ended, never its parameters or its result.
pub(crate) struct RunLog {
    pub(crate) logger: Logger,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) command: &'static str,
    pub(crate) effect: Effect,
    pub(crate) started: Option<MonotonicTime>,
}

impl RunLog {
    fn start(&mut self) {
        self.started = Some(self.clock.monotonic());
        self.logger.log(
            Record::new(Level::Info, "command started")
                .with_command(self.command)
                .with_fact("effect", self.effect.as_str()),
        );
    }

    fn end(&self, level: Level, message: &'static str) -> Record {
        let elapsed = self.started.map(|started| {
            self.clock
                .monotonic()
                .saturating_duration_since(started)
                .as_millis()
        });
        let record = Record::new(level, message)
            .with_command(self.command)
            .with_fact("effect", self.effect.as_str());
        match elapsed {
            Some(millis) => {
                record.with_fact("duration_ms", u64::try_from(millis).unwrap_or(u64::MAX))
            }
            None => record,
        }
    }

    fn finished(&self) {
        self.logger.log(self.end(Level::Info, "command finished"));
    }

    fn failed(&self, error: &Error) {
        // The category and code only: the facts of a command's error may describe its input.
        let record = self
            .end(Level::Warn, "command failed")
            .with_code(error.code())
            .with_fact("category", error.category().as_str());
        self.logger.log(record);
    }

    fn cancelled(&self) {
        self.logger.log(self.end(Level::Info, "command cancelled"));
    }
}

/// The task that runs one invocation on the `Spawner` port.
pub(crate) struct Run<T> {
    pub(crate) channel: Arc<Channel<T>>,
    pub(crate) work: Option<BoxFuture<'static, Result<T, Error>>>,
    pub(crate) log: RunLog,
}

impl<T> Future for Run<T> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut TaskContext<'_>) -> Poll<()> {
        let this = self.get_mut();
        let Some(work) = this.work.as_mut() else {
            return Poll::Ready(());
        };
        this.channel.set_task_waker(context.waker());
        if this.channel.is_cancelled() {
            this.work = None;
            this.log.cancelled();
            this.channel.push(Event::Cancelled);
            return Poll::Ready(());
        }
        if this.log.started.is_none() {
            this.log.start();
            this.channel.push(Event::Started);
        }
        match work.as_mut().poll(context) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                this.work = None;
                match result {
                    Ok(output) => {
                        this.log.finished();
                        this.channel.push(Event::Finished(output));
                    }
                    Err(error) => {
                        this.log.failed(&error);
                        this.channel.push(Event::Failed(error));
                    }
                }
                Poll::Ready(())
            }
        }
    }
}

impl<T> Drop for Run<T> {
    fn drop(&mut self) {
        if self.work.take().is_some() {
            let error = Error::new(Category::Internal, error_code!("command.abandoned"));
            self.log.failed(&error);
            self.channel.push(Event::Failed(error));
        }
    }
}
