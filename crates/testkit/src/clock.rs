//! The conformance checks of the `Clock` port's `sleep`: one set of checks, written against the
//! port alone, that the fake clock, the desktop clock and the browser's clock each run, so that
//! a wait behaves the same whichever clock measures it.
//!
//! An adapter's test awaits [`run`] with its clock, on whatever drives that clock's sleeps (a
//! `tokio` runtime with its timer, the browser's event loop, or a loop that advances the fake
//! clock whenever the checks have nothing else to do), and asserts that no check failed.
//!
//! What the checks hold every clock to, from the port's documentation:
//!
//! - a sleep completes no earlier than asked, by the clock's own [`Clock::monotonic`];
//! - a sleep of zero does not complete in its first poll;
//! - a sleep dropped before it completed wakes nothing afterwards;
//! - of two sleeps, the one with the earlier deadline is complete whenever the later one is,
//!   even when it was asked second.
//!
//! The real waits are tens of milliseconds, and no check has an upper bound: a loaded machine,
//! or a browser that slows a hidden tab's timers, makes a check slower, never failed.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use firecraft_ports::{BoxFuture, Clock};

/// A check that failed, by its name in [`CHECKS`].
#[derive(Clone, PartialEq, Eq)]
pub struct Failure {
    /// The check's name.
    pub check: &'static str,
    /// What was found instead of what was expected.
    pub message: String,
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.check, self.message)
    }
}

/// One check: it gets the clock and says what it found when it fails.
pub type Check =
    for<'c> fn(&'c dyn Clock) -> Pin<Box<dyn Future<Output = Result<(), String>> + 'c>>;

/// Every check, by name.
pub const CHECKS: &[(&str, Check)] = &[
    ("no_earlier_than_asked", |clock| {
        Box::pin(no_earlier_than_asked(clock))
    }),
    ("zero_completes_on_a_later_turn", |clock| {
        Box::pin(zero_completes_on_a_later_turn(clock))
    }),
    ("a_dropped_sleep_wakes_nothing", |clock| {
        Box::pin(a_dropped_sleep_wakes_nothing(clock))
    }),
    ("sleeps_complete_in_deadline_order", |clock| {
        Box::pin(sleeps_complete_in_deadline_order(clock))
    }),
];

/// Runs every check against `clock`, one after another, and returns those that failed.
pub async fn run(clock: &dyn Clock) -> Vec<Failure> {
    let mut failures = Vec::new();
    for (check, body) in CHECKS {
        if let Err(message) = body(clock).await {
            failures.push(Failure { check, message });
        }
    }
    failures
}

/// Counts the wake-ups it is given.
#[derive(Default)]
struct WakeCount(AtomicUsize);

impl Wake for WakeCount {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Polls `future` once, with the waker of the task that runs the check.
async fn poll_once(future: &mut BoxFuture<'static, ()>) -> bool {
    std::future::poll_fn(|context| Poll::Ready(future.as_mut().poll(context).is_ready())).await
}

async fn no_earlier_than_asked(clock: &dyn Clock) -> Result<(), String> {
    for millis in [0_u64, 1, 15] {
        let asked = Duration::from_millis(millis);
        let start = clock.monotonic();
        clock.sleep(asked).await;
        let slept = clock.monotonic().saturating_duration_since(start);
        if slept < asked {
            return Err(format!("a sleep of {asked:?} completed after {slept:?}"));
        }
    }
    Ok(())
}

async fn zero_completes_on_a_later_turn(clock: &dyn Clock) -> Result<(), String> {
    let mut sleep = clock.sleep(Duration::ZERO);
    if poll_once(&mut sleep).await {
        return Err(String::from("a sleep of zero completed in its first poll"));
    }
    sleep.await;
    Ok(())
}

async fn a_dropped_sleep_wakes_nothing(clock: &dyn Clock) -> Result<(), String> {
    let count = Arc::new(WakeCount::default());
    let waker = Waker::from(Arc::clone(&count));
    let mut dropped = clock.sleep(Duration::from_millis(5));
    // Polled with a waker of its own, so that any wake-up it causes later is counted.
    if dropped
        .as_mut()
        .poll(&mut Context::from_waker(&waker))
        .is_ready()
    {
        return Err(String::from("a sleep of 5 ms completed in its first poll"));
    }
    drop(dropped);
    let woken_by_the_first_poll = count.0.load(Ordering::SeqCst);
    // Long past the dropped sleep's deadline.
    clock.sleep(Duration::from_millis(25)).await;
    let woken = count.0.load(Ordering::SeqCst);
    if woken > woken_by_the_first_poll {
        return Err(format!(
            "a dropped sleep woke its task {} times",
            woken.saturating_sub(woken_by_the_first_poll)
        ));
    }
    Ok(())
}

async fn sleeps_complete_in_deadline_order(clock: &dyn Clock) -> Result<(), String> {
    // The later deadline is asked first.
    let mut later = clock.sleep(Duration::from_millis(25));
    let mut earlier = clock.sleep(Duration::from_millis(5));
    let mut earlier_done = false;
    std::future::poll_fn(|context| {
        if !earlier_done {
            earlier_done = earlier.as_mut().poll(context).is_ready();
        }
        if later.as_mut().poll(context).is_ready() {
            // The earlier deadline is polled once more now, so that two sleeps that both ended
            // while the machine was busy are not taken for completing out of order.
            if !earlier_done {
                earlier_done = earlier.as_mut().poll(context).is_ready();
            }
            return Poll::Ready(if earlier_done {
                Ok(())
            } else {
                Err(String::from(
                    "a sleep of 25 ms completed while one of 5 ms asked after it had not",
                ))
            });
        }
        Poll::Pending
    })
    .await
}
