//! Unit tests of the query model: its JSON (FS-303, FS-210, FS-050), the checks before sending
//! at each limit (FS-048, FS-047, FS-305), the builder's logic (FS-206, FS-209, FS-207, FS-057,
//! FS-208, FS-055), the wire form (FS-044, FS-009) and the local filter and sort (FS-053,
//! UX-202).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: sizes and boundaries are computed far from any overflow"
)]

use std::borrow::Cow;

use firecraft_testkit::covers;

use super::*;
use crate::error::{Category, FactValue};
use crate::firestore::{
    DatabaseName, Document, DocumentPath, Edition, FieldPath, GeoPoint, Kind, Map, Reference,
    Timestamp, Value, rest,
};
use crate::json::{ReadError, Style};
use crate::literal::StaticText;
use crate::typed_json::Step;

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn other() -> DatabaseName {
    DatabaseName::new("demo-project", "other-db").unwrap()
}

fn field(text: &str) -> FieldPath {
    FieldPath::parse(text).unwrap()
}

fn name_field() -> FieldPath {
    document_name_field().unwrap()
}

fn query(path: &str) -> Query {
    Query::new(Target::collection(path).unwrap())
}

fn int(value: i64) -> Value {
    Value::Integer(value)
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn cond(path: &str, op: FieldOperator, value: Value) -> Filter {
    Filter::Condition(Condition::field(field(path), op, value))
}

fn unary(path: &str, op: UnaryOperator) -> Filter {
    Filter::Condition(Condition::Unary {
        field: field(path),
        op,
    })
}

fn and(filters: Vec<Filter>) -> Filter {
    Filter::group(GroupOperator::And, filters)
}

fn or(filters: Vec<Filter>) -> Filter {
    Filter::group(GroupOperator::Or, filters)
}

fn list(count: usize) -> Value {
    Value::Array((0..count).map(|index| int(index as i64)).collect())
}

fn reference(database: &DatabaseName, path: &str) -> Value {
    Value::Reference(Reference {
        database: database.clone(),
        path: DocumentPath::from_text(path).unwrap(),
    })
}

fn document(path: &str, fields: Vec<(&str, Value)>) -> Document {
    Document {
        path: DocumentPath::from_text(path).unwrap(),
        fields: fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
        create_time: None,
        update_time: None,
    }
}

fn with_filter(filter: Filter) -> Query {
    let mut query = query("orders");
    query.filter = Some(filter);
    query
}

fn rule_of(query: &Query) -> Option<QueryRule> {
    query_violations(query)
        .first()
        .map(|violation| violation.rule)
}

fn fact(error: &crate::Error, name: &str) -> Option<FactValue> {
    error.fact(name)
}

/// A query that uses every member of the query JSON.
fn every_member() -> Query {
    let mut query = Query::new(
        Target::group(
            vec![
                ParentSegment::Id("users".to_owned()),
                ParentSegment::Wildcard("uid".to_owned()),
            ],
            "orders",
        )
        .unwrap(),
    );
    query.database = Some("other-db".to_owned());
    query.parameters = vec![
        Parameter {
            name: "since".to_owned(),
            kind: Kind::Timestamp,
            when_empty: WhenEmpty::DropCondition,
        },
        Parameter {
            name: "status".to_owned(),
            kind: Kind::String,
            when_empty: WhenEmpty::Error,
        },
    ];
    query.filter = Some(or(vec![
        and(vec![
            Filter::Condition(Condition::field(
                field("status"),
                FieldOperator::Equal,
                Operand::Parameter("status".to_owned()),
            )),
            cond("total", FieldOperator::GreaterThanOrEqual, int(40)),
            Filter::Condition(Condition::field(
                field("createdAt"),
                FieldOperator::GreaterThan,
                Operand::Parameter("since".to_owned()),
            )),
        ]),
        cond(
            "tags",
            FieldOperator::ArrayContainsAny,
            Value::Array(vec![text("vip"), text("gift")]),
        ),
        unary("score", UnaryOperator::IsNan),
        cond(
            "__name__",
            FieldOperator::Equal,
            reference(&this(), "users/u1/orders/o1"),
        ),
    ]));
    query.orders = vec![
        Order::new(field("createdAt"), Direction::Descending),
        Order::new(field("total"), Direction::Ascending),
    ];
    query.start_at = Some(Cursor {
        values: vec![Operand::Value(Value::Timestamp(
            Timestamp::parse_rfc3339("2026-12-01T00:00:00Z").unwrap(),
        ))],
        before: true,
    });
    query.end_at = Some(Cursor {
        values: vec![
            Operand::Value(Value::Timestamp(
                Timestamp::parse_rfc3339("2026-12-31T00:00:00Z").unwrap(),
            )),
            Operand::Value(Value::Double(99.5)),
        ],
        before: false,
    });
    query.offset = Some(5);
    query.limit = Some(50);
    query.projection = Some(vec![field("status"), field("`total amount`")]);
    query.aggregations = vec![
        Aggregation {
            alias: Some("n".to_owned()),
            function: AggregationFunction::Count { up_to: Some(1000) },
        },
        Aggregation {
            alias: None,
            function: AggregationFunction::Sum(field("total")),
        },
        Aggregation {
            alias: Some("mean".to_owned()),
            function: AggregationFunction::Average(field("total")),
        },
    ];
    query
}

// ---------------------------------------------------------------------------------------------
// FS-303, FS-050: the query JSON.

#[test]
fn a_query_of_every_member_reads_back_as_written() {
    covers!("FS-303");
    let query = every_member();
    for style in [Style::Compact, Style::Indented] {
        let text = write_query(&query, style);
        assert_eq!(read_query(text.as_bytes()), Ok(query.clone()));
    }
}

#[test]
fn the_members_are_written_in_the_order_of_the_row_with_rest_values() {
    covers!("FS-303");
    let mut query = query("orders");
    query.filter = Some(cond("n", FieldOperator::Equal, int(1)));
    assert_eq!(
        write_query(&query, Style::Compact),
        r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{"from":[{"collectionId":"orders"}],"where":{"fieldFilter":{"field":{"fieldPath":"n"},"op":"EQUAL","value":{"integerValue":"1"}}}}}"#
    );
}

#[test]
fn a_parameter_stands_in_place_of_a_value() {
    covers!("FS-303", "FS-057");
    let text = write_query(&every_member(), Style::Compact);
    assert!(text.contains(r#""value":{"$parameter":"status"}"#));
    assert!(text.contains(
        r#""parameters":[{"name":"since","type":"timestampValue","whenEmpty":"dropCondition"}"#
    ));
}

#[test]
fn the_json_shows_the_query_as_built_without_the_orders_and_cursors_of_paging() {
    covers!("FS-050", "FS-303");
    let mut query = query("orders");
    query.filter = Some(cond("total", FieldOperator::GreaterThan, int(5)));
    let text = write_query(&query, Style::Compact);
    assert!(!text.contains("orderBy"));
    assert!(!text.contains("__name__"));
    assert!(!text.contains("startAt"));
    // The page request carries both.
    let page = prepare_page(
        &query,
        &this(),
        &Page {
            page_size: 50,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(page.request.structured_query.order_by.len(), 2);
}

#[test]
fn a_newer_version_is_refused_as_unsupported_and_every_older_one_read() {
    covers!("FS-303");
    let text = write_query(&query("orders"), Style::Compact);
    let newer = text.replace(r#""formatVersion":1"#, r#""formatVersion":2"#);
    let error = read_query(newer.as_bytes()).unwrap_err();
    assert_eq!(error, QueryTextError::NewerVersion { found: 2 });
    // Its own code and category, so that the message says a newer FireCraft wrote it.
    let shown = error.to_error();
    assert_eq!(shown.category(), Category::Unsupported);
    assert_eq!(shown.code().as_str(), "queries.version_newer");
    assert_eq!(fact(&shown, "found"), Some(FactValue::Unsigned(2)));
    assert_eq!(fact(&shown, "supported"), Some(FactValue::Unsigned(1)));
    assert_eq!(fact(&shown, "rule"), None);
    // The same from a pasted text.
    let pasted = read_pasted(newer.as_bytes(), &this())
        .unwrap_err()
        .to_error();
    assert_eq!(pasted.code().as_str(), "queries.version_newer");
    // Every other text that cannot be read stays `queries.paste_invalid` with its rule.
    let zero = text.replace(r#""formatVersion":1"#, r#""formatVersion":0"#);
    let refused = read_query(zero.as_bytes()).unwrap_err();
    assert!(matches!(
        &refused,
        QueryTextError::Parts { parts, .. } if parts[0].rule == PartRule::VersionInvalid
    ));
    let shown = refused.to_error();
    assert_eq!(
        (shown.category(), shown.code().as_str()),
        (Category::InvalidInput, "queries.paste_invalid")
    );
    assert_eq!(
        fact(&shown, "rule"),
        Some(FactValue::Static(crate::text!("parts")))
    );
    for (text, rule) in [
        ("{", FactValue::Static(crate::text!("not_json"))),
        (
            r#"{"a":1,"a":2}"#,
            FactValue::Static(crate::text!("repeated_name")),
        ),
    ] {
        let shown = read_query(text.as_bytes()).unwrap_err().to_error();
        assert_eq!(shown.code().as_str(), "queries.paste_invalid", "{text}");
        assert_eq!(fact(&shown, "rule"), Some(rule), "{text}");
    }
}

#[test]
fn text_above_one_mebibyte_or_deeper_than_64_is_refused() {
    covers!("FS-303", "FS-210");
    let base = write_query(&query("orders"), Style::Compact);
    // One byte under, at and over the limit, padded with spaces after the object.
    for (extra, refused) in [
        (MAX_QUERY_BYTES - 1, false),
        (MAX_QUERY_BYTES, false),
        (MAX_QUERY_BYTES + 1, true),
    ] {
        let mut text = base.clone();
        text.push_str(&" ".repeat(extra - base.len()));
        assert_eq!(text.len(), extra);
        assert_eq!(
            matches!(
                read_query(text.as_bytes()),
                Err(QueryTextError::Read(ReadError::TooLarge))
            ),
            refused,
            "{extra}"
        );
    }
    // A value nested 63, 64 and 65 levels deep in all; the query object is level 1.
    let nested = |levels: usize| {
        let inner = format!(
            "{}{{\"nullValue\":null}}{}",
            "{\"arrayValue\":{\"values\":[".repeat(levels),
            "]}}".repeat(levels)
        );
        format!(
            r#"{{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{{"from":[{{"collectionId":"c"}}],"where":{{"fieldFilter":{{"field":{{"fieldPath":"a"}},"op":"EQUAL","value":{inner}}}}}}}}}"#
        )
    };
    // Depth before the value: query 1, structuredQuery 2, where 3, fieldFilter 4, value 5; each
    // array level adds three (arrayValue object, values array... and the value object).
    let depth_of = |levels: usize| 5 + levels * 3;
    let fits = (0..30)
        .rev()
        .find(|levels| depth_of(*levels) <= MAX_QUERY_DEPTH)
        .unwrap();
    assert!(read_query(nested(fits).as_bytes()).is_ok());
    assert!(matches!(
        read_query(nested(fits + 1).as_bytes()),
        Err(QueryTextError::Read(ReadError::TooDeep(_)))
    ));
}

#[test]
fn every_part_that_cannot_be_represented_is_reported() {
    covers!("FS-303", "FS-210");
    let text = r#"{"firecraft":"query","formatVersion":1,"parent":"users","extra":1,
        "structuredQuery":{"from":[{"collectionId":"c"}],"findNearest":{},
        "where":{"fieldFilter":{"field":{"fieldPath":"a"},"op":"LIKE","value":{"$parameter":"p"}}},
        "limit":0}}"#;
    let Err(QueryTextError::Parts { parts, .. }) = read_query(text.as_bytes()) else {
        panic!("not refused by its parts");
    };
    let rules: Vec<PartRule> = parts.iter().map(|part| part.rule).collect();
    assert_eq!(
        rules,
        vec![
            PartRule::Unsupported,
            PartRule::ParentInvalid,
            PartRule::Unsupported,
            PartRule::OperatorInvalid,
            PartRule::ParameterUnknown,
            PartRule::LimitRange,
        ]
    );
    assert_eq!(parts[0].place, vec![Step::Member("extra".to_owned())]);
    assert_eq!(
        parts[5].place,
        vec![
            Step::Member("structuredQuery".to_owned()),
            Step::Member("limit".to_owned())
        ]
    );
    let error = QueryTextError::Parts { parts, more: 0 }.to_error();
    assert_eq!(fact(&error, "count"), Some(FactValue::Unsigned(6)));
}

/// A text of 1 MiB that is wrong in as many places as fit in it, each far inside: the first
/// parts are listed, the rest only counted, and a name as long as the text is cut in the place
/// that holds it (SEC-061).
#[test]
fn a_refusal_holds_a_bounded_number_of_parts_with_bounded_places() {
    covers!("SEC-061", "FS-210");
    let held = |parts: &[Part]| -> usize {
        parts
            .iter()
            .flat_map(|part| &part.place)
            .map(|step| match step {
                Step::Member(name) => name.len(),
                Step::Index(_) => 0,
            })
            .sum()
    };
    let open = r#"{"compositeFilter":{"op":"AND","filters":["#.repeat(19);
    let head = format!(
        r#"{{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{{"from":[{{"collectionId":"u"}}],"where":{open}"#
    );
    let tail = "]}}".repeat(19) + "}}";
    let zeros = (MAX_QUERY_BYTES - head.len() - tail.len() - 1) / 2;
    let text = format!("{head}{}0{tail}", "0,".repeat(zeros));
    let Err(error) = read_query(text.as_bytes()) else {
        panic!("read");
    };
    assert_eq!(
        fact(&error.to_error(), "count"),
        Some(FactValue::Unsigned(u64::try_from(zeros + 1).unwrap()))
    );
    let QueryTextError::Parts { parts, more } = error else {
        panic!("not refused by its parts");
    };
    assert_eq!(
        (parts.len(), more),
        (MAX_REFUSED_PARTS, zeros + 1 - MAX_REFUSED_PARTS)
    );
    assert!(held(&parts) < 100_000, "{}", held(&parts));

    // Two hundred conditions, each refused below the same kind of long name.
    let name = "é".repeat(2_000);
    let wrong = format!(
        r#"{{"fieldFilter":{{"field":{{"fieldPath":"a"}},"op":"EQUAL","value":{{"mapValue":{{"fields":{{"{name}":{{"x":1}}}}}}}}}}}}"#
    );
    let text = format!(
        r#"{{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{{"from":[{{"collectionId":"u"}}],"where":{{"compositeFilter":{{"op":"AND","filters":[{}]}}}}}}}}"#,
        vec![wrong; 200].join(",")
    );
    let Err(QueryTextError::Parts { parts, more }) = read_query(text.as_bytes()) else {
        panic!("not refused by its parts");
    };
    assert_eq!((parts.len(), more), (100, 100));
    for part in &parts {
        assert!(held(std::slice::from_ref(part)) <= MAX_PLACE_CHARACTERS * 4 + '…'.len_utf8());
        assert!(matches!(part.place.last(), Some(Step::Member(name)) if name.ends_with('…')));
    }
}

#[test]
fn the_limit_is_read_from_one_to_a_million() {
    covers!("FS-303");
    for (limit, accepted) in [(0, false), (1, true), (1_000_000, true), (1_000_001, false)] {
        let text = format!(
            r#"{{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{{"from":[{{"collectionId":"c"}}],"limit":{limit}}}}}"#
        );
        assert_eq!(read_query(text.as_bytes()).is_ok(), accepted, "{limit}");
    }
}

#[test]
fn a_cursor_with_more_values_than_orders_is_refused() {
    covers!("FS-303");
    let text = r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{"from":[{"collectionId":"c"}],
        "orderBy":[{"field":{"fieldPath":"a"}}],"startAt":{"values":[{"integerValue":"1"},{"integerValue":"2"}]}}}"#;
    assert!(matches!(
        read_query(text.as_bytes()),
        Err(QueryTextError::Parts { parts, .. }) if parts[0].rule == PartRule::CursorTooLong
    ));
}

#[test]
fn a_parameter_inside_a_list_is_refused() {
    covers!("FS-303");
    let text = r#"{"firecraft":"query","formatVersion":1,"parent":"","parameters":[{"name":"p","type":"stringValue"}],
        "structuredQuery":{"from":[{"collectionId":"c"}],"where":{"fieldFilter":{"field":{"fieldPath":"a"},"op":"IN",
        "value":{"arrayValue":{"values":[{"$parameter":"p"}]}}}}}}"#;
    assert!(matches!(
        read_query(text.as_bytes()),
        Err(QueryTextError::Parts { parts, .. }) if parts[0].rule == PartRule::ParameterNested
    ));
}

#[test]
fn the_rest_form_of_each_value_type_reads_back() {
    covers!("FS-303");
    let values = vec![
        Value::Null,
        Value::Boolean(false),
        int(i64::MIN),
        Value::Double(-0.0),
        Value::Double(f64::NAN),
        Value::Double(f64::NEG_INFINITY),
        Value::Double(1e-7),
        Value::Timestamp(Timestamp::MAX),
        text("\u{10ffff}"),
        Value::Bytes(vec![0, 255]),
        reference(&other(), "a/b"),
        Value::GeoPoint(GeoPoint {
            latitude: -90.0,
            longitude: 180.0,
        }),
        Value::Array(vec![Value::Array(vec![])]),
        Value::Map(Map::new()),
        Value::Vector(vec![0.5, 1.0]),
    ];
    for value in values {
        let json = rest::write_value(&value);
        assert_eq!(rest::read_value(&json).ok(), Some(value));
    }
    let read = |text: &str| {
        rest::read_value(&crate::json::read(text.as_bytes(), QUERY_LIMITS).unwrap()).ok()
    };
    assert_eq!(read(r#"{"integerValue":"-12"}"#), Some(int(-12)));
    assert_eq!(read(r#"{"integerValue":"+12"}"#), None);
    assert_eq!(read(r#"{"integerValue":"9223372036854775808"}"#), None);
    assert_eq!(read(r#"{"nullValue":null}"#), Some(Value::Null));
    assert_eq!(
        read(r#"{"geoPointValue":{"latitude":1}}"#),
        Some(Value::GeoPoint(GeoPoint {
            latitude: 1.0,
            longitude: 0.0
        }))
    );
    assert_eq!(read(r#"{"stringValue":"a","integerValue":"1"}"#), None);
    assert_eq!(read(r#"{"referenceValue":"users/a"}"#), None);
}

#[test]
fn a_query_error_shows_no_value_and_no_name() {
    covers!("FS-303", "FS-048");
    let secret = "CustomerAdaLovelace";
    let mut query = query("orders");
    query.filter = Some(cond(
        secret,
        FieldOperator::In,
        Value::Array((0..31).map(|_| text(secret)).collect()),
    ));
    let error = check_query(&query, Edition::Standard).unwrap_err();
    assert!(!format!("{error:?}{error}").contains("Ada"));
    assert!(!format!("{query:?}").contains("Ada"));
    let pasted = format!(
        r#"{{"structuredQuery":{{"from":[{{"collectionId":"c"}}]}},"parent":"projects/{secret}/databases/(default)/documents"}}"#
    );
    let refused = read_pasted(pasted.as_bytes(), &this()).unwrap_err();
    assert!(!format!("{refused:?}{}", refused.to_error()).contains("Ada"));
    let answers = Answers {
        values: [("p".to_owned(), text(secret))].into_iter().collect(),
        wildcards: [("w".to_owned(), secret.to_owned())].into_iter().collect(),
    };
    assert!(!format!("{answers:?}").contains("Ada"));
}

/// Every part of a query holds field names, IDs or values of the user's project; a debug form of
/// one, and of the request made of it, shows kinds, operators and counts only.
#[test]
fn no_debug_form_of_a_query_or_its_request_shows_a_name_or_a_value() {
    covers!("SEC-091", "SEC-041");
    let hidden = "heldSecret";
    let target = |parent: Vec<ParentSegment>| Target::group(parent, hidden).unwrap();
    let mut query = Query::new(target(vec![
        ParentSegment::Id(hidden.to_owned()),
        ParentSegment::Id(hidden.to_owned()),
    ]));
    query.filter = Some(or(vec![
        cond(hidden, FieldOperator::Equal, text(hidden)),
        unary(hidden, UnaryOperator::IsNan),
    ]));
    query.orders = vec![Order::new(field(hidden), Direction::Descending)];
    query.start_at = Some(Cursor {
        values: vec![Operand::Value(text(hidden))],
        before: true,
    });
    query.projection = Some(vec![field("other")]);
    let row = document("held/secret", vec![(hidden, text(hidden))]);
    let page = Page {
        page_size: 10,
        loaded: 1,
        after: Some(&row),
    };
    assert_eq!(
        format!("{page:?}"),
        "Page { page_size: 10, loaded: 1, after: true }"
    );
    let first = prepare_page(
        &query,
        &this(),
        &Page {
            after: None,
            ..page
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        format!("{first:?} {:?}", first.request),
        "PreparedPage(<1 hidden fields>) RunQueryRequest"
    );
    let parts = format!(
        "{query:?} {:?} {:?} {:?} {:?}",
        query.filter, query.orders, query.start_at, query.target.parent
    );
    for shown in [
        "Group { op: Or",
        "Unary { op: IsNan, .. }",
        "Order { direction: Descending, .. }",
        "Cursor(<1 values>, before: true)",
        "[Id, Id]",
    ] {
        assert!(parts.contains(shown), "{shown} in {parts}");
    }
    let functions = [
        AggregationFunction::Count { up_to: None },
        AggregationFunction::Sum(field(hidden)),
        AggregationFunction::Average(field(hidden)),
    ]
    .map(|function| Aggregation {
        alias: Some(hidden.to_owned()),
        function,
    });
    let declared = format!(
        "{functions:?} {:?} {:?} {:?} {:?}",
        Parameter {
            name: hidden.to_owned(),
            kind: Kind::String,
            when_empty: WhenEmpty::Error,
        },
        Operand::Parameter(hidden.to_owned()),
        ParentSegment::Wildcard(hidden.to_owned()),
        [SortColumn::Field(field(hidden)), SortColumn::Id],
    );
    assert_eq!(
        declared,
        "[Aggregation { function: Count, .. }, Aggregation { function: Sum, .. }, \
         Aggregation { function: Average, .. }] \
         Parameter { kind: String, when_empty: Error, .. } Parameter Wildcard [Field, Id]"
    );
    let all = format!("{page:?} {first:?} {parts} {declared}").to_lowercase();
    assert!(!all.contains("held") && !all.contains("secret"), "{all}");
}

/// Each part of a query text that cannot be read is refused under its own rule, at its place.
#[test]
fn each_damaged_part_of_a_query_text_is_refused_by_name_at_its_place() {
    covers!("FS-303", "SEC-061");
    let refused = |text: &str| {
        let Err(QueryTextError::Parts { parts, more: 0 }) = read_query(text.as_bytes()) else {
            panic!("not refused by its parts: {text}");
        };
        assert_eq!(parts.len(), 1, "{text}: {parts:?}");
        let error = QueryTextError::Parts {
            parts: parts.clone(),
            more: 0,
        }
        .to_error();
        assert_eq!(error.code().as_str(), "queries.paste_invalid");
        let rule = error.fact("first").unwrap();
        (
            crate::typed_json::format_json_path(&parts[0].place),
            rule.as_text().unwrap().to_owned(),
        )
    };
    let structured = |member: &str| {
        format!(
            r#"{{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{{"from":[{{"collectionId":"c"}}],{member}}}}}"#
        )
    };
    for (member, place, rule) in [
        (r#""where":[]"#, "where", "not_object"),
        (r#""where":{}"#, "where", "not_object"),
        (
            r#""where":{"rangeFilter":{}}"#,
            "where.rangeFilter",
            "unsupported",
        ),
        (
            r#""where":{"compositeFilter":{"op":"AND","filters":{}}}"#,
            "where.compositeFilter.filters",
            "wrong_type",
        ),
        (
            r#""where":{"compositeFilter":{"op":"AND","filters":[]}}"#,
            "where.compositeFilter.filters",
            "group_empty",
        ),
        (
            r#""where":{"unaryFilter":{"field":{"fieldPath":"a-b"},"op":"IS_NAN"}}"#,
            "where.unaryFilter.field.fieldPath",
            "field_path_invalid",
        ),
        (
            r#""where":{"fieldFilter":{"field":{"fieldPath":"a"},"op":"EQUAL","value":{"$parameter":"p"}}}"#,
            r#"where.fieldFilter.value["$parameter"]"#,
            "parameter_unknown",
        ),
        (r#""orderBy":{}"#, "orderBy", "wrong_type"),
        (
            r#""orderBy":[{"field":{"fieldPath":"a"},"direction":"UP"}]"#,
            "orderBy[0].direction",
            "operator_invalid",
        ),
        (r#""startAt":{"before":1}"#, "startAt.before", "wrong_type"),
        (r#""endAt":{"values":{}}"#, "endAt.values", "wrong_type"),
        (
            r#""endAt":{"values":[{"nullValue":null}]}"#,
            "endAt",
            "cursor_too_long",
        ),
        (r#""select":{"fields":{}}"#, "select.fields", "wrong_type"),
        (r#""offset":-1"#, "offset", "offset_range"),
        (r#""limit":0"#, "limit", "limit_range"),
    ] {
        assert_eq!(
            refused(&structured(member)),
            (format!("$.structuredQuery.{place}"), rule.to_owned()),
            "{member}"
        );
    }
    let whole = |members: &str, from: &str| {
        format!(r#"{{"parent":"",{members},"structuredQuery":{{"from":{from}}}}}"#)
    };
    let (header, from) = (
        r#""firecraft":"query","formatVersion":1"#,
        r#"[{"collectionId":"c"}]"#,
    );
    for (text, place, rule) in [
        (
            whole(r#""firecraft":"export","formatVersion":1"#, from),
            "firecraft",
            "not_query",
        ),
        (
            whole(&format!(r#"{header},"database":"No""#), from),
            "database",
            "database_invalid",
        ),
        (
            whole(&format!(r#"{header},"parameters":{{}}"#), from),
            "parameters",
            "wrong_type",
        ),
        (
            whole(
                &format!(r#"{header},"parameters":[{{"name":"p","type":"vectorValue"}}]"#),
                from,
            ),
            "parameters[0]",
            "parameter_invalid",
        ),
        (
            whole(&format!(r#"{header},"aggregations":{{}}"#), from),
            "aggregations",
            "wrong_type",
        ),
        (
            whole(
                &format!(r#"{header},"aggregations":[{{"count":{{"upTo":true}}}}]"#),
                from,
            ),
            "aggregations[0].count",
            "aggregation_invalid",
        ),
        (whole(header, "[]"), "structuredQuery.from", "from_invalid"),
        (
            whole(header, r#"[{"collectionId":"c","allDescendants":1}]"#),
            "structuredQuery.from[0].allDescendants",
            "wrong_type",
        ),
    ] {
        assert_eq!(
            refused(&text),
            (format!("$.{place}"), rule.to_owned()),
            "{text}"
        );
    }
}

/// The forms of a refused text for the log and for the error: its rule and numbers.
#[test]
fn a_query_text_too_deep_newer_or_from_the_console_is_refused_with_its_numbers() {
    covers!("FS-303", "FS-210");
    let deep = format!("{}{}", "[".repeat(65), "]".repeat(65));
    let refused = read_query(deep.as_bytes()).unwrap_err();
    let error = refused.to_error();
    assert_eq!(
        fact(&error, "rule"),
        Some(FactValue::Static(crate::text!("too_deep")))
    );
    assert_eq!(fact(&error, "limit"), Some(FactValue::Unsigned(64)));
    assert_eq!(fact(&error, "column"), Some(FactValue::Unsigned(65)));
    assert!(format!("{refused:?}").starts_with("Read(TooDeep("));
    let newer = read_query(br#"{"firecraft":"query","formatVersion":2}"#).unwrap_err();
    assert_eq!(format!("{newer:?}"), "NewerVersion { found: 2 }");
    assert_eq!(
        format!("{:?}", QueryTextError::ConsoleAddress),
        "ConsoleAddress"
    );
}

// ---------------------------------------------------------------------------------------------
// FS-210: pasted queries.

#[test]
fn a_structured_query_alone_is_read_on_the_root() {
    covers!("FS-210");
    let pasted = r#"{"from":[{"collectionId":"orders","allDescendants":true}],"orderBy":[{"field":{"fieldPath":"a"},"direction":"DESCENDING"}]}"#;
    let query = read_pasted(pasted.as_bytes(), &this()).unwrap();
    assert!(query.target.all_descendants);
    assert!(query.target.parent.is_empty());
    assert_eq!(query.database, None);
    assert_eq!(
        query.orders,
        vec![Order::new(field("a"), Direction::Descending)]
    );
}

#[test]
fn a_run_query_body_with_its_parent_sets_the_parent_and_the_database() {
    covers!("FS-210");
    let body = |parent: &str| {
        format!(
            r#"{{"parent":"{parent}","structuredQuery":{{"from":[{{"collectionId":"orders"}}]}}}}"#
        )
    };
    let query = read_pasted(
        body("projects/demo-project/databases/(default)/documents/users/u1").as_bytes(),
        &this(),
    )
    .unwrap();
    assert_eq!(query.target.parent_text(), "users/u1");
    assert_eq!(query.database, None);
    let query = read_pasted(
        body("projects/demo-project/databases/other-db/documents").as_bytes(),
        &this(),
    )
    .unwrap();
    assert_eq!(query.database.as_deref(), Some("other-db"));
    let refused = read_pasted(
        body("projects/demo-elsewhere/databases/(default)/documents").as_bytes(),
        &this(),
    )
    .unwrap_err();
    assert_eq!(
        refused,
        QueryTextError::OtherProject {
            project: "demo-elsewhere".to_owned()
        }
    );
    assert_eq!(refused.to_error().code().as_str(), "queries.paste_invalid");
    assert_eq!(refused.to_error().category(), Category::InvalidInput);
}

#[test]
fn the_query_json_is_one_of_the_pasted_forms() {
    covers!("FS-210", "FS-303");
    let text = write_query(&every_member(), Style::Indented);
    assert_eq!(read_pasted(text.as_bytes(), &this()), Ok(every_member()));
}

#[test]
fn a_console_address_is_refused_saying_so() {
    covers!("FS-210");
    for address in [
        "https://console.firebase.google.com/project/demo-project/firestore/data/~2Forders",
        "  https://console.cloud.google.com/firestore/databases/-default-/data",
        // As an address bar copies it, without its scheme: still a console address, not text
        // that is not JSON.
        "console.firebase.google.com/project/demo-project/firestore/data/~2Forders",
        "www.console.cloud.google.com/firestore/databases",
    ] {
        let refused = read_pasted(address.as_bytes(), &this()).unwrap_err();
        assert_eq!(refused, QueryTextError::ConsoleAddress);
        assert_eq!(
            fact(&refused.to_error(), "rule"),
            Some(FactValue::Static(crate::text!("console_address")))
        );
    }
}

#[test]
fn other_members_of_a_request_body_are_reported() {
    covers!("FS-210");
    let body = r#"{"structuredQuery":{"from":[{"collectionId":"c"}]},"readTime":"2026-12-01T00:00:00Z","transaction":"YQ=="}"#;
    let Err(QueryTextError::Parts { parts, .. }) = read_pasted(body.as_bytes(), &this()) else {
        panic!("not refused");
    };
    assert_eq!(parts.len(), 2);
    let aggregation = r#"{"structuredAggregationQuery":{}}"#;
    assert!(read_pasted(aggregation.as_bytes(), &this()).is_err());
}

// ---------------------------------------------------------------------------------------------
// FS-048, FS-047, FS-305: the checks at each limit, one under, at and one over.

/// A query is sent only once every parameter and wildcard has its answer.
#[test]
fn a_query_with_a_parameter_or_a_wildcard_left_is_never_sent() {
    covers!("FS-057");
    let page = Page {
        page_size: 10,
        loaded: 0,
        after: None,
    };
    let waiting = Operand::Parameter("since".to_owned());
    let mut filtered = with_filter(Filter::Condition(Condition::field(
        field("a"),
        FieldOperator::Equal,
        waiting.clone(),
    )));
    filtered.parameters = vec![Parameter {
        name: "since".to_owned(),
        kind: Kind::Integer,
        when_empty: WhenEmpty::Error,
    }];
    let mut from_cursor = query("orders");
    from_cursor.parameters = filtered.parameters.clone();
    from_cursor.orders = vec![Order::new(field("a"), Direction::Ascending)];
    from_cursor.start_at = Some(Cursor {
        values: vec![waiting],
        before: true,
    });
    let below = Query::new(
        Target::group(
            vec![
                ParentSegment::Id("users".to_owned()),
                ParentSegment::Wildcard("uid".to_owned()),
            ],
            "orders",
        )
        .unwrap(),
    );
    for query in [filtered, from_cursor, below] {
        let error = prepare_page(&query, &this(), &page).unwrap_err();
        assert_eq!(error.code().as_str(), "firestore.query_invalid");
        assert_eq!(
            fact(&error, "rule"),
            Some(FactValue::Static(crate::text!("parameter_unresolved")))
        );
    }
}

#[test]
fn in_and_array_contains_any_take_up_to_30_values_and_not_in_up_to_10() {
    covers!("FS-048");
    for (op, limit, rule) in [
        (FieldOperator::In, 30, QueryRule::InValues),
        (
            FieldOperator::ArrayContainsAny,
            30,
            QueryRule::ArrayContainsAnyValues,
        ),
        (FieldOperator::NotIn, 10, QueryRule::NotInValues),
    ] {
        for (count, refused) in [(limit - 1, false), (limit, false), (limit + 1, true)] {
            let query = with_filter(cond("a", op, list(count)));
            assert_eq!(rule_of(&query), refused.then_some(rule), "{op:?} {count}");
        }
        let error = check_query(
            &with_filter(cond("a", op, list(limit + 1))),
            Edition::Standard,
        )
        .unwrap_err();
        assert_eq!(error.code().as_str(), "firestore.query_invalid");
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(fact(&error, "condition"), Some(FactValue::Unsigned(1)));
        assert_eq!(
            fact(&error, "operator"),
            Some(FactValue::Static(op.symbol()))
        );
        assert_eq!(
            fact(&error, "limit"),
            Some(FactValue::Unsigned(limit as u64))
        );
        assert_eq!(
            fact(&error, "found"),
            Some(FactValue::Unsigned(limit as u64 + 1))
        );
    }
}

#[test]
fn at_most_30_disjunctions_are_sent() {
    covers!("FS-048");
    for (count, refused) in [(29, false), (30, false), (31, true)] {
        let query = with_filter(or((0..count)
            .map(|index| cond("a", FieldOperator::Equal, int(index)))
            .collect()));
        assert_eq!(
            rule_of(&query),
            refused.then_some(QueryRule::Disjunctions),
            "{count}"
        );
    }
    // (a OR b OR c) AND (d OR … 10 terms) is 30 disjunctions; 11 terms make 33.
    for (terms, refused) in [(10, false), (11, true)] {
        let left = or((0..3)
            .map(|index| cond("a", FieldOperator::Equal, int(index)))
            .collect());
        let right = or((0..terms)
            .map(|index| cond("b", FieldOperator::Equal, int(index)))
            .collect());
        let query = with_filter(and(vec![left, right]));
        assert_eq!(rule_of(&query), refused.then_some(QueryRule::Disjunctions));
    }
}

#[test]
fn one_array_contains_per_disjunction_and_not_with_array_contains_any() {
    covers!("FS-048");
    let contains = |value| cond("tags", FieldOperator::ArrayContains, int(value));
    let any = || cond("tags", FieldOperator::ArrayContainsAny, list(2));
    assert_eq!(rule_of(&with_filter(and(vec![contains(1)]))), None);
    assert_eq!(
        rule_of(&with_filter(and(vec![contains(1), contains(2)]))),
        Some(QueryRule::ArrayContainsTwice)
    );
    // Two in different disjunctions are allowed.
    assert_eq!(
        rule_of(&with_filter(or(vec![contains(1), contains(2)]))),
        None
    );
    assert_eq!(
        rule_of(&with_filter(and(vec![contains(1), any()]))),
        Some(QueryRule::ArrayContainsWithAny)
    );
    assert_eq!(rule_of(&with_filter(or(vec![contains(1), any()]))), None);
    // In disjunctive normal form, (x OR y) AND z puts both of x and z in one disjunction.
    let violation = query_violations(&with_filter(and(vec![
        or(vec![contains(1), cond("a", FieldOperator::Equal, int(1))]),
        contains(2),
    ])));
    assert_eq!(violation[0].rule, QueryRule::ArrayContainsTwice);
    assert_eq!(violation[0].condition, Some(3));
}

#[test]
fn not_in_goes_with_no_not_equal_in_array_contains_any_or_or() {
    covers!("FS-048");
    let not_in = || cond("a", FieldOperator::NotIn, list(2));
    assert_eq!(rule_of(&with_filter(not_in())), None);
    for other in [
        cond("b", FieldOperator::In, list(2)),
        cond("b", FieldOperator::ArrayContainsAny, list(2)),
    ] {
        assert_eq!(
            rule_of(&with_filter(and(vec![not_in(), other]))),
            Some(QueryRule::NotInCombined)
        );
    }
    let with_not_equal = query_violations(&with_filter(and(vec![
        not_in(),
        cond("b", FieldOperator::NotEqual, int(1)),
    ])));
    assert!(
        with_not_equal
            .iter()
            .any(|v| v.rule == QueryRule::NotInCombined)
    );
    assert!(
        with_not_equal
            .iter()
            .any(|v| v.rule == QueryRule::NotEqualTwice)
    );
    let with_or = query_violations(&with_filter(or(vec![
        not_in(),
        cond("b", FieldOperator::Equal, int(1)),
    ])));
    assert!(with_or.iter().any(|v| v.rule == QueryRule::NotInWithOr));
}

#[test]
fn at_most_one_not_equal_counting_is_not_null_and_is_not_nan() {
    covers!("FS-048");
    let not_equal = || cond("a", FieldOperator::NotEqual, int(1));
    assert_eq!(rule_of(&with_filter(not_equal())), None);
    assert_eq!(
        rule_of(&with_filter(unary("a", UnaryOperator::IsNotNull))),
        None
    );
    for second in [
        not_equal(),
        unary("b", UnaryOperator::IsNotNull),
        unary("b", UnaryOperator::IsNotNan),
    ] {
        let violations = query_violations(&with_filter(and(vec![not_equal(), second])));
        assert_eq!(violations[0].rule, QueryRule::NotEqualTwice);
        assert_eq!(violations[0].condition, Some(2));
    }
    // IS_NULL and IS_NAN are not inequalities.
    assert_eq!(
        rule_of(&with_filter(and(vec![
            not_equal(),
            unary("b", UnaryOperator::IsNull),
            unary("c", UnaryOperator::IsNan)
        ]))),
        None
    );
}

#[test]
fn range_and_inequality_conditions_on_at_most_10_fields() {
    covers!("FS-048");
    for (fields, refused) in [(9, false), (10, false), (11, true)] {
        let conditions = (0..fields)
            .map(|index| cond(&format!("f{index}"), FieldOperator::GreaterThan, int(0)))
            .collect();
        let query = with_filter(and(conditions));
        assert_eq!(
            rule_of(&query),
            refused.then_some(QueryRule::InequalityFields),
            "{fields}"
        );
    }
    // Two conditions on one field count once.
    let query = with_filter(and(vec![
        cond("a", FieldOperator::GreaterThan, int(0)),
        cond("a", FieldOperator::LessThan, int(9)),
    ]));
    assert_eq!(rule_of(&query), None);
}

#[test]
fn conditions_orders_and_parent_depth_count_at_most_100() {
    covers!("FS-048");
    // 97 conditions in one disjunction, the written order `__name__` (1), and the depth of the
    // parent: the subcollection `users/u1/orders` (1) and `a/b/c/d/orders` (2).
    let conditions = |count: i64| {
        and((0..count)
            .map(|index| cond("a", FieldOperator::Equal, int(index)))
            .collect())
    };
    for (count, path, total) in [
        (97, "users/u1/orders", 99),
        (98, "users/u1/orders", 100),
        (98, "a/b/c/d/orders", 101),
    ] {
        let mut query = query(path);
        query.filter = Some(conditions(count));
        let violations = query_violations(&query);
        let refused = total > 100;
        assert_eq!(
            violations
                .iter()
                .any(|v| v.rule == QueryRule::FiltersAndOrders),
            refused,
            "{total}"
        );
        if refused {
            assert_eq!(
                violations
                    .iter()
                    .find(|v| v.rule == QueryRule::FiltersAndOrders)
                    .unwrap()
                    .found,
                Some(total)
            );
        }
    }
    // In disjunctive normal form: (a OR b) AND (c1 … c49) is 2 × 50 = 100 conditions, plus
    // `__name__` = 101.
    let mut terms = vec![or(vec![
        cond("x", FieldOperator::Equal, int(1)),
        cond("x", FieldOperator::Equal, int(2)),
    ])];
    terms.extend((0..49).map(|index| cond("a", FieldOperator::Equal, int(index))));
    let query = with_filter(and(terms));
    assert_eq!(dnf_condition_count(query.filter.as_ref().unwrap()), 100);
    assert!(
        query_violations(&query)
            .iter()
            .any(|v| v.rule == QueryRule::FiltersAndOrders)
    );
}

/// The error of a refused query names its rule and its operator as the builder writes it.
#[test]
fn a_refused_query_names_the_rule_and_the_operator_as_written() {
    covers!("FS-048");
    let any = |count| cond("t", FieldOperator::ArrayContainsAny, list(count));
    let contains = cond("t", FieldOperator::ArrayContains, int(1));
    let not_in = cond("a", FieldOperator::NotIn, list(2));
    let ranges = (0..11)
        .map(|index| cond(&format!("f{index}"), FieldOperator::LessThan, int(1)))
        .collect();
    for (filter, rule) in [
        (any(31), "array_contains_any_values"),
        (and(vec![contains, any(2)]), "array_contains_with_any"),
        (
            and(vec![not_in, cond("b", FieldOperator::In, list(2))]),
            "not_in_combined",
        ),
        (and(ranges), "inequality_fields"),
    ] {
        let error = check_query(&with_filter(filter), Edition::Standard).unwrap_err();
        assert_eq!(error.code().as_str(), "firestore.query_invalid");
        let named = fact(&error, "rule").unwrap();
        assert_eq!(named.as_text(), Some(rule));
    }
    let symbols: Vec<&str> = FieldOperator::ALL
        .into_iter()
        .map(|op| op.symbol().as_str())
        .collect();
    assert_eq!(
        symbols,
        [
            "<",
            "<=",
            ">",
            ">=",
            "==",
            "!=",
            "array-contains",
            "in",
            "array-contains-any",
            "not-in"
        ]
    );
    for op in UnaryOperator::ALL {
        assert_eq!(op.symbol().as_str(), op.rest_name());
    }
}

#[test]
fn an_enterprise_database_warns_and_sends() {
    covers!("FS-048");
    let query = with_filter(cond("a", FieldOperator::In, list(31)));
    assert!(check_query(&query, Edition::Standard).is_err());
    // 31 values are too many for the operator, and 31 disjunctions (KC-628).
    let warnings = check_query(&query, Edition::Enterprise).unwrap();
    let rules: Vec<QueryRule> = warnings.iter().map(|warning| warning.rule).collect();
    assert_eq!(rules, [QueryRule::InValues, QueryRule::Disjunctions]);
    assert_eq!(
        check_query(
            &with_filter(cond("a", FieldOperator::In, list(30))),
            Edition::Standard
        ),
        Ok(vec![])
    );
}

#[test]
fn a_sixth_aggregation_is_refused_on_every_edition() {
    covers!("FS-048");
    let count = |alias: usize| Aggregation {
        alias: Some(format!("c{alias}")),
        function: AggregationFunction::Count { up_to: None },
    };
    for (aggregations, refused) in [(4, false), (5, false), (6, true)] {
        let mut query = query("orders");
        query.aggregations = (0..aggregations).map(count).collect();
        for edition in [Edition::Standard, Edition::Enterprise] {
            let result = check_query(&query, edition);
            assert_eq!(result.is_err(), refused, "{aggregations}");
            if let Err(error) = result {
                assert_eq!(error.code().as_str(), "firestore.query_invalid");
                assert_eq!(
                    fact(&error, "rule"),
                    Some(FactValue::Static(crate::text!("aggregations")))
                );
            }
        }
    }
    let mut query = query("orders");
    query.aggregations = vec![count(1), count(1)];
    assert_eq!(rule_of(&query), Some(QueryRule::AliasInvalid));
}

#[test]
fn a_document_name_as_a_string_is_refused() {
    covers!("FS-048");
    let name = name_field();
    let mut query = with_filter(Filter::Condition(Condition::field(
        name.clone(),
        FieldOperator::Equal,
        text("o1"),
    )));
    assert!(check_query(&query, Edition::Enterprise).is_err());
    query.filter = Some(Filter::Condition(Condition::field(
        name.clone(),
        FieldOperator::In,
        Value::Array(vec![reference(&this(), "orders/o1")]),
    )));
    assert_eq!(rule_of(&query), None);
    query.filter = None;
    query.orders = vec![Order::new(name, Direction::Ascending)];
    query.start_at = Some(Cursor {
        values: vec![Operand::Value(text("o1"))],
        before: true,
    });
    assert_eq!(rule_of(&query), Some(QueryRule::NameNotReference));
}

#[test]
fn a_list_operator_without_a_list_and_an_empty_group_are_refused() {
    covers!("FS-048");
    assert_eq!(
        rule_of(&with_filter(cond("a", FieldOperator::In, int(1)))),
        Some(QueryRule::OperandNotList)
    );
    assert_eq!(
        rule_of(&with_filter(and(vec![]))),
        Some(QueryRule::GroupEmpty)
    );
}

#[test]
fn groups_nest_five_levels_and_deeper_while_the_limits_hold() {
    covers!("FS-042");
    let mut filter = cond("a", FieldOperator::Equal, int(1));
    for level in 0..8 {
        filter = if level % 2 == 0 {
            and(vec![filter])
        } else {
            or(vec![filter])
        };
    }
    assert_eq!(filter.depth(), 8);
    let query = with_filter(filter);
    assert_eq!(check_query(&query, Edition::Standard), Ok(vec![]));
    let text = write_query(&query, Style::Compact);
    assert_eq!(read_query(text.as_bytes()), Ok(query));
}

// ---------------------------------------------------------------------------------------------
// FS-206.

#[test]
fn starts_with_expands_into_two_range_conditions() {
    covers!("FS-206");
    let a = field("a");
    assert_eq!(prefix_successor("p"), Some("q".to_owned()));
    assert_eq!(prefix_successor("ab"), Some("ac".to_owned()));
    assert_eq!(prefix_successor("a\u{10ffff}"), Some("b".to_owned()));
    assert_eq!(prefix_successor("\u{d7ff}"), Some("\u{e000}".to_owned()));
    assert_eq!(prefix_successor(""), None);
    assert_eq!(prefix_successor("\u{10ffff}\u{10ffff}"), None);
    assert_eq!(
        starts_with(&a, "p"),
        vec![
            Condition::field(a.clone(), FieldOperator::GreaterThanOrEqual, text("p")),
            Condition::field(a.clone(), FieldOperator::LessThan, text("q")),
        ]
    );
    assert_eq!(starts_with(&a, "").len(), 1);
    assert_eq!(
        between(&a, int(1).into(), int(5).into()),
        [
            Condition::field(a.clone(), FieldOperator::GreaterThanOrEqual, int(1)),
            Condition::field(a, FieldOperator::LessThanOrEqual, int(5)),
        ]
    );
}

#[test]
fn the_json_shows_the_expansion() {
    covers!("FS-206", "FS-050");
    let mut query = query("c");
    query.filter = Some(and(starts_with(&field("a"), "p")
        .into_iter()
        .map(Filter::Condition)
        .collect()));
    let text = write_query(&query, Style::Compact);
    assert!(text.contains(r#""op":"GREATER_THAN_OR_EQUAL","value":{"stringValue":"p"}"#));
    assert!(text.contains(r#""op":"LESS_THAN","value":{"stringValue":"q"}"#));
}

// ---------------------------------------------------------------------------------------------
// FS-209, FS-043, FS-207.

#[test]
fn the_order_sent_adds_inequality_fields_then_the_document_name() {
    covers!("FS-209");
    let mut query = with_filter(and(vec![
        cond("z", FieldOperator::GreaterThan, int(1)),
        cond("b", FieldOperator::NotIn, list(2)),
        unary("m", UnaryOperator::IsNotNull),
        cond("e", FieldOperator::Equal, int(1)),
    ]));
    query.orders = vec![
        Order::new(field("z"), Direction::Ascending),
        Order::new(field("y"), Direction::Descending),
    ];
    let order: Vec<(String, Direction)> = written_order(&query)
        .into_iter()
        .map(|order| (order.field.format(), order.direction))
        .collect();
    assert_eq!(
        order,
        vec![
            ("z".to_owned(), Direction::Ascending),
            ("y".to_owned(), Direction::Descending),
            ("b".to_owned(), Direction::Descending),
            ("m".to_owned(), Direction::Descending),
            ("__name__".to_owned(), Direction::Descending),
        ]
    );
    assert_eq!(added_orders(&query).len(), 3);
    // With no order, ascending; a query that names `__name__` gets it once.
    let mut query = with_filter(cond("a", FieldOperator::LessThan, int(1)));
    assert_eq!(
        written_order(&query),
        vec![
            Order::new(field("a"), Direction::Ascending),
            Order::new(name_field(), Direction::Ascending)
        ]
    );
    query.orders = vec![Order::new(name_field(), Direction::Descending)];
    assert_eq!(
        written_order(&query),
        vec![
            Order::new(name_field(), Direction::Descending),
            Order::new(field("a"), Direction::Descending)
        ]
    );
}

#[test]
fn the_builder_names_the_fields_a_result_must_hold() {
    covers!("FS-209");
    let mut query = with_filter(and(vec![
        cond("a", FieldOperator::NotEqual, int(1)),
        cond("b", FieldOperator::NotIn, list(1)),
        cond("c", FieldOperator::GreaterThan, int(1)),
    ]));
    query.orders = vec![
        Order::new(field("d"), Direction::Ascending),
        Order::new(field("a"), Direction::Ascending),
        Order::new(name_field(), Direction::Ascending),
    ];
    let fields: Vec<String> = fields_that_must_exist(&query)
        .iter()
        .map(FieldPath::format)
        .collect();
    assert_eq!(fields, vec!["d", "a", "b"]);
}

#[test]
fn start_after_this_document_makes_the_added_orders_the_users() {
    covers!("FS-303", "FS-209");
    let mut query = with_filter(cond("total", FieldOperator::GreaterThan, int(5)));
    query.orders = vec![Order::new(field("status"), Direction::Descending)];
    let row = document(
        "orders/o7",
        vec![("status", text("paid")), ("total", int(40))],
    );
    start_after_document(&mut query, &row, &this()).unwrap();
    assert_eq!(query.orders.len(), 3);
    assert_eq!(added_orders(&query), vec![]);
    assert_eq!(
        query.start_at,
        Some(Cursor {
            values: vec![
                Operand::Value(text("paid")),
                Operand::Value(int(40)),
                Operand::Value(reference(&this(), "orders/o7")),
            ],
            before: false,
        })
    );
    // Stored in that form.
    let written = write_query(&query, Style::Compact);
    assert_eq!(read_query(written.as_bytes()), Ok(query.clone()));
    let lacking = document("orders/o8", vec![("status", text("paid"))]);
    let error = start_after_document(&mut query, &lacking, &this()).unwrap_err();
    assert_eq!(
        fact(&error, "rule"),
        Some(FactValue::Static(crate::text!("cursor_field_missing")))
    );
}

#[test]
fn changing_an_order_cuts_the_cursors_before_it() {
    covers!("FS-303");
    let orders = vec![
        Order::new(field("a"), Direction::Ascending),
        Order::new(field("b"), Direction::Ascending),
        Order::new(field("c"), Direction::Ascending),
    ];
    let cursor = |count: i64| Cursor {
        values: (0..count).map(|index| Operand::Value(int(index))).collect(),
        before: true,
    };
    let mut query = query("orders");
    query.orders = orders.clone();
    query.start_at = Some(cursor(3));
    query.end_at = Some(cursor(1));
    // Adding an order at the end changes nothing.
    let mut longer = orders.clone();
    longer.push(Order::new(field("d"), Direction::Ascending));
    assert_eq!(set_orders(&mut query, longer), CursorChanges::default());
    // Moving `b` after `c`: values for `a` are kept.
    let moved = vec![orders[0].clone(), orders[2].clone(), orders[1].clone()];
    assert_eq!(
        set_orders(&mut query, moved),
        CursorChanges {
            start: CursorChange::Shortened,
            end: CursorChange::Unchanged
        }
    );
    assert_eq!(query.start_at, Some(cursor(1)));
    // A changed direction of the first order removes both.
    let flipped = vec![Order::new(field("a"), Direction::Descending)];
    assert_eq!(
        set_orders(&mut query, flipped),
        CursorChanges {
            start: CursorChange::Removed,
            end: CursorChange::Removed
        }
    );
    assert_eq!((query.start_at, query.end_at), (None, None));
}

// ---------------------------------------------------------------------------------------------
// FS-305, FS-303: document names.

#[test]
fn the_document_id_is_sent_as_the_full_name_under_the_collection() {
    covers!("FS-305");
    let target = Target::collection("users/u1/orders").unwrap();
    assert_eq!(
        document_name_value(&this(), &target, "o1"),
        Ok(reference(&this(), "users/u1/orders/o1"))
    );
    assert!(document_name_value(&this(), &target, "a/b").is_err());
    assert!(document_name_value(&this(), &target, "").is_err());
    let group = Target::group(vec![], "orders").unwrap();
    assert_eq!(
        document_name_value(&this(), &group, "users/u2/orders/o9"),
        Ok(reference(&this(), "users/u2/orders/o9"))
    );
    assert!(document_name_value(&this(), &group, "o9").is_err());
    let pattern = Target::collection("users/{uid}/orders").unwrap();
    assert!(document_name_value(&this(), &pattern, "o1").is_err());
}

#[test]
fn run_on_another_database_only_document_names_move() {
    covers!("FS-303");
    let mut query = with_filter(and(vec![
        cond(
            "__name__",
            FieldOperator::GreaterThan,
            reference(&this(), "orders/a"),
        ),
        cond(
            "__name__",
            FieldOperator::In,
            Value::Array(vec![reference(&this(), "orders/b")]),
        ),
        cond(
            "owner",
            FieldOperator::Equal,
            reference(&this(), "users/u1"),
        ),
    ]));
    query.orders = vec![
        Order::new(field("owner"), Direction::Ascending),
        Order::new(name_field(), Direction::Ascending),
    ];
    query.start_at = Some(Cursor {
        values: vec![
            Operand::Value(reference(&this(), "users/u1")),
            Operand::Value(reference(&this(), "orders/c")),
        ],
        before: true,
    });
    query.end_at = Some(Cursor {
        values: vec![
            Operand::Value(reference(&this(), "users/u2")),
            Operand::Value(reference(&this(), "orders/d")),
        ],
        before: false,
    });
    assert!(names_documents(&query));
    // Each place where a name stands counts alone, and a reference in another field is none.
    let mut plain = query.clone();
    plain.filter = Some(cond(
        "owner",
        FieldOperator::Equal,
        reference(&this(), "users/u1"),
    ));
    assert!(names_documents(&plain));
    plain.start_at = None;
    assert!(names_documents(&plain));
    if let Some(end) = &mut plain.end_at {
        end.values.truncate(1);
    }
    assert!(!names_documents(&plain));
    let moved = rebase_document_names(&query, &other());
    let conditions = moved.conditions();
    assert!(
        matches!(conditions[0], Condition::Field { operand: Operand::Value(value), .. } if *value == reference(&other(), "orders/a"))
    );
    assert!(
        matches!(conditions[1], Condition::Field { operand: Operand::Value(value), .. } if *value == Value::Array(vec![reference(&other(), "orders/b")]))
    );
    assert!(
        matches!(conditions[2], Condition::Field { operand: Operand::Value(value), .. } if *value == reference(&this(), "users/u1"))
    );
    let start = moved.start_at.unwrap();
    assert_eq!(
        start.values[0],
        Operand::Value(reference(&this(), "users/u1"))
    );
    assert_eq!(
        start.values[1],
        Operand::Value(reference(&other(), "orders/c"))
    );
    let end = moved.end_at.unwrap();
    assert_eq!(
        end.values,
        [
            Operand::Value(reference(&this(), "users/u2")),
            Operand::Value(reference(&other(), "orders/d")),
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// FS-057, FS-208: parameters.

fn parameterized(when_empty: WhenEmpty) -> Query {
    let mut query = Query::new(Target::collection("users/{uid}/orders").unwrap());
    query.parameters = vec![Parameter {
        name: "status".to_owned(),
        kind: Kind::String,
        when_empty,
    }];
    query.filter = Some(and(vec![
        Filter::Condition(Condition::field(
            field("status"),
            FieldOperator::Equal,
            Operand::Parameter("status".to_owned()),
        )),
        cond("total", FieldOperator::GreaterThan, int(1)),
    ]));
    query
}

fn uid() -> Answers {
    Answers {
        values: Default::default(),
        wildcards: [("uid".to_owned(), "u1".to_owned())].into_iter().collect(),
    }
}

#[test]
fn a_run_asks_for_each_parameter_and_wildcard() {
    covers!("FS-057", "FS-208");
    let query = parameterized(WhenEmpty::Error);
    assert!(query.needs_answers());
    let mut answers = uid();
    answers.values.insert("status".to_owned(), text("paid"));
    let runnable = resolve(&query, &answers).unwrap();
    assert!(!runnable.needs_answers());
    assert!(runnable.parameters.is_empty());
    assert_eq!(runnable.target.parent_text(), "users/u1");
    assert_eq!(
        runnable.conditions()[0],
        &Condition::field(field("status"), FieldOperator::Equal, text("paid"))
    );
    assert!(
        prepare_page(
            &runnable,
            &this(),
            &Page {
                page_size: 10,
                loaded: 0,
                after: None
            }
        )
        .is_ok()
    );
    assert!(
        prepare_page(
            &query,
            &this(),
            &Page {
                page_size: 10,
                loaded: 0,
                after: None
            }
        )
        .is_err()
    );
}

#[test]
fn an_empty_answer_is_an_error_or_drops_its_condition() {
    covers!("FS-208", "FS-057");
    let error = resolve(&parameterized(WhenEmpty::Error), &uid()).unwrap_err();
    assert_eq!(
        fact(&error, "rule"),
        Some(FactValue::Static(crate::text!("parameter_empty")))
    );
    assert_eq!(fact(&error, "position"), Some(FactValue::Unsigned(1)));
    let dropped = resolve(&parameterized(WhenEmpty::DropCondition), &uid()).unwrap();
    assert_eq!(
        dropped.filter,
        Some(and(vec![cond("total", FieldOperator::GreaterThan, int(1))]))
    );
    // A wildcard has no empty answer.
    let error = resolve(
        &parameterized(WhenEmpty::DropCondition),
        &Answers::default(),
    )
    .unwrap_err();
    assert_eq!(
        fact(&error, "rule"),
        Some(FactValue::Static(crate::text!("wildcard_empty")))
    );
    // A value of another type is refused.
    let mut answers = uid();
    answers.values.insert("status".to_owned(), int(1));
    let error = resolve(&parameterized(WhenEmpty::Error), &answers).unwrap_err();
    assert_eq!(
        fact(&error, "rule"),
        Some(FactValue::Static(crate::text!("parameter_type")))
    );
}

#[test]
fn a_dropped_cursor_parameter_cuts_the_cursor() {
    covers!("FS-208");
    let mut query = parameterized(WhenEmpty::DropCondition);
    query.filter = None;
    query.orders = vec![
        Order::new(field("a"), Direction::Ascending),
        Order::new(field("b"), Direction::Ascending),
    ];
    query.start_at = Some(Cursor {
        values: vec![
            Operand::Value(int(1)),
            Operand::Parameter("status".to_owned()),
        ],
        before: true,
    });
    query.end_at = Some(Cursor {
        values: vec![Operand::Parameter("status".to_owned())],
        before: true,
    });
    let resolved = resolve(&query, &uid()).unwrap();
    assert_eq!(
        resolved.start_at.unwrap().values,
        vec![Operand::Value(int(1))]
    );
    assert_eq!(resolved.end_at, None);
}

#[test]
fn an_empty_parameter_ends_its_cursor_and_is_never_skipped() {
    covers!("FS-057", "FS-303");
    let mut query = parameterized(WhenEmpty::DropCondition);
    query.filter = None;
    query.orders = ["a", "b", "c"]
        .map(|path| Order::new(field(path), Direction::Ascending))
        .to_vec();
    // A value after the empty one would otherwise stand for the order before its own.
    let cursor = Cursor {
        values: vec![
            Operand::Value(int(1)),
            Operand::Parameter("status".to_owned()),
            Operand::Value(int(3)),
        ],
        before: true,
    };
    query.start_at = Some(cursor.clone());
    query.end_at = Some(cursor);
    let resolved = resolve(&query, &uid()).unwrap();
    for cursor in [resolved.start_at, resolved.end_at] {
        assert_eq!(cursor.unwrap().values, [Operand::Value(int(1))]);
    }
}

#[test]
fn a_run_with_equal_json_and_answers_is_the_same_run() {
    covers!("FS-055");
    let query = parameterized(WhenEmpty::Error);
    let mut answers = uid();
    answers.values.insert("status".to_owned(), text("paid"));
    assert!(same_run(&query, &answers, &query.clone(), &answers.clone()));
    let mut other_answers = answers.clone();
    other_answers
        .wildcards
        .insert("uid".to_owned(), "u2".to_owned());
    assert!(!same_run(&query, &answers, &query, &other_answers));
    let mut other_query = query.clone();
    other_query.limit = Some(10);
    assert!(!same_run(&query, &answers, &other_query, &answers));
}

// ---------------------------------------------------------------------------------------------
// FS-044, FS-009: what a page sends.

#[test]
fn each_page_asks_for_the_page_size_or_what_is_left_of_the_limit() {
    covers!("FS-009");
    let mut query = query("orders");
    query.limit = Some(120);
    let limit_of = |query: &Query, loaded| {
        prepare_page(
            query,
            &this(),
            &Page {
                page_size: 50,
                loaded,
                after: None,
            },
        )
        .unwrap()
        .map(|page| page.request.structured_query.limit)
    };
    assert_eq!(limit_of(&query, 0), Some(Some(50)));
    assert_eq!(limit_of(&query, 100), Some(Some(20)));
    assert_eq!(limit_of(&query, 119), Some(Some(1)));
    assert_eq!(limit_of(&query, 120), None);
    query.limit = None;
    assert_eq!(limit_of(&query, 5_000), Some(Some(50)));
}

#[test]
fn the_next_page_starts_after_the_last_document_with_the_written_order() {
    covers!("FS-303", "FS-209", "FS-009");
    let mut query = with_filter(and(vec![
        cond("total", FieldOperator::GreaterThan, int(5)),
        cond(
            "__name__",
            FieldOperator::NotEqual,
            reference(&this(), "orders/x"),
        ),
    ]));
    query.orders = vec![Order::new(field("status"), Direction::Descending)];
    query.offset = Some(3);
    let user_start = Cursor {
        values: vec![Operand::Value(text("z"))],
        before: true,
    };
    let user_end = Cursor {
        values: vec![Operand::Value(text("a"))],
        before: false,
    };
    query.start_at = Some(user_start);
    query.end_at = Some(user_end);
    query.projection = Some(vec![field("label")]);
    let first = prepare_page(
        &query,
        &other(),
        &Page {
            page_size: 25,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap();
    let sent = &first.request.structured_query;
    assert_eq!(
        first.request.parent,
        "projects/demo-project/databases/other-db/documents"
    );
    let order: Vec<String> = sent
        .order_by
        .iter()
        .map(|order| order.field.format())
        .collect();
    // `__name__` last, after the inequality field, though it has an inequality of its own
    // (FS-044, KC-111).
    assert_eq!(order, vec!["status", "total", "__name__"]);
    assert!(
        sent.order_by
            .iter()
            .all(|order| order.direction == Direction::Descending)
    );
    assert_eq!(sent.offset, Some(3));
    assert_eq!(sent.start_at.as_ref().unwrap().values, vec![text("z")]);
    assert_eq!(sent.end_at.as_ref().unwrap().values, vec![text("a")]);
    // The fields of the order join the projection, but `__name__`; they are not shown.
    let select: Vec<String> = sent
        .select
        .as_ref()
        .unwrap()
        .fields
        .iter()
        .map(FieldPath::format)
        .collect();
    assert_eq!(select, vec!["label", "status", "total"]);
    assert_eq!(first.hidden_fields, vec![field("status"), field("total")]);
    // The name of the condition moved into the database of the request.
    let wire::WireFilter::Composite(composite) = sent.filter.as_ref().unwrap() else {
        panic!("not a composite filter");
    };
    let wire::WireFilter::Field(name_filter) = &composite.filters[1] else {
        panic!("not a field filter");
    };
    assert_eq!(name_filter.value, reference(&other(), "orders/x"));
    // The next page.
    let last = document(
        "orders/o9",
        vec![("status", text("paid")), ("total", int(40))],
    );
    let next = prepare_page(
        &query,
        &other(),
        &Page {
            page_size: 25,
            loaded: 25,
            after: Some(&last),
        },
    )
    .unwrap()
    .unwrap();
    let sent = &next.request.structured_query;
    assert_eq!(sent.offset, None);
    let start = sent.start_at.as_ref().unwrap();
    assert!(!start.before);
    assert_eq!(
        start.values,
        vec![text("paid"), int(40), reference(&other(), "orders/o9")]
    );
    assert!(start.values.len() <= sent.order_by.len());
    assert_eq!(sent.end_at.as_ref().unwrap().values, vec![text("a")]);
}

#[test]
fn a_query_with_no_order_pages_by_the_document_name() {
    covers!("FS-303", "FS-009");
    let query = Query::new(
        Target::group(
            vec![
                ParentSegment::Id("users".to_owned()),
                ParentSegment::Id("u1".to_owned()),
            ],
            "orders",
        )
        .unwrap(),
    );
    let last = document("users/u1/orders/o3", vec![]);
    let page = prepare_page(
        &query,
        &this(),
        &Page {
            page_size: 10,
            loaded: 10,
            after: Some(&last),
        },
    )
    .unwrap()
    .unwrap();
    let sent = &page.request.structured_query;
    assert_eq!(
        page.request.parent,
        "projects/demo-project/databases/(default)/documents/users/u1"
    );
    assert!(sent.from[0].all_descendants);
    assert_eq!(sent.order_by.len(), 1);
    assert_eq!(
        sent.start_at.as_ref().unwrap().values,
        vec![reference(&this(), "users/u1/orders/o3")]
    );
    assert_eq!(sent.select, None);
}

#[test]
fn an_aggregation_sends_the_query_as_built() {
    covers!("FS-047");
    let mut query = every_member();
    query.parameters.clear();
    query.filter = Some(cond("total", FieldOperator::GreaterThan, int(1)));
    query.target = Target::collection("orders").unwrap();
    query.start_at = None;
    query.end_at = None;
    let request = prepare_aggregation(&query, &this()).unwrap();
    let sent = &request.structured_aggregation_query;
    assert_eq!(sent.aggregations.len(), 3);
    assert_eq!(sent.structured_query.order_by.len(), 2);
    assert_eq!(sent.structured_query.limit, Some(50));
    query.aggregations.clear();
    assert!(prepare_aggregation(&query, &this()).is_err());
}

// ---------------------------------------------------------------------------------------------
// FS-053, UX-202: the local filter and sort.

#[test]
fn a_missing_field_matches_no_condition_and_not_equal_never_matches_null() {
    covers!("FS-053");
    let empty = document("c/none", vec![]);
    let null = document("c/null", vec![("a", Value::Null)]);
    for op in FieldOperator::ALL {
        let operand = if op.takes_list() { list(2) } else { int(1) };
        let condition = Condition::field(field("a"), op, operand);
        assert!(!condition_matches(&condition, &empty, &this()), "{op:?}");
    }
    for op in UnaryOperator::ALL {
        let condition = Condition::Unary {
            field: field("a"),
            op,
        };
        assert!(!condition_matches(&condition, &empty, &this()), "{op:?}");
    }
    let not_equal = Condition::field(field("a"), FieldOperator::NotEqual, int(1));
    assert!(!condition_matches(&not_equal, &null, &this()));
    let not_null = Condition::Unary {
        field: field("a"),
        op: UnaryOperator::IsNotNull,
    };
    assert!(!condition_matches(&not_null, &null, &this()));
    let is_null = Condition::Unary {
        field: field("a"),
        op: UnaryOperator::IsNull,
    };
    assert!(condition_matches(&is_null, &null, &this()));
}

#[test]
fn field_values_are_found_through_maps_and_the_name_is_a_reference() {
    covers!("UX-202");
    let inner: Map = [("b".to_owned(), int(2))].into_iter().collect();
    let row = document("c/d", vec![("a", Value::Map(inner)), ("s", text("x"))]);
    assert_eq!(
        field_value(&row, &field("a.b"), &this()),
        Some(Cow::Owned(int(2)))
    );
    assert_eq!(field_value(&row, &field("s.b"), &this()), None);
    assert_eq!(
        field_value(&row, &name_field(), &this()).map(Cow::into_owned),
        Some(reference(&this(), "c/d"))
    );
}

/// A condition that is not finished, or whose value has not the type its operator takes, hides
/// every row rather than showing one that does not match.
#[test]
fn a_condition_without_a_usable_value_matches_no_row() {
    covers!("FS-053");
    let row = document("c/d", vec![("a", int(1)), ("l", list(2))]);
    let matches = |path: &str, op, operand: Operand| {
        condition_matches(&Condition::field(field(path), op, operand), &row, &this())
    };
    for op in FieldOperator::ALL {
        assert!(!matches("a", op, Operand::Parameter("p".to_owned())));
    }
    assert!(matches("a", FieldOperator::In, list(2).into()));
    assert!(!matches("a", FieldOperator::In, int(1).into()));
    assert!(matches("a", FieldOperator::NotIn, list(1).into()));
    assert!(!matches("a", FieldOperator::NotIn, int(2).into()));
    assert!(matches("l", FieldOperator::ArrayContains, int(1).into()));
    assert!(!matches("a", FieldOperator::ArrayContains, int(1).into()));
    assert!(matches(
        "l",
        FieldOperator::ArrayContainsAny,
        list(1).into()
    ));
    assert!(!matches(
        "l",
        FieldOperator::ArrayContainsAny,
        int(1).into()
    ));
}

#[test]
fn a_sort_by_id_goes_either_way_and_nan_comes_before_every_number() {
    covers!("UX-202");
    let rows = vec![
        document("c/10", vec![("a", int(0))]),
        document("c/b", vec![("a", Value::Double(f64::NAN))]),
        document("c/9", vec![("a", Value::Double(-1.5))]),
        document("c/a", vec![]),
        document("c/c", vec![]),
    ];
    let sorted = |keys: &[(SortColumn, Direction)]| {
        let keys: Vec<SortKey> = keys
            .iter()
            .map(|(column, direction)| SortKey {
                column: column.clone(),
                direction: *direction,
            })
            .collect();
        let mut rows = rows.clone();
        sort_documents(&mut rows, &keys, &this());
        rows.iter()
            .map(|row| row.path.id().to_owned())
            .collect::<Vec<_>>()
    };
    let by_id = |direction| (SortColumn::Id, direction);
    assert_eq!(
        sorted(&[by_id(Direction::Ascending)]),
        ["9", "10", "a", "b", "c"]
    );
    assert_eq!(
        sorted(&[by_id(Direction::Descending)]),
        ["c", "b", "a", "10", "9"]
    );
    // Two rows without the field are equal under it, so the next key orders them.
    assert_eq!(
        sorted(&[
            (SortColumn::Field(field("a")), Direction::Ascending),
            by_id(Direction::Descending),
        ]),
        ["c", "a", "b", "9", "10"]
    );
}

#[test]
fn identifiers_of_digits_sort_first_by_value() {
    covers!("UX-202");
    let mut ids = vec!["b", "10", "9", "a", "010", "2", "_x", "B"];
    ids.sort_by(|left, right| compare_ids(left, right));
    assert_eq!(ids, vec!["2", "9", "010", "10", "B", "_x", "a", "b"]);
}

#[test]
fn a_sort_of_several_columns_is_stable_and_puts_absent_first() {
    covers!("UX-202");
    let rows = vec![
        document("c/1", vec![("a", int(2)), ("b", text("x"))]),
        document("c/2", vec![("a", Value::Double(1.0)), ("b", text("y"))]),
        document("c/3", vec![("b", text("z"))]),
        document("c/4", vec![("a", Value::Null), ("b", text("x"))]),
        document("c/5", vec![("a", int(2)), ("b", text("w"))]),
        document("c/6", vec![("a", int(1)), ("b", text("y"))]),
    ];
    let keys = vec![
        SortKey {
            column: SortColumn::Field(field("a")),
            direction: Direction::Descending,
        },
        SortKey {
            column: SortColumn::Field(field("b")),
            direction: Direction::Ascending,
        },
    ];
    let mut sorted = rows.clone();
    sort_documents(&mut sorted, &keys, &this());
    let ids: Vec<&str> = sorted.iter().map(|row| row.path.id()).collect();
    // Absent first in either direction; 1.0 and 1 equal, kept in loaded order.
    assert_eq!(ids, vec!["3", "5", "1", "2", "6", "4"]);
    let ascending = vec![SortKey {
        column: SortColumn::Field(field("a")),
        direction: Direction::Ascending,
    }];
    let mut sorted = rows;
    sort_documents(&mut sorted, &ascending, &this());
    let ids: Vec<&str> = sorted.iter().map(|row| row.path.id()).collect();
    assert_eq!(ids, vec!["3", "4", "2", "6", "1", "5"]);
}

#[test]
fn an_id_shaped_like_a_wildcard_is_written_with_one_more_brace_and_read_back_without_it() {
    covers!("FS-303");
    let id = |text: &str| ParentSegment::Id(text.to_owned());
    let wildcard = |name: &str| ParentSegment::Wildcard(name.to_owned());
    let mut target = Target::collection("users/{uid}/orders").unwrap();
    target.parent = vec![id("users"), id("{uid}"), id("{x}"), wildcard("uid")];
    assert!(target.is_well_formed());
    // The ID `{uid}` is written `{{uid}}`; the wildcard stays `{uid}`.
    assert_eq!(target.parent_text(), "users/{{uid}}/{{x}}/{uid}");
    let query = Query::new(target.clone());
    let text = write_query(&query, Style::Compact);
    assert!(
        text.contains(r#""parent":"users/{{uid}}/{{x}}/{uid}""#),
        "{text}"
    );
    let read = read_query(text.as_bytes()).unwrap();
    assert_eq!(read.target.parent, target.parent);
    assert_eq!(read.target.wildcards(), ["uid"]);
    // Each form of a segment, one brace more or fewer.
    for (text, segment) in [
        ("{uid}", Some(wildcard("uid"))),
        ("{{uid}}", Some(id("{uid}"))),
        ("{{{uid}}}", Some(id("{{uid}}"))),
        ("{{}}", Some(id("{}"))),
        ("{}", None),
        ("{{}", None),
        ("{a b}", None),
        ("{", Some(id("{"))),
        ("a}", Some(id("a}"))),
        ("", None),
        ("a/b", None),
    ] {
        assert_eq!(ParentSegment::parse(text), segment, "{text}");
        if let Some(segment) = segment {
            assert_eq!(segment.format(), text);
        }
    }
    // The request sends the ID itself, unescaped, as part of the parent's name.
    let mut target = Target::collection("users/x/orders").unwrap();
    target.parent = vec![id("users"), id("{uid}")];
    let page = prepare_page(
        &Query::new(target),
        &this(),
        &Page {
            page_size: 10,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        page.request.parent,
        "projects/demo-project/databases/(default)/documents/users/{uid}"
    );
    // A wildcard's answer is an ID as the user entered it, braces and all.
    let mut query = Query::new(Target::collection("users/{uid}/orders").unwrap());
    query.target.parent = vec![id("users"), wildcard("uid")];
    let mut answers = Answers::default();
    answers
        .wildcards
        .insert("uid".to_owned(), "{uid}".to_owned());
    let resolved = resolve(&query, &answers).unwrap();
    assert_eq!(resolved.target.parent, [id("users"), id("{uid}")]);
}

#[test]
fn a_refused_value_inside_a_query_text_names_its_place_down_to_the_value() {
    covers!("FS-303", "FS-210");
    let text = r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{
        "from":[{"collectionId":"c"}],
        "where":{"fieldFilter":{"field":{"fieldPath":"a"},"op":"EQUAL","value":
            {"mapValue":{"fields":{"secretName":{"arrayValue":{"values":[
                {"nullValue":null},{"integerValue":"+1"}]}}}}}}}}}"#;
    let Err(QueryTextError::Parts { parts, .. }) = read_query(text.as_bytes()) else {
        panic!("not refused by its parts");
    };
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].rule, PartRule::ValueInvalid);
    let member = |name: &str| Step::Member(name.to_owned());
    assert_eq!(
        parts[0].place,
        [
            member("structuredQuery"),
            member("where"),
            member("fieldFilter"),
            member("value"),
            member("mapValue"),
            member("fields"),
            member("secretName"),
            member("arrayValue"),
            member("values"),
            Step::Index(1),
        ]
    );
    // The error and the debug form name neither the field nor the value.
    let shown = format!(
        "{:?} {:?}",
        parts[0],
        QueryTextError::Parts {
            parts: parts.clone(),
            more: 0
        }
        .to_error()
    );
    assert!(!shown.contains("secretName"), "{shown}");
}

fn pasted_parent(parent: &str) -> String {
    format!(r#"{{"parent":"{parent}","structuredQuery":{{"from":[{{"collectionId":"orders"}}]}}}}"#)
}

#[test]
fn a_pasted_rest_parent_names_documents_by_their_ids_and_never_holds_a_wildcard() {
    covers!("FS-210", "FS-303");
    // A resource name: `{uid}` is the document's ID as it is, never a wildcard to ask for.
    let body = pasted_parent("projects/demo-project/databases/(default)/documents/users/{uid}");
    let query = read_pasted(body.as_bytes(), &this()).unwrap();
    assert_eq!(
        query.target.parent,
        [
            ParentSegment::Id("users".to_owned()),
            ParentSegment::Id("{uid}".to_owned())
        ]
    );
    assert!(query.target.wildcards().is_empty());
    // Nor is `{{uid}}` read with a brace fewer: the doubling is the query JSON's alone.
    let body = pasted_parent("projects/demo-project/databases/(default)/documents/users/{{uid}}");
    let query = read_pasted(body.as_bytes(), &this()).unwrap();
    assert_eq!(
        query.target.parent[1],
        ParentSegment::Id("{{uid}}".to_owned())
    );
    // Written as query JSON, it reads back as the same document.
    let text = write_query(&query, Style::Compact);
    assert_eq!(read_query(text.as_bytes()), Ok(query));
}

#[test]
fn a_pasted_parent_whose_database_is_not_an_id_is_refused_at_the_parent() {
    covers!("FS-210", "FS-303");
    let body = pasted_parent("projects/demo-project/databases/Not A Database!/documents");
    let Err(QueryTextError::Parts { parts, .. }) = read_pasted(body.as_bytes(), &this()) else {
        panic!("a database ID KC-522 refuses was read");
    };
    assert_eq!(parts[0].rule, PartRule::DatabaseInvalid);
    assert_eq!(parts[0].place, [Step::Member("parent".to_owned())]);
    // Another valid database of this project is kept as the query's `database`, and reads back.
    let body = pasted_parent("projects/demo-project/databases/other-db/documents");
    let query = read_pasted(body.as_bytes(), &this()).unwrap();
    assert_eq!(query.database.as_deref(), Some("other-db"));
    let text = write_query(&query, Style::Compact);
    assert_eq!(read_query(text.as_bytes()), Ok(query));
}

#[test]
fn an_id_kc_517_refuses_is_refused_in_a_parent_a_wildcard_answer_and_a_collection_id() {
    covers!("FS-303", "FS-057");
    let text = |parent: &str, collection: &str| {
        format!(
            r#"{{"firecraft":"query","formatVersion":1,"parent":"{parent}","structuredQuery":{{"from":[{{"collectionId":"{collection}"}}]}}}}"#
        )
    };
    let long = "x".repeat(1501);
    for parent in [
        "users/..",
        "users/.",
        "users/__x__",
        "../a",
        &format!("users/{long}"),
    ] {
        let Err(QueryTextError::Parts { parts, .. }) =
            read_query(text(parent, "orders").as_bytes())
        else {
            panic!("{parent} was read");
        };
        assert_eq!(parts[0].rule, PartRule::ParentInvalid, "{parent}");
    }
    // In a doubled-brace ID, the ID within is judged.
    assert!(read_query(text("users/{{x}}", "orders").as_bytes()).is_ok());
    for collection in ["..", ".", "__x__"] {
        let Err(QueryTextError::Parts { parts, .. }) = read_query(text("", collection).as_bytes())
        else {
            panic!("{collection} was read");
        };
        assert_eq!(parts[0].rule, PartRule::FromInvalid, "{collection}");
    }
    // A pasted REST parent likewise.
    for id in ["..", "."] {
        let body = pasted_parent(&format!(
            "projects/demo-project/databases/(default)/documents/users/{id}"
        ));
        assert!(read_pasted(body.as_bytes(), &this()).is_err(), "{id}");
    }
    // A wildcard's answer of `..` or `.` is refused, so that the request's parent never ends
    // in a step a URL would fold away.
    let query = Query::new(Target::collection("users/{uid}/orders").unwrap());
    for answer in ["..", ".", "", "a/b", "__x__"] {
        let mut answers = Answers::default();
        answers
            .wildcards
            .insert("uid".to_owned(), answer.to_owned());
        let error = resolve(&query, &answers).unwrap_err();
        assert_eq!(error.code().as_str(), "firestore.query_invalid", "{answer}");
        assert_eq!(
            fact(&error, "rule"),
            Some(FactValue::Static(crate::text!("wildcard_empty"))),
            "{answer}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// FS-048, FS-042, FS-043, FS-303: what the checks before sending refuse, and that they stay
// linear.

fn two_way_or() -> Filter {
    or(vec![
        cond("a", FieldOperator::Equal, int(1)),
        cond("b", FieldOperator::Equal, int(2)),
    ])
}

/// The disjunctions joined while `check` runs on this thread.
fn joined_while(check: impl FnOnce()) -> u64 {
    super::checks::JOINED.with(|joined| joined.set(0));
    check();
    super::checks::JOINED.with(std::cell::Cell::get)
}

#[test]
fn the_check_never_builds_the_normal_form_of_a_query_it_refuses() {
    covers!("FS-048");
    // 200 two-way OR groups: 2^200 disjunctions, refused by their count alone.
    let mut groups: Vec<Filter> = (0..200).map(|_| two_way_or()).collect();
    let query = with_filter(and(groups.clone()));
    let started = std::time::Instant::now();
    let joined = joined_while(|| {
        let rules: Vec<QueryRule> = query_violations(&query).iter().map(|v| v.rule).collect();
        assert!(rules.contains(&QueryRule::Disjunctions), "{rules:?}");
    });
    assert_eq!(joined, 0);
    // The same with an empty group after them, which makes the exact count 0: the empty group
    // is refused, and the form is still not built.
    groups.push(or(Vec::new()));
    let query = with_filter(and(groups));
    let joined = joined_while(|| {
        let rules: Vec<QueryRule> = query_violations(&query).iter().map(|v| v.rule).collect();
        assert!(rules.contains(&QueryRule::GroupEmpty), "{rules:?}");
        let refused = check_query(&query, Edition::Enterprise).unwrap_err();
        assert_eq!(
            fact(&refused, "rule"),
            Some(FactValue::Static(crate::text!("group_empty")))
        );
    });
    assert_eq!(joined, 0);
    // Generous for a loaded machine: the exponential form took seconds at 20 groups.
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    // A form within the limit is still built, and its rules checked.
    let query = with_filter(and(vec![
        two_way_or(),
        or(vec![
            cond("t", FieldOperator::ArrayContains, int(1)),
            cond("u", FieldOperator::ArrayContains, int(2)),
        ]),
        cond("v", FieldOperator::ArrayContains, int(3)),
    ]));
    let joined = joined_while(|| {
        assert_eq!(rule_of(&query), Some(QueryRule::ArrayContainsTwice));
    });
    assert!(joined > 0);
}

fn nested(levels: usize) -> Filter {
    let mut filter = cond("a", FieldOperator::Equal, int(1));
    for _ in 0..levels {
        filter = and(vec![filter]);
    }
    filter
}

#[test]
fn a_query_whose_json_would_nest_deeper_than_its_reader_takes_is_refused() {
    covers!("FS-042", "FS-303");
    // The deepest nesting of groups that still reads back is accepted and reads back; one more
    // group is refused before it is sent or saved, on every edition.
    let deepest = (0..40)
        .rev()
        .find(|levels| check_query(&with_filter(nested(*levels)), Edition::Standard).is_ok())
        .unwrap();
    assert!(deepest >= 5, "FS-042 sets a minimum of 5 levels");
    let query = with_filter(nested(deepest));
    let text = write_query(&query, Style::Compact);
    assert_eq!(read_query(text.as_bytes()), Ok(query));
    let deeper = with_filter(nested(deepest + 1));
    let text = write_query(&deeper, Style::Compact);
    assert!(matches!(
        read_query(text.as_bytes()),
        Err(QueryTextError::Read(ReadError::TooDeep(_)))
    ));
    for edition in [Edition::Standard, Edition::Enterprise] {
        let refused = check_query(&deeper, edition).unwrap_err();
        assert_eq!(
            fact(&refused, "rule"),
            Some(FactValue::Static(crate::text!("too_deep")))
        );
        assert_eq!(fact(&refused, "limit"), Some(FactValue::Unsigned(64)));
    }
    // A deep value counts as deep groups do: it is measured in the form that is written.
    let mut value = int(1);
    for _ in 0..30 {
        let mut map = Map::new();
        map.insert("k", value);
        value = Value::Map(map);
    }
    let query = with_filter(cond("a", FieldOperator::Equal, value));
    assert_eq!(rule_of(&query), Some(QueryRule::TooDeep));
}

/// The same nesting of a value, fed to each reader of one: Typed JSON and the REST converter
/// read 64 levels and refuse the 65th, as the model counts them; the query JSON, whose text is
/// bounded at 64 levels of its own, is refused by its check exactly where its reader would
/// refuse it, never later (SEC-061, FS-303).
#[test]
fn the_same_nesting_is_bounded_alike_by_every_reader_of_a_value() {
    covers!("SEC-061", "FS-303");
    let this = this();
    let nested = |levels: usize| {
        let mut value = int(1);
        for _ in 0..levels {
            value = Value::Array(vec![value]);
        }
        value
    };
    for levels in [
        crate::firestore::MAX_VALUE_DEPTH,
        crate::firestore::MAX_VALUE_DEPTH + 1,
    ] {
        let value = nested(levels);
        let accepted = levels <= crate::firestore::MAX_VALUE_DEPTH;
        let typed = crate::typed_json::encode(&value, &this);
        assert_eq!(
            crate::typed_json::decode(&typed, &this).is_ok(),
            accepted,
            "Typed JSON, {levels}"
        );
        let wire = rest::write_value(&value);
        assert_eq!(rest::read_value(&wire).is_ok(), accepted, "REST, {levels}");
    }
    let mut deepest_in_a_query = 0;
    for levels in 0..=crate::firestore::MAX_VALUE_DEPTH + 1 {
        let query = with_filter(cond("a", FieldOperator::Equal, nested(levels)));
        let checked = check_query(&query, Edition::Enterprise).is_ok();
        let text = write_query(&query, Style::Compact);
        assert_eq!(read_query(text.as_bytes()).is_ok(), checked, "{levels}");
        if checked {
            deepest_in_a_query = levels;
        }
    }
    assert!(deepest_in_a_query < crate::firestore::MAX_VALUE_DEPTH);
}

#[test]
fn a_vector_parameter_is_refused_and_never_written_as_a_map() {
    covers!("FS-303");
    let mut query = query("orders");
    query.parameters = vec![Parameter {
        name: "v".to_owned(),
        kind: Kind::Vector,
        when_empty: WhenEmpty::Error,
    }];
    query.filter = Some(Filter::Condition(Condition::field(
        field("embedding"),
        FieldOperator::Equal,
        Operand::Parameter("v".to_owned()),
    )));
    for edition in [Edition::Standard, Edition::Enterprise] {
        let refused = check_query(&query, edition).unwrap_err();
        assert_eq!(
            fact(&refused, "rule"),
            Some(FactValue::Static(crate::text!("parameter_vector")))
        );
    }
    let text = write_query(&query, Style::Compact);
    assert!(!text.contains("mapValue"), "{text}");
    let Err(QueryTextError::Parts { parts, .. }) = read_query(text.as_bytes()) else {
        panic!("a vector parameter was read");
    };
    assert_eq!(parts[0].rule, PartRule::ParameterInvalid);
    // Nor is the vector's REST name read as a parameter's type where one is declared.
    let declared = r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{"from":[{"collectionId":"orders"}]},"parameters":[{"name":"v","type":"vectorValue"}]}"#;
    assert!(read_query(declared.as_bytes()).is_err());
}

#[test]
fn the_check_applies_the_ranges_the_reader_applies() {
    covers!("FS-048", "FS-303");
    let cases: Vec<(Query, StaticText)> = vec![
        (
            Query {
                limit: Some(0),
                ..query("orders")
            },
            crate::text!("limit_range"),
        ),
        (
            Query {
                limit: Some(MAX_LIMIT + 1),
                ..query("orders")
            },
            crate::text!("limit_range"),
        ),
        (
            Query {
                offset: Some(i32::MAX as u32 + 1),
                ..query("orders")
            },
            crate::text!("offset_range"),
        ),
        (
            Query {
                aggregations: vec![Aggregation {
                    alias: None,
                    function: AggregationFunction::Count { up_to: Some(0) },
                }],
                ..query("orders")
            },
            crate::text!("up_to_range"),
        ),
        (
            Query {
                start_at: Some(Cursor {
                    values: vec![Operand::Value(int(1))],
                    before: true,
                }),
                ..query("orders")
            },
            crate::text!("cursor_too_long"),
        ),
    ];
    for (query, rule) in cases {
        for edition in [Edition::Standard, Edition::Enterprise] {
            let refused = check_query(&query, edition).unwrap_err();
            assert_eq!(fact(&refused, "rule"), Some(FactValue::Static(rule)));
        }
        // What the check refuses, the reader refuses too.
        let text = write_query(&query, Style::Compact);
        assert!(read_query(text.as_bytes()).is_err(), "{rule:?}");
    }
    // At the bounds, both accept.
    let mut query = query("orders");
    query.limit = Some(MAX_LIMIT);
    query.offset = Some(i32::MAX as u32);
    query.aggregations = vec![Aggregation {
        alias: None,
        function: AggregationFunction::Count { up_to: Some(1) },
    }];
    assert_eq!(check_query(&query, Edition::Standard), Ok(vec![]));
    let text = write_query(&query, Style::Compact);
    assert_eq!(read_query(text.as_bytes()), Ok(query));
}

#[test]
fn a_page_size_outside_ten_to_a_thousand_is_refused() {
    covers!("FS-009");
    let page = |size| {
        prepare_page(
            &query("orders"),
            &this(),
            &Page {
                page_size: size,
                loaded: 0,
                after: None,
            },
        )
    };
    for size in [0, 1, 9, 1_001, u32::MAX] {
        let refused = page(size).unwrap_err();
        assert_eq!(refused.code().as_str(), "firestore.query_invalid");
        assert_eq!(
            fact(&refused, "rule"),
            Some(FactValue::Static(crate::text!("page_size")))
        );
    }
    for size in [MIN_PAGE_SIZE, 50, MAX_PAGE_SIZE] {
        let prepared = page(size).unwrap().unwrap();
        assert_eq!(prepared.request.structured_query.limit, Some(size));
    }
}

#[test]
fn an_unknown_parameter_is_named_by_its_position_among_those_used() {
    covers!("FS-057");
    let mut query = query("orders");
    query.parameters = vec![Parameter {
        name: "known".to_owned(),
        kind: Kind::Integer,
        when_empty: WhenEmpty::Error,
    }];
    query.filter = Some(and(vec![
        Filter::Condition(Condition::field(
            field("a"),
            FieldOperator::Equal,
            Operand::Parameter("known".to_owned()),
        )),
        Filter::Condition(Condition::field(
            field("b"),
            FieldOperator::Equal,
            Operand::Parameter("known".to_owned()),
        )),
        Filter::Condition(Condition::field(
            field("c"),
            FieldOperator::Equal,
            Operand::Parameter("stranger".to_owned()),
        )),
    ]));
    let refused = resolve(&query, &Answers::default()).unwrap_err();
    assert_eq!(
        fact(&refused, "rule"),
        Some(FactValue::Static(crate::text!("parameter_unknown")))
    );
    assert_eq!(fact(&refused, "position"), Some(FactValue::Unsigned(2)));
    assert!(!format!("{refused:?} {refused}").contains("stranger"));
}

#[test]
fn a_document_name_stored_with_another_database_is_compared_in_this_one() {
    covers!("FS-053", "FS-303");
    let loaded = document("orders/o1", vec![("a", int(1))]);
    for (op, operand) in [
        (FieldOperator::Equal, reference(&other(), "orders/o1")),
        (
            FieldOperator::In,
            Value::Array(vec![reference(&other(), "orders/o1")]),
        ),
        (
            FieldOperator::GreaterThanOrEqual,
            reference(&other(), "orders/o0"),
        ),
    ] {
        let condition = Condition::field(name_field(), op, operand);
        assert!(condition_matches(&condition, &loaded, &this()), "{op:?}");
    }
    // Any other reference is compared as it is.
    let condition = Condition::field(
        field("a"),
        FieldOperator::Equal,
        reference(&other(), "orders/o1"),
    );
    let holding = document("orders/o2", vec![("a", reference(&this(), "orders/o1"))]);
    assert!(!condition_matches(&condition, &holding, &this()));
}

#[test]
fn the_document_name_is_written_last_after_the_inequality_fields() {
    covers!("FS-044", "FS-209");
    // `_` sorts before lower-case letters: were `__name__` placed among the inequality fields,
    // it would come before `total`.
    let query = with_filter(and(vec![
        cond("total", FieldOperator::GreaterThan, int(5)),
        cond(
            "__name__",
            FieldOperator::NotEqual,
            reference(&this(), "orders/x"),
        ),
    ]));
    let order: Vec<String> = written_order(&query)
        .iter()
        .map(|order| order.field.format())
        .collect();
    assert_eq!(order, vec!["total", "__name__"]);
    // The page cursor follows the same order.
    let last = document("orders/o9", vec![("total", int(40))]);
    let next = prepare_page(
        &query,
        &this(),
        &Page {
            page_size: 10,
            loaded: 10,
            after: Some(&last),
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        next.request.structured_query.start_at.unwrap().values,
        vec![int(40), reference(&this(), "orders/o9")]
    );
}

// ---------------------------------------------------------------------------------------------
// FS-044, FS-045: what is asked for and what is shown.

/// The fields the first page of `query` selects, and those its view leaves out.
fn selected(query: &Query) -> (Option<Vec<String>>, Vec<String>) {
    let formats = |fields: &[FieldPath]| fields.iter().map(FieldPath::format).collect();
    let page = prepare_page(
        query,
        &this(),
        &Page {
            page_size: 10,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap();
    let select = page.request.structured_query.select;
    (
        select.map(|select| formats(&select.fields)),
        formats(&page.hidden_fields),
    )
}

#[test]
fn a_select_that_names_no_field_returns_the_whole_document() {
    covers!("FS-044", "FS-210", "FS-303");
    for select in [r#"{}"#, r#"{"fields":[]}"#] {
        let text = format!(
            r#"{{"from":[{{"collectionId":"c"}}],"select":{select},"orderBy":[{{"field":{{"fieldPath":"a"}}}}]}}"#
        );
        let query = read_pasted(text.as_bytes(), &this()).unwrap();
        assert_eq!(query.projection, None, "{select}");
        assert_eq!(selected(&query), (None, vec![]), "{select}");
    }
    // The same for a query built with an empty list: nothing narrows it on the way out.
    let mut query = query("c");
    query.orders = vec![Order::new(field("a"), Direction::Ascending)];
    query.projection = Some(Vec::new());
    assert_eq!(query.projected_fields(), None);
    assert_eq!(selected(&query), (None, vec![]));
    assert!(!write_query(&query, Style::Compact).contains("select"));
    query.aggregations = vec![Aggregation {
        alias: None,
        function: AggregationFunction::Count { up_to: None },
    }];
    let sent = prepare_aggregation(&query, &this()).unwrap();
    let sent = sent.structured_aggregation_query.structured_query;
    assert_eq!(sent.select, None);
}

#[test]
fn a_field_the_user_asked_for_is_never_left_out_of_the_view() {
    covers!("FS-044");
    let strings = |fields: &[&str]| fields.iter().map(|&f| f.to_owned()).collect::<Vec<_>>();
    for (projected, ordered, select, hidden) in [
        // Inside a projected map, at any depth: returned with it, and shown with it.
        ("m", "m.x", vec!["m"], vec![]),
        ("m", "m.x.y", vec!["m"], vec![]),
        ("m", "m", vec!["m"], vec![]),
        // A name that only begins alike is another field.
        ("m", "mx", vec!["m", "mx"], vec!["mx"]),
        ("m.x", "m.y", vec!["m.x", "m.y"], vec!["m.y"]),
        // The map that holds the projected field is asked for; leaving it out would take the
        // projected field with it.
        ("m.x", "m", vec!["m.x", "m"], vec![]),
    ] {
        let mut query = query("c");
        query.projection = Some(vec![field(projected)]);
        query.orders = vec![Order::new(field(ordered), Direction::Ascending)];
        assert_eq!(
            selected(&query),
            (Some(strings(&select)), strings(&hidden)),
            "{projected} ordered by {ordered}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// FS-048: the values of `in` and `array-contains-any` in the normal form.

#[test]
fn each_value_of_in_and_array_contains_any_counts_as_a_disjunction() {
    covers!("FS-048");
    let any = |path: &str, op, count| cond(path, op, list(count));
    for op in [FieldOperator::In, FieldOperator::ArrayContainsAny] {
        // The documented examples of KC-628: 10 values are 10, an OR of two is 20, 5 beside an OR
        // of two is 10, and 5 beside 10 is 50, which is refused.
        for (filter, count) in [
            (any("a", op, 10), 10),
            (or(vec![any("a", op, 10), any("b", op, 10)]), 20),
            (and(vec![any("a", op, 5), two_way_or()]), 10),
            (
                and(vec![any("a", op, 5), any("b", FieldOperator::In, 10)]),
                50,
            ),
        ] {
            assert_eq!(disjunction_count(&filter), count);
            let refused = query_violations(&with_filter(filter))
                .into_iter()
                .find(|violation| violation.rule == QueryRule::Disjunctions);
            assert_eq!(
                refused.map(|violation| (violation.found, violation.limit)),
                (count > 30).then_some((Some(count), Some(30)))
            );
        }
    }
    // A `not-in` joins its values with AND.
    assert_eq!(
        disjunction_count(&cond("a", FieldOperator::NotIn, list(10))),
        1
    );
    // The conditions of each disjunction are counted: 20 values beside 4 equalities are
    // 20 × 5 = 100, and `__name__` makes 101.
    let mut conditions = vec![any("a", FieldOperator::In, 20)];
    conditions.extend((0..4).map(|n| cond("b", FieldOperator::Equal, int(n))));
    let filter = and(conditions);
    assert_eq!(dnf_condition_count(&filter), 100);
    assert_eq!(
        rule_of(&with_filter(filter)),
        Some(QueryRule::FiltersAndOrders)
    );
    // The rules within a disjunction are still checked beside too many of them.
    let violations = query_violations(&with_filter(and(vec![
        any("a", FieldOperator::In, 10),
        any("t", FieldOperator::ArrayContainsAny, 10),
        cond("t", FieldOperator::ArrayContains, int(1)),
    ])));
    for rule in [QueryRule::Disjunctions, QueryRule::ArrayContainsWithAny] {
        assert!(violations.iter().any(|violation| violation.rule == rule));
    }
}

// ---------------------------------------------------------------------------------------------
// FS-303: a pasted query that cannot be written as query JSON.

#[test]
fn a_pasted_query_too_deep_for_query_json_is_refused_before_it_is_sent_or_saved() {
    covers!("FS-303", "FS-042");
    // The query JSON wraps the pasted `structuredQuery` in one more level.
    let mut filter = r#"{"unaryFilter":{"op":"IS_NULL","field":{"fieldPath":"a"}}}"#.to_owned();
    let mut outcomes = Vec::new();
    for _ in 0..30 {
        let text = format!(r#"{{"from":[{{"collectionId":"c"}}],"where":{filter}}}"#);
        if let Ok(query) = read_pasted(text.as_bytes(), &this()) {
            let checked = check_query(&query, Edition::Enterprise).is_ok();
            let written = write_query(&query, Style::Compact);
            assert_eq!(read_query(written.as_bytes()).is_ok(), checked);
            outcomes.push(checked);
        }
        filter = format!(r#"{{"compositeFilter":{{"op":"AND","filters":[{filter}]}}}}"#);
    }
    assert!(outcomes.contains(&true) && outcomes.contains(&false));
}

#[test]
fn a_query_whose_json_would_pass_one_mebibyte_is_refused() {
    covers!("FS-303");
    // Directions left out of the paste are written, so the query grows past its reader's limit.
    let orders = vec![r#"{"field":{"fieldPath":"a"}}"#; 36_000].join(",");
    let text = format!(r#"{{"from":[{{"collectionId":"c"}}],"orderBy":[{orders}]}}"#);
    assert!(text.len() <= MAX_QUERY_BYTES);
    let pasted = read_pasted(text.as_bytes(), &this()).unwrap();
    let written = write_query(&pasted, Style::Compact);
    assert_eq!(
        read_query(written.as_bytes()),
        Err(QueryTextError::Read(ReadError::TooLarge))
    );
    let refused = check_query(&pasted, Edition::Enterprise).unwrap_err();
    assert_eq!(
        fact(&refused, "rule"),
        Some(FactValue::Static(crate::text!("too_large")))
    );
    // At the limit exactly, in the longer form, the query passes and reads back; one byte more
    // does not.
    let of_length = |length: usize| {
        let with = |count| with_filter(cond("a", FieldOperator::Equal, text_of(count)));
        let empty = write_query(&with(0), Style::Indented).len();
        with(length - empty)
    };
    let largest = of_length(MAX_QUERY_BYTES);
    let written = write_query(&largest, Style::Indented);
    assert_eq!(written.len(), MAX_QUERY_BYTES);
    assert_eq!(rule_of(&largest), None);
    assert_eq!(read_query(written.as_bytes()), Ok(largest));
    let longer = of_length(MAX_QUERY_BYTES + 1);
    assert_eq!(rule_of(&longer), Some(QueryRule::TooLarge));
}

fn text_of(length: usize) -> Value {
    Value::String("x".repeat(length))
}

// ---------------------------------------------------------------------------------------------
// FS-047: the names of aggregation results.

#[test]
fn an_alias_the_server_could_give_another_result_makes_every_alias_explicit() {
    covers!("FS-047");
    let aliases = |given: &[Option<&str>]| -> Vec<Option<String>> {
        let mut query = query("orders");
        query.aggregations = given
            .iter()
            .map(|alias| Aggregation {
                alias: alias.map(str::to_owned),
                function: AggregationFunction::Count { up_to: None },
            })
            .collect();
        let sent = prepare_aggregation(&query, &this()).unwrap();
        sent.structured_aggregation_query
            .aggregations
            .into_iter()
            .map(|aggregation| aggregation.alias)
            .collect()
    };
    let named = |names: &[&str]| -> Vec<Option<String>> {
        names.iter().map(|&name| Some(name.to_owned())).collect()
    };
    assert_eq!(
        aliases(&[Some("field_1"), None]),
        named(&["field_1", "field_2"])
    );
    assert_eq!(
        aliases(&[None, Some("field_2"), None]),
        named(&["field_1", "field_2", "field_3"])
    );
    // No clash: nothing is sent that the user did not write.
    assert_eq!(aliases(&[None, None]), [None, None]);
    assert_eq!(
        aliases(&[None, Some("field_2")]),
        [None, Some("field_2".to_owned())]
    );
}

#[test]
fn a_document_that_changed_is_found_by_its_filter_its_fields_and_its_cursors() {
    covers!("FS-205", "FS-053");
    let one = |fields| document("users/m", fields);
    let of = |n: i64| one(vec![("n", int(n))]);
    let finds = |query: &Query, document: &Document| query_finds(query, document, &this());
    let everything = query("users");
    assert!(finds(&everything, &one(vec![])));
    let above = with_filter(cond("n", FieldOperator::GreaterThan, int(5)));
    assert!(finds(&above, &of(6)) && !finds(&above, &of(5)) && !finds(&above, &one(vec![])));

    // Without a field that it orders by a document is not found (KC-490).
    let mut ordered = everything.clone();
    ordered.orders = vec![Order::new(field("n"), Direction::Descending)];
    assert!(finds(&ordered, &of(1)) && !finds(&ordered, &one(vec![])));

    // A cursor is in the direction of the order, and before or after what is equal.
    let cursor = |n: i64, before: bool| {
        Some(Cursor {
            values: vec![Operand::Value(int(n))],
            before,
        })
    };
    let within = |start, end, n: i64| {
        let query = Query {
            start_at: start,
            end_at: end,
            ..ordered.clone()
        };
        finds(&query, &of(n))
    };
    assert!(within(cursor(9, true), None, 9) && !within(cursor(9, false), None, 9));
    assert!(within(cursor(9, true), None, 3) && !within(cursor(9, true), None, 10));
    assert!(within(None, cursor(3, false), 3) && !within(None, cursor(3, true), 3));
    assert!(!within(None, cursor(3, false), 2));

    // A document name that was written for another database is moved into this one.
    let named = |id: &str| {
        let name = reference(&other(), &format!("users/{id}"));
        with_filter(cond(DOCUMENT_NAME, FieldOperator::GreaterThan, name))
    };
    assert!(finds(&named("a"), &of(1)) && !finds(&named("z"), &of(1)));
    // How many it brings is a matter of the others.
    let limited = Query {
        limit: Some(1),
        offset: Some(3),
        ..everything
    };
    assert!(finds(&limited, &of(1)));
}
