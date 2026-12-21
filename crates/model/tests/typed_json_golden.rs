//! The golden texts of QA-062 for Typed JSON: one document that holds every value type, as a
//! Typed JSON file of one envelope, its canonical form (JOB-262) and its plain JSON (JOB-044).
//! A change to one of these files changes a format users keep, and is called out as such.

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, GeoPoint, Map, Reference, Timestamp, Value,
};
use firecraft_model::json::{Limits, Style};
use firecraft_model::typed_json::{
    HashRule, Header, TypedJsonFile, canonical_document, plain_fields, read_file, write_file,
};
use firecraft_testkit::covers;

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn time(text: &str) -> Timestamp {
    Timestamp::parse_rfc3339(text).unwrap()
}

fn path(text: &str) -> DocumentPath {
    DocumentPath::from_text(text).unwrap()
}

/// One document with every type of KC-035 and the vector, and the special cases of each.
fn every_type() -> Document {
    let fields: Map = [
        ("null", Value::Null),
        ("boolean", Value::Boolean(true)),
        ("integer", Value::Integer(42)),
        ("integerLarge", Value::Integer(9_223_372_036_854_775_807)),
        ("integerNegative", Value::Integer(-9_007_199_254_740_993)),
        ("double", Value::Double(42.5)),
        ("doubleWhole", Value::Double(42.0)),
        ("doubleSmall", Value::Double(1e-7)),
        ("doubleLarge", Value::Double(1e21)),
        ("doubleNegativeZero", Value::Double(-0.0)),
        ("doubleNaN", Value::Double(f64::NAN)),
        ("doubleInfinity", Value::Double(f64::INFINITY)),
        ("doubleNegativeInfinity", Value::Double(f64::NEG_INFINITY)),
        (
            "timestamp",
            Value::Timestamp(time("2026-12-19T10:15:30.123456Z")),
        ),
        (
            "string",
            Value::String("Grüße \"quoted\" \\ \u{1}\n\u{1f600}".to_owned()),
        ),
        ("bytes", Value::Bytes(vec![0, 1, 2, 0xfb, 0xff])),
        (
            "reference",
            Value::Reference(Reference {
                database: this(),
                path: path("users/abc"),
            }),
        ),
        (
            "referenceOther",
            Value::Reference(Reference {
                database: DatabaseName::new("demo-project", "other-db").unwrap(),
                path: path("users/abc"),
            }),
        ),
        (
            "geopoint",
            Value::GeoPoint(GeoPoint {
                latitude: 37.42,
                longitude: -122.08,
            }),
        ),
        ("vector", Value::Vector(vec![0.1, 0.2, 1.0])),
        (
            "array",
            Value::Array(vec![
                Value::Integer(1),
                Value::String("two".to_owned()),
                Value::Null,
            ]),
        ),
        (
            "map",
            Value::Map(
                [
                    ("nested".to_owned(), Value::Boolean(false)),
                    ("\u{ff61}".to_owned(), Value::Integer(1)),
                    ("\u{1f600}".to_owned(), Value::Integer(2)),
                ]
                .into_iter()
                .collect(),
            ),
        ),
        (
            "mapWithDollar",
            Value::Map(
                [(
                    "$int".to_owned(),
                    Value::String("not an integer".to_owned()),
                )]
                .into_iter()
                .collect(),
            ),
        ),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    Document {
        path: path("orders/8HqT"),
        fields,
        create_time: Some(time("2026-12-01T09:00:00Z")),
        update_time: Some(time("2026-12-18T16:20:11.512Z")),
    }
}

/// `actual` against the golden file's text, which ends with one line feed.
fn assert_golden(actual: &str, golden: &str, name: &str) {
    assert_eq!(
        format!("{actual}\n"),
        golden,
        "the golden text {name} differs; the text written now is:\n{actual}"
    );
}

#[test]
fn the_typed_json_of_a_document_of_every_type_is_pinned() {
    covers!("QA-062", "JOB-041");
    let file = TypedJsonFile {
        header: Header {
            exported_at: Some(time("2026-12-19T10:15:30Z")),
            ..Header::default()
        },
        documents: vec![every_type()],
    };
    let text = write_file(&file, &this(), Style::Indented);
    assert_golden(
        &text,
        include_str!("golden/every-type.typed.json"),
        "every-type.typed.json",
    );
    let limits = Limits {
        max_bytes: 1 << 20,
        max_depth: 32,
    };
    assert_eq!(read_file(text.as_bytes(), limits, &this()), Ok(file));
}

#[test]
fn the_canonical_form_of_a_document_of_every_type_is_pinned() {
    covers!("QA-062", "JOB-262");
    let text = canonical_document(&every_type(), &this());
    assert_golden(
        &text,
        include_str!("golden/every-type.canonical.json"),
        "every-type.canonical.json",
    );
    // Hash rule 1 differs from it only where a −0.0 was.
    let hashed = String::from_utf8(HashRule::One.document_bytes(&every_type(), &this())).unwrap();
    assert_eq!(
        hashed,
        text.replace(r#"{"$double":"-0"}"#, r#"{"$double":0}"#)
    );
}

#[test]
fn the_plain_json_of_a_document_of_every_type_is_pinned() {
    covers!("QA-062", "JOB-044");
    let text = firecraft_model::json::write(
        &plain_fields(&every_type().fields, &this()),
        Style::Indented,
    );
    assert_golden(
        &text,
        include_str!("golden/every-type.plain.json"),
        "every-type.plain.json",
    );
}
