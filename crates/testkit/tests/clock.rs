//! The fake clock runs the conformance checks of `Clock::sleep`, as the desktop and browser
//! clocks do; and the checks fail clocks that break the port's rules.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test code; a failed assumption fails the test"
)]

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use firecraft_model::{MonotonicTime, UtcTime};
use firecraft_ports::fakes::FakeClock;
use firecraft_ports::{BoxFuture, Clock};
use firecraft_testkit::clock::{CHECKS, Failure, run};
use firecraft_testkit::covers;

#[derive(Default)]
struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Runs `future`, and whenever it has nothing else to do, moves `clock` on to the deadline of
/// its nearest sleep: virtual time, which passes only when everything waits for it.
fn drive<T>(clock: &FakeClock, future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    for _ in 0..10_000 {
        let woken = Arc::new(Woken::default());
        let waker = Waker::from(Arc::clone(&woken));
        if let Poll::Ready(output) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return output;
        }
        if !woken.0.load(Ordering::SeqCst) {
            let Some(nearest) = clock.nearest_sleeper() else {
                panic!("the checks wait for something other than the clock");
            };
            clock.advance(nearest);
        }
    }
    panic!("the checks did not finish");
}

/// What a broken clock gets wrong.
#[derive(Clone, Copy, Debug)]
enum Flaw {
    /// Wakes at half the time asked.
    Early,
    /// Completes every sleep at once, in its first poll.
    AtOnce,
    /// Wakes every task it ever slept for whenever it is asked for another sleep, dropped or not.
    Lingering,
    /// Gives a shorter sleep the longer deadline, so that sleeps complete out of order.
    Reversed,
}

/// The fake clock with `flaw`.
struct Broken {
    clock: FakeClock,
    flaw: Flaw,
    wakers: Arc<Mutex<Vec<Waker>>>,
}

impl Clock for Broken {
    fn now_utc(&self) -> UtcTime {
        self.clock.now_utc()
    }

    fn monotonic(&self) -> MonotonicTime {
        self.clock.monotonic()
    }

    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
        match self.flaw {
            Flaw::Early => self.clock.sleep(duration.checked_div(2).unwrap()),
            Flaw::AtOnce => Box::pin(async {}),
            Flaw::Lingering => {
                for waker in self.wakers.lock().unwrap().iter() {
                    waker.wake_by_ref();
                }
                let wakers = Arc::clone(&self.wakers);
                let mut inner = self.clock.sleep(duration);
                Box::pin(std::future::poll_fn(move |context| {
                    wakers.lock().unwrap().push(context.waker().clone());
                    inner.as_mut().poll(context)
                }))
            }
            Flaw::Reversed => self
                .clock
                .sleep(Duration::from_millis(30).saturating_sub(duration)),
        }
    }
}

fn failed(failures: &[Failure]) -> Vec<&'static str> {
    failures.iter().map(|failure| failure.check).collect()
}

#[test]
fn the_fake_clock_passes_the_conformance_checks() {
    covers!("ARC-020", "QA-060");
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_800_000_000_000));
    let failures = drive(&clock, run(&clock));
    assert!(failures.is_empty(), "{failures:#?}");
    assert_eq!(CHECKS.len(), 4);
    assert_eq!(clock.sleepers(), 0);
}

#[test]
fn the_checks_fail_a_clock_that_breaks_the_port_s_rules() {
    covers!("ARC-020", "ARC-037");
    let cases = [
        (Flaw::Early, vec!["no_earlier_than_asked"]),
        (
            Flaw::AtOnce,
            vec![
                "no_earlier_than_asked",
                "zero_completes_on_a_later_turn",
                "a_dropped_sleep_wakes_nothing",
            ],
        ),
        (Flaw::Lingering, vec!["a_dropped_sleep_wakes_nothing"]),
        (Flaw::Reversed, vec!["sleeps_complete_in_deadline_order"]),
    ];
    for (flaw, expected) in cases {
        let clock = FakeClock::default();
        let broken = Broken {
            clock: clock.clone(),
            flaw,
            wakers: Arc::default(),
        };
        let failures = drive(&clock, run(&broken));
        assert_eq!(failed(&failures), expected, "{flaw:?}: {failures:#?}");
    }
}
