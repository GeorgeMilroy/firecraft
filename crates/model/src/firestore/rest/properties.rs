//! Every value round-trips through its REST JSON (JOB-040, FS-094), including after the text is
//! written and read again, so that a value FireCraft does not edit is sent back as it came. The
//! values are those of the model's own generators, which Typed JSON's properties use too.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the lengths and counts here are small and fixed by the test"
)]

use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{read_fields, read_value, write_fields, write_value};
use crate::firestore::Value;
use crate::firestore::properties::{fields, value};
use crate::json::{self, Limits, Style};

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
