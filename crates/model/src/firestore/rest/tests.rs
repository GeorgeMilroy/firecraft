//! Each member of a value's REST JSON read in every form the API writes, refused in every way
//! it can be wrong, and written in the one form FireCraft sends.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the lengths and counts here are small and fixed by the test"
)]

use firecraft_testkit::covers;

use super::{
    PlaceStep, WireRule, read_document, read_fields, read_value, write_double, write_value,
};
use crate::firestore::{
    DatabaseName, DocumentPath, GeoPoint, MAX_VALUE_DEPTH, Map, Reference, Timestamp, Value,
};
use crate::json::{self, Limits, Style};

fn parse(text: &str) -> json::Value {
    json::read(
        text.as_bytes(),
        Limits {
            max_bytes: 1 << 24,
            max_depth: 1024,
        },
    )
    .unwrap()
}

fn read(text: &str) -> Result<Value, super::WireError> {
    read_value(&parse(text))
}

fn written(value: &Value) -> String {
    json::write(&write_value(value), Style::Compact)
}

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

#[test]
fn every_member_is_read_in_each_form_the_api_writes() {
    covers!("FS-025", "QA-062");
    let cases: Vec<(&str, Value)> = vec![
        (r#"{"nullValue":null}"#, Value::Null),
        (r#"{"nullValue":"NULL_VALUE"}"#, Value::Null),
        (r#"{"booleanValue":true}"#, Value::Boolean(true)),
        (
            r#"{"integerValue":"-9223372036854775808"}"#,
            Value::Integer(i64::MIN),
        ),
        (
            r#"{"integerValue":"9007199254740993"}"#,
            Value::Integer(9_007_199_254_740_993),
        ),
        (
            r#"{"integerValue":9007199254740993}"#,
            Value::Integer(9_007_199_254_740_993),
        ),
        (r#"{"doubleValue":1.5}"#, Value::Double(1.5)),
        (r#"{"doubleValue":0.0}"#, Value::Double(0.0)),
        (r#"{"doubleValue":-0.0}"#, Value::Double(-0.0)),
        (r#"{"doubleValue":-0}"#, Value::Double(-0.0)),
        (
            r#"{"doubleValue":9.007199254740992E15}"#,
            Value::Double(9_007_199_254_740_992.0),
        ),
        (r#"{"doubleValue":"NaN"}"#, Value::Double(f64::NAN)),
        (
            r#"{"doubleValue":"Infinity"}"#,
            Value::Double(f64::INFINITY),
        ),
        (
            r#"{"doubleValue":"-Infinity"}"#,
            Value::Double(f64::NEG_INFINITY),
        ),
        (
            r#"{"timestampValue":"2026-12-19T10:15:30Z"}"#,
            Value::Timestamp(Timestamp::new(1_797_675_330, 0).unwrap()),
        ),
        (
            r#"{"timestampValue":"2026-12-19T10:15:30.123456789Z"}"#,
            Value::Timestamp(Timestamp::new(1_797_675_330, 123_456_000).unwrap()),
        ),
        (
            r#"{"timestampValue":"2026-12-19T10:15:30.1Z"}"#,
            Value::Timestamp(Timestamp::new(1_797_675_330, 100_000_000).unwrap()),
        ),
        (
            r#"{"stringValue":"caf\u00e9"}"#,
            Value::String("café".to_owned()),
        ),
        (r#"{"bytesValue":"+/8="}"#, Value::Bytes(vec![0xfb, 0xff])),
        (r#"{"bytesValue":"-_8="}"#, Value::Bytes(vec![0xfb, 0xff])),
        (
            r#"{"referenceValue":"projects/demo-project/databases/other-db/documents/a/b%2B"}"#,
            Value::Reference(Reference {
                database: DatabaseName::new("demo-project", "other-db").unwrap(),
                path: DocumentPath::from_text("a/b%2B").unwrap(),
            }),
        ),
        (
            r#"{"geoPointValue":{"latitude":1.5}}"#,
            Value::GeoPoint(GeoPoint {
                latitude: 1.5,
                longitude: 0.0,
            }),
        ),
        (r#"{"arrayValue":{}}"#, Value::Array(Vec::new())),
        (r#"{"arrayValue":{"values":[]}}"#, Value::Array(Vec::new())),
        (r#"{"mapValue":{}}"#, Value::Map(Map::new())),
        (
            r#"{"mapValue":{"fields":{"__type__":{"stringValue":"__vector__"},"value":{"arrayValue":{"values":[{"doubleValue":1.0},{"doubleValue":2.5}]}}}}}"#,
            Value::Vector(vec![1.0, 2.5]),
        ),
    ];
    for (text, expected) in cases {
        assert_eq!(read(text), Ok(expected), "{text}");
    }
    // A map with a reserved name that is not a vector's shape stays a map (FS-094).
    let not_vector = read(
        r#"{"mapValue":{"fields":{"__type__":{"stringValue":"__vector__"},"value":{"arrayValue":{"values":[{"integerValue":"1"}]}}}}}"#,
    )
    .unwrap();
    assert!(matches!(&not_vector, Value::Map(map) if map.has_reserved_name()));
}

#[test]
fn a_value_that_is_not_one_known_member_is_refused_with_its_place_and_never_its_text() {
    covers!("SEC-061", "SEC-091");
    for (text, rule) in [
        (r#"{}"#, WireRule::NoMember),
        (
            r#"{"stringValue":"secret-a","integerValue":"1"}"#,
            WireRule::TwoMembers,
        ),
        (r#"{"vectorValue":"secret-b"}"#, WireRule::UnknownMember),
        (r#""secret-c""#, WireRule::NotAnObject),
        (r#"{"nullValue":"secret-d"}"#, WireRule::Null),
        (r#"{"integerValue":"+1"}"#, WireRule::Integer),
        (
            r#"{"integerValue":"9223372036854775808"}"#,
            WireRule::Integer,
        ),
        (r#"{"integerValue":1.0}"#, WireRule::Integer),
        (r#"{"integerValue":"secret-e"}"#, WireRule::Integer),
        (r#"{"doubleValue":"1.5"}"#, WireRule::Double),
        (r#"{"doubleValue":1e400}"#, WireRule::Double),
        (r#"{"timestampValue":"secret-f"}"#, WireRule::Timestamp),
        (
            r#"{"timestampValue":"10000-01-01T00:00:00Z"}"#,
            WireRule::Timestamp,
        ),
        (r#"{"bytesValue":"secret?g"}"#, WireRule::Bytes),
        (r#"{"referenceValue":"secret/h"}"#, WireRule::Reference),
        (
            r#"{"geoPointValue":{"latitude":"secret-i"}}"#,
            WireRule::GeoPoint,
        ),
        (r#"{"geoPointValue":{"altitude":1}}"#, WireRule::GeoPoint),
        (r#"{"arrayValue":{"values":{}}}"#, WireRule::Array),
        (r#"{"arrayValue":{"items":[]}}"#, WireRule::Array),
        (r#"{"mapValue":{"fields":[]}}"#, WireRule::Map),
    ] {
        let error = read(text).unwrap_err();
        assert_eq!(error.rule, rule, "{text}");
        assert!(error.place.is_empty());
        assert!(!format!("{error:?}").contains("secret"), "{error:?}");
    }
    // The place leads to the value through the fields and elements, and shows no name.
    let fields = parse(
        r#"{"top":{"mapValue":{"fields":{"secret-name":{"arrayValue":{"values":[{"nullValue":null},{"oops":1}]}}}}}}"#,
    );
    let error = read_fields(&fields).unwrap_err();
    assert_eq!(error.rule, WireRule::UnknownMember);
    assert_eq!(
        error.place,
        vec![
            PlaceStep::Field("top".to_owned()),
            PlaceStep::Field("secret-name".to_owned()),
            PlaceStep::Element(1),
        ]
    );
    assert!(!format!("{error:?}").contains("secret"), "{error:?}");
}

/// A value of `levels` nested arrays around a null: `levels` levels as the model counts them.
fn nested(levels: usize) -> String {
    let mut text = String::from(r#"{"nullValue":null}"#);
    for _ in 0..levels {
        text = format!(r#"{{"arrayValue":{{"values":[{text}]}}}}"#);
    }
    text
}

/// A map of fields whose one field holds `levels` nested maps around a null: with the fields,
/// `levels + 1` levels.
fn nested_fields(levels: usize) -> String {
    let mut text = String::from(r#"{"nullValue":null}"#);
    for _ in 0..levels {
        text = format!(r#"{{"mapValue":{{"fields":{{"m":{text}}}}}}}"#);
    }
    format!(r#"{{"f":{text}}}"#)
}

#[test]
fn nesting_is_bounded_at_sixty_four_levels_as_the_model_counts_them() {
    covers!("SEC-061", "JOB-041");
    // A value of 64 levels is read, as Typed JSON reads one (JOB-041); the 65th is refused at
    // the container that opens it, before it is built.
    assert_eq!(MAX_VALUE_DEPTH, 64);
    let mut deepest = read(&nested(MAX_VALUE_DEPTH)).unwrap();
    let mut levels = 0;
    while let Value::Array(mut items) = deepest {
        levels += 1;
        deepest = items.pop().unwrap();
    }
    assert_eq!((levels, deepest), (MAX_VALUE_DEPTH, Value::Null));
    let error = read(&nested(MAX_VALUE_DEPTH + 1)).unwrap_err();
    assert_eq!(error.rule, WireRule::TooDeep);
    assert_eq!(error.place.len(), MAX_VALUE_DEPTH);
    // A document's fields are the first level, so a field holds 63 more.
    assert!(read_fields(&parse(&nested_fields(MAX_VALUE_DEPTH - 1))).is_ok());
    let error = read_fields(&parse(&nested_fields(MAX_VALUE_DEPTH))).unwrap_err();
    assert_eq!(error.rule, WireRule::TooDeep);
    assert_eq!(error.place.len(), MAX_VALUE_DEPTH);
}

#[test]
fn each_type_is_written_in_the_one_form_firecraft_sends() {
    covers!("QA-062", "FS-025");
    let cases: Vec<(Value, &str)> = vec![
        (Value::Null, r#"{"nullValue":"NULL_VALUE"}"#),
        (
            Value::Integer(-9_007_199_254_740_993),
            r#"{"integerValue":"-9007199254740993"}"#,
        ),
        (Value::Double(1.0), r#"{"doubleValue":1}"#),
        (Value::Double(1e21), r#"{"doubleValue":1e+21}"#),
        (Value::Double(0.1), r#"{"doubleValue":0.1}"#),
        (Value::Double(-0.0), r#"{"doubleValue":-0}"#),
        (Value::Double(f64::NAN), r#"{"doubleValue":"NaN"}"#),
        (
            Value::Double(f64::NEG_INFINITY),
            r#"{"doubleValue":"-Infinity"}"#,
        ),
        (
            Value::Timestamp(Timestamp::new(1_797_675_330, 123_456_789).unwrap()),
            r#"{"timestampValue":"2026-12-19T10:15:30.123456Z"}"#,
        ),
        (Value::Bytes(vec![0xfb, 0xff]), r#"{"bytesValue":"+/8="}"#),
        (Value::Array(Vec::new()), r#"{"arrayValue":{"values":[]}}"#),
        (Value::Map(Map::new()), r#"{"mapValue":{"fields":{}}}"#),
        (
            Value::Vector(vec![1.0, -0.0]),
            r#"{"mapValue":{"fields":{"__type__":{"stringValue":"__vector__"},"value":{"arrayValue":{"values":[{"doubleValue":1},{"doubleValue":-0}]}}}}}"#,
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(written(&value), expected, "{value:?}");
        assert_eq!(read(expected), Ok(value));
    }
    // −0.0 keeps its sign on the way out.
    assert!(matches!(write_double(-0.0), json::Value::Number(n) if n.as_text() == "-0"));
}

#[test]
fn a_document_is_read_with_its_path_and_times_and_only_in_its_own_database() {
    covers!("FS-306", "SEC-061");
    let text = r#"{"name":"projects/demo-project/databases/(default)/documents/c/per%cent","fields":{"a":{"integerValue":"1"}},"createTime":"2026-12-19T10:15:30.5Z","updateTime":"2026-12-19T10:15:31Z"}"#;
    let document = read_document(&parse(text), &this()).unwrap();
    // A name in an answer is read as unencoded (KC-547).
    assert_eq!(document.path.segments(), ["c", "per%cent"]);
    assert_eq!(document.fields.get("a"), Some(&Value::Integer(1)));
    assert_eq!(document.create_time.unwrap().nanos(), 500_000_000);
    assert!(document.update_time.is_some());
    let other = DatabaseName::new("demo-project", "other-db").unwrap();
    let error = read_document(&parse(text), &other).unwrap_err();
    assert_eq!(error.rule, WireRule::Name);
    let no_fields = r#"{"name":"projects/demo-project/databases/(default)/documents/c/d"}"#;
    assert!(
        read_document(&parse(no_fields), &this())
            .unwrap()
            .fields
            .is_empty()
    );
    // A member of a document FireCraft does not know is passed over; a value stays strict
    // (SEC-061).
    let unknown = r#"{"name":"projects/demo-project/databases/(default)/documents/c/d","etag":"x","fields":{"a":{"integerValue":"1"}},"later":{"deep":[1,2]}}"#;
    let document = read_document(&parse(unknown), &this()).unwrap();
    assert_eq!(document.fields.get("a"), Some(&Value::Integer(1)));
    let unknown_in_a_value = r#"{"name":"projects/demo-project/databases/(default)/documents/c/d","fields":{"a":{"integerValue":"1","later":1}}}"#;
    assert_eq!(
        read_document(&parse(unknown_in_a_value), &this())
            .unwrap_err()
            .rule,
        WireRule::TwoMembers
    );
    let unknown_in_a_point = r#"{"name":"projects/demo-project/databases/(default)/documents/c/d","fields":{"p":{"geoPointValue":{"latitude":1,"altitude":2}}}}"#;
    let error = read_document(&parse(unknown_in_a_point), &this()).unwrap_err();
    assert_eq!(error.rule, WireRule::GeoPoint);
    assert_eq!(error.place, vec![PlaceStep::Field("p".to_owned())]);
}

/// The name of a rule is what an error's facts carry, so it says which type was damaged.
#[test]
fn each_damaged_type_is_refused_under_the_name_of_its_own_rule() {
    covers!("SEC-061", "ARC-050");
    for (text, name) in [
        ("[]", "value_not_an_object"),
        ("{}", "value_no_member"),
        (
            r#"{"nullValue":null,"booleanValue":true}"#,
            "value_two_members",
        ),
        (r#"{"vectorValue":[]}"#, "value_unknown_member"),
        (r#"{"nullValue":0}"#, "null_value_invalid"),
        (r#"{"booleanValue":"true"}"#, "boolean_value_invalid"),
        (r#"{"integerValue":true}"#, "integer_value_invalid"),
        (r#"{"doubleValue":null}"#, "double_value_invalid"),
        (r#"{"timestampValue":1}"#, "timestamp_value_invalid"),
        (r#"{"stringValue":1}"#, "string_value_invalid"),
        (r#"{"bytesValue":[]}"#, "bytes_value_invalid"),
        (r#"{"referenceValue":7}"#, "reference_value_invalid"),
        (r#"{"geoPointValue":"0,0"}"#, "geopoint_value_invalid"),
        (r#"{"arrayValue":[]}"#, "array_value_invalid"),
        (r#"{"mapValue":[]}"#, "map_value_invalid"),
        (r#"{"mapValue":{"field":{}}}"#, "map_value_invalid"),
        (&nested(MAX_VALUE_DEPTH + 1), "value_too_deep"),
    ] {
        assert_eq!(read(text).unwrap_err().rule.name().as_str(), name, "{text}");
    }
    let name = "projects/demo-project/databases/(default)/documents/c/d";
    for (text, rule) in [
        ("[]".to_owned(), "value_not_an_object"),
        ("{}".to_owned(), "document_name_invalid"),
        (r#"{"name":7}"#.to_owned(), "document_name_invalid"),
        (
            format!(r#"{{"name":"{name}","fields":[]}}"#),
            "fields_invalid",
        ),
        (
            format!(r#"{{"name":"{name}","createTime":"yesterday"}}"#),
            "document_time_invalid",
        ),
        (
            format!(r#"{{"name":"{name}","updateTime":7}}"#),
            "document_time_invalid",
        ),
    ] {
        let error = read_document(&parse(&text), &this()).unwrap_err();
        assert_eq!(error.rule.name().as_str(), rule, "{text}");
    }
}
