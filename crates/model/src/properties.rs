//! Property tests of ARC-004 for `model`: the escaping that every log line and every printed
//! quotation goes through, and the conversion of any clock reading to a calendar time.
//!
//! What reaches this code from outside: text quoted back to a user (the CLI's arguments, through
//! `must_escape`), and the wall-clock reading of the operating system or the browser, which can be
//! any value at all (a clock set to the year 30000 or before 1970).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the reference calendar computes in i128, where nothing overflows"
)]

use std::fmt::Write as _;
use std::time::Duration;

use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_char, hostile_text};

use crate::literal::Escaped;
use crate::{UtcTime, must_escape};

/// The escaping as its documentation states it, written independently: `\n`, `\r` and `\t` as
/// such, every other character that must be escaped as `\u{…}` in lower-case hex, the rest as is.
fn escaped_by_the_documentation(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if must_escape(c) => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`), in
/// `i128` so that no year a millisecond `i64` can reach overflows: the inverse of the conversion
/// under test, written separately to check it.
fn days_from_civil(year: i128, month: i128, day: i128) -> i128 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Format characters (general category Cf) that hide text, join or split it invisibly, or
/// reorder it: soft hyphen, Arabic and Syriac marks, zero-width characters, the directional
/// marks, embeddings, overrides and isolates, the byte-order mark, the interlinear annotation
/// marks and the tag characters. Restated here rather than taken from the table under test.
const FORMAT: &[char] = &[
    '\u{AD}',
    '\u{600}',
    '\u{61C}',
    '\u{6DD}',
    '\u{70F}',
    '\u{180E}',
    '\u{200B}',
    '\u{200C}',
    '\u{200D}',
    '\u{200E}',
    '\u{200F}',
    '\u{202A}',
    '\u{202B}',
    '\u{202C}',
    '\u{202D}',
    '\u{202E}',
    '\u{2060}',
    '\u{2064}',
    '\u{2066}',
    '\u{2067}',
    '\u{2068}',
    '\u{2069}',
    '\u{206F}',
    '\u{FEFF}',
    '\u{FFF9}',
    '\u{FFFB}',
    '\u{110BD}',
    '\u{1D173}',
    '\u{E0001}',
    '\u{E0041}',
    '\u{E007F}',
];

/// The number of days in a month of the proleptic Gregorian calendar.
fn days_in_month(year: i64, month: u8) -> u8 {
    let leap = (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0;
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

proptest! {
    #![proptest_config(config(2_000))]

    /// Escaped text never holds a character that `must_escape` names, so a log line or a quoted
    /// argument stays one line and cannot drive a terminal or reorder itself; and the escaping is
    /// exactly the documented one.
    #[test]
    fn escaped_text_holds_no_character_that_must_be_escaped(text in hostile_text(64)) {
        covers!(P: "ARC-004");
        let shown = Escaped(&text).to_string();
        prop_assert!(!shown.chars().any(must_escape), "{shown:?}");
        prop_assert!(!shown.contains('\n'));
        prop_assert_eq!(&shown, &escaped_by_the_documentation(&text));
        if !text.chars().any(must_escape) {
            prop_assert_eq!(shown, text);
        }
    }

    /// Every character that the standard library calls a control, the line and paragraph
    /// separators, and every format character that can hide or reorder text must be escaped.
    /// The characters are drawn mostly from those ranges, since few of all `char` values are in
    /// them.
    #[test]
    fn every_control_character_must_be_escaped(c in hostile_char()) {
        covers!(P: "ARC-004");
        if c.is_control() || c == '\u{2028}' || c == '\u{2029}' || FORMAT.contains(&c) {
            prop_assert!(must_escape(c), "U+{:04X}", u32::from(c));
        }
        // Nothing a person reads as an ordinary letter, digit or space is escaped.
        if c.is_alphanumeric() || c == ' ' {
            prop_assert!(!must_escape(c), "U+{:04X}", u32::from(c));
        }
    }

    /// Any clock reading, from `i64::MIN` to `i64::MAX` milliseconds, gives a calendar time whose
    /// fields are in range and which converts back to the same reading: no step of the conversion
    /// wraps.
    #[test]
    fn any_clock_reading_converts_to_a_valid_calendar_time_and_back(
        millis in prop_oneof![
            any::<i64>(),
            -100_000_000_000_000_i64..100_000_000_000_000,
            Just(i64::MIN),
            Just(i64::MAX),
        ],
    ) {
        covers!(P: "ARC-004");
        let time = UtcTime::from_millis_since_epoch(millis);
        let civil = time.to_civil();
        prop_assert!((1..=12).contains(&civil.month));
        prop_assert!(civil.day >= 1 && civil.day <= days_in_month(civil.year, civil.month));
        prop_assert!(civil.hour < 24 && civil.minute < 60 && civil.second < 60);
        prop_assert!(civil.millisecond < 1_000);
        let days = days_from_civil(
            i128::from(civil.year),
            i128::from(civil.month),
            i128::from(civil.day),
        );
        let back = days * 86_400_000
            + i128::from(civil.hour) * 3_600_000
            + i128::from(civil.minute) * 60_000
            + i128::from(civil.second) * 1_000
            + i128::from(civil.millisecond);
        prop_assert_eq!(back, i128::from(millis));
        let shown = time.to_string();
        prop_assert!(shown.ends_with('Z') && shown.contains('T'), "{shown}");
        prop_assert!(!shown.chars().any(must_escape));
    }

    /// Adding any duration to any reading saturates instead of wrapping.
    #[test]
    fn adding_any_duration_to_any_reading_saturates(
        millis in any::<i64>(),
        seconds in any::<u64>(),
        nanos in 0_u32..1_000_000_000,
    ) {
        covers!(P: "ARC-004");
        let duration = Duration::new(seconds, nanos);
        let later = UtcTime::from_millis_since_epoch(millis).saturating_add(duration);
        let exact = i128::from(millis) + i128::try_from(duration.as_millis()).unwrap();
        prop_assert_eq!(
            i128::from(later.millis_since_epoch()),
            exact.min(i128::from(i64::MAX))
        );
    }
}
