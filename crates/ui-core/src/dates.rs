//! Dates and times as the interface shows them (ARC-072): the one module every screen formats an
//! instant through, so that each honours the user's settings, the time zone and the 12- or
//! 24-hour clock (`appearance.time_zone`, `appearance.clock`).
//!
//! An instant is shown as `YYYY-MM-DD`, then the time of day, then the zone it is shown in, so
//! that a time is never read in a zone it is not in: `2026-12-21 14:03 UTC`, or
//! `2026-12-21 2:03 PM UTC+01:00`. "Your system's time zone" is shown in the offset the system
//! reports for the instant shown, so that a time on the other side of a change to or from
//! daylight saving time is shown in the offset it had; where the system does not report one, the
//! time is shown in UTC and says so. "As your system shows it" is the clock the system reports,
//! and the 24-hour clock where it reports none. How long ago an instant was is said in whole
//! units, rounded down, as "5 minutes ago".
//!
//! The numbers of the interface itself go through here as well (ARC-094): counts and sizes, whose
//! digits are grouped as `appearance.digit_grouping` says. The value of a document never does.

use std::cell::RefCell;
use std::sync::Arc;

use firecraft_engine::settings::{ClockFormat, TimeZone};
use firecraft_i18n::tr;
use firecraft_model::UtcTime;
use firecraft_ports::{ClockHours, LocalTimeFormat};

use crate::tokens::data::{GIB, KIB, MIB, TENTHS};
use crate::tokens::time;

/// The system's time zone and clock, as the host's port reports them (ARC-072). A reading is
/// kept for a minute ([`time::READINGS_KEPT_MILLIS`]) and then made again, so that a change of
/// the system's settings shows soon without the system being asked on every frame.
pub struct SystemTime {
    port: Arc<dyn LocalTimeFormat>,
    kept: RefCell<Readings>,
}

/// What was read, and when.
#[derive(Default)]
struct Readings {
    /// When the readings below began to be kept.
    since: Option<UtcTime>,
    /// The clock, once read.
    clock: Option<Option<ClockHours>>,
    /// The offset at each instant asked for, once read.
    offsets: Vec<(UtcTime, Option<i32>)>,
}

impl SystemTime {
    /// The readings of `port`, none made yet.
    #[must_use]
    pub fn new(port: Arc<dyn LocalTimeFormat>) -> Self {
        Self {
            port,
            kept: RefCell::new(Readings::default()),
        }
    }

    /// The host's port, which reads the system each time it is asked.
    #[must_use]
    pub fn port(&self) -> Arc<dyn LocalTimeFormat> {
        Arc::clone(&self.port)
    }

    /// Forgets the readings once they are a minute old at `now`, or `now` is before they were
    /// made (a clock set back): the next question reads the system again.
    pub fn follow(&self, now: UtcTime) {
        let mut kept = self.kept.borrow_mut();
        let stale = kept.since.is_none_or(|since| {
            let age = now
                .millis_since_epoch()
                .saturating_sub(since.millis_since_epoch());
            !(0..time::READINGS_KEPT_MILLIS).contains(&age)
        });
        if stale {
            *kept = Readings {
                since: Some(now),
                ..Readings::default()
            };
        }
    }

    /// The system's offset from UTC at `at`, in minutes east, or `None` where it reports none.
    #[must_use]
    pub fn offset_minutes(&self, at: UtcTime) -> Option<i32> {
        if let Some((_, offset)) = self
            .kept
            .borrow()
            .offsets
            .iter()
            .find(|(instant, _)| *instant == at)
        {
            return *offset;
        }
        let offset = self.port.offset_minutes(at);
        let mut kept = self.kept.borrow_mut();
        if kept.offsets.len() >= time::READINGS_KEPT_INSTANTS {
            kept.offsets.clear();
        }
        kept.offsets.push((at, offset));
        offset
    }

    /// The clock the system shows times with, or `None` where it reports none.
    #[must_use]
    pub fn clock_hours(&self) -> Option<ClockHours> {
        if let Some(clock) = self.kept.borrow().clock {
            return clock;
        }
        let clock = self.port.clock_hours();
        self.kept.borrow_mut().clock = Some(clock);
        clock
    }
}

impl std::fmt::Debug for SystemTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(std::any::type_name::<Self>())
            .finish_non_exhaustive()
    }
}

/// What the formatting follows: the user's settings, and the system's time zone and clock.
#[derive(Clone, Copy, Debug)]
pub struct Formatting<'a> {
    /// The time zone setting.
    pub time_zone: TimeZone,
    /// The clock setting.
    pub clock: ClockFormat,
    /// What the system reports.
    pub system: &'a SystemTime,
}

impl Formatting<'_> {
    /// The offset `at` is shown in, in minutes: the system's at that instant when it is chosen
    /// and known, otherwise none (UTC).
    fn offset(self, at: UtcTime) -> Option<i32> {
        match self.time_zone {
            TimeZone::System => self.system.offset_minutes(at).filter(|offset| *offset != 0),
            TimeZone::Utc => None,
        }
    }

    /// Whether times are shown on a 12-hour clock: chosen, or the system's where it is followed
    /// and reported.
    fn twelve_hours(self) -> bool {
        match self.clock {
            ClockFormat::TwelveHour => true,
            ClockFormat::TwentyFourHour => false,
            ClockFormat::System => self.system.clock_hours() == Some(ClockHours::Twelve),
        }
    }
}

/// A zone as the interface names it: `UTC`, or its offset, as `UTC+04:00` or `UTC-05:30`.
#[must_use]
pub fn zone(offset_minutes: Option<i32>) -> String {
    match offset_minutes.filter(|offset| *offset != 0) {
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
    }
}

/// `at` as a date and a time of day, with the zone it is shown in.
#[must_use]
pub fn date_time(at: UtcTime, formatting: Formatting<'_>) -> String {
    let offset = formatting.offset(at);
    let shifted = offset.map_or(at, |minutes| {
        let millis = i64::from(minutes).saturating_mul(time::MINUTE_MILLIS);
        UtcTime::from_millis_since_epoch(at.millis_since_epoch().saturating_add(millis))
    });
    let civil = shifted.to_civil();
    let date = civil.date().to_string();
    let time = if formatting.twelve_hours() {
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
    } else {
        format!("{:02}:{:02}", civil.hour, civil.minute)
    };
    tr!(
        "{date} {time} {zone}",
        date = date,
        time = time,
        zone = zone(offset)
    )
}

/// `at` on the clock of this device to the second, as ISO 8601 writes a local time
/// (`2026-12-21T14:05:09`); in UTC where the system does not say its zone.
#[must_use]
pub fn second(at: UtcTime, system: &SystemTime) -> String {
    let minutes = i64::from(system.offset_minutes(at).unwrap_or(0));
    let millis = minutes.saturating_mul(time::MINUTE_MILLIS);
    let local = at.millis_since_epoch().saturating_add(millis);
    let mut said = UtcTime::from_millis_since_epoch(local).to_string();
    // Without the fraction and the mark of UTC, which this is not.
    if let Some(end) = said.find('.') {
        said.truncate(end);
    }
    said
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
pub fn when(at: UtcTime, now: UtcTime, formatting: Formatting<'_>) -> String {
    tr!(
        "{ago} ({date_time})",
        ago = ago(at, now),
        date_time = date_time(at, formatting)
    )
}

/// A number of the interface itself, such as a count, with its digits grouped as Settings says.
/// The count of a message with a plural form needs no call: `tr!` groups it the same way.
#[must_use]
pub fn number(value: impl std::fmt::Display) -> String {
    firecraft_i18n::number(value)
}

/// A size in binary units with at most one digit after the separator: `512 bytes`, `3.4 KiB`,
/// `1 MiB`. It is rounded down, so that nothing below a limit is shown as having reached it.
#[must_use]
pub fn size(bytes: u64) -> String {
    /// Writes a number of units with the name of the unit.
    type Said = fn(String) -> String;
    if bytes < KIB {
        return tr!(one: "{count} byte", other: "{count} bytes", count = bytes);
    }
    let units: &[(u64, Said)] = &[
        (GIB, |size| tr!("{size} GiB", size = size)),
        (MIB, |size| tr!("{size} MiB", size = size)),
        (KIB, |size| tr!("{size} KiB", size = size)),
    ];
    let (unit, said) = units
        .iter()
        .copied()
        .find(|(unit, _)| bytes >= *unit)
        .unwrap_or((KIB, |size| tr!("{size} KiB", size = size)));
    let whole = number(bytes.div_euclid(unit));
    let tenths = (bytes.rem_euclid(unit))
        .saturating_mul(TENTHS)
        .div_euclid(unit);
    said(if tenths == 0 {
        whole
    } else {
        format!("{whole}.{tenths}")
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{Formatting, SystemTime, ago, date_time, size, when, zone};
    use firecraft_engine::settings::{ClockFormat, TimeZone};
    use firecraft_model::UtcTime;
    use firecraft_ports::fakes::FakeTimeFormat;
    use firecraft_ports::{ClockHours, LocalTimeFormat};

    /// 2026-12-21 14:03:20 UTC.
    const AFTERNOON: UtcTime = UtcTime::from_millis_since_epoch(1_797_861_800_000);
    /// 2026-12-21 00:05:00 UTC.
    const MIDNIGHT: UtcTime = UtcTime::from_millis_since_epoch(1_797_811_500_000);
    /// 2026-07-01 12:00:00 UTC: in summer, where the offset differs from December's.
    const SUMMER: UtcTime = UtcTime::from_millis_since_epoch(1_782_907_200_000);

    fn system(offset: Option<i32>, clock: Option<ClockHours>) -> SystemTime {
        SystemTime::new(Arc::new(FakeTimeFormat::new(offset, clock)))
    }

    fn formatting(time_zone: TimeZone, clock: ClockFormat, system: &SystemTime) -> Formatting<'_> {
        Formatting {
            time_zone,
            clock,
            system,
        }
    }

    /// A system whose offset is one hour east in winter and two in summer, as central Europe's,
    /// and that counts how often it is asked.
    #[derive(Default)]
    struct Seasons {
        asked: Mutex<u32>,
    }

    impl LocalTimeFormat for Seasons {
        fn offset_minutes(&self, at: UtcTime) -> Option<i32> {
            let mut asked = self
                .asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *asked = asked.saturating_add(1);
            Some(if at == SUMMER { 120 } else { 60 })
        }

        fn clock_hours(&self) -> Option<ClockHours> {
            None
        }
    }

    #[test]
    fn a_size_has_binary_units_and_at_most_one_digit_after_the_separator() {
        firecraft_testkit::covers!("ARC-094");
        for (bytes, shown) in [
            (0, "0 bytes"),
            (1, "1 byte"),
            (1_023, "1023 bytes"),
            (1_024, "1 KiB"),
            (3_500, "3.4 KiB"),
            (1_048_575, "1023.9 KiB"),
            (1_048_576, "1 MiB"),
            (16 * 1_048_576, "16 MiB"),
            (1_610_612_736, "1.5 GiB"),
            (u64::MAX, "17179869183.9 GiB"),
        ] {
            assert_eq!(size(bytes), shown);
        }
    }

    #[test]
    fn a_time_follows_the_clock_setting_and_the_clock_the_system_reports() {
        firecraft_testkit::covers!("ARC-072");
        let unknown = system(None, None);
        let utc = |clock| formatting(TimeZone::Utc, clock, &unknown);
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
        // A system that reports no clock: "as your system shows it" is the 24-hour clock.
        assert_eq!(
            date_time(AFTERNOON, utc(ClockFormat::System)),
            "2026-12-21 14:03 UTC"
        );
        // A system that reports one: its clock.
        let twelve = system(None, Some(ClockHours::Twelve));
        assert_eq!(
            date_time(
                AFTERNOON,
                formatting(TimeZone::Utc, ClockFormat::System, &twelve)
            ),
            "2026-12-21 2:03 PM UTC"
        );
        let twenty_four = system(None, Some(ClockHours::TwentyFour));
        assert_eq!(
            date_time(
                AFTERNOON,
                formatting(TimeZone::Utc, ClockFormat::System, &twenty_four)
            ),
            "2026-12-21 14:03 UTC"
        );
        // A clock chosen wins over the system's.
        assert_eq!(
            date_time(
                AFTERNOON,
                formatting(TimeZone::Utc, ClockFormat::TwentyFourHour, &twelve)
            ),
            "2026-12-21 14:03 UTC"
        );
    }

    #[test]
    fn a_time_follows_the_time_zone_setting_and_says_its_zone() {
        firecraft_testkit::covers!("ARC-072");
        let clock = ClockFormat::TwentyFourHour;
        let east = system(Some(240), None);
        assert_eq!(
            date_time(AFTERNOON, formatting(TimeZone::System, clock, &east)),
            "2026-12-21 18:03 UTC+04:00"
        );
        // West of UTC, across midnight, and with half hours.
        let west = system(Some(-330), None);
        assert_eq!(
            date_time(MIDNIGHT, formatting(TimeZone::System, clock, &west)),
            "2026-12-20 18:35 UTC-05:30"
        );
        let half = system(Some(330), None);
        assert_eq!(
            date_time(AFTERNOON, formatting(TimeZone::System, clock, &half)),
            "2026-12-21 19:33 UTC+05:30"
        );
        // UTC chosen: the system's offset does not matter.
        assert_eq!(
            date_time(AFTERNOON, formatting(TimeZone::Utc, clock, &east)),
            "2026-12-21 14:03 UTC"
        );
        // The system's zone, where the system does not report it, is shown as UTC and says so.
        let unknown = system(None, None);
        assert_eq!(
            date_time(AFTERNOON, formatting(TimeZone::System, clock, &unknown)),
            "2026-12-21 14:03 UTC"
        );
        assert_eq!(zone(Some(240)), "UTC+04:00");
        assert_eq!(zone(None), "UTC");
    }

    #[test]
    fn each_instant_is_shown_in_the_offset_the_system_gives_for_it() {
        firecraft_testkit::covers!("ARC-072");
        let seasons = Arc::new(Seasons::default());
        let system = SystemTime::new(seasons.clone());
        let shown = formatting(TimeZone::System, ClockFormat::TwentyFourHour, &system);
        assert_eq!(date_time(AFTERNOON, shown), "2026-12-21 15:03 UTC+01:00");
        assert_eq!(date_time(SUMMER, shown), "2026-07-01 14:00 UTC+02:00");
        // Read once per instant while the readings are kept, then again after a minute.
        system.follow(AFTERNOON);
        let _ = date_time(AFTERNOON, shown);
        let _ = date_time(AFTERNOON, shown);
        let asked = || {
            *seasons
                .asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        assert_eq!(asked(), 3);
        system.follow(UtcTime::from_millis_since_epoch(
            AFTERNOON.millis_since_epoch().saturating_add(59_000),
        ));
        let _ = date_time(AFTERNOON, shown);
        assert_eq!(asked(), 3);
        system.follow(UtcTime::from_millis_since_epoch(
            AFTERNOON.millis_since_epoch().saturating_add(60_000),
        ));
        let _ = date_time(AFTERNOON, shown);
        assert_eq!(asked(), 4);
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
        let unknown = system(None, None);
        assert_eq!(
            when(
                before(300),
                AFTERNOON,
                formatting(TimeZone::Utc, ClockFormat::TwentyFourHour, &unknown)
            ),
            "5 minutes ago (2026-12-21 13:58 UTC)"
        );
    }
}
