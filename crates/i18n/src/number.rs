//! The numbers of the interface itself, in groups of three digits when that is asked for
//! (`appearance.digit_grouping`, ARC-094).
//!
//! Whether they are grouped is process-wide, as the language is and for the same reason: `tr!`
//! writes the count of a message deep inside interface code. It is off until a program turns it
//! on, so that what the command line prints stays as a script reads it.
//!
//! Only a count of a message and a number passed to [`number`] are grouped. The value of a
//! document is never written through this module (UX-066).

use core::fmt::Display;
use core::sync::atomic::{AtomicBool, Ordering};

/// Between two groups of digits, as English writes them. No port reports what the locale of the
/// system uses.
const SEPARATOR: char = ',';

/// The digits of one group.
const GROUP: usize = 3;

static GROUPED: AtomicBool = AtomicBool::new(false);

/// Whether the interface groups the digits of its own numbers from now on.
pub fn group_digits(on: bool) {
    GROUPED.store(on, Ordering::Relaxed);
}

/// Whether the interface groups the digits of its own numbers.
#[must_use]
pub fn digits_are_grouped() -> bool {
    GROUPED.load(Ordering::Relaxed)
}

/// `value`, a number of the interface itself, as text: `12,480`, or `12480` where digits are not
/// grouped.
#[must_use]
pub fn number(value: impl Display) -> String {
    let text = value.to_string();
    if digits_are_grouped() {
        in_groups(&text)
    } else {
        text
    }
}

/// `text` with the digits before any fraction in groups; text that is no number stays as it is.
fn in_groups(text: &str) -> String {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let whole = unsigned.split('.').next().unwrap_or_default();
    if whole.is_empty() || !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return text.to_owned();
    }
    let sign = text.len().saturating_sub(unsigned.len());
    let mut out = String::with_capacity(text.len().saturating_add(whole.len()));
    out.extend(text.chars().take(sign));
    for (at, digit) in whole.chars().enumerate() {
        let left = whole.len().saturating_sub(at);
        if at > 0 && left.is_multiple_of(GROUP) {
            out.push(SEPARATOR);
        }
        out.push(digit);
    }
    out.push_str(unsigned.strip_prefix(whole).unwrap_or_default());
    out
}

#[cfg(test)]
mod tests {
    use super::{digits_are_grouped, group_digits, in_groups, number};
    use firecraft_testkit::covers;

    /// The switch is one for the process and the tests share it, so one test turns it.
    #[test]
    fn the_numbers_of_the_interface_are_grouped_only_when_that_is_on() {
        covers!("ARC-094");
        assert!(!digits_are_grouped(), "a command line prints plain digits");
        let said = || {
            crate::tr!(
                one: "{count} number",
                other: "{count} numbers",
                count = 12_480_u32
            )
        };
        assert_eq!(
            (number(12_480), said()),
            ("12480".into(), "12480 numbers".into())
        );
        group_digits(true);
        let grouped = (number(12_480), said());
        group_digits(false);
        assert_eq!(grouped, ("12,480".into(), "12,480 numbers".into()));
    }

    #[test]
    fn only_the_whole_part_of_a_number_is_grouped() {
        covers!("ARC-094");
        for (text, grouped) in [
            ("0", "0"),
            ("999", "999"),
            ("1000", "1,000"),
            ("-1000", "-1,000"),
            ("-100", "-100"),
            ("1234567", "1,234,567"),
            ("1023.5", "1,023.5"),
            ("18446744073709551615", "18,446,744,073,709,551,615"),
            ("", ""),
            ("n/a", "n/a"),
            ("1e10", "1e10"),
        ] {
            assert_eq!(in_groups(text), grouped, "{text}");
        }
    }
}
