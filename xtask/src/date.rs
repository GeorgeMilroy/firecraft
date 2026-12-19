//! Calendar dates in the `YYYY-MM-DD` form the documents use.
//!
//! Only `main` reads the system clock; every check receives today's date as a value, so that its
//! tests do not depend on when they run (QA-060).

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// A date of the proleptic Gregorian calendar, years 1 to 9999.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

impl Date {
    /// Parses exactly `YYYY-MM-DD` and rejects dates that do not exist, such as `2026-02-30`.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
            return None;
        }
        let year: u16 = digits(text.get(0..4)?)?;
        let month: u8 = digits(text.get(5..7)?)?;
        let day: u8 = digits(text.get(8..10)?)?;
        if year == 0 || !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// The date of the system clock in UTC. Called from `main` only.
    pub fn today() -> Result<Self, String> {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| String::from("the system clock is set before 1970"))?
            .as_secs();
        let days = i64::try_from(seconds / 86_400)
            .map_err(|_| String::from("the system clock is out of range"))?;
        Self::from_days(days).ok_or_else(|| String::from("the system clock is out of range"))
    }

    /// Days from `self` to `later`; negative when `later` is earlier.
    pub fn days_until(self, later: Self) -> i64 {
        later.days().saturating_sub(self.days())
    }

    /// Days since 1970-01-01, by the algorithm in Howard Hinnant's "chrono-compatible low-level
    /// date algorithms".
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "year is 1 to 9999, month 1 to 12 and day 1 to 31, so no step can overflow an i64"
    )]
    fn days(self) -> i64 {
        let month = i64::from(self.month);
        let year = i64::from(self.year) - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year - era * 400;
        let shifted_month = (month + 9) % 12;
        let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(self.day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    /// The inverse of [`Self::days`], for dates in years 1 to 9999.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "the input is range-checked first, which bounds every intermediate value"
    )]
    fn from_days(days: i64) -> Option<Self> {
        // 0001-01-01 and 9999-12-31.
        if !(-719_162..=2_932_896).contains(&days) {
            return None;
        }
        let shifted = days + 719_468;
        let era = shifted.div_euclid(146_097);
        let day_of_era = shifted - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Some(Self {
            year: u16::try_from(year).ok()?,
            month: u8::try_from(month).ok()?,
            day: u8::try_from(day).ok()?,
        })
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn digits<T: std::str::FromStr>(text: &str) -> Option<T> {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

fn days_in_month(year: u16, month: u8) -> u8 {
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::Date;
    use firecraft_testkit::covers;

    #[test]
    fn parses_only_real_dates_in_the_exact_form() {
        covers!("QA-012");
        assert_eq!(
            Date::parse("2026-12-19").map(|d| d.to_string()).as_deref(),
            Some("2026-12-19")
        );
        assert!(Date::parse("2024-02-29").is_some());
        for bad in [
            "2026-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-1-01",
            "26-12-19",
            "2026/12/19",
            "2026-12-19 ",
            "0000-01-01",
            "２026-12-19",
        ] {
            assert_eq!(Date::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn counts_days_across_months_years_and_leap_days() {
        covers!("QA-012");
        let day = |text| Date::parse(text).unwrap();
        assert_eq!(day("2026-12-19").days_until(day("2026-12-19")), 0);
        assert_eq!(day("2026-06-22").days_until(day("2026-12-19")), 180);
        assert_eq!(day("2024-02-28").days_until(day("2024-03-01")), 2);
        assert_eq!(day("2026-12-19").days_until(day("2026-12-18")), -1);
        assert_eq!(day("1970-01-01").days(), 0);
        for text in [
            "1970-01-01",
            "2000-02-29",
            "2026-12-19",
            "0001-01-01",
            "9999-12-31",
        ] {
            assert_eq!(Date::from_days(day(text).days()), Some(day(text)));
        }
        assert_eq!(Date::from_days(-719_163), None);
    }
}
