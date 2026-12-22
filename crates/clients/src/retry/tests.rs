//! The runner with the scripted client, the fake clock and a seeded random source: which
//! failures are retried, the waits an answer asks for, the limits of time, cancellation wherever
//! the request is, the start deadline and the time limit of a change, the withdrawal of a request
//! given up before it left, and the contract of ARC-053 against a stand-in that loses an answer.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts and times here are small and fixed by the test"
)]

use std::ops::ControlFlow;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use firecraft_model::{Category, Error, FactValue, MonotonicTime};
use firecraft_ports::fakes::{FakeClock, FakeRandom};
use firecraft_ports::http::admit;
use firecraft_ports::{
    BodyStream, BoxFuture, Clock, EgressPolicy, HttpClient, HttpRequest, HttpResponse,
    REQUEST_WITHDRAWN, RetryCutoff,
};
use firecraft_testkit::covers;

use super::support::{
    BehindDoor, Door, Leg, Piece, REQUEST, Scripted, Step, broken, millis, request, retrier,
    run_advancing, run_for,
};
use super::{
    ATTEMPT_ABANDONED, ATTEMPT_LIMIT, Change, ChangeWatch, DocumentId, Failure, Idempotence,
    RETRY_CANCELLED, RetryWait, START_DEADLINE, WAIT_SLICE, WriteOperation, WritePrecondition,
    WriteShape, commit_idempotence, delay_bound,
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

fn server_error(status: u16, name: &str) -> Step {
    Step::Answer(
        status,
        Vec::new(),
        format!(r#"{{"error":{{"code":{status},"status":"{name}"}}}}"#),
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
    // A change answered from 500 to 599 may have been applied (KC-622): its outcome is unknown.
    for (first, unknown) in [
        (unavailable(), true),
        (server_error(504, "DEADLINE_EXCEEDED"), true),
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
    // A RetryInfo detail, in a 503, whose body is the error alone or in an array (KC-627).
    let error = r#"{"error":{"code":503,"status":"UNAVAILABLE","details":[
        {"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"12.5s"}]}}"#;
    for body in [error.to_owned(), format!("[{error}]")] {
        let clock = FakeClock::default();
        let info = Step::Answer(503, Vec::new(), body);
        let (result, http) = read(&clock, vec![info, ok()], 5);
        assert_eq!(result.unwrap().attempts, 2);
        let sent = http.sent();
        assert_eq!(
            sent[1].saturating_duration_since(sent[0]),
            Duration::from_millis(12_500)
        );
    }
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

/// A change answered from 500 to 599 may have been applied: a deadline or an internal error can
/// answer a change that took effect (KC-622, JOB-260). A retry that succeeds settles it; one that
/// is refused, or none, leaves the outcome unknown; a read is never unknown.
#[test]
fn a_change_answered_with_a_server_error_has_an_unknown_outcome_until_a_retry_succeeds() {
    covers!("ARC-053", "ARC-052");
    // 503, then a success: the change is done.
    let clock = FakeClock::default();
    let (result, http) = write(&clock, vec![unavailable(), ok()], Idempotence::Idempotent);
    assert_eq!(result.unwrap().attempts, 2);
    assert_eq!(http.sent().len(), 2);
    // 500, then a retry refused because the first may have been applied: unknown, whatever the
    // retry said.
    for refused in [
        server_error(412, "FAILED_PRECONDITION"),
        server_error(409, "ALREADY_EXISTS"),
    ] {
        let clock = FakeClock::default();
        let (result, http) = write(
            &clock,
            vec![server_error(500, "INTERNAL"), refused, ok()],
            Idempotence::Idempotent,
        );
        let failure = result.unwrap_err();
        assert_eq!(http.sent().len(), 2);
        assert!(failure.outcome_unknown());
        assert_eq!(
            fact(&failure.error(), "outcome").as_deref(),
            Some("unknown")
        );
    }
    // 504 on a change that may not be retried: one attempt, unknown.
    let clock = FakeClock::default();
    let (result, http) = write(
        &clock,
        vec![server_error(504, "DEADLINE_EXCEEDED"), ok()],
        Idempotence::NotIdempotent,
    );
    let failure = result.unwrap_err();
    assert_eq!(http.sent().len(), 1);
    assert!(failure.outcome_unknown());
    assert_eq!(
        fact(&failure.error(), "outcome").as_deref(),
        Some("unknown")
    );
    // 503 on a read: retried, and never unknown.
    let clock = FakeClock::default();
    let (result, http) = read(&clock, vec![unavailable(), unavailable()], 2);
    let failure = result.unwrap_err();
    assert_eq!(http.sent().len(), 2);
    assert!(!failure.outcome_unknown());
    assert_eq!(fact(&failure.error(), "outcome"), None);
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
    // A refusal whose body breaks off is read by its status: from 400 to 499 nothing was
    // applied; from 500 to 599 it may have been (KC-622).
    for (status, code, unknown) in [
        (409, "google.already_exists", false),
        (503, "google.unavailable", true),
    ] {
        let clock = FakeClock::default();
        let (result, _) = write(
            &clock,
            vec![Step::BreaksOff(status)],
            Idempotence::NotIdempotent,
        );
        let failure = result.unwrap_err();
        assert_eq!(failure.outcome_unknown(), unknown, "{status}");
        assert_eq!(failure.error().code().as_str(), code);
    }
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
        // No limit waits on the clock: only the next look at the cancellation.
        assert_eq!(clock.sleepers(), 1);
        assert!(clock.nearest_sleeper() <= Some(WAIT_SLICE));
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
    assert_eq!(clock.sleepers(), 1);
    assert!(clock.nearest_sleeper() <= Some(WAIT_SLICE));
    door.open();
    let answered = run_for(&clock, future.as_mut(), Duration::ZERO, 1).unwrap();
    assert_eq!(answered.unwrap().attempts, 1);
}

#[test]
fn a_change_still_waiting_at_its_start_deadline_fails_and_nothing_is_sent() {
    covers!("ARC-052");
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

// ----- The start deadline, polled late ------------------------------------------------------

/// A change first polled a second after its deadline (its entry took long to write, the device
/// slept) is not sent, though nothing stands in its way.
#[test]
fn a_change_first_polled_after_its_start_deadline_is_not_sent() {
    covers!("ARC-052");
    for idempotence in [Idempotence::Idempotent, Idempotence::NotIdempotent] {
        let clock = FakeClock::default();
        let start_by = clock.monotonic().saturating_add(Duration::from_secs(30));
        clock.advance(Duration::from_secs(31));
        let http = Scripted::new(&clock, vec![ok()]);
        let random = FakeRandom::with_seed(3);
        let runner = retrier(&http, &clock, &random, 5, &no_progress, &not_cancelled);
        let change = Change {
            idempotence,
            start_by,
        };
        let failure =
            run_advancing(&clock, runner.change(REQUEST, request(), LIMIT, change)).unwrap_err();
        assert!(http.sent().is_empty(), "nothing was sent");
        let error = failure.error();
        assert_eq!(error.category(), Category::Network);
        assert_eq!(error.code(), START_DEADLINE);
        assert_eq!(fact(&error, "waited_ms").as_deref(), Some("0"));
        assert_eq!(fact(&error, "outcome"), None);
        assert_eq!(failure.attempts(), 0);
    }
}

/// The gate opens, and the deadline passes, before the same late wake-up: the request is not
/// polled again, so it is not sent.
#[test]
fn a_change_whose_gate_opens_on_the_wake_up_that_finds_its_deadline_passed_is_not_sent() {
    covers!("ARC-052", "ARC-044");
    let clock = FakeClock::default();
    let http = Scripted::new(&clock, vec![ok()]);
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
    assert!(run_for(&clock, future.as_mut(), Duration::ZERO, 1).is_none());
    clock.advance(Duration::from_millis(30_100));
    door.open();
    let failure = run_for(&clock, future.as_mut(), Duration::ZERO, 1)
        .unwrap()
        .unwrap_err();
    assert_eq!(failure.error().code(), START_DEADLINE);
    assert!(http.sent().is_empty());
}

// ----- Retries that cannot start in time ----------------------------------------------------

/// A retry of a read is held to the sixty seconds too: one still waiting in the gate then is not
/// sent, and the retries end with the error of the attempt before it.
#[test]
fn a_retry_of_a_read_still_waiting_sixty_seconds_after_the_first_attempt_is_not_sent() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = read(
        &clock,
        vec![
            unavailable(),
            Step::Gated(Duration::from_secs(3600), Box::new(ok())),
        ],
        5,
    );
    let failure = result.unwrap_err();
    assert_eq!(http.sent(), [start], "the retry was not sent");
    assert_eq!(failure.error().code().as_str(), "google.unavailable");
    assert_eq!(failure.attempts(), 1);
    assert_eq!(millis(start, clock.monotonic()), 60_000);
}

/// A change whose earlier attempt left and whose retry cannot start in time ends with that
/// attempt's error: never with `network.start_deadline`, which would say that nothing was
/// written, and with the outcome unknown when that attempt left without a whole answer.
#[test]
fn a_retry_of_a_change_that_cannot_start_reports_the_attempt_before_it() {
    covers!("ARC-052");
    for (first, code, unknown) in [
        (Step::Fail, "test.connection_broken", true),
        (unavailable(), "google.unavailable", true),
        (quota(Vec::new()), "google.quota", false),
    ] {
        let clock = FakeClock::default();
        let (result, http) = write(
            &clock,
            vec![
                first,
                Step::Gated(Duration::from_secs(3600), Box::new(ok())),
            ],
            Idempotence::Idempotent,
        );
        let failure = result.unwrap_err();
        let error = failure.error();
        assert_eq!(http.sent().len(), 1);
        assert_ne!(error.code(), START_DEADLINE, "an attempt left");
        assert_eq!(error.code().as_str(), code);
        assert_eq!(failure.outcome_unknown(), unknown);
        assert_eq!(
            fact(&error, "outcome").as_deref(),
            unknown.then_some("unknown")
        );
    }
}

/// A change that fails before any attempt leaves (no token could be had) wrote nothing: its
/// outcome is known, whether it is retried or not.
#[test]
fn a_change_that_fails_before_it_leaves_has_a_known_outcome() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let (result, http) = write(&clock, vec![Step::FailUnsent], Idempotence::NotIdempotent);
    let failure = result.unwrap_err();
    assert!(http.sent().is_empty());
    assert_eq!(failure.error().code().as_str(), "test.no_token");
    assert!(!failure.outcome_unknown());
    assert_eq!(fact(&failure.error(), "outcome"), None);
    // Retried while idempotent, and still known when every attempt failed so.
    let clock = FakeClock::default();
    let (result, http) = write(
        &clock,
        (0..5).map(|_| Step::FailUnsent).collect(),
        Idempotence::Idempotent,
    );
    let failure = result.unwrap_err();
    assert!(http.sent().is_empty());
    assert!(!failure.outcome_unknown());
    // One that left before stays unknown, whatever came after.
    let clock = FakeClock::default();
    let (result, _) = write(
        &clock,
        vec![Step::Fail, Step::FailUnsent, Step::FailUnsent],
        Idempotence::Idempotent,
    );
    assert!(result.unwrap_err().outcome_unknown());
}

// ----- The sixty seconds of an attempt of a change ------------------------------------------

/// A redirect hop is part of its attempt: the sixty seconds run from the first send.
#[test]
fn a_redirect_hop_does_not_restart_the_sixty_seconds_of_an_attempt() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = write(
        &clock,
        vec![Step::Hop(Duration::from_secs(50)), Step::Hang],
        Idempotence::NotIdempotent,
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().code(), ATTEMPT_ABANDONED);
    assert!(failure.outcome_unknown());
    assert_eq!(millis(start, clock.monotonic()), 60_000);
    assert_eq!(
        http.legs(),
        [
            (start, Leg::Attempt),
            (start.saturating_add(Duration::from_secs(50)), Leg::Hop)
        ]
    );
}

/// The send that follows a renewal is given sixty seconds of its own, from its own start.
#[test]
fn the_retry_after_a_renewal_of_a_change_is_given_sixty_seconds_of_its_own() {
    covers!("ARC-052", "CON-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = write(
        &clock,
        vec![
            Step::Rejected {
                after: Duration::from_secs(1),
                renewal: Duration::from_secs(10),
            },
            Step::Hang,
        ],
        Idempotence::NotIdempotent,
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().code(), ATTEMPT_ABANDONED);
    assert!(failure.outcome_unknown());
    assert_eq!(
        failure.attempts(),
        1,
        "the retry after a renewal is not counted"
    );
    let renewed = start.saturating_add(Duration::from_secs(11));
    assert_eq!(
        http.legs(),
        [(start, Leg::Attempt), (renewed, Leg::Renewed)]
    );
    assert_eq!(clock.monotonic(), renewed.saturating_add(ATTEMPT_LIMIT));
}

/// The time between a rejection and the retry after the renewal is the token client's, not the
/// send's: a renewal that outlasts the first send's sixty seconds does not make the rejected
/// attempt one abandoned with its outcome unknown.
#[test]
fn the_time_a_renewal_takes_is_not_counted_against_the_rejected_send() {
    covers!("ARC-052", "CON-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = write(
        &clock,
        vec![
            Step::SlowRenewal {
                after: Duration::from_secs(5),
                renewal: Duration::from_secs(70),
            },
            Step::Late(Duration::from_secs(10), Box::new(ok())),
        ],
        Idempotence::NotIdempotent,
    );
    let answered = result.unwrap();
    assert_eq!(answered.attempts, 1);
    assert_eq!(http.legs().len(), 2);
    assert_eq!(millis(start, clock.monotonic()), 85_000);
}

/// A rejection whose renewal cannot end before the cut-off is the answer: the rejected attempt's
/// `Auth` error, which wrote nothing, and the retry is never sent.
#[test]
fn a_change_whose_renewal_outlasts_the_cutoff_ends_with_the_rejection() {
    covers!("ARC-052", "CON-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, http) = write(
        &clock,
        vec![
            Step::Rejected {
                after: Duration::from_secs(5),
                renewal: Duration::from_secs(70),
            },
            ok(),
        ],
        Idempotence::Idempotent,
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().category(), Category::Auth);
    assert!(!failure.outcome_unknown(), "the rejection wrote nothing");
    assert_eq!(http.sent(), [start]);
    assert_eq!(millis(start, clock.monotonic()), 60_000);
}

// ----- Cancellation ----------------------------------------------------------------------

/// Runs a change of `steps` that the user cancels `after` its start.
fn write_cancelled(
    clock: &FakeClock,
    steps: Vec<Step>,
    idempotence: Idempotence,
    after: Duration,
) -> (Result<super::Answered, Failure>, Scripted) {
    let http = Scripted::new(clock, steps);
    let random = FakeRandom::with_seed(3);
    let at = clock.monotonic().saturating_add(after);
    let cancelled = || clock.monotonic() >= at;
    let runner = retrier(&http, clock, &random, 5, &no_progress, &cancelled);
    let result = run_advancing(
        clock,
        runner.change(REQUEST, request(), LIMIT, change(idempotence, clock)),
    );
    (result, http)
}

/// A request still waiting to leave, in the gate or for a token, is withdrawn within a slice of
/// the cancellation, and nothing is sent, then or later.
#[test]
fn cancelling_a_request_that_waits_to_leave_withdraws_it_and_sends_nothing() {
    covers!("ARC-037", "ARC-052");
    for is_change in [true, false] {
        let clock = FakeClock::default();
        let start = clock.monotonic();
        let http = Scripted::new(&clock, vec![ok()]);
        let door = Door::default();
        let behind = BehindDoor {
            door: &door,
            inner: &http,
        };
        let random = FakeRandom::with_seed(3);
        let at = start.saturating_add(Duration::from_millis(5_200));
        let cancelled = || clock.monotonic() >= at;
        let runner = retrier(&behind, &clock, &random, 5, &no_progress, &cancelled);
        let failure = if is_change {
            run_advancing(
                &clock,
                runner.change(
                    REQUEST,
                    request(),
                    LIMIT,
                    change(Idempotence::Idempotent, &clock),
                ),
            )
        } else {
            run_advancing(&clock, runner.read(REQUEST, request(), LIMIT))
        }
        .unwrap_err();
        assert_eq!(failure.error().code(), RETRY_CANCELLED);
        assert_eq!(failure.error().category(), Category::Cancelled);
        assert_eq!(failure.attempts(), 0);
        assert!(!failure.outcome_unknown());
        assert!(
            millis(at, clock.monotonic()) <= 500,
            "ended {} ms after the cancellation",
            millis(at, clock.monotonic())
        );
        door.open();
        assert!(http.sent().is_empty());
        assert_eq!(clock.sleepers(), 0);
    }
}

/// A read that is out is dropped within a slice of the cancellation.
#[test]
fn cancelling_a_read_that_is_out_drops_it_at_once() {
    covers!("ARC-037", "ARC-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let http = Scripted::new(&clock, vec![Step::Hang, ok()]);
    let random = FakeRandom::with_seed(3);
    let at = start.saturating_add(Duration::from_secs(7));
    let cancelled = || clock.monotonic() >= at;
    let runner = retrier(&http, &clock, &random, 5, &no_progress, &cancelled);
    let failure = run_advancing(&clock, runner.read(REQUEST, request(), LIMIT)).unwrap_err();
    assert_eq!(failure.error().code(), RETRY_CANCELLED);
    assert_eq!(failure.attempts(), 1);
    assert!(!failure.outcome_unknown());
    assert!(millis(at, clock.monotonic()) <= 500);
    assert_eq!(http.sent().len(), 1);
    assert_eq!(clock.sleepers(), 0);
}

/// A change that is out when the user cancels is not dropped: the runner waits for that
/// attempt's answer within its sixty seconds, sends nothing further, and reports what the attempt
/// gave, its outcome unknown whenever it left without a whole answer.
#[test]
fn cancelling_a_change_that_is_out_waits_for_its_answer_and_sends_nothing_more() {
    covers!("ARC-037", "ARC-052");
    let five = Duration::from_secs(5);
    // Its answer, a success.
    let clock = FakeClock::default();
    let (result, http) = write_cancelled(
        &clock,
        vec![Step::Late(Duration::from_secs(20), Box::new(ok())), ok()],
        Idempotence::Idempotent,
        five,
    );
    assert_eq!(result.unwrap().attempts, 1);
    assert_eq!(http.sent().len(), 1);
    assert_eq!(millis(MonotonicTime::ORIGIN, clock.monotonic()), 20_000);
    // A failure after it left: unknown, and not retried though the change is idempotent.
    let clock = FakeClock::default();
    let (result, http) = write_cancelled(
        &clock,
        vec![
            Step::Late(Duration::from_secs(20), Box::new(Step::Fail)),
            ok(),
        ],
        Idempotence::Idempotent,
        five,
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().code().as_str(), "test.connection_broken");
    assert!(failure.outcome_unknown());
    assert_eq!(http.sent().len(), 1);
    // An error answer from 400 to 499: known, and not retried.
    let clock = FakeClock::default();
    let (result, http) = write_cancelled(
        &clock,
        vec![
            Step::Late(Duration::from_secs(20), Box::new(quota(Vec::new()))),
            ok(),
        ],
        Idempotence::Idempotent,
        five,
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().code().as_str(), "google.quota");
    assert!(!failure.outcome_unknown());
    assert_eq!(http.sent().len(), 1);
    // No answer: abandoned at its sixty seconds, unknown.
    let clock = FakeClock::default();
    let (result, http) = write_cancelled(
        &clock,
        vec![Step::Hang, ok()],
        Idempotence::Idempotent,
        five,
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().code(), ATTEMPT_ABANDONED);
    assert!(failure.outcome_unknown());
    assert_eq!(http.sent().len(), 1);
    assert_eq!(
        clock.monotonic(),
        MonotonicTime::ORIGIN.saturating_add(ATTEMPT_LIMIT)
    );
}

/// A change whose send was rejected and that waits for its renewal has nothing out: it is
/// withdrawn within a slice of the cancellation, the retry is never sent, and the rejection wrote
/// nothing.
#[test]
fn cancelling_a_change_that_waits_for_its_renewal_withdraws_it() {
    covers!("ARC-037", "ARC-052", "CON-052");
    let clock = FakeClock::default();
    let (result, http) = write_cancelled(
        &clock,
        vec![
            Step::Rejected {
                after: Duration::from_secs(5),
                renewal: Duration::from_secs(30),
            },
            ok(),
        ],
        Idempotence::Idempotent,
        Duration::from_secs(10),
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().code(), RETRY_CANCELLED);
    assert_eq!(failure.attempts(), 1);
    assert!(!failure.outcome_unknown());
    assert!(millis(MonotonicTime::ORIGIN, clock.monotonic()) <= 10_500);
    assert_eq!(http.legs().len(), 1, "the retry was never sent");
}

/// A caller that drops the runner's future learns from the watch whether an attempt left: one
/// that did leaves the change's outcome unknown (JOB-260); one still waiting to leave wrote
/// nothing.
#[test]
fn the_watch_of_a_change_says_whether_an_attempt_left_when_the_future_is_dropped() {
    covers!("ARC-037");
    let clock = FakeClock::default();
    let http = Scripted::new(&clock, vec![Step::Hang]);
    let door = Door::default();
    let behind = BehindDoor {
        door: &door,
        inner: &http,
    };
    let random = FakeRandom::with_seed(3);
    let runner = retrier(&behind, &clock, &random, 5, &no_progress, &not_cancelled);
    let watch = ChangeWatch::new();
    {
        let mut future = pin!(runner.change_watched(
            REQUEST,
            request(),
            LIMIT,
            change(Idempotence::NotIdempotent, &clock),
            &watch,
        ));
        assert!(run_for(&clock, future.as_mut(), Duration::from_secs(1), 3).is_none());
        assert!(!watch.left(), "it waits at the door");
    }
    assert!(!watch.left(), "dropped before it left: nothing was written");
    door.open();
    assert!(http.sent().is_empty());
    let clone = watch.clone();
    {
        let mut future = pin!(runner.change_watched(
            REQUEST,
            request(),
            LIMIT,
            change(Idempotence::NotIdempotent, &clock),
            &watch,
        ));
        assert!(run_for(&clock, future.as_mut(), Duration::from_secs(1), 3).is_none());
    }
    assert!(clone.left(), "dropped while out: the outcome is unknown");
    assert_eq!(format!("{watch:?}"), "ChangeWatch { left: true }");
}

// ----- Withdrawal: given up before it left, never sent afterwards ---------------------------

/// An adapter that admits on a task of its own: it keeps the request it was given and admits it
/// only when the test says so.
#[derive(Default)]
struct Deferred {
    kept: Mutex<Vec<HttpRequest>>,
}

impl Deferred {
    /// Admits the request it keeps, as the adapter's own task would.
    fn admit_now(&self) -> Result<(), Error> {
        let kept = self.kept.lock().unwrap();
        admit(&EgressPolicy::fixed(), &kept[0]).map(|_| ())
    }
}

impl HttpClient for Deferred {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        self.kept.lock().unwrap().push(request);
        Box::pin(std::future::pending())
    }
}

/// An adapter that admits only after the runner gave the request up (its start deadline, a
/// cancellation) is refused, and nothing is sent: the runner's "nothing was sent" holds whatever
/// task the adapter admits on.
#[test]
fn an_adapter_that_admits_after_the_runner_gave_up_sends_nothing() {
    covers!("ARC-052", "ARC-037");
    for cancel in [false, true] {
        let clock = FakeClock::default();
        let adapter = Deferred::default();
        let random = FakeRandom::with_seed(3);
        let at = MonotonicTime::ORIGIN.saturating_add(Duration::from_secs(3));
        let cancelled = || cancel && clock.monotonic() >= at;
        let runner = retrier(&adapter, &clock, &random, 5, &no_progress, &cancelled);
        let failure = run_advancing(
            &clock,
            runner.change(
                REQUEST,
                request(),
                LIMIT,
                change(Idempotence::NotIdempotent, &clock),
            ),
        )
        .unwrap_err();
        let expected = if cancel {
            RETRY_CANCELLED
        } else {
            START_DEADLINE
        };
        assert_eq!(failure.error().code(), expected);
        let refused = adapter.admit_now().unwrap_err();
        assert_eq!(refused.code(), REQUEST_WITHDRAWN);
        assert_eq!(refused.category(), Category::Cancelled);
        let kept = adapter.kept.lock().unwrap();
        let departures = kept[0].departures().unwrap();
        assert_eq!(departures.sent(), 0);
        assert!(departures.withdrawn());
    }
}

/// An adapter that admitted on its own task before the runner looked again, past the deadline:
/// the withdrawal fails, and the attempt is one that left, given its sixty seconds and an unknown
/// outcome, never reported as not sent.
#[test]
fn a_request_admitted_before_its_withdrawal_is_one_that_left() {
    covers!("ARC-052");
    let clock = FakeClock::default();
    let adapter = Deferred::default();
    let random = FakeRandom::with_seed(3);
    let runner = retrier(&adapter, &clock, &random, 5, &no_progress, &not_cancelled);
    let mut future = pin!(runner.change(
        REQUEST,
        request(),
        LIMIT,
        change(Idempotence::Idempotent, &clock)
    ));
    assert!(run_for(&clock, future.as_mut(), Duration::from_secs(1), 10).is_none());
    adapter.admit_now().unwrap();
    // The runner looks again only after the deadline.
    clock.advance(Duration::from_secs(25));
    let failure = run_advancing(&clock, future).unwrap_err();
    let error = failure.error();
    assert_eq!(error.code(), ATTEMPT_ABANDONED);
    assert!(failure.outcome_unknown());
    assert_eq!(failure.attempts(), 1);
    assert_eq!(millis(MonotonicTime::ORIGIN, clock.monotonic()), 95_000);
}

// ----- a read handed on as it arrives -----------------------------------------------------------

/// What a sink was handed, and when by the fake clock.
type Handed = Vec<(MonotonicTime, Vec<u8>)>;

/// Runs a streamed read of the scripted `steps` within `limit` bytes, the sink stopping after
/// `stop_after` chunks when one is given and the user cancelling at `cancel_at` when one is.
fn read_streamed(
    clock: &FakeClock,
    steps: Vec<Step>,
    limit: usize,
    stop_after: Option<usize>,
    cancel_at: Option<Duration>,
) -> (Result<super::Streamed, Failure>, Handed, Scripted) {
    let http = Scripted::new(clock, steps);
    let random = FakeRandom::with_seed(3);
    let start = clock.monotonic();
    let cancelled = || cancel_at.is_some_and(|at| clock.monotonic() >= start.saturating_add(at));
    let runner = retrier(&http, clock, &random, 5, &no_progress, &cancelled);
    let mut handed = Vec::new();
    let mut sink = |chunk: &[u8]| {
        handed.push((clock.monotonic(), chunk.to_vec()));
        if stop_after.is_some_and(|after| handed.len() >= after) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let result = run_advancing(
        clock,
        runner.read_streamed(REQUEST, request(), limit, &mut sink),
    );
    (result, handed, http)
}

fn pieces(pieces: Vec<Piece>) -> Step {
    Step::Pieces(200, Vec::new(), pieces)
}

#[test]
fn a_streamed_read_hands_each_piece_on_as_it_arrives() {
    covers!("SEC-061", "ARC-052");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, handed, http) = read_streamed(
        &clock,
        vec![pieces(vec![
            Piece::text("[{"),
            Piece::Wait(Duration::from_secs(5)),
            Piece::text("}]"),
        ])],
        LIMIT,
        None,
        None,
    );
    let streamed = result.unwrap();
    assert_eq!(streamed.status, 200);
    assert_eq!(streamed.bytes, 4);
    assert!(!streamed.stopped);
    assert_eq!(streamed.attempts, 1);
    assert_eq!(http.sent().len(), 1);
    // The first piece was handed on before the second arrived.
    assert_eq!(
        handed,
        [
            (start, b"[{".to_vec()),
            (start.saturating_add(Duration::from_secs(5)), b"}]".to_vec()),
        ]
    );
}

#[test]
fn a_sink_that_stops_is_handed_nothing_more() {
    covers!("SEC-061");
    let clock = FakeClock::default();
    let (result, handed, _) = read_streamed(
        &clock,
        vec![pieces(vec![
            Piece::text("[{"),
            Piece::Wait(Duration::from_secs(5)),
            Piece::text("}]"),
        ])],
        LIMIT,
        Some(1),
        None,
    );
    let streamed = result.unwrap();
    assert!(streamed.stopped);
    assert_eq!(streamed.bytes, 2);
    assert_eq!(handed.len(), 1);
}

#[test]
fn a_streamed_answer_is_refused_once_it_passes_its_limit_while_it_arrives() {
    covers!("SEC-061");
    // The piece that would pass the limit is never handed on.
    let clock = FakeClock::default();
    let (result, handed, _) = read_streamed(
        &clock,
        vec![pieces(vec![
            Piece::text("[{"),
            Piece::Wait(Duration::from_secs(5)),
            Piece::text("}]"),
        ])],
        3,
        None,
        None,
    );
    assert_eq!(
        result.unwrap_err().error().code().as_str(),
        "http.body_too_large"
    );
    assert_eq!(handed.len(), 1);
    // A length announced above the limit is refused before a byte is read.
    let clock = FakeClock::default();
    let (result, handed, _) = read_streamed(
        &clock,
        vec![Step::Pieces(
            200,
            vec![("content-length", String::from("100"))],
            vec![Piece::text("[]")],
        )],
        10,
        None,
        None,
    );
    assert_eq!(
        result.unwrap_err().error().code().as_str(),
        "http.body_too_large"
    );
    assert!(handed.is_empty());
}

#[test]
fn a_streamed_read_is_retried_only_while_nothing_of_its_body_was_handed_on() {
    covers!("ARC-052", "ARC-053");
    // Broken off before a byte arrived: retried, and the retry's body handed on once.
    let clock = FakeClock::default();
    let (result, handed, http) = read_streamed(
        &clock,
        vec![
            pieces(vec![Piece::Wait(Duration::from_secs(1)), Piece::Break]),
            pieces(vec![Piece::text("[]")]),
        ],
        LIMIT,
        None,
        None,
    );
    assert_eq!(result.unwrap().attempts, 2);
    assert_eq!(http.sent().len(), 2);
    assert_eq!(handed.len(), 1);
    // Broken off after a piece was handed on: the read ends, the sink keeping what arrived.
    let clock = FakeClock::default();
    let (result, handed, http) = read_streamed(
        &clock,
        vec![
            pieces(vec![Piece::text("[{"), Piece::Break]),
            pieces(vec![Piece::text("[]")]),
        ],
        LIMIT,
        None,
        None,
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().code().as_str(), "test.connection_broken");
    assert_eq!(failure.attempts(), 1);
    assert!(!failure.outcome_unknown());
    assert_eq!(http.sent().len(), 1);
    assert_eq!(handed.len(), 1);
}

#[test]
fn cancelling_a_streamed_read_ends_it_while_its_body_arrives() {
    covers!("ARC-037");
    let clock = FakeClock::default();
    let start = clock.monotonic();
    let (result, handed, http) = read_streamed(
        &clock,
        vec![
            pieces(vec![
                Piece::text("[{"),
                Piece::Wait(Duration::from_secs(600)),
                Piece::text("}]"),
            ]),
            ok(),
        ],
        LIMIT,
        None,
        Some(Duration::from_secs(10)),
    );
    let failure = result.unwrap_err();
    assert_eq!(failure.error().category(), Category::Cancelled);
    assert_eq!(handed.len(), 1);
    assert_eq!(http.sent().len(), 1);
    assert!(clock.monotonic() < start.saturating_add(Duration::from_secs(12)));
}
