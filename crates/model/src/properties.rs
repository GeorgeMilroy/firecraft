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
use firecraft_testkit::property::{config, hostile_char};

use crate::literal::Escaped;
use crate::outside::{ELLIPSIS, MARK, OutsideText, SHOWN_CHARACTERS};
use crate::{UtcTime, must_escape};

/// Whether `c` must be escaped, as `must_escape`'s documentation defines it and written here
/// without it: a control character (general category Cc, which `char::is_control` reports), a
/// format character (Cf, from [`FORMAT_RANGES`]), or the line or paragraph separator.
fn must_be_escaped(c: char) -> bool {
    c.is_control()
        || c == '\u{2028}'
        || c == '\u{2029}'
        || FORMAT_RANGES
            .iter()
            .any(|(first, last)| (*first..=*last).contains(&u32::from(c)))
}

/// The escaping as its documentation states it, written independently: `\n`, `\r` and `\t` as
/// such, every other character that must be escaped as `\u{…}` in lower-case hex, the rest as is.
fn escaped_by_the_documentation(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if must_be_escaped(c) => {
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

/// Every character of general category Cf (format) in Unicode 16.0, the version `must_escape`
/// documents, by range: the lines with `; Cf` of `extracted/DerivedGeneralCategory.txt` of the
/// Unicode Character Database 16.0.0, which totals 170 code points. Written here as data, from
/// that file, rather than taken from the table under test: the soft hyphen, the Arabic, Syriac
/// and Mongolian marks, the zero-width characters, the directional marks, embeddings, overrides
/// and isolates, the invisible operators, the byte-order mark, the interlinear annotation marks,
/// and the Kaithi, Egyptian, shorthand, musical and tag format characters.
const FORMAT_RANGES: [(u32, u32); 21] = [
    (0x00AD, 0x00AD),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x0890, 0x0891),
    (0x08E2, 0x08E2),
    (0x180E, 0x180E),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x2066, 0x206F),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFB),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x13430, 0x1343F),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE007F),
];

/// A character in one of [`FORMAT_RANGES`] or just outside it, where a table kept by hand goes
/// wrong first.
fn near_format() -> impl Strategy<Value = char> {
    (
        prop::sample::select(&FORMAT_RANGES[..]),
        any::<prop::sample::Index>(),
    )
        .prop_filter_map("a char", |((first, last), at)| {
            let span = usize::try_from(last - first).ok()? + 3;
            let offset = u32::try_from(at.index(span)).ok()?;
            char::from_u32((first - 1) + offset)
        })
}

/// Any character, mostly the hostile ones of the kit and the format characters and their
/// neighbours.
fn any_char() -> impl Strategy<Value = char> {
    prop_oneof![2 => hostile_char(), 1 => near_format()]
}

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
    fn escaped_text_holds_no_character_that_must_be_escaped(
        text in prop::collection::vec(any_char(), 0..64)
            .prop_map(|chars| chars.into_iter().collect::<String>()),
    ) {
        covers!(P: "ARC-004");
        let shown = Escaped(&text).to_string();
        prop_assert!(!shown.chars().any(must_be_escaped), "{shown:?}");
        prop_assert!(!shown.contains('\n'));
        prop_assert_eq!(&shown, &escaped_by_the_documentation(&text));
        if !text.chars().any(must_be_escaped) {
            prop_assert_eq!(shown, text);
        }
    }

    /// A character must be escaped exactly when it is a control character (Cc), the line or
    /// paragraph separator, or a format character (Cf) of Unicode 16.0, as restated above: every
    /// one that can hide or reorder text is escaped, and nothing else, so no ordinary letter,
    /// digit or space. The characters are drawn mostly from those ranges and their edges, since
    /// few of all `char` values are in them.
    #[test]
    fn exactly_the_controls_separators_and_format_characters_must_be_escaped(c in any_char()) {
        covers!(P: "ARC-004");
        prop_assert_eq!(must_escape(c), must_be_escaped(c), "U+{:04X}", u32::from(c));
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

proptest! {
    #![proptest_config(config(2_000))]

    /// SEC-128: whatever a name, an address or a code from outside holds, what is shown holds no
    /// character that must be escaped, at most 200 characters and the ellipsis, and is the start
    /// of the details; the details are the value with exactly those characters marked.
    #[test]
    fn text_from_outside_is_shown_marked_and_cut(
        text in prop::collection::vec(any_char(), 0..260)
            .prop_map(|chars| chars.into_iter().collect::<String>()),
    ) {
        covers!(P: "SEC-128");
        let cleaned = OutsideText::clean(&text);
        let expected: String = text
            .chars()
            .map(|c| if must_be_escaped(c) { MARK } else { c })
            .collect();
        prop_assert_eq!(cleaned.details(), expected.as_str());
        prop_assert!(!cleaned.shown().chars().any(must_escape));
        let count = text.chars().count();
        prop_assert_eq!(cleaned.was_cut(), count > SHOWN_CHARACTERS);
        if cleaned.was_cut() {
            let kept: String = expected.chars().take(SHOWN_CHARACTERS).collect();
            prop_assert_eq!(cleaned.shown(), format!("{kept}{ELLIPSIS}"));
        } else {
            prop_assert_eq!(cleaned.shown(), cleaned.details());
        }
    }
}

/// The restated table is the one `DerivedGeneralCategory.txt` 16.0.0 totals: 170 code points in
/// ranges that are ordered and apart, so a slip in copying it shows here.
#[test]
fn the_restated_format_table_has_the_size_unicode_gives_it() {
    covers!("ARC-004");
    let total: u32 = FORMAT_RANGES
        .iter()
        .map(|(first, last)| last - first + 1)
        .sum();
    assert_eq!(total, 170);
    assert!(
        FORMAT_RANGES
            .windows(2)
            .all(|pair| pair[0].1 + 1 < pair[1].0)
    );
}
