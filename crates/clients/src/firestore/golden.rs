//! The golden files of QA-062: every request form the client sends and the wire form of a
//! document holding every type, compared byte for byte with the files under
//! `crates/clients/tests/golden/firestore/`. A request is written as its method and URL on one
//! line, then its body, if any, as sent; the document is written indented.

use firecraft_model::firestore::{
    DatabaseName, DocumentPath, FieldPath, GeoPoint, Map, Reference, Timestamp, Value,
};
use firecraft_model::json::{self, Style};
use firecraft_ports::HttpRequest;
use firecraft_testkit::covers;

use super::support::{collection, document, emulator, google, project};
use super::{
    Destination, PageToken, Precondition, Write, batch_get_request, commit_request,
    list_collection_ids_request, list_databases_request, list_with_missing_request, wire,
};

fn page_size(size: u32) -> std::num::NonZeroU32 {
    std::num::NonZeroU32::new(size).unwrap()
}

fn time(text: &str) -> Timestamp {
    Timestamp::parse_rfc3339(text).unwrap()
}

/// The method and URL on one line, then the body as sent, then a line end.
fn written(request: &HttpRequest) -> String {
    let mut text = format!("{} {}\n", request.method().as_str(), request.url().as_str());
    if !request.body().is_empty() {
        text.push_str(std::str::from_utf8(request.body()).unwrap());
        text.push('\n');
    }
    text
}

/// A map holding every type of value once, an array and a map of them included.
fn every_type() -> Map {
    let mut map = Map::new();
    map.insert("null", Value::Null);
    map.insert("boolean", Value::Boolean(true));
    map.insert("integer", Value::Integer(-9_007_199_254_740_993));
    map.insert("double", Value::Double(0.1));
    map.insert("negativeZero", Value::Double(-0.0));
    map.insert("notANumber", Value::Double(f64::NAN));
    map.insert("infinity", Value::Double(f64::INFINITY));
    map.insert("large", Value::Double(1e21));
    map.insert(
        "timestamp",
        Value::Timestamp(time("2026-12-19T10:15:30.123456Z")),
    );
    map.insert(
        "string",
        Value::String("text with \"quotes\" and é".to_owned()),
    );
    map.insert("bytes", Value::Bytes(vec![0x00, 0xfb, 0xff]));
    map.insert(
        "reference",
        Value::Reference(Reference {
            database: DatabaseName::new("demo-project", "(default)").unwrap(),
            path: document("users/per%cent"),
        }),
    );
    map.insert(
        "geoPoint",
        Value::GeoPoint(GeoPoint {
            latitude: 51.5,
            longitude: -0.25,
        }),
    );
    map.insert("vector", Value::Vector(vec![1.0, -0.5]));
    map.insert("emptyArray", Value::Array(Vec::new()));
    map.insert("emptyMap", Value::Map(Map::new()));
    let mut inner = Map::new();
    inner.insert("a.b", Value::Integer(1));
    map.insert(
        "array",
        Value::Array(vec![
            Value::Integer(1),
            Value::String("two".to_owned()),
            Value::Map(inner),
        ]),
    );
    map
}

/// The request forms, each with its file and the text the file holds.
fn cases() -> Vec<(&'static str, String, &'static [u8])> {
    let mut cases = Vec::new();
    let mut add = |file: &'static str, request: HttpRequest, expected: &'static [u8]| {
        cases.push((file, written(&request), expected));
    };
    add(
        "list_databases.txt",
        list_databases_request(&project(), &Destination::Google).unwrap(),
        include_bytes!("../../tests/golden/firestore/list_databases.txt"),
    );
    add(
        "list_collection_ids_root.txt",
        list_collection_ids_request(&google(), None, page_size(100), None).unwrap(),
        include_bytes!("../../tests/golden/firestore/list_collection_ids_root.txt"),
    );
    add(
        "list_collection_ids_under_document.txt",
        list_collection_ids_request(
            &emulator(),
            Some(&document("users/a b/posts/#1")),
            page_size(1),
            Some(&PageToken::new("token+/=".to_owned())),
        )
        .unwrap(),
        include_bytes!("../../tests/golden/firestore/list_collection_ids_under_document.txt"),
    );
    add(
        "list_with_missing.txt",
        list_with_missing_request(
            &google(),
            &collection("users/a/posts"),
            page_size(300),
            Some(&PageToken::new("token+/=".to_owned())),
        )
        .unwrap(),
        include_bytes!("../../tests/golden/firestore/list_with_missing.txt"),
    );
    let paths: Vec<DocumentPath> = ["users/a", "users/per%cent", "users/a"]
        .into_iter()
        .map(document)
        .collect();
    add(
        "batch_get.txt",
        batch_get_request(&google(), &paths, None).unwrap(),
        include_bytes!("../../tests/golden/firestore/batch_get.txt"),
    );
    add(
        "batch_get_read_time.txt",
        batch_get_request(&emulator(), &paths, Some(time("2026-12-19T10:15:30.5Z"))).unwrap(),
        include_bytes!("../../tests/golden/firestore/batch_get_read_time.txt"),
    );
    let mask = vec![
        FieldPath::of("string").unwrap(),
        FieldPath::new(vec!["array".to_owned(), "a.b".to_owned()]).unwrap(),
    ];
    let writes = [
        Write::Update {
            path: document("users/every"),
            fields: every_type(),
            mask: None,
            precondition: Precondition::None,
        },
        Write::Update {
            path: document("users/masked"),
            // The one field kept; `array.`a.b`` is in the mask and not in the fields, so it
            // is deleted.
            fields: std::iter::once(("string".to_owned(), Value::String("kept".to_owned())))
                .collect(),
            mask: Some(mask),
            precondition: Precondition::UpdateTime(time("2026-12-19T10:15:30.123456Z")),
        },
        Write::Update {
            path: document("users/new"),
            fields: Map::new(),
            mask: None,
            precondition: Precondition::Missing,
        },
        Write::Update {
            path: document("users/old"),
            fields: Map::new(),
            mask: Some(Vec::new()),
            precondition: Precondition::Exists,
        },
        Write::Delete {
            path: document("users/gone"),
            precondition: Precondition::None,
        },
        Write::Delete {
            path: document("users/there"),
            precondition: Precondition::Exists,
        },
        Write::Delete {
            path: document("users/seen"),
            precondition: Precondition::UpdateTime(time("2026-12-19T10:15:30Z")),
        },
    ];
    add(
        "commit.txt",
        commit_request(&google(), &writes).unwrap(),
        include_bytes!("../../tests/golden/firestore/commit.txt"),
    );
    cases
}

#[test]
fn every_request_form_is_sent_byte_for_byte_as_its_golden_file_holds() {
    covers!("QA-062", "FS-306");
    let cases = cases();
    assert_eq!(cases.len(), 7);
    for (file, actual, expected) in cases {
        assert_eq!(
            actual.as_bytes(),
            expected,
            "{file} differs; the request is now:\n{actual}"
        );
    }
}

#[test]
fn every_type_is_written_byte_for_byte_as_its_golden_file_holds() {
    covers!("QA-062", "FS-025");
    let mut text = json::write(&wire::write_fields(&every_type()), Style::Indented);
    text.push('\n');
    assert_eq!(
        text.as_bytes(),
        include_bytes!("../../tests/golden/firestore/every_type_fields.json").as_slice(),
        "the fields are now:\n{text}"
    );
    // And the file reads back to the same map, −0.0 and NaN included.
    let json = json::read(
        include_bytes!("../../tests/golden/firestore/every_type_fields.json"),
        json::Limits {
            max_bytes: 1 << 20,
            max_depth: 64,
        },
    )
    .unwrap();
    assert_eq!(wire::read_fields(&json).unwrap(), every_type());
}
