//! The runner with the scripted client, the fake clock and a seeded random source: which
//! failures are retried, the waits an answer asks for, the limits of time, cancellation during a
//! wait, the start deadline and the time limit of a change, and the contract of ARC-053 against a
//! stand-in that loses an answer.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts and times here are small and fixed by the test"
)]

use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use firecraft_model::{Category, Error, FactValue, MonotonicTime};
use firecraft_ports::fakes::{FakeClock, FakeRandom};
use firecraft_ports::http::admit;
use firecraft_ports::{
    BodyStream, BoxFuture, Clock, EgressPolicy, HttpClient, HttpRequest, HttpResponse, RetryCutoff,
};
use firecraft_testkit::covers;

use super::support::{
    BehindDoor, Door, REQUEST, Scripted, Step, broken, millis, request, retrier, run_advancing,
    run_for,
};
use super::{
    ATTEMPT_LIMIT, Change, DocumentId, Failure, Idempotence, RETRY_CANCELLED, RetryWait,
    START_DEADLINE, WriteOperation, WritePrecondition, WriteShape, commit_idempotence, delay_bound,
};

const LIMIT: usize = 64 * 1024;

fn no_progress(_: &RetryWait) {}

fn not_cancelled() -> bool {
    false
}

fn ok() -> Step {
    Step::Answer(200, Vec::new(), String::from("{}"))
}

fn unavailable() -> Step {
    Step::Answer(
        503,
        Vec::new(),
        String::from(r#"{"error":{"code":503,"status":"UNAVAILABLE"}}"#),
    )
}

fn quota(headers: Vec<(&'static str, String)>) -> Step {
    Step::Answer(
        429,
        headers,
        String::from(r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED"}}"#),
    )
}

fn fact(error: &Error, name: &str) -> Option<String> {
    error.fact(name).map(|value| value.to_string())
}

fn change(idempotence: Idempotence, clock: &FakeClock) -> Change {
    Change {
        idempotence,
        start_by: clock.monotonic().saturating_add(Duration::from_secs(30)),
    }
}

/// Runs a read of the scripted `steps` with `attempts` attempts.
fn read(
    clock: &FakeClock,
    steps: Vec<Step>,
    attempts: u8,
) -> (Result<super::Answered, Failure>, Scripted) {
    let http = Scripted::new(clock, steps);
    let random = FakeRandom::with_seed(3);
    let runner = retrier(
        &http,
        clock,
        &random,
        attempts,
        &no_progress,
        &not_cancelled,
    );
    let result = run_advancing(clock, runner.read(REQUEST, request(), LIMIT));
    (result, http)
}

/// Runs a change of the scripted `steps`.
fn write(
    clock: &FakeClock,
    steps: Vec<Step>,
    idempotence: Idempotence,
) -> (Result<super::Answered, Failure>, Scripted) {
    let http = Scripted::new(clock, steps);
    let random = FakeRandom::with_seed(3);
    let runner = retrier(&http, clock, &random, 5, &no_progress, &not_cancelled);
    let result = run_advancing(
        clock,
        runner.change(REQUEST, request(), LIMIT, change(idempotence, clock)),
    );
    (result, http)
}

#[test]
fn a_read_is_retried_after_network_and_quota_failures_until_it_is_answered() {
    covers!("ARC-052", "ARC-053");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = read(
        &clock,
        vec![unavailable(), quota(Vec::new()), Step::Fail, ok()],
        5,
    );
    let answered = result.unwrap();
    assert_eq!(answered.attempts, 4);
    assert_eq!(answered.body, b"{}");
    let sent = http.sent();
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0], start);
    for (retry, pair) in sent.windows(2).enumerate() {
        let gap = pair[1].saturating_duration_since(pair[0]);
        let bound = delay_bound(u32::try_from(retry + 1).unwrap());
        assert!(gap <= bound, "retry {}: {gap:?} above {bound:?}", retry + 1);
    }
}

#[test]
fn other_failures_are_not_retried_and_the_attempts_end_at_the_setting() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let not_found = Step::Answer(
        404,
        Vec::new(),
        String::from(r#"{"error":{"code":404,"status":"NOT_FOUND"}}"#),
    );
    let (result, http) = read(&clock, vec![not_found, ok()], 5);
    let failure = result.unwrap_err();
    assert_eq!(failure.error().category(), Category::NotFound);
    assert_eq!(http.sent().len(), 1);
    // A setting of 1 means no retry; of 3, three attempts in all.
    let (result, http) = read(&clock, vec![unavailable(), ok()], 1);
    assert_eq!(result.unwrap_err().attempts(), 1);
    assert_eq!(http.sent().len(), 1);
    let (result, http) = read(&clock, (0..5).map(|_| unavailable()).collect(), 3);
    let failure = result.unwrap_err();
    assert_eq!(failure.attempts(), 3);
    assert_eq!(http.sent().len(), 3);
    assert_eq!(failure.error().code().as_str(), "google.unavailable");
}

#[test]
fn a_change_that_is_not_idempotent_is_never_retried_whatever_the_category() {
    covers!("ARC-053", "ARC-052");
    for (first, unknown) in [
        (unavailable(), false),
        (quota(Vec::new()), false),
        (Step::Fail, true),
    ] {
        let clock = FakeClock::default();
        let (result, http) = write(&clock, vec![first, ok()], Idempotence::NotIdempotent);
        let failure = result.unwrap_err();
        assert_eq!(http.sent().len(), 1);
        assert_eq!(failure.attempts(), 1);
        assert_eq!(failure.outcome_unknown(), unknown);
        assert_eq!(
            fact(&failure.error(), "outcome").as_deref(),
            unknown.then_some("unknown")
        );
    }
    // The same failures are retried for an idempotent change.
    for first in [unavailable(), quota(Vec::new()), Step::Fail] {
        let clock = FakeClock::default();
        let (result, http) = write(&clock, vec![first, ok()], Idempotence::Idempotent);
        assert_eq!(result.unwrap().attempts, 2);
        assert_eq!(http.sent().len(), 2);
    }
}

#[test]
fn a_longer_wait_asked_for_by_the_answer_replaces_the_drawn_delay() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let (result, http) = read(
        &clock,
        vec![quota(vec![("retry-after", String::from("7"))]), ok()],
        5,
    );
    assert_eq!(result.unwrap().attempts, 2);
    let sent = http.sent();
    assert_eq!(
        sent[1].saturating_duration_since(sent[0]),
        Duration::from_secs(7)
    );
    // A RetryInfo detail, in a 503.
    let clock = FakeClock::default();
    let info = Step::Answer(
        503,
        Vec::new(),
        String::from(
            r#"{"error":{"code":503,"status":"UNAVAILABLE","details":[
            {"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"12.5s"}]}}"#,
        ),
    );
    let (result, http) = read(&clock, vec![info, ok()], 5);
    assert_eq!(result.unwrap().attempts, 2);
    let sent = http.sent();
    assert_eq!(
        sent[1].saturating_duration_since(sent[0]),
        Duration::from_millis(12_500)
    );
    // A shorter one leaves the drawn delay, within its bound.
    let clock = FakeClock::default();
    let (result, http) = read(
        &clock,
        vec![quota(vec![("retry-after", String::from("0"))]), ok()],
        5,
    );
    assert_eq!(result.unwrap().attempts, 2);
    let sent = http.sent();
    assert!(sent[1].saturating_duration_since(sent[0]) <= delay_bound(1));
}

#[test]
fn a_wait_that_would_end_beyond_sixty_seconds_ends_the_retries_at_once() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = read(
        &clock,
        vec![quota(vec![("retry-after", String::from("61"))]), ok()],
        5,
    );
    let failure = result.unwrap_err();
    assert_eq!(http.sent().len(), 1);
    assert_eq!(failure.attempts(), 1);
    assert_eq!(failure.error().category(), Category::Quota);
    assert_eq!(fact(&failure.error(), "waited_ms").as_deref(), Some("0"));
    assert_eq!(clock.monotonic(), start, "nothing was waited");
    // 31 seconds twice: the second retry would start 62 seconds after the first attempt.
    let clock = FakeClock::default();
    let thirty_one = || quota(vec![("retry-after", String::from("31"))]);
    let (result, http) = read(&clock, vec![thirty_one(), thirty_one(), ok()], 5);
    let failure = result.unwrap_err();
    assert_eq!(http.sent().len(), 2);
    assert_eq!(failure.attempts(), 2);
    assert_eq!(
        fact(&failure.error(), "waited_ms").as_deref(),
        Some("31000")
    );
    // Exactly sixty seconds is still within the limit.
    let clock = FakeClock::default();
    let thirty = || quota(vec![("retry-after", String::from("30"))]);
    let (result, http) = read(&clock, vec![thirty(), thirty(), ok()], 5);
    assert_eq!(result.unwrap().attempts, 3);
    assert_eq!(millis(http.sent()[0], http.sent()[2]), 60_000);
}

#[test]
fn cancelling_during_a_wait_ends_it_within_a_second_and_sends_nothing_more() {
    covers!("ARC-052", "ARC-037", "ARC-036");
    let clock = FakeClock::default();
    let http = Scripted::new(
        &clock,
        vec![quota(vec![("retry-after", String::from("30"))]), ok()],
    );
    let random = FakeRandom::with_seed(3);
    let cancelled = AtomicBool::new(false);
    let cancelled_at: Mutex<Option<MonotonicTime>> = Mutex::new(None);
    let waits: Mutex<Vec<RetryWait>> = Mutex::new(Vec::new());
    // The user cancels a little after ten seconds of the wait.
    let progress = |wait: &RetryWait| {
        waits
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(wait.clone());
        if wait.left <= Duration::from_millis(19_700) && !cancelled.swap(true, Ordering::SeqCst) {
            clock.advance(Duration::from_millis(300));
            *cancelled_at.lock().unwrap() = Some(clock.monotonic());
        }
    };
    let is_cancelled = || cancelled.load(Ordering::SeqCst);
    let runner = retrier(&http, &clock, &random, 5, &progress, &is_cancelled);
    let failure = run_advancing(&clock, runner.read(REQUEST, request(), LIMIT)).unwrap_err();
    let error = failure.error();
    assert_eq!(error.category(), Category::Cancelled);
    assert_eq!(error.code(), RETRY_CANCELLED);
    let at = cancelled_at.lock().unwrap().unwrap();
    assert!(
        millis(at, clock.monotonic()) <= 1_000,
        "ended {} ms after the cancellation",
        millis(at, clock.monotonic())
    );
    assert_eq!(http.sent().len(), 1, "nothing sent after the cancellation");
    assert_eq!(clock.sleepers(), 0);
    // The waits named the cause and the time left, which went down.
    let waits = waits.lock().unwrap();
    assert!(waits.len() > 2);
    assert!(waits.iter().all(|wait| wait.retry == 1
        && wait.cause.category() == Category::Quota
        && wait.cause.code().as_str() == "google.quota"));
    assert_eq!(waits[0].left, Duration::from_secs(30));
    assert!(waits.windows(2).all(|pair| pair[1].left < pair[0].left));
}

#[test]
fn dropping_the_request_during_a_wait_ends_it_at_once() {
    covers!("ARC-037", "ARC-052");
    let clock = FakeClock::default();
    let http = Scripted::new(&clock, vec![quota(Vec::new()), ok()]);
    let random = FakeRandom::with_seed(3);
    let runner = retrier(&http, &clock, &random, 5, &no_progress, &not_cancelled);
    {
        let mut future = pin!(runner.read(REQUEST, request(), LIMIT));
        assert!(run_for(&clock, future.as_mut(), Duration::ZERO, 1).is_none());
        assert_eq!(clock.sleepers(), 1, "it waits on the clock");
    }
    assert_eq!(clock.sleepers(), 0);
    assert_eq!(http.sent().len(), 1);
}

#[test]
fn a_hanging_attempt_of_a_change_is_abandoned_after_sixty_seconds_with_its_outcome_unknown() {
    covers!("ARC-052");
    for (hanging, idempotence) in [
        (Step::Hang, Idempotence::NotIdempotent),
        (Step::Hang, Idempotence::Idempotent),
        (Step::HangBody(200), Idempotence::Idempotent),
        (Step::HangBody(503), Idempotence::NotIdempotent),
    ] {
        let clock = FakeClock::default();
        let start = clock.monotonic();
        let (result, http) = write(&clock, vec![hanging, ok()], idempotence);
        let failure = result.unwrap_err();
        let error = failure.error();
        assert_eq!(error.category(), Category::Network);
        assert_eq!(error.code().as_str(), "network.attempt_abandoned");
        assert!(failure.outcome_unknown());
        assert_eq!(fact(&error, "outcome").as_deref(), Some("unknown"));
        assert_eq!(fact(&error, "limit_ms").as_deref(), Some("60000"));
        assert_eq!(
            clock.monotonic().saturating_duration_since(start),
            ATTEMPT_LIMIT
        );
        // A retry could start only after the sixty seconds: there is none.
        assert_eq!(http.sent().len(), 1);
        assert_eq!(failure.attempts(), 1);
    }
}

#[test]
fn a_change_whose_answer_breaks_off_after_it_left_has_an_unknown_outcome() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let (result, _) = write(
        &clock,
        vec![Step::BreaksOff(200)],
        Idempotence::NotIdempotent,
    );
    assert!(result.unwrap_err().outcome_unknown());
    // An error answer is an answer: whatever it says, nothing is unknown.
    let clock = FakeClock::default();
    let (result, _) = write(
        &clock,
        vec![Step::BreaksOff(503)],
        Idempotence::NotIdempotent,
    );
    let failure = result.unwrap_err();
    assert!(!failure.outcome_unknown());
    assert_eq!(failure.error().code().as_str(), "google.unavailable");
    // A read never is.
    let clock = FakeClock::default();
    let (result, _) = read(&clock, vec![Step::Fail, Step::BreaksOff(200)], 2);
    assert!(!result.unwrap_err().outcome_unknown());
}

#[test]
fn a_read_has_no_time_limit_and_no_start_deadline() {
    covers!("ARC-052", "ARC-037");
    for hanging in [Step::Hang, Step::HangBody(200)] {
        let clock = FakeClock::default();
        let http = Scripted::new(&clock, vec![hanging]);
        let random = FakeRandom::with_seed(3);
        let runner = retrier(&http, &clock, &random, 5, &no_progress, &not_cancelled);
        let mut future = pin!(runner.read(REQUEST, request(), LIMIT));
        let ended = run_for(&clock, future.as_mut(), Duration::from_secs(60), 30);
        assert!(ended.is_none(), "a read still runs after half an hour");
        assert_eq!(clock.sleepers(), 0, "and no limit waits on the clock");
    }
    // A read that waits to start, for its place or a token, waits as long as it needs.
    let clock = FakeClock::default();
    let http = Scripted::new(&clock, vec![ok()]);
    let door = Door::default();
    let behind = BehindDoor {
        door: &door,
        inner: &http,
    };
    let random = FakeRandom::with_seed(3);
    let runner = retrier(&behind, &clock, &random, 5, &no_progress, &not_cancelled);
    let mut future = pin!(runner.read(REQUEST, request(), LIMIT));
    assert!(run_for(&clock, future.as_mut(), Duration::from_secs(60), 5).is_none());
    assert_eq!(clock.sleepers(), 0);
    door.open();
    let answered = run_for(&clock, future.as_mut(), Duration::ZERO, 1).unwrap();
    assert_eq!(answered.unwrap().attempts, 1);
}

#[test]
fn a_change_still_waiting_at_its_start_deadline_fails_and_nothing_is_sent() {
    covers!("ARC-052", "SEC-055");
    for idempotence in [Idempotence::Idempotent, Idempotence::NotIdempotent] {
        let clock = FakeClock::default();
        let start = clock.monotonic();
        let http = Scripted::new(&clock, vec![ok()]);
        let door = Door::default();
        let behind = BehindDoor {
            door: &door,
            inner: &http,
        };
        let random = FakeRandom::with_seed(3);
        let runner = retrier(&behind, &clock, &random, 5, &no_progress, &not_cancelled);
        let failure = run_advancing(
            &clock,
            runner.change(REQUEST, request(), LIMIT, change(idempotence, &clock)),
        )
        .unwrap_err();
        let error = failure.error();
        assert_eq!(error.category(), Category::Network);
        assert_eq!(error.code(), START_DEADLINE);
        assert_eq!(fact(&error, "waited_ms").as_deref(), Some("30000"));
        assert!(!failure.outcome_unknown(), "it wrote nothing");
        assert_eq!(failure.attempts(), 0, "no attempt started");
        assert_eq!(millis(start, clock.monotonic()), 30_000);
        // The door opens later: nothing goes, since the request was dropped.
        door.open();
        assert!(http.sent().is_empty());
        assert_eq!(clock.sleepers(), 0);
    }
}

#[test]
fn a_change_that_starts_before_its_deadline_is_not_held_to_it() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let http = Scripted::new(
        &clock,
        vec![Step::Answer(200, Vec::new(), String::from("{}"))],
    );
    let door = Door::default();
    let behind = BehindDoor {
        door: &door,
        inner: &http,
    };
    let random = FakeRandom::with_seed(3);
    let runner = retrier(&behind, &clock, &random, 5, &no_progress, &not_cancelled);
    let mut future = pin!(runner.change(
        REQUEST,
        request(),
        LIMIT,
        change(Idempotence::NotIdempotent, &clock)
    ));
    assert!(run_for(&clock, future.as_mut(), Duration::from_secs(29), 1).is_none());
    door.open();
    let answered = run_for(&clock, future.as_mut(), Duration::ZERO, 1).unwrap();
    assert_eq!(answered.unwrap().attempts, 1);
}

#[test]
fn each_attempt_of_a_change_carries_its_retry_cutoff_and_a_read_none() {
    covers!("ARC-052", "CON-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = write(&clock, vec![unavailable(), ok()], Idempotence::Idempotent);
    assert_eq!(result.unwrap().attempts, 2);
    assert_eq!(
        http.cutoffs(),
        [
            Some(RetryCutoff::AfterFirstSend(Duration::from_secs(60))),
            Some(RetryCutoff::At(
                start.saturating_add(Duration::from_secs(60))
            )),
        ]
    );
    let clock = FakeClock::default();
    let (result, http) = read(&clock, vec![unavailable(), ok()], 5);
    assert_eq!(result.unwrap().attempts, 2);
    assert_eq!(http.cutoffs(), [None, None]);
}

#[test]
fn the_final_error_carries_the_attempts_and_the_time_waited() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let (result, http) = read(&clock, (0..4).map(|_| unavailable()).collect(), 4);
    let failure = result.unwrap_err();
    let sent = http.sent();
    let error = failure.error();
    assert_eq!(fact(&error, "attempts").as_deref(), Some("4"));
    assert_eq!(
        error.fact("waited_ms"),
        Some(FactValue::Unsigned(millis(sent[0], sent[3])))
    );
    assert_eq!(fact(&error, "status").as_deref(), Some("503"));
    assert_eq!(fact(&error, "outcome"), None);
}

/// A stand-in of a Firestore database holding one document, which applies a write and, when told
/// to, drops the answer of the first and then accepts a write from another client (ARC-053).
struct LosesTheAnswer {
    value: Mutex<&'static str>,
    commits: Mutex<usize>,
}

impl HttpClient for LosesTheAnswer {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            admit(&EgressPolicy::fixed(), &request)?;
            let commits = {
                let mut commits = self.commits.lock().unwrap();
                *commits += 1;
                *commits
            };
            // Every commit of this test carries `exists: true` and the document exists, so it is
            // applied.
            *self.value.lock().unwrap() = "ours";
            if commits == 1 {
                // The answer is lost, and another client writes a newer value.
                *self.value.lock().unwrap() = "theirs";
                return Err(broken());
            }
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: Box::new(Empty),
            })
        })
    }
}

struct Empty;

impl BodyStream for Empty {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async { Ok(None) })
    }
}

#[test]
fn a_write_that_must_exist_is_not_retried_when_its_answer_is_lost_and_the_newer_value_stays() {
    covers!("ARC-053");
    let must_exist = WriteShape {
        operation: WriteOperation::Update,
        document: DocumentId::Given,
        precondition: WritePrecondition::Exists,
        field_transforms: false,
    };
    let run = |idempotence: Idempotence| {
        let clock = FakeClock::default();
        let standin = LosesTheAnswer {
            value: Mutex::new("before"),
            commits: Mutex::new(0),
        };
        let random = FakeRandom::with_seed(3);
        let runner = retrier(&standin, &clock, &random, 5, &no_progress, &not_cancelled);
        let result = run_advancing(
            &clock,
            runner.change(REQUEST, request(), LIMIT, change(idempotence, &clock)),
        );
        let value = *standin.value.lock().unwrap();
        let commits = *standin.commits.lock().unwrap();
        (result, value, commits)
    };
    let (result, value, commits) = run(commit_idempotence(&[must_exist]));
    let failure = result.unwrap_err();
    assert_eq!(commits, 1, "the write is not sent again");
    assert_eq!(value, "theirs", "the newer value stays");
    assert!(
        failure.outcome_unknown(),
        "settled by reading, not reported as failed"
    );
    assert_eq!(failure.error().category(), Category::Network);
    // What the rule prevents: a retry would write over the newer value.
    let (result, value, commits) = run(Idempotence::Idempotent);
    assert!(result.is_ok());
    assert_eq!((commits, value), (2, "ours"));
}

#[test]
fn the_runner_futures_can_move_between_threads() {
    covers!("ARC-041");
    fn sendable<T: Send>(_: &T) {}
    let clock = FakeClock::default();
    let http = Scripted::new(&clock, Vec::new());
    let random = FakeRandom::with_seed(3);
    let runner = retrier(&http, &clock, &random, 5, &no_progress, &not_cancelled);
    sendable(&runner.read(REQUEST, request(), LIMIT));
    sendable(&runner.change(
        REQUEST,
        request(),
        LIMIT,
        change(Idempotence::Idempotent, &clock),
    ));
}
