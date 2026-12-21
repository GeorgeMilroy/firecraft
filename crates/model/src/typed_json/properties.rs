//! Property tests of Typed JSON: the round trips of JOB-040 and QA-061, and the canonical form
//! of JOB-262.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: sizes, depths and boundaries are computed far from any overflow"
)]

use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::*;
use crate::firestore::properties::{document_path, double, fields, this_database, value};
use crate::firestore::{DatabaseName, Document, Value};
use crate::json::{self, Limits, Number, Style};

/// Limits wide enough for any generated value.
const LIMITS: Limits = Limits {
    max_bytes: usize::MAX,
    max_depth: 256,
};

/// The text as a JSON tool that treats every number as an IEEE double writes it again: each
/// number read as `f64` and written in the shortest form (JOB-040's second clause).
fn through_doubles(value: &json::Value) -> json::Value {
    match value {
        json::Value::Number(number) => {
            let double = number.as_f64().unwrap();
            json::Value::Number(Number::from_f64(double).unwrap())
        }
        json::Value::Array(items) => {
            json::Value::Array(items.iter().map(through_doubles).collect())
        }
        json::Value::Object(members) => json::Value::Object(
            members
                .iter()
                .map(|(name, member)| (name.clone(), through_doubles(member)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `value` with every zero, in doubles, geopoints and vectors, made −0.0.
fn negative_zeros(value: &Value) -> Value {
    let flip = |double: f64| if double == 0.0 { -0.0 } else { double };
    match value {
        Value::Double(double) => Value::Double(flip(*double)),
        Value::Vector(values) => Value::Vector(values.iter().copied().map(flip).collect()),
        Value::GeoPoint(point) => Value::GeoPoint(crate::firestore::GeoPoint {
            latitude: flip(point.latitude),
            longitude: flip(point.longitude),
        }),
        Value::Array(items) => Value::Array(items.iter().map(negative_zeros).collect()),
        Value::Map(map) => Value::Map(
            map.iter()
                .map(|(name, value)| (name.clone(), negative_zeros(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// `value` with each NaN given another payload: equal to it under JOB-040.
fn other_nans(value: &Value) -> Value {
    let nan = |double: f64| {
        if double.is_nan() {
            f64::from_bits(0xfff8_0000_0000_0abc)
        } else {
            double
        }
    };
    match value {
        Value::Double(double) => Value::Double(nan(*double)),
        Value::Vector(values) => Value::Vector(values.iter().copied().map(nan).collect()),
        Value::GeoPoint(point) => Value::GeoPoint(crate::firestore::GeoPoint {
            latitude: nan(point.latitude),
            longitude: nan(point.longitude),
        }),
        Value::Array(items) => Value::Array(items.iter().map(other_nans).collect()),
        Value::Map(map) => Value::Map(
            map.iter()
                .map(|(name, value)| (name.clone(), other_nans(value)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The Typed JSON of a value written another way that reads back to an equal value: the
/// members of every object in the reverse order, a reference to `this` database by its full
/// name, and a timestamp with three more fraction digits, all zero.
fn rebuilt(value: &json::Value, this: &DatabaseName) -> json::Value {
    match value {
        json::Value::Array(items) => {
            json::Value::Array(items.iter().map(|item| rebuilt(item, this)).collect())
        }
        json::Value::Object(members) => match members.as_slice() {
            // A map's own fields are not markers, whatever their names: only their values are
            // written another way.
            [(name, json::Value::Object(fields))] if name == "$map" => json::Value::Object(vec![(
                name.clone(),
                json::Value::Object(
                    fields
                        .iter()
                        .rev()
                        .map(|(field, member)| (field.clone(), rebuilt(member, this)))
                        .collect(),
                ),
            )]),
            [(name, json::Value::String(path))] if name == "$reference" => {
                json::Value::Object(vec![(
                    name.clone(),
                    json::Value::Object(vec![
                        (String::from("path"), json::Value::String(path.clone())),
                        (String::from("database"), json::Value::String(this.format())),
                    ]),
                )])
            }
            [(name, json::Value::String(time))] if name == "$timestamp" => json::Value::Object(
                vec![(name.clone(), json::Value::String(time.replace('Z', "000Z")))],
            ),
            _ => json::Value::Object(
                members
                    .iter()
                    .rev()
                    .map(|(name, member)| (name.clone(), rebuilt(member, this)))
                    .collect(),
            ),
        },
        other => other.clone(),
    }
}

/// The digits of a number's text, without its sign, point, exponent and the zeros at either
/// end.
fn significant_digits(text: &str) -> String {
    let mantissa = text
        .trim_start_matches('-')
        .split(['e', 'E'])
        .next()
        .unwrap_or_default();
    mantissa
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .trim_start_matches('0')
        .trim_end_matches('0')
        .to_owned()
}

proptest! {
    #![proptest_config(config(1_024))]

    #[test]
    fn a_value_reads_back_from_its_typed_json(value in value(6), indented in any::<bool>()) {
        covers!(P: "JOB-040", "QA-061");
        let this = this_database();
        let style = if indented { Style::Indented } else { Style::Compact };
        let text = write_value(&value, &this, style);
        prop_assert_eq!(read_value(text.as_bytes(), LIMITS, &this), Ok(value));
    }

    #[test]
    fn a_value_reads_back_after_a_tool_that_reads_numbers_as_doubles(value in value(6)) {
        covers!(P: "JOB-040", "QA-061");
        let this = this_database();
        let again = through_doubles(&encode(&value, &this));
        let text = json::write(&again, Style::Compact);
        prop_assert_eq!(read_value(text.as_bytes(), LIMITS, &this), Ok(value));
    }

    #[test]
    fn a_document_reads_back_from_its_envelope(
        path in document_path(),
        fields in fields(4),
        times in any::<Option<(i64, i64)>>(),
    ) {
        covers!(P: "JOB-040", "QA-061");
        let this = this_database();
        let time = |micros: i64| crate::firestore::Timestamp::from_micros(micros.rem_euclid(1 << 50));
        let document = Document {
            path,
            fields,
            create_time: times.and_then(|(create, _)| time(create)),
            update_time: times.and_then(|(_, update)| time(update)),
        };
        let text = write_document(&document, &this, Style::Compact);
        prop_assert_eq!(read_document(text.as_bytes(), LIMITS, &this), Ok(document.clone()));
        let again = json::write(&through_doubles(&json::read(text.as_bytes(), LIMITS).unwrap()), Style::Compact);
        prop_assert_eq!(read_document(again.as_bytes(), LIMITS, &this), Ok(document));
    }

    /// The canonical form decodes back to the value, so two values with one canonical form are
    /// equal; and equal values built differently (a map's fields given in another order, a
    /// reference to this database by its full name, a NaN of another bit pattern, a timestamp
    /// with trailing zero digits) have one canonical form.
    #[test]
    fn the_canonical_form_is_the_same_exactly_when_values_are_equal(
        left in value(5),
        right in value(5),
    ) {
        covers!(P: "JOB-262");
        let this = this_database();
        let canonical = canonical_value(&left, &this);
        prop_assert_eq!(read_value(canonical.as_bytes(), LIMITS, &this), Ok(left.clone()));
        prop_assert_eq!(&canonical_value(&other_nans(&left), &this), &canonical);
        let reordered = match &left {
            Value::Map(map) => {
                let mut fields: Vec<(String, Value)> = map.clone().into_iter().collect();
                fields.reverse();
                Value::Map(fields.into_iter().collect())
            }
            other => other.clone(),
        };
        prop_assert_eq!(&canonical_value(&reordered, &this), &canonical);
        let text = json::write(&rebuilt(&encode(&left, &this), &this), Style::Compact);
        let built = read_value(text.as_bytes(), LIMITS, &this);
        prop_assert_eq!(built.as_ref(), Ok(&left));
        prop_assert_eq!(&canonical_value(&built.unwrap(), &this), &canonical);
        prop_assert_eq!(canonical == canonical_value(&right, &this), left == right);
        // RFC 8785 is a fixed point: the canonical text read and written canonically again.
        let again = json::write(&json::read(canonical.as_bytes(), LIMITS).unwrap(), Style::Canonical);
        prop_assert_eq!(again, canonical);
    }

    #[test]
    fn hash_rule_one_does_not_tell_the_zeros_apart(value in value(5)) {
        covers!(P: "JOB-262");
        let this = this_database();
        prop_assert_eq!(
            HashRule::One.value_bytes(&value, &this),
            HashRule::One.value_bytes(&negative_zeros(&value), &this)
        );
    }

    #[test]
    fn a_double_is_written_so_that_it_reads_back(double in double()) {
        covers!(P: "JOB-262");
        if let Some(number) = Number::from_f64(double) {
            let back = number.as_f64().unwrap();
            prop_assert!(back == double, "{}", number.as_text());
        } else {
            prop_assert!(!double.is_finite());
        }
    }
}

proptest! {
    #![proptest_config(config(4_096))]

    /// ECMAScript writes, among the shortest digit strings that read back, the one closest to
    /// the value. The correctly rounded string of the same length is the closest one: whenever
    /// it reads back, the digits written are its digits. This oracle takes its digits from the
    /// standard library's rounding to a given precision, not from the shortest form it checks.
    #[test]
    fn a_double_is_written_with_the_closest_shortest_digits(bits in any::<u64>()) {
        covers!(P: "JOB-262");
        let double = f64::from_bits(bits);
        prop_assume!(double.is_finite() && double != 0.0);
        let number = Number::from_f64(double).unwrap();
        let digits = significant_digits(number.as_text());
        let length = digits.len().max(1);
        let rounded = format!("{:.*e}", length - 1, double.abs());
        prop_assume!(rounded.parse::<f64>().unwrap() == double.abs());
        prop_assert_eq!(digits, significant_digits(&rounded), "{}", number.as_text());
    }

    /// Exact ties between two 17-digit strings that both read back, n + 0.25 and n + 0.75 in
    /// [2⁵⁰, 2⁵¹), go to the even digit, as the correctly rounded text does.
    #[test]
    fn a_tie_between_two_shortest_texts_goes_to_even(
        whole in (1_u64 << 50)..(1_u64 << 51),
        quarter in prop::sample::select(&[0.25_f64, 0.75][..]),
    ) {
        covers!(P: "JOB-262");
        #[expect(clippy::cast_precision_loss, reason = "below 2⁵¹ every integer is a double")]
        let double = whole as f64 + quarter;
        let number = Number::from_f64(double).unwrap();
        let expected = format!("{double:.16e}");
        prop_assert_eq!(significant_digits(number.as_text()), significant_digits(&expected));
        let last = expected.split('e').next().unwrap().chars().last().unwrap();
        prop_assert!(matches!(last, '0' | '2' | '4' | '6' | '8'), "{}", expected);
    }

    #[test]
    fn plain_json_is_always_json(value in value(5)) {
        covers!(P: "ARC-004");
        let this = this_database();
        let text = plain_text(&value, &this, Style::Compact);
        prop_assert!(json::read(text.as_bytes(), LIMITS).is_ok());
    }

    #[test]
    fn decoding_any_json_returns_a_value_or_a_rule(json in firecraft_testkit::property::json_value(4)) {
        covers!(P: "ARC-004");
        let text = json.to_string();
        let this = this_database();
        match read_value(text.as_bytes(), LIMITS, &this) {
            Ok(value) => {
                // What decodes encodes to Typed JSON that decodes to the same value.
                let again = write_value(&value, &this, Style::Compact);
                prop_assert_eq!(read_value(again.as_bytes(), LIMITS, &this), Ok(value));
            }
            Err(error) => {
                let shown = format!("{error:?} {}", error.to_error());
                prop_assert!(!shown.contains('"'), "{}", shown);
            }
        }
    }
}
