//! The sign-in sequence over the ports' fakes and a scripted browser: every outcome, the count
//! of unexpected requests, and what reaches the token endpoint.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use firecraft_model::{Category, Error, UtcTime, error_code};
use firecraft_ports::fakes::{FakeClock, FakeHttpClient, FakeRandom, ScriptedResponse};
use firecraft_ports::{
    BoxFuture, Clock, LocalListener, LoopbackListener, LoopbackStream, Opener, Url,
};
use firecraft_testkit::covers;

use super::{
    HeldAccount, RefreshOutcome, SIGN_IN_WAIT, SignInFailureKind, SignInGate, SignInMode,
    SignInPorts, SignInRequest, SignedIn, sign_in,
};
use crate::google::account::{AccountStanding, HeldGrant, HeldGrantDecision};
use crate::google::client::OAuthClient;
use crate::google::exchange::tests::{answer, full_answer, id_token, payload};
use crate::google::exchange::{ExchangeFailure, Subject};
use crate::google::scopes::{GrantedScopes, ServiceSelection};
use crate::test_support::{run, run_advancing, secret};

const SUB: &str = "10769150350006150715113082367";

/// What the test's side of one connection does.
#[derive(Clone)]
enum Peer {
    /// Sends these bytes, then closes its side.
    Sends(Vec<u8>),
    /// Sends nothing and never closes.
    Silent,
    /// Sends these bytes after this time, which passes on the clock while it is read.
    After(FakeClock, Duration, Vec<u8>),
    /// Sends these bytes at once, and takes this time on the clock to read its page.
    SlowPage(FakeClock, Duration, Vec<u8>),
}

#[derive(Clone)]
struct Connection {
    peer: Peer,
    written: Arc<Mutex<Vec<u8>>>,
}

impl LoopbackStream for Connection {
    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        if let Peer::After(clock, late, bytes) = &mut self.peer {
            clock.advance(*late);
            self.peer = Peer::Sends(std::mem::take(bytes));
        }
        match &mut self.peer {
            Peer::After(..) => panic!("it sends by now"),
            Peer::Silent => Box::pin(std::future::pending()),
            Peer::Sends(bytes) | Peer::SlowPage(_, _, bytes) => {
                let rest = bytes.split_off(max.min(bytes.len()));
                let chunk = std::mem::replace(bytes, rest);
                Box::pin(async move { Ok((!chunk.is_empty()).then_some(chunk)) })
            }
        }
    }

    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
        if let Peer::SlowPage(clock, takes, _) = &self.peer {
            clock.advance(*takes);
        }
        self.written.lock().unwrap().extend_from_slice(&bytes);
        Box::pin(async { Ok(()) })
    }
}

/// Connections the browser made, waiting to be accepted; `accept` waits when there are none.
#[derive(Clone, Default)]
struct Queue {
    pending: Arc<Mutex<VecDeque<Connection>>>,
    bound: Arc<Mutex<u32>>,
    dropped: Arc<Mutex<u32>>,
    /// Every page the connections were answered with.
    written: Arc<Mutex<Vec<u8>>>,
}

struct Bound(Queue);

impl LoopbackListener for Bound {
    fn port(&self) -> u16 {
        52_000
    }

    fn accept(&mut self) -> BoxFuture<'_, Result<Box<dyn LoopbackStream>, Error>> {
        let next = self.0.pending.lock().unwrap().pop_front();
        match next {
            Some(connection) => Box::pin(async move { Ok(Box::new(connection) as Box<_>) }),
            None => Box::pin(std::future::pending()),
        }
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        let mut dropped = self.0.dropped.lock().unwrap();
        *dropped = dropped.saturating_add(1);
    }
}

impl LocalListener for Queue {
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>> {
        let mut bound = self.bound.lock().unwrap();
        *bound = bound.saturating_add(1);
        drop(bound);
        let bound = Bound(self.clone());
        Box::pin(async move { Ok(Box::new(bound) as Box<dyn LoopbackListener>) })
    }
}

/// What the scripted browser sends once FireCraft opens Google's page: requests built from the
/// `state` of the address.
type Script = Box<dyn Fn(&str) -> Vec<Peer> + Send + Sync>;

struct Browser {
    queue: Queue,
    script: Script,
    opened: Arc<Mutex<Vec<Url>>>,
    fails: bool,
}

impl Opener for Browser {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        if self.fails {
            return Box::pin(async {
                Err(Error::new(
                    Category::Unsupported,
                    error_code!("test.no_browser"),
                ))
            });
        }
        self.opened.lock().unwrap().push(url.clone());
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        let mut pending = self.queue.pending.lock().unwrap();
        for peer in (self.script)(&state) {
            pending.push_back(Connection {
                peer,
                written: Arc::clone(&self.queue.written),
            });
        }
        drop(pending);
        Box::pin(async { Ok(()) })
    }
}

fn get(query: &str) -> Peer {
    Peer::Sends(
        format!("GET /?{query} HTTP/1.1\r\nHost: 127.0.0.1:52000\r\nAccept: */*\r\n\r\n")
            .into_bytes(),
    )
}

fn client() -> OAuthClient {
    OAuthClient::typed(
        String::from("Mine"),
        "3-example.apps.googleusercontent.invalid",
        secret("made-up-client-secret"),
    )
    .unwrap()
}

struct Rig {
    queue: Queue,
    browser: Browser,
    http: FakeHttpClient,
    clock: FakeClock,
    random: FakeRandom,
    gate: SignInGate,
}

impl Rig {
    fn new(script: impl Fn(&str) -> Vec<Peer> + Send + Sync + 'static) -> Self {
        let queue = Queue::default();
        Self {
            browser: Browser {
                queue: queue.clone(),
                script: Box::new(script),
                opened: Arc::default(),
                fails: false,
            },
            queue,
            http: FakeHttpClient::default(),
            clock: FakeClock::new(UtcTime::from_millis_since_epoch(1_800_000_000_000)),
            random: FakeRandom::with_seed(7),
            gate: SignInGate::new(),
        }
    }

    fn answer_with(&self, status: u16, body: &str) {
        self.http
            .respond(ScriptedResponse::new(status).with_chunk(body.as_bytes().to_vec()));
    }

    fn run(&self, mode: SignInMode, held: &[HeldGrant]) -> Result<SignedIn, super::SignInFailure> {
        let client = client();
        let ports = SignInPorts {
            listener: &self.queue,
            opener: &self.browser,
            http: &self.http,
            clock: &self.clock,
            random: &self.random,
        };
        let request = SignInRequest {
            client: &client,
            scopes: ServiceSelection::projects_only().requested(),
            mode,
            held,
        };
        // Virtual time: when the sign-in has nothing else to do, the clock moves on to its wait's
        // deadline.
        run_advancing(&self.clock, sign_in(ports, request, self.gate.begin()))
    }

    fn listener_closed(&self) -> bool {
        *self.queue.bound.lock().unwrap() == *self.queue.dropped.lock().unwrap()
    }
}

fn first() -> SignInMode {
    SignInMode::First
}

#[test]
fn a_sign_in_ends_with_the_account_its_tokens_and_a_closed_listener() {
    covers!("CON-080", "CON-131", "CON-132", "SEC-127");
    let rig = Rig::new(|state| vec![get(&format!("state={state}&code=4%2Fmade-up&scope=x"))]);
    rig.answer_with(200, &full_answer(SUB));
    let signed_in = rig.run(first(), &[]).unwrap();
    assert_eq!(signed_in.account.sub().stored_form(), SUB);
    assert!(matches!(signed_in.refresh, RefreshOutcome::New(_)));
    assert_eq!(signed_in.standing, AccountStanding::New);
    assert_eq!(signed_in.unexpected_requests, 0);
    assert!(rig.listener_closed());
    // The browser got the success page.
    let sent = rig.http.sent();
    assert_eq!(sent.len(), 1);
    let body = std::str::from_utf8(sent[0].body()).unwrap();
    assert!(
        body.starts_with("code=4%2Fmade-up&code_verifier="),
        "{body}"
    );
    assert!(body.contains("&redirect_uri=http%3A%2F%2F127.0.0.1%3A52000&"));
    assert_eq!(sent[0].url().query(), None);
}

#[test]
fn hostile_requests_first_are_answered_with_the_failure_page_counted_and_change_nothing() {
    covers!("SEC-127", "CON-080");
    let rig = Rig::new(|state| {
        vec![
            get("state=another&code=stolen"),
            get("code=no-state"),
            get(&format!("state={state}&state={state}&code=twice")),
            Peer::Sends(
                format!("POST /?state={state}&code=x HTTP/1.1\r\nHost: 127.0.0.1:52000\r\n\r\n")
                    .into_bytes(),
            ),
            Peer::Sends(
                format!("GET /?state={state}&code=x HTTP/1.1\r\nHost: localhost:52000\r\n\r\n")
                    .into_bytes(),
            ),
            Peer::Sends(
                format!("GET /cb?state={state}&code=x HTTP/1.1\r\nHost: 127.0.0.1:52000\r\n\r\n")
                    .into_bytes(),
            ),
            get("nothing=named"),
            Peer::Silent,
            Peer::Sends(vec![b'a'; 9000]),
            get(&format!("state={state}&code=4%2Fmade-up")),
        ]
    });
    rig.answer_with(200, &full_answer(SUB));
    let signed_in = rig.run(first(), &[]).unwrap();
    // Three named `state`, `code` or `error` without matching; the wrong method, host and path,
    // the request naming nothing, the silent connection and the oversized one are not counted.
    assert_eq!(signed_in.unexpected_requests, 3);
    assert_eq!(rig.http.sent().len(), 1);
    assert!(rig.listener_closed());
}

/// The query a browser sends back, made from the state of the sign-in.
type QueryOf = Box<dyn Fn(&str) -> String + Send + Sync>;

#[test]
fn a_refusal_a_google_error_and_an_unusable_answer_exchange_nothing() {
    covers!("CON-080", "SEC-127", "SEC-128");
    let cases: Vec<(QueryOf, SignInFailureKind)> = vec![
        (
            Box::new(|state| format!("state={state}&error=access_denied&error_description=x")),
            SignInFailureKind::RefusedByUser,
        ),
        (
            Box::new(|state| format!("error=server_error%E2%80%AE&state={state}")),
            SignInFailureKind::GoogleError(firecraft_model::OutsideText::clean(
                "server_error\u{202E}",
            )),
        ),
        (
            Box::new(|state| format!("state={state}&code=a&error=access_denied")),
            SignInFailureKind::UnusableAnswer,
        ),
    ];
    for (query, expected) in cases {
        let rig = Rig::new(move |state| vec![get("state=other&code=1"), get(&query(state))]);
        let failure = rig.run(first(), &[]).unwrap_err();
        assert_eq!(failure.kind, expected);
        assert_eq!(failure.unexpected_requests, 1);
        assert!(rig.http.sent().is_empty());
        assert!(rig.listener_closed());
    }
}

#[test]
fn nothing_within_five_minutes_times_out_by_the_clock() {
    covers!("CON-080", "SEC-127");
    let rig = Rig::new(|_| vec![get("state=other&code=1"), Peer::Silent]);
    let started = rig.clock.monotonic();
    let failure = rig.run(first(), &[]).unwrap_err();
    assert_eq!(failure.kind, SignInFailureKind::TimedOut);
    assert_eq!(failure.unexpected_requests, 1);
    assert_eq!(
        rig.clock.monotonic().saturating_duration_since(started),
        SIGN_IN_WAIT
    );
    assert!(rig.http.sent().is_empty());
    assert!(rig.listener_closed());
}

/// A listener that always has the next connection ready, one a second, as a program on this
/// computer that never stops connecting makes it. It fails after an hour of them, so that a wait
/// that they keep going ends too.
struct Flood {
    clock: FakeClock,
    left: u32,
    queue: Queue,
}

impl LoopbackListener for Flood {
    fn port(&self) -> u16 {
        52_000
    }

    fn accept(&mut self) -> BoxFuture<'_, Result<Box<dyn LoopbackStream>, Error>> {
        self.clock.advance(Duration::from_secs(1));
        let left = self.left.checked_sub(1);
        self.left = left.unwrap_or_default();
        let connection = Connection {
            peer: get("state=other&code=1"),
            written: Arc::clone(&self.queue.written),
        };
        Box::pin(async move {
            match left {
                Some(_) => Ok(Box::new(connection) as Box<dyn LoopbackStream>),
                None => Err(Error::new(
                    Category::Network,
                    error_code!("test.flood_over"),
                )),
            }
        })
    }
}

impl Drop for Flood {
    fn drop(&mut self) {
        let mut dropped = self.queue.dropped.lock().unwrap();
        *dropped = dropped.saturating_add(1);
    }
}

struct Flooded(FakeClock, Queue);

impl LocalListener for Flooded {
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>> {
        let mut bound = self.1.bound.lock().unwrap();
        *bound = bound.saturating_add(1);
        drop(bound);
        let flood = Flood {
            clock: self.0.clone(),
            left: 3600,
            queue: self.1.clone(),
        };
        Box::pin(async move { Ok(Box::new(flood) as Box<dyn LoopbackListener>) })
    }
}

/// The listener closes after five minutes in any case (SEC-127): connections that are always ready
/// do not keep it open, though nothing ever waits for the timer.
#[test]
fn connections_without_end_do_not_keep_the_listener_open() {
    covers!("SEC-127", "CON-080");
    assert_eq!(SIGN_IN_WAIT, Duration::from_secs(300));
    let rig = Rig::new(|_| Vec::new());
    let client = client();
    let flooded = Flooded(rig.clock.clone(), rig.queue.clone());
    let ports = SignInPorts {
        listener: &flooded,
        opener: &rig.browser,
        http: &rig.http,
        clock: &rig.clock,
        random: &rig.random,
    };
    let request = SignInRequest {
        client: &client,
        scopes: ServiceSelection::projects_only().requested(),
        mode: first(),
        held: &[],
    };
    let started = rig.clock.monotonic();
    let ended = run_advancing(&rig.clock, sign_in(ports, request, rig.gate.begin()));
    assert_eq!(ended.unwrap_err().kind, SignInFailureKind::TimedOut);
    let waited = rig.clock.monotonic().saturating_duration_since(started);
    assert!(waited <= Duration::from_secs(302), "{waited:?}");
    assert!(rig.listener_closed());
    assert!(rig.http.sent().is_empty());
}

/// An answer that is read when the five minutes are over, as when the device slept, is not taken:
/// nothing is exchanged, and the browser gets no page that says it worked (CON-080, SEC-127).
#[test]
fn an_answer_after_five_minutes_is_not_taken() {
    covers!("CON-080", "SEC-127");
    for (after, taken) in [(299, true), (300, false), (3600, false)] {
        let mut rig = Rig::new(|_| Vec::new());
        let clock = rig.clock.clone();
        rig.browser.script = Box::new(move |state| {
            let Peer::Sends(answer) = get(&format!("state={state}&code=4%2Fmade-up")) else {
                panic!("a request is sent");
            };
            let after = Duration::from_secs(after);
            vec![Peer::After(clock.clone(), after, answer)]
        });
        rig.answer_with(200, &full_answer(SUB));
        let ended = rig.run(first(), &[]);
        let answered = !rig.queue.written.lock().unwrap().is_empty();
        assert_eq!(answered, taken, "{after}");
        assert_eq!(rig.http.sent().len(), usize::from(taken), "{after}");
        assert!(rig.listener_closed(), "{after}");
        match ended {
            Ok(_) => assert!(taken, "{after}"),
            Err(failure) => {
                assert!(!taken, "{after}");
                assert_eq!(failure.kind, SignInFailureKind::TimedOut, "{after}");
            }
        }
    }
}

/// An answer that came in time is taken though the five minutes end while its page is written: the
/// browser was told that it worked (CON-080, SEC-127).
#[test]
fn an_answer_whose_page_ends_after_five_minutes_is_taken() {
    covers!("CON-080", "SEC-127");
    let mut rig = Rig::new(|_| Vec::new());
    let clock = rig.clock.clone();
    rig.browser.script = Box::new(move |state| {
        let Peer::Sends(answer) = get(&format!("state={state}&code=4%2Fmade-up")) else {
            panic!("a request is sent");
        };
        vec![Peer::SlowPage(clock.clone(), SIGN_IN_WAIT, answer)]
    });
    rig.answer_with(200, &full_answer(SUB));
    rig.run(first(), &[]).unwrap();
    assert!(!rig.queue.written.lock().unwrap().is_empty());
    assert!(rig.listener_closed());
}

#[test]
fn a_browser_that_cannot_be_opened_ends_the_sign_in_and_closes_the_listener() {
    covers!("CON-080");
    let mut rig = Rig::new(|_| Vec::new());
    rig.browser.fails = true;
    let failure = rig.run(first(), &[]).unwrap_err();
    assert_eq!(failure.kind, SignInFailureKind::BrowserNotOpened);
    let shown = format!("{failure:?} {}", failure.to_error());
    assert!(!shown.contains("accounts.google.com"), "{shown}");
    assert!(!shown.contains("state"), "{shown}");
    assert!(rig.listener_closed());
}

#[test]
fn beginning_another_sign_in_or_cancelling_ends_the_wait() {
    covers!("CON-080", "ARC-037");
    let rig = Rig::new(|_| vec![Peer::Silent]);
    let ticket = rig.gate.begin();
    let _next = rig.gate.begin();
    let client = client();
    // The clock is never advanced: only the gate can end this wait.
    let ports = SignInPorts {
        listener: &rig.queue,
        opener: &rig.browser,
        http: &rig.http,
        clock: &rig.clock,
        random: &rig.random,
    };
    let request = |mode| SignInRequest {
        client: &client,
        scopes: ServiceSelection::projects_only().requested(),
        mode,
        held: &[],
    };
    let failure = run(sign_in(ports, request(first()), ticket)).unwrap_err();
    assert_eq!(failure.kind, SignInFailureKind::Cancelled);
    // Cancelled while it waits.
    let gate = rig.gate.clone();
    let ticket = gate.begin();
    let mut waiting = Box::pin(sign_in(ports, request(first()), ticket));
    let waker = std::task::Waker::noop();
    let mut context = Context::from_waker(waker);
    assert!(waiting.as_mut().poll(&mut context).is_pending());
    assert_eq!(*rig.queue.bound.lock().unwrap(), 1);
    gate.cancel();
    let Poll::Ready(Err(failure)) = waiting.as_mut().poll(&mut context) else {
        panic!("the cancelled sign-in went on waiting");
    };
    assert_eq!(failure.kind, SignInFailureKind::Cancelled);
    drop(waiting);
    assert!(rig.listener_closed());
}

/// An opener that takes the address and never answers, as the system's opener does while it
/// asks the user which program opens it.
struct HeldOpener;

impl Opener for HeldOpener {
    fn open_url(&self, _url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(std::future::pending())
    }
}

/// A sign-in whose address the opener still holds ends as cancelled, and closes its listener at
/// once, when another sign-in begins: two listeners are never bound while the opener waits.
#[test]
fn another_sign_in_ends_one_whose_opener_has_not_answered() {
    covers!("CON-080");
    let rig = Rig::new(|_| Vec::new());
    let client = client();
    let ports = SignInPorts {
        listener: &rig.queue,
        opener: &HeldOpener,
        http: &rig.http,
        clock: &rig.clock,
        random: &rig.random,
    };
    let request = SignInRequest {
        client: &client,
        scopes: ServiceSelection::projects_only().requested(),
        mode: first(),
        held: &[],
    };
    let mut opening = Box::pin(sign_in(ports, request, rig.gate.begin()));
    let mut context = Context::from_waker(std::task::Waker::noop());
    assert!(opening.as_mut().poll(&mut context).is_pending());
    assert_eq!(*rig.queue.bound.lock().unwrap(), 1);
    assert!(
        !rig.listener_closed(),
        "bound while the opener holds the address"
    );
    let _next = rig.gate.begin();
    let Poll::Ready(Err(failure)) = opening.as_mut().poll(&mut context) else {
        panic!("the replaced sign-in went on waiting for the opener");
    };
    assert_eq!(failure.kind, SignInFailureKind::Cancelled);
    // Its listener is closed before the sign-in's future is even dropped.
    assert!(rig.listener_closed());
    assert!(rig.http.sent().is_empty());
}

#[test]
fn an_answer_without_a_refresh_token_is_refused_at_a_first_sign_in() {
    covers!("CON-131");
    let rig = Rig::new(|state| vec![get(&format!("state={state}&code=c"))]);
    let body = answer(&[
        ("access_token", "\"made-up\""),
        ("expires_in", "3599"),
        ("token_type", "\"Bearer\""),
        (
            "id_token",
            &format!("\"{}\"", id_token(&payload(SUB, "user@example.com"))),
        ),
    ]);
    rig.answer_with(200, &body);
    let failure = rig.run(first(), &[]).unwrap_err();
    assert_eq!(
        failure.kind,
        SignInFailureKind::Exchange(ExchangeFailure::MissingRefreshToken)
    );
}

#[test]
fn signing_in_again_as_another_account_is_refused_and_names_both() {
    covers!("CON-130", "CON-101", "CON-080");
    let rig = Rig::new(|state| vec![get(&format!("state={state}&code=c"))]);
    rig.answer_with(200, &full_answer("999"));
    let held = HeldAccount {
        sub: Subject::new(SUB).unwrap(),
        address: Some(firecraft_model::OutsideText::clean("held@example.com")),
    };
    let failure = rig.run(SignInMode::Again { held }, &[]).unwrap_err();
    let SignInFailureKind::Exchange(ExchangeFailure::DifferentAccount { held, signed_in }) =
        failure.kind
    else {
        panic!("{failure:?}");
    };
    assert_eq!(held.unwrap().shown(), "held@example.com");
    assert_eq!(signed_in.unwrap().shown(), "user@example.com");
    // `login_hint` named the held account.
    let opened = rig.browser.opened.lock().unwrap().clone();
    assert!(
        opened[0]
            .query_pairs()
            .any(|(name, value)| name == "login_hint" && value == SUB)
    );
}

#[test]
fn granting_one_more_scope_without_a_new_refresh_token_keeps_the_stored_one() {
    covers!("CON-105");
    let rig = Rig::new(|state| vec![get(&format!("state={state}&code=c"))]);
    let body = answer(&[
        ("access_token", "\"made-up\""),
        ("expires_in", "3599"),
        ("token_type", "\"Bearer\""),
        (
            "id_token",
            &format!("\"{}\"", id_token(&payload(SUB, "user@example.com"))),
        ),
    ]);
    rig.answer_with(200, &body);
    let held = HeldAccount {
        sub: Subject::new(SUB).unwrap(),
        address: None,
    };
    let signed_in = rig
        .run(
            SignInMode::GrantMore {
                held,
                granted: GrantedScopes::default(),
            },
            &[],
        )
        .unwrap();
    assert!(matches!(signed_in.refresh, RefreshOutcome::KeepStored));
}

#[test]
fn a_second_sign_in_of_a_held_account_says_whether_it_would_narrow_the_grant() {
    covers!("CON-135", "CON-132");
    let rig = Rig::new(|state| vec![get(&format!("state={state}&code=c"))]);
    rig.answer_with(200, &full_answer(SUB));
    let held = [HeldGrant {
        sub: Subject::new(SUB).unwrap(),
        scopes: GrantedScopes::from_answer(Some(&format!(
            "{} {}",
            crate::scopes::FIREBASE_READONLY,
            crate::scopes::DATASTORE
        ))),
    }];
    let signed_in = rig.run(first(), &held).unwrap();
    assert!(matches!(
        signed_in.standing,
        AccountStanding::Held(HeldGrantDecision::WouldNarrow { .. })
    ));
}

#[test]
fn nothing_of_the_sign_in_shows_in_an_outcome_or_an_error() {
    covers!("SEC-012", "SEC-040", "SEC-005");
    let rig = Rig::new(|state| vec![get(&format!("state={state}&code=4%2Fsecret-code"))]);
    rig.answer_with(
        400,
        r#"{"error":"invalid_grant","error_description":"made-up"}"#,
    );
    let failure = rig.run(first(), &[]).unwrap_err();
    let opened = rig.browser.opened.lock().unwrap()[0].clone();
    let state = opened
        .query_pairs()
        .find(|(name, _)| name == "state")
        .unwrap()
        .1
        .into_owned();
    let shown = format!("{failure:?} {failure:#?} {}", failure.to_error());
    let body = std::str::from_utf8(rig.http.sent()[0].body())
        .unwrap()
        .to_owned();
    let verifier = body
        .split('&')
        .find_map(|pair| pair.strip_prefix("code_verifier="))
        .unwrap()
        .to_owned();
    for secret in [
        state.as_str(),
        verifier.as_str(),
        "secret-code",
        "made-up",
        "accounts.google",
    ] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
}
