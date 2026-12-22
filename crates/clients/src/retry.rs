//! The request discipline of ARC-052 and ARC-053, below every client: one logical request run
//! as attempts, with full-jitter backoff, limits on attempts and on time, the waits an answer
//! asks for, progress while it waits and prompt cancellation; and, for a request that changes
//! remote data, the time limit of each attempt, the cut-off of the retry after a token renewal
//! and the deadline of its start.
//!
//! # A read and a change
//!
//! A client builds its plain [`HttpRequest`] as it does for one send, and gives it to a
//! [`Retrier`] that holds the ports, the setting and the invocation's cancellation and
//! progress:
//!
//! - [`Retrier::read`] for a read. Reads are idempotent (ARC-053): a `Quota` or `Network`
//!   failure is retried. A read gets no time limit and no deadline; only cancellation ends it
//!   early (ARC-037).
//! - [`Retrier::read_streamed`] for a read whose answer is handed on as it arrives, chunk by
//!   chunk, to a [`ChunkSink`] (KC-033, FS-052, SEC-061): under the same rules, but a read is
//!   retried only while nothing of its body was handed on or the sink says that nothing of it
//!   went further ([`ChunkSink::restart`]); any other failure ends the call with what arrived,
//!   and the sink may stop the reading, which drops the connection.
//! - [`Retrier::change`] for a request that changes remote data, with a [`Change`]: whether it is
//!   idempotent ([`Idempotence`], which has no default: a commit's comes from
//!   [`commit_idempotence`]) and the instant by which its first attempt must start (30 seconds
//!   after the time its activity entry records; the caller computes it, SEC-055, JOB-120).
//!
//! Either returns an [`Answered`] success, whose body was read to its end within the caller's
//! limit, or a [`Failure`].
//!
//! # The rules
//!
//! - Only a failure of the category `Quota` or `Network` is retried, and only when the request is
//!   idempotent: a request that is not is never retried automatically, whatever the category
//!   (ARC-053). `Auth` failures are the token client's, which renews and retries once (CON-052);
//!   that retry is not counted here.
//! - At most [`RetryAttempts`] attempts in all. Before the n-th retry the runner waits a delay
//!   drawn uniformly between 0 and min(32 s, 0.5 s × 2^(n−1)) ([`backoff`]); a `Retry-After`
//!   header or a `google.rpc.RetryInfo` detail of the answer replaces it when longer
//!   ([`asked`]). No attempt starts later than [`RETRY_WINDOW`] after the first attempt started,
//!   and a wait that would end beyond that ends the retries at once.
//! - While it waits, the runner reports a [`RetryWait`] naming the cause and the time left at
//!   least every [`WAIT_SLICE`]. The final failure carries the facts `attempts` and `waited_ms`
//!   ([`Failure::error`]).
//!
//! # Cancellation
//!
//! The runner asks the [`Cancellation`] before each attempt and at least every [`WAIT_SLICE`]
//! while anything runs, so that no request goes out later than that slice after the user
//! cancelled (ARC-037). No retry follows a cancellation. What it ends depends on where the
//! request is:
//!
//! - waiting before a retry, or waiting to leave (in the connection's gate, for a token): the
//!   request is withdrawn ([`Departures::withdraw`]) and dropped, nothing is sent, and the
//!   failure is [`RETRY_CANCELLED`];
//! - a read that is out: it is dropped at once, and fails with [`RETRY_CANCELLED`];
//! - a change that is out: it is **not** dropped, since dropping it would not unsend it. The
//!   runner waits for that attempt's answer within its [`ATTEMPT_LIMIT`], sends nothing further,
//!   and reports what the attempt gave: its answer when it succeeded, otherwise its failure,
//!   whose outcome is unknown whenever it left without a whole answer. A change whose send was
//!   answered and that waits for a renewal (CON-052) has nothing out: it is withdrawn as above.
//!
//! Dropping the runner's future ends everything at once, a change that is out included. A
//! caller that cancels a change that way, as the engine cancels a command, runs it with
//! [`Retrier::change_watched`] and asks its [`ChangeWatch`] afterwards: a change whose watch
//! says it left, and that returned nothing, has an unknown outcome, which the caller settles by
//! reading (JOB-260).
//!
//! # When an attempt starts
//!
//! An attempt starts when its request leaves: when an adapter's `admit` admits it, before a
//! name is looked up or a connection opened ([`Departures`]). Before that it may wait in the
//! connection's gate (ARC-044) and for a token (CON-050, CON-052), neither of which knows of
//! these limits: the runner races the attempt against the instant by which it must start, and
//! looks at the clock before each poll of a request that has not left, so that a request first
//! polled late is not sent either. When that instant has passed, it withdraws the request and
//! drops it: the request leaves the gate's queue, stops waiting for the token, and is refused by
//! any adapter that would admit it later, so nothing is sent. A withdrawal fails only when a send
//! was admitted first; the attempt is then one that left.
//!
//! # A change
//!
//! - Each attempt of a change is given [`ATTEMPT_LIMIT`] from the moment it leaves, connecting
//!   included, to the last byte of its answer, the hops of a redirect included; then it is
//!   abandoned as a `Network` failure whose outcome is unknown. Only the send that follows one
//!   the token client marked answered (its retry after a renewal) is counted afresh from its own
//!   start; the time between the rejection and that send is the token client's. An answer that
//!   is ready at the very moment the limit passes is taken.
//! - The retry after a token renewal starts no later than [`RETRY_WINDOW`] after the first
//!   attempt started: the request carries a [`RetryCutoff`] that the token client honours, and
//!   when it would start later the request fails with the rejection's `Auth` error, which wrote
//!   nothing.
//! - The first attempt starts no later than the caller's deadline: an attempt still waiting then,
//!   for its place in the gate or for a token, fails with the category `Network` and the code
//!   [`START_DEADLINE`], with the fact `waited_ms`, and is not retried. Until one attempt has
//!   left, every attempt is held to the same deadline.
//! - An attempt that left and ended without a complete answer (abandoned, a transport error, a
//!   success whose body broke off), or that was answered with a status from 500 to 599, may have
//!   been applied: Google's statuses let a deadline or an internal error answer a change that
//!   was applied (KC-622). The failure then says the outcome is unknown
//!   ([`Failure::outcome_unknown`]), whatever error a later attempt ended with, a retry refused
//!   because its precondition no longer holds included, and the caller settles it by reading
//!   (JOB-260, ARC-053). Such an answer is still retried only as ARC-053 allows. A later attempt
//!   that cannot start in time ends the retries with the error of the attempt before it, never
//!   with [`START_DEADLINE`], which says that nothing was written.

mod asked;
mod backoff;
pub mod writes;

#[cfg(test)]
mod properties;
#[cfg(test)]
pub(crate) mod support;
#[cfg(test)]
mod tests;

use std::fmt;
use std::future::{Future, poll_fn};
use std::ops::ControlFlow;
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use firecraft_model::{Category, Error, ErrorCode, MonotonicTime, error_code, text};
use firecraft_ports::{
    BoxFuture, Clock, Departures, Header, HttpClient, HttpRequest, MaybeSend, MaybeSync, Random,
    RetryCutoff,
};

pub use backoff::{FIRST_BOUND, MAX_BOUND, delay_bound, draw_delay};
pub use writes::{DocumentId, WriteOperation, WritePrecondition, WriteShape, commit_idempotence};

use crate::emulators::Cancellation;
use crate::exchange::{ClientError, status_unexpected};
use crate::firestore::Counts;
use crate::json;
use crate::refusal::{ERROR_ANSWER_LIMITS, Refusal, error_object};
use crate::request::Request;

/// How long after the first attempt started the last may start, the retry after a token renewal
/// included (ARC-052).
pub const RETRY_WINDOW: Duration = Duration::from_secs(60);

/// How long each send of a request that changes remote data is given, from the moment it leaves
/// to the last byte of its answer (ARC-052).
pub const ATTEMPT_LIMIT: Duration = Duration::from_secs(60);

/// The longest the runner waits between two looks at the cancellation and two progress reports:
/// well within the second of ARC-037.
pub const WAIT_SLICE: Duration = Duration::from_millis(500);

/// A request that changes remote data was still waiting to start at its deadline (ARC-052).
pub const START_DEADLINE: ErrorCode = error_code!("network.start_deadline");

/// An attempt of a request that changes remote data ran past [`ATTEMPT_LIMIT`] and was abandoned;
/// its outcome is unknown.
pub const ATTEMPT_ABANDONED: ErrorCode = error_code!("network.attempt_abandoned");

/// The user cancelled the request before it was answered: while it waited to start or to be
/// retried, or while a read was out.
pub const RETRY_CANCELLED: ErrorCode = error_code!("clients.retry_cancelled");

/// The setting `network.retry_attempts`: how many attempts a request gets in all, from 1 (no
/// retry) to 10, 5 by default (ARC-052).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RetryAttempts(u8);

impl RetryAttempts {
    /// The fewest: one attempt, no retry.
    pub const MIN: u8 = 1;
    /// The most.
    pub const MAX: u8 = 10;
    /// The default.
    pub const DEFAULT: Self = Self(5);

    /// `attempts`, when it is from [`RetryAttempts::MIN`] to [`RetryAttempts::MAX`].
    #[must_use]
    pub const fn new(attempts: u8) -> Option<Self> {
        if attempts >= Self::MIN && attempts <= Self::MAX {
            Some(Self(attempts))
        } else {
            None
        }
    }

    /// The number of attempts.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

impl Default for RetryAttempts {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Whether sending a request again can change nothing that sending it once did not (ARC-053).
/// The caller states it; there is no default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Idempotence {
    /// It may be retried.
    Idempotent,
    /// It is never retried automatically.
    NotIdempotent,
}

/// What a request that changes remote data brings besides itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    /// Whether it may be retried: for a Firestore commit, [`commit_idempotence`].
    pub idempotence: Idempotence,
    /// The instant by which its first attempt must start: 30 seconds after the time its activity
    /// entry records (ARC-052, JOB-120).
    pub start_by: MonotonicTime,
}

/// A wait before a retry, as the runner reports it (ARC-036, ARC-052).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetryWait {
    /// The failure that is being retried: its category and code name the cause.
    pub cause: Error,
    /// Which retry is waited for, from 1.
    pub retry: u32,
    /// The time left before it starts.
    pub left: Duration,
}

/// Where the runner reports its waits: the invocation's progress (ARC-036). Any `Fn(&RetryWait)`
/// that may be shared is one.
pub trait RetryProgress: MaybeSend + MaybeSync {
    /// The runner waits before a retry.
    fn waiting(&self, wait: &RetryWait);
}

impl<F> RetryProgress for F
where
    F: Fn(&RetryWait) + MaybeSend + MaybeSync,
{
    fn waiting(&self, wait: &RetryWait) {
        self(wait);
    }
}

/// Whether any attempt of a change left, for a caller that may drop the runner's future before
/// it ends (ARC-037, JOB-260). Clones share it.
///
/// A change run with [`Retrier::change_watched`] registers each attempt's request here. When the
/// future was dropped and gave nothing, [`ChangeWatch::left`] says what the caller may report: no
/// attempt left, so nothing was written; or one did, and the outcome is unknown and is settled by
/// reading, as for [`Failure::outcome_unknown`].
#[derive(Clone, Default)]
pub struct ChangeWatch(Arc<Mutex<Vec<Departures>>>);

impl ChangeWatch {
    /// A watch no attempt is registered with yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether any attempt of the change left: an adapter admitted it.
    #[must_use]
    pub fn left(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|departures| departures.sent() > 0)
    }

    fn register(&self, departures: &Departures) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(departures.clone());
    }
}

/// Shows whether an attempt left, which says nothing about the request.
impl fmt::Debug for ChangeWatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChangeWatch")
            .field("left", &self.left())
            .finish()
    }
}

/// What a run of a request needs: the ports, the setting, and the invocation's cancellation and
/// progress.
pub struct Retrier<'a> {
    /// Where the request is sent: for a connection, the engine's client, which waits in the
    /// connection's gate and adds the token.
    pub http: &'a dyn HttpClient,
    /// Measures every wait and limit.
    pub clock: &'a dyn Clock,
    /// Draws the delays.
    pub random: &'a dyn Random,
    /// The setting `network.retry_attempts`.
    pub attempts: RetryAttempts,
    /// Whether the user cancelled.
    pub cancellation: &'a dyn Cancellation,
    /// Where waits are reported.
    pub progress: &'a dyn RetryProgress,
}

impl fmt::Debug for Retrier<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Retrier")
            .field("attempts", &self.attempts)
            .finish_non_exhaustive()
    }
}

/// A successful answer, read to its end.
pub struct Answered {
    /// The status, from 200 to 299.
    pub status: u16,
    /// The headers.
    pub headers: Vec<Header>,
    /// The body: remote data.
    pub body: Vec<u8>,
    /// How many attempts it took.
    pub attempts: u32,
}

/// Shows the status, the header names, the body's size and the attempts: the body is remote
/// data (SEC-091).
impl fmt::Debug for Answered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Answered")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("body_len", &self.body.len())
            .field("attempts", &self.attempts)
            .finish()
    }
}

/// Where [`Retrier::read_streamed`] hands the body of a successful answer, chunk by chunk as it
/// arrives. Any `FnMut(&[u8]) -> ControlFlow<()>` is one.
pub trait ChunkSink {
    /// The next chunk of the body, never empty. [`ControlFlow::Break`] stops the reading: the
    /// rest of the body is not read and the connection is dropped.
    fn chunk(&mut self, chunk: &[u8]) -> ControlFlow<()>;

    /// Asked before a retry of an attempt that failed after chunks of its body were handed on:
    /// true when nothing of them went further than the sink, which has now dropped them and is
    /// ready for the next attempt's body from its first byte; false, unless the sink says
    /// otherwise, which ends the read with that failure.
    fn restart(&mut self) -> bool {
        false
    }
}

impl<F> ChunkSink for F
where
    F: FnMut(&[u8]) -> ControlFlow<()>,
{
    fn chunk(&mut self, chunk: &[u8]) -> ControlFlow<()> {
        self(chunk)
    }
}

/// The sink of a read whose body is read whole: it never receives a chunk.
struct Whole;

impl ChunkSink for Whole {
    fn chunk(&mut self, _: &[u8]) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }
}

/// A successful answer whose body was handed on as it arrived ([`Retrier::read_streamed`]).
#[derive(Debug)]
pub struct Streamed {
    /// The status, from 200 to 299.
    pub status: u16,
    /// The headers.
    pub headers: Vec<Header>,
    /// How many bytes of the body were handed on.
    pub bytes: u64,
    /// The sink stopped the reading before the body's end.
    pub stopped: bool,
    /// How many attempts it took.
    pub attempts: u32,
}

/// A request that failed: the last attempt's error, and what the runner knows of the run.
#[derive(Clone, PartialEq, Eq)]
pub struct Failure {
    cause: ClientError,
    attempts: u32,
    waited: Duration,
    outcome_unknown: bool,
    /// What the attempts received before the request failed, for the meter (FS-140): set by the
    /// client that read it.
    pub(crate) counts: Counts,
}

impl Failure {
    /// The error: the last attempt's, with the facts `attempts` (how many were made) and
    /// `waited_ms` (how long the request waited rather than ran: between attempts, and before
    /// an attempt started), and, when an attempt may have been applied, `outcome` = `unknown`.
    #[must_use]
    pub fn error(&self) -> Error {
        let error = self
            .cause
            .error()
            .with_fact(text!("attempts"), self.attempts)
            .with_fact(text!("waited_ms"), self.waited_ms());
        if self.outcome_unknown {
            error.with_fact(text!("outcome"), text!("unknown"))
        } else {
            error
        }
    }

    /// The last attempt's error as the client read it: Google's refusal, or another failure.
    #[must_use]
    pub const fn cause(&self) -> &ClientError {
        &self.cause
    }

    /// The refusal, when the last attempt was answered with one.
    #[must_use]
    pub const fn refusal(&self) -> Option<&Refusal> {
        self.cause.refusal()
    }

    /// How many attempts were made.
    #[must_use]
    pub const fn attempts(&self) -> u32 {
        self.attempts
    }

    /// How long the request waited rather than ran, in milliseconds.
    #[must_use]
    pub fn waited_ms(&self) -> u64 {
        u64::try_from(self.waited.as_millis()).unwrap_or(u64::MAX)
    }

    /// Whether an attempt of a change left and ended without a complete answer, so that it may
    /// have been applied: the caller settles the outcome by reading (JOB-260), whatever error the
    /// last attempt ended with. Never true for a read, nor for a change none of whose attempts
    /// left.
    ///
    /// An attempt has left once an adapter admitted it, which is before a byte goes out: an
    /// adapter that admits a request and then fails before sending anything (a header it cannot
    /// send, a name it cannot look up) also gives an unknown outcome. That reading is
    /// conservative on purpose: the caller then reads what is there, and a change that was not
    /// applied is found as such.
    #[must_use]
    pub const fn outcome_unknown(&self) -> bool {
        self.outcome_unknown
    }
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Failure")
            .field("cause", &self.cause)
            .field("attempts", &self.attempts)
            .field("waited", &self.waited)
            .field("outcome_unknown", &self.outcome_unknown)
            .field("counts", &self.counts)
            .finish()
    }
}

/// One attempt's answer before it is judged.
struct Received {
    status: u16,
    headers: Vec<Header>,
    redirect: bool,
    /// The body read to its end; for an error answer, `Err` when it could not be read. Empty for
    /// a success handed on to a sink.
    body: Result<Vec<u8>, Error>,
    /// How many bytes of a success were handed on to the sink.
    handed: u64,
    /// The sink stopped the reading.
    stopped: bool,
}

/// How an attempt raced against its limits ended.
enum Bounded<T> {
    /// The attempt ended by itself.
    Done(T),
    /// It had not left when it had to start: it was withdrawn.
    NotStarted,
    /// An attempt of a change ran past [`ATTEMPT_LIMIT`].
    Abandoned,
    /// The user cancelled while nothing was out, or while a read was out.
    Cancelled,
}

/// What one attempt ended with.
enum Ended {
    Answered {
        answered: Answered,
        /// Bytes handed on to the sink, and whether it stopped the reading.
        handed: u64,
        stopped: bool,
    },
    Failed {
        error: ClientError,
        /// It may have been applied.
        unknown: bool,
        /// The wait the answer asked for.
        asked: Option<Duration>,
        /// Part of its body was handed on to the sink: a retry follows only when the sink can
        /// start again.
        handed: bool,
    },
    NotStarted,
    Cancelled {
        /// It left before the cancellation.
        started: bool,
    },
}

/// Where a run stands.
struct Run {
    began: MonotonicTime,
    /// When the first attempt that left did, the start of [`RETRY_WINDOW`].
    first_left: Option<MonotonicTime>,
    attempts: u32,
    /// How long attempts ran after they left.
    ran: Duration,
    unknown: bool,
}

impl Run {
    /// The latest instant the next attempt may start, and the end of every wait before it.
    fn start_limit(&self, change: Option<&Change>) -> MonotonicTime {
        match (self.first_left, change) {
            (Some(first), _) => first.saturating_add(RETRY_WINDOW),
            (None, Some(change)) => change.start_by.min(self.began.saturating_add(RETRY_WINDOW)),
            (None, None) => self.began.saturating_add(RETRY_WINDOW),
        }
    }

    fn failure(&self, cause: ClientError, now: MonotonicTime) -> Failure {
        let elapsed = now.saturating_duration_since(self.began);
        Failure {
            cause,
            attempts: self.attempts,
            waited: elapsed.saturating_sub(self.ran),
            outcome_unknown: self.unknown,
            counts: Counts::default(),
        }
    }
}

/// The limits one attempt is raced against, and what the race saw of its request.
struct Race<'d> {
    departures: &'d Departures,
    /// The instant by which the request must have left.
    start_by: Option<MonotonicTime>,
    is_change: bool,
    /// Until `start_by`, while the request has not left.
    start: Option<BoxFuture<'static, ()>>,
    /// The time the send that is out is given, for a change.
    limit: Option<BoxFuture<'static, ()>>,
    /// How many sends were marked answered when `limit` was set.
    counted: u32,
    /// Until the next look at the cancellation.
    look: BoxFuture<'static, ()>,
    left_at: Option<MonotonicTime>,
}

impl Race<'_> {
    /// Notes the moment the request first left, after which it no longer has to start.
    fn observe(&mut self, clock: &dyn Clock) {
        if self.left_at.is_none() && self.departures.sent() > 0 {
            self.left_at = Some(clock.monotonic());
            self.start = None;
        }
    }

    /// Whether the attempt ends here, before its work is polled again: a request that has not
    /// left and whose start deadline passed, or one the user cancelled, is withdrawn, so that it
    /// can never leave; a cancelled read that is out is dropped. A change that is out goes on.
    fn given_up<T>(&mut self, runner: &Retrier<'_>) -> Option<Bounded<T>> {
        let now = runner.clock.monotonic();
        if self.left_at.is_none() && self.start_by.is_some_and(|at| now > at) {
            if self.departures.withdraw() {
                return Some(Bounded::NotStarted);
            }
            // A send was admitted first: the attempt is one that left.
            self.observe(runner.clock);
        }
        if runner.cancellation.cancelled() {
            if self.departures.withdraw() || !self.is_change {
                return Some(Bounded::Cancelled);
            }
            self.observe(runner.clock);
        }
        None
    }

    /// Polls the sleeps of the limits, after the work was polled and is still running.
    fn poll_limits<T>(
        &mut self,
        runner: &Retrier<'_>,
        mut work: Pin<&mut impl Future<Output = T>>,
        context: &mut Context<'_>,
    ) -> Poll<Bounded<T>> {
        if let Some(ended) = self.given_up(runner) {
            return Poll::Ready(ended);
        }
        if let Some(sleep) = self.start.as_mut()
            && sleep.as_mut().poll(context).is_ready()
        {
            self.start = None;
            if self.departures.withdraw() {
                return Poll::Ready(Bounded::NotStarted);
            }
            self.observe(runner.clock);
        }
        if self.is_change {
            if self.departures.in_flight() {
                // An attempt's time runs from its first send to its last byte, the hops of a
                // redirect included; only a send after one marked answered starts afresh.
                let answered = self.departures.answered();
                if self.limit.is_none() || answered != self.counted {
                    self.counted = answered;
                    self.limit = Some(runner.clock.sleep(ATTEMPT_LIMIT));
                }
            } else {
                // Answered, and not yet sent again: the token client's time, not a send's.
                self.limit = None;
            }
        }
        if let Some(sleep) = self.limit.as_mut()
            && sleep.as_mut().poll(context).is_ready()
        {
            // An answer ready at the very moment the limit passes is taken.
            if let Poll::Ready(output) = work.as_mut().poll(context) {
                return Poll::Ready(Bounded::Done(output));
            }
            return Poll::Ready(Bounded::Abandoned);
        }
        if self.look.as_mut().poll(context).is_ready() {
            self.look = runner.clock.sleep(WAIT_SLICE);
            // Not due yet: this poll only asks to be woken.
            let _ = self.look.as_mut().poll(context);
            if let Some(ended) = self.given_up(runner) {
                return Poll::Ready(ended);
            }
        }
        Poll::Pending
    }
}

impl Retrier<'_> {
    /// Runs the read `request`, built as `built`, reading a successful answer of at most
    /// `answer_limit` bytes (SEC-061).
    ///
    /// # Errors
    ///
    /// The last attempt's error, as [`Failure`].
    pub async fn read(
        &self,
        request: Request,
        built: HttpRequest,
        answer_limit: usize,
    ) -> Result<Answered, Failure> {
        self.run(
            request,
            built,
            answer_limit,
            Idempotence::Idempotent,
            None,
            None::<&mut Whole>,
        )
        .await
        .map(|(answered, _, _)| answered)
    }

    /// Runs the read `request`, built as `built`, handing the body of its successful answer to
    /// `sink` chunk by chunk as it arrives, and refusing it once it passes `answer_limit` bytes,
    /// or before a byte is read when it announces more (SEC-061).
    ///
    /// The rules of [`Retrier::read`] hold, the same cancellation and the same absence of a time
    /// limit included, with one more: once a chunk of its body was handed on, an attempt is
    /// retried only when the sink dropped what it had received and starts again
    /// ([`ChunkSink::restart`]), so that nothing is handed further twice; otherwise a failure
    /// ends the call, the sink keeping what arrived. When the sink stops the reading,
    /// the rest of the body is not read, the connection is dropped, and the answer says so.
    ///
    /// # Errors
    ///
    /// The last attempt's error, as [`Failure`]: an error answer (read whole, within the limit of
    /// an error answer), a transport error, a body that broke off or passed its limit
    /// (`http.body_too_large`), a cancellation.
    pub async fn read_streamed<S: ChunkSink + ?Sized>(
        &self,
        request: Request,
        built: HttpRequest,
        answer_limit: usize,
        sink: &mut S,
    ) -> Result<Streamed, Failure> {
        self.run(
            request,
            built,
            answer_limit,
            Idempotence::Idempotent,
            None,
            Some(sink),
        )
        .await
        .map(|(answered, bytes, stopped)| Streamed {
            status: answered.status,
            headers: answered.headers,
            bytes,
            stopped,
            attempts: answered.attempts,
        })
    }

    /// Runs `request`, built as `built`, which changes remote data, reading a successful answer
    /// of at most `answer_limit` bytes (SEC-061).
    ///
    /// # Errors
    ///
    /// The last attempt's error, as [`Failure`]; [`START_DEADLINE`] when no attempt had started
    /// by `change.start_by`; [`ATTEMPT_ABANDONED`] for an attempt that ran too long. Check
    /// [`Failure::outcome_unknown`] before saying the change was not made.
    pub async fn change(
        &self,
        request: Request,
        built: HttpRequest,
        answer_limit: usize,
        change: Change,
    ) -> Result<Answered, Failure> {
        self.change_watched(request, built, answer_limit, change, &ChangeWatch::new())
            .await
    }

    /// As [`Retrier::change`], registering each attempt with `watch`, so that a caller that drops
    /// this future learns whether any attempt left ([`ChangeWatch::left`]): if one did, the
    /// outcome of the change is unknown (JOB-260).
    ///
    /// # Errors
    ///
    /// As [`Retrier::change`].
    pub async fn change_watched(
        &self,
        request: Request,
        built: HttpRequest,
        answer_limit: usize,
        change: Change,
        watch: &ChangeWatch,
    ) -> Result<Answered, Failure> {
        self.run(
            request,
            built,
            answer_limit,
            change.idempotence,
            Some((change, watch)),
            None::<&mut Whole>,
        )
        .await
        .map(|(answered, _, _)| answered)
    }

    /// The attempts of one request; with a `sink`, the body of a success is handed to it as it
    /// arrives, and the answer says how many bytes were handed on and whether the sink stopped.
    async fn run<S: ChunkSink + ?Sized>(
        &self,
        request: Request,
        built: HttpRequest,
        answer_limit: usize,
        idempotence: Idempotence,
        changing: Option<(Change, &ChangeWatch)>,
        mut sink: Option<&mut S>,
    ) -> Result<(Answered, u64, bool), Failure> {
        let change = changing.map(|(change, _)| change);
        let watch = changing.map(|(_, watch)| watch);
        let mut run = Run {
            began: self.clock.monotonic(),
            first_left: None,
            attempts: 0,
            ran: Duration::ZERO,
            unknown: false,
        };
        // The error of the attempt before the one being made.
        let mut last: Option<ClientError> = None;
        loop {
            if self.cancellation.cancelled() {
                return Err(run.failure(cancelled(), self.clock.monotonic()));
            }
            run.attempts = run.attempts.saturating_add(1);
            // The first attempt of a read may wait as long as it needs; every other attempt has
            // an instant by which it must start.
            let start_by =
                (run.attempts > 1 || change.is_some()).then(|| run.start_limit(change.as_ref()));
            let ended = self
                .attempt(
                    request,
                    &built,
                    answer_limit,
                    start_by,
                    watch,
                    &mut run,
                    sink.as_deref_mut(),
                )
                .await;
            let (error, asked, handed) = match ended {
                Ended::Answered {
                    mut answered,
                    handed,
                    stopped,
                } => {
                    answered.attempts = run.attempts;
                    return Ok((answered, handed, stopped));
                }
                Ended::NotStarted => {
                    // It never started, so it is not counted.
                    run.attempts = run.attempts.saturating_sub(1);
                    let now = self.clock.monotonic();
                    let cause = match last.take() {
                        // A retry that could not start in time: the retries end, and the attempt
                        // before it gives the error.
                        Some(last) if run.first_left.is_some() || change.is_none() => last,
                        // A change that never started: it wrote nothing.
                        _ => ClientError::Failed(Error::new(Category::Network, START_DEADLINE)),
                    };
                    return Err(run.failure(cause, now));
                }
                Ended::Cancelled { started } => {
                    if !started {
                        run.attempts = run.attempts.saturating_sub(1);
                    }
                    return Err(run.failure(cancelled(), self.clock.monotonic()));
                }
                Ended::Failed {
                    error,
                    unknown,
                    asked,
                    handed,
                } => {
                    run.unknown |= unknown;
                    (error, asked, handed)
                }
            };
            // No retry follows a cancellation: a change whose attempt was out when the user
            // cancelled reports what that attempt gave.
            if change.is_some() && self.cancellation.cancelled() {
                return Err(run.failure(error, self.clock.monotonic()));
            }
            let category = error.error().category();
            let retried = idempotence == Idempotence::Idempotent
                && matches!(category, Category::Quota | Category::Network)
                && run.attempts < u32::from(self.attempts.get());
            if !retried {
                return Err(run.failure(error, self.clock.monotonic()));
            }
            let delay = draw_delay(self.random, run.attempts).max(asked.unwrap_or_default());
            let now = self.clock.monotonic();
            let resumes = now.saturating_add(delay);
            if resumes > run.start_limit(change.as_ref()) {
                // The wait would end beyond the limit: the retries end at once.
                return Err(run.failure(error, now));
            }
            // Once part of a body was handed on, a retry would hand it on twice, unless the sink
            // still holds all of it and starts again.
            if handed && !sink.as_deref_mut().is_some_and(ChunkSink::restart) {
                return Err(run.failure(error, now));
            }
            if !self.wait(&error.error(), run.attempts, resumes).await {
                return Err(run.failure(cancelled(), self.clock.monotonic()));
            }
            last = Some(error);
        }
    }

    /// One attempt: its request, counted and marked, raced against the instant by which it must
    /// start and, for a change, against the limit of each send. A change, and only a change,
    /// comes with the `watch` its attempts are registered with.
    #[expect(
        clippy::too_many_arguments,
        reason = "one attempt's request, limits, watch, run and sink, all distinct"
    )]
    async fn attempt<S: ChunkSink + ?Sized>(
        &self,
        request: Request,
        built: &HttpRequest,
        answer_limit: usize,
        start_by: Option<MonotonicTime>,
        watch: Option<&ChangeWatch>,
        run: &mut Run,
        sink: Option<&mut S>,
    ) -> Ended {
        let departures = Departures::new();
        let is_change = watch.is_some();
        if let Some(watch) = watch {
            watch.register(&departures);
        }
        let mut sent = built.duplicate().with_departures(departures.clone());
        if is_change {
            sent = sent.with_retry_cutoff(match run.first_left {
                Some(first) => RetryCutoff::At(first.saturating_add(RETRY_WINDOW)),
                None => RetryCutoff::AfterFirstSend(RETRY_WINDOW),
            });
        }
        // Bytes handed on to the sink so far, kept outside the attempt's future so that a
        // cancellation or a failure that drops it still says whether a retry may follow.
        let handed = AtomicU64::new(0);
        let (bounded, left_at) = self
            .bounded(
                &departures,
                start_by,
                is_change,
                self.exchange(sent, answer_limit, sink, &handed),
            )
            .await;
        if let Some(left) = left_at {
            run.first_left.get_or_insert(left);
            let ran = self.clock.monotonic().saturating_duration_since(left);
            run.ran = run.ran.saturating_add(ran);
        }
        match bounded {
            Bounded::NotStarted => Ended::NotStarted,
            Bounded::Cancelled => Ended::Cancelled {
                started: left_at.is_some(),
            },
            Bounded::Abandoned => Ended::Failed {
                error: ClientError::Failed(
                    Error::new(Category::Network, ATTEMPT_ABANDONED).with_fact(
                        text!("limit_ms"),
                        u64::try_from(ATTEMPT_LIMIT.as_millis()).unwrap_or(u64::MAX),
                    ),
                ),
                unknown: true,
                asked: None,
                handed: handed.load(Ordering::Relaxed) > 0,
            },
            Bounded::Done(Err(error)) => Ended::Failed {
                error: ClientError::Failed(error),
                // A send that was out when the failure came may have been applied.
                unknown: is_change && departures.in_flight(),
                asked: None,
                handed: handed.load(Ordering::Relaxed) > 0,
            },
            Bounded::Done(Ok(received)) => self.judge(request, received, is_change),
        }
    }

    /// Sends `sent` and reads its answer to the end: a success within `answer_limit`, handed to
    /// `sink` as it arrives when there is one, counting into `handed` the bytes handed on; an
    /// error answer within the limit of an error answer.
    async fn exchange<S: ChunkSink + ?Sized>(
        &self,
        sent: HttpRequest,
        answer_limit: usize,
        sink: Option<&mut S>,
        handed: &AtomicU64,
    ) -> Result<Received, Error> {
        let response = self.http.send(sent).await?;
        let status = response.status;
        let redirect = response.is_redirect();
        let headers = response.headers.iter().map(Header::duplicate).collect();
        let success = (200..300).contains(&status);
        if let (true, Some(sink)) = (success, sink) {
            let (body, stopped) = match hand_on(response, answer_limit, sink, handed).await {
                Ok(stopped) => (Ok(Vec::new()), stopped),
                Err(error) => (Err(error), false),
            };
            return Ok(Received {
                status,
                headers,
                redirect,
                body,
                handed: handed.load(Ordering::Relaxed),
                stopped,
            });
        }
        let limit = if success {
            answer_limit
        } else {
            ERROR_ANSWER_LIMITS.max_bytes
        };
        let body = response.read_to_end(limit).await;
        Ok(Received {
            status,
            headers,
            redirect,
            body,
            handed: 0,
            stopped: false,
        })
    }

    /// What an answer means for the run.
    fn judge(&self, request: Request, received: Received, is_change: bool) -> Ended {
        let Received {
            status,
            headers,
            redirect,
            body,
            handed,
            stopped,
        } = received;
        if (200..300).contains(&status) {
            return match body {
                Ok(body) => Ended::Answered {
                    answered: Answered {
                        status,
                        headers,
                        body,
                        attempts: 0,
                    },
                    handed,
                    stopped,
                },
                // The change was answered as a success, but its answer broke off: what it did
                // is not known.
                Err(error) => Ended::Failed {
                    error: ClientError::Failed(error),
                    unknown: is_change,
                    asked: None,
                    handed: handed > 0,
                },
            };
        }
        if status < 400 {
            return Ended::Failed {
                error: status_unexpected(request, status, redirect),
                unknown: false,
                asked: None,
                handed: false,
            };
        }
        // An error answer above its limit is read by its status alone.
        let body = body.ok();
        let parsed = body
            .as_deref()
            .and_then(|body| json::read(body, ERROR_ANSWER_LIMITS).ok());
        let refusal = body.as_deref().map_or_else(
            || Refusal::by_status(request, status),
            |body| Refusal::read(request, status, body),
        );
        let asked = asked::asked_wait(
            &headers,
            parsed.as_ref().and_then(error_object),
            self.clock.now_utc(),
        );
        Ended::Failed {
            error: ClientError::Refused(Box::new(refusal)),
            // A change answered with a status from 500 to 599 may have been applied: a deadline
            // or an internal error can answer a change that took effect (KC-622, JOB-260).
            unknown: is_change && (500..=599).contains(&status),
            asked,
            handed: false,
        }
    }

    /// Races `work` against `start_by`, the instant by which its request must have left, against
    /// the cancellation and, for a change, each attempt against the time it is given. Returns how
    /// it ended and when the request first left.
    async fn bounded<T>(
        &self,
        departures: &Departures,
        start_by: Option<MonotonicTime>,
        is_change: bool,
        work: impl Future<Output = T>,
    ) -> (Bounded<T>, Option<MonotonicTime>) {
        let mut work = pin!(work);
        let mut race = Race {
            departures,
            start_by,
            is_change,
            start: start_by.map(|at| {
                self.clock
                    .sleep(at.saturating_duration_since(self.clock.monotonic()))
            }),
            limit: None,
            counted: 0,
            look: self.clock.sleep(WAIT_SLICE),
            left_at: None,
        };
        let ended = poll_fn(|context| {
            // Nothing is polled that may no longer leave.
            if let Some(ended) = race.given_up(self) {
                return Poll::Ready(ended);
            }
            let polled = work.as_mut().poll(context);
            race.observe(self.clock);
            if let Poll::Ready(output) = polled {
                return Poll::Ready(Bounded::Done(output));
            }
            race.poll_limits(self, work.as_mut(), context)
        })
        .await;
        (ended, race.left_at)
    }

    /// Waits until `resumes`, reporting the time left and asking the cancellation at least every
    /// [`WAIT_SLICE`]. False when the wait was cancelled.
    async fn wait(&self, cause: &Error, retry: u32, resumes: MonotonicTime) -> bool {
        loop {
            if self.cancellation.cancelled() {
                return false;
            }
            let now = self.clock.monotonic();
            if now >= resumes {
                return true;
            }
            let left = resumes.saturating_duration_since(now);
            self.progress.waiting(&RetryWait {
                cause: cause.clone(),
                retry,
                left,
            });
            self.clock.sleep(left.min(WAIT_SLICE)).await;
        }
    }
}

/// The error of a body above `limit` bytes, as the HTTP port names it.
fn too_large(limit: usize) -> Error {
    Error::new(Category::InvalidInput, error_code!("http.body_too_large"))
        .with_fact(text!("limit"), limit)
}

/// Reads the body of `response`, a success, handing each chunk to `sink` as it arrives and
/// counting into `handed` the bytes handed on: refused before a byte is read when it announces
/// more than `limit` bytes, and as soon as it passes `limit`, before the chunk that passes it is
/// handed on. True when the sink stopped the reading; the response, and with it the connection,
/// is then dropped.
async fn hand_on<S: ChunkSink + ?Sized>(
    mut response: firecraft_ports::HttpResponse,
    limit: usize,
    sink: &mut S,
    handed: &AtomicU64,
) -> Result<bool, Error> {
    if response
        .content_length()
        .is_some_and(|announced| u64::try_from(limit).is_ok_and(|limit| announced > limit))
    {
        return Err(too_large(limit));
    }
    let mut read: usize = 0;
    while let Some(chunk) = response.body.next_chunk().await? {
        if chunk.len() > limit.saturating_sub(read) {
            return Err(too_large(limit));
        }
        read = read.saturating_add(chunk.len());
        if chunk.is_empty() {
            continue;
        }
        handed.fetch_add(
            u64::try_from(chunk.len()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
        if sink.chunk(&chunk).is_break() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The failure of a request whose wait was cancelled.
fn cancelled() -> ClientError {
    ClientError::Failed(Error::new(Category::Cancelled, RETRY_CANCELLED))
}
