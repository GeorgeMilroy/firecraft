//! The gate of a connection's requests, with a gated stand-in for the service: each request is
//! answered only when the test opens it, and the stand-in counts how many it holds at once. The
//! futures are polled by hand, so that the order in which each is polled is the test's choice.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts here are small and fixed by the test"
)]

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::block_on;
use firecraft_ports::{
    BodyStream, BoxFuture, DestinationClass, HttpClient, HttpRequest, HttpResponse, Method, Url,
};
use firecraft_testkit::covers;

use super::Gate;

#[derive(Default)]
struct StandState {
    /// The requests the service has begun to answer, in order.
    started: Vec<usize>,
    /// The requests the test lets the service answer.
    open: BTreeSet<usize>,
    /// The requests the service holds now: begun, and whose body is not finished.
    held: usize,
    /// The most it held at once.
    most: usize,
}

/// The service, gated by the test.
#[derive(Clone, Default)]
struct Stand {
    state: Arc<Mutex<StandState>>,
}

impl Stand {
    fn open(&self, number: usize) {
        self.state.lock().unwrap().open.insert(number);
    }

    fn started(&self) -> Vec<usize> {
        self.state.lock().unwrap().started.clone()
    }

    fn most(&self) -> usize {
        self.state.lock().unwrap().most
    }
}

/// The answer to request `number`: begun when first polled, ready when the test opens it.
struct Answer {
    stand: Stand,
    number: usize,
    begun: bool,
    /// The answer fails instead of giving a body.
    fails: bool,
}

impl Future for Answer {
    type Output = Result<HttpResponse, Error>;

    fn poll(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        let stand = self.stand.clone();
        let mut state = stand.state.lock().unwrap();
        if !self.begun {
            self.begun = true;
            state.started.push(self.number);
            state.held += 1;
            state.most = state.most.max(state.held);
        }
        if !state.open.contains(&self.number) {
            return Poll::Pending;
        }
        if self.fails {
            state.held -= 1;
            return Poll::Ready(Err(Error::new(
                Category::Network,
                error_code!("network.connect"),
            )));
        }
        drop(state);
        Poll::Ready(Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: Box::new(Body {
                stand: self.stand.clone(),
                chunk: Some(b"{}".to_vec()),
                done: false,
            }),
        }))
    }
}

/// A body of one chunk: the service lets go of the request at its end or when it is dropped.
struct Body {
    stand: Stand,
    chunk: Option<Vec<u8>>,
    done: bool,
}

impl Body {
    fn finish(&mut self) {
        if !self.done {
            self.done = true;
            self.stand.state.lock().unwrap().held -= 1;
        }
    }
}

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.chunk.take();
        if chunk.is_none() {
            self.finish();
        }
        Box::pin(async move { Ok(chunk) })
    }
}

impl Drop for Body {
    fn drop(&mut self) {
        self.finish();
    }
}

impl HttpClient for Stand {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let path = request.url().path().to_owned();
        let fails = path.starts_with("/fail/");
        let number = path.rsplit('/').next().unwrap().parse().unwrap();
        Box::pin(Answer {
            stand: self.clone(),
            number,
            begun: false,
            fails,
        })
    }
}

/// A path of the connection's own database: a Firestore request made with its credential names
/// its project (SEC-027).
const DATABASE_PATH: &str = "/v1/projects/demo-project/databases/(default)/documents:commit";

fn request(path: &str) -> HttpRequest {
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse(&format!("https://firestore.googleapis.com{path}")).unwrap(),
    )
    .unwrap()
}

/// A waker that counts how often it was woken.
#[derive(Default)]
struct Count(AtomicUsize);

impl Wake for Count {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

type Sending<'a> = Pin<Box<dyn Future<Output = Result<HttpResponse, Error>> + 'a>>;

/// Request `number` of the stand-in, through `gate`.
fn sending<'a>(gate: &'a Gate, stand: &'a Stand, path: &str) -> Sending<'a> {
    let request = request(path);
    Box::pin(gate.send(async move { stand.send(request).await }))
}

/// Polls `future` once with `waker`.
fn poll(future: &mut Sending<'_>, waker: &Waker) -> Poll<Result<HttpResponse, Error>> {
    future.as_mut().poll(&mut Context::from_waker(waker))
}

fn read_to_end(response: HttpResponse) {
    block_on(response.read_to_end(1024)).unwrap().unwrap();
}

/// At most the limit are in flight; the others wait and are let through in the order they began
/// to wait, whatever the order they are polled in; a place is held until the body is read
/// (ARC-044).
#[test]
fn at_most_the_limit_are_in_flight_and_the_others_go_in_order() {
    covers!("ARC-044");
    let gate = Gate::new(2);
    let stand = Stand::default();
    let waker = Waker::noop();
    let mut requests: Vec<Sending<'_>> = (0..5)
        .map(|number| sending(&gate, &stand, &format!("/r/{number}")))
        .collect();
    for request in &mut requests {
        assert!(poll(request, waker).is_pending());
    }
    assert_eq!(stand.started(), [0, 1]);
    assert_eq!((gate.in_flight(), gate.waiting()), (2, 3));

    // The answer to 0 arrives, but its body is not read yet: its place is still taken.
    stand.open(0);
    let Poll::Ready(Ok(first)) = poll(&mut requests[0], waker) else {
        panic!("request 0 is answered");
    };
    for number in (2..5).rev() {
        assert!(poll(&mut requests[number], waker).is_pending());
    }
    assert_eq!(stand.started(), [0, 1]);
    // Read to its end: the next in line goes, though the last was polled first.
    read_to_end(first);
    for number in (2..5).rev() {
        assert!(poll(&mut requests[number], waker).is_pending());
    }
    assert_eq!(stand.started(), [0, 1, 2]);
    // A body dropped unread gives its place back too.
    stand.open(1);
    let Poll::Ready(Ok(second)) = poll(&mut requests[1], waker) else {
        panic!("request 1 is answered");
    };
    drop(second);
    for number in (3..5).rev() {
        assert!(poll(&mut requests[number], waker).is_pending());
    }
    assert_eq!(stand.started(), [0, 1, 2, 3]);
    for (number, request) in requests.iter_mut().enumerate().take(4).skip(2) {
        stand.open(number);
        let Poll::Ready(Ok(response)) = poll(request, waker) else {
            panic!("request {number} is answered");
        };
        read_to_end(response);
    }

    stand.open(4);
    let Poll::Ready(Ok(last)) = poll(&mut requests[4], waker) else {
        panic!("request 4 is answered");
    };
    read_to_end(last);
    assert_eq!(stand.started(), [0, 1, 2, 3, 4]);
    assert_eq!(stand.most(), 2);
    assert_eq!((gate.in_flight(), gate.waiting()), (0, 0));
}

/// A waiter that is dropped, as a cancelled command's future is, gives its place in the queue
/// up at once: the one behind it is woken and goes first; a request that fails gives its place
/// back (ARC-037, ARC-044).
#[test]
fn a_cancelled_waiter_does_not_hold_a_place() {
    covers!("ARC-044", "ARC-037");
    let gate = Gate::new(1);
    let stand = Stand::default();
    let noop = Waker::noop();
    let mut running = sending(&gate, &stand, "/fail/0");
    let mut cancelled = sending(&gate, &stand, "/r/1");
    let mut behind = sending(&gate, &stand, "/r/2");
    assert!(poll(&mut running, noop).is_pending());
    assert!(poll(&mut cancelled, noop).is_pending());
    let woken = Arc::new(Count::default());
    let behind_waker = Waker::from(Arc::clone(&woken));
    assert!(poll(&mut behind, &behind_waker).is_pending());
    assert_eq!(gate.waiting(), 2);

    drop(cancelled);
    assert_eq!(gate.waiting(), 1);
    // The place is still taken by the running request: the one behind is not woken yet.
    assert_eq!(woken.0.load(Ordering::SeqCst), 0);
    // The running request fails: its place is given back, and the one behind is woken.
    stand.open(0);
    assert!(matches!(poll(&mut running, noop), Poll::Ready(Err(_))));
    assert_eq!(gate.in_flight(), 0);
    assert_eq!(woken.0.load(Ordering::SeqCst), 1);
    assert!(poll(&mut behind, noop).is_pending());
    assert_eq!(
        stand.started(),
        [0, 2],
        "the cancelled request was never sent"
    );
    assert_eq!(gate.in_flight(), 1);

    // A waiter dropped while it is first and a place is free wakes the next one.
    let gate = Gate::new(1);
    let mut holder = sending(&gate, &stand, "/r/10");
    let mut first = sending(&gate, &stand, "/r/11");
    let mut second = sending(&gate, &stand, "/r/12");
    assert!(poll(&mut holder, noop).is_pending());
    assert!(poll(&mut first, noop).is_pending());
    let woken = Arc::new(Count::default());
    assert!(poll(&mut second, &Waker::from(Arc::clone(&woken))).is_pending());
    drop(holder);
    assert_eq!(gate.in_flight(), 0);
    drop(first);
    assert_eq!(woken.0.load(Ordering::SeqCst), 1);
    assert!(poll(&mut second, noop).is_pending());
    assert_eq!(gate.in_flight(), 1);
}

/// A change of the limit applies to the requests not yet started: raised, the waiters go at
/// once; lowered, the requests in flight keep their places and no new one starts until fewer
/// than the new limit are in flight (ARC-044).
#[test]
fn a_changed_limit_applies_to_requests_not_yet_started() {
    covers!("ARC-044");
    let gate = Gate::new(1);
    let stand = Stand::default();
    let noop = Waker::noop();
    let mut requests: Vec<Sending<'_>> = (0..4)
        .map(|number| sending(&gate, &stand, &format!("/r/{number}")))
        .collect();
    let woken = Arc::new(Count::default());
    let counting = Waker::from(Arc::clone(&woken));
    assert!(poll(&mut requests[0], noop).is_pending());
    assert!(poll(&mut requests[1], &counting).is_pending());
    assert!(poll(&mut requests[2], noop).is_pending());
    assert_eq!(stand.started(), [0]);
    gate.set_limit(3);
    assert_eq!(gate.limit(), 3);
    assert_eq!(
        woken.0.load(Ordering::SeqCst),
        1,
        "the first waiter is woken"
    );
    assert!(poll(&mut requests[1], noop).is_pending());
    assert!(poll(&mut requests[2], noop).is_pending());
    assert_eq!(stand.started(), [0, 1, 2]);
    gate.set_limit(1);
    assert_eq!(gate.in_flight(), 3, "those in flight keep their places");
    assert!(poll(&mut requests[3], noop).is_pending());
    for number in 0..2 {
        stand.open(number);
        let Poll::Ready(Ok(response)) = poll(&mut requests[number], noop) else {
            panic!("request {number} is answered");
        };
        read_to_end(response);
        assert!(poll(&mut requests[3], noop).is_pending());
    }
    assert_eq!(stand.started(), [0, 1, 2], "two are still one too many");
    stand.open(2);
    let Poll::Ready(Ok(response)) = poll(&mut requests[2], noop) else {
        panic!("request 2 is answered");
    };
    read_to_end(response);
    assert!(poll(&mut requests[3], noop).is_pending());
    assert_eq!(stand.started(), [0, 1, 2, 3]);
    // A limit of 0 is read as 1, never as "none at all".
    assert_eq!(Gate::new(0).limit(), 1);
}

/// Every request of one connection shares one gate, however many clients are built for it, and
/// the setting saved by `connections.update` is the limit of its requests not yet started
/// (ARC-044).
#[test]
fn the_requests_of_one_connection_share_one_gate_set_from_its_setting() {
    covers!("ARC-044");
    let gates = super::Gates::default();
    let id =
        firecraft_store::records::RecordId::parse("33333333-0000-4000-8000-000000000001").unwrap();
    let other =
        firecraft_store::records::RecordId::parse("33333333-0000-4000-8000-000000000002").unwrap();
    let stand = Stand::default();
    let noop = Waker::noop();
    let first = gates.of(&id, 1);
    let second = gates.of(&id, 1);
    let elsewhere = gates.of(&other, 1);
    let mut a = sending(&first, &stand, "/r/0");
    let mut b = sending(&second, &stand, "/r/1");
    let mut c = sending(&elsewhere, &stand, "/r/2");
    assert!(poll(&mut a, noop).is_pending());
    assert!(poll(&mut b, noop).is_pending());
    assert!(poll(&mut c, noop).is_pending());
    assert_eq!(stand.started(), [0, 2], "one connection's limit is its own");
    gates.set_limit(&id, 2);
    assert_eq!(first.limit(), 2);
    assert!(poll(&mut b, noop).is_pending());
    assert_eq!(stand.started(), [0, 2, 1]);
}

// ----- ARC-052: the start deadline of a change, through the gate and the token client --------

/// A door the token source waits at.
#[derive(Default)]
struct Door {
    open: std::sync::atomic::AtomicBool,
    wakers: Mutex<Vec<Waker>>,
}

impl Door {
    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
    }

    fn open(&self) {
        self.open.store(true, Ordering::SeqCst);
        for waker in std::mem::take(&mut *self.wakers.lock().unwrap()) {
            waker.wake();
        }
    }
}

/// A service account's tokens, each obtained once the door is open.
struct Held {
    door: Arc<Door>,
    clock: firecraft_ports::fakes::FakeClock,
}

impl firecraft_auth::source::TokenSource for Held {
    fn renewal(&self) -> firecraft_auth::cache::Renewal {
        firecraft_auth::cache::Renewal::TokenEndpoint
    }

    fn kind(&self) -> firecraft_auth::token_info::CredentialKind {
        firecraft_auth::token_info::CredentialKind::ServiceAccountKey
    }

    fn obtain(
        &self,
        _scopes: firecraft_auth::ScopeSet,
    ) -> BoxFuture<
        '_,
        Result<firecraft_auth::source::Obtained, firecraft_auth::cache::RenewalFailure>,
    > {
        Box::pin(async move {
            std::future::poll_fn(|context| {
                if self.door.open.load(Ordering::SeqCst) {
                    return Poll::Ready(());
                }
                self.door
                    .wakers
                    .lock()
                    .unwrap()
                    .push(context.waker().clone());
                Poll::Pending
            })
            .await;
            let token = firecraft_auth::AccessToken::from_secret(
                firecraft_model::SecretBytes::new(b"synthetic-token".to_vec()),
            )
            .unwrap();
            Ok(firecraft_auth::source::Obtained::token(
                firecraft_auth::cache::Renewed {
                    token,
                    deadline: firecraft_ports::Clock::monotonic(&self.clock)
                        .saturating_add(std::time::Duration::from_secs(3600)),
                },
            ))
        })
    }
}

/// A connection's client as the engine builds it: its gate, the token driver with a source
/// that waits at `door`, and the fake HTTP client behind them.
struct Connection {
    clock: firecraft_ports::fakes::FakeClock,
    spawner: firecraft_ports::fakes::FakeSpawner,
    http: Arc<firecraft_ports::fakes::FakeHttpClient>,
    door: Arc<Door>,
    random: firecraft_ports::fakes::FakeRandom,
    joined: super::super::join::Joined,
}

fn connection(gate: &Gate) -> Connection {
    use firecraft_ports::fakes::{FakeClock, FakeHttpClient, FakeSpawner};
    let clock = FakeClock::default();
    let spawner = FakeSpawner::new();
    let driver = firecraft_auth::driver::TokenDriver::new(
        Arc::new(clock.clone()),
        Arc::new(spawner.clone()),
        firecraft_ports::EgressPolicy::fixed(),
    );
    let id =
        firecraft_store::records::RecordId::parse("33333333-0000-4000-8000-000000000003").unwrap();
    let door = Arc::new(Door::default());
    driver.add(
        id.clone(),
        Arc::new(Held {
            door: Arc::clone(&door),
            clock: clock.clone(),
        }),
    );
    let http = Arc::new(FakeHttpClient::default());
    let joined = super::super::join::Joined {
        driver,
        http: Arc::clone(&http) as Arc<dyn HttpClient>,
        connection: id,
        access: firecraft_auth::Access::ReadWrite,
        quota: super::super::join::Quota::Project(String::from("demo-project")),
        gate: gate.clone(),
        uses: None,
        scope: firecraft_ports::ResourceScope::project("demo-project"),
    };
    Connection {
        clock,
        spawner,
        http,
        door,
        random: firecraft_ports::fakes::FakeRandom::with_seed(5),
        joined,
    }
}

/// Runs `future`, letting the spawner's tasks run and moving the clock to its nearest sleep
/// whenever nothing else can happen, at most `advances` times; `None` when it still waits.
fn run_for<F: Future>(on: &Connection, future: Pin<&mut F>, advances: usize) -> Option<F::Output> {
    let mut future = future;
    let mut advanced = 0;
    loop {
        let count = Arc::new(Count::default());
        let waker = Waker::from(Arc::clone(&count));
        if let Poll::Ready(output) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return Some(output);
        }
        let ran = on.spawner.run_until_stalled();
        if ran > 0 || count.0.load(Ordering::SeqCst) > 0 {
            continue;
        }
        let nearest = on.clock.nearest_sleeper()?;
        if advanced == advances {
            return None;
        }
        advanced += 1;
        on.clock.advance(nearest);
    }
}

fn no_progress(_: &firecraft_clients::RetryWait) {}

fn not_cancelled() -> bool {
    false
}

fn retrier(on: &Connection) -> firecraft_clients::Retrier<'_> {
    firecraft_clients::Retrier {
        http: &on.joined,
        clock: &on.clock,
        random: &on.random,
        attempts: firecraft_clients::RetryAttempts::DEFAULT,
        cancellation: &not_cancelled,
        progress: &no_progress,
    }
}

const DATABASES: firecraft_clients::Request = firecraft_clients::Request::FirestoreDatabases;

fn change(on: &Connection) -> firecraft_clients::Change {
    firecraft_clients::Change {
        idempotence: firecraft_clients::Idempotence::Idempotent,
        start_by: firecraft_ports::Clock::monotonic(&on.clock)
            .saturating_add(std::time::Duration::from_secs(30)),
    }
}

fn expect_start_deadline(
    on: &Connection,
    ended: Result<firecraft_clients::Answered, firecraft_clients::Failure>,
) {
    let failure = ended.unwrap_err();
    let error = failure.error();
    assert_eq!(error.category(), Category::Network);
    assert_eq!(error.code().as_str(), "network.start_deadline");
    assert_eq!(
        error
            .fact("waited_ms")
            .map(|value| value.to_string())
            .as_deref(),
        Some("30000")
    );
    assert!(!failure.outcome_unknown());
    assert!(on.http.sent().is_empty(), "nothing was sent");
}

/// A change still waiting for its place in the connection's gate at its deadline is not sent,
/// fails with `network.start_deadline`, and leaves the queue; the request ahead of it is not
/// disturbed.
#[test]
fn a_change_waiting_in_the_gate_at_its_start_deadline_is_not_sent() {
    covers!("ARC-052", "ARC-044");
    let gate = Gate::new(1);
    let on = connection(&gate);
    on.door.open();
    // The one place is held by a request whose answer has not come.
    let stand = Stand::default();
    let mut ahead = sending(&gate, &stand, "/r/0");
    assert!(poll(&mut ahead, Waker::noop()).is_pending());
    assert_eq!(gate.in_flight(), 1);
    let runner = retrier(&on);
    let mut write =
        std::pin::pin!(runner.change(DATABASES, request(DATABASE_PATH), 1024, change(&on)));
    assert!(run_for(&on, write.as_mut(), 0).is_none());
    assert_eq!(gate.waiting(), 1);
    // The runner looks at the cancellation every half second: sixty looks to the deadline.
    let ended = run_for(&on, write.as_mut(), 100).unwrap();
    expect_start_deadline(&on, ended);
    assert_eq!(gate.waiting(), 0, "it left the queue");
    // The request ahead goes on and gives its place back.
    stand.open(0);
    let Poll::Ready(Ok(response)) = poll(&mut ahead, Waker::noop()) else {
        panic!("the request ahead is answered");
    };
    read_to_end(response);
    assert_eq!(gate.in_flight(), 0);
    assert!(on.http.sent().is_empty());
}

/// A change still waiting for its token at its deadline is not sent and fails with
/// `network.start_deadline`; the renewal goes on, and when it ends nothing is sent.
#[test]
fn a_change_waiting_for_its_token_at_its_start_deadline_is_not_sent() {
    covers!("ARC-052", "CON-050");
    let gate = Gate::new(8);
    let on = connection(&gate);
    let runner = retrier(&on);
    let mut write =
        std::pin::pin!(runner.change(DATABASES, request(DATABASE_PATH), 1024, change(&on)));
    assert!(run_for(&on, write.as_mut(), 0).is_none());
    assert_eq!(
        gate.in_flight(),
        1,
        "it holds its place while it waits for the token"
    );
    // The runner looks at the cancellation every half second: sixty looks to the deadline.
    let ended = run_for(&on, write.as_mut(), 100).unwrap();
    expect_start_deadline(&on, ended);
    assert_eq!(gate.in_flight(), 0, "its place is given back");
    on.door.open();
    on.spawner.run_until_stalled();
    assert!(on.http.sent().is_empty());
}

/// A read waits for its place and its token as long as it takes: none of the limits of a change
/// applies to it.
#[test]
fn a_read_waiting_for_its_token_is_given_no_deadline() {
    covers!("ARC-052", "CON-050");
    let gate = Gate::new(8);
    let on = connection(&gate);
    on.http
        .respond(firecraft_ports::fakes::ScriptedResponse::new(200).with_chunk("{}"));
    let runner = retrier(&on);
    let mut read = std::pin::pin!(runner.read(DATABASES, request(DATABASE_PATH), 1024));
    assert!(run_for(&on, read.as_mut(), 10).is_none());
    // Nothing on the clock but the next look at the cancellation.
    assert_eq!(on.clock.sleepers(), 1);
    assert!(on.clock.nearest_sleeper() <= Some(firecraft_clients::retry::WAIT_SLICE));
    on.clock.advance(std::time::Duration::from_secs(600));
    on.door.open();
    let answered = run_for(&on, read.as_mut(), 0).unwrap().unwrap();
    assert_eq!(answered.status, 200);
    assert_eq!(on.http.sent().len(), 1);
}

// ----- ARC-052: the limits of a change, through the real token client -----------------------

/// What the timed service does with one send.
enum Timed {
    /// After this long, answers with this status, these headers and an empty body.
    Answer(std::time::Duration, u16, Vec<(&'static str, &'static str)>),
    /// After this long, answers with this status and a body that never ends, or that gives one
    /// byte every so often and never ends either.
    Dribbling(std::time::Duration, u16, Option<std::time::Duration>),
    /// Never answers.
    Hang,
}

/// A service whose answers take time on the fake clock; it admits each send as the adapters do.
struct TimedService {
    clock: firecraft_ports::fakes::FakeClock,
    steps: Mutex<std::collections::VecDeque<Timed>>,
    sent: Mutex<Vec<firecraft_model::MonotonicTime>>,
}

impl TimedService {
    fn new(on: &Connection, steps: Vec<Timed>) -> Arc<Self> {
        Arc::new(Self {
            clock: on.clock.clone(),
            steps: Mutex::new(steps.into()),
            sent: Mutex::new(Vec::new()),
        })
    }

    fn sent(&self) -> Vec<firecraft_model::MonotonicTime> {
        self.sent.lock().unwrap().clone()
    }
}

struct Dribble {
    clock: firecraft_ports::fakes::FakeClock,
    every: Option<std::time::Duration>,
}

impl BodyStream for Dribble {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        match self.every {
            None => Box::pin(std::future::pending()),
            Some(every) => {
                let sleep = firecraft_ports::Clock::sleep(&self.clock, every);
                Box::pin(async move {
                    sleep.await;
                    Ok(Some(b"x".to_vec()))
                })
            }
        }
    }
}

struct Nothing;

impl BodyStream for Nothing {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async { Ok(None) })
    }
}

impl HttpClient for TimedService {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            firecraft_ports::http::admit(&firecraft_ports::EgressPolicy::fixed(), &request)?;
            self.sent
                .lock()
                .unwrap()
                .push(firecraft_ports::Clock::monotonic(&self.clock));
            let step = self.steps.lock().unwrap().pop_front();
            let headers = |list: Vec<(&str, &str)>| {
                list.into_iter()
                    .map(|(name, value)| firecraft_ports::Header::new(name, value).unwrap())
                    .collect()
            };
            match step {
                Some(Timed::Answer(after, status, list)) => {
                    firecraft_ports::Clock::sleep(&self.clock, after).await;
                    Ok(HttpResponse {
                        status,
                        headers: headers(list),
                        body: Box::new(Nothing),
                    })
                }
                Some(Timed::Dribbling(after, status, every)) => {
                    firecraft_ports::Clock::sleep(&self.clock, after).await;
                    Ok(HttpResponse {
                        status,
                        headers: Vec::new(),
                        body: Box::new(Dribble {
                            clock: self.clock.clone(),
                            every,
                        }),
                    })
                }
                Some(Timed::Hang) | None => std::future::pending().await,
            }
        })
    }
}

/// The connection's client of `on`, over `service` instead of its fake HTTP client.
fn over(on: &Connection, service: Arc<TimedService>) -> super::super::join::Joined {
    super::super::join::Joined {
        driver: on.joined.driver.clone(),
        http: service as Arc<dyn HttpClient>,
        connection: on.joined.connection.clone(),
        access: firecraft_auth::Access::ReadWrite,
        quota: super::super::join::Quota::Project(String::from("demo-project")),
        gate: on.joined.gate.clone(),
        uses: None,
        scope: firecraft_ports::ResourceScope::project("demo-project"),
    }
}

fn retrier_over<'a>(
    on: &'a Connection,
    joined: &'a super::super::join::Joined,
) -> firecraft_clients::Retrier<'a> {
    firecraft_clients::Retrier {
        http: joined,
        clock: &on.clock,
        random: &on.random,
        attempts: firecraft_clients::RetryAttempts::DEFAULT,
        cancellation: &not_cancelled,
        progress: &no_progress,
    }
}

fn not_idempotent(on: &Connection) -> firecraft_clients::Change {
    firecraft_clients::Change {
        idempotence: firecraft_clients::Idempotence::NotIdempotent,
        ..change(on)
    }
}

fn since(on: &Connection, start: firecraft_model::MonotonicTime) -> std::time::Duration {
    firecraft_ports::Clock::monotonic(&on.clock).saturating_duration_since(start)
}

/// A rejection whose body never ends, or trickles a byte every ten seconds, does not keep a
/// change running: the attempt ends by its sixty seconds, and the answer is the rejection, which
/// wrote nothing, not an attempt abandoned with its outcome unknown.
#[test]
fn a_rejection_whose_body_stalls_ends_the_attempt_of_a_change_by_its_sixty_seconds() {
    covers!("ARC-052", "CON-052");
    for every in [None, Some(std::time::Duration::from_secs(10))] {
        let gate = Gate::new(8);
        let on = connection(&gate);
        on.door.open();
        let service = TimedService::new(
            &on,
            vec![Timed::Dribbling(
                std::time::Duration::from_secs(1),
                401,
                every,
            )],
        );
        let joined = over(&on, Arc::clone(&service));
        let runner = retrier_over(&on, &joined);
        let start = firecraft_ports::Clock::monotonic(&on.clock);
        let mut write = std::pin::pin!(runner.change(
            DATABASES,
            request(DATABASE_PATH),
            1024,
            not_idempotent(&on)
        ));
        // The first token comes, the change leaves; the renewal after the rejection waits.
        assert!(run_for(&on, write.as_mut(), 0).is_none());
        on.door.close();
        assert_eq!(service.sent().len(), 1);
        let failure = run_for(&on, write.as_mut(), 1000)
            .expect("the change ends")
            .unwrap_err();
        assert_eq!(since(&on, start), std::time::Duration::from_secs(60));
        assert_eq!(failure.error().category(), Category::Auth, "{every:?}");
        assert!(!failure.outcome_unknown(), "the rejection wrote nothing");
        assert_eq!(service.sent().len(), 1);
    }
}

/// A redirect hop is part of its attempt: the sixty seconds of the attempt run from the first
/// send, not from the hop.
#[test]
fn a_redirect_hop_through_the_token_client_does_not_restart_the_sixty_seconds() {
    covers!("ARC-052");
    let gate = Gate::new(8);
    let on = connection(&gate);
    on.door.open();
    let service = TimedService::new(
        &on,
        vec![
            Timed::Answer(
                std::time::Duration::from_secs(50),
                307,
                vec![(
                    "location",
                    "https://firestore.googleapis.com/v1/projects/demo-project/databases/y",
                )],
            ),
            Timed::Hang,
        ],
    );
    let joined = over(&on, Arc::clone(&service));
    let runner = retrier_over(&on, &joined);
    let start = firecraft_ports::Clock::monotonic(&on.clock);
    let mut write =
        std::pin::pin!(runner.change(DATABASES, request(DATABASE_PATH), 1024, not_idempotent(&on)));
    let failure = run_for(&on, write.as_mut(), 1000)
        .expect("the change ends")
        .unwrap_err();
    assert_eq!(service.sent().len(), 2, "the hop was followed");
    assert_eq!(
        failure.error().code(),
        firecraft_clients::retry::ATTEMPT_ABANDONED
    );
    assert!(failure.outcome_unknown());
    assert_eq!(since(&on, start), std::time::Duration::from_secs(60));
}

/// A change first polled after its deadline, its gate free and its token at hand, is not sent.
#[test]
fn a_change_first_polled_after_its_start_deadline_is_not_sent_through_the_gate() {
    covers!("ARC-052", "ARC-044");
    let gate = Gate::new(8);
    let on = connection(&gate);
    on.door.open();
    let service = TimedService::new(
        &on,
        vec![Timed::Answer(std::time::Duration::ZERO, 200, Vec::new())],
    );
    let joined = over(&on, Arc::clone(&service));
    let runner = retrier_over(&on, &joined);
    let change = change(&on);
    on.clock.advance(std::time::Duration::from_secs(31));
    let mut write = std::pin::pin!(runner.change(DATABASES, request(DATABASE_PATH), 1024, change));
    let failure = run_for(&on, write.as_mut(), 10).unwrap().unwrap_err();
    assert_eq!(
        failure.error().code(),
        firecraft_clients::retry::START_DEADLINE
    );
    assert!(service.sent().is_empty());
    assert_eq!(gate.in_flight(), 0);
}

/// The renewal after a rejection ends in time, but the change is polled again only 65 seconds
/// after it was first sent: the retry is not sent, and the answer is the rejection.
#[test]
fn the_retry_after_a_renewal_polled_after_the_cutoff_is_not_sent() {
    covers!("ARC-052", "CON-052");
    let gate = Gate::new(8);
    let on = connection(&gate);
    on.door.open();
    let service = TimedService::new(
        &on,
        vec![
            Timed::Answer(std::time::Duration::ZERO, 401, Vec::new()),
            Timed::Answer(std::time::Duration::ZERO, 200, Vec::new()),
        ],
    );
    let joined = over(&on, Arc::clone(&service));
    let runner = retrier_over(&on, &joined);
    let mut write =
        std::pin::pin!(runner.change(DATABASES, request(DATABASE_PATH), 1024, not_idempotent(&on)));
    // The first token.
    assert!(
        write
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    on.spawner.run_until_stalled();
    on.door.close();
    // Sent and rejected; the renewal waits.
    assert!(run_for(&on, write.as_mut(), 0).is_none());
    assert_eq!(service.sent().len(), 1);
    // The renewal ends; the change is next polled 65 seconds after its first send.
    on.door.open();
    on.spawner.run_until_stalled();
    on.clock.advance(std::time::Duration::from_secs(65));
    let Poll::Ready(ended) = write.as_mut().poll(&mut Context::from_waker(Waker::noop())) else {
        panic!("the change ends at once");
    };
    let failure = ended.unwrap_err();
    assert_eq!(failure.error().category(), Category::Auth);
    assert!(!failure.outcome_unknown());
    assert_eq!(service.sent().len(), 1, "the retry was not sent");
}
