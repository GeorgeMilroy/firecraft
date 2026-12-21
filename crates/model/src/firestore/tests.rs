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
    rules(&validate_write(edition, &database(), &path("c/d"), fields))
}

// ---- the value model ----

#[test]
fn equality_is_that_of_job_040() {
    covers!("JOB-262");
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

#[test]
fn a_value_carried_unchanged_is_marked_as_not_editable() {
    covers!("FS-081");
    assert!(Value::Vector(vec![1.0]).is_read_only());
    assert!(Value::Map(map(vec![("__type__", Value::Null)])).is_read_only());
    assert!(Value::Map(map(vec![("____", Value::Null)])).is_read_only());
    assert!(!Value::Map(map(vec![("___", Value::Null)])).is_read_only());
    assert!(!Value::Map(map(vec![("__a", Value::Null)])).is_read_only());
    assert!(!Value::Map(map(vec![("a", Value::Vector(vec![]))])).is_read_only());
    assert!(!Value::Integer(1).is_read_only());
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
        // A vector is a map holding an array over REST: two levels.
        assert_eq!(
            validate(edition, &nested(18, false, Value::Vector(vec![]))),
            []
        );
        assert_eq!(
            validate(edition, &nested(19, false, Value::Vector(vec![]))),
            [WriteRule::TooDeep { level: 21 }]
        );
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
    assert_eq!(
        rules(&found),
        [
            WriteRule::Path {
                rule: PathRule::Id(IdRule::DotDot),
                segment: 2
            },
            WriteRule::FieldName(FieldNameRule::Reserved),
            WriteRule::FieldName(FieldNameRule::TooLong),
            WriteRule::FieldPathTooLong { bytes: 1_501 },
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
    assert_eq!(found[6].place, Place::Field(FieldPath::of("m").unwrap()));
    let error = found[7].to_error();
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
    let latitude = found[4].to_error();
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
