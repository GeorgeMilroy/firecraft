//! A clock the test moves by hand, and a seeded random source.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use firecraft_model::{Error, MonotonicTime, UtcTime};

use super::{Faults, lock};
use crate::system::{Clock, Random};

/// A [`Clock`] that stands still until the test calls [`FakeClock::advance`].
#[derive(Clone, Debug)]
pub struct FakeClock {
    state: Arc<Mutex<(UtcTime, MonotonicTime)>>,
}

impl FakeClock {
    /// A clock showing `utc`, with its monotonic reading at the origin.
    #[must_use]
    pub fn new(utc: UtcTime) -> Self {
        Self {
            state: Arc::new(Mutex::new((utc, MonotonicTime::ORIGIN))),
        }
    }

    /// Moves both readings forward by `duration`.
    pub fn advance(&self, duration: Duration) {
        let mut state = lock(&self.state);
        state.0 = state.0.saturating_add(duration);
        state.1 = state.1.saturating_add(duration);
    }

    /// Sets the wall clock, as when the user changes the system time. The monotonic reading does
    /// not move.
    pub fn set_utc(&self, utc: UtcTime) {
        lock(&self.state).0 = utc;
    }
}

impl Default for FakeClock {
    fn default() -> Self {
        Self::new(UtcTime::EPOCH)
    }
}

impl Clock for FakeClock {
    fn now_utc(&self) -> UtcTime {
        lock(&self.state).0
    }

    fn monotonic(&self) -> MonotonicTime {
        lock(&self.state).1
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
    use std::time::Duration;

    use super::{FakeClock, FakeRandom};
    use crate::system::{Clock, Random};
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
