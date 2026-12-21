//! What the runner's tests share: a scripted HTTP client that admits each request as an adapter
//! does, so that its sends are counted, and records when each was sent; a door a request waits
//! at before it is handed on, standing for the connection's gate or the token client; and an
//! executor that moves the fake clock whenever the future has nothing else to do.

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
}

/// One request the scripted client was given.
pub(crate) struct Sent {
    /// When it was sent, by the fake clock.
    pub(crate) at: MonotonicTime,
    /// The cut-off it carried.
    pub(crate) cutoff: Option<RetryCutoff>,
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
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HttpClient for Scripted {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            admit(&EgressPolicy::fixed(), &request)?;
            lock(&self.sent).push(Sent {
                at: self.clock.monotonic(),
                cutoff: request.retry_cutoff(),
            });
            let step = lock(&self.script).pop_front();
            match step {
                Some(Step::Answer(status, headers, body)) => Ok(HttpResponse {
                    status,
                    headers: headers
                        .into_iter()
                        .map(|(name, value)| Header::new(name, value).unwrap())
                        .collect(),
                    body: Box::new(Chunks(Some(body.into_bytes()))),
                }),
                Some(Step::Fail) => Err(broken()),
                Some(Step::Hang) => std::future::pending().await,
                Some(Step::HangBody(status)) => Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body: Box::new(Endless),
                }),
                Some(Step::BreaksOff(status)) => Ok(HttpResponse {
                    status,
                    headers: Vec::new(),
                    body: Box::new(Broken),
                }),
                None => Err(Error::new(
                    Category::Internal,
                    error_code!("test.unscripted"),
                )),
            }
        })
    }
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
