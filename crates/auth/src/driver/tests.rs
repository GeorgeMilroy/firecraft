//! The driver around the cache, with a source made in the test, the fake spawner, clock and HTTP
//! client: one shared renewal (CON-051), cancellation (ARC-037), what is stored first (CON-135),
//! the retry after a rejection (CON-052), pasted tokens (CON-028), `gcloud`'s minute (CON-050)
//! and redirects (SEC-023).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts here are small and fixed by the test"
)]

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use firecraft_model::{Category, Error, FactValue, SecretBytes, UtcTime, error_code};
use firecraft_ports::fakes::{FakeClock, FakeHttpClient, FakeSpawner, ScriptedResponse};
use firecraft_ports::http::admit;
use firecraft_ports::{
    BodyStream, BoxFuture, Clock, Departures, DestinationClass, EgressPolicy, HttpClient,
    HttpRequest, HttpResponse, Method, ResourceScope, RetryCutoff, Url,
};
use firecraft_testkit::covers;

use super::{
    MAX_RENEWAL_WAIT, NOT_PASTED, RENEW_LATER, TokenDriver, UNKNOWN_CONNECTION, Watcher,
    send_following,
};
use crate::attach::{QuotaProject, USER_PROJECT_HEADER, WRONG_CLASS};
use crate::cache::{FAILED_RENEWAL_PAUSE, GCLOUD_INTERVAL, Renewal, RenewalFailure, Renewed};
use crate::scopes::{Access, ScopeNeed, ScopeSet, scopes_for};
use crate::source::{KeepFirst, Obtained, PastedSource, TokenSource};
use crate::token::AccessToken;
use crate::token_info::CredentialKind;

/// A door a future waits at until the test opens it.
#[derive(Default)]
struct Gate {
    open: AtomicBool,
    wakers: Mutex<Vec<Waker>>,
}

impl Gate {
    fn open(&self) {
        self.open.store(true, Ordering::SeqCst);
        let wakers =
            std::mem::take(&mut *self.wakers.lock().unwrap_or_else(PoisonError::into_inner));
        for waker in wakers {
            waker.wake();
        }
    }

    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
    }

    fn pass(self: Arc<Self>) -> impl Future<Output = ()> {
        std::future::poll_fn(move |context| {
            if self.open.load(Ordering::SeqCst) {
                return Poll::Ready(());
            }
            self.wakers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(context.waker().clone());
            Poll::Pending
        })
    }
}

/// What the test source gives for one call.
enum Script {
    Token {
        lifetime: Duration,
    },
    TokenKeepingFirst {
        lifetime: Duration,
        store: Arc<Gate>,
        fails: bool,
    },
    Fail(RenewalFailure),
}

/// A source made in the test: it counts its calls, waits at its gate, and gives what the test
/// scripted, or an hour's token.
struct TestSource {
    renewal: Renewal,
    kind: CredentialKind,
    clock: FakeClock,
    gate: Arc<Gate>,
    calls: AtomicUsize,
    script: Mutex<VecDeque<Script>>,
    /// The order in which a token was handed back and what came with it was stored.
    events: Arc<Mutex<Vec<&'static str>>>,
}

impl TestSource {
    fn new(renewal: Renewal, kind: CredentialKind, clock: &FakeClock) -> Arc<Self> {
        let gate = Arc::new(Gate::default());
        gate.open();
        Arc::new(Self {
            renewal,
            kind,
            clock: clock.clone(),
            gate,
            calls: AtomicUsize::new(0),
            script: Mutex::new(VecDeque::new()),
            events: Arc::default(),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn then(&self, script: Script) {
        self.script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(script);
    }

    fn events(&self) -> Vec<&'static str> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn token(n: usize) -> AccessToken {
    AccessToken::from_secret(SecretBytes::new(format!("tok-{n}").into_bytes())).unwrap()
}

impl TokenSource for TestSource {
    fn renewal(&self) -> Renewal {
        self.renewal
    }

    fn kind(&self) -> CredentialKind {
        self.kind
    }

    fn obtain(&self, _scopes: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>> {
        Box::pin(async move {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            Arc::clone(&self.gate).pass().await;
            let script = self
                .script
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
                .unwrap_or(Script::Token {
                    lifetime: Duration::from_secs(3600),
                });
            let now = self.clock.monotonic();
            match script {
                Script::Token { lifetime } => Ok(Obtained::token(Renewed {
                    token: token(n),
                    deadline: now.saturating_add(lifetime),
                })),
                Script::TokenKeepingFirst {
                    lifetime,
                    store,
                    fails,
                } => {
                    let events = Arc::clone(&self.events);
                    events
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push("obtained");
                    let renewed = Renewed {
                        token: token(n),
                        deadline: now.saturating_add(lifetime),
                    };
                    let step: BoxFuture<'static, Result<Renewed, Error>> = Box::pin(async move {
                        store.pass().await;
                        events
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .push("stored");
                        if fails {
                            Err(Error::new(
                                Category::Internal,
                                error_code!("test.store_failed"),
                            ))
                        } else {
                            Ok(renewed)
                        }
                    });
                    Ok(Obtained::KeepFirst(KeepFirst::new(step)))
                }
                Script::Fail(failure) => Err(failure),
            }
        })
    }
}

struct Rig {
    clock: FakeClock,
    spawner: FakeSpawner,
    driver: TokenDriver<&'static str>,
}

fn rig() -> Rig {
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_798_200_000_000));
    let spawner = FakeSpawner::new();
    let driver = TokenDriver::new(
        Arc::new(clock.clone()),
        Arc::new(spawner.clone()),
        EgressPolicy::fixed(),
    );
    Rig {
        clock,
        spawner,
        driver,
    }
}

fn scopes() -> ScopeSet {
    scopes_for(ScopeNeed::Firestore, Access::ReadWrite)
}

type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

fn poll<T>(future: &mut Pending<'_, T>) -> Poll<T> {
    future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
}

/// Runs `future` to its end, letting the spawner's tasks run whenever it waits.
fn drive<T>(spawner: &FakeSpawner, future: impl Future<Output = T>) -> T {
    let mut future: Pending<'_, T> = Box::pin(future);
    for _ in 0..64 {
        if let Poll::Ready(output) = poll(&mut future) {
            return output;
        }
        spawner.run_until_stalled();
    }
    panic!("the future did not finish");
}

/// The generation a request was given, as text, so that requests can be compared.
fn using<'a>(rig: &'a Rig, connection: &'static str) -> Pending<'a, Result<String, Error>> {
    Box::pin(async move {
        rig.driver
            .with_token(&connection, scopes(), |token, _, _| {
                String::from_utf8(token.expose().to_vec()).unwrap()
            })
            .await
    })
}

#[test]
fn every_request_that_needs_a_token_shares_one_renewal() {
    covers!("CON-051", "CON-050");
    let rig = rig();
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    source.gate.close();
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    let mut waiting: Vec<_> = (0..5).map(|_| using(&rig, "demo")).collect();
    for request in &mut waiting {
        assert!(poll(request).is_pending());
    }
    rig.spawner.run_until_stalled();
    assert_eq!(source.calls(), 1, "one renewal, however many wait");
    source.gate.open();
    rig.spawner.run_until_stalled();
    for request in &mut waiting {
        let Poll::Ready(Ok(token)) = poll(request) else {
            panic!("every waiting request gets the token");
        };
        assert_eq!(token, "tok-1");
    }
    assert_eq!(source.calls(), 1);
    // Another scope set is another slot, with a renewal of its own (CON-050).
    let other = scopes_for(ScopeNeed::Authentication, Access::ReadWrite);
    let got = drive(
        &rig.spawner,
        rig.driver
            .with_token(&"demo", other, |token, _, _| token.expose().to_vec()),
    );
    assert_eq!(got.unwrap(), b"tok-2");
}

#[test]
fn a_request_that_stops_waiting_does_not_stop_the_renewal_for_the_others() {
    covers!("ARC-037", "CON-051");
    let rig = rig();
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    source.gate.close();
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    let mut first = using(&rig, "demo");
    let mut second = using(&rig, "demo");
    assert!(poll(&mut first).is_pending());
    assert!(poll(&mut second).is_pending());
    rig.spawner.run_until_stalled();
    // The first request is cancelled: its future is dropped.
    drop(first);
    source.gate.open();
    rig.spawner.run_until_stalled();
    assert_eq!(
        poll(&mut second).map(Result::unwrap),
        Poll::Ready(String::from("tok-1"))
    );
    // Every waiter gone, the renewal still ends and its token is kept.
    source.gate.close();
    rig.clock.advance(Duration::from_secs(3600));
    let mut alone = using(&rig, "demo");
    assert!(poll(&mut alone).is_pending());
    drop(alone);
    source.gate.open();
    rig.spawner.run_until_stalled();
    assert_eq!(rig.spawner.pending(), 0);
    let got = drive(&rig.spawner, using(&rig, "demo"));
    assert_eq!(got.unwrap(), "tok-2");
    assert_eq!(
        source.calls(),
        2,
        "the cancelled request's renewal was not made again"
    );
}

#[test]
fn what_a_source_hands_back_is_stored_before_its_token_is_used() {
    covers!("CON-135", "CON-051");
    let rig = rig();
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::GoogleSignIn,
        &rig.clock,
    );
    let store = Arc::new(Gate::default());
    source.then(Script::TokenKeepingFirst {
        lifetime: Duration::from_secs(3600),
        store: Arc::clone(&store),
        fails: false,
    });
    rig.driver
        .add("signed-in", Arc::clone(&source) as Arc<dyn TokenSource>);
    let mut request = using(&rig, "signed-in");
    assert!(poll(&mut request).is_pending());
    rig.spawner.run_until_stalled();
    // The token is obtained, and not handed out while the store has not confirmed.
    assert_eq!(source.events(), ["obtained"]);
    assert!(poll(&mut request).is_pending());
    store.open();
    rig.spawner.run_until_stalled();
    assert_eq!(source.events(), ["obtained", "stored"]);
    assert_eq!(
        poll(&mut request).map(Result::unwrap),
        Poll::Ready(String::from("tok-1"))
    );

    // A store that fails: the token is never used, and the request gets the store's error.
    rig.driver
        .add("signed-in", Arc::clone(&source) as Arc<dyn TokenSource>);
    let failing = Arc::new(Gate::default());
    failing.open();
    source.then(Script::TokenKeepingFirst {
        lifetime: Duration::from_secs(3600),
        store: failing,
        fails: true,
    });
    let error = drive(&rig.spawner, using(&rig, "signed-in")).unwrap_err();
    assert_eq!(error.code().as_str(), "test.store_failed");
    // Within the pause the same error stands; after it, a new renewal is made (CON-051).
    let again = drive(&rig.spawner, using(&rig, "signed-in")).unwrap_err();
    assert_eq!(again.code().as_str(), "test.store_failed");
    assert_eq!(source.calls(), 2);
    rig.clock.advance(FAILED_RENEWAL_PAUSE);
    assert_eq!(
        drive(&rig.spawner, using(&rig, "signed-in")).unwrap(),
        "tok-3"
    );
}

fn probe() -> HttpRequest {
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse("https://firestore.googleapis.com/v1/projects/demo-project/databases").unwrap(),
    )
    .unwrap()
}

/// The scope of the connection of these tests: its own project, `demo-project`.
fn own_scope() -> ResourceScope {
    ResourceScope::project("demo-project")
}

fn send(rig: &Rig, http: &FakeHttpClient, connection: &'static str) -> Result<HttpResponse, Error> {
    drive(&rig.spawner, async move {
        rig.driver
            .send(
                http,
                &connection,
                scopes(),
                QuotaProject::Project("demo-project"),
                &own_scope(),
                probe(),
            )
            .await
    })
}

fn authorization(request: &HttpRequest) -> Option<String> {
    request
        .headers()
        .iter()
        .find(|header| header.name() == "authorization")
        .map(|header| String::from_utf8(header.value().to_vec()).unwrap())
}

#[test]
fn a_rejected_request_is_retried_once_with_one_renewal_and_a_second_rejection_is_an_error() {
    covers!("CON-052", "CON-050");
    let rig = rig();
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    http.respond(ScriptedResponse::new(401));
    http.respond(ScriptedResponse::new(200));
    assert_eq!(send(&rig, &http, "demo").unwrap().status, 200);
    assert_eq!(source.calls(), 2, "the first token, and one renewal");
    let sent = http.sent();
    assert_eq!(authorization(&sent[0]).as_deref(), Some("Bearer tok-1"));
    assert_eq!(authorization(&sent[1]).as_deref(), Some("Bearer tok-2"));
    // A service account sends no quota project (CON-023).
    assert!(sent.iter().all(|request| {
        request
            .headers()
            .iter()
            .all(|header| header.name() != USER_PROJECT_HEADER)
    }));
    // A minute later the token is rejected again, and so is the renewed one: one renewal, then
    // an `Auth` error.
    rig.clock.advance(Duration::from_secs(61));
    http.respond(ScriptedResponse::new(401));
    http.respond(ScriptedResponse::new(401));
    let error = send(&rig, &http, "demo").unwrap_err();
    assert_eq!(error.code().as_str(), "auth.token.rejected_twice");
    assert_eq!(error.category(), Category::Auth);
    assert_eq!(source.calls(), 3);
    assert_eq!(http.sent().len(), 4);
}

#[test]
fn a_request_of_another_class_is_refused_before_any_token_is_obtained() {
    covers!("SEC-054", "CON-032");
    let rig = rig();
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    let emulator = HttpRequest::new(
        DestinationClass::Emulator,
        Method::Get,
        Url::parse("http://127.0.0.1:8080/").unwrap(),
    )
    .unwrap();
    let error = drive(
        &rig.spawner,
        rig.driver.send(
            &http,
            &"demo",
            scopes(),
            QuotaProject::NotChosen,
            &own_scope(),
            emulator,
        ),
    )
    .unwrap_err();
    assert_eq!(error.code(), WRONG_CLASS);
    assert_eq!(source.calls(), 0);
    assert!(http.sent().is_empty());
    let unknown = drive(&rig.spawner, using(&rig, "nobody")).unwrap_err();
    assert_eq!(unknown.code(), UNKNOWN_CONNECTION);
}

#[test]
fn a_pasted_token_is_used_until_it_is_rejected_and_then_the_user_is_asked_for_another() {
    covers!("CON-027", "CON-028", "CON-029");
    let rig = rig();
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    rig.driver.add("pasted", Arc::new(PastedSource));
    // Before a token is pasted, the user is asked for one.
    let error = drive(&rig.spawner, using(&rig, "pasted")).unwrap_err();
    assert_eq!(error.code().as_str(), "auth.token.paste_needed");
    let refused = rig
        .driver
        .supply_pasted(&"pasted", SecretBytes::new(b"two words".to_vec()))
        .unwrap_err();
    assert_eq!(refused.code().as_str(), "auth.pasted_token.refused");
    rig.driver
        .supply_pasted(&"pasted", SecretBytes::new(b"  pasted-1\n".to_vec()))
        .unwrap();
    http.respond(ScriptedResponse::new(200));
    assert_eq!(send(&rig, &http, "pasted").unwrap().status, 200);
    // The service stops accepting it: the connection needs attention and asks for a new one.
    http.respond(ScriptedResponse::new(401));
    let error = send(&rig, &http, "pasted").unwrap_err();
    assert_eq!(error.code().as_str(), "auth.token.paste_needed");
    assert!(rig.driver.needs_attention(&"pasted", scopes()).is_some());
    rig.driver
        .supply_pasted(&"pasted", SecretBytes::new(b"pasted-2".to_vec()))
        .unwrap();
    assert!(rig.driver.needs_attention(&"pasted", scopes()).is_none());
    http.respond(ScriptedResponse::new(200));
    assert_eq!(send(&rig, &http, "pasted").unwrap().status, 200);
    let sent = http.sent();
    assert_eq!(sent.len(), 3, "never sent anywhere to be inspected");
    assert!(
        sent.iter()
            .all(|request| request.url().host_str() == Some("firestore.googleapis.com"))
    );
    assert_eq!(authorization(&sent[0]).as_deref(), Some("Bearer pasted-1"));
    assert_eq!(authorization(&sent[2]).as_deref(), Some("Bearer pasted-2"));
    // A user credential names its quota project.
    assert!(
        sent[0]
            .headers()
            .iter()
            .any(|header| header.name() == USER_PROJECT_HEADER)
    );
    // Only a pasted-token connection takes a paste.
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    rig.driver.add("demo", source);
    let error = rig
        .driver
        .supply_pasted(&"demo", SecretBytes::new(b"tok".to_vec()))
        .unwrap_err();
    assert_eq!(error.code(), NOT_PASTED);
}

/// CON-050's once-a-minute limit is the cache's, and the driver does not get around it: within
/// the minute a request is told when to ask again while more than the driver's longest wait is
/// left, and `gcloud` is not run.
#[test]
fn the_driver_runs_gcloud_at_most_once_a_minute() {
    covers!("CON-050");
    let rig = rig();
    let source = TestSource::new(Renewal::Gcloud, CredentialKind::Gcloud, &rig.clock);
    source.then(Script::Token {
        lifetime: Duration::from_secs(20),
    });
    rig.driver
        .add("gcloud", Arc::clone(&source) as Arc<dyn TokenSource>);
    // Whatever scopes a request names, a `gcloud` token has one slot.
    assert_eq!(drive(&rig.spawner, using(&rig, "gcloud")).unwrap(), "tok-1");
    rig.clock.advance(Duration::from_secs(30));
    for _ in 0..3 {
        let error = drive(&rig.spawner, using(&rig, "gcloud")).unwrap_err();
        assert_eq!(error.code(), RENEW_LATER);
        assert_eq!(error.fact("wait_ms"), Some(FactValue::Unsigned(30_000)));
    }
    assert_eq!(rig.clock.sleepers(), 0);
    let error = rig
        .driver
        .renewal_requested(&"gcloud", scopes())
        .unwrap_err();
    assert_eq!(error.code(), RENEW_LATER);
    assert_eq!(source.calls(), 1);
    rig.clock.advance(GCLOUD_INTERVAL);
    assert_eq!(drive(&rig.spawner, using(&rig, "gcloud")).unwrap(), "tok-2");
    assert_eq!(source.calls(), 2);
}

/// A `gcloud` connection whose token ran out within its minute, with no more than the driver's
/// longest wait left of that minute.
fn gcloud_near_the_end_of_its_minute(rig: &Rig) -> Arc<TestSource> {
    let source = TestSource::new(Renewal::Gcloud, CredentialKind::Gcloud, &rig.clock);
    source.then(Script::Token {
        lifetime: Duration::from_secs(20),
    });
    rig.driver
        .add("gcloud", Arc::clone(&source) as Arc<dyn TokenSource>);
    assert_eq!(drive(&rig.spawner, using(rig, "gcloud")).unwrap(), "tok-1");
    rig.clock
        .advance(GCLOUD_INTERVAL - MAX_RENEWAL_WAIT + Duration::from_secs(2));
    source
}

/// Within the last part of `gcloud`'s minute, no longer than the driver's longest wait, a
/// request waits on the clock for the minute to end, then runs `gcloud` and gets its token,
/// instead of failing with "ask again later".
#[test]
fn a_request_waits_out_the_end_of_gcloud_s_minute_and_then_renews() {
    covers!("CON-050", "CON-051");
    let rig = rig();
    let source = gcloud_near_the_end_of_its_minute(&rig);
    let left = MAX_RENEWAL_WAIT - Duration::from_secs(2);
    let mut waiting = using(&rig, "gcloud");
    assert!(poll(&mut waiting).is_pending());
    // One wait, for exactly what is left of the minute; `gcloud` has not run again.
    assert_eq!(rig.clock.sleepers(), 1);
    assert_eq!(rig.clock.nearest_sleeper(), Some(left));
    assert_eq!(source.calls(), 1);
    // A second request waits as well, and both share the one renewal at the end.
    let mut second = using(&rig, "gcloud");
    assert!(poll(&mut second).is_pending());
    assert_eq!(rig.clock.sleepers(), 2);
    // Advanced step by step: a millisecond short of the end, nothing happens.
    rig.clock.advance(left - Duration::from_millis(1));
    rig.spawner.run_until_stalled();
    assert!(poll(&mut waiting).is_pending());
    assert!(poll(&mut second).is_pending());
    assert_eq!(rig.clock.nearest_sleeper(), Some(Duration::from_millis(1)));
    assert_eq!(source.calls(), 1);
    rig.clock.advance(Duration::from_millis(1));
    assert_eq!(drive(&rig.spawner, waiting).unwrap(), "tok-2");
    assert_eq!(drive(&rig.spawner, second).unwrap(), "tok-2");
    assert_eq!(source.calls(), 2);
    assert_eq!(rig.clock.sleepers(), 0);
}

/// A request is cancelled by being dropped (ARC-037): dropped during its wait, it leaves no wait
/// behind and starts nothing.
#[test]
fn a_request_dropped_during_its_wait_leaves_nothing_behind() {
    covers!("ARC-037", "CON-050");
    let rig = rig();
    let source = gcloud_near_the_end_of_its_minute(&rig);
    let mut waiting = using(&rig, "gcloud");
    assert!(poll(&mut waiting).is_pending());
    assert_eq!(rig.clock.sleepers(), 1);
    drop(waiting);
    assert_eq!(rig.clock.sleepers(), 0);
    rig.clock.advance(GCLOUD_INTERVAL);
    assert_eq!(rig.spawner.run_until_stalled(), 0);
    assert_eq!(source.calls(), 1);
}

/// The wait holds no lock: the connection can be removed or given another source meanwhile, and
/// the request that waited then does not go on with what replaced it (CON-054, CON-101).
#[test]
fn a_request_whose_connection_changed_during_its_wait_does_not_go_on() {
    covers!("CON-054", "CON-101");
    for replaced in [false, true] {
        let rig = rig();
        let source = gcloud_near_the_end_of_its_minute(&rig);
        let mut waiting = using(&rig, "gcloud");
        assert!(poll(&mut waiting).is_pending());
        let other = TestSource::new(Renewal::Gcloud, CredentialKind::Gcloud, &rig.clock);
        if replaced {
            rig.driver
                .add("gcloud", Arc::clone(&other) as Arc<dyn TokenSource>);
        } else {
            rig.driver.remove(&"gcloud");
        }
        rig.clock.advance(MAX_RENEWAL_WAIT);
        let error = drive(&rig.spawner, waiting).unwrap_err();
        let expected = if replaced {
            "auth.token.renewal_discarded"
        } else {
            UNKNOWN_CONNECTION.as_str()
        };
        assert_eq!(error.code().as_str(), expected, "replaced: {replaced}");
        assert_eq!(source.calls(), 1, "replaced: {replaced}");
        assert_eq!(other.calls(), 0, "replaced: {replaced}");
    }
}

#[test]
fn removing_a_connection_discards_its_tokens_and_the_renewal_it_was_waiting_for() {
    covers!("CON-054");
    let rig = rig();
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    assert_eq!(drive(&rig.spawner, using(&rig, "demo")).unwrap(), "tok-1");
    rig.clock.advance(Duration::from_secs(3600));
    source.gate.close();
    let mut waiting = using(&rig, "demo");
    assert!(poll(&mut waiting).is_pending());
    rig.spawner.run_until_stalled();
    rig.driver.remove(&"demo");
    source.gate.open();
    rig.spawner.run_until_stalled();
    let Poll::Ready(Err(error)) = poll(&mut waiting) else {
        panic!("the waiting request fails");
    };
    assert_eq!(error.code().as_str(), "auth.token.renewal_discarded");
    let error = drive(&rig.spawner, using(&rig, "demo")).unwrap_err();
    assert_eq!(error.code(), UNKNOWN_CONNECTION);
    // Added again, it starts from nothing.
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    assert_eq!(drive(&rig.spawner, using(&rig, "demo")).unwrap(), "tok-3");
}

#[test]
fn a_renewal_that_cannot_start_fails_like_any_other() {
    covers!("CON-051");
    let rig = rig();
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    rig.spawner.faults().fail_next(
        FakeSpawner::SPAWN,
        Error::new(Category::Internal, error_code!("test.no_runtime")),
    );
    let error = drive(&rig.spawner, using(&rig, "demo")).unwrap_err();
    assert_eq!(error.code().as_str(), "test.no_runtime");
    assert_eq!(source.calls(), 0);
    // The user asks again: the pause ends and a renewal starts (CON-051).
    rig.driver.renewal_requested(&"demo", scopes()).unwrap();
    assert_eq!(drive(&rig.spawner, using(&rig, "demo")).unwrap(), "tok-1");
}

#[test]
fn a_failure_that_needs_attention_stops_every_renewal_until_the_user_asks() {
    covers!("CON-053", "CON-051");
    let rig = rig();
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    source.then(Script::Fail(RenewalFailure::NeedsAttention(Error::new(
        Category::Auth,
        error_code!("auth.token.credential_refused"),
    ))));
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    for _ in 0..3 {
        let error = drive(&rig.spawner, using(&rig, "demo")).unwrap_err();
        assert_eq!(error.code().as_str(), "auth.token.credential_refused");
        rig.clock.advance(Duration::from_secs(60));
    }
    assert_eq!(source.calls(), 1);
    assert!(rig.driver.needs_attention(&"demo", scopes()).is_some());
    rig.driver.renewal_requested(&"demo", scopes()).unwrap();
    assert_eq!(drive(&rig.spawner, using(&rig, "demo")).unwrap(), "tok-2");
}

fn redirect(status: u16, location: &str) -> ScriptedResponse {
    ScriptedResponse::new(status)
        .with_header("location", location)
        .unwrap()
}

#[test]
fn a_redirect_to_another_origin_carries_no_credential_and_one_outside_the_rules_is_not_followed() {
    covers!("SEC-023", "SEC-024");
    let rig = rig();
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    let source = TestSource::new(Renewal::Never, CredentialKind::PastedToken, &rig.clock);
    rig.driver.add("pasted", source);
    rig.driver
        .supply_pasted(&"pasted", SecretBytes::new(b"pasted-1".to_vec()))
        .unwrap();
    http.respond(redirect(
        302,
        "https://firebase.googleapis.com/v1beta1/projects",
    ));
    http.respond(ScriptedResponse::new(200));
    assert_eq!(send(&rig, &http, "pasted").unwrap().status, 200);
    let sent = http.sent();
    assert_eq!(sent.len(), 2);
    assert!(authorization(&sent[0]).is_some());
    assert_eq!(sent[1].url().host_str(), Some("firebase.googleapis.com"));
    assert!(
        sent[1].headers().is_empty(),
        "neither the token nor the quota project"
    );
    // The same origin keeps the request's headers.
    http.respond(redirect(307, "/v1/projects/demo-project/databases?page=2"));
    http.respond(ScriptedResponse::new(200));
    assert_eq!(send(&rig, &http, "pasted").unwrap().status, 200);
    assert!(authorization(&http.sent()[3]).is_some());
    // Outside the allow list, or down to plain HTTP: returned as it is.
    for target in [
        "https://elsewhere.invalid/",
        "http://firestore.googleapis.com/",
    ] {
        http.respond(redirect(302, target));
        assert_eq!(send(&rig, &http, "pasted").unwrap().status, 302, "{target}");
    }
    assert_eq!(http.sent().len(), 6);
    // Directly too, without the driver.
    http.respond(redirect(303, "https://firebase.googleapis.com/x"));
    http.respond(ScriptedResponse::new(204));
    let request = probe()
        .with_header("authorization", "Bearer x")
        .unwrap()
        .with_scope(Arc::new(own_scope()));
    let response = drive(
        &rig.spawner,
        send_following(&http, &EgressPolicy::fixed(), request),
    );
    assert_eq!(response.unwrap().status, 204);
    assert!(authorization(http.sent().last().unwrap()).is_none());
}

/// A redirect that would make a change a `GET` is returned as it is, so that no answer to that `GET`
/// is taken for the answer to the change. A read is followed as before.
#[test]
fn a_change_is_not_followed_where_a_redirect_would_make_it_a_get() {
    covers!("SEC-023");
    let rig = rig();
    let policy = EgressPolicy::fixed();
    let post = || {
        let url = probe().url().clone();
        HttpRequest::new(DestinationClass::RealProject, Method::Post, url)
            .unwrap()
            .with_body(b"{}".to_vec())
            .with_scope(Arc::new(own_scope()))
    };
    let to = "/v1/projects/demo-project/databases/other";
    for status in [301, 302, 303] {
        let http = FakeHttpClient::new(EgressPolicy::fixed());
        http.respond(redirect(status, to));
        http.respond(ScriptedResponse::new(404));
        let cutoff = RetryCutoff::AfterFirstSend(Duration::from_secs(60));
        let changing = post().with_retry_cutoff(cutoff);
        let following = send_following(&http, &policy, changing);
        let response = drive(&rig.spawner, following);
        assert_eq!(response.unwrap().status, status);
        assert_eq!(http.sent().len(), 1, "{status}");

        let http = FakeHttpClient::new(EgressPolicy::fixed());
        http.respond(redirect(status, to));
        http.respond(ScriptedResponse::new(200));
        let following = send_following(&http, &policy, post());
        let response = drive(&rig.spawner, following);
        assert_eq!(response.unwrap().status, 200);
        assert_eq!(http.sent()[1].method(), Method::Get, "{status}");
    }
}

/// The token goes only with the connection's scope (SEC-027): the driver limits the request in
/// the step that attaches the token, replacing any scope the caller set, so a request for another
/// project, and a redirect to one, is refused by the port before it leaves, with no token sent.
#[test]
fn the_token_goes_only_with_the_connections_scope() {
    covers!("SEC-027");
    let rig = rig();
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    let source = TestSource::new(Renewal::Never, CredentialKind::PastedToken, &rig.clock);
    rig.driver.add("pasted", source);
    rig.driver
        .supply_pasted(&"pasted", SecretBytes::new(b"pasted-1".to_vec()))
        .unwrap();
    let other = || {
        HttpRequest::new(
            DestinationClass::RealProject,
            Method::Get,
            Url::parse("https://firestore.googleapis.com/v1/projects/demo-other/databases")
                .unwrap(),
        )
        .unwrap()
        // A scope the caller set is not the one the token goes with.
        .with_scope(Arc::new(ResourceScope::project("demo-other")))
    };
    let refused = drive(
        &rig.spawner,
        rig.driver.send(
            &http,
            &"pasted",
            scopes(),
            QuotaProject::Project("demo-project"),
            &own_scope(),
            other(),
        ),
    )
    .unwrap_err();
    assert_eq!(refused.code().as_str(), "http.project_outside_scope");
    assert!(http.sent().is_empty(), "nothing left");
    // The connection's own project goes, with the scope attached; a redirect to another project
    // keeps it, and its hop is refused before it leaves.
    http.respond(redirect(307, "/v1/projects/demo-other/databases"));
    let refused = send(&rig, &http, "pasted").unwrap_err();
    assert_eq!(refused.code().as_str(), "http.project_outside_scope");
    let sent = http.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].scope(), Some(&own_scope()));
    assert!(authorization(&sent[0]).is_some());
}

/// A renewal that finishes after its connection was removed, or given another source, stores
/// nothing: the new refresh token is dropped, erased, and never written back after a sign-out or
/// removal (CON-054, CON-135, SEC-007).
#[test]
fn a_renewal_that_finishes_after_its_connection_went_stores_nothing() {
    covers!("CON-135", "CON-054", "SEC-007");
    for replaced in [false, true] {
        let rig = rig();
        let source = TestSource::new(
            Renewal::TokenEndpoint,
            CredentialKind::GoogleSignIn,
            &rig.clock,
        );
        let store = Arc::new(Gate::default());
        store.open();
        source.then(Script::TokenKeepingFirst {
            lifetime: Duration::from_secs(3600),
            store,
            fails: false,
        });
        source.gate.close();
        rig.driver
            .add("signed-in", Arc::clone(&source) as Arc<dyn TokenSource>);
        let mut waiting = using(&rig, "signed-in");
        assert!(poll(&mut waiting).is_pending());
        rig.spawner.run_until_stalled();
        if replaced {
            let other = TestSource::new(
                Renewal::TokenEndpoint,
                CredentialKind::GoogleSignIn,
                &rig.clock,
            );
            rig.driver.add("signed-in", other as Arc<dyn TokenSource>);
        } else {
            rig.driver.remove(&"signed-in");
        }
        source.gate.open();
        rig.spawner.run_until_stalled();
        assert_eq!(source.events(), ["obtained"], "replaced: {replaced}");
        let Poll::Ready(Err(error)) = poll(&mut waiting) else {
            panic!("the waiting request fails");
        };
        assert_eq!(error.code().as_str(), "auth.token.renewal_discarded");
    }
}

const REJECTION: &str = r#"{"error":{"code":401,"status":"UNAUTHENTICATED"}}"#;

/// A request that changes remote data, its sends counted, its retry after a renewal cut off
/// sixty seconds after its first send (ARC-052).
fn change(departures: &Departures, cutoff: RetryCutoff) -> HttpRequest {
    probe()
        .with_departures(departures.clone())
        .with_retry_cutoff(cutoff)
}

fn start<'a>(
    rig: &'a Rig,
    http: &'a FakeHttpClient,
    request: HttpRequest,
) -> Pending<'a, Result<HttpResponse, Error>> {
    Box::pin(async move {
        rig.driver
            .send(
                http,
                &"demo",
                scopes(),
                QuotaProject::Project("demo-project"),
                &own_scope(),
                request,
            )
            .await
    })
}

/// A source whose first token is at hand and whose renewal waits at its gate.
fn renewal_held(rig: &Rig) -> Arc<TestSource> {
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::ServiceAccountKey,
        &rig.clock,
    );
    rig.driver
        .add("demo", Arc::clone(&source) as Arc<dyn TokenSource>);
    // The first token, then the gate closes on the renewal.
    drive(&rig.spawner, using(rig, "demo")).unwrap();
    source.gate.close();
    source
}

/// The retry after a renewal of a change starts no later than sixty seconds after its first
/// send: when the renewal takes longer, the rejection is the answer, the retry is never sent, and
/// the time of the renewal was counted as no send's.
#[test]
fn the_retry_of_a_change_after_a_rejection_is_not_started_after_its_cutoff() {
    covers!("ARC-052", "CON-052");
    let rig = rig();
    let source = renewal_held(&rig);
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    http.respond(ScriptedResponse::new(401).with_chunk(REJECTION));
    http.respond(ScriptedResponse::new(200));
    let departures = Departures::new();
    let request = change(
        &departures,
        RetryCutoff::AfterFirstSend(Duration::from_secs(60)),
    );
    let mut sending = start(&rig, &http, request);
    assert!(poll(&mut sending).is_pending());
    rig.spawner.run_until_stalled();
    assert!(poll(&mut sending).is_pending());
    assert_eq!(http.sent().len(), 1);
    assert_eq!((departures.sent(), departures.answered()), (1, 1));
    // Waiting for the renewal, raced against the cut-off.
    assert_eq!(rig.clock.nearest_sleeper(), Some(Duration::from_secs(60)));
    rig.clock.advance(Duration::from_secs(59));
    assert!(poll(&mut sending).is_pending());
    rig.clock.advance(Duration::from_secs(1));
    let Poll::Ready(Ok(answer)) = poll(&mut sending) else {
        panic!("the rejection is the answer");
    };
    assert_eq!(answer.status, 401);
    let body = drive(&rig.spawner, answer.read_to_end(1024)).unwrap();
    assert_eq!(
        body,
        REJECTION.as_bytes(),
        "kept whole, for the client to read"
    );
    // The renewal ends later: nothing more is sent.
    source.gate.open();
    rig.spawner.run_until_stalled();
    assert_eq!(http.sent().len(), 1);
    assert_eq!(departures.sent(), 1);
    assert_eq!(rig.clock.sleepers(), 0);
}

/// A renewal that ends in time lets the retry go, and a cut-off already past when the rejection
/// comes ends the request at once, without waiting for any renewal.
#[test]
fn the_retry_of_a_change_goes_when_it_can_start_in_time() {
    covers!("ARC-052", "CON-052");
    let rig = rig();
    let source = renewal_held(&rig);
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    http.respond(ScriptedResponse::new(401).with_chunk(REJECTION));
    http.respond(ScriptedResponse::new(200));
    let departures = Departures::new();
    let request = change(
        &departures,
        RetryCutoff::AfterFirstSend(Duration::from_secs(60)),
    );
    let mut sending = start(&rig, &http, request);
    assert!(poll(&mut sending).is_pending());
    rig.spawner.run_until_stalled();
    rig.clock.advance(Duration::from_secs(30));
    source.gate.open();
    let answer = drive(&rig.spawner, sending).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!((departures.sent(), departures.answered()), (2, 1));
    assert_eq!(rig.clock.sleepers(), 0);

    // A later attempt whose cut-off has passed by the time of its rejection.
    let rig = self::rig();
    let source = renewal_held(&rig);
    source.gate.open();
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    http.respond(ScriptedResponse::new(401).with_chunk(REJECTION));
    http.respond(ScriptedResponse::new(200));
    let cutoff = rig.clock.monotonic();
    rig.clock.advance(Duration::from_secs(1));
    let departures = Departures::new();
    let answer = drive(
        &rig.spawner,
        start(&rig, &http, change(&departures, RetryCutoff::At(cutoff))),
    )
    .unwrap();
    assert_eq!(answer.status, 401);
    assert_eq!(http.sent().len(), 1);
    assert_eq!(source.calls(), 1, "no renewal was waited for");
}

/// A request without a cut-off, a read, waits for its renewal however long it takes, and is
/// retried as CON-052 says.
#[test]
fn a_read_waits_for_its_renewal_without_a_cutoff() {
    covers!("ARC-052", "CON-052");
    let rig = rig();
    let source = renewal_held(&rig);
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    http.respond(ScriptedResponse::new(401));
    http.respond(ScriptedResponse::new(200));
    let departures = Departures::new();
    let mut sending = start(&rig, &http, probe().with_departures(departures.clone()));
    assert!(poll(&mut sending).is_pending());
    rig.spawner.run_until_stalled();
    assert_eq!(rig.clock.sleepers(), 0, "no limit on the clock");
    rig.clock.advance(Duration::from_secs(600));
    assert!(poll(&mut sending).is_pending());
    source.gate.open();
    assert_eq!(drive(&rig.spawner, sending).unwrap().status, 200);
    assert_eq!((departures.sent(), departures.answered()), (2, 1));
}

/// A body that never ends, or that gives one byte every `every` by the fake clock and never ends
/// either.
struct Dribble {
    clock: FakeClock,
    every: Option<Duration>,
}

impl BodyStream for Dribble {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        match self.every {
            None => Box::pin(std::future::pending()),
            Some(every) => {
                let sleep = self.clock.sleep(every);
                Box::pin(async move {
                    sleep.await;
                    Ok(Some(b"x".to_vec()))
                })
            }
        }
    }
}

struct NoBody;

impl BodyStream for NoBody {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async { Ok(None) })
    }
}

/// An adapter that admits each send as the real ones do and answers the first with a 401 whose
/// body dribbles, and every later one with a 200.
struct Rejecting {
    clock: FakeClock,
    every: Option<Duration>,
    sends: AtomicUsize,
}

impl Rejecting {
    fn new(clock: &FakeClock, every: Option<Duration>) -> Self {
        Self {
            clock: clock.clone(),
            every,
            sends: AtomicUsize::new(0),
        }
    }

    fn sends(&self) -> usize {
        self.sends.load(Ordering::SeqCst)
    }
}

impl HttpClient for Rejecting {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let answer = admit(&EgressPolicy::fixed(), &request).map(|_| {
            if self.sends.fetch_add(1, Ordering::SeqCst) == 0 {
                HttpResponse {
                    status: 401,
                    headers: Vec::new(),
                    body: Box::new(Dribble {
                        clock: self.clock.clone(),
                        every: self.every,
                    }),
                }
            } else {
                HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: Box::new(NoBody),
                }
            }
        });
        Box::pin(async move { answer })
    }
}

fn start_on<'a>(
    rig: &'a Rig,
    http: &'a dyn HttpClient,
    request: HttpRequest,
) -> Pending<'a, Result<HttpResponse, Error>> {
    Box::pin(async move {
        rig.driver
            .send(
                http,
                &"demo",
                scopes(),
                QuotaProject::Project("demo-project"),
                &own_scope(),
                request,
            )
            .await
    })
}

/// Polls `future`, letting the spawner run, until it is ready or nothing more happens.
fn settle<T>(rig: &Rig, future: &mut Pending<'_, T>) -> Poll<T> {
    for _ in 0..16 {
        if let Poll::Ready(output) = poll(future) {
            return Poll::Ready(output);
        }
        if rig.spawner.run_until_stalled() == 0 {
            if let Poll::Ready(output) = poll(future) {
                return Poll::Ready(output);
            }
            break;
        }
    }
    Poll::Pending
}

/// The first rejection of a change is read within the cut-off, whatever its body does: a body
/// that never ends, or one that trickles a byte every ten seconds, is let go at the cut-off, the
/// rejection is the answer by its status alone, and the send counts as out until then, so that
/// the reading is the attempt's time and never time without a limit (ARC-052).
#[test]
fn the_body_of_a_rejected_change_is_read_no_later_than_its_cutoff() {
    covers!("ARC-052", "CON-052");
    for every in [None, Some(Duration::from_secs(10))] {
        let rig = rig();
        let source = renewal_held(&rig);
        let http = Rejecting::new(&rig.clock, every);
        let departures = Departures::new();
        let request = change(
            &departures,
            RetryCutoff::AfterFirstSend(Duration::from_secs(60)),
        );
        let mut sending = start_on(&rig, &http, request);
        for _ in 0..5 {
            assert!(settle(&rig, &mut sending).is_pending(), "{every:?}");
            assert_eq!(http.sends(), 1);
            assert!(
                departures.in_flight(),
                "the body is still being read: the send is out"
            );
            rig.clock.advance(Duration::from_secs(10));
        }
        rig.clock.advance(Duration::from_secs(9));
        assert!(settle(&rig, &mut sending).is_pending(), "{every:?}");
        rig.clock.advance(Duration::from_secs(1));
        let Poll::Ready(Ok(answer)) = settle(&rig, &mut sending) else {
            panic!("the rejection is the answer at the cut-off ({every:?})");
        };
        assert_eq!(answer.status, 401);
        let body = drive(&rig.spawner, answer.read_to_end(1024)).unwrap();
        assert!(body.is_empty(), "kept by its status alone");
        assert_eq!((departures.sent(), departures.answered()), (1, 1));
        // The renewal ends later: nothing more is sent.
        source.gate.open();
        rig.spawner.run_until_stalled();
        assert_eq!(http.sends(), 1);
        assert_eq!(rig.clock.sleepers(), 0);
    }
}

/// A renewal that ended in time does not let the retry go when the request is next polled only
/// after the cut-off (a busy executor, a device that slept): the clock is read again, and the
/// rejection is the answer (ARC-052).
#[test]
fn the_retry_of_a_change_never_starts_after_its_cutoff_however_late_it_is_polled() {
    covers!("ARC-052", "CON-052");
    let rig = rig();
    let source = renewal_held(&rig);
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    http.respond(ScriptedResponse::new(401).with_chunk(REJECTION));
    http.respond(ScriptedResponse::new(200));
    let departures = Departures::new();
    let request = change(
        &departures,
        RetryCutoff::AfterFirstSend(Duration::from_secs(60)),
    );
    let mut sending = start(&rig, &http, request);
    assert!(settle(&rig, &mut sending).is_pending());
    assert_eq!(http.sent().len(), 1);
    // The renewal ends, and the request is polled again only 65 seconds after its first send.
    source.gate.open();
    rig.spawner.run_until_stalled();
    rig.clock.advance(Duration::from_secs(65));
    let Poll::Ready(Ok(answer)) = poll(&mut sending) else {
        panic!("the rejection is the answer");
    };
    assert_eq!(answer.status, 401);
    assert_eq!(http.sent().len(), 1, "the retry was not sent");
    assert_eq!(departures.sent(), 1);
}

/// Of two that found out something about one credential, the one that began last decides, whichever
/// ends first; and what is told holds no request back (CON-053).
#[test]
fn what_began_last_decides_whether_a_credential_is_good() {
    covers!("CON-053");
    let refused = Error::new(Category::Auth, error_code!("auth.token.credential_refused"));
    let rig = rig();
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::GoogleSignIn,
        &rig.clock,
    );
    let script = Arc::clone(&source);
    rig.driver.add("shop", source);
    let held = rig.driver.source(&"shop").unwrap();
    let attention = || rig.driver.needs_attention(&"shop", scopes());
    let (first, second) = (rig.driver.moment(), rig.driver.moment());
    rig.driver.told(&"shop", &held, second, Err(&refused));
    rig.driver.told(&"shop", &held, first, Ok(()));
    assert_eq!(attention(), Some(refused.clone()));
    let (first, second) = (rig.driver.moment(), rig.driver.moment());
    rig.driver.told(&"shop", &held, second, Ok(()));
    rig.driver.told(&"shop", &held, first, Err(&refused));
    assert_eq!(attention(), None);

    assert_eq!(drive(&rig.spawner, using(&rig, "shop")).unwrap(), "tok-1");
    assert!(rig.driver.renewed_since(&"shop", second));
    let third = rig.driver.moment();
    rig.driver.told(&"shop", &held, third, Err(&refused));
    assert!(!rig.driver.renewed_since(&"shop", second));
    // The token held is not used on: the next request asks, and its token ends the refusal.
    assert_eq!(drive(&rig.spawner, using(&rig, "shop")).unwrap(), "tok-2");
    assert_eq!(attention(), None);

    // A renewal that began before is refused after a later one was good: the credential needs
    // nobody, and the token held is used on. One that began later says so.
    let refusal = || Script::Fail(RenewalFailure::NeedsAttention(refused.clone()));
    script.then(refusal());
    rig.driver.renewal_requested(&"shop", scopes()).unwrap();
    let later = rig.driver.moment();
    rig.driver.told(&"shop", &held, later, Ok(()));
    drive(&rig.spawner, rig.driver.renewals_ended(&"shop", [scopes()]));
    assert_eq!(attention(), None);
    assert_eq!(drive(&rig.spawner, using(&rig, "shop")).unwrap(), "tok-2");
    script.then(refusal());
    rig.driver.renewal_requested(&"shop", scopes()).unwrap();
    drive(&rig.spawner, rig.driver.renewals_ended(&"shop", [scopes()]));
    assert_eq!(attention(), Some(refused.clone()));

    // What is told of an earlier source is not of the credential that replaced it.
    let next = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::GoogleSignIn,
        &rig.clock,
    );
    rig.driver.add("shop", next);
    let fourth = rig.driver.moment();
    rig.driver.told(&"shop", &held, fourth, Err(&refused));
    assert_eq!(attention(), None);
}

/// How often the driver said that what needs attention changed.
#[derive(Default)]
struct Told(AtomicUsize);

impl Watcher for Told {
    fn attention_changed(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Every change of what needs attention is reported, whatever made it, and nothing else is
/// (CON-053).
#[test]
fn each_change_of_what_needs_attention_is_reported_once() {
    covers!("CON-053");
    let refused = Error::new(Category::Auth, error_code!("auth.token.credential_refused"));
    let rig = rig();
    let watcher = Arc::new(Told::default());
    rig.driver.watch(watcher.clone());
    let reports = || watcher.0.swap(0, Ordering::SeqCst);
    let source = TestSource::new(
        Renewal::TokenEndpoint,
        CredentialKind::GoogleSignIn,
        &rig.clock,
    );
    let script = Arc::clone(&source);
    rig.driver.add("shop", source);
    drive(&rig.spawner, using(&rig, "shop")).unwrap();
    assert_eq!(reports(), 0, "it was well and is");
    let failure = |error| Script::Fail(RenewalFailure::NeedsAttention(error));
    script.then(failure(refused.clone()));
    rig.driver.renewal_requested(&"shop", scopes()).unwrap();
    drive(&rig.spawner, rig.driver.renewals_ended(&"shop", [scopes()]));
    assert_eq!(reports(), 1, "a renewal nobody waited for was refused");
    assert!(drive(&rig.spawner, using(&rig, "shop")).is_err());
    script.then(failure(refused.clone()));
    rig.driver.renewal_requested(&"shop", scopes()).unwrap();
    assert!(drive(&rig.spawner, using(&rig, "shop")).is_err());
    assert_eq!(reports(), 0, "refused again, for the same reason");
    rig.driver.renewal_requested(&"shop", scopes()).unwrap();
    drive(&rig.spawner, using(&rig, "shop")).unwrap();
    assert_eq!(reports(), 1, "well again");

    let held = rig.driver.source(&"shop").unwrap();
    for (told, wanted) in [
        (Err(&refused), 1),
        (Err(&refused), 0),
        (Ok(()), 1),
        (Ok(()), 0),
    ] {
        rig.driver.told(&"shop", &held, rig.driver.moment(), told);
        assert_eq!(reports(), wanted, "{told:?}");
    }
    rig.driver
        .told(&"shop", &held, rig.driver.moment(), Err(&refused));
    rig.driver.remove(&"shop");
    assert_eq!(reports(), 2, "it was refused, and went");

    rig.driver.add("pasted", Arc::new(PastedSource));
    let paste = || SecretBytes::new(b"a-token-made-for-this-test".to_vec());
    rig.driver.supply_pasted(&"pasted", paste()).unwrap();
    assert_eq!(reports(), 0);
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    http.respond(ScriptedResponse::new(401));
    assert!(send(&rig, &http, "pasted").is_err());
    assert_eq!(reports(), 1, "a service refused the pasted token");
    rig.driver.supply_pasted(&"pasted", paste()).unwrap();
    assert_eq!(reports(), 1);
}
