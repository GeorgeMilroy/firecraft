//! Unit tests of Typed JSON, its files, plain JSON, the canonical form and the editors' text.

use firecraft_testkit::covers;

use super::text::*;
use super::*;
use crate::error::{Category, FactValue};
use crate::firestore::{
    DatabaseName, Document, DocumentPath, GeoPoint, Kind, Map, RangeRule, Reference, Timestamp,
    Value,
};
use crate::json::{self, Limits, Style};

const LIMITS: Limits = Limits {
    max_bytes: 1 << 20,
    max_depth: 64,
};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn other() -> DatabaseName {
    DatabaseName::new("demo-project", "other-db").unwrap()
}

fn path(text: &str) -> DocumentPath {
    DocumentPath::from_text(text).unwrap()
}

fn typed(value: &Value) -> String {
    write_value(value, &this(), Style::Compact)
}

fn read(text: &str) -> Result<Value, FileError> {
    read_value(text.as_bytes(), LIMITS, &this())
}

fn rule_of(text: &str) -> (DecodeRule, Vec<Step>) {
    match read(text) {
        Err(FileError::Decode { error, .. }) => (error.rule(), error.path()),
        other => panic!("not a decode failure: {other:?}"),
    }
}

fn map(fields: Vec<(&str, Value)>) -> Map {
    fields
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

fn time(text: &str) -> Timestamp {
    Timestamp::parse_rfc3339(text).unwrap()
}

/// Every row of the table of spec 011, section "Typed JSON".
#[test]
fn each_type_is_written_as_the_table_of_typed_json_says() {
    covers!("JOB-262");
    let cases = [
        (Value::Null, "null"),
        (Value::Boolean(true), "true"),
        (Value::String("a\"b".to_owned()), r#""a\"b""#),
        (Value::Integer(42), "42"),
        (Value::Integer(-9_007_199_254_740_991), "-9007199254740991"),
        (
            Value::Integer(9_007_199_254_740_992),
            r#"{"$int":"9007199254740992"}"#,
        ),
        (
            Value::Integer(i64::MAX),
            r#"{"$int":"9223372036854775807"}"#,
        ),
        (
            Value::Integer(i64::MIN),
            r#"{"$int":"-9223372036854775808"}"#,
        ),
        (Value::Double(42.5), "42.5"),
        (Value::Double(1e-7), "1e-7"),
        (Value::Double(42.0), r#"{"$double":42}"#),
        (Value::Double(1e21), r#"{"$double":1e+21}"#),
        (Value::Double(0.0), r#"{"$double":0}"#),
        (Value::Double(-0.0), r#"{"$double":"-0"}"#),
        (Value::Double(f64::NAN), r#"{"$double":"NaN"}"#),
        (
            Value::Double(f64::from_bits(0xfff8_0000_0000_0001)),
            r#"{"$double":"NaN"}"#,
        ),
        (Value::Double(f64::INFINITY), r#"{"$double":"Infinity"}"#),
        (
            Value::Double(f64::NEG_INFINITY),
            r#"{"$double":"-Infinity"}"#,
        ),
        (
            Value::Timestamp(time("2026-12-19T10:15:30.123456Z")),
            r#"{"$timestamp":"2026-12-19T10:15:30.123456Z"}"#,
        ),
        (
            Value::GeoPoint(GeoPoint {
                latitude: 37.42,
                longitude: -122.08,
            }),
            r#"{"$geopoint":{"latitude":37.42,"longitude":-122.08}}"#,
        ),
        (
            Value::GeoPoint(GeoPoint {
                latitude: -0.0,
                longitude: 10.0,
            }),
            r#"{"$geopoint":{"latitude":{"$double":"-0"},"longitude":10}}"#,
        ),
        (
            Value::Reference(Reference {
                database: this(),
                path: path("users/abc"),
            }),
            r#"{"$reference":"users/abc"}"#,
        ),
        (
            Value::Reference(Reference {
                database: other(),
                path: path("users/abc"),
            }),
            r#"{"$reference":{"database":"projects/demo-project/databases/other-db","path":"users/abc"}}"#,
        ),
        (Value::Bytes(b"hi!?".to_vec()), r#"{"$bytes":"aGkhPw=="}"#),
        (Value::Vector(vec![0.1, 0.2]), r#"{"$vector":[0.1,0.2]}"#),
        (
            Value::Vector(vec![1.0, -0.0, f64::NAN]),
            r#"{"$vector":[1,{"$double":"-0"},{"$double":"NaN"}]}"#,
        ),
        (
            Value::Array(vec![Value::Integer(1), Value::Null]),
            "[1,null]",
        ),
        (
            Value::Map(map(vec![("b", Value::Integer(1)), ("a", Value::Null)])),
            r#"{"a":null,"b":1}"#,
        ),
        (
            Value::Map(map(vec![("$int", Value::String("1".to_owned()))])),
            r#"{"$map":{"$int":"1"}}"#,
        ),
        (Value::Map(Map::new()), "{}"),
    ];
    for (value, text) in cases {
        assert_eq!(typed(&value), text, "{value:?}");
        assert_eq!(read(text), Ok(value), "{text}");
    }
}

/// JOB-040's reader rule: a bare number with a fraction or an exponent is a double, any other
/// an integer; `$double` takes a number or one of four names.
#[test]
fn bare_numbers_and_markers_are_read_as_job_040_says() {
    covers!("JOB-262");
    for (text, value) in [
        ("42", Value::Integer(42)),
        ("-0", Value::Integer(0)),
        ("9223372036854775807", Value::Integer(i64::MAX)),
        ("42.0", Value::Double(42.0)),
        ("1e3", Value::Double(1000.0)),
        (
            "9.007199254740992E15",
            Value::Double(9_007_199_254_740_992.0),
        ),
        ("1e-400", Value::Double(0.0)),
        (r#"{"$double":42.5}"#, Value::Double(42.5)),
        (r#"{"$double":"-0"}"#, Value::Double(-0.0)),
        (r#"{"$int":"42"}"#, Value::Integer(42)),
        (r#"{"$int":"-0"}"#, Value::Integer(0)),
        (
            r#"{"$timestamp":"2026-12-19T10:15:30.123456789Z"}"#,
            Value::Timestamp(time("2026-12-19T10:15:30.123456Z")),
        ),
        (r#"{"$map":{}}"#, Value::Map(Map::new())),
        (
            r#"{"$map":{"a":{"$int":"1"}}}"#,
            Value::Map(map(vec![("a", Value::Integer(1))])),
        ),
        (r#"{"$vector":[]}"#, Value::Vector(vec![])),
        (
            r#"{"$geopoint":{"longitude":2,"latitude":{"$double":"NaN"}}}"#,
            Value::GeoPoint(GeoPoint {
                latitude: f64::NAN,
                longitude: 2.0,
            }),
        ),
    ] {
        assert_eq!(read(text), Ok(value), "{text}");
    }
    for (text, rule, place) in [
        ("9223372036854775808", DecodeRule::IntegerOutOfRange, ""),
        ("1e400", DecodeRule::DoubleOutOfRange, ""),
        (
            r#"{"$int":"9223372036854775808"}"#,
            DecodeRule::IntegerOutOfRange,
            "$[\"$int\"]",
        ),
        (r#"{"$int":42}"#, DecodeRule::IntInvalid, "$[\"$int\"]"),
        (r#"{"$int":"+1"}"#, DecodeRule::IntInvalid, "$[\"$int\"]"),
        (r#"{"$int":"1.0"}"#, DecodeRule::IntInvalid, "$[\"$int\"]"),
        (
            r#"{"$double":"nan"}"#,
            DecodeRule::DoubleInvalid,
            "$[\"$double\"]",
        ),
        (
            r#"{"$double":1e999}"#,
            DecodeRule::DoubleOutOfRange,
            "$[\"$double\"]",
        ),
        (
            r#"{"$timestamp":"2026-12-19T10:15:30+01:00"}"#,
            DecodeRule::TimestampInvalid,
            "$[\"$timestamp\"]",
        ),
        (
            r#"{"$timestamp":"0000-12-19T10:15:30Z"}"#,
            DecodeRule::TimestampOutOfRange,
            "$[\"$timestamp\"]",
        ),
        (
            r#"{"$geopoint":{"latitude":1}}"#,
            DecodeRule::GeoPointInvalid,
            "$[\"$geopoint\"]",
        ),
        (
            r#"{"$geopoint":{"latitude":1,"longitude":"2"}}"#,
            DecodeRule::GeoPointInvalid,
            "$[\"$geopoint\"].longitude",
        ),
        (
            r#"{"$reference":"users"}"#,
            DecodeRule::ReferenceInvalid,
            "$[\"$reference\"]",
        ),
        (
            r#"{"$reference":{"database":"x","path":"a/b"}}"#,
            DecodeRule::ReferenceInvalid,
            "$[\"$reference\"]",
        ),
        (
            r#"{"$bytes":"aGk"}"#,
            DecodeRule::BytesInvalid,
            "$[\"$bytes\"]",
        ),
        (
            r#"{"$vector":[1,"a"]}"#,
            DecodeRule::VectorInvalid,
            "$[\"$vector\"][1]",
        ),
        (r#"{"$map":[]}"#, DecodeRule::MapInvalid, "$[\"$map\"]"),
        (
            r#"{"$other":1}"#,
            DecodeRule::UnknownMarker,
            "$[\"$other\"]",
        ),
        (r#"{"$int":"1","a":2}"#, DecodeRule::MarkerAmongMembers, ""),
        (
            r#"{"a":[{"b":{"$x":0}}]}"#,
            DecodeRule::UnknownMarker,
            "$.a[0].b[\"$x\"]",
        ),
        (
            r#"{"a b":{"$int":1}}"#,
            DecodeRule::IntInvalid,
            "$[\"a b\"][\"$int\"]",
        ),
    ] {
        let (found, steps) = rule_of(text);
        assert_eq!(found, rule, "{text}");
        let wanted = if place.is_empty() { "$" } else { place };
        assert_eq!(format_json_path(&steps), wanted, "{text}");
    }
}

/// A decode failure names its rule and the depth of its place; the error carries no name and
/// no value of the document (SEC-091).
#[test]
fn a_decode_failure_names_the_rule_and_place_never_the_value() {
    covers!("SEC-091", "JOB-262");
    let failure = read(r#"{"held-secret": [{"$int": "7001.5"}]}"#).unwrap_err();
    let FileError::Decode { error, line } = &failure else {
        panic!("{failure:?}")
    };
    assert_eq!(*line, 1);
    assert_eq!(
        format_json_path(&error.path()),
        "$[\"held-secret\"][0][\"$int\"]"
    );
    let shown = format!("{failure:?} {} {:?}", failure.to_error(), error.path());
    for hidden in ["held", "secret", "7001"] {
        assert!(!shown.contains(hidden), "{shown}");
    }
    let error = failure.to_error();
    assert_eq!(error.code().as_str(), "typed_json.invalid");
    assert_eq!(error.category(), Category::InvalidInput);
    assert_eq!(
        error.fact("rule").and_then(|fact| fact.as_text()),
        Some("int_invalid")
    );
    assert_eq!(error.fact("depth"), Some(FactValue::Unsigned(3)));
    let not_json = read("{\n  \"a\": tru }").unwrap_err().to_error();
    assert_eq!(not_json.code().as_str(), "typed_json.not_json");
    assert_eq!(not_json.fact("line"), Some(FactValue::Unsigned(2)));
}

fn document() -> Document {
    Document {
        path: path("orders/8HqT"),
        fields: map(vec![
            ("status", Value::String("paid".to_owned())),
            ("total", Value::Double(42.5)),
        ]),
        create_time: Some(time("2026-12-01T09:00:00Z")),
        update_time: Some(time("2026-12-18T16:20:11.512Z")),
    }
}

#[test]
fn a_document_is_an_envelope() {
    covers!("JOB-041");
    let text = write_document(&document(), &this(), Style::Compact);
    assert_eq!(
        text,
        r#"{"path":"orders/8HqT","createTime":"2026-12-01T09:00:00.000000Z","updateTime":"2026-12-18T16:20:11.512000Z","data":{"status":"paid","total":42.5}}"#
    );
    // Copied without a header, it is read as the current version.
    assert_eq!(
        read_document(text.as_bytes(), LIMITS, &this()),
        Ok(document())
    );
    let unwritten = Document {
        create_time: None,
        update_time: None,
        fields: map(vec![("$a", Value::Null)]),
        ..document()
    };
    let text = write_document(&unwritten, &this(), Style::Compact);
    assert_eq!(
        text,
        r#"{"path":"orders/8HqT","data":{"$map":{"$a":null}}}"#
    );
    assert_eq!(
        read_document(text.as_bytes(), LIMITS, &this()),
        Ok(unwritten)
    );
    for (text, rule) in [
        (r#"{"data":{}}"#, DecodeRule::EnvelopeInvalid),
        (r#"{"path":"a/b"}"#, DecodeRule::EnvelopeInvalid),
        (
            r#"{"path":"a/b","data":{},"extra":1}"#,
            DecodeRule::EnvelopeInvalid,
        ),
        (r#"{"path":"a","data":{}}"#, DecodeRule::PathInvalid),
        (r#"{"path":"a/b","data":[]}"#, DecodeRule::DataInvalid),
        (
            r#"{"path":"a/b","data":{},"createTime":"x"}"#,
            DecodeRule::TimeInvalid,
        ),
        ("[]", DecodeRule::EnvelopeInvalid),
    ] {
        match read_document(text.as_bytes(), LIMITS, &this()) {
            Err(FileError::Decode { error, .. }) => assert_eq!(error.rule(), rule, "{text}"),
            other => panic!("{text}: {other:?}"),
        }
    }
}

/// JOB-041: every file carries `firecraft`, `formatVersion` and `service`; a newer version is
/// refused before its documents are read; the optional members are kept.
#[test]
fn a_file_carries_its_header_and_a_newer_version_is_refused() {
    covers!("JOB-041");
    let header = Header {
        format_version: FORMAT_VERSION,
        exported_at: Some(time("2026-12-19T10:15:30Z")),
        read_time: Some(time("2026-12-19T10:15:00Z")),
        scope: Some(Scope {
            collections: vec!["orders".to_owned()],
            subcollections: true,
        }),
    };
    let file = TypedJsonFile {
        header: header.clone(),
        documents: vec![document()],
    };
    for style in [Style::Compact, Style::Indented] {
        let text = write_file(&file, &this(), style);
        assert!(
            text.starts_with(
                "{\"firecraft\":\"export\",\"formatVersion\":1,\"service\":\"firestore\""
            ) || style == Style::Indented
        );
        assert_eq!(
            read_file(text.as_bytes(), LIMITS, &this()),
            Ok(file.clone())
        );
    }
    // The least header: a file of one document, as the document editor saves it.
    let least = br#"{"firecraft":"export","formatVersion":1,"service":"firestore","documents":[{"path":"a/b","data":{}}],"futureMember":true}"#;
    let read_back = read_file(least, LIMITS, &this()).unwrap();
    assert_eq!(read_back.header, Header::default());
    assert_eq!(read_back.documents.len(), 1);
    // A newer version is refused with a clear error, whatever its documents hold.
    let newer = br#"{"firecraft":"export","formatVersion":2,"service":"anything","documents":7}"#;
    assert_eq!(
        read_file(newer, LIMITS, &this()),
        Err(FileError::NewerVersion { found: 2 })
    );
    let error = FileError::NewerVersion { found: 2 }.to_error();
    assert_eq!(error.code().as_str(), "typed_json.version_newer");
    assert_eq!(error.category(), Category::Unsupported);
    assert_eq!(error.fact("found"), Some(FactValue::Unsigned(2)));
    assert_eq!(error.fact("supported"), Some(FactValue::Unsigned(1)));
    for (text, rule) in [
        (&br#"{"formatVersion":1,"service":"firestore","documents":[]}"#[..], DecodeRule::NotExport),
        (br#"{"firecraft":"settings","formatVersion":1,"service":"firestore","documents":[]}"#, DecodeRule::NotExport),
        (br#"{"firecraft":"export","service":"firestore","documents":[]}"#, DecodeRule::VersionInvalid),
        (br#"{"firecraft":"export","formatVersion":0,"service":"firestore","documents":[]}"#, DecodeRule::VersionInvalid),
        (br#"{"firecraft":"export","formatVersion":1.0,"service":"firestore","documents":[]}"#, DecodeRule::VersionInvalid),
        (br#"{"firecraft":"export","formatVersion":1,"service":"auth","documents":[]}"#, DecodeRule::ServiceUnknown),
        (br#"{"firecraft":"export","formatVersion":1,"service":"firestore"}"#, DecodeRule::DocumentsInvalid),
        (br#"{"firecraft":"export","formatVersion":1,"service":"firestore","documents":[],"readTime":"x"}"#, DecodeRule::HeaderInvalid),
        (br#"{"firecraft":"export","formatVersion":1,"service":"firestore","documents":[],"scope":{}}"#, DecodeRule::HeaderInvalid),
        (b"[]", DecodeRule::HeaderInvalid),
    ] {
        match read_file(text, LIMITS, &this()) {
            Err(FileError::Decode { error, .. }) => {
                assert_eq!(error.rule(), rule, "{}", String::from_utf8_lossy(text));
            }
            other => panic!("{}: {other:?}", String::from_utf8_lossy(text)),
        }
    }
    let too_large = read_file(&[b' '; 2_000_000], LIMITS, &this()).unwrap_err();
    assert_eq!(too_large.to_error().code().as_str(), "typed_json.too_large");
}

#[test]
fn typed_json_lines_begin_with_the_header_line() {
    covers!("JOB-041");
    let header = Header::default();
    let documents = vec![
        document(),
        Document {
            path: path("orders/x"),
            ..document()
        },
    ];
    let text = write_lines(&header, &documents, &this());
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines[0],
        r#"{"firecraft":"export","formatVersion":1,"service":"firestore"}"#
    );
    assert_eq!(
        read_lines(text.as_bytes(), LIMITS, &this()),
        Ok((header.clone(), documents.clone()))
    );
    let crlf = text.replace('\n', "\r\n");
    assert_eq!(
        read_lines(crlf.as_bytes(), LIMITS, &this()),
        Ok((header, documents))
    );
    let newer = "{\"firecraft\":\"export\",\"formatVersion\":3,\"service\":\"firestore\"}\n{}\n";
    assert_eq!(
        read_lines(newer.as_bytes(), LIMITS, &this()),
        Err(FileError::NewerVersion { found: 3 })
    );
    let broken = format!("{}\n{}\n{{\"path\": 1}}\n", lines[0], lines[1]);
    match read_lines(broken.as_bytes(), LIMITS, &this()) {
        Err(FileError::Decode { line, error }) => {
            assert_eq!(line, 3);
            assert_eq!(error.rule(), DecodeRule::EnvelopeInvalid);
        }
        other => panic!("{other:?}"),
    }
    let not_json = format!("{}\n  x\n", lines[0]);
    assert_eq!(
        read_lines(not_json.as_bytes(), LIMITS, &this()),
        Err(FileError::Read(json::ReadError::NotJson(json::Location {
            line: 2,
            column: 3
        })))
    );
    assert!(read_lines(b"", LIMITS, &this()).is_err());
}

/// JOB-044: the nearest JSON form, no markers.
#[test]
fn plain_json_writes_the_nearest_json_form() {
    covers!("JOB-044");
    let plain = |value: Value| plain_text(&value, &this(), Style::Compact);
    for (value, text) in [
        (Value::Null, "null"),
        (Value::Boolean(false), "false"),
        (Value::Integer(9_007_199_254_740_991), "9007199254740991"),
        (
            Value::Integer(9_007_199_254_740_992),
            "\"9007199254740992\"",
        ),
        (
            Value::Integer(-9_007_199_254_740_992),
            "\"-9007199254740992\"",
        ),
        (Value::Double(42.0), "42"),
        (Value::Double(0.5), "0.5"),
        (Value::Double(-0.0), "\"-0\""),
        (Value::Double(f64::NAN), "\"NaN\""),
        (Value::Double(f64::INFINITY), "\"Infinity\""),
        (Value::Double(f64::NEG_INFINITY), "\"-Infinity\""),
        (
            Value::Timestamp(time("2026-12-19T10:15:30.12Z")),
            "\"2026-12-19T10:15:30.120000Z\"",
        ),
        (Value::Bytes(vec![0xfb, 0xff]), "\"+/8=\""),
        (Value::Bytes(vec![]), "\"\""),
        (
            Value::Reference(Reference {
                database: this(),
                path: path("users/abc"),
            }),
            "\"users/abc\"",
        ),
        (
            Value::Reference(Reference {
                database: other(),
                path: path("users/abc"),
            }),
            "\"projects/demo-project/databases/other-db/documents/users/abc\"",
        ),
        (
            Value::GeoPoint(GeoPoint {
                latitude: 37.42,
                longitude: -122.08,
            }),
            r#"{"latitude":37.42,"longitude":-122.08}"#,
        ),
        (Value::Vector(vec![0.1, 1.0]), "[0.1,1]"),
        (
            Value::Map(map(vec![
                ("$int", Value::Integer(1)),
                ("a", Value::Array(vec![])),
            ])),
            r#"{"$int":1,"a":[]}"#,
        ),
    ] {
        assert_eq!(plain(value.clone()), text, "{value:?}");
    }
    assert_eq!(
        json::write(&plain_fields(&document().fields, &this()), Style::Compact),
        r#"{"status":"paid","total":42.5}"#
    );
}

#[test]
fn the_canonical_form_follows_rfc_8785_and_job_262() {
    covers!("JOB-262");
    let value = Value::Map(map(vec![
        ("\u{ff61}", Value::Integer(1)),
        (
            "\u{1f600}",
            Value::Timestamp(time("2026-12-19T10:15:30.12Z")),
        ),
        ("b", Value::Bytes(vec![1])),
        ("a", Value::Double(1e21)),
        ("$m", Value::Double(-0.0)),
    ]));
    assert_eq!(
        canonical_value(&value, &this()),
        "{\"$map\":{\"$m\":{\"$double\":\"-0\"},\"a\":{\"$double\":1e+21},\"b\":{\"$bytes\":\"AQ==\"},\"\u{1f600}\":{\"$timestamp\":\"2026-12-19T10:15:30.120000Z\"},\"\u{ff61}\":1}}"
    );
    assert_eq!(
        canonical_value(&Value::Integer(9_007_199_254_740_993), &this()),
        r#"{"$int":"9007199254740993"}"#
    );
    assert_eq!(canonical_value(&Value::Double(5e-324), &this()), "5e-324");
    assert_eq!(
        canonical_value(&Value::Double(1.797_693_134_862_315_7e308), &this()),
        r#"{"$double":1.7976931348623157e+308}"#
    );
    assert_eq!(canonical_value(&Value::Double(1e-7), &this()), "1e-7");
    // A document's canonical form is its envelope without its two times.
    assert_eq!(
        canonical_document(&document(), &this()),
        r#"{"data":{"status":"paid","total":42.5},"path":"orders/8HqT"}"#
    );
    let later = Document {
        update_time: Some(time("2027-01-01T00:00:00Z")),
        ..document()
    };
    assert_eq!(
        canonical_document(&later, &this()),
        canonical_document(&document(), &this())
    );
    // −0.0 and +0.0 differ in the canonical form, and not under hash rule 1.
    let negative = Value::Array(vec![Value::Double(-0.0), Value::Vector(vec![-0.0])]);
    let positive = Value::Array(vec![Value::Double(0.0), Value::Vector(vec![0.0])]);
    assert_ne!(
        canonical_value(&negative, &this()),
        canonical_value(&positive, &this())
    );
    assert_eq!(
        HashRule::One.value_bytes(&negative, &this()),
        HashRule::One.value_bytes(&positive, &this())
    );
    assert_eq!(
        HashRule::One.value_bytes(&positive, &this()),
        canonical_value(&positive, &this()).into_bytes()
    );
    let with_zero = |zero: f64| Document {
        fields: map(vec![("z", Value::Double(zero))]),
        ..document()
    };
    assert_eq!(
        HashRule::One.document_bytes(&with_zero(-0.0), &this()),
        HashRule::One.document_bytes(&with_zero(0.0), &this())
    );
}

#[test]
fn a_hash_rule_is_named_by_its_number_and_an_unknown_one_is_reported() {
    covers!("JOB-262");
    assert_eq!(HashRule::CURRENT, HashRule::One);
    assert_eq!(HashRule::One.number(), 1);
    assert_eq!(HashRule::from_number(1), Ok(HashRule::One));
    for unknown in [0, 2, u64::MAX] {
        let error = HashRule::from_number(unknown).unwrap_err();
        assert_eq!(error.code().as_str(), "activity.undo_rule_unknown");
        assert_eq!(error.category(), Category::Unsupported);
        assert_eq!(error.fact("rule"), Some(FactValue::Unsigned(unknown)));
        assert_eq!(error.fact("newest"), Some(FactValue::Unsigned(1)));
    }
}

/// RFC 4648's test vectors, padding, the refusal of any other text, and the URL-safe alphabet
/// Firestore accepts on input (KC-483).
#[test]
fn base64_is_standard_with_padding() {
    covers!("JOB-044", "JOB-262");
    for (bytes, text) in [
        (&b""[..], ""),
        (b"f", "Zg=="),
        (b"fo", "Zm8="),
        (b"foo", "Zm9v"),
        (b"foob", "Zm9vYg=="),
        (b"fooba", "Zm9vYmE="),
        (b"foobar", "Zm9vYmFy"),
        (&[0xfb, 0xff, 0xbf], "+/+/"),
    ] {
        assert_eq!(base64::encode(bytes), text);
        assert_eq!(base64::decode(text).as_deref(), Some(bytes));
    }
    for refused in [
        "Zg", "Zg=", "Zh==", "Zm9=", "Z===", "=Zg=", "Zg==Zg==", "Zm9v\n", "-_-_", "Zm 9",
    ] {
        assert_eq!(base64::decode(refused), None, "{refused}");
    }
    assert_eq!(
        base64::decode_standard_or_url_safe("-_-_").as_deref(),
        Some(&[0xfb, 0xff, 0xbf][..])
    );
    assert_eq!(
        base64::decode_standard_or_url_safe("+/+/").as_deref(),
        Some(&[0xfb, 0xff, 0xbf][..])
    );
    assert_eq!(base64::decode_standard_or_url_safe("+_+_"), None);
}

/// FS-085: each type's editor text reads back to the same value.
#[test]
fn each_editor_text_reads_back_to_its_value() {
    covers!("FS-085", "FS-082");
    assert_eq!(format_boolean(true), "true");
    assert_eq!(parse_boolean("false"), Ok(false));
    assert_eq!(
        parse_boolean("True"),
        Err(TextError::Malformed(Kind::Boolean))
    );

    for value in [0, -1, i64::MIN, i64::MAX, 9_007_199_254_740_993] {
        assert_eq!(parse_integer(&format_integer(value)), Ok(value));
    }
    assert_eq!(
        parse_integer("9223372036854775808"),
        Err(TextError::OutOfRange(RangeRule::Integer))
    );
    assert_eq!(
        parse_integer("-9223372036854775809"),
        Err(TextError::OutOfRange(RangeRule::Integer))
    );
    for malformed in ["", "-", "+1", "1.0", " 1", "1e3", "0x1"] {
        assert_eq!(
            parse_integer(malformed),
            Err(TextError::Malformed(Kind::Integer)),
            "{malformed}"
        );
    }

    for (value, text) in [
        (42.0, "42"),
        (0.1, "0.1"),
        (-0.0, "-0"),
        (0.0, "0"),
        (1e21, "1e+21"),
        (5e-324, "5e-324"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
    ] {
        assert_eq!(format_double(value), text);
        assert_eq!(
            parse_double(text).map(f64::to_bits),
            Ok(value.to_bits()),
            "{text}"
        );
    }
    assert_eq!(format_double(f64::NAN), "NaN");
    assert!(parse_double("NaN").unwrap().is_nan());
    // Typing 42 into a double keeps a double (FS-082).
    assert_eq!(parse_double("42"), Ok(42.0));
    for malformed in ["", "nan", "inf", "1e400", ".5", "+1", "1,5"] {
        assert_eq!(
            parse_double(malformed),
            Err(TextError::Malformed(Kind::Double)),
            "{malformed}"
        );
    }

    let moment = time("2026-12-19T10:15:30.123456Z");
    assert_eq!(format_timestamp(moment), "2026-12-19T10:15:30.123456Z");
    assert_eq!(
        parse_timestamp("2026-12-19T11:15:30.123456+01:00"),
        Ok(moment)
    );
    assert_eq!(
        parse_timestamp("2026-12-19T10:15:30.123456000Z"),
        Ok(moment)
    );
    assert_eq!(
        parse_timestamp("2026-12-19T10:15:30.1234567Z"),
        Err(TextError::Malformed(Kind::Timestamp))
    );
    assert_eq!(
        parse_timestamp("0000-01-01T00:00:00Z"),
        Err(TextError::OutOfRange(RangeRule::Timestamp))
    );
    assert_eq!(
        parse_timestamp(&format_timestamp(Timestamp::MAX)),
        Ok(Timestamp::MAX)
    );

    let here = Reference {
        database: this(),
        path: path("users/abc"),
    };
    let there = Reference {
        database: other(),
        path: path("users/abc"),
    };
    let elsewhere = Reference {
        database: DatabaseName::new("demo-other", "(default)").unwrap(),
        path: path("users/abc"),
    };
    assert_eq!(format_reference(&here, &this()), "users/abc");
    assert_eq!(format_reference(&there, &this()), "other-db/users/abc");
    assert_eq!(
        format_reference(&elsewhere, &this()),
        "projects/demo-other/databases/(default)/documents/users/abc"
    );
    for reference in [&here, &there, &elsewhere] {
        assert_eq!(
            parse_reference(&format_reference(reference, &this()), &this()).as_ref(),
            Ok(reference)
        );
    }
    for malformed in [
        "",
        "users",
        "users/__x__",
        "Bad_Db/users/abc",
        "users//abc",
        "projects/p",
    ] {
        assert_eq!(
            parse_reference(malformed, &this()),
            Err(TextError::Malformed(Kind::Reference)),
            "{malformed}"
        );
    }

    let point = GeoPoint {
        latitude: 37.42,
        longitude: -122.08,
    };
    assert_eq!(format_geopoint(point), "37.42, -122.08");
    assert_eq!(parse_geopoint("37.42, -122.08"), Ok(point));
    assert_eq!(parse_geopoint("37.42,-122.08"), Ok(point));
    assert_eq!(
        parse_geopoint("90.5, 0"),
        Err(TextError::OutOfRange(RangeRule::Latitude))
    );
    assert_eq!(
        parse_geopoint("0, 180.5"),
        Err(TextError::OutOfRange(RangeRule::Longitude))
    );
    assert_eq!(
        parse_geopoint("1 2"),
        Err(TextError::Malformed(Kind::GeoPoint))
    );

    assert_eq!(format_bytes(b"hi"), "aGk=");
    assert_eq!(parse_bytes("aGk="), Ok(b"hi".to_vec()));
    assert_eq!(format_bytes_hex(&[0, 0xab]), "00ab");
    assert_eq!(parse_bytes_hex("00AB"), Ok(vec![0, 0xab]));
    assert_eq!(parse_bytes_hex("0"), Err(TextError::Malformed(Kind::Bytes)));
    assert_eq!(
        parse_bytes_hex("+1"),
        Err(TextError::Malformed(Kind::Bytes))
    );

    let error = TextError::Malformed(Kind::Integer).to_error();
    assert_eq!(error.code().as_str(), "firestore.value_text_invalid");
    assert_eq!(
        error.fact("type").and_then(|fact| fact.as_text()),
        Some("Integer")
    );
    assert_eq!(
        TextError::OutOfRange(RangeRule::Integer)
            .to_error()
            .code()
            .as_str(),
        "firestore.value_out_of_range"
    );
}

/// Deep nesting reads back, up to the limit the caller gives the reader.
#[test]
fn deep_nesting_reads_back_within_the_readers_limit() {
    covers!("JOB-262");
    let mut value = Value::Null;
    for level in 0..40 {
        value = if level % 2 == 0 {
            Value::Array(vec![value])
        } else {
            Value::Map(map(vec![("$k", value)]))
        };
    }
    let text = typed(&value);
    let deep = Limits {
        max_bytes: 1 << 20,
        max_depth: 128,
    };
    assert_eq!(read_value(text.as_bytes(), deep, &this()), Ok(value));
    assert!(matches!(
        read_value(
            text.as_bytes(),
            Limits {
                max_bytes: 1 << 20,
                max_depth: 10
            },
            &this()
        ),
        Err(FileError::Read(json::ReadError::TooDeep(_)))
    ));
}
