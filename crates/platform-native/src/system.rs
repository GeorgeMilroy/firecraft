//! The desktop `Clock`, `Random` and `Spawner`.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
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

    /// Sleeps on the timer of the `tokio` runtime that polls the future, which must have its
    /// timer turned on (`enable_time`). The deadline is taken on this clock's own reading when
    /// `sleep` is called, and the future completes only once [`Clock::monotonic`] has reached
    /// it: `tokio` rounds a deadline up to its next millisecond, and the reading is checked
    /// again after every wake-up, so the promise does not rest on how `tokio` rounds. Dropping
    /// the future drops `tokio`'s timer entry with it.
    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
        let clock = *self;
        let deadline = clock.monotonic().saturating_add(duration);
        Box::pin(async move {
            if deadline <= clock.monotonic() {
                // Due already: complete on a later turn, not in this poll (the port's rule for
                // zero). The wake-up is given now, inside this poll, so that a sleep dropped
                // afterwards leaves none behind; `tokio` runs a task woken while it runs after
                // the other ready tasks.
                PendOnce(false).await;
            }
            loop {
                let left = deadline.saturating_duration_since(clock.monotonic());
                if left.is_zero() {
                    return;
                }
                tokio::time::sleep(left).await;
            }
        })
    }
}

/// Pending once, waking its task at once, then ready.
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

/// Turns on, in a `tokio` runtime that is about to be built, the drivers the adapters of this
/// crate need: the I/O driver, for every socket (the HTTP client, the sign-in listener), and the
/// timer, for [`SystemClock`]'s `sleep` and the adapters' own time limits. `tokio` panics when a
/// socket or a sleep is polled on a runtime built without its driver, so an app builds its
/// runtime through this, and turns on no networking feature of `tokio` itself (ARC-021).
pub fn enable_drivers(builder: &mut tokio::runtime::Builder) -> &mut tokio::runtime::Builder {
    builder.enable_io().enable_time()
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

    use super::{SystemClock, enable_drivers, utc_time};
    use firecraft_ports::Clock;
    use firecraft_testkit::clock::{CHECKS, run};
    use firecraft_testkit::covers;

    /// A runtime as the apps' must be for `sleep`: with its timer.
    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
    }

    /// A runtime built through `enable_drivers` runs a sleep and takes a socket: each panics
    /// inside `tokio` on a runtime without its driver.
    #[test]
    fn a_runtime_with_the_drivers_sleeps_and_takes_a_socket() {
        covers!("ARC-004");
        let runtime = enable_drivers(&mut tokio::runtime::Builder::new_current_thread())
            .build()
            .unwrap();
        let clock = SystemClock::new();
        runtime.block_on(async move {
            clock.sleep(Duration::from_millis(1)).await;
            let listener = firecraft_testkit::loopback_listener().unwrap();
            listener.set_nonblocking(true).unwrap();
            assert!(tokio::net::TcpListener::from_std(listener).is_ok());
        });
    }

    /// The conformance checks of the port, with real waits of tens of milliseconds and no upper
    /// bound, so that a loaded machine makes them slower, not failed.
    #[test]
    fn the_system_clock_passes_the_conformance_checks() {
        covers!("ARC-020", "ARC-037");
        let clock = SystemClock::new();
        let failures = runtime().block_on(run(&clock));
        assert!(failures.is_empty(), "{failures:#?}");
        assert_eq!(CHECKS.len(), 4);
    }

    /// The same on a runtime of several threads, as the desktop app's is, where a woken task may
    /// run on another thread than the one that slept.
    #[test]
    fn the_system_clock_sleeps_no_earlier_than_asked_on_a_multi_threaded_runtime() {
        covers!("ARC-020");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .unwrap();
        let clock = SystemClock::new();
        let slept = runtime.block_on(async move {
            let start = clock.monotonic();
            clock.sleep(Duration::from_millis(20)).await;
            clock.monotonic().saturating_duration_since(start)
        });
        assert!(slept >= Duration::from_millis(20), "{slept:?}");
    }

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
