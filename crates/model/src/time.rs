//! Points in time as plain values. `model` never reads a clock (ARC-014): the `Clock` port of the
//! `ports` crate produces these values, and everything else receives them as arguments.

use std::time::Duration;

/// A wall-clock instant: milliseconds since 1970-01-01T00:00:00Z, ignoring leap seconds.
///
/// Milliseconds are what both platforms deliver (`Date.now()` in the browser), so nothing finer
/// is promised. Wall-clock time can jump backwards; measure intervals with [`MonotonicTime`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UtcTime {
    millis_since_epoch: i64,
}

impl UtcTime {
    /// The Unix epoch.
    pub const EPOCH: Self = Self::from_millis_since_epoch(0);

    /// The instant `millis` milliseconds after (or, if negative, before) the epoch.
    #[must_use]
    pub const fn from_millis_since_epoch(millis: i64) -> Self {
        Self {
            millis_since_epoch: millis,
        }
    }

    /// Milliseconds since the epoch.
    #[must_use]
    pub const fn millis_since_epoch(self) -> i64 {
        self.millis_since_epoch
    }

    /// This instant moved forward by `duration`, saturating at the largest representable instant.
    #[must_use]
    pub fn saturating_add(self, duration: Duration) -> Self {
        let millis = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
        Self::from_millis_since_epoch(self.millis_since_epoch.saturating_add(millis))
    }
}

/// A reading of a monotonic clock: nanoseconds since an origin that the clock chose.
///
/// Only differences between readings of the same clock mean anything. The value never goes
/// backwards while the process runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MonotonicTime {
    nanos: u64,
}

impl MonotonicTime {
    /// The clock's origin.
    pub const ORIGIN: Self = Self::from_nanos(0);

    /// The reading `nanos` nanoseconds after the clock's origin.
    #[must_use]
    pub const fn from_nanos(nanos: u64) -> Self {
        Self { nanos }
    }

    /// Nanoseconds since the clock's origin.
    #[must_use]
    pub const fn nanos(self) -> u64 {
        self.nanos
    }

    /// The time from `earlier` to `self`, or zero if `earlier` is in fact later.
    #[must_use]
    pub const fn saturating_duration_since(self, earlier: Self) -> Duration {
        Duration::from_nanos(self.nanos.saturating_sub(earlier.nanos))
    }

    /// This reading moved forward by `duration`, saturating at the largest representable reading.
    #[must_use]
    pub fn saturating_add(self, duration: Duration) -> Self {
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        Self::from_nanos(self.nanos.saturating_add(nanos))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{MonotonicTime, UtcTime};

    #[test]
    fn monotonic_differences_saturate_instead_of_wrapping() {
        firecraft_testkit::covers!("ARC-004", "ARC-014");
        let early = MonotonicTime::from_nanos(5);
        let late = early.saturating_add(Duration::from_nanos(10));
        assert_eq!(late.nanos(), 15);
        assert_eq!(
            late.saturating_duration_since(early),
            Duration::from_nanos(10)
        );
        assert_eq!(early.saturating_duration_since(late), Duration::ZERO);
        assert_eq!(
            MonotonicTime::from_nanos(u64::MAX).saturating_add(Duration::MAX),
            MonotonicTime::from_nanos(u64::MAX)
        );
    }

    #[test]
    fn utc_time_adds_whole_milliseconds_and_saturates() {
        firecraft_testkit::covers!("ARC-004", "ARC-014");
        let start = UtcTime::from_millis_since_epoch(1_000);
        assert_eq!(
            start.saturating_add(Duration::from_millis(250)),
            UtcTime::from_millis_since_epoch(1_250)
        );
        assert_eq!(
            UtcTime::EPOCH.saturating_add(Duration::MAX),
            UtcTime::from_millis_since_epoch(i64::MAX)
        );
    }
}
