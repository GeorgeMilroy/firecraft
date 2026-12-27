//! The hurried clock of a test build (QA-057): the system clock, except that a wait longer than a
//! limit the test gives lasts only that limit, after which the clock has moved on by the whole
//! wait. An end-to-end test can so see what happens when the five minutes of a Google sign-in
//! (SEC-127) pass, without waiting five minutes. This module exists only in a build with the
//! test-only `testkit` feature, which no release build turns on (ARC-091, proven by
//! `cargo xtask layers`).
//!
//! No wait is cut short while the test build's browser still follows an address
//! ([`crate::test_browser`]): it would end before an answer that is on its way whenever the machine
//! is slower than the limit. The browser gives up on a peer that does not answer, so this ends.
//!
//! The limit comes from [`WAIT_LIMIT_VARIABLE`], in milliseconds; without it a test build's
//! program uses the [`SystemClock`] as a release build does. Both readings move on together, and
//! neither ever goes back: a jump only adds to how far the clock is ahead of the system's.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, UtcTime, error_code};
use firecraft_ports::{BoxFuture, Clock};

use crate::SystemClock;
use crate::test_browser::is_browsing;

/// The variable that gives the longest wait, in milliseconds, that a test build's program waits
/// in full. Only a build with the `testkit` feature reads it.
pub const WAIT_LIMIT_VARIABLE: &str = "FIRECRAFT_TEST_WAIT_LIMIT_MS";

/// The longest limit the variable may give: a minute.
const MAX_LIMIT_MS: u64 = 60_000;

/// How often a wait whose limit has passed looks whether the browser is done.
const LOOK: Duration = Duration::from_millis(5);

/// The system clock with waits cut to a limit (see the module documentation).
#[derive(Clone, Debug)]
pub struct HurriedClock {
    system: SystemClock,
    limit: Duration,
    /// How far, in nanoseconds, this clock is ahead of the system's.
    ahead: Arc<AtomicU64>,
}

impl HurriedClock {
    /// A clock whose waits last at most `limit`.
    #[must_use]
    pub fn new(limit: Duration) -> Self {
        Self {
            system: SystemClock::new(),
            limit,
            ahead: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The clock that [`WAIT_LIMIT_VARIABLE`] asks for, or `None` when the variable is not set.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `testkit.wait_limit_invalid` for a value that is not a whole
    /// number of milliseconds from 1 to 60,000: a test build refuses to start rather than run
    /// with a clock the test did not mean.
    pub fn from_environment() -> Result<Option<Self>, Error> {
        let Some(value) = std::env::var_os(WAIT_LIMIT_VARIABLE) else {
            return Ok(None);
        };
        let millis = value
            .to_str()
            .and_then(|text| text.parse::<u64>().ok())
            .filter(|millis| (1..=MAX_LIMIT_MS).contains(millis))
            .ok_or_else(|| {
                Error::new(
                    Category::InvalidInput,
                    error_code!("testkit.wait_limit_invalid"),
                )
            })?;
        Ok(Some(Self::new(Duration::from_millis(millis))))
    }

    fn ahead(&self) -> Duration {
        Duration::from_nanos(self.ahead.load(Ordering::SeqCst))
    }

    /// Moves the clock on to `deadline`, if it is not there already.
    fn jump_to(&self, deadline: MonotonicTime) {
        let behind = deadline.saturating_duration_since(self.monotonic());
        let nanos = u64::try_from(behind.as_nanos()).unwrap_or(u64::MAX);
        if nanos > 0 {
            // Two jumps at once may both add: the clock is then further ahead, never behind.
            let _ = self
                .ahead
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |ahead| {
                    Some(ahead.saturating_add(nanos))
                });
        }
    }
}

impl Clock for HurriedClock {
    fn now_utc(&self) -> UtcTime {
        self.system.now_utc().saturating_add(self.ahead())
    }

    fn monotonic(&self) -> MonotonicTime {
        self.system.monotonic().saturating_add(self.ahead())
    }

    /// Waits as [`SystemClock::sleep`] does, on the timer of the `tokio` runtime that polls it,
    /// but at most the limit at a time: when more than the limit is left, it waits the limit, and
    /// for the browser if that still follows an address, and then moves the clock on to the
    /// deadline. It completes only once [`Clock::monotonic`] has
    /// reached the deadline, and a wait already due on a later turn than its first poll.
    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
        let clock = self.clone();
        let deadline = clock.monotonic().saturating_add(duration);
        Box::pin(async move {
            if deadline <= clock.monotonic() {
                // Due already: complete on a later turn, as `SystemClock::sleep` does.
                PendOnce(false).await;
            }
            loop {
                let left = deadline.saturating_duration_since(clock.monotonic());
                if left.is_zero() {
                    return;
                }
                if left > clock.limit {
                    tokio::time::sleep(clock.limit).await;
                    while is_browsing() && clock.monotonic() < deadline {
                        tokio::time::sleep(LOOK).await;
                    }
                    clock.jump_to(deadline);
                } else {
                    tokio::time::sleep(left).await;
                }
            }
        })
    }
}

/// Pending once, waking its task inside that poll, then ready: a sleep dropped after it leaves no
/// wake-up behind.
struct PendOnce(bool);

impl Future for PendOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use firecraft_ports::Clock as _;
    use firecraft_testkit::clock::run;
    use firecraft_testkit::covers;

    use super::HurriedClock;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    }

    /// The port's conformance checks hold for the hurried clock too: it completes no wait before
    /// its deadline on its own reading, completes a zero wait on a later turn, and leaves nothing
    /// behind when dropped.
    #[test]
    fn the_hurried_clock_passes_the_conformance_checks() {
        covers!("QA-057", "ARC-020");
        let clock = HurriedClock::new(Duration::from_millis(5));
        let failures = runtime().block_on(run(&clock));
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Five minutes pass in a moment of real time, and both readings move on by them.
    #[test]
    fn a_long_wait_lasts_the_limit_and_moves_the_clock_on() {
        covers!("QA-057");
        let clock = HurriedClock::new(Duration::from_millis(20));
        let monotonic = clock.monotonic();
        let wall = clock.now_utc();
        let started = Instant::now();
        runtime().block_on(clock.sleep(Duration::from_secs(300)));
        assert!(started.elapsed() < Duration::from_secs(30));
        assert!(clock.monotonic().saturating_duration_since(monotonic) >= Duration::from_secs(300));
        let moved = clock
            .now_utc()
            .millis_since_epoch()
            .saturating_sub(wall.millis_since_epoch());
        // The wall reading is in whole milliseconds and comes from another system clock than the
        // monotonic one the jump is measured on, so it may fall short of the wait by a little.
        assert!(moved >= 299_000, "{moved}");
        // A wait within the limit is an ordinary one.
        let before = clock.monotonic();
        runtime().block_on(clock.sleep(Duration::from_millis(5)));
        let waited = clock.monotonic().saturating_duration_since(before);
        assert!(waited >= Duration::from_millis(5));
        assert!(waited < Duration::from_secs(300), "{waited:?}");
    }
}
