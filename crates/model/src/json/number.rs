//! A JSON number that keeps the text of its token, and the shortest form of a double that
//! ECMAScript writes and RFC 8785 prescribes.

use std::fmt;

/// A JSON number, kept as the exact text of its token.
///
/// The token was checked against the grammar of RFC 8259 when it was read or built, so the
/// accessors only convert. Its `Debug` form is `Number`, without the digits: a number read from
/// a document is the document's data (SEC-091).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Number {
    text: String,
}

impl fmt::Debug for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Number")
    }
}

impl Number {
    /// A token already checked against the grammar by the reader.
    pub(super) fn checked(token: &str) -> Self {
        Self {
            text: token.to_owned(),
        }
    }

    /// `text` as a number, when it is exactly one JSON number token: `-0`, `1e400` and
    /// `9223372036854775808` are; `+1`, `01`, `.5`, `1.` and ` 1` are not.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        is_number_token(text.as_bytes()).then(|| Self::checked(text))
    }

    /// `value` in decimal.
    #[must_use]
    pub fn from_u64(value: u64) -> Self {
        Self {
            text: value.to_string(),
        }
    }

    /// `value` in decimal, with a minus sign when it is negative.
    #[must_use]
    pub fn from_i64(value: i64) -> Self {
        Self {
            text: value.to_string(),
        }
    }

    /// `value` in the shortest form that reads back to the same double, written as ECMAScript's
    /// `Number::toString` writes it (RFC 8785, section 3.2.2.3): `0` for both zeros, `1e+21`,
    /// `1e-7`, `0.000001`, `5e-324`. `None` for NaN and the infinities, which JSON cannot hold.
    #[must_use]
    pub fn from_f64(value: f64) -> Option<Self> {
        ecmascript(value).map(|text| Self { text })
    }

    /// The text of the token.
    #[must_use]
    pub fn as_text(&self) -> &str {
        &self.text
    }

    /// Whether the token has a fraction (`.`) or an exponent (`e`, `E`): the reader of Typed
    /// JSON takes such a number as a double and any other as an integer (JOB-040).
    #[must_use]
    pub fn has_fraction_or_exponent(&self) -> bool {
        self.text
            .bytes()
            .any(|byte| matches!(byte, b'.' | b'e' | b'E'))
    }

    /// The value of a token written as a whole number without sign, fraction or exponent that
    /// fits 64 bits: `Some(8080)` for `8080`, `None` for `-1`, `-0`, `1.0`, `1e3` or
    /// `18446744073709551616`.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        if self.text.starts_with('-') || self.has_fraction_or_exponent() {
            return None;
        }
        self.text.parse().ok()
    }

    /// The value of a token written without fraction or exponent that fits a signed 64-bit
    /// integer: `Some(-1)` for `-1`, `Some(0)` for `-0`, `None` for `1.0`, `1e3` or
    /// `9223372036854775808`.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        if self.has_fraction_or_exponent() {
            return None;
        }
        self.text.parse().ok()
    }

    /// The double nearest to the token, rounded as IEEE 754 rounds (`1e-400` is `0.0`, `-0` is
    /// `-0.0`); `None` when the token is too large for any finite double (`1e400`).
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        self.text
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
    }

    /// Whether the token names `value` itself, so that reading it as that double loses nothing:
    /// its decimal number is the double's exact one, or that of the double's shortest text, by
    /// which `0.1` names the double nearest to it. `9007199254740993` does not name the double
    /// 9007199254740992.0 it is rounded to, nor `-0` the double 0.0.
    #[must_use]
    pub fn names(&self, value: f64) -> bool {
        let token = Decimal::of(&self.text);
        let same = |text: &str| token.is_some() && token == Decimal::of(text);
        value.is_finite()
            && self.text.starts_with('-') == value.is_sign_negative()
            && (Self::from_f64(value).is_some_and(|shortest| same(&shortest.text))
                || same(&format!("{value:.766e}")))
    }
}

/// The magnitude a number token names: its digits from the first to the last that is not zero,
/// and the power of ten of the first. Zero has no digits.
#[derive(PartialEq, Eq)]
struct Decimal {
    digits: String,
    exponent: i64,
}

impl Decimal {
    /// `None` when the exponent does not fit 64 bits.
    fn of(token: &str) -> Option<Self> {
        let token = token.strip_prefix('-').unwrap_or(token);
        let (mantissa, exponent) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let all = format!("{whole}{fraction}");
        let digits = all.trim_start_matches('0');
        if digits.is_empty() {
            return Some(Self {
                digits: String::new(),
                exponent: 0,
            });
        }
        let zeros = i64::try_from(all.len().checked_sub(digits.len())?).ok()?;
        let first = i64::try_from(whole.len()).ok()?.checked_sub(1)?;
        Some(Self {
            digits: digits.trim_end_matches('0').to_owned(),
            exponent: exponent
                .parse::<i64>()
                .ok()?
                .checked_add(first)?
                .checked_sub(zeros)?,
        })
    }
}

/// Whether `bytes` is exactly one number token of RFC 8259.
fn is_number_token(bytes: &[u8]) -> bool {
    let mut rest = bytes;
    if let [b'-', tail @ ..] = rest {
        rest = tail;
    }
    rest = match rest {
        [b'0', tail @ ..] => tail,
        [b'1'..=b'9', tail @ ..] => skip_digits(tail),
        _ => return false,
    };
    if let [b'.', tail @ ..] = rest {
        let after = skip_digits(tail);
        if after.len() == tail.len() {
            return false;
        }
        rest = after;
    }
    if let [b'e' | b'E', tail @ ..] = rest {
        let tail = match tail {
            [b'+' | b'-', signed @ ..] => signed,
            unsigned => unsigned,
        };
        let after = skip_digits(tail);
        if after.len() == tail.len() {
            return false;
        }
        rest = after;
    }
    rest.is_empty()
}

fn skip_digits(mut bytes: &[u8]) -> &[u8] {
    while let [b'0'..=b'9', tail @ ..] = bytes {
        bytes = tail;
    }
    bytes
}

/// The shortest decimal digits of `value` that read back to it, and the exponent of the first
/// digit, from the standard library's `LowerExp` form (`1.2345e-7`), which writes the shortest
/// round-trip digits. Only the digits and the exponent are taken from it; the layout is
/// ECMAScript's, written below.
///
/// Where two strings of that length lie exactly as far from `value`, ECMAScript takes the one
/// whose last digit is even (ECMA-262, section 6.1.6.1.20, note 2), which the standard library
/// does not promise: `1424953923781206.25` is written `1424953923781206.2` (RFC 8785, appendix
/// B). [`even_on_tie`] settles that case.
fn shortest_digits(value: f64) -> Option<(String, i64)> {
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e')?;
    let exponent: i64 = exponent.parse().ok()?;
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    // `LowerExp` writes no trailing zero after the point, so the digits are the shortest.
    Some(even_on_tie(value.abs(), digits, exponent))
}

/// The digits of a double that has them all within 767 significant digits, which every finite
/// double does: its exact decimal value, with its exponent.
fn exact_digits(value: f64) -> Option<(Vec<u8>, i64)> {
    let exact = format!("{value:.766e}");
    let (mantissa, exponent) = exact.split_once('e')?;
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    Some((digits, exponent.parse().ok()?))
}

/// `digits` plus one in its last place, and whether that carried into a new first digit.
fn increment(digits: &[u8]) -> (Vec<u8>, bool) {
    let mut out = digits.to_vec();
    for digit in out.iter_mut().rev() {
        if *digit == b'9' {
            *digit = b'0';
        } else {
            *digit = digit.saturating_add(1);
            return (out, false);
        }
    }
    out.insert(0, b'1');
    (out, true)
}

/// The shortest `digits` (with the `exponent` of the first) of `value`, replaced by the other
/// string of the same length when `value` lies exactly between the two and the other ends in an
/// even digit and still reads back to `value`.
fn even_on_tie(value: f64, digits: String, exponent: i64) -> (String, i64) {
    let ends_odd = digits
        .bytes()
        .last()
        .is_some_and(|last| last.wrapping_sub(b'0') % 2 == 1);
    if !ends_odd {
        return (digits, exponent);
    }
    let Some((exact, exact_exponent)) = exact_digits(value) else {
        return (digits, exponent);
    };
    let length = digits.len();
    let tie = exact_exponent == exponent
        && exact.get(length) == Some(&b'5')
        && exact
            .get(length.saturating_add(1)..)
            .is_some_and(|rest| rest.iter().all(|digit| *digit == b'0'));
    if !tie {
        return (digits, exponent);
    }
    let Some(floor) = exact.get(..length) else {
        return (digits, exponent);
    };
    // The two candidates are the exact value cut after `length` digits, and that plus one.
    let (other, other_exponent) = if floor == digits.as_bytes() {
        let (up, carried) = increment(floor);
        (
            up,
            if carried {
                exponent.saturating_add(1)
            } else {
                exponent
            },
        )
    } else {
        (floor.to_vec(), exponent)
    };
    let mut other = String::from_utf8(other).unwrap_or_default();
    while other.len() > 1 && other.ends_with('0') {
        other.pop();
    }
    let reads_back = format!("0.{other}e{}", other_exponent.saturating_add(1))
        .parse::<f64>()
        .is_ok_and(|read| read == value);
    if reads_back && other.len() <= length {
        (other, other_exponent)
    } else {
        (digits, exponent)
    }
}

/// ECMAScript's `Number::toString(value)` for a finite double (ECMA-262, section 6.1.6.1.20),
/// which RFC 8785 adopts. With `k` the number of shortest digits and `n` the position of the
/// decimal point relative to them (the value is `0.d₁d₂…dₖ × 10ⁿ`):
///
/// - `k ≤ n ≤ 21`: the digits followed by `n − k` zeros;
/// - `0 < n ≤ 21`: the first `n` digits, a point, the rest;
/// - `−6 < n ≤ 0`: `0.`, `−n` zeros, the digits;
/// - otherwise the exponent form: the first digit, a point and the rest when `k > 1`, `e`, the
///   sign of `n − 1` (`+` or `-`) and its magnitude.
fn ecmascript(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 {
        // Both zeros are written `0` (RFC 8785, section 3.2.2.3).
        return Some(String::from("0"));
    }
    let (digits, exponent) = shortest_digits(value)?;
    let k = i64::try_from(digits.len()).ok()?;
    let n = exponent.checked_add(1)?;
    let mut out = String::new();
    if value.is_sign_negative() {
        out.push('-');
    }
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..n.checked_sub(k)? {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        let whole = usize::try_from(n).ok()?;
        out.extend(digits.chars().take(whole));
        out.push('.');
        out.extend(digits.chars().skip(whole));
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..n.checked_neg()? {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let mut chars = digits.chars();
        out.extend(chars.next());
        let rest: String = chars.collect();
        if !rest.is_empty() {
            out.push('.');
            out.push_str(&rest);
        }
        out.push('e');
        let power = n.checked_sub(1)?;
        out.push(if power < 0 { '-' } else { '+' });
        out.push_str(&power.unsigned_abs().to_string());
    }
    Some(out)
}
