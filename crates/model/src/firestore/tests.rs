//! Unit tests of the value model, names and paths, and limits by edition.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: sizes and boundaries are computed far from any overflow"
)]

use std::cmp::Ordering;

use firecraft_testkit::covers;

use super::*;
use crate::error::{Category, Error, FactValue};

fn database() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn path(text: &str) -> DocumentPath {
    DocumentPath::from_text(text).unwrap()
}

fn map(fields: Vec<(&str, Value)>) -> Map {
    fields
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

fn rules(violations: &[Violation]) -> Vec<WriteRule> {
    violations.iter().map(|violation| violation.rule).collect()
}

fn validate(edition: Edition, fields: &Map) -> Vec<WriteRule> {
    rules(validate_write(edition, &database(), &path("c/d"), fields).listed())
}

// ---- the value model ----

/// JOB-040's equality: an integer never equals a double (FS-082), every NaN equals every NaN,
/// and −0.0 differs from +0.0.
#[test]
fn equality_is_that_of_job_040() {
    covers!("JOB-040", "FS-082");
    let payload_nan = f64::from_bits(0x7ff8_0000_0000_0001);
    assert_eq!(Value::Double(f64::NAN), Value::Double(payload_nan));
    assert_eq!(Value::Double(f64::NAN), Value::Double(-f64::NAN));
    assert_ne!(Value::Double(-0.0), Value::Double(0.0));
    assert_ne!(Value::Integer(1), Value::Double(1.0));
    assert_eq!(
        Value::Vector(vec![f64::NAN, -0.0]),
        Value::Vector(vec![payload_nan, -0.0])
    );
    assert_ne!(Value::Vector(vec![0.0]), Value::Vector(vec![-0.0]));
    let point = |latitude| {
        Value::GeoPoint(GeoPoint {
            latitude,
            longitude: 1.0,
        })
    };
    assert_ne!(point(0.0), point(-0.0));
    // A map's equality does not depend on the order its fields were given in.
    let one = map(vec![("b", Value::Null), ("a", Value::Boolean(true))]);
    let two = map(vec![("a", Value::Boolean(true)), ("b", Value::Null)]);
    assert_eq!(one, two);
    let names: Vec<&String> = one.names().collect();
    assert_eq!(names, ["a", "b"]);
}

/// An integer and a double compared by value, exactly, never by turning the integer into a
/// double: the comparison a value filter makes across the two types.
#[test]
fn an_integer_and_a_double_compare_exactly_by_value() {
    covers!("FS-082");
    const TWO_53: i64 = 9_007_199_254_740_992;
    let cases = [
        (1, 1.0, Some(Ordering::Equal)),
        (0, 0.0, Some(Ordering::Equal)),
        (0, -0.0, Some(Ordering::Equal)),
        (-1, -0.0, Some(Ordering::Less)),
        (1, 0.5, Some(Ordering::Greater)),
        (0, 0.5, Some(Ordering::Less)),
        (-1, -0.5, Some(Ordering::Less)),
        (0, -0.5, Some(Ordering::Greater)),
        (TWO_53, 9_007_199_254_740_992.0, Some(Ordering::Equal)),
        // 2⁵³ + 1 has no double; the nearest doubles are 2⁵³ and 2⁵³ + 2.
        (TWO_53 + 1, 9_007_199_254_740_992.0, Some(Ordering::Greater)),
        (TWO_53 + 1, 9_007_199_254_740_994.0, Some(Ordering::Less)),
        (TWO_53 - 1, 9_007_199_254_740_992.0, Some(Ordering::Less)),
        // i64::MAX is 2⁶³ − 1; the nearest doubles are 2⁶³ and 2⁶³ − 1024.
        (i64::MAX, 9_223_372_036_854_775_808.0, Some(Ordering::Less)),
        (
            i64::MAX,
            9_223_372_036_854_774_784.0,
            Some(Ordering::Greater),
        ),
        // i64::MIN is −2⁶³, a double exactly.
        (
            i64::MIN,
            -9_223_372_036_854_775_808.0,
            Some(Ordering::Equal),
        ),
        (
            i64::MIN,
            -9_223_372_036_854_777_856.0,
            Some(Ordering::Greater),
        ),
        (
            i64::MIN + 1,
            -9_223_372_036_854_775_808.0,
            Some(Ordering::Greater),
        ),
        (i64::MAX, f64::INFINITY, Some(Ordering::Less)),
        (i64::MIN, f64::NEG_INFINITY, Some(Ordering::Greater)),
        (i64::MAX, f64::MAX, Some(Ordering::Less)),
        (i64::MIN, f64::MIN, Some(Ordering::Greater)),
        (0, f64::MIN_POSITIVE, Some(Ordering::Less)),
        (0, -5e-324, Some(Ordering::Greater)),
        (0, f64::NAN, None),
        (i64::MAX, f64::NAN, None),
    ];
    for (integer, double, expected) in cases {
        assert_eq!(
            compare_integer_double(integer, double),
            expected,
            "{integer} against {double:e}"
        );
    }
    // Turning the integer into a double would call these two equal.
    assert_eq!(TWO_53 as f64, (TWO_53 + 1) as f64);
}

/// The values FireCraft does not edit (FS-094), which validation counts and does not otherwise
/// judge (FS-093).
#[test]
fn a_value_carried_unchanged_is_marked_as_not_editable() {
    covers!("FS-094", "FS-093");
    assert!(Value::Vector(vec![1.0]).is_read_only());
    assert!(Value::Map(map(vec![("__type__", Value::Null)])).is_read_only());
    assert!(Value::Map(map(vec![("____", Value::Null)])).is_read_only());
    assert!(!Value::Map(map(vec![("___", Value::Null)])).is_read_only());
    assert!(!Value::Map(map(vec![("__a", Value::Null)])).is_read_only());
    assert!(!Value::Map(map(vec![("a", Value::Vector(vec![]))])).is_read_only());
    assert!(!Value::Integer(1).is_read_only());
    // What holds one at any depth says so; what holds none does not.
    let vector = Value::Map(map(vec![("a", Value::Vector(vec![]))]));
    assert!(vector.holds_read_only());
    assert!(Value::Array(vec![Value::Null, vector]).holds_read_only());
    assert!(Value::Vector(vec![]).holds_read_only());
    assert!(!Value::Array(vec![Value::Map(map(vec![("a", Value::Null)]))]).holds_read_only());
}

/// No form of a value, a name, a path or a violation shows the data it holds (SEC-091).
#[test]
fn debug_forms_show_kinds_and_sizes_never_data() {
    covers!("SEC-091");
    let secret = "held-secret-value";
    let reference = Reference {
        database: DatabaseName::new("demo-hidden", "hidden-db").unwrap(),
        path: path("held/secret"),
    };
    let value = Value::Map(map(vec![
        (secret, Value::String(secret.to_owned())),
        ("n", Value::Integer(7_001)),
        ("d", Value::Double(7_002.5)),
        ("r", Value::Reference(reference.clone())),
        (
            "t",
            Value::Timestamp(Timestamp::new(1_700_000_000, 0).unwrap()),
        ),
        (
            "g",
            Value::GeoPoint(GeoPoint {
                latitude: 7.003,
                longitude: 7.004,
            }),
        ),
        ("b", Value::Bytes(secret.as_bytes().to_vec())),
        ("v", Value::Vector(vec![7.005])),
        ("a", Value::Array(vec![Value::Boolean(true)])),
    ]));
    let Value::Map(fields) = &value else {
        panic!("a map")
    };
    let violation = Violation {
        place: Place::Field(FieldPath::of(secret).unwrap()),
        rule: WriteRule::ArrayInArray,
    };
    let shown = format!(
        "{value:?} {value:#?} {fields:?} {:?} {:?} {:?} {:?} {violation:?} {} {:?}",
        fields.iter().map(|(_, value)| value).collect::<Vec<_>>(),
        reference,
        FieldPath::parse("held.secret").unwrap(),
        AnyPath::parse("held/secret").unwrap(),
        violation.to_error(),
        Document {
            path: path("held/secret"),
            fields: fields.clone(),
            create_time: Timestamp::new(1_700_000_000, 0),
            update_time: None,
        },
    );
    let shown = format!(
        "{shown} {:?} {:?} {:?}",
        reference.database,
        path("held/secret").parent(),
        GeoPoint {
            latitude: 7.003,
            longitude: 7.004,
        },
    );
    for hidden in [
        "held",
        "secret",
        "7001",
        "7002",
        "7.00",
        "demo-hidden",
        "hidden-db",
        "2023",
        "1700",
    ] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
    assert!(shown.contains("Map(<9 fields>)"));
    assert!(shown.contains("String(<17 bytes>)"));
}

// ---- timestamps ----

#[test]
fn a_timestamp_is_kept_to_the_microsecond_within_its_range() {
    covers!("FS-081");
    let time = Timestamp::new(1_766_139_330, 123_456_789).unwrap();
    assert_eq!(time.nanos(), 123_456_000);
    assert_eq!(time.format_rfc3339(), "2025-12-19T10:15:30.123456Z");
    assert_eq!(
        Timestamp::MIN.format_rfc3339(),
        "0001-01-01T00:00:00.000000Z"
    );
    assert_eq!(
        Timestamp::MAX.format_rfc3339(),
        "9999-12-31T23:59:59.999999Z"
    );
    assert_eq!(
        Timestamp::EPOCH.format_rfc3339(),
        "1970-01-01T00:00:00.000000Z"
    );
    // One under, at and one over each end.
    assert!(Timestamp::new(Timestamp::MIN.seconds() - 1, 999_999_999).is_none());
    assert!(Timestamp::new(Timestamp::MIN.seconds(), 0).is_some());
    assert!(Timestamp::new(Timestamp::MAX.seconds(), 999_999_999).is_some());
    assert!(Timestamp::new(Timestamp::MAX.seconds() + 1, 0).is_none());
    assert!(Timestamp::new(0, 1_000_000_000).is_none());
    assert_eq!(
        Timestamp::from_micros(-1).unwrap().format_rfc3339(),
        "1969-12-31T23:59:59.999999Z"
    );
    assert_eq!(
        Timestamp::from_micros(Timestamp::MAX.micros()),
        Some(Timestamp::MAX)
    );
    assert_eq!(Timestamp::from_micros(Timestamp::MAX.micros() + 1), None);
    assert_eq!(Timestamp::from_micros(Timestamp::MIN.micros() - 1), None);
}

#[test]
fn rfc_3339_is_read_in_any_zone_and_refused_outside_the_range() {
    covers!("FS-081");
    let read = |text: &str| Timestamp::parse_rfc3339(text).map(Timestamp::format_rfc3339);
    assert_eq!(
        read("2026-12-19T10:15:30Z").unwrap(),
        "2026-12-19T10:15:30.000000Z"
    );
    assert_eq!(
        read("2026-12-19t10:15:30.5z").unwrap(),
        "2026-12-19T10:15:30.500000Z"
    );
    assert_eq!(
        read("2026-12-19T10:15:30.123456789Z").unwrap(),
        "2026-12-19T10:15:30.123456Z"
    );
    assert_eq!(
        read("2026-12-19T12:15:30+02:00").unwrap(),
        "2026-12-19T10:15:30.000000Z"
    );
    assert_eq!(
        read("2026-12-19T00:15:30-10:30").unwrap(),
        "2026-12-19T10:45:30.000000Z"
    );
    assert_eq!(
        read("2024-02-29T00:00:00Z").unwrap(),
        "2024-02-29T00:00:00.000000Z"
    );
    assert_eq!(
        read("9999-12-31T23:59:59.999999999Z").unwrap(),
        "9999-12-31T23:59:59.999999Z"
    );
    assert_eq!(
        read("0001-01-01T00:00:00Z").unwrap(),
        "0001-01-01T00:00:00.000000Z"
    );
    assert_eq!(
        read("0001-01-01T00:00:00+00:01"),
        Err(TimestampError::OutOfRange)
    );
    assert_eq!(
        read("9999-12-31T23:59:59-00:01"),
        Err(TimestampError::OutOfRange)
    );
    assert_eq!(
        read("0000-12-31T23:59:59Z"),
        Err(TimestampError::OutOfRange)
    );
    for malformed in [
        "",
        "2026-12-19",
        "2026-12-19 10:15:30Z",
        "2026-12-19T10:15:30",
        "2026-12-19T10:15:30.Z",
        "2026-12-19T10:15:30.1234567890Z",
        "2026-13-19T10:15:30Z",
        "2023-02-29T10:15:30Z",
        "2026-12-19T24:00:00Z",
        "2026-12-19T23:60:00Z",
        "2026-12-19T23:59:60Z",
        "2026-12-19T10:15:30+0200",
        "2026-12-19T10:15:30+24:00",
        "+2026-12-19T10:15:30Z",
        "2026-12-19T10:15:30Zx",
    ] {
        assert_eq!(
            read(malformed),
            Err(TimestampError::Malformed),
            "{malformed}"
        );
    }
    assert!(Timestamp::is_exact_rfc3339(
        "2026-12-19T10:15:30.123456000Z"
    ));
    assert!(!Timestamp::is_exact_rfc3339("2026-12-19T10:15:30.1234561Z"));
}

// ---- names and paths ----

#[test]
fn ids_follow_kc_517_at_their_limits() {
    covers!("FS-080", "FS-093", "ARC-054");
    assert_eq!(check_id("a"), Ok(()));
    assert_eq!(check_id(&"é".repeat(750)), Ok(()));
    assert_eq!(check_id(&"a".repeat(1_499)), Ok(()));
    assert_eq!(check_id(&"a".repeat(1_500)), Ok(()));
    assert_eq!(check_id(&"a".repeat(1_501)), Err(IdRule::TooLong));
    assert_eq!(
        check_id(&format!("{}é", "a".repeat(1_499))),
        Err(IdRule::TooLong)
    );
    assert_eq!(check_id(""), Err(IdRule::Empty));
    assert_eq!(check_id("a/b"), Err(IdRule::Slash));
    assert_eq!(check_id("."), Err(IdRule::Dot));
    assert_eq!(check_id(".."), Err(IdRule::DotDot));
    assert_eq!(check_id("..."), Ok(()));
    assert_eq!(check_id("__x__"), Err(IdRule::Reserved));
    assert_eq!(check_id("__id7__"), Err(IdRule::Reserved));
    assert_eq!(check_id("____"), Err(IdRule::Reserved));
    assert_eq!(check_id("___"), Ok(()));
    assert_eq!(check_id("__x_"), Ok(()));
    assert_eq!(IdRule::Reserved.name(), "id_reserved");
}

#[test]
fn database_ids_follow_kc_522() {
    covers!("ARC-054");
    for valid in ["(default)", "default", "abcd", "a-1-b", &"a".repeat(63)] {
        assert_eq!(check_database_id(valid), Ok(()), "{valid}");
    }
    for (invalid, rule) in [
        ("abc", DatabaseIdRule::Length),
        (&"a".repeat(64) as &str, DatabaseIdRule::Length),
        ("Abcd", DatabaseIdRule::Character),
        ("ab_d", DatabaseIdRule::Character),
        ("1abc", DatabaseIdRule::Start),
        ("abc-", DatabaseIdRule::End),
        ("abcdef01-2345-6789-abcd-ef0123456789", DatabaseIdRule::Uuid),
    ] {
        assert_eq!(check_database_id(invalid), Err(rule), "{invalid}");
    }
}

#[test]
fn field_names_follow_kc_482_at_their_limits() {
    covers!("FS-093", "ARC-054");
    assert_eq!(check_field_name("a"), Ok(()));
    assert_eq!(check_field_name(&"a".repeat(1_500)), Ok(()));
    assert_eq!(
        check_field_name(&"a".repeat(1_501)),
        Err(FieldNameRule::TooLong)
    );
    assert_eq!(check_field_name(""), Err(FieldNameRule::Empty));
    assert_eq!(check_field_name("__name__"), Err(FieldNameRule::Reserved));
    assert_eq!(check_field_name("$a.b `c`"), Ok(()));
}

/// KC-480's quoting and FS-084's escapes: backslash as two backslashes, backtick as a backslash
/// and a backtick, nothing else escaped, and a backslash before any other character refused.
#[test]
fn field_paths_are_quoted_as_kc_480_and_fs_084_say() {
    covers!("FS-093", "ARC-054");
    let path = |names: &[&str]| FieldPath::new(names.iter().map(|n| (*n).to_owned()).collect());
    for (names, text) in [
        (&["a"][..], "a"),
        (&["_a1", "B_2"], "_a1.B_2"),
        (&["a.b"], "`a.b`"),
        (&["1a"], "`1a`"),
        (&["a b", "é"], "`a b`.`é`"),
        (&["a\\b"], "`a\\\\b`"),
        (&["a`b"], "`a\\`b`"),
        (&["$x", "__k__"], "`$x`.__k__"),
        (&["\u{0}\n\""], "`\u{0}\n\"`"),
    ] {
        let path = path(names).unwrap();
        assert_eq!(path.format(), text);
        assert_eq!(FieldPath::parse(text), Ok(path), "{text}");
    }
    assert_eq!(path(&[]), None);
    assert_eq!(path(&["a", ""]), None);
    for (text, rule, at) in [
        ("", FieldPathRule::EmptySegment, 0),
        ("a.", FieldPathRule::EmptySegment, 3),
        (".a", FieldPathRule::EmptySegment, 1),
        ("a..b", FieldPathRule::EmptySegment, 3),
        ("a-b", FieldPathRule::UnquotedCharacter, 2),
        ("1a", FieldPathRule::UnquotedCharacter, 1),
        ("a\\b", FieldPathRule::UnquotedCharacter, 2),
        ("`a", FieldPathRule::Unclosed, 1),
        ("``", FieldPathRule::EmptySegment, 1),
        ("`a\\b`", FieldPathRule::Escape, 3),
        ("`a\\.`", FieldPathRule::Escape, 3),
        ("`a\\", FieldPathRule::Escape, 3),
        ("`a`b", FieldPathRule::AfterQuote, 4),
    ] {
        assert_eq!(
            FieldPath::parse(text),
            Err(FieldPathError {
                rule,
                at: at.max(1)
            }),
            "{text:?}"
        );
    }
    let at_limit = "a".repeat(1_500);
    assert!(FieldPath::parse(&at_limit).is_ok());
    assert_eq!(
        FieldPath::parse(&"a".repeat(1_501)).map(|_| ()),
        Err(FieldPathError {
            rule: FieldPathRule::TooLong,
            at: 1
        })
    );
}

#[test]
fn paths_parse_format_and_measure_their_names() {
    covers!("FS-093", "ARC-054");
    let document = DocumentPath::parse("users/abc/orders/8HqT").unwrap();
    assert_eq!(document.format(), "users/abc/orders/8HqT");
    assert_eq!(document.id(), "8HqT");
    assert_eq!(document.collection_depth(), 2);
    assert_eq!(document.parent().format(), "users/abc/orders");
    assert_eq!(document.parent().parent(), Some(path("users/abc")));
    assert_eq!(CollectionPath::root("users").unwrap().parent(), None);
    assert_eq!(
        document.collection("x").unwrap().format(),
        "users/abc/orders/8HqT/x"
    );
    assert_eq!(
        AnyPath::parse("users"),
        Ok(AnyPath::Collection(CollectionPath::root("users").unwrap()))
    );
    assert_eq!(
        DocumentPath::parse("users"),
        Err(PathError {
            rule: PathRule::NotDocument,
            segment: 1
        })
    );
    assert_eq!(
        CollectionPath::parse("users/a"),
        Err(PathError {
            rule: PathRule::NotCollection,
            segment: 2
        })
    );
    for (text, rule, segment) in [
        ("", IdRule::Empty, 1),
        ("/users", IdRule::Empty, 1),
        ("users/", IdRule::Empty, 2),
        ("users//a", IdRule::Empty, 2),
        ("users/./a", IdRule::Dot, 2),
        ("users/__x__", IdRule::Reserved, 2),
    ] {
        assert_eq!(
            AnyPath::parse(text),
            Err(PathError {
                rule: PathRule::Id(rule),
                segment
            }),
            "{text}"
        );
    }
    // A path the server named is taken whatever its IDs.
    assert!(DocumentPath::from_text("c/__id7__").is_some());
    assert!(DocumentPath::from_text("c").is_none());
    assert!(DocumentPath::from_text("c//d").is_none());
    let database = database();
    assert_eq!(
        database.format(),
        "projects/demo-project/databases/(default)"
    );
    assert_eq!(
        DatabaseName::parse(&database.format()),
        Some(database.clone())
    );
    assert_eq!(
        DatabaseName::split_document_name(
            "projects/demo-project/databases/(default)/documents/users/abc"
        ),
        Some((database.clone(), path("users/abc")))
    );
    assert_eq!(
        database.resource_name(&document.to_any()),
        "projects/demo-project/databases/(default)/documents/users/abc/orders/8HqT"
    );
}

/// A refusal names the rule broken by a name of its own, never by the text refused.
#[test]
fn every_rule_of_ids_and_field_paths_is_named_in_its_refusal() {
    covers!("FS-093", "ARC-054");
    let long = "a".repeat(1_501);
    for (id, name) in [
        ("", "id_empty"),
        (long.as_str(), "id_too_long"),
        ("a/b", "id_slash"),
        (".", "id_dot"),
        ("..", "id_dot_dot"),
        ("__a__", "id_reserved"),
    ] {
        assert_eq!(check_id(id).unwrap_err().name().as_str(), name);
    }
    for (id, name) in [
        ("abc", "database_id_length"),
        ("orders_1", "database_id_character"),
        ("1orders", "database_id_start"),
        ("orders-", "database_id_end"),
        ("a0000000-0000-4000-8000-000000000000", "database_id_uuid"),
    ] {
        assert_eq!(check_database_id(id).unwrap_err().name().as_str(), name);
    }
    for (name, rule) in [
        ("", "field_name_empty"),
        (long.as_str(), "field_name_too_long"),
        ("__a__", "field_name_reserved"),
    ] {
        assert_eq!(check_field_name(name).unwrap_err().name().as_str(), rule);
    }
    for (text, name) in [
        ("a..b", "field_path_empty_segment"),
        ("a-b", "field_path_unquoted_character"),
        ("`a", "field_path_unclosed"),
        ("`a\\b`", "field_path_escape"),
        ("`a`b", "field_path_after_quote"),
        ("a.b`c`", "field_path_unquoted_character"),
        (long.as_str(), "field_path_too_long"),
    ] {
        let refused = FieldPath::parse(text).unwrap_err();
        assert_eq!(refused.rule.name().as_str(), name, "{text}");
    }
    for (path, name) in [("users", "path_not_document"), ("users/..", "id_dot_dot")] {
        let refused = DocumentPath::parse(path).unwrap_err();
        assert_eq!(refused.rule.name().as_str(), name, "{path}");
    }
    let refused = CollectionPath::parse("users/a").unwrap_err();
    assert_eq!(refused.rule.name().as_str(), "path_not_collection");
}

#[test]
fn a_child_of_a_field_path_is_one_name_deeper_and_never_empty() {
    covers!("FS-084");
    let parent = FieldPath::parse("a.b").unwrap();
    let child = parent.child("c.d").unwrap();
    assert_eq!(child.segments(), ["a", "b", "c.d"]);
    assert_eq!(child.format(), "a.b.`c.d`");
    assert_eq!(parent.child(""), None);
}

/// The 6 KiB of a resource name (FS-093, the largest reading until KC-615) and the 100 nested
/// collections (KC-517), one under, at and one over.
#[test]
fn a_path_is_held_to_six_kib_and_a_hundred_collections() {
    covers!("FS-093", "ARC-054");
    let database = database();
    let prefix = "projects/demo-project/databases/(default)/documents/".len();
    let of_length = |bytes: usize| {
        let id_bytes = bytes - prefix - 2;
        // An ID longer than KC-517 allows, which a path the server named may hold.
        DocumentPath::from_text(&format!("c/{}", "a".repeat(id_bytes)))
            .unwrap()
            .to_any()
    };
    for (bytes, expected) in [
        (6_143, Ok(())),
        (6_144, Ok(())),
        (
            6_145,
            Err(PathError {
                rule: PathRule::NameTooLong,
                segment: 0,
            }),
        ),
    ] {
        let path = of_length(bytes);
        assert_eq!(database.resource_name_len(&path), bytes);
        assert_eq!(path.check_limits(&database), expected, "{bytes}");
    }
    let nested = |collections: usize| {
        let segments: Vec<&str> = std::iter::repeat_n(["c", "d"], collections)
            .flatten()
            .collect();
        AnyPath::parse(&segments.join("/")).unwrap()
    };
    assert_eq!(nested(99).check_limits(&database), Ok(()));
    assert_eq!(nested(100).check_limits(&database), Ok(()));
    assert_eq!(nested(100).collection_depth(), 100);
    assert_eq!(
        nested(101).check_limits(&database),
        Err(PathError {
            rule: PathRule::TooDeep,
            segment: 0
        })
    );
}

// ---- the generated ID ----

#[test]
fn a_generated_id_draws_twenty_characters_by_rejection() {
    covers!("FS-080");
    assert_eq!(GENERATED_ID_ALPHABET.len(), 62);
    assert!(
        GENERATED_ID_ALPHABET
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric())
    );
    let mut sorted = GENERATED_ID_ALPHABET.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 62);
    // The rule: 248 = 4 × 62 values are kept, each character from exactly four of them, so
    // every character is equally likely; 248 to 255 are dropped.
    let mut counts = [0_usize; 62];
    for byte in 0_u8..248 {
        counts[usize::from(byte % 62)] += 1;
    }
    assert!(counts.iter().all(|count| *count == 4));
    // Bytes 0..=255 in order: 248 kept, the first 20 give the first 20 characters.
    let mut next = 0_u8;
    let id = generate_document_id(|buffer| {
        for byte in buffer.iter_mut() {
            *byte = next;
            next = next.wrapping_add(1);
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(id, "ABCDEFGHIJKLMNOPQRST");
    assert_eq!(check_id(&id), Ok(()));
    // Rejected bytes are skipped: 248..=255 then 61 and 62 + 1.
    let mut fills = 0;
    let id = generate_document_id(|buffer| {
        fills += 1;
        for (index, byte) in buffer.iter_mut().enumerate() {
            *byte = if index < 30 {
                248 + (index % 8) as u8
            } else {
                61 + 2 * (index as u8 - 30)
            };
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(id.len(), 20);
    assert!(id.starts_with("9B9B"));
    assert_eq!(fills, 10);
    // A source that only gives rejected bytes ends with an error, not a hang.
    let error = generate_document_id(|buffer| {
        buffer.fill(255);
        Ok(())
    })
    .unwrap_err();
    assert_eq!(error.code().as_str(), "firestore.generated_id_failed");
    // The source's own error is passed on.
    let failure = Error::new(Category::Internal, crate::error_code!("random.unavailable"));
    assert_eq!(generate_document_id(|_| Err(failure.clone())), Err(failure));
}

// ---- limits ----

#[test]
fn editions_have_the_limits_of_the_register() {
    covers!("ARC-054", "FS-093");
    assert_eq!(Edition::default(), Edition::Standard);
    assert_eq!(Edition::Standard.max_document_bytes(), 1_048_576);
    assert_eq!(Edition::Enterprise.max_document_bytes(), 16_777_216);
    assert_eq!(Edition::Standard.max_value_bytes(), 1_048_487);
    assert_eq!(Edition::Enterprise.max_value_bytes(), 16_777_127);
    assert_eq!(Edition::Standard.max_commit_bytes(), 8_388_608);
    assert_eq!(Edition::Enterprise.max_commit_bytes(), 16_777_216);
    assert!(!Edition::Standard.allows_array_in_array());
    assert!(Edition::Enterprise.allows_array_in_array());
    assert_eq!(MAX_NESTING, 20);
    assert_eq!(MAX_COLLECTION_DEPTH, 100);
    assert_eq!(MAX_DOCUMENT_NAME_BYTES, 6_144);
    assert_eq!(MAX_NAME_BYTES, 1_500);
    assert_eq!(MAX_FIELD_PATH_BYTES, 1_500);
}

/// The worked example of Firebase's storage-size page that KC-511 records: the document
/// `users/jeff/tasks/my_task_id` with four fields is 147 bytes, its name 44.
#[test]
fn the_document_size_is_that_of_the_storage_size_page() {
    covers!("FS-028");
    let task = path("users/jeff/tasks/my_task_id");
    assert_eq!(document_name_size(&task), 6 + 5 + 6 + 11 + 16);
    let fields = map(vec![
        ("type", Value::String("Personal".to_owned())),
        ("done", Value::Boolean(false)),
        ("priority", Value::Integer(1)),
        (
            "description",
            Value::String("Learn Cloud Firestore".to_owned()),
        ),
    ]);
    assert_eq!(document_size(&task, &fields), 147);
    // Each type as KC-511 counts it.
    let reference = Reference {
        database: database(),
        path: task.clone(),
    };
    for (value, size) in [
        (Value::Null, 1),
        (Value::Boolean(true), 1),
        (Value::Integer(1), 8),
        (Value::Double(1.0), 8),
        (Value::Timestamp(Timestamp::EPOCH), 8),
        (
            Value::GeoPoint(GeoPoint {
                latitude: 0.0,
                longitude: 0.0,
            }),
            16,
        ),
        (Value::String("é".to_owned()), 3),
        (Value::Bytes(vec![0; 5]), 5),
        (Value::Reference(reference), 44),
        (Value::Array(vec![Value::Integer(1), Value::Null]), 9),
        (Value::Vector(vec![0.0; 3]), 24),
        // A nested map counts its names and values only, no 32 bytes of its own (FS-028).
        (Value::Map(map(vec![("ab", Value::Integer(1))])), 3 + 8),
        (Value::Map(Map::new()), 0),
    ] {
        assert_eq!(value_size(&value), size, "{value:?}");
    }
}

/// A document whose computed size is `size` bytes: `c/d` (name 20 bytes) and bytes fields of at
/// most 1,000,000 bytes, so no single value passes its own limit.
fn document_of_size(size: u64) -> Map {
    let mut rest = size - 20 - 32;
    let mut fields = Map::new();
    let mut index = 0;
    while rest > 0 {
        let name = format!("f{index:03}");
        let overhead = name.len() as u64 + 1;
        let length = (rest - overhead).min(1_000_000);
        fields.insert(name, Value::Bytes(vec![0; length as usize]));
        rest -= overhead + length;
        index += 1;
    }
    assert_eq!(document_size(&path("c/d"), &fields), size);
    fields
}

#[test]
fn a_document_is_held_to_its_editions_size() {
    covers!("FS-093", "FS-028", "ARC-054");
    for edition in [Edition::Standard, Edition::Enterprise] {
        let limit = edition.max_document_bytes();
        assert_eq!(validate(edition, &document_of_size(limit - 1)), []);
        assert_eq!(validate(edition, &document_of_size(limit)), []);
        assert_eq!(
            validate(edition, &document_of_size(limit + 1)),
            [WriteRule::DocumentTooLarge {
                size: limit + 1,
                limit
            }]
        );
    }
}

#[test]
fn strings_and_bytes_are_held_to_their_editions_value_size() {
    covers!("FS-093", "FS-081", "ARC-054");
    for edition in [Edition::Standard, Edition::Enterprise] {
        let limit = edition.max_value_bytes();
        for length in [limit - 1, limit, limit + 1] {
            let length = length as usize;
            for (value, rule) in [
                (
                    Value::String("a".repeat(length)),
                    RangeRule::StringSize { limit },
                ),
                (
                    Value::Bytes(vec![0; length]),
                    RangeRule::BytesSize { limit },
                ),
            ] {
                let found: Vec<WriteRule> = validate(edition, &map(vec![("v", value)]))
                    .into_iter()
                    .filter(|rule| !matches!(rule, WriteRule::DocumentTooLarge { .. }))
                    .collect();
                if length as u64 > limit {
                    assert_eq!(found, [WriteRule::OutOfRange(rule)]);
                } else {
                    assert_eq!(found, []);
                }
            }
        }
    }
    let error = Violation {
        place: Place::Field(FieldPath::of("v").unwrap()),
        rule: WriteRule::OutOfRange(RangeRule::StringSize { limit: 1_048_487 }),
    }
    .to_error();
    assert_eq!(error.category(), Category::InvalidInput);
    assert_eq!(error.code().as_str(), "firestore.value_out_of_range");
    assert_eq!(error.fact("limit"), Some(FactValue::Unsigned(1_048_487)));
}

/// Maps and arrays nested `levels` deep under the top-level field `v`, the innermost `inner`.
fn nested(levels: usize, array: bool, inner: Value) -> Map {
    let mut value = inner;
    for _ in 0..levels {
        value = if array {
            Value::Array(vec![value])
        } else {
            Value::Map(map(vec![("m", value)]))
        };
    }
    map(vec![("v", value)])
}

#[test]
fn nesting_is_held_to_twenty_levels_and_arrays_in_arrays_to_enterprise() {
    covers!("FS-083");
    for edition in [Edition::Standard, Edition::Enterprise] {
        assert_eq!(validate(edition, &nested(19, false, Value::Null)), []);
        assert_eq!(validate(edition, &nested(20, false, Value::Null)), []);
        assert_eq!(
            validate(edition, &nested(21, false, Value::Null)),
            [WriteRule::TooDeep { level: 21 }]
        );
        // A vector is a value FireCraft does not edit (FS-094): it adds no level, and one in
        // the twentieth map is no violation. So is a map holding a reserved name.
        assert_eq!(
            validate(edition, &nested(20, false, Value::Vector(vec![1.0]))),
            []
        );
        assert_eq!(
            validate(edition, &nested(20, true, Value::Vector(vec![1.0]))),
            if edition.allows_array_in_array() {
                vec![]
            } else {
                vec![WriteRule::ArrayInArray; 19]
            }
        );
        let carried = Value::Map(map(vec![
            ("__type__", Value::Null),
            ("deep", Value::Map(map(vec![("a", Value::Array(vec![]))]))),
        ]));
        assert_eq!(validate(edition, &nested(20, false, carried)), []);
    }
    assert_eq!(
        validate(Edition::Enterprise, &nested(20, true, Value::Null)),
        []
    );
    assert_eq!(
        validate(Edition::Enterprise, &nested(21, true, Value::Null)),
        [WriteRule::TooDeep { level: 21 }]
    );
    assert_eq!(
        validate(Edition::Standard, &nested(1, true, Value::Null)),
        []
    );
    assert_eq!(
        validate(Edition::Standard, &nested(2, true, Value::Null)),
        [WriteRule::ArrayInArray]
    );
    // An array inside a map inside an array is allowed on Standard.
    let through_map = map(vec![(
        "v",
        Value::Array(vec![Value::Map(map(vec![("m", Value::Array(vec![]))]))]),
    )]);
    assert_eq!(validate(Edition::Standard, &through_map), []);
}

#[test]
fn names_paths_ranges_and_references_are_checked_before_a_write() {
    covers!("FS-093", "FS-081", "ARC-054");
    let long = "a".repeat(1_501);
    let fields = map(vec![
        ("__x__", Value::Null),
        (&long, Value::Null),
        (
            "m",
            Value::Map(map(vec![
                ("", Value::Null),
                (&"b".repeat(1_500), Value::Null),
            ])),
        ),
        // A map with a reserved name is carried as read: its names are not checked.
        (
            "v",
            Value::Map(map(vec![
                ("__type__", Value::String("__vector__".to_owned())),
                ("__other__", Value::Null),
            ])),
        ),
        (
            "lat",
            Value::GeoPoint(GeoPoint {
                latitude: 90.5,
                longitude: 0.0,
            }),
        ),
        (
            "lon",
            Value::GeoPoint(GeoPoint {
                latitude: 90.0,
                longitude: -180.5,
            }),
        ),
        (
            "nan",
            Value::GeoPoint(GeoPoint {
                latitude: f64::NAN,
                longitude: 0.0,
            }),
        ),
        (
            "edge",
            Value::GeoPoint(GeoPoint {
                latitude: -90.0,
                longitude: 180.0,
            }),
        ),
        (
            "ref",
            Value::Reference(Reference {
                database: database(),
                path: path("c/__id1__"),
            }),
        ),
    ]);
    let found = validate_write(Edition::Standard, &database(), &path("c/.."), &fields);
    assert_eq!(found.unlisted(), 0);
    let found = found.listed();
    assert_eq!(
        rules(found),
        [
            WriteRule::Path {
                rule: PathRule::Id(IdRule::DotDot),
                segment: 2
            },
            WriteRule::FieldName(FieldNameRule::Reserved),
            // A name too long is named by its own rule, once, and not by the path's as well.
            WriteRule::FieldName(FieldNameRule::TooLong),
            WriteRule::OutOfRange(RangeRule::Latitude),
            WriteRule::OutOfRange(RangeRule::Longitude),
            WriteRule::FieldName(FieldNameRule::Empty),
            WriteRule::FieldPathTooLong { bytes: 1_502 },
            WriteRule::OutOfRange(RangeRule::Latitude),
            WriteRule::Reference {
                rule: IdRule::Reserved,
                segment: 2
            },
        ]
    );
    // The field path of each, for the screen; the error holds the rule and the depth only.
    assert_eq!(
        found[1].place,
        Place::Field(FieldPath::of("__x__").unwrap())
    );
    assert_eq!(found[5].place, Place::Field(FieldPath::of("m").unwrap()));
    let error = found[6].to_error();
    assert_eq!(error.code().as_str(), "firestore.write_invalid");
    assert_eq!(error.category(), Category::InvalidInput);
    assert_eq!(
        error.fact("rule").and_then(|fact| fact.as_text()),
        Some("field_path_too_long")
    );
    assert_eq!(error.fact("depth"), Some(FactValue::Unsigned(2)));
    assert_eq!(error.fact("size"), Some(FactValue::Unsigned(1_502)));
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("bbb"), "{shown}");
    let latitude = found[3].to_error();
    assert_eq!(latitude.code().as_str(), "firestore.value_out_of_range");
    assert_eq!(latitude.fact("minimum"), Some(FactValue::Signed(-90)));
    assert_eq!(latitude.fact("maximum"), Some(FactValue::Signed(90)));
    // A field path of exactly 1,500 bytes passes: `m` and a dot leave 1,498 for the name.
    let at_limit = map(vec![(
        "m",
        Value::Map(map(vec![(&"b".repeat(1_498), Value::Null)])),
    )]);
    assert_eq!(validate(Edition::Standard, &at_limit), []);
}

/// The violations of a document as a whole, each with the numbers a person needs to repair it.
#[test]
fn a_document_too_large_too_deep_or_too_long_a_name_says_by_how_much() {
    covers!("FS-093", "FS-083", "ARC-054");
    let numbers = |violation: &Violation, name: &str| match violation.to_error().fact(name) {
        Some(FactValue::Unsigned(number)) => number,
        other => panic!("{name}: {other:?}"),
    };
    let rule = |violation: &Violation| {
        let error = violation.to_error();
        assert_eq!(error.code().as_str(), "firestore.write_invalid");
        let text = |name| {
            error
                .fact(name)
                .and_then(|fact| fact.as_text().map(str::to_owned))
                .unwrap()
        };
        (text("rule"), text("place"))
    };
    let limit = Edition::Standard.max_document_bytes();
    let fields = document_of_size(limit + 1);
    let found = validate_write(Edition::Standard, &database(), &path("c/d"), &fields);
    let [large] = found.into_listed().try_into().unwrap();
    assert_eq!(large.place.to_string(), "document");
    assert_eq!(
        rule(&large),
        ("document_too_large".to_owned(), "document".to_owned())
    );
    assert_eq!(
        (numbers(&large, "size"), numbers(&large, "limit")),
        (limit + 1, limit)
    );

    let deep = nested(21, false, Value::Null);
    let found = validate_write(Edition::Standard, &database(), &path("c/d"), &deep);
    let [deep] = found.into_listed().try_into().unwrap();
    assert_eq!(deep.place.to_string(), "field");
    assert_eq!(
        rule(&deep),
        ("nesting_too_deep".to_owned(), "field".to_owned())
    );
    assert_eq!((numbers(&deep, "level"), numbers(&deep, "limit")), (21, 20));

    // Every ID within its limit, and the whole name beyond 6 KiB.
    let id = "a".repeat(1_500);
    let long = path(&[id.as_str(); 6].join("/"));
    let found = validate_write(Edition::Standard, &database(), &long, &Map::new());
    let [long] = found.into_listed().try_into().unwrap();
    assert_eq!(
        rule(&long),
        ("document_name_too_long".to_owned(), "document".to_owned())
    );
    assert_eq!(numbers(&long, "segment"), 0);
    let nested = path(&["c/d"; 101].join("/"));
    let found = validate_write(Edition::Standard, &database(), &nested, &Map::new());
    let [nested] = found.into_listed().try_into().unwrap();
    assert_eq!(rule(&nested).0, "collections_too_deep");
}

#[test]
fn a_commit_is_held_to_its_editions_sum() {
    covers!("FS-093", "ARC-054");
    for edition in [Edition::Standard, Edition::Enterprise] {
        let limit = edition.max_commit_bytes();
        assert_eq!(check_commit_size(edition, [limit - 1]), Ok(limit - 1));
        assert_eq!(check_commit_size(edition, [limit - 10, 10]), Ok(limit));
        let error = check_commit_size(edition, [limit, 1]).unwrap_err();
        assert_eq!(error.code().as_str(), "command.too_many_items");
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(error.fact("limit"), Some(FactValue::Unsigned(limit)));
        assert_eq!(error.fact("given"), Some(FactValue::Unsigned(limit + 1)));
    }
    assert_eq!(check_commit_size(Edition::Standard, []), Ok(0));
    assert!(check_commit_size(Edition::Standard, [u64::MAX, u64::MAX]).is_err());
}

#[test]
fn each_range_of_fs_081_is_named_in_its_error() {
    covers!("FS-081");
    let facts = |rule| {
        let error = out_of_range(rule);
        assert_eq!(error.code().as_str(), "firestore.value_out_of_range");
        assert_eq!(error.category(), Category::InvalidInput);
        (
            error.fact("minimum"),
            error.fact("maximum"),
            error.fact("limit"),
        )
    };
    assert_eq!(
        facts(RangeRule::Integer),
        (
            Some(FactValue::Signed(i64::MIN)),
            Some(FactValue::Signed(i64::MAX)),
            None
        )
    );
    assert_eq!(
        facts(RangeRule::Longitude),
        (
            Some(FactValue::Signed(-180)),
            Some(FactValue::Signed(180)),
            None
        )
    );
    let (minimum, maximum, _) = facts(RangeRule::Timestamp);
    assert_eq!(
        minimum.and_then(|fact| fact.as_text()),
        Some("0001-01-01T00:00:00Z")
    );
    assert_eq!(
        maximum.and_then(|fact| fact.as_text()),
        Some("9999-12-31T23:59:59.999999Z")
    );
    assert_eq!(
        facts(RangeRule::BytesSize { limit: 16_777_127 }).2,
        Some(FactValue::Unsigned(16_777_127))
    );
    // Each end of each coordinate: at the end passes, beyond it does not.
    for (latitude, longitude, expected) in [
        (-90.0, -180.0, Ok(())),
        (90.0, 180.0, Ok(())),
        (-90.000_000_1, 0.0, Err(RangeRule::Latitude)),
        (90.000_000_1, 0.0, Err(RangeRule::Latitude)),
        (0.0, -180.000_000_1, Err(RangeRule::Longitude)),
        (0.0, 180.000_000_1, Err(RangeRule::Longitude)),
        (f64::INFINITY, 0.0, Err(RangeRule::Latitude)),
        (0.0, f64::NAN, Err(RangeRule::Longitude)),
    ] {
        assert_eq!(
            check_geopoint(GeoPoint {
                latitude,
                longitude
            }),
            expected
        );
    }
}

// ---- validation's cost and the measure of a field path ----

/// The bytes of the field paths a validation returned.
fn path_bytes(violations: &Violations) -> usize {
    violations
        .listed()
        .iter()
        .map(|violation| match &violation.place {
            Place::Document => 0,
            Place::Field(path) => path.segments().iter().map(String::len).sum::<usize>(),
        })
        .sum()
}

/// A document within Standard's size whose 60,000 fields sit under 18 maps with names of about
/// 1,400 bytes: the path passes 1,500 bytes at the second of them, which is named once, and
/// nothing beneath it is judged. Formatting every field's path again, and keeping a copy of it
/// for each, cost seconds and gigabytes.
#[test]
fn a_path_too_long_is_named_once_and_not_walked_beneath() {
    covers!("FS-093", "ARC-054");
    let mut inner = Map::new();
    for index in 0..60_000 {
        inner.insert(format!("k{index:05}"), Value::Null);
    }
    let mut value = Value::Map(inner);
    for level in 0..18 {
        let mut outer = Map::new();
        outer.insert(format!("{level:02}{}", "a".repeat(1_400)), value);
        value = Value::Map(outer);
    }
    let fields = map(vec![("t", value)]);
    assert!(document_size(&path("c/d"), &fields) < Edition::Standard.max_document_bytes());
    let started = std::time::Instant::now();
    let found = validate_write(Edition::Standard, &database(), &path("c/d"), &fields);
    let elapsed = started.elapsed();
    assert_eq!(
        rules(found.listed()),
        [WriteRule::FieldPathTooLong { bytes: 2_807 }]
    );
    assert_eq!(found.unlisted(), 0);
    let Place::Field(place) = &found.listed()[0].place else {
        panic!("a field's violation is placed at the document");
    };
    assert_eq!(place.segments().len(), 3);
    assert!(path_bytes(&found) < 3_000);
    // Linear in the document's size: a few milliseconds, where it took seconds.
    assert!(elapsed.as_secs_f64() < 2.0, "{elapsed:?}");
}

/// FS-093: at most 100 violations are listed, and the rest are counted.
#[test]
fn a_refusal_lists_a_hundred_violations_and_counts_the_rest() {
    covers!("FS-093", "ARC-054");
    let arrays = vec![Value::Array(Vec::new()); 200_000];
    let fields = map(vec![("a", Value::Array(arrays))]);
    let found = validate_write(Edition::Standard, &database(), &path("c/d"), &fields);
    assert_eq!(found.listed().len(), MAX_VIOLATIONS);
    assert_eq!(MAX_VIOLATIONS, 100);
    assert_eq!(found.unlisted(), 199_900);
    assert_eq!(found.total(), 200_000);
    assert!(!found.is_empty());
    assert!(
        found
            .listed()
            .iter()
            .all(|violation| violation.rule == WriteRule::ArrayInArray)
    );
    // One byte of path for each listed violation: none is kept for the others.
    assert_eq!(path_bytes(&found), MAX_VIOLATIONS);
    let fine = validate_write(Edition::Enterprise, &database(), &path("c/d"), &fields);
    assert!(fine.is_empty());
    assert_eq!(fine.total(), 0);
}

/// A field path's 1,500 bytes are its names' bytes and one per separator, without the quoting:
/// every valid field name is a valid path of one segment.
#[test]
fn a_field_path_is_measured_without_its_quoting() {
    covers!("FS-093", "ARC-054");
    // 750 two-byte characters: 1,500 bytes that need backticks.
    let quoted = "é".repeat(750);
    assert_eq!(quoted.len(), 1_500);
    let one = FieldPath::of(&quoted).unwrap();
    assert_eq!(one.byte_len(), 1_500);
    assert_eq!(one.formatted_len(), 1_502);
    assert_eq!(FieldPath::parse(&one.format()), Ok(one));
    assert_eq!(
        validate(Edition::Standard, &map(vec![(&quoted, Value::Null)])),
        []
    );
    let over = format!("{quoted}a");
    assert_eq!(
        FieldPath::parse(&FieldPath::of(&over).unwrap().format()),
        Err(FieldPathError {
            rule: FieldPathRule::TooLong,
            at: 1
        })
    );
    assert_eq!(
        validate(Edition::Standard, &map(vec![(&over, Value::Null)])),
        [WriteRule::FieldName(FieldNameRule::TooLong)]
    );
    // Escapes are not counted either: 1,498 bytes of backslashes and backticks under `m`.
    let escaped = "\\`".repeat(749);
    let under = |name: &str| map(vec![("m", Value::Map(map(vec![(name, Value::Null)])))]);
    assert_eq!(validate(Edition::Standard, &under(&escaped)), []);
    let two = FieldPath::new(vec!["m".to_owned(), escaped.clone()]).unwrap();
    assert_eq!(two.byte_len(), 1_500);
    assert_eq!(FieldPath::parse(&two.format()), Ok(two));
    assert_eq!(
        validate(Edition::Standard, &under(&format!("{escaped}a"))),
        [WriteRule::FieldPathTooLong { bytes: 1_501 }]
    );
    // A path of many one-byte segments at the limit, quoted, reads back.
    let segments: Vec<String> = (0..750).map(|_| "1".to_owned()).collect();
    let many = FieldPath::new(segments).unwrap();
    assert_eq!(many.byte_len(), 1_499);
    assert_eq!(FieldPath::parse(&many.format()), Ok(many));
}

/// A value FireCraft does not edit (FS-094) is counted toward the document's size and not
/// otherwise judged (FS-093): not its names, its arrays, its ranges or its nesting.
#[test]
fn a_value_not_edited_is_counted_and_not_otherwise_judged() {
    covers!("FS-093");
    let carried = Value::Map(map(vec![
        ("__type__", Value::String("__vector__".to_owned())),
        ("", Value::Null),
        (&"n".repeat(1_501), Value::Null),
        (
            "nested",
            Value::Array(vec![Value::Array(vec![Value::GeoPoint(GeoPoint {
                latitude: 91.0,
                longitude: 0.0,
            })])]),
        ),
    ]));
    let fields = map(vec![("v", carried.clone())]);
    assert_eq!(validate(Edition::Standard, &fields), []);
    // Its bytes still count: a document made too large by it is refused for its size.
    let mut big = Map::new();
    big.insert("__k__", Value::Bytes(vec![0; 1_048_576]));
    let fields = map(vec![("v", Value::Map(big))]);
    assert!(matches!(
        validate(Edition::Standard, &fields)[..],
        [WriteRule::DocumentTooLarge { .. }]
    ));
    // In an array as well.
    let fields = map(vec![(
        "a",
        Value::Array(vec![carried, Value::Vector(vec![])]),
    )]);
    assert_eq!(validate(Edition::Standard, &fields), []);
}

// ---- the conversions of FS-085 ----

fn time(text: &str) -> Timestamp {
    Timestamp::parse_rfc3339(text).unwrap()
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn converted(value: &Value, target: Kind) -> Conversion {
    convert(value, target, &database()).unwrap()
}

/// The error of a refused conversion.
fn refusal(value: &Value, target: Kind) -> Error {
    convert(value, target, &database()).unwrap_err()
}

/// Every pair FS-085 offers, exact, lossy or refused, and pairs it does not offer.
#[test]
fn each_conversion_of_fs_085_is_exact_lossy_refused_or_not_offered() {
    covers!("FS-085");
    const TWO_53: i64 = 1 << 53;
    let other = DatabaseName::new("demo-project", "other-db").unwrap();
    let reference = |database: DatabaseName, text: &str| {
        Value::Reference(Reference {
            database,
            path: path(text),
        })
    };
    let point = |latitude, longitude| {
        Value::GeoPoint(GeoPoint {
            latitude,
            longitude,
        })
    };
    let exact = [
        // Integer to double within ±2⁵³.
        (Value::Integer(5), Kind::Double, Value::Double(5.0)),
        (
            Value::Integer(TWO_53),
            Kind::Double,
            Value::Double(9_007_199_254_740_992.0),
        ),
        (
            Value::Integer(-TWO_53),
            Kind::Double,
            Value::Double(-9_007_199_254_740_992.0),
        ),
        // Double to integer when whole and within 64 bits.
        (Value::Double(42.0), Kind::Integer, Value::Integer(42)),
        (
            Value::Double(9_007_199_254_740_992.0),
            Kind::Integer,
            Value::Integer(TWO_53),
        ),
        (
            Value::Double(9_007_199_254_740_994.0),
            Kind::Integer,
            Value::Integer(TWO_53 + 2),
        ),
        (
            Value::Double(-9_223_372_036_854_775_808.0),
            Kind::Integer,
            Value::Integer(i64::MIN),
        ),
        // To string, as the editor's text.
        (Value::Boolean(true), Kind::String, text("true")),
        (Value::Integer(-12), Kind::String, text("-12")),
        (Value::Double(0.1), Kind::String, text("0.1")),
        (Value::Double(42.0), Kind::String, text("42")),
        (Value::Double(-0.0), Kind::String, text("-0")),
        (Value::Double(f64::NAN), Kind::String, text("NaN")),
        (
            Value::Double(f64::NEG_INFINITY),
            Kind::String,
            text("-Infinity"),
        ),
        (
            Value::Timestamp(time("2026-12-19T11:15:30.12+01:00")),
            Kind::String,
            text("2026-12-19T10:15:30.120000Z"),
        ),
        (
            reference(database(), "users/abc"),
            Kind::String,
            text("users/abc"),
        ),
        (
            reference(other.clone(), "users/abc"),
            Kind::String,
            text("other-db/users/abc"),
        ),
        (point(1.5, -2.0), Kind::String, text("1.5, -2")),
        (
            Value::Map(map(vec![
                ("b", Value::Double(1.0)),
                ("$a", Value::Integer(2)),
            ])),
            Kind::String,
            text(r#"{"$map":{"$a":2,"b":{"$double":1}}}"#),
        ),
        (
            Value::Array(vec![Value::Integer(1), Value::Null]),
            Kind::String,
            text("[1,null]"),
        ),
        // From string, when the text parses exactly with the target's editor.
        (text("true"), Kind::Boolean, Value::Boolean(true)),
        (text("-12"), Kind::Integer, Value::Integer(-12)),
        (text("42"), Kind::Double, Value::Double(42.0)),
        (text("NaN"), Kind::Double, Value::Double(f64::NAN)),
        // Other texts of the same number.
        (text("1.50"), Kind::Double, Value::Double(1.5)),
        (text("0.15e+1"), Kind::Double, Value::Double(1.5)),
        (text("-0"), Kind::Double, Value::Double(-0.0)),
        (
            text("9007199254740992"),
            Kind::Double,
            Value::Double(9_007_199_254_740_992.0),
        ),
        // 2⁷⁰, whose shortest text is another number, and that text.
        (
            text("1180591620717411303424"),
            Kind::Double,
            Value::Double(1_180_591_620_717_411_303_424.0),
        ),
        (
            text("1.1805916207174113e21"),
            Kind::Double,
            Value::Double(1_180_591_620_717_411_303_424.0),
        ),
        (
            text("2026-12-19T10:15:30Z"),
            Kind::Timestamp,
            Value::Timestamp(time("2026-12-19T10:15:30Z")),
        ),
        (
            text("users/abc"),
            Kind::Reference,
            reference(database(), "users/abc"),
        ),
        (
            text("other-db/users/abc"),
            Kind::Reference,
            reference(other, "users/abc"),
        ),
        (text("1.5,  -2"), Kind::GeoPoint, point(1.5, -2.0)),
        (
            text(r#"{"a":{"$int":"1"}}"#),
            Kind::Map,
            Value::Map(map(vec![("a", Value::Integer(1))])),
        ),
        (
            text("[1.5]"),
            Kind::Array,
            Value::Array(vec![Value::Double(1.5)]),
        ),
        // String and bytes, by UTF-8.
        (text("é"), Kind::Bytes, Value::Bytes(vec![0xc3, 0xa9])),
        (Value::Bytes(vec![0xc3, 0xa9]), Kind::String, text("é")),
    ];
    for (value, target, expected) in exact {
        assert_eq!(
            converted(&value, target),
            Conversion::Exact(expected),
            "{value:?} to {target:?}"
        );
    }
    let lossy = [
        (
            Value::Integer(TWO_53 + 1),
            Kind::Double,
            Value::Double(9_007_199_254_740_992.0),
        ),
        (
            Value::Integer(-TWO_53 - 1),
            Kind::Double,
            Value::Double(-9_007_199_254_740_992.0),
        ),
        (
            Value::Integer(i64::MAX),
            Kind::Double,
            Value::Double(9_223_372_036_854_775_808.0),
        ),
        // No integer is −0.
        (Value::Double(-0.0), Kind::Integer, Value::Integer(0)),
        (text("-0"), Kind::Integer, Value::Integer(0)),
        // A string that names a number no double is.
        (
            text("9007199254740993"),
            Kind::Double,
            Value::Double(9_007_199_254_740_992.0),
        ),
        (
            text("0.1000000000000000055"),
            Kind::Double,
            Value::Double(0.1),
        ),
        (text("1e-400"), Kind::Double, Value::Double(0.0)),
        (
            text("1.0000000000000000001, 2"),
            Kind::GeoPoint,
            point(1.0, 2.0),
        ),
        (
            text(r#"{"a":[{"$double":9007199254740993}]}"#),
            Kind::Map,
            Value::Map(map(vec![(
                "a",
                Value::Array(vec![Value::Double(9_007_199_254_740_992.0)]),
            )])),
        ),
        (
            text(r#"[{"$timestamp":"2026-12-19T10:15:30.1234567Z"}]"#),
            Kind::Array,
            Value::Array(vec![Value::Timestamp(time("2026-12-19T10:15:30.123456Z"))]),
        ),
        // Truncated toward zero.
        (Value::Double(1.9), Kind::Integer, Value::Integer(1)),
        (Value::Double(-1.9), Kind::Integer, Value::Integer(-1)),
        (Value::Double(-0.5), Kind::Integer, Value::Integer(0)),
        // Any value to null.
        (Value::Integer(1), Kind::Null, Value::Null),
        (text("x"), Kind::Null, Value::Null),
        (Value::Map(Map::new()), Kind::Null, Value::Null),
        (Value::Bytes(vec![0xff]), Kind::Null, Value::Null),
    ];
    for (value, target, expected) in lossy {
        assert_eq!(
            converted(&value, target),
            Conversion::Lossy(expected),
            "{value:?} to {target:?}"
        );
    }
    // Refused: text that does not parse, with the type; the other refusals with both types.
    for (source, target) in [
        ("x", Kind::Integer),
        ("1.0", Kind::Integer),
        ("True", Kind::Boolean),
        ("42 ", Kind::Double),
        ("2026-12-19", Kind::Timestamp),
        ("users", Kind::Reference),
        ("1.5", Kind::GeoPoint),
        ("[1]", Kind::Map),
        ("{}", Kind::Array),
        ("{", Kind::Map),
    ] {
        let error = refusal(&text(source), target);
        assert_eq!(
            error.code().as_str(),
            "firestore.value_text_invalid",
            "{source}"
        );
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(
            error.fact("type").and_then(|fact| fact.as_text()),
            Some(target.name().as_str())
        );
    }
    let out_of_range = refusal(&text("9223372036854775808"), Kind::Integer);
    assert_eq!(out_of_range.code().as_str(), "firestore.value_out_of_range");
    for (value, from, to) in [
        (Value::Bytes(vec![0xff, 0x41]), "Bytes", "String"),
        (Value::Double(f64::NAN), "Double", "Integer"),
        (Value::Double(f64::INFINITY), "Double", "Integer"),
        (Value::Double(f64::NEG_INFINITY), "Double", "Integer"),
        (
            Value::Double(9_223_372_036_854_775_808.0),
            "Double",
            "Integer",
        ),
        (
            Value::Double(-9_223_372_036_854_777_856.0),
            "Double",
            "Integer",
        ),
        (Value::Double(1e300), "Double", "Integer"),
    ] {
        let error = refusal(
            &value,
            if to == "String" {
                Kind::String
            } else {
                Kind::Integer
            },
        );
        assert_eq!(error.code().as_str(), "firestore.conversion_refused");
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(
            error.fact("from").and_then(|fact| fact.as_text()),
            Some(from)
        );
        assert_eq!(error.fact("to").and_then(|fact| fact.as_text()), Some(to));
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("255") && !shown.contains("e300"), "{shown}");
    }
    let holding = Value::Map(map(vec![
        ("n", Value::Integer(1)),
        ("e", Value::Vector(vec![0.5])),
    ]));
    // Not offered: a value to its own type, pairs the row does not list, and every conversion
    // of a value FireCraft does not edit.
    for (value, target) in [
        (Value::Integer(1), Kind::Integer),
        (text("x"), Kind::String),
        (Value::Null, Kind::String),
        (Value::Null, Kind::Integer),
        (Value::Boolean(true), Kind::Integer),
        (Value::Integer(1), Kind::Boolean),
        (Value::Integer(1), Kind::Timestamp),
        (Value::Timestamp(Timestamp::EPOCH), Kind::Integer),
        (Value::Bytes(vec![1]), Kind::Integer),
        (Value::Integer(1), Kind::Bytes),
        (Value::Array(vec![]), Kind::Map),
        (Value::Map(Map::new()), Kind::Array),
        (point(0.0, 0.0), Kind::Double),
        (text("[1.0]"), Kind::Vector),
        (Value::Vector(vec![1.0]), Kind::String),
        (Value::Vector(vec![1.0]), Kind::Null),
        (Value::Map(map(vec![("__k__", Value::Null)])), Kind::String),
        (Value::Map(map(vec![("__k__", Value::Null)])), Kind::Null),
        // Held at any depth, in the value or in what it would become.
        (holding.clone(), Kind::String),
        (holding.clone(), Kind::Null),
        (Value::Array(vec![holding]), Kind::String),
        (text(r#"{"e":{"$vector":[9]}}"#), Kind::Map),
        (text(r#"[{"$map":{"__k__":1}}]"#), Kind::Array),
    ] {
        assert_eq!(
            converted(&value, target),
            Conversion::NotOffered,
            "{value:?} to {target:?}"
        );
    }
}

/// A map and an array go to string as Typed JSON and come back from it equal.
#[test]
fn a_map_and_an_array_go_to_string_and_back_as_typed_json() {
    covers!("FS-085");
    let other = DatabaseName::new("demo-project", "projects").unwrap();
    for value in [
        Value::Map(map(vec![
            ("$x", Value::Double(-0.0)),
            (
                "r",
                Value::Reference(Reference {
                    database: other,
                    path: path("a/b"),
                }),
            ),
            (
                "n",
                Value::Array(vec![Value::Map(Map::new()), Value::Double(f64::NAN)]),
            ),
        ])),
        Value::Array(vec![
            Value::Integer(i64::MIN),
            Value::Timestamp(Timestamp::MAX),
            Value::Bytes(vec![0, 255]),
        ]),
    ] {
        let Conversion::Exact(Value::String(written)) = converted(&value, Kind::String) else {
            panic!("{value:?} has no text");
        };
        assert_eq!(
            converted(&Value::String(written), value.kind()),
            Conversion::Exact(value)
        );
    }
}
