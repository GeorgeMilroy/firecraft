//! Property tests of names and paths (QA-061), and the generators of Firestore values that the
//! properties of Typed JSON share.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: sizes, depths and boundaries are computed far from any overflow"
)]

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
        1 => long_name(),
    ]
}

/// A name that needs backticks, of 1,499, 1,500 or 1,501 bytes: around the limit of a name and
/// of a path of one segment, which the quoting does not count.
pub(crate) fn long_name() -> impl Strategy<Value = String> {
    (
        prop::sample::select(&[1_499_usize, 1_500, 1_501][..]),
        any::<bool>(),
    )
        .prop_map(|(bytes, escapes)| {
            let unit = if escapes { "\\`" } else { "é" };
            let mut name = unit.repeat(bytes / 2);
            if bytes % 2 == 1 {
                name.push('-');
            }
            name
        })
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

/// A path segment: not empty, no `/`; among them the words of a full resource name.
fn segment() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => hostile_text(6)
            .prop_map(|text| text.replace('/', ""))
            .prop_filter("a segment is not empty", |text| !text.is_empty()),
        1 => prop::sample::select(&["projects", "databases", "documents", "demo-project"][..])
            .prop_map(str::to_owned),
    ]
}

pub(crate) fn document_path() -> impl Strategy<Value = DocumentPath> {
    prop::collection::vec((segment(), segment()), 1..4).prop_map(|pairs| {
        DocumentPath::from_segments(pairs.into_iter().flat_map(|(a, b)| [a, b]).collect()).unwrap()
    })
}

/// A database: this one, another of this project (among them one whose ID is `projects`), or
/// one of another project.
fn database() -> impl Strategy<Value = DatabaseName> {
    prop_oneof![
        Just(this_database()),
        Just(DatabaseName::new("demo-project", "other-db").unwrap()),
        Just(DatabaseName::new("demo-project", "projects").unwrap()),
        Just(DatabaseName::new("demo-project", "databases").unwrap()),
        Just(DatabaseName::new("demo-other", "(default)").unwrap()),
        Just(DatabaseName::new("projects", "documents").unwrap()),
    ]
}

fn reference() -> impl Strategy<Value = Reference> {
    (database(), document_path()).prop_map(|(database, path)| Reference { database, path })
}

/// A reference whose path passes FS-080's rules, as its editor reads one.
pub(crate) fn valid_reference() -> impl Strategy<Value = Reference> {
    (database(), valid_document_path()).prop_map(|(database, path)| Reference { database, path })
}

/// A document path whose IDs pass KC-517.
pub(crate) fn valid_document_path() -> impl Strategy<Value = DocumentPath> {
    prop::collection::vec((valid_id(), valid_id()), 1..4).prop_map(|pairs| {
        DocumentPath::from_segments(pairs.into_iter().flat_map(|(a, b)| [a, b]).collect()).unwrap()
    })
}

pub(crate) fn timestamp() -> impl Strategy<Value = Timestamp> {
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

    /// The property FS-084 asks for: arbitrary names round-trip through a field path and back.
    #[test]
    fn a_field_name_reads_back_from_its_quoted_path(names in prop::collection::vec(name(), 1..4)) {
        covers!(P: "FS-084", "QA-061");
        let path = FieldPath::new(names.clone()).unwrap();
        let text = path.format();
        // Read back whenever the path is within 1,500 bytes, measured without its quoting.
        if path.byte_len() <= MAX_FIELD_PATH_BYTES {
            prop_assert_eq!(FieldPath::parse(&text).map(|path| path.segments().to_vec()), Ok(names));
        } else {
            prop_assert_eq!(
                FieldPath::parse(&text),
                Err(FieldPathError { rule: FieldPathRule::TooLong, at: 1 })
            );
        }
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

    /// Any document: the listed violations never pass 100, and each is a write's error.
    #[test]
    fn validation_lists_at_most_a_hundred_violations_of_any_document(
        path in document_path(),
        fields in fields(4),
        enterprise in any::<bool>(),
    ) {
        covers!(P: "ARC-004");
        let edition = if enterprise { Edition::Enterprise } else { Edition::Standard };
        let violations = validate_write(edition, &this_database(), &path, &fields);
        prop_assert!(violations.listed().len() <= MAX_VIOLATIONS);
        prop_assert!(violations.unlisted() == 0 || violations.listed().len() == MAX_VIOLATIONS);
        for violation in violations.listed() {
            let error = violation.to_error();
            prop_assert!(matches!(
                error.code().as_str(),
                "firestore.write_invalid" | "firestore.value_out_of_range"
            ));
        }
    }

    /// A document within every limit has no violation, on Enterprise; on Standard its only
    /// violations are its arrays directly inside arrays. One violation planted in it is found,
    /// at its path, and nothing else is.
    #[test]
    fn validation_finds_exactly_what_breaks_a_rule(
        path in valid_document_path(),
        fields in valid_fields(3),
        plant in 0_usize..5,
        under in prop::collection::vec(
            valid_name().prop_filter("a short name", |name| name.len() <= 64),
            0..3,
        ),
    ) {
        covers!(P: "ARC-004");
        let database = this_database();
        prop_assert!(validate_write(Edition::Enterprise, &database, &path, &fields).is_empty());
        let standard = validate_write(Edition::Standard, &database, &path, &fields);
        prop_assert_eq!(standard.total(), arrays_in_arrays(&fields));
        prop_assert!(standard.listed().iter().all(|violation| violation.rule == WriteRule::ArrayInArray));

        // The violation, at a new top-level field `planted` and under the maps of `under`.
        let (value, rule) = match plant {
            0 => (
                Value::GeoPoint(GeoPoint { latitude: 90.5, longitude: 0.0 }),
                WriteRule::OutOfRange(RangeRule::Latitude),
            ),
            1 => (
                Value::Reference(Reference {
                    database: database.clone(),
                    path: DocumentPath::from_text("c/__d__").unwrap(),
                }),
                WriteRule::Reference { rule: IdRule::Reserved, segment: 2 },
            ),
            2 => {
                let mut deep = Value::Null;
                for _ in 0..(MAX_NESTING + 1 - under.len()) {
                    deep = Value::Map(std::iter::once((String::from("m"), deep)).collect());
                }
                (deep, WriteRule::TooDeep { level: MAX_NESTING + 1 })
            }
            3 => (Value::Null, WriteRule::FieldName(FieldNameRule::TooLong)),
            _ => (Value::Array(vec![]), WriteRule::FieldName(FieldNameRule::Reserved)),
        };
        let mut names = vec![String::from("planted")];
        names.extend(under.iter().cloned());
        let mut place = names.clone();
        if plant == 3 {
            // The name itself breaks the rule: one byte too long, at the bottom.
            names.push("n".repeat(MAX_NAME_BYTES + 1));
            place = names.clone();
        } else if plant == 4 {
            // The name itself breaks the rule: a reserved name at the top level.
            names = vec![String::from("__planted__")];
            place = names.clone();
        } else if plant == 2 {
            // Too deep at the first map beyond the twentieth level.
            place.extend(std::iter::repeat_n(String::from("m"), MAX_NESTING - under.len()));
        }
        let mut planted = value;
        for name in names.iter().skip(1).rev() {
            planted = Value::Map(std::iter::once((name.clone(), planted)).collect());
        }
        let mut with = fields.clone();
        with.insert(names[0].clone(), planted);
        let found = validate_write(Edition::Enterprise, &database, &path, &with);
        prop_assert_eq!(
            found.listed(),
            &[Violation { place: Place::Field(FieldPath::new(place).unwrap()), rule }][..]
        );
    }

    /// FS-085: an exact conversion to string converts back to an equal value (JOB-040's
    /// equality) for a boolean, an integer, a double, a timestamp, a reference and a geopoint.
    #[test]
    fn a_value_converted_to_string_converts_back_equal(
        value in prop_oneof![
            any::<bool>().prop_map(Value::Boolean),
            integer().prop_map(Value::Integer),
            double().prop_map(Value::Double),
            timestamp().prop_map(Value::Timestamp),
            valid_reference().prop_map(Value::Reference),
            (
                prop_oneof![-90.0..=90.0_f64, Just(-0.0), Just(90.0), Just(-90.0)],
                prop_oneof![-180.0..=180.0_f64, Just(-0.0), Just(180.0), Just(-180.0)],
            )
                .prop_map(|(latitude, longitude)| Value::GeoPoint(GeoPoint { latitude, longitude })),
        ],
    ) {
        covers!(P: "FS-085", "QA-061");
        let this = this_database();
        let Ok(Conversion::Exact(text @ Value::String(_))) = convert(&value, Kind::String, &this)
        else {
            return Err(TestCaseError::fail("no exact text"));
        };
        prop_assert_eq!(convert(&text, value.kind(), &this), Ok(Conversion::Exact(value)));
    }

    /// FS-085: integer to double is exact exactly within ±2⁵³, and double to integer exact
    /// exactly for a whole double in the 64-bit range, truncated toward zero otherwise.
    ///
    /// The property FS-085 asks for.
    #[test]
    fn numbers_convert_exactly_within_their_bounds(integer in integer(), double in double()) {
        covers!(P: "FS-085", "QA-061");
        let this = this_database();
        let within = (-(1_i64 << 53)..=(1_i64 << 53)).contains(&integer);
        match convert(&Value::Integer(integer), Kind::Double, &this) {
            Ok(Conversion::Exact(Value::Double(back))) => {
                prop_assert!(within);
                prop_assert!(compare_integer_double(integer, back) == Some(std::cmp::Ordering::Equal));
            }
            Ok(Conversion::Lossy(Value::Double(_))) => prop_assert!(!within),
            other => return Err(TestCaseError::fail(format!("{other:?}"))),
        }
        match convert(&Value::Double(double), Kind::Integer, &this) {
            Ok(Conversion::Exact(Value::Integer(back))) => {
                prop_assert!(compare_integer_double(back, double) == Some(std::cmp::Ordering::Equal));
                prop_assert!(same_double(back as f64, double));
            }
            Ok(Conversion::Lossy(Value::Integer(back))) => {
                prop_assert!(double.fract() != 0.0 || double.to_bits() == (-0.0_f64).to_bits());
                prop_assert!(compare_integer_double(back, double.trunc()) == Some(std::cmp::Ordering::Equal));
            }
            Err(error) => {
                prop_assert_eq!(error.code().as_str(), "firestore.conversion_refused");
                prop_assert!(!double.is_finite() || double.abs() >= 9_223_372_036_854_775_808.0);
            }
            other => return Err(TestCaseError::fail(format!("{other:?}"))),
        }
    }

    /// FS-085, FS-094: whatever the value and the type, a conversion marked exact converts back to
    /// the same value (a string is judged by what it names instead), and none replaces or writes a
    /// value FireCraft does not edit.
    #[test]
    fn an_exact_conversion_converts_back_and_none_touches_a_value_not_edited(value in value(2)) {
        covers!(P: "FS-085");
        let this = this_database();
        for target in [
            Kind::Null, Kind::Boolean, Kind::Integer, Kind::Double, Kind::Timestamp, Kind::String,
            Kind::Bytes, Kind::Reference, Kind::GeoPoint, Kind::Array, Kind::Map, Kind::Vector,
        ] {
            let after = match convert(&value, target, &this) {
                Ok(Conversion::Exact(after)) => {
                    if value.kind() != Kind::String {
                        let back = match convert(&after, value.kind(), &this) {
                            Ok(Conversion::Exact(back) | Conversion::Lossy(back)) => Some(back),
                            _ => None,
                        };
                        prop_assert_eq!(back.as_ref(), Some(&value));
                    }
                    after
                }
                Ok(Conversion::Lossy(after)) => after,
                Ok(Conversion::NotOffered) | Err(_) => continue,
            };
            prop_assert!(!value.holds_read_only());
            prop_assert!(!after.holds_read_only());
            prop_assert_eq!(after.kind(), target);
        }
    }

    /// Documents at, one under and one over the size limit of each edition, sized by
    /// construction: only the one over is refused, and for its size alone.
    #[test]
    fn a_document_is_refused_exactly_above_its_editions_size(
        enterprise in any::<bool>(),
        delta in -1_i64..=1,
    ) {
        covers!(P: "ARC-004");
        let edition = if enterprise { Edition::Enterprise } else { Edition::Standard };
        let path = DocumentPath::from_text("c/d").unwrap();
        let target = edition.max_document_bytes().checked_add_signed(delta).unwrap();
        let fields = sized_fields(&path, target);
        prop_assert_eq!(document_size(&path, &fields), target);
        let found = validate_write(edition, &this_database(), &path, &fields);
        if delta <= 0 {
            prop_assert!(found.is_empty());
        } else {
            prop_assert_eq!(
                found.listed(),
                &[Violation {
                    place: Place::Document,
                    rule: WriteRule::DocumentTooLarge { size: target, limit: target - 1 },
                }][..]
            );
        }
    }
}

/// A field name KC-482 allows that holds no reserved name, from the names the values use.
fn valid_name() -> impl Strategy<Value = String> {
    name().prop_filter("a valid name", |name| check_field_name(name).is_ok())
}

/// A value within every limit of FS-081 and FS-093 but one: arrays may hold arrays.
fn valid_value(depth: u32) -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Boolean),
        integer().prop_map(Value::Integer),
        double().prop_map(Value::Double),
        timestamp().prop_map(Value::Timestamp),
        hostile_text(12).prop_map(Value::String),
        prop::collection::vec(any::<u8>(), 0..12).prop_map(Value::Bytes),
        valid_reference().prop_map(Value::Reference),
        (-90.0..=90.0_f64, -180.0..=180.0_f64).prop_map(|(latitude, longitude)| {
            Value::GeoPoint(GeoPoint {
                latitude,
                longitude,
            })
        }),
        prop::collection::vec(double(), 0..4).prop_map(Value::Vector),
    ];
    leaf.prop_recursive(depth, 32, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::vec((valid_name(), inner), 0..4)
                .prop_map(|fields| Value::Map(fields.into_iter().collect())),
        ]
    })
}

/// The fields of a document within every limit but one: arrays may hold arrays. The names are
/// at most 1,501 bytes and the values three levels deep, so no field path passes 1,500 bytes
/// unless a name is long; those are left out of nested maps.
fn valid_fields(depth: u32) -> impl Strategy<Value = Map> {
    prop::collection::vec((valid_name(), valid_value(depth)), 0..5)
        .prop_map(|fields| fields.into_iter().collect())
        .prop_filter("every path within 1,500 bytes", |fields| {
            longest_path(fields, 0) <= MAX_FIELD_PATH_BYTES
        })
}

/// The longest field path under `fields`, whose parent's path measures `parent` bytes.
fn longest_path(fields: &Map, parent: usize) -> usize {
    fields
        .iter()
        .map(|(name, value)| {
            let here = if parent == 0 {
                name.len()
            } else {
                parent + 1 + name.len()
            };
            here.max(longest_in(value, here))
        })
        .max()
        .unwrap_or(0)
}

fn longest_in(value: &Value, here: usize) -> usize {
    match value {
        Value::Map(map) if !map.has_reserved_name() => longest_path(map, here),
        Value::Array(items) => items
            .iter()
            .map(|item| longest_in(item, here))
            .max()
            .unwrap_or(0),
        _ => 0,
    }
}

/// How many arrays sit directly inside an array, outside the values FireCraft does not edit.
fn arrays_in_arrays(fields: &Map) -> usize {
    fn count(value: &Value, in_array: bool) -> usize {
        match value {
            Value::Array(items) => {
                usize::from(in_array) + items.iter().map(|item| count(item, true)).sum::<usize>()
            }
            Value::Map(map) if !map.has_reserved_name() => {
                map.iter().map(|(_, value)| count(value, false)).sum()
            }
            _ => 0,
        }
    }
    fields.iter().map(|(_, value)| count(value, false)).sum()
}

/// Fields that make the document at `path` exactly `size` bytes as FS-028 counts them: strings
/// of at most a megabyte each, named `f0`, `f1`, …, the last holding what is left.
fn sized_fields(path: &DocumentPath, size: u64) -> Map {
    const PIECE: u64 = 1_000_000;
    // Each field costs its name (3 bytes with its terminator up to `f9`, 4 to `f99`) and its
    // string's bytes plus 1.
    let mut left = size - document_name_size(path) - 32;
    let mut fields = Map::new();
    let mut index = 0_usize;
    while left > 0 {
        let name = format!("f{index}");
        let overhead = name.len() as u64 + 1 + 1;
        // The last string takes what is left, so that no remainder is too small for a field.
        let bytes = if left - overhead > PIECE + 64 {
            PIECE
        } else {
            left - overhead
        };
        fields.insert(
            name,
            Value::String("x".repeat(usize::try_from(bytes).unwrap())),
        );
        left -= overhead + bytes;
        index += 1;
    }
    fields
}
