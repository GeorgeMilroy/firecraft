//! The desktop `Clock`, `Random` and `Spawner`.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use firecraft_model::{Category, Error, MonotonicTime, UtcTime, error_code};
use firecraft_ports::{BoxFuture, Clock, Random, Spawner};

/// The system clock. Monotonic readings count from when this value was created.
#[derive(Clone, Copy, Debug)]
pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    /// A clock whose monotonic origin is now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now_utc(&self) -> UtcTime {
        utc_time(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|before| before.duration()),
        )
    }

    fn monotonic(&self) -> MonotonicTime {
        let nanos = u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX);
        MonotonicTime::from_nanos(nanos)
    }
}

/// The time of a system clock reading, given as its distance from 1970-01-01T00:00:00Z: `Ok`
/// after it, `Err` before it (a clock set before 1970). The time is the millisecond that holds
/// the reading, so a reading before 1970 is rounded down, away from zero, as one after it is
/// rounded down towards zero; a reading beyond what milliseconds in an `i64` can count saturates.
pub(crate) fn utc_time(reading: Result<Duration, Duration>) -> UtcTime {
    let millis = match reading {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => {
            let whole = before.as_millis();
            // A part of a millisecond before 1970 belongs to the millisecond below it.
            let partial = before.as_nanos() % 1_000_000 != 0;
            let millis = if partial {
                whole.saturating_add(1)
            } else {
                whole
            };
            i64::try_from(millis).map_or(i64::MIN, |millis| millis.saturating_neg())
        }
    };
    UtcTime::from_millis_since_epoch(millis)
}

/// The operating system's secure random generator, through `getrandom` 0.4 (`ProcessPrng` on
/// Windows, `CCRandomGenerateBytes` on macOS, `getrandom(2)` on Linux).
#[derive(Clone, Copy, Debug, Default)]
pub struct OsRandom;

impl Random for OsRandom {
    fn fill(&self, buffer: &mut [u8]) -> Result<(), Error> {
        getrandom::fill(buffer)
            .map_err(|_| Error::new(Category::Internal, error_code!("random.unavailable")))
    }
}

/// Spawns onto a `tokio` runtime.
#[derive(Clone, Debug)]
pub struct TokioSpawner {
    handle: tokio::runtime::Handle,
}

impl TokioSpawner {
    /// Spawns onto the runtime behind `handle`.
    #[must_use]
    pub const fn new(handle: tokio::runtime::Handle) -> Self {
        Self { handle }
    }

    /// Spawns onto the runtime the caller is running in.
    ///
    /// # Errors
    ///
    /// `Internal` with code `spawner.no_runtime` outside a runtime.
    pub fn current() -> Result<Self, Error> {
        tokio::runtime::Handle::try_current()
            .map(Self::new)
            .map_err(|_| Error::new(Category::Internal, error_code!("spawner.no_runtime")))
    }
}

impl Spawner for TokioSpawner {
    /// Detaches the task: its result reaches the engine through events, not a handle. A runtime
    /// that is shutting down drops the task without running it; nothing here can observe that.
    fn spawn(&self, task: BoxFuture<'static, ()>) -> Result<(), Error> {
        drop(self.handle.spawn(task));
        Ok(())
    }

    fn yield_now(&self) -> BoxFuture<'static, ()> {
        Box::pin(tokio::task::yield_now())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::utc_time;
    use firecraft_testkit::covers;

    /// The property `any_clock_reading_gives_the_millisecond_that_holds_it` fails on the
    /// conversion that `now_utc` had before it: a reading part of a millisecond before 1970 was
    /// rounded towards zero, into the millisecond after it, so that 1.5 ms before 1970 read as
    /// 1 ms before it.
    #[test]
    fn a_reading_before_1970_is_rounded_down_to_its_millisecond() {
        covers!("ARC-004");
        let millis = |reading| utc_time(reading).millis_since_epoch();
        assert_eq!(millis(Err(Duration::from_micros(1_500))), -2);
        assert_eq!(millis(Err(Duration::from_micros(1_000))), -1);
        assert_eq!(millis(Err(Duration::from_nanos(1))), -1);
        assert_eq!(millis(Err(Duration::ZERO)), 0);
        assert_eq!(millis(Ok(Duration::from_micros(1_500))), 1);
        assert_eq!(millis(Ok(Duration::MAX)), i64::MAX);
        assert_eq!(millis(Err(Duration::MAX)), i64::MIN);
    }
}
