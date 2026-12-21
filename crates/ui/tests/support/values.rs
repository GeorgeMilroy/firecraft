//! Generators of Firestore values for the property tests of the editors and the difference
//! view, written after the model's own (`firecraft_model::firestore::properties`, which only
//! the model's tests can reach): every type, every double's bit pattern, timestamps across the
//! whole range, hostile names and text, references into this database, another of the project
//! and another project, and maps and arrays nested a few levels.

#![allow(
    dead_code,
    clippy::unwrap_used,
    reason = "each test file uses part of the generators; a failed unwrap is how a test reports"
)]

use firecraft_model::firestore::{
    DatabaseName, DocumentPath, GeoPoint, Map, Reference, Timestamp, Value, check_id,
};
use firecraft_testkit::property::hostile_text;
use firecraft_testkit::property::proptest::prelude::*;

/// The database every generated value calls "this" one.
pub fn this_database() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

/// A field name KC-482 allows: not empty, short, hostile.
pub fn name() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => hostile_text(10).prop_filter("a name is not empty", |name| !name.is_empty()
            && !(name.len() >= 4 && name.starts_with("__") && name.ends_with("__"))),
        1 => prop::sample::select(&["$", "$int", "$map", "a.b", "`", "\\", "\u{1f600}", "value"][..])
            .prop_map(str::to_owned),
    ]
}

/// Any double: every bit pattern, so every NaN, both zeros, subnormals and the infinities.
pub fn double() -> impl Strategy<Value = f64> {
    prop_oneof![
        3 => any::<u64>().prop_map(f64::from_bits),
        1 => prop::sample::select(&[0.0, -0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 42.0][..]),
    ]
}

/// Any integer, the ends and the edges of the doubles' exact range included.
pub fn integer() -> impl Strategy<Value = i64> {
    prop_oneof![
        3 => any::<i64>(),
        1 => prop::sample::select(&[i64::MIN, i64::MAX, 0, -1, 9_007_199_254_740_993][..]),
    ]
}

/// Any timestamp FS-081 allows.
pub fn timestamp() -> impl Strategy<Value = Timestamp> {
    (Timestamp::MIN.micros()..=Timestamp::MAX.micros())
        .prop_map(|micros| Timestamp::from_micros(micros).unwrap())
}

fn valid_id() -> impl Strategy<Value = String> {
    prop_oneof![
        hostile_text(6),
        prop::sample::select(&["users", "ada", "projects", "databases", "documents", "0"][..])
            .prop_map(str::to_owned),
    ]
    .prop_filter("an ID KC-517 allows", |id| check_id(id).is_ok())
}

/// A document path whose IDs pass KC-517.
pub fn document_path() -> impl Strategy<Value = DocumentPath> {
    prop::collection::vec((valid_id(), valid_id()), 1..3).prop_map(|pairs| {
        DocumentPath::from_segments(pairs.into_iter().flat_map(|(a, b)| [a, b]).collect()).unwrap()
    })
}

/// A reference into this database, another of this project, or another project.
pub fn reference() -> impl Strategy<Value = Reference> {
    let database = prop::sample::select(vec![
        this_database(),
        DatabaseName::new("demo-project", "other-db").unwrap(),
        DatabaseName::new("other-project", "(default)").unwrap(),
    ]);
    (database, document_path()).prop_map(|(database, path)| Reference { database, path })
}

/// A geopoint within FS-081's ranges.
pub fn geopoint() -> impl Strategy<Value = GeoPoint> {
    (-90.0_f64..=90.0, -180.0_f64..=180.0).prop_map(|(latitude, longitude)| GeoPoint {
        latitude,
        longitude,
    })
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
        geopoint().prop_map(Value::GeoPoint),
        prop::collection::vec(double(), 0..4).prop_map(Value::Vector),
    ]
}

/// Any value an editor may be opened on: every type, maps and arrays nested up to `depth`
/// levels, read-only ones (vectors, maps with a reserved name) included.
pub fn value(depth: u32) -> impl Strategy<Value = Value> {
    leaf().prop_recursive(depth, 48, 4, |inner| {
        prop_oneof![
            4 => prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            4 => prop::collection::vec((name(), inner.clone()), 0..4)
                .prop_map(|fields| Value::Map(fields.into_iter().collect())),
            1 => inner.prop_map(|value| Value::Map(
                [(String::from("__key__"), value)].into_iter().collect()
            )),
        ]
    })
}

/// A document's fields.
pub fn fields(depth: u32) -> impl Strategy<Value = Map> {
    prop::collection::vec((name(), value(depth)), 0..5)
        .prop_map(|fields| fields.into_iter().collect())
}

/// Fields and a version of them with some fields removed, changed, added, at any depth: two
/// versions of a record that share most of what they hold.
pub fn two_versions(depth: u32) -> impl Strategy<Value = (Map, Map)> {
    (fields(depth), fields(depth), any::<u64>()).prop_map(|(first, extra, seed)| {
        let mut second = Map::new();
        for (index, (name, value)) in first.iter().enumerate() {
            match (seed >> (index % 32)) % 4 {
                // Removed.
                0 => {}
                // Changed in place.
                1 => {
                    second.insert(name.clone(), nudge(value));
                }
                _ => {
                    second.insert(name.clone(), value.clone());
                }
            }
        }
        for (name, value) in extra.iter() {
            if seed % 3 == 0 {
                second.insert(name.clone(), value.clone());
            }
        }
        (first, second)
    })
}

/// A value a little different from `value`: nested ones changed inside.
fn nudge(value: &Value) -> Value {
    match value {
        Value::Map(map) if !value.is_read_only() => {
            let mut changed = map.clone();
            if let Some(name) = map.names().next().cloned() {
                let inner = map.get(&name).map(nudge).unwrap_or(Value::Null);
                changed.insert(name, inner);
            } else {
                changed.insert(String::from("added"), Value::Boolean(true));
            }
            Value::Map(changed)
        }
        Value::Array(items) => {
            let mut changed = items.clone();
            match changed.first_mut() {
                Some(first) => *first = nudge(first),
                None => changed.push(Value::Null),
            }
            if items.len() > 2 {
                changed.pop();
            }
            Value::Array(changed)
        }
        Value::Integer(number) => Value::Double(*number as f64),
        Value::Double(number) => Value::Integer(*number as i64),
        Value::Null => Value::Boolean(false),
        _ => Value::Null,
    }
}
