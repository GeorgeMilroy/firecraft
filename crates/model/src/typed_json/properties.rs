//! Property tests of Typed JSON: the round trips of JOB-040 and QA-061, and the canonical form
//! of JOB-262.

use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::*;
use crate::firestore::properties::{document_path, double, fields, this_database, value};
use crate::firestore::{Document, Value};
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
    /// equal; and equal values (NaN with any payload) have one canonical form.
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
    fn a_double_is_written_shortest_and_reads_back(double in double()) {
        covers!(P: "JOB-262");
        if let Some(number) = Number::from_f64(double) {
            let back = number.as_f64().unwrap();
            prop_assert!(back == double, "{}", number.as_text());
            let shortest = format!("{:e}", double.abs());
            let digits = shortest.split('e').next().unwrap().chars().filter(char::is_ascii_digit).count();
            let written = number.as_text().split(['e', 'E']).next().unwrap()
                .trim_start_matches(['-', '0', '.']).chars().filter(char::is_ascii_digit).collect::<String>();
            prop_assert!(written.trim_end_matches('0').len() <= digits.max(1), "{}", number.as_text());
        } else {
            prop_assert!(!double.is_finite());
        }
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
