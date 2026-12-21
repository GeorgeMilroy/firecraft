//! A Firestore timestamp: seconds and nanoseconds since the epoch, at the microsecond.

use std::fmt;

use crate::time::UtcTime;

/// A time as Firestore stores it: seconds since 1970-01-01T00:00:00Z and the nanoseconds within
/// the second, truncated to the microsecond (KC-483), between 0001-01-01T00:00:00Z and
/// 9999-12-31T23:59:59.999999Z (FS-081). A document's create and update times have the same
/// precision (KC-476), so one type serves both.
///
/// Its `Debug` form is `Timestamp`, without the time: a time read from a document is its data.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp {
    seconds: i64,
    nanos: u32,
}

impl fmt::Debug for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Timestamp")
    }
}

/// Why a text is not a timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimestampError {
    /// Not RFC 3339 text.
    Malformed,
    /// A time before 0001-01-01T00:00:00Z or after 9999-12-31T23:59:59.999999Z.
    OutOfRange,
}

const NANOS_PER_SECOND: u32 = 1_000_000_000;
const NANOS_PER_MICRO: u32 = 1_000;
/// 0001-01-01T00:00:00Z.
const MIN_SECONDS: i64 = -62_135_596_800;
/// 9999-12-31T23:59:59Z.
const MAX_SECONDS: i64 = 253_402_300_799;

impl Timestamp {
    /// The earliest time, 0001-01-01T00:00:00Z.
    pub const MIN: Self = Self {
        seconds: MIN_SECONDS,
        nanos: 0,
    };

    /// The latest time, 9999-12-31T23:59:59.999999Z.
    pub const MAX: Self = Self {
        seconds: MAX_SECONDS,
        nanos: 999_999_000,
    };

    /// The epoch, 1970-01-01T00:00:00Z.
    pub const EPOCH: Self = Self {
        seconds: 0,
        nanos: 0,
    };

    /// The time `seconds` and `nanos` after the epoch, `nanos` truncated to the microsecond as
    /// Firestore stores it (KC-483). `None` when `nanos` is a second or more, or the time is
    /// outside [`Timestamp::MIN`] to [`Timestamp::MAX`].
    #[must_use]
    pub const fn new(seconds: i64, nanos: u32) -> Option<Self> {
        if nanos >= NANOS_PER_SECOND || seconds < MIN_SECONDS || seconds > MAX_SECONDS {
            return None;
        }
        let nanos = nanos.wrapping_sub(nanos % NANOS_PER_MICRO);
        Some(Self { seconds, nanos })
    }

    /// The time `micros` microseconds after (or, if negative, before) the epoch, if in range.
    #[must_use]
    pub const fn from_micros(micros: i64) -> Option<Self> {
        let seconds = micros.div_euclid(1_000_000);
        // Between 0 and 999_999, so the cast is lossless and the product fits.
        let micros_of_second = micros.rem_euclid(1_000_000) as u32;
        Self::new(seconds, micros_of_second.wrapping_mul(NANOS_PER_MICRO))
    }

    /// Seconds since the epoch.
    #[must_use]
    pub const fn seconds(self) -> i64 {
        self.seconds
    }

    /// Nanoseconds within the second, always a whole number of microseconds.
    #[must_use]
    pub const fn nanos(self) -> u32 {
        self.nanos
    }

    /// Microseconds since the epoch.
    #[must_use]
    pub const fn micros(self) -> i64 {
        // Within ±2.6e17, far inside i64.
        self.seconds
            .wrapping_mul(1_000_000)
            .wrapping_add((self.nanos / NANOS_PER_MICRO) as i64)
    }

    /// RFC 3339 in UTC with exactly six fraction digits, `2026-12-19T10:15:30.123456Z`: the form
    /// of Typed JSON, of its canonical form (JOB-262) and of plain JSON (JOB-044).
    #[must_use]
    pub fn format_rfc3339(self) -> String {
        // In range the milliseconds fit i64 many times over.
        let civil = UtcTime::from_millis_since_epoch(self.seconds.saturating_mul(1_000)).to_civil();
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:06}Z",
            civil.year,
            civil.month,
            civil.day,
            civil.hour,
            civil.minute,
            civil.second,
            self.nanos / NANOS_PER_MICRO
        )
    }

    /// Reads RFC 3339 text: `YYYY-MM-DDTHH:MM:SS`, an optional fraction of one to nine digits,
    /// and `Z` or an offset `±HH:MM`; `T` and `Z` may be lower case. A fraction finer than the
    /// microsecond is truncated, as Firestore stores it (KC-483). A leap second (`:60`) is
    /// refused.
    ///
    /// # Errors
    ///
    /// [`TimestampError::Malformed`] for other text, [`TimestampError::OutOfRange`] for a time
    /// outside [`Timestamp::MIN`] to [`Timestamp::MAX`] once in UTC.
    pub fn parse_rfc3339(text: &str) -> Result<Self, TimestampError> {
        let parts = Rfc3339::read(text.as_bytes()).ok_or(TimestampError::Malformed)?;
        let days = days_from_civil(parts.year, parts.month, parts.day);
        let seconds = days
            .checked_mul(86_400)
            .and_then(|value| value.checked_add(parts.second_of_day))
            .and_then(|value| value.checked_sub(parts.offset_seconds))
            .ok_or(TimestampError::OutOfRange)?;
        Self::new(seconds, parts.nanos).ok_or(TimestampError::OutOfRange)
    }

    /// Whether `text`, read as [`Timestamp::parse_rfc3339`] reads it, names a time to the
    /// microsecond exactly: no fraction digit beyond the sixth is other than zero.
    #[must_use]
    pub fn is_exact_rfc3339(text: &str) -> bool {
        Rfc3339::read(text.as_bytes()).is_some_and(|parts| parts.exact)
    }

    /// Whether `text` ends in `Z` or `z`, the one offset Typed JSON writes.
    #[must_use]
    pub fn is_utc_rfc3339(text: &str) -> bool {
        text.ends_with(['Z', 'z'])
    }
}

/// The fields of an RFC 3339 text.
struct Rfc3339 {
    year: i64,
    month: i64,
    day: i64,
    second_of_day: i64,
    nanos: u32,
    offset_seconds: i64,
    exact: bool,
}

/// A cursor over the bytes of a text.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl Cursor<'_> {
    fn number(&mut self, digits: usize) -> Option<i64> {
        let mut value: i64 = 0;
        for _ in 0..digits {
            let (first, tail) = self.rest.split_first()?;
            if !first.is_ascii_digit() {
                return None;
            }
            value = value
                .checked_mul(10)?
                .checked_add(i64::from(first.wrapping_sub(b'0')))?;
            self.rest = tail;
        }
        Some(value)
    }

    fn byte(&mut self, allowed: &[u8]) -> Option<u8> {
        let (first, tail) = self.rest.split_first()?;
        if allowed.contains(first) {
            self.rest = tail;
            Some(*first)
        } else {
            None
        }
    }
}

impl Rfc3339 {
    fn read(text: &[u8]) -> Option<Self> {
        let mut at = Cursor { rest: text };
        let year = at.number(4)?;
        at.byte(b"-")?;
        let month = at.number(2)?;
        at.byte(b"-")?;
        let day = at.number(2)?;
        at.byte(b"Tt")?;
        let hour = at.number(2)?;
        at.byte(b":")?;
        let minute = at.number(2)?;
        at.byte(b":")?;
        let second = at.number(2)?;
        let mut nanos: u32 = 0;
        let mut exact = true;
        if at.byte(b".").is_some() {
            let mut count: u32 = 0;
            while let Some((first, tail)) = at.rest.split_first() {
                if !first.is_ascii_digit() {
                    break;
                }
                count = count.checked_add(1)?;
                if count > 9 {
                    return None;
                }
                let digit = u32::from(first.wrapping_sub(b'0'));
                if count > 6 && digit != 0 {
                    exact = false;
                }
                nanos = nanos.checked_mul(10)?.checked_add(digit)?;
                at.rest = tail;
            }
            if count == 0 {
                return None;
            }
            nanos = nanos.checked_mul(10_u32.checked_pow(9_u32.checked_sub(count)?)?)?;
        }
        let offset_seconds = match at.byte(b"Zz+-")? {
            b'Z' | b'z' => 0,
            sign => {
                let hours = at.number(2)?;
                at.byte(b":")?;
                let minutes = at.number(2)?;
                if hours > 23 || minutes > 59 {
                    return None;
                }
                let magnitude = hours
                    .checked_mul(3_600)?
                    .checked_add(minutes.checked_mul(60)?)?;
                if sign == b'-' {
                    magnitude.checked_neg()?
                } else {
                    magnitude
                }
            }
        };
        if !at.rest.is_empty()
            || !(1..=12).contains(&month)
            || day < 1
            || day > days_in_month(year, month)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        let second_of_day = hour
            .checked_mul(3_600)?
            .checked_add(minute.checked_mul(60)?)?
            .checked_add(second)?;
        Some(Self {
            year,
            month,
            day,
            second_of_day,
            nanos,
            offset_seconds,
            exact,
        })
    }
}

const fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

const fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a date of the proleptic Gregorian calendar, by Howard Hinnant's
/// `days_from_civil` (<https://howardhinnant.github.io/date_algorithms.html>), the inverse of
/// the conversion in `crate::time`. The year here has four digits, so nothing comes near the
/// bounds of `i64`; the wrapping operations only satisfy the workspace's arithmetic lint.
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 {
        year.wrapping_sub(1)
    } else {
        year
    };
    let era = year.div_euclid(400);
    let year_of_era = year.wrapping_sub(era.wrapping_mul(400));
    let shifted_month = if month > 2 {
        month.wrapping_sub(3)
    } else {
        month.wrapping_add(9)
    };
    let day_of_year = shifted_month
        .wrapping_mul(153)
        .wrapping_add(2)
        .div_euclid(5)
        .wrapping_add(day)
        .wrapping_sub(1);
    let day_of_era = year_of_era
        .wrapping_mul(365)
        .wrapping_add(year_of_era.div_euclid(4))
        .wrapping_sub(year_of_era.div_euclid(100))
        .wrapping_add(day_of_year);
    era.wrapping_mul(146_097)
        .wrapping_add(day_of_era)
        .wrapping_sub(719_468)
}
