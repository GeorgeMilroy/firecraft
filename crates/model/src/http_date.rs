//! Reading an HTTP date (RFC 9110 section 5.6.7): the `Date` header of an answer, which tells
//! whether the device clock is the cause of a refused assertion (CON-015, KC-270), and the second
//! form of a `Retry-After` header, which says until when an answer asks to wait (ARC-052).
//!
//! A recipient must accept the three forms of an HTTP date: the preferred `IMF-fixdate`
//! (`Sun, 06 Nov 1994 08:49:37 GMT`), the obsolete RFC 850 form
//! (`Sunday, 06-Nov-94 08:49:37 GMT`) and the obsolete `asctime` form
//! (`Sun Nov  6 08:49:37 1994`). The name of the day is not checked against the date, and a
//! value that is none of the three is not a date: the answer then counts as carrying none.
//!
//! The reader is pure: the instant it reads the text against is an argument, never a clock.

use crate::time::UtcTime;

const MONTHS: [&[u8; 3]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];
const DAYS: [&[u8]; 7] = [b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat", b"Sun"];
const LONG_DAYS: [&[u8]; 7] = [
    b"Monday",
    b"Tuesday",
    b"Wednesday",
    b"Thursday",
    b"Friday",
    b"Saturday",
    b"Sunday",
];

/// The instant `value` names, in seconds since the Unix epoch, if it is an HTTP date. `now`
/// decides the century of the two-digit year of the RFC 850 form, as RFC 9110 requires: a year
/// more than 50 years ahead of `now` is the most recent past year with the same last two digits.
#[must_use]
pub fn parse(value: &str, now: UtcTime) -> Option<i64> {
    let value = value.trim_matches(|c| c == ' ' || c == '\t').as_bytes();
    imf_fixdate(value)
        .or_else(|| rfc850(value, now))
        .or_else(|| asctime(value))
}

/// `Sun, 06 Nov 1994 08:49:37 GMT`.
fn imf_fixdate(value: &[u8]) -> Option<i64> {
    let (day_name, rest) = value.split_at_checked(3)?;
    if !DAYS.contains(&day_name) {
        return None;
    }
    let rest = rest.strip_prefix(b", ")?;
    let (day, rest) = number(rest, 2)?;
    let rest = rest.strip_prefix(b" ")?;
    let (month, rest) = month(rest)?;
    let rest = rest.strip_prefix(b" ")?;
    let (year, rest) = number(rest, 4)?;
    let rest = rest.strip_prefix(b" ")?;
    let (seconds, rest) = time_of_day(rest)?;
    if rest != b" GMT" {
        return None;
    }
    instant(i64::from(year), month, day, seconds)
}

/// `Sunday, 06-Nov-94 08:49:37 GMT`.
fn rfc850(value: &[u8], now: UtcTime) -> Option<i64> {
    let comma = value.iter().position(|byte| *byte == b',')?;
    let (day_name, rest) = value.split_at_checked(comma)?;
    if !LONG_DAYS.contains(&day_name) {
        return None;
    }
    let rest = rest.strip_prefix(b", ")?;
    let (day, rest) = number(rest, 2)?;
    let rest = rest.strip_prefix(b"-")?;
    let (month, rest) = month(rest)?;
    let rest = rest.strip_prefix(b"-")?;
    let (short_year, rest) = number(rest, 2)?;
    let rest = rest.strip_prefix(b" ")?;
    let (seconds, rest) = time_of_day(rest)?;
    if rest != b" GMT" {
        return None;
    }
    let this_year = now.to_civil().year;
    let century = this_year.div_euclid(100).checked_mul(100)?;
    let mut year = century.checked_add(i64::from(short_year))?;
    if year > this_year.checked_add(50)? {
        year = year.checked_sub(100)?;
    }
    instant(year, month, day, seconds)
}

/// `Sun Nov  6 08:49:37 1994`.
fn asctime(value: &[u8]) -> Option<i64> {
    let (day_name, rest) = value.split_at_checked(3)?;
    if !DAYS.contains(&day_name) {
        return None;
    }
    let rest = rest.strip_prefix(b" ")?;
    let (month, rest) = month(rest)?;
    let rest = rest.strip_prefix(b" ")?;
    // The day is two digits, or a space and one digit.
    let (day, rest) = match rest.strip_prefix(b" ") {
        Some(single) => number(single, 1)?,
        None => number(rest, 2)?,
    };
    let rest = rest.strip_prefix(b" ")?;
    let (seconds, rest) = time_of_day(rest)?;
    let rest = rest.strip_prefix(b" ")?;
    let (year, rest) = number(rest, 4)?;
    if !rest.is_empty() {
        return None;
    }
    instant(i64::from(year), month, day, seconds)
}

/// Exactly `digits` ASCII digits at the start of `input`, and what follows them.
fn number(input: &[u8], digits: usize) -> Option<(u32, &[u8])> {
    let (text, rest) = input.split_at_checked(digits)?;
    let value = text.iter().try_fold(0_u32, |total, byte| {
        let digit = byte.is_ascii_digit().then(|| byte.wrapping_sub(b'0'))?;
        total.checked_mul(10)?.checked_add(u32::from(digit))
    })?;
    Some((value, rest))
}

/// The month, 1 to 12, from its three-letter name.
fn month(input: &[u8]) -> Option<(u32, &[u8])> {
    let (name, rest) = input.split_at_checked(3)?;
    let index = MONTHS.iter().position(|month| month.as_slice() == name)?;
    Some((u32::try_from(index).ok()?.checked_add(1)?, rest))
}

/// `HH:MM:SS`, as seconds of the day.
fn time_of_day(input: &[u8]) -> Option<(u32, &[u8])> {
    let (hour, rest) = number(input, 2)?;
    let rest = rest.strip_prefix(b":")?;
    let (minute, rest) = number(rest, 2)?;
    let rest = rest.strip_prefix(b":")?;
    let (second, rest) = number(rest, 2)?;
    // A leap second is written as 60.
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let seconds = hour
        .checked_mul(3600)?
        .checked_add(minute.checked_mul(60)?)?
        .checked_add(second)?;
    Some((seconds, rest))
}

const fn is_leap(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

const fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days from 1970-01-01 to the date, by Howard Hinnant's `days_from_civil` algorithm
/// (<https://howardhinnant.github.io/date_algorithms.html>), for the years an HTTP date can name.
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let year = if month <= 2 {
        year.checked_sub(1)?
    } else {
        year
    };
    let era = year.div_euclid(400);
    let year_of_era = year.checked_sub(era.checked_mul(400)?)?;
    let shifted_month = i64::from(if month > 2 {
        month.checked_sub(3)?
    } else {
        month.checked_add(9)?
    });
    let day_of_year = shifted_month
        .checked_mul(153)?
        .checked_add(2)?
        .div_euclid(5)
        .checked_add(i64::from(day))?
        .checked_sub(1)?;
    let day_of_era = year_of_era
        .checked_mul(365)?
        .checked_add(year_of_era.div_euclid(4))?
        .checked_sub(year_of_era.div_euclid(100))?
        .checked_add(day_of_year)?;
    era.checked_mul(146_097)?
        .checked_add(day_of_era)?
        .checked_sub(719_468)
}

/// Seconds since the Unix epoch of the date and the second of its day.
fn instant(year: i64, month: u32, day: u32, seconds: u32) -> Option<i64> {
    if day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    days.checked_mul(86_400)?.checked_add(i64::from(seconds))
}

#[cfg(test)]
mod tests {
    use super::parse;
    use crate::time::UtcTime;
    use firecraft_testkit::covers;

    /// 1994-11-06T08:49:37Z, the example of RFC 9110.
    const EXAMPLE: i64 = 784_111_777;

    /// The instant of `seconds` since the epoch, to read it as a calendar date.
    fn at(seconds: i64) -> UtcTime {
        UtcTime::from_millis_since_epoch(seconds.checked_mul(1000).unwrap())
    }

    fn now() -> UtcTime {
        // 2026-12-25T12:00:00Z.
        UtcTime::from_millis_since_epoch(1_798_200_000_000)
    }

    #[test]
    fn reads_the_three_forms_of_rfc_9110() {
        covers!("CON-015", "ARC-052");
        let example = Some(EXAMPLE);
        assert_eq!(parse("Sun, 06 Nov 1994 08:49:37 GMT", now()), example);
        assert_eq!(parse("Sunday, 06-Nov-94 08:49:37 GMT", now()), example);
        assert_eq!(parse("Sun Nov  6 08:49:37 1994", now()), example);
        assert_eq!(parse(" Sun, 06 Nov 1994 08:49:37 GMT\t", now()), example);
        assert_eq!(
            parse("Fri, 25 Dec 2026 12:00:00 GMT", now()),
            Some(1_798_200_000)
        );
        // A leap day, and the end of a year.
        assert_eq!(
            parse("Tue, 29 Feb 2028 00:00:00 GMT", now()).map(|t| at(t).to_string()),
            Some("2028-02-29T00:00:00.000Z".to_owned())
        );
        assert_eq!(
            parse("Thu, 31 Dec 2026 23:59:59 GMT", now()).map(|t| at(t).to_string()),
            Some("2026-12-31T23:59:59.000Z".to_owned())
        );
    }

    #[test]
    fn a_two_digit_year_is_never_more_than_fifty_years_ahead() {
        covers!("CON-015", "ARC-052");
        let year = |text: &str| parse(text, now()).map(|t| at(t).to_civil().year);
        assert_eq!(year("Monday, 01-Jan-76 00:00:00 GMT"), Some(2076));
        assert_eq!(year("Tuesday, 01-Jan-77 00:00:00 GMT"), Some(1977));
        assert_eq!(year("Friday, 01-Jan-27 00:00:00 GMT"), Some(2027));
    }

    #[test]
    fn anything_else_is_not_a_date() {
        covers!("CON-015", "ARC-052");
        for text in [
            "",
            "yesterday",
            "Sun, 06 Nov 1994 08:49:37 UTC",
            "Sun, 6 Nov 1994 08:49:37 GMT",
            "Sun, 31 Nov 1994 08:49:37 GMT",
            "Sun, 29 Feb 2027 08:49:37 GMT",
            "Sun, 00 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 24:00:00 GMT",
            "Sun, 06 Nov 1994 08:60:00 GMT",
            "Xyz, 06 Nov 1994 08:49:37 GMT",
            "Sun, 06 nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 GMT x",
            "Sun, 06 Nov -994 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49 GMT",
            "1994-11-06T08:49:37Z",
        ] {
            assert_eq!(parse(text, now()), None, "{text:?}");
        }
    }
}
