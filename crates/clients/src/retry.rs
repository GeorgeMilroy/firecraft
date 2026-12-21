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
//!   least every [`WAIT_SLICE`], and asks the [`Cancellation`] as often: a cancelled wait ends
//!   within that slice, and no attempt starts after a cancellation. Dropping the future, which is
//!   how the engine cancels a command, ends everything at once.
//! - The final failure carries the facts `attempts` and `waited_ms` ([`Failure::error`]).
//!
//! # When an attempt starts
//!
//! An attempt starts when its request leaves: when an adapter's `admit` admits it, before a
//! name is looked up or a connection opened ([`Departures`]). Before that it may wait in the
//! connection's gate (ARC-044) and for a token (CON-050, CON-052), neither of which knows of
//! these limits: the runner races the attempt against the instant by which it must start, and
//! when that comes first it drops the attempt, which leaves the gate's queue and stops waiting
//! for the token, and sends nothing.
//!
//! # A change
//!
//! - Each send of a change is given [`ATTEMPT_LIMIT`] from the moment it leaves, connecting
//!   included, to the last byte of its answer; then the attempt is abandoned as a `Network`
//!   failure whose outcome is unknown. The send that follows a token renewal is counted afresh
//!   from its own start; the time between the rejection and that send is the token client's.
//! - The retry after a token renewal starts no later than [`RETRY_WINDOW`] after the first
//!   attempt started: the request carries a [`RetryCutoff`] that the token client honours, and
//!   when it would start later the request fails with the rejection's `Auth` error, which wrote
//!   nothing.
//! - The first attempt starts no later than the caller's deadline: an attempt still waiting then,
//!   for its place in the gate or for a token, fails with the category `Network` and the code
//!   [`START_DEADLINE`], with the fact `waited_ms`, and is not retried. Until one attempt has
//!   left, every attempt is held to the same deadline.
//! - An attempt that left and ended without a complete answer (abandoned, a transport error, a
//!   success whose body broke off) may have been applied: the failure says the outcome is
//!   unknown ([`Failure::outcome_unknown`]), whatever error a later attempt ended with, and the
//!   caller settles it by reading (JOB-260).

mod asked;
mod backoff;
mod http_date;
pub mod writes;

#[cfg(test)]
mod properties;
#[cfg(test)]
mod support;
#[cfg(test)]
mod tests;

use std::fmt;
use std::future::{Future, poll_fn};
use std::pin::pin;
use std::task::Poll;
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
use crate::json;
use crate::refusal::{ERROR_ANSWER_LIMITS, Refusal};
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

/// The user cancelled while the request waited to be retried.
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

/// A request that failed: the last attempt's error, and what the runner knows of the run.
#[derive(Clone, PartialEq, Eq)]
pub struct Failure {
    cause: ClientError,
    attempts: u32,
    waited: Duration,
    outcome_unknown: bool,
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
    /// last attempt ended with. Never true for a read.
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
            .finish()
    }
}

/// One attempt's answer before it is judged.
struct Received {
    status: u16,
    headers: Vec<Header>,
    redirect: bool,
    /// The body read to its end; for an error answer, `Err` when it could not be read.
    body: Result<Vec<u8>, Error>,
}

/// How an attempt raced against its limits ended.
enum Bounded<T> {
    /// The attempt ended by itself.
    Done(T),
    /// It had not left when it had to start.
    NotStarted,
    /// A send of a change ran past [`ATTEMPT_LIMIT`].
    Abandoned,
}

/// What one attempt ended with.
enum Ended {
    Answered(Answered),
    Failed {
        error: ClientError,
        /// It may have been applied.
        unknown: bool,
        /// The wait the answer asked for.
        asked: Option<Duration>,
    },
    NotStarted,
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
        }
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
        self.run(request, built, answer_limit, Idempotence::Idempotent, None)
            .await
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
        self.run(
            request,
            built,
            answer_limit,
            change.idempotence,
            Some(change),
        )
        .await
    }

    async fn run(
        &self,
        request: Request,
        built: HttpRequest,
        answer_limit: usize,
        idempotence: Idempotence,
        change: Option<Change>,
    ) -> Result<Answered, Failure> {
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
                    change.is_some(),
                    start_by,
                    &mut run,
                )
                .await;
            let (error, asked) = match ended {
                Ended::Answered(mut answered) => {
                    answered.attempts = run.attempts;
                    return Ok(answered);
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
                Ended::Failed {
                    error,
                    unknown,
                    asked,
                } => {
                    run.unknown |= unknown;
                    (error, asked)
                }
            };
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
            if !self.wait(&error.error(), run.attempts, resumes).await {
                return Err(run.failure(cancelled(), self.clock.monotonic()));
            }
            last = Some(error);
        }
    }

    /// One attempt: its request, counted and marked, raced against the instant by which it must
    /// start and, for a change, against the limit of each send.
    async fn attempt(
        &self,
        request: Request,
        built: &HttpRequest,
        answer_limit: usize,
        is_change: bool,
        start_by: Option<MonotonicTime>,
        run: &mut Run,
    ) -> Ended {
        let departures = Departures::new();
        let mut sent = built.duplicate().with_departures(departures.clone());
        if is_change {
            sent = sent.with_retry_cutoff(match run.first_left {
                Some(first) => RetryCutoff::At(first.saturating_add(RETRY_WINDOW)),
                None => RetryCutoff::AfterFirstSend(RETRY_WINDOW),
            });
        }
        let window = is_change.then_some(ATTEMPT_LIMIT);
        let (bounded, left_at) = self
            .bounded(
                &departures,
                start_by,
                window,
                self.exchange(sent, answer_limit),
            )
            .await;
        if let Some(left) = left_at {
            run.first_left.get_or_insert(left);
            let ran = self.clock.monotonic().saturating_duration_since(left);
            run.ran = run.ran.saturating_add(ran);
        }
        match bounded {
            Bounded::NotStarted => Ended::NotStarted,
            Bounded::Abandoned => Ended::Failed {
                error: ClientError::Failed(
                    Error::new(Category::Network, ATTEMPT_ABANDONED).with_fact(
                        text!("limit_ms"),
                        u64::try_from(ATTEMPT_LIMIT.as_millis()).unwrap_or(u64::MAX),
                    ),
                ),
                unknown: true,
                asked: None,
            },
            Bounded::Done(Err(error)) => Ended::Failed {
                error: ClientError::Failed(error),
                // A send that was out when the failure came may have been applied.
                unknown: is_change && departures.in_flight(),
                asked: None,
            },
            Bounded::Done(Ok(received)) => self.judge(request, received, is_change),
        }
    }

    /// Sends `sent` and reads its answer to the end: a success within `answer_limit`, an error
    /// answer within the limit of an error answer.
    async fn exchange(&self, sent: HttpRequest, answer_limit: usize) -> Result<Received, Error> {
        let response = self.http.send(sent).await?;
        let status = response.status;
        let redirect = response.is_redirect();
        let headers = response.headers.iter().map(Header::duplicate).collect();
        let limit = if (200..300).contains(&status) {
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
        })
    }

    /// What an answer means for the run.
    fn judge(&self, request: Request, received: Received, is_change: bool) -> Ended {
        let Received {
            status,
            headers,
            redirect,
            body,
        } = received;
        if (200..300).contains(&status) {
            return match body {
                Ok(body) => Ended::Answered(Answered {
                    status,
                    headers,
                    body,
                    attempts: 0,
                }),
                // The change was answered as a success, but its answer broke off: what it did
                // is not known.
                Err(error) => Ended::Failed {
                    error: ClientError::Failed(error),
                    unknown: is_change,
                    asked: None,
                },
            };
        }
        if status < 400 {
            return Ended::Failed {
                error: status_unexpected(request, status, redirect),
                unknown: false,
                asked: None,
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
            parsed.as_ref().and_then(|value| value.get("error")),
            self.clock.now_utc(),
        );
        Ended::Failed {
            error: ClientError::Refused(Box::new(refusal)),
            unknown: false,
            asked,
        }
    }

    /// Races `work` against `start_by`, the instant by which its request must have left, and,
    /// with a `window`, each send of it against the time it is given. Returns how it ended and
    /// when the request first left.
    async fn bounded<T>(
        &self,
        departures: &Departures,
        start_by: Option<MonotonicTime>,
        window: Option<Duration>,
        work: impl Future<Output = T>,
    ) -> (Bounded<T>, Option<MonotonicTime>) {
        let mut work = pin!(work);
        let mut start: Option<BoxFuture<'static, ()>> = start_by.map(|at| {
            self.clock
                .sleep(at.saturating_duration_since(self.clock.monotonic()))
        });
        let mut limit: Option<BoxFuture<'static, ()>> = None;
        // The send the limit counts, by its number.
        let mut counted = 0_u32;
        let mut left_at = None;
        let ended = poll_fn(|context| {
            let polled = work.as_mut().poll(context);
            let sent = departures.sent();
            if sent > 0 && left_at.is_none() {
                // It left during that poll: it started, and no longer has to.
                left_at = Some(self.clock.monotonic());
                start = None;
            }
            if let Poll::Ready(output) = polled {
                return Poll::Ready(Bounded::Done(output));
            }
            if let Some(window) = window {
                if departures.in_flight() {
                    if sent != counted {
                        counted = sent;
                        limit = Some(self.clock.sleep(window));
                    }
                } else {
                    // Answered, and not yet sent again: the token client's time, not a send's.
                    limit = None;
                }
            }
            if let Some(sleep) = start.as_mut()
                && sleep.as_mut().poll(context).is_ready()
            {
                return Poll::Ready(Bounded::NotStarted);
            }
            if let Some(sleep) = limit.as_mut()
                && sleep.as_mut().poll(context).is_ready()
            {
                return Poll::Ready(Bounded::Abandoned);
            }
            Poll::Pending
        })
        .await;
        (ended, left_at)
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

/// The failure of a request whose wait was cancelled.
fn cancelled() -> ClientError {
    ClientError::Failed(Error::new(Category::Cancelled, RETRY_CANCELLED))
}
