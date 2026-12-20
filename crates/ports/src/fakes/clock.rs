//! A clock the test moves by hand, and a seeded random source.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use firecraft_model::{Error, MonotonicTime, UtcTime};

use super::{Faults, lock};
use crate::maybe_send::BoxFuture;
use crate::system::{Clock, Random};

/// One [`Clock::sleep`] that has not completed and has not been dropped.
#[derive(Debug)]
struct Sleeper {
    /// Numbers the sleeps in the order they were asked, for ties.
    id: u64,
    deadline: MonotonicTime,
    /// The waker of its last poll; `None` until it is first polled.
    waker: Option<Waker>,
}

#[derive(Debug)]
struct ClockState {
    utc: UtcTime,
    monotonic: MonotonicTime,
    /// Ordered by deadline, ties in the order asked.
    sleepers: Vec<Sleeper>,
    next_id: u64,
}

impl ClockState {
    /// The wakers of the sleepers that are due, in deadline order.
    fn due_wakers(&self) -> Vec<Waker> {
        self.sleepers
            .iter()
            .take_while(|sleeper| sleeper.deadline <= self.monotonic)
            .filter_map(|sleeper| sleeper.waker.clone())
            .collect()
    }

    fn remove(&mut self, id: u64) {
        self.sleepers.retain(|sleeper| sleeper.id != id);
    }
}

/// A [`Clock`] that stands still until the test calls [`FakeClock::advance`].
///
/// Its [`Clock::sleep`] completes once the clock has been advanced to or past the deadline, and
/// only after every sleep due before it, or due at the same time and asked before it, has
/// completed or been dropped: sleeps complete in deadline order, ties in the order asked,
/// whatever order the test's executor polls them in. [`FakeClock::advance`] wakes the sleeps it
/// makes due; it does not run them. A sleep never completes in its first poll, so a sleep of
/// zero completes on a later turn. [`FakeClock::sleepers`] and [`FakeClock::nearest_sleeper`]
/// say what waits, so that a test advances by what it knows rather than blindly.
#[derive(Clone, Debug)]
pub struct FakeClock {
    state: Arc<Mutex<ClockState>>,
}

impl FakeClock {
    /// A clock showing `utc`, with its monotonic reading at the origin.
    #[must_use]
    pub fn new(utc: UtcTime) -> Self {
        Self {
            state: Arc::new(Mutex::new(ClockState {
                utc,
                monotonic: MonotonicTime::ORIGIN,
                sleepers: Vec::new(),
                next_id: 0,
            })),
        }
    }

    /// Moves both readings forward by `duration`, and wakes every sleep that is now due, in
    /// deadline order. The sleeps run when the test's executor polls them.
    pub fn advance(&self, duration: Duration) {
        let wakers = {
            let mut state = lock(&self.state);
            state.utc = state.utc.saturating_add(duration);
            state.monotonic = state.monotonic.saturating_add(duration);
            state.due_wakers()
        };
        for waker in wakers {
            waker.wake();
        }
    }

    /// Sets the wall clock, as when the user changes the system time. The monotonic reading does
    /// not move, and no sleep is woken.
    pub fn set_utc(&self, utc: UtcTime) {
        lock(&self.state).utc = utc;
    }

    /// How many sleeps wait: asked, not completed and not dropped.
    #[must_use]
    pub fn sleepers(&self) -> usize {
        lock(&self.state).sleepers.len()
    }

    /// How long the sleep with the nearest deadline still has to wait (zero once it is due), or
    /// `None` when no sleep waits. Advancing by it makes that sleep due.
    #[must_use]
    pub fn nearest_sleeper(&self) -> Option<Duration> {
        let state = lock(&self.state);
        state
            .sleepers
            .first()
            .map(|sleeper| sleeper.deadline.saturating_duration_since(state.monotonic))
    }
}

impl Default for FakeClock {
    fn default() -> Self {
        Self::new(UtcTime::EPOCH)
    }
}

impl Clock for FakeClock {
    fn now_utc(&self) -> UtcTime {
        lock(&self.state).utc
    }

    fn monotonic(&self) -> MonotonicTime {
        lock(&self.state).monotonic
    }

    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
        let id = {
            let mut state = lock(&self.state);
            let id = state.next_id;
            state.next_id = state.next_id.saturating_add(1);
            let deadline = state.monotonic.saturating_add(duration);
            // After every sleep with the same deadline or an earlier one.
            let at = state
                .sleepers
                .partition_point(|sleeper| sleeper.deadline <= deadline);
            state.sleepers.insert(
                at,
                Sleeper {
                    id,
                    deadline,
                    waker: None,
                },
            );
            id
        };
        Box::pin(FakeSleep {
            state: Arc::clone(&self.state),
            id,
            polled: false,
            finished: false,
        })
    }
}

/// The future of [`FakeClock`]'s `sleep`. Dropping it removes its sleeper.
struct FakeSleep {
    state: Arc<Mutex<ClockState>>,
    id: u64,
    polled: bool,
    finished: bool,
}

impl Future for FakeSleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if self.finished {
            return Poll::Ready(());
        }
        let first = !self.polled;
        self.polled = true;
        let wakers = {
            let mut state = lock(&self.state);
            let monotonic = state.monotonic;
            let Some(position) = state
                .sleepers
                .iter()
                .position(|sleeper| sleeper.id == self.id)
            else {
                // Never happens: the sleeper is removed only here and on drop.
                return Poll::Ready(());
            };
            let due = state
                .sleepers
                .get(position)
                .map(|sleeper| sleeper.deadline <= monotonic);
            if first || position != 0 || due != Some(true) {
                if let Some(sleeper) = state.sleepers.get_mut(position) {
                    sleeper.waker = Some(context.waker().clone());
                }
                if first && position == 0 && due == Some(true) {
                    // Due already: complete on the next turn, not in this poll.
                    context.waker().wake_by_ref();
                }
                return Poll::Pending;
            }
            state.remove(self.id);
            state.due_wakers().into_iter().take(1).collect::<Vec<_>>()
        };
        self.finished = true;
        // The next sleep in deadline order may have been held back by this one.
        for waker in wakers {
            waker.wake();
        }
        Poll::Ready(())
    }
}

impl Drop for FakeSleep {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let wakers = {
            let mut state = lock(&self.state);
            let was_first = state
                .sleepers
                .first()
                .is_some_and(|sleeper| sleeper.id == self.id);
            state.remove(self.id);
            if was_first {
                state.due_wakers().into_iter().take(1).collect::<Vec<_>>()
            } else {
                Vec::new()
            }
        };
        for waker in wakers {
            waker.wake();
        }
    }
}

/// A [`Random`] that produces the same bytes for the same seed (SplitMix64). Not secure.
#[derive(Clone, Debug)]
pub struct FakeRandom {
    state: Arc<Mutex<u64>>,
    faults: Faults,
}

impl FakeRandom {
    /// The operation name for [`Faults::fail_next`].
    pub const FILL: &'static str = "fill";

    /// A source seeded with `seed`.
    #[must_use]
    pub fn with_seed(seed: u64) -> Self {
        Self {
            state: Arc::new(Mutex::new(seed)),
            faults: Faults::default(),
        }
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }
}

impl Random for FakeRandom {
    fn fill(&self, buffer: &mut [u8]) -> Result<(), Error> {
        if let Some(error) = self.faults.take(Self::FILL) {
            return Err(error);
        }
        let mut state = lock(&self.state);
        for chunk in buffer.chunks_mut(8) {
            *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = *state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            for (byte, source) in chunk.iter_mut().zip(z.to_le_bytes()) {
                *byte = source;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Waker};
    use std::time::Duration;

    use super::{FakeClock, FakeRandom};
    use crate::fakes::{FakeSpawner, WakeFlag, block_on};
    use crate::maybe_send::BoxFuture;
    use crate::system::{Clock, Random, Spawner};
    use firecraft_model::{Category, Error, MonotonicTime, UtcTime, error_code};
    use firecraft_testkit::covers;

    #[test]
    fn clock_moves_only_when_told() {
        covers!("ARC-020", "QA-060");
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_000));
        let shared = clock.clone();
        assert_eq!(clock.monotonic(), MonotonicTime::ORIGIN);
        assert_eq!(clock.now_utc(), clock.now_utc());
        shared.advance(Duration::from_millis(1_500));
        assert_eq!(clock.now_utc(), UtcTime::from_millis_since_epoch(2_500));
        assert_eq!(
            clock
                .monotonic()
                .saturating_duration_since(MonotonicTime::ORIGIN),
            Duration::from_millis(1_500)
        );
        clock.set_utc(UtcTime::EPOCH);
        assert_eq!(clock.now_utc(), UtcTime::EPOCH);
        assert_eq!(clock.monotonic().nanos(), 1_500_000_000);
    }

    /// Polls `future` once with a waker that records whether it was used.
    fn poll_once(future: &mut BoxFuture<'static, ()>) -> (bool, bool) {
        let flag = Arc::new(WakeFlag::default());
        let waker = Waker::from(Arc::clone(&flag));
        let ready = future
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_ready();
        (ready, flag.take())
    }

    #[test]
    fn a_sleep_completes_only_once_the_clock_reaches_its_deadline() {
        covers!("ARC-020", "QA-060");
        let clock = FakeClock::default();
        assert_eq!(clock.nearest_sleeper(), None);
        let mut sleep = clock.sleep(Duration::from_secs(10));
        assert_eq!(clock.sleepers(), 1);
        assert_eq!(clock.nearest_sleeper(), Some(Duration::from_secs(10)));
        assert_eq!(poll_once(&mut sleep), (false, false));
        clock.advance(Duration::from_secs(4));
        assert_eq!(clock.nearest_sleeper(), Some(Duration::from_secs(6)));
        assert_eq!(poll_once(&mut sleep), (false, false));
        // Advancing to the deadline wakes the sleep; the next poll completes it.
        clock.advance(Duration::from_secs(6));
        assert_eq!(clock.nearest_sleeper(), Some(Duration::ZERO));
        assert_eq!(poll_once(&mut sleep), (true, false));
        assert_eq!(clock.sleepers(), 0);
        assert_eq!(clock.nearest_sleeper(), None);
    }

    #[test]
    fn a_sleep_of_zero_completes_on_a_later_turn_not_at_once() {
        covers!("ARC-020", "QA-060");
        let clock = FakeClock::default();
        let mut sleep = clock.sleep(Duration::ZERO);
        // Pending in its first poll, waking itself: the executor polls it again on its next turn.
        assert_eq!(poll_once(&mut sleep), (false, true));
        assert_eq!(poll_once(&mut sleep), (true, false));
        assert_eq!(block_on(clock.sleep(Duration::ZERO)), Some(()));
        // A sleep that is never advanced to does not complete.
        assert_eq!(block_on(clock.sleep(Duration::from_nanos(1))), None);
    }

    #[test]
    fn advancing_wakes_the_sleeps_it_makes_due_and_the_executor_runs_them() {
        covers!("ARC-020", "QA-060");
        let clock = FakeClock::default();
        let spawner = FakeSpawner::new();
        let finished = Arc::new(Mutex::new(Vec::new()));
        for seconds in [3_u64, 1, 2] {
            let sleep = clock.sleep(Duration::from_secs(seconds));
            let finished = Arc::clone(&finished);
            spawner
                .spawn(Box::pin(async move {
                    sleep.await;
                    finished.lock().unwrap().push(seconds);
                }))
                .unwrap();
        }
        assert_eq!(spawner.run_until_stalled(), 0);
        clock.advance(Duration::from_secs(1));
        // Woken, not run: nothing has finished until the executor polls.
        assert!(finished.lock().unwrap().is_empty());
        assert_eq!(spawner.run_until_stalled(), 1);
        assert_eq!(*finished.lock().unwrap(), [1]);
        assert_eq!(clock.nearest_sleeper(), Some(Duration::from_secs(1)));
        clock.advance(Duration::from_secs(5));
        assert_eq!(spawner.run_until_stalled(), 2);
        assert_eq!(*finished.lock().unwrap(), [1, 2, 3]);
    }

    #[test]
    fn sleeps_complete_in_deadline_order_and_ties_in_the_order_asked() {
        covers!("ARC-020", "QA-060");
        let clock = FakeClock::default();
        let spawner = FakeSpawner::new();
        let finished = Arc::new(Mutex::new(Vec::new()));
        // Asked as `late`, `tie-a`, `early`, `tie-b`, and spawned, so polled, in reverse.
        let asked = [("late", 9_u64), ("tie-a", 5), ("early", 2), ("tie-b", 5)];
        let sleeps: Vec<_> = asked
            .iter()
            .map(|(name, seconds)| (*name, clock.sleep(Duration::from_secs(*seconds))))
            .collect();
        for (name, sleep) in sleeps.into_iter().rev() {
            let finished = Arc::clone(&finished);
            spawner
                .spawn(Box::pin(async move {
                    sleep.await;
                    finished.lock().unwrap().push(name);
                }))
                .unwrap();
        }
        assert_eq!(spawner.run_until_stalled(), 0);
        clock.advance(Duration::from_secs(60));
        assert_eq!(spawner.run_until_stalled(), 4);
        assert_eq!(
            *finished.lock().unwrap(),
            ["early", "tie-a", "tie-b", "late"]
        );
    }

    #[test]
    fn a_dropped_sleep_leaves_nothing_and_holds_back_no_later_one() {
        covers!("ARC-020", "ARC-037", "QA-060");
        let clock = FakeClock::default();
        let early = clock.sleep(Duration::from_secs(1));
        let mut late = clock.sleep(Duration::from_secs(2));
        assert_eq!(clock.sleepers(), 2);
        clock.advance(Duration::from_secs(5));
        // The earlier sleep is due and not yet done: the later one waits for it.
        let flag = Arc::new(WakeFlag::default());
        let waker = Waker::from(Arc::clone(&flag));
        assert!(
            late.as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
        drop(early);
        // Dropping the earlier one releases the later one, which is woken and completes.
        assert!(flag.take());
        assert_eq!(poll_once(&mut late), (true, false));
        assert_eq!(clock.sleepers(), 0);
        // A sleep dropped before its deadline is forgotten: advancing wakes nothing.
        let mut dropped = clock.sleep(Duration::from_secs(1));
        let flag = Arc::new(WakeFlag::default());
        let waker = Waker::from(Arc::clone(&flag));
        assert!(
            dropped
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending()
        );
        drop(dropped);
        assert_eq!(clock.sleepers(), 0);
        clock.advance(Duration::from_secs(1));
        assert!(!flag.take());
    }

    #[test]
    fn random_is_reproducible_per_seed_and_can_fail() {
        covers!("ARC-020", "QA-060");
        let mut a = [0_u8; 37];
        let mut b = [0_u8; 37];
        FakeRandom::with_seed(1).fill(&mut a).unwrap();
        FakeRandom::with_seed(1).fill(&mut b).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, [0_u8; 37]);
        FakeRandom::with_seed(2).fill(&mut b).unwrap();
        assert_ne!(a, b);
        let random = FakeRandom::with_seed(1);
        let mut first = [0_u8; 8];
        let mut second = [0_u8; 8];
        random.fill(&mut first).unwrap();
        random.fill(&mut second).unwrap();
        assert_ne!(first, second);
        let error = Error::new(Category::Internal, error_code!("test.no_entropy"));
        random.faults().fail_next(FakeRandom::FILL, error.clone());
        assert_eq!(random.fill(&mut first), Err(error));
    }
}
