//! How the desktop system shows times (ARC-072): its offset from UTC and its clock.
//!
//! - **Windows**: the Windows Runtime's `Windows.Globalization` classes, safe functions of the
//!   `windows` bindings already in the build. The offset at an instant is read from a
//!   `Calendar`, which keeps the user's time zone: set to the instant, on the Gregorian calendar
//!   and a 24-hour clock, its local date and time less the instant's own give the offset, daylight
//!   saving time included. The clock is the one a `DateTimeFormatter` for `shorttime` uses, which
//!   follows the user's region settings.
//! - **macOS**: Foundation, through safe functions of `objc2-foundation` 0.3.2, which is in the
//!   build already through the window library. The offset at an instant is
//!   `NSTimeZone.localTimeZone`'s `secondsFromGMTForDate:` for that instant, daylight saving time
//!   included, in whole minutes; an offset that is not a whole number of minutes (the local mean
//!   time of some zones before their first standard time) and an instant beyond what a date of
//!   Foundation holds exactly answer `None`. The clock is the one the user's region gives the
//!   template `j` (`NSDateFormatter.dateFormatFromTemplate:options:locale:` with the current
//!   locale): its hour letter outside quoted text, `h` or `K` for a 12-hour clock and `H` or `k`
//!   for a 24-hour one, or failing that a mark for morning and afternoon (`a`, `b`, `B`).
//! - **Linux**: not read yet; both readings are `None` (Linux is a desktop platform from M11).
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

/// One second less than 2^53: the seconds since 1970 that a date of Foundation, a
/// floating-point count of seconds, holds exactly, before and after 1970.
#[cfg(any(test, target_os = "macos"))]
const EXACT_SECONDS: i64 = 9_007_199_254_740_991;

/// The whole seconds from 1970-01-01T00:00Z to the instant `millis` milliseconds after it,
/// rounded down, as Foundation counts them (`NSTimeInterval`); `None` beyond [`EXACT_SECONDS`].
///
/// Only the macOS reading asks; the tests check the count on every system.
#[cfg(any(test, target_os = "macos"))]
fn seconds_since_1970(millis: i64) -> Option<f64> {
    const HALF: i64 = 4_294_967_296;
    let seconds = millis.div_euclid(1_000);
    if !(-EXACT_SECONDS..=EXACT_SECONDS).contains(&seconds) {
        return None;
    }
    // Without a cast: the high and the low 32 bits, each exact in a double, and so is the
    // result within the bound above.
    let high = f64::from(i32::try_from(seconds.div_euclid(HALF)).ok()?);
    let low = f64::from(u32::try_from(seconds.rem_euclid(HALF)).ok()?);
    Some(high.mul_add(4_294_967_296.0, low))
}

/// The offset of `seconds` east of UTC in minutes; `None` unless it is a whole number of minutes
/// that fits.
///
/// Only the macOS reading asks; the tests check it on every system.
#[cfg(any(test, target_os = "macos"))]
fn whole_minutes(seconds: i64) -> Option<i32> {
    if seconds.rem_euclid(60) != 0 {
        return None;
    }
    i32::try_from(seconds.div_euclid(60)).ok()
}

/// The clock of a date format pattern of Unicode's (UTS #35), as the template `j` resolves for a
/// region: the first hour letter outside quoted text, `h` (1 to 12) or `K` (0 to 11) for a 12-hour
/// clock and `H` (0 to 23) or `k` (1 to 24) for a 24-hour one; without one, a mark for morning and
/// afternoon (`a`, `b`, `B`) means a 12-hour clock. Text between apostrophes is literal, and two
/// apostrophes are one, which toggling on each apostrophe reads alike.
///
/// Only the macOS reading asks; the tests check it on every system.
#[cfg(any(test, target_os = "macos"))]
fn clock_of_format(pattern: &str) -> Option<ClockHours> {
    let mut quoted = false;
    let mut marked = false;
    for letter in pattern.chars() {
        match letter {
            '\'' => quoted = !quoted,
            _ if quoted => {}
            'h' | 'K' => return Some(ClockHours::Twelve),
            'H' | 'k' => return Some(ClockHours::TwentyFour),
            'a' | 'b' | 'B' => marked = true,
            _ => {}
        }
    }
    marked.then_some(ClockHours::Twelve)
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

#[cfg(target_os = "macos")]
mod os {
    use firecraft_model::UtcTime;
    use firecraft_ports::ClockHours;
    use objc2_foundation::{NSDate, NSDateFormatter, NSLocale, NSString, NSTimeZone};

    pub(super) fn offset_minutes(at: UtcTime) -> Option<i32> {
        let seconds = super::seconds_since_1970(at.millis_since_epoch())?;
        let date = NSDate::dateWithTimeIntervalSince1970(seconds);
        // The zone the user chose, followed when it changes; daylight saving time included.
        let offset = NSTimeZone::localTimeZone().secondsFromGMTForDate(&date);
        super::whole_minutes(i64::try_from(offset).ok()?)
    }

    pub(super) fn clock_hours() -> Option<ClockHours> {
        // `j` asks for the hour in the form the region prefers, `h` or `H` among others.
        let template = NSString::from_str("j");
        let locale = NSLocale::currentLocale();
        let pattern =
            NSDateFormatter::dateFormatFromTemplate_options_locale(&template, 0, Some(&locale))?;
        super::clock_of_format(&pattern.to_string())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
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
    use firecraft_ports::{ClockHours, LocalTimeFormat};
    use firecraft_testkit::covers;

    use super::{
        EXACT_SECONDS, SystemTimeFormat, civil_minutes, clock_of_format, seconds_since_1970,
        whole_minutes,
    };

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

    #[test]
    fn seconds_since_1970_are_exact_and_end_where_a_date_of_foundation_does() {
        covers!("ARC-072");
        assert_eq!(seconds_since_1970(0), Some(0.0));
        // Rounded down, before 1970 as after it.
        assert_eq!(seconds_since_1970(1_999), Some(1.0));
        assert_eq!(seconds_since_1970(-1), Some(-1.0));
        // 2026-01-15T12:00Z.
        assert_eq!(seconds_since_1970(1_768_478_400_000), Some(1_768_478_400.0));
        // Across the boundary of the two halves the sum is built from.
        assert_eq!(seconds_since_1970(4_294_967_296_000), Some(4_294_967_296.0));
        assert_eq!(
            seconds_since_1970(-4_294_967_297_000),
            Some(-4_294_967_297.0)
        );
        // The last second held exactly, either side of 1970, and the next one.
        assert_eq!(EXACT_SECONDS, 9_007_199_254_740_991);
        assert_eq!(
            seconds_since_1970(9_007_199_254_740_991_999),
            Some(9_007_199_254_740_991.0)
        );
        assert_eq!(
            seconds_since_1970(-9_007_199_254_740_991_000),
            Some(-9_007_199_254_740_991.0)
        );
        assert_eq!(seconds_since_1970(9_007_199_254_740_992_000), None);
        assert_eq!(seconds_since_1970(-9_007_199_254_740_991_001), None);
        assert_eq!(seconds_since_1970(i64::MAX), None);
        assert_eq!(seconds_since_1970(i64::MIN), None);
    }

    #[test]
    fn an_offset_in_seconds_is_kept_only_as_whole_minutes() {
        covers!("ARC-072");
        assert_eq!(whole_minutes(0), Some(0));
        assert_eq!(whole_minutes(3_600), Some(60));
        // India, Nepal and the Chatham Islands in winter.
        assert_eq!(whole_minutes(19_800), Some(330));
        assert_eq!(whole_minutes(20_700), Some(345));
        assert_eq!(whole_minutes(45_900), Some(765));
        assert_eq!(whole_minutes(-36_000), Some(-600));
        // The local mean time of Amsterdam before 1937: no whole number of minutes.
        assert_eq!(whole_minutes(1_172), None);
        assert_eq!(whole_minutes(-1), None);
        assert_eq!(whole_minutes(i64::MAX), None);
        assert_eq!(whole_minutes(i64::MIN), None);
    }

    #[test]
    fn the_clock_is_read_from_the_hour_letter_outside_quoted_text() {
        covers!("ARC-072");
        let twelve = Some(ClockHours::Twelve);
        let twenty_four = Some(ClockHours::TwentyFour);
        // What the template `j` gives in a few regions.
        assert_eq!(clock_of_format("h a"), twelve);
        assert_eq!(clock_of_format("HH"), twenty_four);
        assert_eq!(clock_of_format("a h"), twelve);
        assert_eq!(clock_of_format("Bh"), twelve);
        assert_eq!(clock_of_format("H"), twenty_four);
        assert_eq!(clock_of_format("K a"), twelve);
        assert_eq!(clock_of_format("kk"), twenty_four);
        // Letters in quoted text are not fields, and two apostrophes are one.
        assert_eq!(clock_of_format("HH 'h'"), twenty_four);
        assert_eq!(clock_of_format("'h' HH"), twenty_four);
        assert_eq!(clock_of_format("'o''clock h' HH"), twenty_four);
        assert_eq!(clock_of_format("HH 'a'"), twenty_four);
        assert_eq!(clock_of_format("'at' HH"), twenty_four);
        // Without an hour letter, only a mark for morning and afternoon says something.
        assert_eq!(clock_of_format("a"), twelve);
        assert_eq!(clock_of_format("'a'"), None);
        assert_eq!(clock_of_format("mm"), None);
        assert_eq!(clock_of_format(""), None);
    }

    /// The reading of this machine: on Windows and macOS an offset the world uses, the same an
    /// hour apart outside a change of daylight saving time, and a clock; on Linux nothing, as
    /// documented. The branches are chosen at run time so that the test, and its marker, are
    /// compiled on every system.
    #[test]
    fn the_system_answers_an_offset_the_world_uses_or_nothing() {
        covers!("ARC-072");
        let format = SystemTimeFormat;
        let reads = cfg!(any(target_os = "windows", target_os = "macos"));
        // 2026-01-15T12:00Z and 2026-07-15T12:00Z: one in each half of the year.
        for millis in [1_768_478_400_000_i64, 1_784_116_800_000] {
            let offset = format.offset_minutes(UtcTime::from_millis_since_epoch(millis));
            if reads {
                let offset = offset.expect("the system reports its offset");
                // Within fourteen hours of UTC, in whole quarter hours, as every zone in use.
                assert!((-12 * 60..=14 * 60).contains(&offset), "{offset}");
                assert_eq!(offset.rem_euclid(15), 0, "{offset}");
            } else {
                assert_eq!(offset, None);
            }
        }
        if reads {
            assert!(matches!(
                format.clock_hours(),
                Some(ClockHours::Twelve | ClockHours::TwentyFour)
            ));
        } else {
            assert_eq!(format.clock_hours(), None);
        }
    }
}
