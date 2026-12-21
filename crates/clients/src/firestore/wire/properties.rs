//! Every value round-trips through its REST JSON (JOB-040, FS-094), including after the text is
//! written and read again, so that a value FireCraft does not edit is sent back as it came.
//!
//! The generators are those of the model's own property tests (`firecraft_model::firestore`'s
//! test module, which other crates cannot reach), repeated here.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the lengths and counts here are small and fixed by the test"
)]

use firecraft_model::firestore::{
    DatabaseName, DocumentPath, GeoPoint, Map, Reference, Timestamp, Value,
};
use firecraft_model::json::{self, Limits, Style};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use super::{read_fields, read_value, write_fields, write_value};

fn name() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => hostile_text(10).prop_filter("a name is not empty", |name| !name.is_empty()),
        1 => hostile_text(4).prop_map(|middle| format!("__{middle}__")),
        2 => prop::sample::select(&[
            "a", "b", "a.b", "`", "\\", "\"", "\u{ff61}", "\u{1f600}", "__type__", "value",
            "nullValue", "fields", "values",
        ][..])
        .prop_map(str::to_owned),
    ]
}

fn double() -> impl Strategy<Value = f64> {
    prop_oneof![
        3 => any::<u64>().prop_map(f64::from_bits),
        2 => any::<f64>(),
        1 => (-1_000_000_i64..1_000_000).prop_map(|whole| whole as f64),
        2 => prop::sample::select(&[
            0.0, -0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e21, 1e-7, 5e-324,
            f64::MAX, f64::MIN, 42.0, 0.5, 9_007_199_254_740_992.0, 1_424_953_923_781_206.2,
        ][..]),
    ]
}

fn integer() -> impl Strategy<Value = i64> {
    prop_oneof![
        3 => any::<i64>(),
        1 => -1_000_i64..1_000,
        1 => prop::sample::select(&[0, 9_007_199_254_740_993, i64::MIN, i64::MAX][..]),
    ]
}

fn segment() -> impl Strategy<Value = String> {
    hostile_text(6)
        .prop_map(|text| text.replace('/', ""))
        .prop_filter("a segment is not empty", |text| !text.is_empty())
}

fn reference() -> impl Strategy<Value = Reference> {
    let database = prop_oneof![
        Just(DatabaseName::new("demo-project", "(default)").unwrap()),
        Just(DatabaseName::new("demo-project", "other-db").unwrap()),
    ];
    let path = prop::collection::vec((segment(), segment()), 1..4).prop_map(|pairs| {
        DocumentPath::from_segments(pairs.into_iter().flat_map(|(a, b)| [a, b]).collect()).unwrap()
    });
    (database, path).prop_map(|(database, path)| Reference { database, path })
}

fn timestamp() -> impl Strategy<Value = Timestamp> {
    prop_oneof![
        3 => Timestamp::MIN.micros()..=Timestamp::MAX.micros(),
        1 => prop::sample::select(vec![Timestamp::MIN.micros(), Timestamp::MAX.micros(), 0, -1]),
    ]
    .prop_map(|micros| Timestamp::from_micros(micros).unwrap())
}

fn leaf() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Boolean),
        integer().prop_map(Value::Integer),
        double().prop_map(Value::Double),
        timestamp().prop_map(Value::Timestamp),
        hostile_text(12).prop_map(Value::String),
        prop::collection::vec(any::<u8>(), 0..12).prop_map(Value::Bytes),
        reference().prop_map(Value::Reference),
        (double(), double()).prop_map(|(latitude, longitude)| Value::GeoPoint(GeoPoint {
            latitude,
            longitude
        })),
        prop::collection::vec(double(), 0..4).prop_map(Value::Vector),
    ]
}

fn value(depth: u32) -> impl Strategy<Value = Value> {
    leaf().prop_recursive(depth, 64, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::vec((name(), inner), 0..4)
                .prop_map(|fields| Value::Map(fields.into_iter().collect())),
        ]
    })
}

fn fields(depth: u32) -> impl Strategy<Value = Map> {
    prop::collection::vec((name(), value(depth)), 0..5)
        .prop_map(|fields| fields.into_iter().collect())
}

/// Whether `value` holds a map of exactly a vector's shape, which the wire cannot tell from a
/// vector (KC-035a): such a map reads back as the vector it stands for.
fn holds_vector_shaped_map(value: &Value) -> bool {
    match value {
        Value::Map(map) => {
            let shaped = map.len() == 2
                && map.get("__type__") == Some(&Value::String("__vector__".to_owned()))
                && matches!(map.get("value"), Some(Value::Array(items)) if items.iter().all(|item| matches!(item, Value::Double(_))));
            shaped || map.iter().any(|(_, value)| holds_vector_shaped_map(value))
        }
        Value::Array(items) => items.iter().any(holds_vector_shaped_map),
        _ => false,
    }
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn every_value_reads_back_equal_from_its_wire_form(value in value(6)) {
        covers!(P: "JOB-040", "QA-061");
        prop_assume!(!holds_vector_shaped_map(&value));
        prop_assert_eq!(read_value(&write_value(&value)), Ok(value.clone()));
        // And from the text that is sent, read as an answer is.
        let text = json::write(&write_value(&value), Style::Compact);
        let parsed = json::read(text.as_bytes(), Limits { max_bytes: 1 << 24, max_depth: 512 }).unwrap();
        prop_assert_eq!(read_value(&parsed), Ok(value));
    }

    #[test]
    fn every_map_of_fields_reads_back_equal_from_its_wire_form(map in fields(4)) {
        covers!(P: "JOB-040");
        prop_assume!(!map.iter().any(|(_, value)| holds_vector_shaped_map(value)));
        let text = json::write(&write_fields(&map), Style::Compact);
        let parsed = json::read(text.as_bytes(), Limits { max_bytes: 1 << 24, max_depth: 512 }).unwrap();
        prop_assert_eq!(read_fields(&parsed), Ok(map));
    }
}
