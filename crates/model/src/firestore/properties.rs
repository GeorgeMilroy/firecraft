//! Property tests of names and paths (QA-061), and the generators of Firestore values that the
//! properties of Typed JSON share.

use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use super::*;

/// The database every generated value calls "this" one.
pub(crate) fn this_database() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

/// A non-empty name of a field or map key (KC-482 excludes the empty one): hostile text, the
/// names Typed JSON treats specially (`$…`), reserved ones (`__x__`), and characters whose
/// UTF-8 and UTF-16 orders differ.
pub(crate) fn name() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => hostile_text(10).prop_filter("a name is not empty", |name| !name.is_empty()),
        1 => hostile_text(6).prop_map(|rest| format!("${rest}")),
        1 => hostile_text(4).prop_map(|middle| format!("__{middle}__")),
        2 => prop::sample::select(&[
            "$", "$int", "$double", "$map", "$timestamp", "a", "b", "a.b", "`", "\\", "\"",
            "\u{ff61}", "\u{1f600}", "__type__", "value", "path", "data",
        ][..])
        .prop_map(str::to_owned),
    ]
}

/// Any double: every bit pattern, so every NaN payload, both zeros, subnormals and the
/// infinities, and the boundary cases of JOB-262.
pub(crate) fn double() -> impl Strategy<Value = f64> {
    prop_oneof![
        3 => any::<u64>().prop_map(f64::from_bits),
        2 => any::<f64>(),
        1 => (-1_000_000_i64..1_000_000).prop_map(|whole| whole as f64),
        2 => prop::sample::select(&[
            0.0, -0.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e21, 1e-7, 5e-324,
            f64::MAX, f64::MIN, 42.0, 0.5, 9_007_199_254_740_992.0, 9_007_199_254_740_994.0,
            1_424_953_923_781_206.2,
        ][..]),
    ]
}

/// Any integer, with the boundaries of the bare form (±(2⁵³−1)) and of 64 bits.
pub(crate) fn integer() -> impl Strategy<Value = i64> {
    prop_oneof![
        3 => any::<i64>(),
        1 => -1_000_i64..1_000,
        2 => prop::sample::select(&[
            0, 9_007_199_254_740_991, 9_007_199_254_740_992, 9_007_199_254_740_993,
            -9_007_199_254_740_991, -9_007_199_254_740_992, i64::MIN, i64::MAX,
        ][..]),
    ]
}

/// A path segment: not empty, no `/`.
fn segment() -> impl Strategy<Value = String> {
    hostile_text(6)
        .prop_map(|text| text.replace('/', ""))
        .prop_filter("a segment is not empty", |text| !text.is_empty())
}

pub(crate) fn document_path() -> impl Strategy<Value = DocumentPath> {
    prop::collection::vec((segment(), segment()), 1..4).prop_map(|pairs| {
        DocumentPath::from_segments(pairs.into_iter().flat_map(|(a, b)| [a, b]).collect()).unwrap()
    })
}

fn reference() -> impl Strategy<Value = Reference> {
    let database = prop_oneof![
        Just(this_database()),
        Just(DatabaseName::new("demo-project", "other-db").unwrap()),
        Just(DatabaseName::new("demo-other", "(default)").unwrap()),
    ];
    (database, document_path()).prop_map(|(database, path)| Reference { database, path })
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

/// Any value: every type, maps and arrays nested up to `depth` levels.
pub(crate) fn value(depth: u32) -> impl Strategy<Value = Value> {
    leaf().prop_recursive(depth, 64, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::vec((name(), inner), 0..4)
                .prop_map(|fields| Value::Map(fields.into_iter().collect())),
        ]
    })
}

/// A map of fields.
pub(crate) fn fields(depth: u32) -> impl Strategy<Value = Map> {
    prop::collection::vec((name(), value(depth)), 0..5)
        .prop_map(|fields| fields.into_iter().collect())
}

/// A segment that passes KC-517, for a path the user types.
fn valid_id() -> impl Strategy<Value = String> {
    segment().prop_filter("a valid ID", |id| check_id(id).is_ok())
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn a_field_name_reads_back_from_its_quoted_path(names in prop::collection::vec(name(), 1..4)) {
        covers!(P: "QA-061");
        let path = FieldPath::new(names.clone()).unwrap();
        let text = path.format();
        prop_assert_eq!(FieldPath::parse(&text).map(|path| path.segments().to_vec()), Ok(names));
        // Inside a quoted segment, a backslash only ever precedes a backslash or a backtick.
        let mut chars = text.chars();
        while let Some(character) = chars.next() {
            if character == '\\' {
                prop_assert!(matches!(chars.next(), Some('\\' | '`')), "{:?}", text);
            }
        }
    }

    #[test]
    fn any_text_gives_a_field_path_or_a_located_refusal(text in hostile_text(24)) {
        covers!(P: "QA-061", "ARC-004");
        match FieldPath::parse(&text) {
            Ok(path) => prop_assert_eq!(FieldPath::parse(&path.format()), Ok(path)),
            Err(error) => prop_assert!(error.at >= 1 && error.at <= text.chars().count().max(1).saturating_add(1)),
        }
    }

    #[test]
    fn a_path_reads_back_from_its_text(segments in prop::collection::vec(valid_id(), 1..8)) {
        covers!(P: "QA-061");
        let text = segments.join("/");
        let path = AnyPath::parse(&text).unwrap();
        prop_assert_eq!(path.segments(), &segments[..]);
        prop_assert_eq!(path.format(), text.clone());
        prop_assert_eq!(path.collection_depth(), segments.len().div_ceil(2));
        match path {
            AnyPath::Document(document) => {
                prop_assert!(segments.len() % 2 == 0);
                prop_assert_eq!(DocumentPath::parse(&text), Ok(document.clone()));
                let parent = document.parent();
                prop_assert_eq!(parent.document(document.id()), Some(document));
            }
            AnyPath::Collection(collection) => {
                prop_assert!(segments.len() % 2 == 1);
                prop_assert_eq!(CollectionPath::parse(&text), Ok(collection.clone()));
                if let Some(parent) = collection.parent() {
                    prop_assert_eq!(parent.collection(collection.id()), Some(collection));
                }
            }
        }
    }

    #[test]
    fn any_text_gives_a_path_or_the_segment_and_rule_it_breaks(text in hostile_text(24)) {
        covers!(P: "QA-061", "ARC-004");
        match AnyPath::parse(&text) {
            Ok(path) => prop_assert_eq!(path.format(), text),
            Err(error) => {
                let segment = text.split('/').nth(error.segment.saturating_sub(1)).unwrap();
                prop_assert_eq!(error.rule, PathRule::Id(check_id(segment).unwrap_err()));
            }
        }
    }

    #[test]
    fn a_document_name_reads_back_from_its_resource_name(path in document_path()) {
        covers!(P: "QA-061");
        let database = this_database();
        let name = database.resource_name(&path.to_any());
        prop_assert_eq!(DatabaseName::split_document_name(&name), Some((database, path)));
    }

    #[test]
    fn validation_returns_for_any_document(
        path in document_path(),
        fields in fields(4),
        enterprise in any::<bool>(),
    ) {
        covers!(P: "ARC-004");
        let edition = if enterprise { Edition::Enterprise } else { Edition::Standard };
        let violations = validate_write(edition, &this_database(), &path, &fields);
        for violation in violations {
            let error = violation.to_error();
            prop_assert!(matches!(
                error.code().as_str(),
                "firestore.write_invalid" | "firestore.value_out_of_range"
            ));
        }
    }
}
