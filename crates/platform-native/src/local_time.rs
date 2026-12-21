//! How the desktop system shows times (ARC-072): its offset from UTC and its clock.
//!
//! - **Windows**: the Windows Runtime's `Windows.Globalization` classes, safe functions of the
//!   `windows` bindings already in the build. The offset at an instant is read from a
//!   `Calendar`, which keeps the user's time zone: set to the instant, on the Gregorian calendar
//!   and a 24-hour clock, its local date and time less the instant's own give the offset, daylight
//!   saving time included. The clock is the one a `DateTimeFormatter` for `shorttime` uses, which
//!   follows the user's region settings.
//! - **macOS, Linux**: not read yet; both readings are `None`. On macOS the same can be read
//!   without `unsafe` from `NSTimeZone.localTimeZone` (`secondsFromGMTForDate:`) and
//!   `NSDateFormatter.dateFormatFromTemplate:options:locale:` with the template `j`, safe
//!   functions of `objc2-foundation` 0.3.2, which is in the build already through the window
//!   library; it needs that crate as a direct dependency with its `NSTimeZone`, `NSDate`,
//!   `NSDateFormatter`, `NSLocale` and `NSString` features, and a macOS build to prove it.
//!
//! Each reading is a call into the system made on the thread that asks; the first one on Windows
//! loads the classes, which takes a few milliseconds, so a host asks once for what it shows.

use firecraft_model::UtcTime;
use firecraft_ports::{ClockHours, LocalTimeFormat};

/// The system's time zone and clock, as this desktop system reports them.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemTimeFormat;

impl LocalTimeFormat for SystemTimeFormat {
    fn offset_minutes(&self, at: UtcTime) -> Option<i32> {
        os::offset_minutes(at)
    }

    fn clock_hours(&self) -> Option<ClockHours> {
        os::clock_hours()
    }
}

/// The minutes from 1970-01-01T00:00 to the civil time `year-month-day hour:minute` (proleptic
/// Gregorian), by Howard Hinnant's `days_from_civil`; `None` past the range of `i64`.
///
/// Only the Windows reading counts civil minutes; the tests check the count on every system.
#[cfg(any(test, target_os = "windows"))]
fn civil_minutes(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> Option<i64> {
    let year = if month <= 2 {
        year.checked_sub(1)?
    } else {
        year
    };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_index = month.checked_add(9)?.rem_euclid(12);
    let day_of_year = month_index
        .checked_mul(153)?
        .checked_add(2)?
        .checked_div(5)?
        .checked_add(day)?
        .checked_sub(1)?;
    let day_of_era = year_of_era
        .checked_mul(365)?
        .checked_add(year_of_era.checked_div(4)?)?
        .checked_sub(year_of_era.checked_div(100)?)?
        .checked_add(day_of_year)?;
    let days = era
        .checked_mul(146_097)?
        .checked_add(day_of_era)?
        .checked_sub(719_468)?;
    days.checked_mul(24)?
        .checked_add(hour)?
        .checked_mul(60)?
        .checked_add(minute)
}

#[cfg(target_os = "windows")]
mod os {
    use firecraft_model::UtcTime;
    use firecraft_ports::ClockHours;
    use windows::Foundation::DateTime;
    use windows::Globalization::DateTimeFormatting::DateTimeFormatter;
    use windows::Globalization::{Calendar, CalendarIdentifiers, ClockIdentifiers};
    use windows::core::HSTRING;

    /// 100-nanosecond intervals from 1601-01-01 to 1970-01-01, the epoch of `DateTime`.
    const EPOCH_DIFFERENCE: i64 = 116_444_736_000_000_000;
    /// 100-nanosecond intervals in a millisecond.
    const TICKS_PER_MILLI: i64 = 10_000;

    pub(super) fn offset_minutes(at: UtcTime) -> Option<i32> {
        let millis = at.millis_since_epoch();
        let ticks = millis
            .checked_mul(TICKS_PER_MILLI)?
            .checked_add(EPOCH_DIFFERENCE)?;
        let calendar = Calendar::new().ok()?;
        calendar
            .ChangeCalendarSystem(&CalendarIdentifiers::Gregorian().ok()?)
            .ok()?;
        calendar
            .ChangeClock(&ClockIdentifiers::TwentyFourHour().ok()?)
            .ok()?;
        calendar
            .SetDateTime(DateTime {
                UniversalTime: ticks,
            })
            .ok()?;
        let local = super::civil_minutes(
            i64::from(calendar.Year().ok()?),
            i64::from(calendar.Month().ok()?),
            i64::from(calendar.Day().ok()?),
            i64::from(calendar.Hour().ok()?),
            i64::from(calendar.Minute().ok()?),
        )?;
        let utc = millis.div_euclid(60_000);
        i32::try_from(local.checked_sub(utc)?).ok()
    }

    pub(super) fn clock_hours() -> Option<ClockHours> {
        let formatter =
            DateTimeFormatter::CreateDateTimeFormatter(&HSTRING::from("shorttime")).ok()?;
        let clock = formatter.Clock().ok()?;
        if clock == ClockIdentifiers::TwelveHour().ok()? {
            Some(ClockHours::Twelve)
        } else if clock == ClockIdentifiers::TwentyFourHour().ok()? {
            Some(ClockHours::TwentyFour)
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod os {
    use firecraft_model::UtcTime;
    use firecraft_ports::ClockHours;

    pub(super) const fn offset_minutes(_at: UtcTime) -> Option<i32> {
        None
    }

    pub(super) const fn clock_hours() -> Option<ClockHours> {
        None
    }
}

#[cfg(test)]
mod tests {
    use firecraft_model::UtcTime;
    use firecraft_ports::LocalTimeFormat;
    use firecraft_testkit::covers;

    use super::{SystemTimeFormat, civil_minutes};

    #[test]
    fn civil_minutes_count_from_the_epoch() {
        covers!("ARC-072");
        assert_eq!(civil_minutes(1970, 1, 1, 0, 0), Some(0));
        assert_eq!(civil_minutes(1969, 12, 31, 23, 0), Some(-60));
        // 2026-12-25T12:00Z.
        assert_eq!(civil_minutes(2026, 12, 25, 12, 0), Some(29_970_000));
        // 2000 was a leap year: two days from the 28th of February to the 1st of March.
        assert_eq!(civil_minutes(2000, 2, 28, 0, 0), Some(15_861_600));
        assert_eq!(civil_minutes(2000, 3, 1, 0, 0), Some(15_864_480));
        assert_eq!(civil_minutes(i64::MAX, 1, 1, 0, 0), None);
    }

    /// The reading of this machine: on Windows an offset the world uses, the same an hour apart
    /// outside a change of daylight saving time, and a clock; elsewhere nothing, as documented.
    #[test]
    fn the_system_answers_an_offset_the_world_uses_or_nothing() {
        covers!("ARC-072");
        let format = SystemTimeFormat;
        // 2026-01-15T12:00Z and 2026-07-15T12:00Z: one in each half of the year.
        for millis in [1_768_478_400_000_i64, 1_784_116_800_000] {
            let offset = format.offset_minutes(UtcTime::from_millis_since_epoch(millis));
            if cfg!(target_os = "windows") {
                let offset = offset.expect("Windows reports its offset");
                assert!((-12 * 60..=14 * 60).contains(&offset), "{offset}");
                assert_eq!(offset.rem_euclid(15), 0, "{offset}");
            } else {
                assert_eq!(offset, None);
            }
        }
        if cfg!(target_os = "windows") {
            assert!(format.clock_hours().is_some());
        } else {
            assert_eq!(format.clock_hours(), None);
        }
    }
}
