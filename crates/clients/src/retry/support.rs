//! What the runner's tests share: a scripted HTTP client that admits each request as an adapter
//! does, so that its sends are counted, and records when each was sent, with the steps of the
//! layers below the runner it may stand for (a wait in the gate, a redirect followed, a rejection
//! and the token client's renewal, raced against the request's cut-off as that client does); a
//! door a request waits at before it is handed on, standing for the connection's gate or the
//! token client; and an executor that moves the fake clock whenever the future has nothing else
//! to do.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, error_code};
use firecraft_ports::fakes::{FakeClock, FakeRandom};
use firecraft_ports::http::admit;
use firecraft_ports::{
    BodyStream, BoxFuture, Clock, DestinationClass, EgressPolicy, Header, HttpClient, HttpRequest,
    HttpResponse, Method, RetryCutoff, Url,
};

use super::{Retrier, RetryAttempts, RetryProgress};
use crate::Request;
use crate::emulators::Cancellation;

/// What the scripted client does with one request.
pub(crate) enum Step {
    /// Answers with this status, these headers and this body.
    Answer(u16, Vec<(&'static str, String)>, String),
    /// Fails after the request left, as a broken connection does.
    Fail,
    /// Never answers.
    Hang,
    /// Answers with this status and a body that never ends.
    HangBody(u16),
    /// Answers with this status and a body that breaks off.
    BreaksOff(u16),
    /// Answers with this status and these headers, and a body that arrives in these pieces, by
    /// the fake clock.
    Pieces(u16, Vec<(&'static str, String)>, Vec<Piece>),
    /// Fails before the request leaves, as a token that cannot be had: nothing is admitted.
    FailUnsent,
    /// Waits this long before the request leaves, as in the connection's gate, then plays the
    /// step.
    Gated(Duration, Box<Step>),
    /// Plays the step this long after the request left.
    Late(Duration, Box<Step>),
    /// After this long, answers with a redirect that is followed: the request leaves again, a
    /// hop of the same attempt, and the next step of the script plays.
    Hop(Duration),
    /// After `after`, rejects the request as unauthenticated; the rejection is read and the send
    /// marked answered, and a renewal of `renewal` follows, raced against the request's cut-off
    /// as the token client does: when the cut-off comes first, the rejection is the answer;
    /// otherwise the request is sent again and the next step of the script plays.
    Rejected {
        /// From the send to the rejection.
        after: Duration,
        /// How long the renewal takes.
        renewal: Duration,
    },
    /// As [`Step::Rejected`], for a token client that renews however long it takes and does not
    /// cut the retry off: the runner's own count must not take the renewal for the send's time.
    SlowRenewal {
        /// From the send to the rejection.
        after: Duration,
        /// How long the renewal takes.
        renewal: Duration,
    },
}

/// One piece of a body that arrives in pieces.
#[derive(Clone, Debug)]
pub(crate) enum Piece {
    /// These bytes arrive.
    Bytes(Vec<u8>),
    /// Nothing arrives for this long.
    Wait(Duration),
    /// The body breaks off, as a broken connection does.
    Break,
}

impl Piece {
    /// The bytes of `text`.
    pub(crate) fn text(text: &str) -> Self {
        Self::Bytes(text.as_bytes().to_vec())
    }
}

/// Which send of a request an admission was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Leg {
    /// The first send of an attempt.
    Attempt,
    /// A redirect hop of it.
    Hop,
    /// Its retry after a renewal.
    Renewed,
}

/// One request the scripted client was given.
pub(crate) struct Sent {
    /// When it was sent, by the fake clock.
    pub(crate) at: MonotonicTime,
    /// The cut-off it carried.
    pub(crate) cutoff: Option<RetryCutoff>,
    /// Which send it was.
    pub(crate) leg: Leg,
    /// Whether a whole answer came back for it: one with its body, or a rejection read.
    pub(crate) whole: bool,
    /// The status of the answer that came back whole for it, if one did.
    pub(crate) status: Option<u16>,
}

/// An `HttpClient` that admits every request, as the adapters do, and then follows its script.
#[derive(Clone)]
pub(crate) struct Scripted {
    clock: FakeClock,
    script: Arc<Mutex<VecDeque<Step>>>,
    sent: Arc<Mutex<Vec<Sent>>>,
}

impl Scripted {
    pub(crate) fn new(clock: &FakeClock, steps: impl IntoIterator<Item = Step>) -> Self {
        Self {
            clock: clock.clone(),
            script: Arc::new(Mutex::new(steps.into_iter().collect())),
            sent: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) fn sent(&self) -> Vec<MonotonicTime> {
        lock(&self.sent).iter().map(|sent| sent.at).collect()
    }

    pub(crate) fn cutoffs(&self) -> Vec<Option<RetryCutoff>> {
        lock(&self.sent).iter().map(|sent| sent.cutoff).collect()
    }

    /// When each send left, and which it was.
    pub(crate) fn legs(&self) -> Vec<(MonotonicTime, Leg)> {
        lock(&self.sent)
            .iter()
            .map(|sent| (sent.at, sent.leg))
            .collect()
    }

    /// Whether a send left for which no whole answer came back.
    pub(crate) fn unanswered(&self) -> bool {
        lock(&self.sent).iter().any(|sent| !sent.whole)
    }

    /// Whether a send was answered whole with a status from 500 to 599, which may answer a
    /// change that took effect (KC-622).
    pub(crate) fn server_failed(&self) -> bool {
        lock(&self.sent).iter().any(|sent| {
            sent.status
                .is_some_and(|status| (500..=599).contains(&status))
        })
    }

    /// The latest send was answered whole.
    fn answered(&self) {
        self.answered_with(None);
    }

    /// The latest send was answered whole, with `status` when it is known.
    fn answered_with(&self, status: Option<u16>) {
        if let Some(sent) = lock(&self.sent).last_mut() {
            sent.whole = true;
            sent.status = status;
        }
    }

    /// When each attempt started: its first send.
    pub(crate) fn started(&self) -> Vec<MonotonicTime> {
        lock(&self.sent)
            .iter()
            .filter(|sent| sent.leg == Leg::Attempt)
            .map(|sent| sent.at)
            .collect()
    }

    fn next(&self) -> Option<Step> {
        lock(&self.script).pop_front()
    }

    /// Admits `request` as an adapter does, and records the send.
    fn leave(&self, request: &HttpRequest, leg: Leg) -> Result<(), Error> {
        admit(&EgressPolicy::fixed(), request)?;
        lock(&self.sent).push(Sent {
            at: self.clock.monotonic(),
            cutoff: request.retry_cutoff(),
            leg,
            whole: false,
            status: None,
        });
        Ok(())
    }

    /// Plays `step` for `request`, which has left.
    async fn play(&self, request: &HttpRequest, step: Option<Step>) -> Result<HttpResponse, Error> {
        let first = self.clock.monotonic();
        let mut step = step;
        loop {
            step = match step {
                Some(Step::Answer(status, headers, body)) => {
                    self.answered_with(Some(status));
                    return Ok(HttpResponse {
                        status,
                        headers: headers
                            .into_iter()
                            .map(|(name, value)| Header::new(name, value).unwrap())
                            .collect(),
                        body: Box::new(Chunks(Some(body.into_bytes()))),
                    });
                }
                Some(Step::Pieces(status, headers, pieces)) => {
                    if !pieces.iter().any(|piece| matches!(piece, Piece::Break)) {
                        self.answered_with(Some(status));
                    }
                    return Ok(HttpResponse {
                        status,
                        headers: headers
                            .into_iter()
                            .map(|(name, value)| Header::new(name, value).unwrap())
                            .collect(),
                        body: Box::new(InPieces {
                            clock: self.clock.clone(),
                            pieces: pieces.into(),
                        }),
                    });
                }
                Some(Step::Fail | Step::FailUnsent) => return Err(broken()),
                Some(Step::Hang) => std::future::pending().await,
                Some(Step::HangBody(status)) => {
                    return Ok(HttpResponse {
                        status,
                        headers: Vec::new(),
                        body: Box::new(Endless),
                    });
                }
                Some(Step::BreaksOff(status)) => {
                    return Ok(HttpResponse {
                        status,
                        headers: Vec::new(),
                        body: Box::new(Broken),
                    });
                }
                Some(Step::Gated(_, inner) | Step::Late(Duration::ZERO, inner)) => Some(*inner),
                Some(Step::Late(after, inner)) => {
                    self.clock.sleep(after).await;
                    Some(*inner)
                }
                Some(Step::Hop(after)) => {
                    self.clock.sleep(after).await;
                    self.leave(request, Leg::Hop)?;
                    self.next()
                }
                Some(Step::SlowRenewal { after, renewal }) => {
                    self.clock.sleep(after).await;
                    self.answered();
                    if let Some(departures) = request.departures() {
                        departures.mark_answered();
                    }
                    self.clock.sleep(renewal).await;
                    self.leave(request, Leg::Renewed)?;
                    self.next()
                }
                Some(Step::Rejected { after, renewal }) => {
                    self.clock.sleep(after).await;
                    self.answered();
                    if let Some(departures) = request.departures() {
                        departures.mark_answered();
                    }
                    let now = self.clock.monotonic();
                    let cutoff = request.retry_cutoff().map(|cutoff| cutoff.instant(first));
                    if let Some(at) = cutoff
                        && now.saturating_add(renewal) >= at
                    {
                        self.clock.sleep(at.saturating_duration_since(now)).await;
                        return Ok(HttpResponse {
                            status: 401,
                            headers: Vec::new(),
                            body: Box::new(Chunks(Some(
                                br#"{"error":{"code":401,"status":"UNAUTHENTICATED"}}"#.to_vec(),
                            ))),
                        });
                    }
                    self.clock.sleep(renewal).await;
                    self.leave(request, Leg::Renewed)?;
                    self.next()
                }
                None => {
                    return Err(Error::new(
                        Category::Internal,
                        error_code!("test.unscripted"),
                    ));
                }
            };
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HttpClient for Scripted {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            let mut step = self.next();
            // The waits before the request leaves.
            let step = loop {
                match step {
                    Some(Step::Gated(wait, inner)) => {
                        self.clock.sleep(wait).await;
                        step = Some(*inner);
                    }
                    Some(Step::FailUnsent) => return Err(unsent()),
                    other => break other,
                }
            };
            self.leave(&request, Leg::Attempt)?;
            self.play(&request, step).await
        })
    }
}

/// The error of a request that could not leave, as when no token can be had.
pub(crate) fn unsent() -> Error {
    Error::new(Category::Network, error_code!("test.no_token"))
}

/// The error of a broken connection.
pub(crate) fn broken() -> Error {
    Error::new(Category::Network, error_code!("test.connection_broken"))
}

struct Chunks(Option<Vec<u8>>);

impl BodyStream for Chunks {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.0.take().filter(|chunk| !chunk.is_empty());
        Box::pin(async move { Ok(chunk) })
    }
}

/// A body that arrives in pieces, by the fake clock.
struct InPieces {
    clock: FakeClock,
    pieces: VecDeque<Piece>,
}

impl BodyStream for InPieces {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async move {
            loop {
                match self.pieces.pop_front() {
                    None => return Ok(None),
                    Some(Piece::Bytes(bytes)) => return Ok(Some(bytes)),
                    Some(Piece::Wait(wait)) => self.clock.sleep(wait).await,
                    Some(Piece::Break) => return Err(broken()),
                }
            }
        })
    }
}

struct Broken;

impl BodyStream for Broken {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async { Err(broken()) })
    }
}

struct Endless;

impl BodyStream for Endless {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(std::future::pending())
    }
}

/// A door: a request waits at it before it is handed on, as it waits in the connection's gate
/// or for a token, and has not left while it waits.
#[derive(Clone, Default)]
pub(crate) struct Door {
    open: Arc<AtomicBool>,
    wakers: Arc<Mutex<Vec<Waker>>>,
}

impl Door {
    pub(crate) fn open(&self) {
        self.open.store(true, Ordering::SeqCst);
        for waker in std::mem::take(&mut *lock(&self.wakers)) {
            waker.wake();
        }
    }

    /// Waits until the door is open.
    pub(crate) fn pass(&self) -> impl Future<Output = ()> + Send + '_ {
        std::future::poll_fn(move |context| {
            if self.open.load(Ordering::SeqCst) {
                return Poll::Ready(());
            }
            lock(&self.wakers).push(context.waker().clone());
            Poll::Pending
        })
    }
}

/// `inner` behind a door.
pub(crate) struct BehindDoor<'a> {
    pub(crate) door: &'a Door,
    pub(crate) inner: &'a Scripted,
}

impl HttpClient for BehindDoor<'_> {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            self.door.pass().await;
            self.inner.send(request).await
        })
    }
}

/// A `GET` of the project listing: a request of the real-project class to an allowed host.
pub(crate) fn request() -> HttpRequest {
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse("https://firestore.googleapis.com/v1/projects/demo-project/databases").unwrap(),
    )
    .unwrap()
}

/// The request named in errors.
pub(crate) const REQUEST: Request = Request::FirestoreDatabases;

/// The runner over `http`, with the fake clock and random source, and `seen` as its progress
/// and cancellation.
pub(crate) fn retrier<'a>(
    http: &'a dyn HttpClient,
    clock: &'a FakeClock,
    random: &'a FakeRandom,
    attempts: u8,
    progress: &'a impl RetryProgress,
    cancelled: &'a impl Cancellation,
) -> Retrier<'a> {
    Retrier {
        http,
        clock,
        random,
        attempts: RetryAttempts::new(attempts).unwrap(),
        cancellation: cancelled,
        progress,
    }
}

/// Records that a waker was used.
#[derive(Default)]
struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Polls `future` once with a waker that records whether it was used.
pub(crate) fn poll_once<F: Future>(future: Pin<&mut F>) -> (Poll<F::Output>, bool) {
    let flag = Arc::new(Woken::default());
    let waker = Waker::from(Arc::clone(&flag));
    let polled = future.poll(&mut Context::from_waker(&waker));
    (polled, flag.0.load(Ordering::SeqCst))
}

/// Runs a future whose only waits are sleeps on `clock`, moving the clock to the nearest sleep
/// whenever the future has nothing else to do.
pub(crate) fn run_advancing<F: Future>(clock: &FakeClock, future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    for _ in 0..100_000 {
        let (polled, woken) = poll_once(future.as_mut());
        if let Poll::Ready(output) = polled {
            return output;
        }
        if !woken {
            let nearest = clock
                .nearest_sleeper()
                .expect("the future waits for something other than the clock");
            clock.advance(nearest);
        }
    }
    panic!("the future did not finish");
}

/// Moves the clock by `step` at a time while the future waits, at most `steps` times, and
/// returns the output if it finished.
pub(crate) fn run_for<F: Future>(
    clock: &FakeClock,
    future: Pin<&mut F>,
    step: Duration,
    steps: usize,
) -> Option<F::Output> {
    let mut future = future;
    for _ in 0..steps {
        loop {
            let (polled, woken) = poll_once(future.as_mut());
            if let Poll::Ready(output) = polled {
                return Some(output);
            }
            if !woken {
                break;
            }
        }
        clock.advance(step);
    }
    None
}

/// Milliseconds between two instants.
pub(crate) fn millis(from: MonotonicTime, to: MonotonicTime) -> u64 {
    u64::try_from(to.saturating_duration_since(from).as_millis()).unwrap()
}
