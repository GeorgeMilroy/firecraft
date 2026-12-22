//! The golden files of QA-062: every request form the client sends (the queries and the
//! aggregation of five among them, each prepared by the query model) and the wire form of a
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
    list_collection_ids_request, list_databases_request, list_documents_request,
    list_with_missing_request, wire,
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
    add(
        "list_documents.txt",
        list_documents_request(
            &google(),
            &collection("users/a/posts"),
            page_size(300),
            Some(&PageToken::new("token+/=".to_owned())),
        )
        .unwrap(),
        include_bytes!("../../tests/golden/firestore/list_documents.txt"),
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
    for (file, request, expected) in query_cases() {
        add(file, request, expected);
    }
    cases
}

/// The query requests of QA-062, each prepared by the query model as the engine will.
fn query_cases() -> Vec<(&'static str, HttpRequest, &'static [u8])> {
    use firecraft_model::firestore::query::{
        Aggregation, AggregationFunction, Direction, FieldOperator, Filter, GroupOperator,
        ParentSegment, Query, Target, UnaryOperator,
    };

    use super::query::tests::{
        aggregation_of, cond, cursor, field, last_loaded, order, page_of, reference, unary,
    };
    use super::{run_aggregation_request, run_query_request};

    let page = |query: &Query, after: Option<&firecraft_model::firestore::Document>| {
        run_query_request(&google(), &page_of(query, 50, after), None).unwrap()
    };
    let mut cases: Vec<(&'static str, HttpRequest, &'static [u8])> = Vec::new();

    // A collection's first page: ordered by the document name, limited to the page size.
    let collection = Query::new(Target::collection("users").unwrap());
    cases.push((
        "query_collection_page.txt",
        page(&collection, None),
        include_bytes!("../../tests/golden/firestore/query_collection_page.txt"),
    ));

    // The page after a document, ordered by a field: its value and its name, read at a time.
    let mut ordered = Query::new(Target::collection("c").unwrap());
    ordered.orders = vec![order("a", Direction::Descending)];
    let loaded = last_loaded();
    cases.push((
        "query_page_after_cursor.txt",
        run_query_request(
            &emulator(),
            &page_of(&ordered, 50, Some(&loaded)),
            Some(time("2026-12-19T10:15:30.5Z")),
        )
        .unwrap(),
        include_bytes!("../../tests/golden/firestore/query_page_after_cursor.txt"),
    ));

    // A collection group below the root.
    let group = Query::new(Target::group(Vec::new(), "posts").unwrap());
    cases.push((
        "query_collection_group.txt",
        page(&group, None),
        include_bytes!("../../tests/golden/firestore/query_collection_group.txt"),
    ));

    // A collection under a document whose IDs need encoding.
    let mut under = Query::new(Target::collection("users/x/posts").unwrap());
    under.target.parent = vec![
        ParentSegment::Id("users".to_owned()),
        ParentSegment::Id("a b+{c}".to_owned()),
    ];
    cases.push((
        "query_under_document.txt",
        page(&under, None),
        include_bytes!("../../tests/golden/firestore/query_under_document.txt"),
    ));

    // Every operator of FS-040, with an OR nested in an AND.
    let mut every = Query::new(Target::collection("c").unwrap());
    let int = Value::Integer;
    every.filter = Some(Filter::group(
        GroupOperator::And,
        vec![
            cond("lt", FieldOperator::LessThan, int(1)),
            cond("lt", FieldOperator::LessThanOrEqual, int(2)),
            cond("gt", FieldOperator::GreaterThan, Value::Double(0.5)),
            cond("gt", FieldOperator::GreaterThanOrEqual, Value::Double(-0.0)),
            cond("eq", FieldOperator::Equal, Value::String("é".to_owned())),
            cond("ne", FieldOperator::NotEqual, Value::Null),
            cond("tags", FieldOperator::ArrayContains, int(3)),
            cond(
                "in",
                FieldOperator::In,
                Value::Array(vec![int(1), Value::Double(f64::NAN)]),
            ),
            cond(
                "any",
                FieldOperator::ArrayContainsAny,
                Value::Array(vec![Value::Boolean(true)]),
            ),
            Filter::group(
                GroupOperator::Or,
                vec![
                    unary("n", UnaryOperator::IsNan),
                    unary("n", UnaryOperator::IsNull),
                    unary("m", UnaryOperator::IsNotNan),
                    unary("m", UnaryOperator::IsNotNull),
                ],
            ),
        ],
    ));
    cases.push((
        "query_every_operator.txt",
        page(&every, None),
        include_bytes!("../../tests/golden/firestore/query_every_operator.txt"),
    ));
    let mut not_in = Query::new(Target::collection("c").unwrap());
    not_in.filter = Some(cond(
        "ni",
        FieldOperator::NotIn,
        Value::Array(vec![int(1), int(2)]),
    ));
    cases.push((
        "query_not_in.txt",
        page(&not_in, None),
        include_bytes!("../../tests/golden/firestore/query_not_in.txt"),
    ));

    // A projection, the field of the order added to it.
    let mut projected = Query::new(Target::collection("c").unwrap());
    projected.projection = Some(vec![field("name"), field("`a.b`")]);
    projected.orders = vec![order("age", Direction::Ascending)];
    cases.push((
        "query_projection.txt",
        page(&projected, None),
        include_bytes!("../../tests/golden/firestore/query_projection.txt"),
    ));

    // The user's own cursors and offset on the first page.
    let mut cursors = Query::new(Target::collection("c").unwrap());
    cursors.orders = vec![
        order("a", Direction::Ascending),
        order("b", Direction::Descending),
    ];
    cursors.start_at = cursor(vec![Value::Integer(1)], true);
    cursors.end_at = cursor(
        vec![Value::Integer(9), Value::String("z".to_owned())],
        false,
    );
    cursors.offset = Some(3);
    cases.push((
        "query_user_cursors.txt",
        page(&cursors, None),
        include_bytes!("../../tests/golden/firestore/query_user_cursors.txt"),
    ));

    // A condition and a cursor on the document name (FS-305), as references.
    let mut by_name = Query::new(Target::collection("c").unwrap());
    by_name.filter = Some(cond(
        "__name__",
        FieldOperator::GreaterThanOrEqual,
        reference("c/per%cent"),
    ));
    by_name.orders = vec![order("__name__", Direction::Ascending)];
    by_name.start_at = cursor(vec![reference("c/what?")], false);
    cases.push((
        "query_document_name.txt",
        page(&by_name, None),
        include_bytes!("../../tests/golden/firestore/query_document_name.txt"),
    ));

    // Five aggregations in one request.
    let mut five = Query::new(Target::collection("c").unwrap());
    five.filter = Some(cond("a", FieldOperator::GreaterThan, int(0)));
    five.aggregations = vec![
        Aggregation {
            alias: Some("n".to_owned()),
            function: AggregationFunction::Count { up_to: None },
        },
        Aggregation {
            alias: None,
            function: AggregationFunction::Count { up_to: Some(1000) },
        },
        Aggregation {
            alias: Some("total".to_owned()),
            function: AggregationFunction::Sum(field("a")),
        },
        Aggregation {
            alias: Some("mean".to_owned()),
            function: AggregationFunction::Average(field("a")),
        },
        Aggregation {
            alias: Some("bmean".to_owned()),
            function: AggregationFunction::Average(field("b")),
        },
    ];
    cases.push((
        "aggregation_of_five.txt",
        run_aggregation_request(
            &google(),
            &aggregation_of(&five),
            Some(time("2026-12-19T10:15:30Z")),
        )
        .unwrap(),
        include_bytes!("../../tests/golden/firestore/aggregation_of_five.txt"),
    ));
    cases
}

#[test]
fn every_request_form_is_sent_byte_for_byte_as_its_golden_file_holds() {
    covers!("QA-062", "FS-306");
    let cases = cases();
    assert_eq!(cases.len(), 18);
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
