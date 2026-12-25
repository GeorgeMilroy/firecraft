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
//! - If the task is dropped without finishing (the runtime shuts down), the invocation ends with
//!   `Failed`, category `Internal`, code `command.abandoned`, so a caller never waits forever; or
//!   with `Cancelled` if a cancel had been asked for, since its work was then dropped. If
//!   the command panics, it ends with `Failed`, category `Internal`, code `command.panicked`, and
//!   the crash note of SEC-043 is written by the hook the composition root installed.
//!
//! # Cancelling
//!
//! [`Invocation::cancel`] (or a [`Canceller`]) asks the invocation to stop. From that moment:
//!
//! - the progress values and partial results that wait unread are discarded, and no new ones
//!   are accepted; a command that waits for room for a partial result is released, and its
//!   [`Context::partial_result`](crate::Context::partial_result) fails with [`CANCELLED`];
//! - the only event still to come is the end. `Started` is the one exception: if it was queued
//!   before the cancel and not yet read, it stays, so that `Finished` still follows it.
//!
//! How the invocation then ends depends on what its work did, never on which thread saw the
//! cancel first:
//!
//! - work dropped at an `await` before it could finish ends as `Cancelled`; so does work that
//!   returns an error of category `Cancelled`, which is how a command stops when
//!   `partial_result` refuses its value after the cancel;
//! - work that completes at the same moment ends as `Finished`, with its result: it did what it
//!   was asked, and calling that "cancelled" would hide an effect that took place;
//! - work that fails on its own at the same moment, with an error of any other category, ends as
//!   `Failed` with that error, which says more than "cancelled" would.
//!
//! Some work is not dropped by a cancel once it has begun, because it would be left half done or
//! its outcome unknown. The command keeps itself running ([`Kept`]), and the invocation then ends
//! with what the work came to; [`Canceller::goes_on`] tells it. It is:
//!
//! - a change of remote data, from just before its activity entry is written until the entry holds
//!   its outcome (ARC-037);
//! - the erasure of all data, from the removal of the device's key to its end (SEC-092);
//! - the saving of a service account key under the web's passphrase, once its write begins.
//!
//! The loss of the store to another tab is stronger than a cancel (ARC-045): it cancels every
//! running invocation that changes remote data, and a change that has left is waited for no
//! longer. Its outcome is then unknown, and is said to be. One stopped before it left ends as
//! `Failed` and not as `Cancelled`, since nobody cancelled it: with the error of a change that
//! cannot be logged, whose state says that the store is held elsewhere. `Cancelled` stays the end
//! of one that the user had cancelled before the loss.
//!
//! A cancel that arrives after the end has been queued changes nothing.
//!
//! # One consumer, and a bounded queue
//!
//! An invocation has exactly one consumer of its events: [`Invocation::try_next`],
//! [`Invocation::next`] and [`Invocation::outcome`] take `&mut self`, so two parts of a program
//! cannot both wait for the next event and leave one waiting forever. Cancelling is open to
//! anyone, through the cheap, cloneable [`Canceller`].
//!
//! The queue between the command and its consumer never grows without bound, whoever is slow:
//!
//! - progress is a state, not a history: the queue holds at most one unread [`Progress`], the
//!   latest, which replaces an older unread one and moves behind everything queued before it;
//! - partial results are data and are never dropped while the invocation runs and its handle
//!   exists: the queue holds at most [`PARTIAL_RESULTS_CAPACITY`] unread ones, and
//!   [`Context::partial_result`](crate::Context) waits for room. It stops waiting when the
//!   invocation is cancelled (it then fails with [`CANCELLED`]) or when the handle has been
//!   dropped (the value is then discarded, since nobody can read it);
//! - `Started` and the terminal event are one each.
//!
//! A [`Context`](crate::Context) can be cloned, so several `partial_result` futures of one
//! invocation may wait for room at once, each polled by a different task or under a different
//! waker. Each keeps its own place in the list of waiters until it is served or dropped, and
//! every one of them is woken whenever room appears, the invocation is cancelled, its handle is
//! dropped or it ends; so none waits forever, and one that is dropped takes no wake-up from
//! another.
//!
//! The [`Notify`] of the engine is called when an empty queue gains an event and when the
//! terminal event is queued, never otherwise: a new progress value that replaces an unread one
//! does not call it again, and a consumer that has been told there is something to read drains
//! the queue before it is told again. Once the handle has been dropped it is not called at all.

use std::collections::VecDeque;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context as TaskContext, Poll, Waker};

use firecraft_model::{
    Category, Effect, Error, ErrorCode, Level, MonotonicTime, Record, StaticText, error_code, text,
};
use firecraft_ports::{BoxFuture, Clock, Logger, MaybeSend, MaybeSync};
use serde_json::Value;

use crate::local::StoreState;
use crate::recorded::RunRecord;
use crate::safety;

/// Something the engine calls when an invocation has events to read after having none, and when
/// its terminal event arrives, so that the interface can repaint then, and only then (ARC-043).
/// Any `Fn()` that may be shared is one.
///
/// # When it runs, and what it may do
///
/// - It runs on the thread that queued the event: a thread of the `Spawner` port for the events
///   of a running command, and the caller's own thread for a refusal (an unknown command,
///   parameters that do not fit, a spawner that refuses the task). A refusal calls it **inside**
///   [`Engine::invoke`](crate::Engine::invoke) or [`Engine::call`](crate::Engine::call), before
///   they return the handle.
/// - The engine holds none of its locks while calling it, so it may call any method of the
///   engine or of an invocation, `invoke` and `try_next` included.
/// - It must return quickly and must not block: asking the interface to repaint is the intended
///   use. In particular it must not take a lock that the caller of `invoke` might hold around
///   that call, since a refusal would then wait for itself.
pub trait Notify: MaybeSend + MaybeSync {
    /// Events are waiting.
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
    /// The command waits before it sends a request again (ARC-052).
    pub waiting: Option<Waiting>,
}

/// A wait before a request is sent again, as it was when the wait began (ARC-052).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Waiting {
    /// Why the last attempt failed: Google was busy, or the network failed.
    pub cause: Category,
    /// The attempt that follows, counted from 1, out of `attempts`.
    pub attempt: u32,
    /// The attempts that the setting allows in all.
    pub attempts: u32,
    /// The time left.
    pub left: std::time::Duration,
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

/// The code of the error that [`Invocation::outcome`] returns for a cancelled invocation, and that
/// [`Context::partial_result`](crate::Context::partial_result) returns once the invocation is
/// cancelled.
pub const CANCELLED: ErrorCode = error_code!("command.cancelled");

/// The code of the error that ends an invocation whose command panicked.
pub const PANICKED: ErrorCode = error_code!("command.panicked");

/// How many unread partial results an invocation holds before the command waits for room.
/// Enough for a consumer that reads once per frame to keep a command streaming pages busy,
/// and small enough that a stalled consumer holds a bounded number of pages.
pub const PARTIAL_RESULTS_CAPACITY: usize = 64;

/// How a running command reports, without knowing the type of its result.
pub(crate) trait Emitter: MaybeSend + MaybeSync {
    fn progress(&self, progress: Progress);
    /// Queues `value` if there is room; otherwise keeps `waker` under the waiter number in
    /// `waiter` (taking a new number when it has none) and stays pending. Once it is ready, the
    /// waiter's place is given up and `waiter` is `None` again.
    fn poll_partial(
        &self,
        value: &mut Option<Value>,
        waiter: &mut Option<u64>,
        waker: &Waker,
    ) -> Poll<Result<(), Error>>;
    /// Gives up the place of a waiter whose future was dropped before it was served.
    fn forget_waiter(&self, waiter: u64);
    fn is_cancelled(&self) -> bool;
    /// Keeps the work running through a cancel until [`Emitter::let_go`]; `false`, and nothing
    /// kept, when the cancel came first.
    fn keep(&self) -> bool;
    /// Lets a cancel drop the work again.
    fn let_go(&self);
    /// Whether the invocation was stopped because this instance lost the store (ARC-045).
    fn is_store_lost(&self) -> bool;
    /// Where the run says which entry of the query history it became.
    fn history(&self) -> &RunRecord;
}

/// The work of an invocation kept running through a cancel, while this value lives (ARC-037).
pub(crate) struct Kept(Arc<dyn Emitter>);

impl Kept {
    /// Keeps the work of `events`, or `None` when it was cancelled already.
    pub(crate) fn new(events: &Arc<dyn Emitter>) -> Option<Self> {
        events.keep().then(|| Self(Arc::clone(events)))
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.0.let_go();
    }
}

struct State<T> {
    queue: VecDeque<Event<T>>,
    /// How many `PartialResult` events the queue holds.
    partials: usize,
    /// A terminal event has been queued; nothing more is accepted.
    closed: bool,
    /// A cancel was asked for before the end: only the end is accepted now. Also kept in
    /// [`Channel::cancelled`] for reading without the lock; both change together, under it.
    cancelled: bool,
    /// The work goes on through a cancel for now ([`Kept`]).
    kept: bool,
    /// The instance lost the store while the invocation ran ([`Stop::store_lost`]).
    store_lost: bool,
    /// That loss is what cancelled the invocation; the user had not.
    stopped_by_loss: bool,
    /// The handle has been dropped: nobody will read what is queued.
    consumer_gone: bool,
    /// Wakes whoever awaits the next event.
    consumer: Option<Waker>,
    /// Wakes the task, so that it notices a cancellation while it waits.
    task: Option<Waker>,
    /// The `partial_result` futures that wait for room, by waiter number, each with the waker
    /// it was last polled with. An entry stays until its future is served or dropped.
    producers: Vec<(u64, Waker)>,
    /// The number the next waiter gets.
    next_waiter: u64,
}

impl<T> State<T> {
    /// Clones of the wakers of every waiting producer, to wake once the lock is released.
    fn producer_wakers(&self) -> impl Iterator<Item = Waker> + '_ {
        self.producers.iter().map(|(_, waker)| waker.clone())
    }

    fn forget_waiter(&mut self, waiter: u64) {
        self.producers.retain(|(number, _)| *number != waiter);
    }

    /// Drops the unread progress values and partial results; keeps `Started` and the end.
    fn discard_unread(&mut self) {
        self.queue
            .retain(|event| !matches!(event, Event::Progress(_) | Event::PartialResult(_)));
        self.partials = 0;
    }
}

/// What to do once the lock is released: wake these and maybe notify.
#[derive(Default)]
struct Wakeups {
    wakers: Vec<Waker>,
    notify: bool,
}

/// The queue between a running command and its [`Invocation`] handle.
pub(crate) struct Channel<T> {
    state: Mutex<State<T>>,
    cancelled: AtomicBool,
    notify: Option<Arc<dyn Notify>>,
    history: RunRecord,
}

impl<T> Channel<T> {
    pub(crate) fn new(notify: Option<Arc<dyn Notify>>) -> Self {
        Self {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                partials: 0,
                closed: false,
                cancelled: false,
                kept: false,
                store_lost: false,
                stopped_by_loss: false,
                consumer_gone: false,
                consumer: None,
                task: None,
                producers: Vec::new(),
                next_waiter: 0,
            }),
            cancelled: AtomicBool::new(false),
            notify,
            history: RunRecord::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        // Nothing panics while the lock is held, and a queue is never left half-changed, so a
        // poisoned lock is used as it is.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wakes and notifies, after the lock has been released.
    fn deliver(&self, wakeups: Wakeups) {
        for waker in wakeups.wakers {
            waker.wake();
        }
        if wakeups.notify
            && let Some(notify) = &self.notify
        {
            notify.notify();
        }
    }

    /// Queues `event` under the lock, unless the invocation has ended or, for any event but the
    /// end, has been cancelled, keeping the rules of the module documentation. Returns whether it
    /// was queued, and whom to wake.
    fn enqueue(state: &mut State<T>, event: Event<T>) -> (bool, Wakeups) {
        let mut wakeups = Wakeups::default();
        let terminal = event.is_terminal();
        if state.closed || (state.cancelled && !terminal) {
            return (false, wakeups);
        }
        // Whether the consumer has nothing to read yet, before an unread progress value is
        // replaced: a newer value that replaces it is no news for the `Notify`.
        let was_empty = state.queue.is_empty();
        if matches!(event, Event::Progress(_)) {
            state
                .queue
                .retain(|queued| !matches!(queued, Event::Progress(_)));
        }
        // Once nobody will read the queue, only the end is kept, so that `is_ended` stays true.
        if !state.consumer_gone || terminal {
            if matches!(event, Event::PartialResult(_)) {
                state.partials = state.partials.saturating_add(1);
            }
            state.queue.push_back(event);
        }
        if terminal {
            state.closed = true;
            state.task = None;
            wakeups.wakers.extend(state.producer_wakers());
        }
        wakeups.wakers.extend(state.consumer.take());
        wakeups.notify = (was_empty || terminal) && !state.consumer_gone;
        (true, wakeups)
    }

    /// Queues `event` unless the invocation has already ended (or, for any event but the end,
    /// has been cancelled). Wakes the consumer and calls the engine's [`Notify`] as the module
    /// documentation says, after releasing the lock.
    pub(crate) fn push(&self, event: Event<T>) -> bool {
        if event.is_terminal() {
            // Whoever reads the end finds the last word on the entry, or that it is being written.
            self.history.ends();
        }
        let (queued, wakeups) = Self::enqueue(&mut self.lock(), event);
        self.deliver(wakeups);
        queued
    }

    /// Takes the next event under the lock; when a partial result has just left the queue, also
    /// returns the wakers of the commands that wait for room.
    fn take(state: &mut State<T>) -> (Option<Event<T>>, Vec<Waker>) {
        let event = state.queue.pop_front();
        let producers = if matches!(event, Some(Event::PartialResult(_))) {
            state.partials = state.partials.saturating_sub(1);
            state.producer_wakers().collect()
        } else {
            Vec::new()
        };
        (event, producers)
    }

    /// Takes the next event, waking the commands that wait for room if a partial result left.
    fn pop(&self) -> Option<Event<T>> {
        let (event, producers) = Self::take(&mut self.lock());
        for producer in producers {
            producer.wake();
        }
        event
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Whether the work is to be dropped now: a cancel was asked for and the work is not kept.
    fn drops_work(&self) -> bool {
        let state = self.lock();
        state.cancelled && !state.kept
    }

    /// Asks the invocation to stop, as the module documentation describes: unless it has ended,
    /// what waits unread is discarded, nothing but the end is accepted any more, and the task
    /// and every waiting producer are woken so that they notice.
    fn cancel(&self) {
        let wakers: Vec<Waker> = {
            let mut state = self.lock();
            if state.closed || state.cancelled {
                return;
            }
            state.cancelled = true;
            self.cancelled.store(true, Ordering::SeqCst);
            state.discard_unread();
            state
                .task
                .take()
                .into_iter()
                .chain(state.producer_wakers())
                .collect()
        };
        for waker in wakers {
            waker.wake();
        }
    }

    /// This instance lost the store (ARC-045): the invocation is cancelled, and work kept
    /// through a cancel is polled so that it notices ([`Emitter::is_store_lost`]).
    fn store_lost(&self) {
        let task = {
            let mut state = self.lock();
            if state.closed {
                return;
            }
            state.store_lost = true;
            state.stopped_by_loss |= !state.cancelled;
            state.task.clone()
        };
        self.cancel();
        // The cancel wakes nobody when the user had cancelled before.
        if let Some(task) = task {
            task.wake();
        }
    }

    /// The end of an invocation whose work was dropped, or stopped because of a cancel: what
    /// cancelled it.
    fn end_of_stopped(&self) -> Event<T> {
        if self.lock().stopped_by_loss {
            Event::Failed(safety::log_unavailable(
                &StoreState::HeldElsewhere.unavailable(),
            ))
        } else {
            Event::Cancelled
        }
    }

    /// The handle is gone: drop what it would have read, and let waiting commands go on.
    fn consumer_dropped(&self) {
        let producers: Vec<Waker> = {
            let mut state = self.lock();
            state.consumer_gone = true;
            state.consumer = None;
            let terminal = state.queue.pop_back().filter(Event::is_terminal);
            state.queue.clear();
            state.queue.extend(terminal);
            state.partials = 0;
            state.producer_wakers().collect()
        };
        for producer in producers {
            producer.wake();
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

    /// How many events are queued, for tests of the bound.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.lock().queue.len()
    }

    /// How many `partial_result` futures wait for room, for the tests of the waiter list.
    #[cfg(test)]
    pub(crate) fn waiting_producers(&self) -> usize {
        self.lock().producers.len()
    }

    /// Whether a task waker is kept, for the test that it is released at the end.
    #[cfg(test)]
    pub(crate) fn holds_task_waker(&self) -> bool {
        self.lock().task.is_some()
    }
}

impl<T: MaybeSend> Emitter for Channel<T> {
    fn progress(&self, progress: Progress) {
        // Refused under the lock once cancelled, so that none slips in after the discard.
        self.push(Event::Progress(progress));
    }

    fn poll_partial(
        &self,
        value: &mut Option<Value>,
        waiter: &mut Option<u64>,
        waker: &Waker,
    ) -> Poll<Result<(), Error>> {
        let wakeups = {
            let mut state = self.lock();
            let served = |state: &mut State<T>, waiter: &mut Option<u64>| {
                if let Some(number) = waiter.take() {
                    state.forget_waiter(number);
                }
            };
            if state.cancelled {
                served(&mut state, waiter);
                *value = None;
                return Poll::Ready(Err(Error::new(Category::Cancelled, CANCELLED)));
            }
            if state.closed || state.consumer_gone {
                // Nobody can read it any more: it is discarded rather than kept.
                served(&mut state, waiter);
                *value = None;
                return Poll::Ready(Ok(()));
            }
            if state.partials >= PARTIAL_RESULTS_CAPACITY {
                match *waiter {
                    Some(number) => {
                        if let Some((_, known)) =
                            state.producers.iter_mut().find(|(n, _)| *n == number)
                        {
                            if !known.will_wake(waker) {
                                known.clone_from(waker);
                            }
                        } else {
                            state.producers.push((number, waker.clone()));
                        }
                    }
                    None => {
                        let number = state.next_waiter;
                        state.next_waiter = state.next_waiter.wrapping_add(1);
                        state.producers.push((number, waker.clone()));
                        *waiter = Some(number);
                    }
                }
                return Poll::Pending;
            }
            served(&mut state, waiter);
            let Some(item) = value.take() else {
                return Poll::Ready(Ok(()));
            };
            Self::enqueue(&mut state, Event::PartialResult(item)).1
        };
        self.deliver(wakeups);
        Poll::Ready(Ok(()))
    }

    fn forget_waiter(&self, waiter: u64) {
        self.lock().forget_waiter(waiter);
    }

    fn is_cancelled(&self) -> bool {
        Self::is_cancelled(self)
    }

    fn keep(&self) -> bool {
        let mut state = self.lock();
        state.kept = !state.cancelled;
        state.kept
    }

    fn let_go(&self) {
        self.lock().kept = false;
    }

    fn is_store_lost(&self) -> bool {
        self.lock().store_lost
    }

    fn history(&self) -> &RunRecord {
        &self.history
    }
}

/// The future of [`Context::partial_result`](crate::Context::partial_result).
#[must_use = "a partial result is queued only when the future is awaited"]
pub struct PartialResult {
    pub(crate) events: Arc<dyn Emitter>,
    pub(crate) value: Result<Option<Value>, Option<Error>>,
    /// This future's place among the waiters for room, while it has one.
    pub(crate) waiter: Option<u64>,
}

impl Future for PartialResult {
    type Output = Result<(), Error>;

    fn poll(self: Pin<&mut Self>, context: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        match &mut this.value {
            Ok(value) => this
                .events
                .poll_partial(value, &mut this.waiter, context.waker()),
            Err(error) => Poll::Ready(Err(error.take().unwrap_or_else(|| {
                Error::new(
                    Category::Internal,
                    error_code!("command.partial.polled_after_end"),
                )
            }))),
        }
    }
}

impl Drop for PartialResult {
    /// A future dropped while it waits (by a `select!`, or with its task) gives up its place,
    /// so that the list of waiters does not grow and no wake-up is spent on it.
    fn drop(&mut self) {
        if let Some(waiter) = self.waiter.take() {
            self.events.forget_waiter(waiter);
        }
    }
}

impl std::fmt::Debug for PartialResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PartialResult").finish_non_exhaustive()
    }
}

/// The handle to one invocation: poll it without blocking, await it, or cancel it. It is the
/// invocation's one consumer (see the [module documentation](self)): two waits for its events
/// cannot be in progress at once, which the compiler checks:
///
/// ```compile_fail,E0499
/// # fn wait(mut invocation: firecraft_engine::Invocation<u32>) {
/// let first = invocation.next();
/// let second = invocation.next();
/// drop((first, second));
/// # }
/// ```
///
/// and the handle cannot be shared between two threads that both wait:
///
/// ```compile_fail,E0596
/// # fn wait(invocation: std::sync::Arc<firecraft_engine::Invocation<u32>>) {
/// let _ = invocation.next();
/// # }
/// ```
///
/// Dropping the handle does not cancel the invocation; call [`Invocation::cancel`] for that. It
/// discards what was queued and not read, and partial results the command reports afterwards.
pub struct Invocation<T> {
    channel: Arc<Channel<T>>,
}

impl<T> Invocation<T> {
    pub(crate) const fn new(channel: Arc<Channel<T>>) -> Self {
        Self { channel }
    }

    /// The next event, if one is waiting. Never blocks: the interface calls it once per frame.
    #[must_use]
    pub fn try_next(&mut self) -> Option<Event<T>> {
        self.channel.pop()
    }

    /// Waits for the next event. Resolves to `None` once the terminal event has been taken.
    #[must_use]
    #[expect(
        clippy::should_implement_trait,
        reason = "an asynchronous `next`, which `Iterator` cannot express"
    )]
    pub fn next(&mut self) -> Next<'_, T> {
        Next {
            channel: &self.channel,
        }
    }

    /// Asks the invocation to stop. What waits unread is discarded at once (an unread `Started`
    /// apart), its work is dropped at its next `await`, and it ends with [`Event::Cancelled`],
    /// unless it has already ended or has begun what a cancel does not drop. See the [module documentation](self) for a command that
    /// finishes or fails on its own at the same moment. Calling it again does nothing.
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

    /// Which entry of the query history the run becomes, for a command that records its run
    /// there when it is told to (`recordHistory`, FS-055); for a run on several targets, which is
    /// an entry for each, it says nothing. What is returned outlives this handle, and the
    /// engine's [`Notify`] is called when the entry was written or could not be.
    #[must_use]
    pub fn history(&self) -> RunRecord {
        self.channel.history.clone()
    }

    /// Waits for the end and returns the result, skipping progress and partial results.
    ///
    /// # Errors
    ///
    /// The command's error; for a cancelled invocation, an error of category `Cancelled` with
    /// code [`CANCELLED`].
    pub async fn outcome(&mut self) -> Result<T, Error> {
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

    /// The queue, for the engine's tests.
    #[cfg(test)]
    pub(crate) fn channel(&self) -> &Channel<T> {
        &self.channel
    }

    /// The queue itself, for the tests that look at it after the handle is dropped.
    #[cfg(test)]
    pub(crate) fn shared_channel(&self) -> Arc<Channel<T>> {
        Arc::clone(&self.channel)
    }
}

impl<T> Drop for Invocation<T> {
    fn drop(&mut self) {
        self.channel.consumer_dropped();
    }
}

impl<T> std::fmt::Debug for Invocation<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invocation")
            .field("ended", &self.is_ended())
            .finish_non_exhaustive()
    }
}

/// Cancels one invocation, as [`Invocation::cancel`] does. Cheap to clone, and usable from any
/// thread on desktop.
#[derive(Clone)]
pub struct Canceller {
    channel: Arc<dyn Cancel>,
}

impl Canceller {
    /// Asks the invocation to stop; see [`Invocation::cancel`].
    pub fn cancel(&self) {
        self.channel.cancel();
    }

    /// Whether the invocation has begun work that a cancel does not drop, and is still at it: it
    /// ends with what that work comes to, as the [module documentation](self) says.
    #[must_use]
    pub fn goes_on(&self) -> bool {
        self.channel.goes_on()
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
    fn goes_on(&self) -> bool;
}

/// A running invocation that changes remote data, stopped when this instance loses the store.
pub(crate) trait Stop: MaybeSend + MaybeSync {
    /// Stops the invocation because of the loss (ARC-045).
    fn store_lost(&self);
}

impl<T: MaybeSend> Stop for Channel<T> {
    fn store_lost(&self) {
        Self::store_lost(self);
    }
}

impl<T: MaybeSend> Cancel for Channel<T> {
    fn cancel(&self) {
        Self::cancel(self);
    }

    fn goes_on(&self) -> bool {
        let state = self.lock();
        state.kept && !state.closed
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
        let (polled, producers) = {
            let mut state = self.channel.lock();
            match Channel::take(&mut state) {
                (Some(event), producers) => (Poll::Ready(Some(event)), producers),
                (None, _) if state.closed => (Poll::Ready(None), Vec::new()),
                (None, _) => {
                    state.consumer = Some(context.waker().clone());
                    (Poll::Pending, Vec::new())
                }
            }
        };
        for producer in producers {
            producer.wake();
        }
        polled
    }
}

/// What the engine logs about one invocation (ARC-081): the command ID, its effect, how long it
/// ran and how it ended, never its parameters or its result.
pub(crate) struct RunLog {
    pub(crate) logger: Logger,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) command: StaticText,
    pub(crate) effect: Effect,
    pub(crate) started: Option<MonotonicTime>,
}

impl RunLog {
    fn start(&mut self) {
        self.started = Some(self.clock.monotonic());
        self.logger.log(
            Record::new(Level::Info, text!("command started"))
                .with_command(self.command)
                .with_fact(text!("effect"), self.effect.text()),
        );
    }

    fn end(&self, level: Level, message: StaticText) -> Record {
        let elapsed = self.started.map(|started| {
            self.clock
                .monotonic()
                .saturating_duration_since(started)
                .as_millis()
        });
        let record = Record::new(level, message)
            .with_command(self.command)
            .with_fact(text!("effect"), self.effect.text());
        match elapsed {
            Some(millis) => record.with_fact(
                text!("duration_ms"),
                u64::try_from(millis).unwrap_or(u64::MAX),
            ),
            None => record,
        }
    }

    fn finished(&self) {
        self.logger
            .log(self.end(Level::Info, text!("command finished")));
    }

    fn failed(&self, error: &Error) {
        // The category and code only: the facts of a command's error may describe its input.
        let record = self
            .end(Level::Warn, text!("command failed"))
            .with_code(error.code())
            .with_fact(text!("category"), error.category().text());
        self.logger.log(record);
    }

    fn cancelled(&self) {
        self.logger
            .log(self.end(Level::Info, text!("command cancelled")));
    }
}

/// The task that runs one invocation on the `Spawner` port.
pub(crate) struct Run<T> {
    pub(crate) channel: Arc<Channel<T>>,
    pub(crate) work: Option<BoxFuture<'static, Result<T, Error>>>,
    pub(crate) log: RunLog,
}

impl<T> Run<T> {
    /// Ends the invocation whose work a cancel stopped, or the loss of the store.
    fn stopped(&self) {
        let end = self.channel.end_of_stopped();
        match &end {
            Event::Failed(error) => self.log.failed(error),
            _ => self.log.cancelled(),
        }
        self.channel.push(end);
    }
}

impl<T> Future for Run<T> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut TaskContext<'_>) -> Poll<()> {
        let this = self.get_mut();
        let Some(work) = this.work.as_mut() else {
            return Poll::Ready(());
        };
        this.channel.set_task_waker(context.waker());
        // `Started` is refused once a cancel has been asked for, even one that lands between
        // the check and the push; the work then never runs, as if the check had seen it.
        let cancelled = this.channel.drops_work()
            || (this.log.started.is_none() && !this.channel.push(Event::Started));
        if cancelled {
            this.work = None;
            this.stopped();
            return Poll::Ready(());
        }
        if this.log.started.is_none() {
            this.log.start();
        }
        // A panic inside the command ends the invocation instead of the task: the crash hook has
        // already written its note, and the caller learns the outcome like any other failure.
        let polled = std::panic::catch_unwind(AssertUnwindSafe(|| work.as_mut().poll(context)));
        match polled {
            Ok(Poll::Pending) => Poll::Pending,
            Err(_panic) => {
                this.work = None;
                let error = Error::new(Category::Internal, PANICKED);
                this.log.failed(&error);
                this.channel.push(Event::Failed(error));
                Poll::Ready(())
            }
            Ok(Poll::Ready(result)) => {
                this.work = None;
                match result {
                    Ok(output) => {
                        this.log.finished();
                        this.channel.push(Event::Finished(output));
                    }
                    // The command stopped because of the cancel (its `partial_result` was
                    // refused, say): the end is the cancel, whichever thread saw it first.
                    Err(error)
                        if error.category() == Category::Cancelled
                            && this.channel.is_cancelled() =>
                    {
                        this.stopped();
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
            // Work dropped after a cancel ends as the cancel, as the module documentation says,
            // even when the runtime rather than the task dropped it.
            if self.channel.is_cancelled() {
                self.stopped();
                return;
            }
            let error = Error::new(Category::Internal, error_code!("command.abandoned"));
            self.log.failed(&error);
            self.channel.push(Event::Failed(error));
        }
    }
}
