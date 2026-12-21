//! Dates and times as the interface shows them (ARC-072): the one module every screen formats an
//! instant through, so that each honours the user's settings, the time zone and the 12- or
//! 24-hour clock (`appearance.time_zone`, `appearance.clock`).
//!
//! An instant is shown as `YYYY-MM-DD`, then the time of day, then the zone it is shown in, so
//! that a time is never read in a zone it is not in: `2026-12-21 14:03 UTC`, or
//! `2026-12-21 2:03 PM UTC+01:00`. "Your system's time zone" is shown in the offset the platform
//! reports; where the platform does not report one, the time is shown in UTC and says so. The
//! system's own clock format is not reported by any platform here, so "As your system shows it"
//! is the 24-hour clock. How long ago an instant was is said in whole units, rounded down, as
//! "5 minutes ago".

use firecraft_engine::settings::{ClockFormat, TimeZone};
use firecraft_i18n::tr;
use firecraft_model::UtcTime;

use crate::tokens::time;

/// What the formatting follows: the user's settings, and the offset of the system's time zone
/// from UTC, in minutes, where the platform reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Formatting {
    /// The time zone setting.
    pub time_zone: TimeZone,
    /// The clock setting.
    pub clock: ClockFormat,
    /// The system's offset from UTC in minutes, east positive; `None` where the platform does
    /// not report it.
    pub system_offset_minutes: Option<i32>,
}

impl Formatting {
    /// The offset an instant is shown in, in minutes: the system's when it is chosen and known,
    /// otherwise none (UTC).
    fn offset(self) -> Option<i32> {
        match self.time_zone {
            TimeZone::System => self.system_offset_minutes.filter(|offset| *offset != 0),
            TimeZone::Utc => None,
        }
    }
}

/// `at` as a date and a time of day, with the zone it is shown in.
#[must_use]
pub fn date_time(at: UtcTime, formatting: Formatting) -> String {
    let offset = formatting.offset();
    let shifted = offset.map_or(at, |minutes| {
        let millis = i64::from(minutes).saturating_mul(time::MINUTE_MILLIS);
        UtcTime::from_millis_since_epoch(at.millis_since_epoch().saturating_add(millis))
    });
    let civil = shifted.to_civil();
    let date = civil.date().to_string();
    let time = match formatting.clock {
        ClockFormat::TwelveHour => {
            let hour = match civil.hour.rem_euclid(time::HALF_DAY_HOURS) {
                0 => time::HALF_DAY_HOURS,
                hour => hour,
            };
            let minute = format!("{:02}", civil.minute);
            if civil.hour < time::HALF_DAY_HOURS {
                tr!(
                    "{hour}:{minute} AM",
                    hour = hour.to_string(),
                    minute = minute
                )
            } else {
                tr!(
                    "{hour}:{minute} PM",
                    hour = hour.to_string(),
                    minute = minute
                )
            }
        }
        ClockFormat::System | ClockFormat::TwentyFourHour => {
            format!("{:02}:{:02}", civil.hour, civil.minute)
        }
    };
    let zone = match offset {
        None => tr!("UTC"),
        Some(minutes) => {
            let sign = if minutes < 0 { '-' } else { '+' };
            let minutes = i64::from(minutes).saturating_abs();
            tr!(
                "UTC{sign}{hours}:{minutes}",
                sign = sign.to_string(),
                hours = format!("{:02}", minutes.div_euclid(time::HOUR_MINUTES)),
                minutes = format!("{:02}", minutes.rem_euclid(time::HOUR_MINUTES))
            )
        }
    };
    tr!(
        "{date} {time} {zone}",
        date = date,
        time = time,
        zone = zone
    )
}

/// How long before `now` the instant `at` was, in whole units rounded down: "just now" under a
/// minute, then minutes, hours and days. An instant after `now` (a clock that was set back) is
/// "just now".
#[must_use]
pub fn ago(at: UtcTime, now: UtcTime) -> String {
    let millis = now
        .millis_since_epoch()
        .saturating_sub(at.millis_since_epoch());
    let minutes = millis.div_euclid(time::MINUTE_MILLIS);
    if minutes < 1 {
        return tr!("just now");
    }
    if minutes < time::HOUR_MINUTES {
        return tr!(
            one: "{count} minute ago",
            other: "{count} minutes ago",
            count = u64::try_from(minutes).unwrap_or_default(),
        );
    }
    let hours = minutes.div_euclid(time::HOUR_MINUTES);
    if hours < time::DAY_HOURS {
        return tr!(
            one: "{count} hour ago",
            other: "{count} hours ago",
            count = u64::try_from(hours).unwrap_or_default(),
        );
    }
    tr!(
        one: "{count} day ago",
        other: "{count} days ago",
        count = u64::try_from(hours.div_euclid(time::DAY_HOURS)).unwrap_or_default(),
    )
}

/// `at` as the interface shows a past moment: how long ago, then the date and time.
#[must_use]
pub fn when(at: UtcTime, now: UtcTime, formatting: Formatting) -> String {
    tr!(
        "{ago} ({date_time})",
        ago = ago(at, now),
        date_time = date_time(at, formatting)
    )
}

#[cfg(test)]
mod tests {
    use super::{Formatting, ago, date_time, when};
    use firecraft_engine::settings::{ClockFormat, TimeZone};
    use firecraft_model::UtcTime;

    /// 2026-12-21 14:03:20 UTC.
    const AFTERNOON: UtcTime = UtcTime::from_millis_since_epoch(1_797_861_800_000);
    /// 2026-12-21 00:05:00 UTC.
    const MIDNIGHT: UtcTime = UtcTime::from_millis_since_epoch(1_797_811_500_000);

    fn formatting(time_zone: TimeZone, clock: ClockFormat, offset: Option<i32>) -> Formatting {
        Formatting {
            time_zone,
            clock,
            system_offset_minutes: offset,
        }
    }

    #[test]
    fn a_time_follows_the_clock_setting() {
        firecraft_testkit::covers!("ARC-072");
        let utc = |clock| formatting(TimeZone::Utc, clock, None);
        assert_eq!(
            date_time(AFTERNOON, utc(ClockFormat::TwentyFourHour)),
            "2026-12-21 14:03 UTC"
        );
        assert_eq!(
            date_time(AFTERNOON, utc(ClockFormat::TwelveHour)),
            "2026-12-21 2:03 PM UTC"
        );
        assert_eq!(
            date_time(MIDNIGHT, utc(ClockFormat::TwelveHour)),
            "2026-12-21 12:05 AM UTC"
        );
        // No platform here reports its clock format: the system's is the 24-hour clock.
        assert_eq!(
            date_time(AFTERNOON, utc(ClockFormat::System)),
            "2026-12-21 14:03 UTC"
        );
    }

    #[test]
    fn a_time_follows_the_time_zone_setting_and_says_its_zone() {
        firecraft_testkit::covers!("ARC-072");
        let clock = ClockFormat::TwentyFourHour;
        assert_eq!(
            date_time(AFTERNOON, formatting(TimeZone::System, clock, Some(60))),
            "2026-12-21 15:03 UTC+01:00"
        );
        // West of UTC, across midnight, and with half hours.
        assert_eq!(
            date_time(MIDNIGHT, formatting(TimeZone::System, clock, Some(-330))),
            "2026-12-20 18:35 UTC-05:30"
        );
        // UTC chosen: the system's offset does not matter.
        assert_eq!(
            date_time(AFTERNOON, formatting(TimeZone::Utc, clock, Some(60))),
            "2026-12-21 14:03 UTC"
        );
        // The system's zone, where the platform does not report it, is shown as UTC and says so.
        assert_eq!(
            date_time(AFTERNOON, formatting(TimeZone::System, clock, None)),
            "2026-12-21 14:03 UTC"
        );
    }

    #[test]
    fn how_long_ago_is_said_in_whole_units_rounded_down() {
        firecraft_testkit::covers!("ARC-072");
        let before = |seconds: i64| {
            UtcTime::from_millis_since_epoch(
                AFTERNOON
                    .millis_since_epoch()
                    .saturating_sub(seconds.saturating_mul(1_000)),
            )
        };
        assert_eq!(ago(before(59), AFTERNOON), "just now");
        assert_eq!(ago(before(60), AFTERNOON), "1 minute ago");
        assert_eq!(ago(before(5 * 60 + 59), AFTERNOON), "5 minutes ago");
        assert_eq!(ago(before(3_600), AFTERNOON), "1 hour ago");
        assert_eq!(ago(before(26 * 3_600), AFTERNOON), "1 day ago");
        assert_eq!(ago(before(3 * 86_400), AFTERNOON), "3 days ago");
        // A clock set back does not make a time lie in the future.
        assert_eq!(ago(before(-600), AFTERNOON), "just now");
        assert_eq!(
            when(
                before(300),
                AFTERNOON,
                formatting(TimeZone::Utc, ClockFormat::TwentyFourHour, None)
            ),
            "5 minutes ago (2026-12-21 13:58 UTC)"
        );
    }
}
