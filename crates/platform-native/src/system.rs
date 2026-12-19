//! The desktop `Clock`, `Random` and `Spawner`.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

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
        let millis = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
            // A system clock set before 1970: negative, saturating.
            Err(before) => i64::try_from(before.duration().as_millis())
                .map_or(i64::MIN, |millis| millis.saturating_neg()),
        };
        UtcTime::from_millis_since_epoch(millis)
    }

    fn monotonic(&self) -> MonotonicTime {
        let nanos = u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX);
        MonotonicTime::from_nanos(nanos)
    }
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
