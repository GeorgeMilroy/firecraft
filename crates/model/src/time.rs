//! Points in time as plain values. `model` never reads a clock (ARC-014): the `Clock` port of the
//! `ports` crate produces these values, and everything else receives them as arguments.

use std::fmt;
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
        // Summed in i128, where any instant plus any duration fits: clamping the duration to
        // i64 first would stop short of the largest instant when this one is before the epoch.
        let millis = i128::try_from(duration.as_millis()).unwrap_or(i128::MAX);
        let sum = i128::from(self.millis_since_epoch).saturating_add(millis);
        Self::from_millis_since_epoch(i64::try_from(sum).unwrap_or(i64::MAX))
    }

    /// The calendar date and time of day in UTC, in the proleptic Gregorian calendar.
    #[must_use]
    pub const fn to_civil(self) -> CivilDateTime {
        const MILLIS_PER_DAY: i64 = 86_400_000;
        let days = self.millis_since_epoch.div_euclid(MILLIS_PER_DAY);
        // Between 0 and 86_399_999, so every conversion below is lossless.
        let millis_of_day = self.millis_since_epoch.rem_euclid(MILLIS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        let seconds_of_day = millis_of_day.div_euclid(1_000);
        CivilDateTime {
            year,
            month,
            day,
            hour: seconds_of_day.div_euclid(3_600) as u8,
            minute: seconds_of_day.rem_euclid(3_600).div_euclid(60) as u8,
            second: seconds_of_day.rem_euclid(60) as u8,
            millisecond: millis_of_day.rem_euclid(1_000) as u16,
        }
    }
}

/// The date of `days` days after 1970-01-01, by Howard Hinnant's `civil_from_days` algorithm
/// (<https://howardhinnant.github.io/date_algorithms.html>). Every intermediate value stays far
/// inside `i64` for any day count that a millisecond `i64` can produce (about ±1e11 days), so
/// the wrapping operations never wrap; they are written as methods only because the workspace
/// lints refuse operators whose overflow is not ruled out by the type alone. Month and day are in
/// 1 to 12 and 1 to 31 by construction, so the casts at the end are lossless.
const fn civil_from_days(days: i64) -> (i64, u8, u8) {
    let z = days.wrapping_add(719_468);
    let era = z.div_euclid(146_097);
    let day_of_era = z.wrapping_sub(era.wrapping_mul(146_097));
    let year_of_era = day_of_era
        .wrapping_sub(day_of_era.div_euclid(1_460))
        .wrapping_add(day_of_era.div_euclid(36_524))
        .wrapping_sub(day_of_era.div_euclid(146_096))
        .div_euclid(365);
    let day_of_year = day_of_era.wrapping_sub(
        year_of_era
            .wrapping_mul(365)
            .wrapping_add(year_of_era.div_euclid(4))
            .wrapping_sub(year_of_era.div_euclid(100)),
    );
    let shifted_month = day_of_year.wrapping_mul(5).wrapping_add(2).div_euclid(153);
    let day = day_of_year
        .wrapping_sub(
            shifted_month
                .wrapping_mul(153)
                .wrapping_add(2)
                .div_euclid(5),
        )
        .wrapping_add(1);
    let month = if shifted_month < 10 {
        shifted_month.wrapping_add(3)
    } else {
        shifted_month.wrapping_sub(9)
    };
    let year = year_of_era.wrapping_add(era.wrapping_mul(400));
    let year = if month <= 2 {
        year.wrapping_add(1)
    } else {
        year
    };
    (year, month as u8, day as u8)
}

/// A UTC instant broken into calendar fields, for display in logs and build information.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CivilDateTime {
    /// The year; negative before year 1 in the proleptic calendar's astronomical numbering.
    pub year: i64,
    /// 1 to 12.
    pub month: u8,
    /// 1 to 31.
    pub day: u8,
    /// 0 to 23.
    pub hour: u8,
    /// 0 to 59.
    pub minute: u8,
    /// 0 to 59.
    pub second: u8,
    /// 0 to 999.
    pub millisecond: u16,
}

impl CivilDateTime {
    /// The date alone, as `YYYY-MM-DD` (ISO 8601).
    #[must_use]
    pub const fn date(self) -> CivilDate {
        CivilDate(self)
    }
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (RFC 3339, UTC).
impl fmt::Display for CivilDateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}T{:02}:{:02}:{:02}.{:03}Z",
            self.date(),
            self.hour,
            self.minute,
            self.second,
            self.millisecond
        )
    }
}

/// The date part of a [`CivilDateTime`], shown as `YYYY-MM-DD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CivilDate(CivilDateTime);

impl fmt::Display for CivilDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}",
            self.0.year, self.0.month, self.0.day
        )
    }
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (RFC 3339, UTC).
impl fmt::Display for UtcTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.to_civil().fmt(f)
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
    fn utc_time_shows_as_rfc_3339_in_utc() {
        firecraft_testkit::covers!("ARC-083", "ARC-004");
        let cases = [
            (0, "1970-01-01T00:00:00.000Z"),
            (-1, "1969-12-31T23:59:59.999Z"),
            // 2000-02-29, a leap day in a century year that is a leap year.
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_766_102_400_123, "2025-12-19T00:00:00.123Z"),
            (1_798_761_599_999, "2026-12-31T23:59:59.999Z"),
            (4_102_444_800_000, "2100-01-01T00:00:00.000Z"),
        ];
        for (millis, expected) in cases {
            let time = UtcTime::from_millis_since_epoch(millis);
            assert_eq!(time.to_string(), expected, "{millis}");
        }
        let date = UtcTime::from_millis_since_epoch(951_782_400_000)
            .to_civil()
            .date();
        assert_eq!(date.to_string(), "2000-02-29");
        // The extremes do not overflow.
        let _ = UtcTime::from_millis_since_epoch(i64::MAX).to_string();
        let _ = UtcTime::from_millis_since_epoch(i64::MIN).to_string();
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

    /// Found by the property `adding_any_duration_to_any_reading_saturates`: a duration longer
    /// than `i64::MAX` milliseconds was clamped before it was added, so an instant before the
    /// epoch ended one millisecond short of the largest instant instead of saturating at it.
    #[test]
    fn an_instant_before_the_epoch_plus_a_huge_duration_saturates_at_the_largest_instant() {
        firecraft_testkit::covers!("ARC-004");
        let huge = Duration::from_secs(9_223_372_036_854_776);
        assert_eq!(
            UtcTime::from_millis_since_epoch(-1).saturating_add(huge),
            UtcTime::from_millis_since_epoch(i64::MAX)
        );
        assert_eq!(
            UtcTime::from_millis_since_epoch(i64::MIN).saturating_add(Duration::MAX),
            UtcTime::from_millis_since_epoch(i64::MAX)
        );
        assert_eq!(
            UtcTime::from_millis_since_epoch(i64::MIN).saturating_add(Duration::from_millis(1)),
            UtcTime::from_millis_since_epoch(-9_223_372_036_854_775_807)
        );
    }
}
