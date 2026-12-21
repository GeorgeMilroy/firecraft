//! The retry and backoff bounds of ARC-052 as properties (QA-061): for any seed of the random
//! source, any setting and any sequence of answers, the runner's schedule on the fake clock is
//! exactly the drawn delays, or the longer waits asked for, each within its bound; it never makes
//! more attempts than the setting, never starts one later than 60 seconds after the first, ends
//! the retries when a wait would go beyond that, and never retries a request that is not
//! idempotent (ARC-053).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts and times here are small and fixed by the test"
)]

use std::time::Duration;

use firecraft_ports::Clock;
use firecraft_ports::fakes::{FakeClock, FakeRandom};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::support::{REQUEST, Scripted, Step, millis, request, retrier, run_advancing};
use super::{Change, Idempotence, RETRY_WINDOW, RetryWait, delay_bound, draw_delay};

/// One answer of the script.
#[derive(Clone, Copy, Debug)]
enum Answer {
    /// 503 `UNAVAILABLE`: `Network`.
    Unavailable,
    /// 429 `RESOURCE_EXHAUSTED`: `Quota`.
    Quota,
    /// 429 with `Retry-After` of this many seconds.
    QuotaAfter(u64),
    /// 503 with a `RetryInfo` of this many milliseconds.
    RetryInfo(u64),
    /// The connection broke after the request left: `Network`, its outcome unknown for a change.
    Broken,
    /// 404: not retried.
    NotFound,
    /// 200.
    Ok,
}

impl Answer {
    fn step(self) -> Step {
        let error = |code: u16, status: &str, details: &str| {
            format!(r#"{{"error":{{"code":{code},"status":"{status}","details":[{details}]}}}}"#)
        };
        match self {
            Self::Unavailable => Step::Answer(503, Vec::new(), error(503, "UNAVAILABLE", "")),
            Self::Quota => Step::Answer(429, Vec::new(), error(429, "RESOURCE_EXHAUSTED", "")),
            Self::QuotaAfter(seconds) => Step::Answer(
                429,
                vec![("retry-after", seconds.to_string())],
                error(429, "RESOURCE_EXHAUSTED", ""),
            ),
            Self::RetryInfo(millis) => Step::Answer(
                503,
                Vec::new(),
                error(
                    503,
                    "UNAVAILABLE",
                    &format!(
                        r#"{{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"{}.{:03}s"}}"#,
                        millis / 1000,
                        millis % 1000
                    ),
                ),
            ),
            Self::Broken => Step::Fail,
            Self::NotFound => Step::Answer(404, Vec::new(), error(404, "NOT_FOUND", "")),
            Self::Ok => Step::Answer(200, Vec::new(), String::from("{}")),
        }
    }

    /// The wait the answer asks for.
    fn asked(self) -> Duration {
        match self {
            Self::QuotaAfter(seconds) => Duration::from_secs(seconds),
            Self::RetryInfo(millis) => Duration::from_millis(millis),
            _ => Duration::ZERO,
        }
    }

    /// Whether its category is one that is retried (`Quota`, `Network`).
    const fn retried(self) -> bool {
        !matches!(self, Self::NotFound | Self::Ok)
    }
}

fn answer() -> impl Strategy<Value = Answer> {
    prop_oneof![
        3 => Just(Answer::Unavailable),
        3 => Just(Answer::Quota),
        2 => (0_u64..45).prop_map(Answer::QuotaAfter),
        2 => (0_u64..40_000).prop_map(Answer::RetryInfo),
        2 => Just(Answer::Broken),
        1 => Just(Answer::NotFound),
        1 => Just(Answer::Ok),
    ]
}

fn no_progress(_: &RetryWait) {}

fn not_cancelled() -> bool {
    false
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn every_drawn_delay_is_within_its_bound(seed in any::<u64>(), retry in 0_u32..64) {
        covers!(P: "ARC-052", "QA-061");
        let random = FakeRandom::with_seed(seed);
        for _ in 0..8 {
            prop_assert!(draw_delay(&random, retry) <= delay_bound(retry));
        }
    }

    #[test]
    fn the_schedule_keeps_every_bound_of_the_retries(
        seed in any::<u64>(),
        attempts in 1_u8..=10,
        script in prop::collection::vec(answer(), 11),
        changes in any::<bool>(),
        idempotent in any::<bool>(),
    ) {
        covers!(P: "ARC-052", "QA-061");
        let clock = FakeClock::default();
        let http = Scripted::new(&clock, script.iter().map(|answer| answer.step()));
        let random = FakeRandom::with_seed(seed);
        let runner = retrier(&http, &clock, &random, attempts, &no_progress, &not_cancelled);
        let idempotence = if idempotent || !changes {
            Idempotence::Idempotent
        } else {
            Idempotence::NotIdempotent
        };
        let result = if changes {
            let change = Change {
                idempotence,
                start_by: clock.monotonic().saturating_add(Duration::from_secs(30)),
            };
            run_advancing(&clock, runner.change(REQUEST, request(), 1024, change))
        } else {
            run_advancing(&clock, runner.read(REQUEST, request(), 1024))
        };
        let sent = http.sent();
        let made = sent.len();
        prop_assert!(made >= 1);
        // Never more attempts than the setting, and none of a request that is not idempotent
        // after the first.
        prop_assert!(made <= usize::from(attempts));
        if idempotence == Idempotence::NotIdempotent {
            prop_assert_eq!(made, 1);
        }
        // No attempt started later than 60 seconds after the first.
        let first = sent[0];
        prop_assert!(sent.iter().all(|at| *at <= first.saturating_add(RETRY_WINDOW)));
        // Each wait is the drawn delay, within its bound, or the longer wait asked for.
        let replica = FakeRandom::with_seed(seed);
        for retry in 1..made {
            let drawn = draw_delay(&replica, u32::try_from(retry).unwrap());
            prop_assert!(drawn <= delay_bound(u32::try_from(retry).unwrap()));
            let asked = script[retry - 1].asked();
            let gap = sent[retry].saturating_duration_since(sent[retry - 1]);
            prop_assert_eq!(gap, drawn.max(asked));
            prop_assert!(gap >= asked, "a longer wait asked for is honoured");
        }
        let last = script[made - 1];
        match result {
            Ok(answered) => {
                prop_assert!(matches!(last, Answer::Ok));
                prop_assert_eq!(answered.attempts, u32::try_from(made).unwrap());
            }
            Err(failure) => {
                prop_assert!(!matches!(last, Answer::Ok));
                // Why it ended: a failure not retried, the setting, or a wait that would have
                // ended beyond the 60 seconds.
                if last.retried()
                    && idempotence == Idempotence::Idempotent
                    && made < usize::from(attempts)
                {
                    let drawn = draw_delay(&replica, u32::try_from(made).unwrap());
                    let resumes = sent[made - 1].saturating_add(drawn.max(last.asked()));
                    prop_assert!(resumes > first.saturating_add(RETRY_WINDOW));
                }
                // The facts of the final error.
                let error = failure.error();
                prop_assert_eq!(failure.attempts(), u32::try_from(made).unwrap());
                prop_assert_eq!(
                    error.fact("attempts").map(|value| value.to_string()),
                    Some(made.to_string())
                );
                prop_assert_eq!(
                    error.fact("waited_ms").map(|value| value.to_string()),
                    Some(millis(first, sent[made - 1]).to_string())
                );
                let broke = script[..made].iter().any(|answer| matches!(answer, Answer::Broken));
                prop_assert_eq!(failure.outcome_unknown(), changes && broke);
            }
        }
    }
}
