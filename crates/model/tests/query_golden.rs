//! The golden text of QA-062 for FireCraft's query JSON (FS-303): one query that uses every
//! member, as the file of FS-214, the clipboard of UX-343 and the history of FS-055 hold it. A
//! change to this file changes a format users keep, and is called out as such.

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_model::firestore::query::{
    Aggregation, AggregationFunction, Condition, Cursor, Direction, FieldOperator, Filter,
    GroupOperator, Operand, Order, Parameter, ParentSegment, Query, Target, UnaryOperator,
    WhenEmpty, read_query, write_query,
};
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, FieldPath, GeoPoint, Kind, Reference, Timestamp, Value,
};
use firecraft_model::json::Style;
use firecraft_testkit::covers;

fn field(text: &str) -> FieldPath {
    FieldPath::parse(text).unwrap()
}

fn condition(path: &str, op: FieldOperator, value: impl Into<Operand>) -> Filter {
    Filter::Condition(Condition::field(field(path), op, value))
}

fn time(text: &str) -> Timestamp {
    Timestamp::parse_rfc3339(text).unwrap()
}

/// A query below a document with a wildcard, over a collection group, with every operator
/// family, nested groups, a parameter of each empty answer, orders, both cursors, offset,
/// limit, projection and aggregations, and values of several types.
fn every_member() -> Query {
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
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
    query.database = Some("orders-eu".to_owned());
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
    query.filter = Some(Filter::group(
        GroupOperator::Or,
        vec![
            Filter::group(
                GroupOperator::And,
                vec![
                    condition(
                        "status",
                        FieldOperator::Equal,
                        Operand::Parameter("status".to_owned()),
                    ),
                    condition(
                        "total",
                        FieldOperator::GreaterThanOrEqual,
                        Value::Integer(40),
                    ),
                    condition(
                        "createdAt",
                        FieldOperator::GreaterThan,
                        Operand::Parameter("since".to_owned()),
                    ),
                ],
            ),
            condition(
                "tags",
                FieldOperator::ArrayContainsAny,
                Value::Array(vec![
                    Value::String("vip".to_owned()),
                    Value::String("gift".to_owned()),
                ]),
            ),
            Filter::Condition(Condition::Unary {
                field: field("score"),
                op: UnaryOperator::IsNan,
            }),
            condition(
                "`delivery address`.city",
                FieldOperator::In,
                Value::Array(vec![Value::String("Zürich".to_owned()), Value::Null]),
            ),
            condition(
                "__name__",
                FieldOperator::Equal,
                Value::Reference(Reference {
                    database: this,
                    path: DocumentPath::from_text("users/u1/orders/o1").unwrap(),
                }),
            ),
            condition(
                "pickup",
                FieldOperator::Equal,
                Value::GeoPoint(GeoPoint {
                    latitude: 47.37,
                    longitude: 8.54,
                }),
            ),
            condition("weight", FieldOperator::LessThan, Value::Double(-0.0)),
            condition(
                "code",
                FieldOperator::NotEqual,
                Value::Bytes(vec![0, 1, 0xfe]),
            ),
        ],
    ));
    query.orders = vec![
        Order::new(field("createdAt"), Direction::Descending),
        Order::new(field("total"), Direction::Ascending),
    ];
    query.start_at = Some(Cursor {
        values: vec![Operand::Value(Value::Timestamp(time(
            "2026-12-01T00:00:00Z",
        )))],
        before: true,
    });
    query.end_at = Some(Cursor {
        values: vec![
            Operand::Value(Value::Timestamp(time("2026-12-31T23:59:59.999999Z"))),
            Operand::Value(Value::Integer(9_007_199_254_740_993)),
        ],
        before: false,
    });
    query.offset = Some(5);
    query.limit = Some(50);
    query.projection = Some(vec![field("status"), field("total")]);
    query.aggregations = vec![
        Aggregation {
            alias: Some("orders".to_owned()),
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

#[test]
fn the_query_json_of_a_query_of_every_member_is_pinned() {
    covers!("QA-062", "FS-303");
    let text = write_query(&every_member(), Style::Indented);
    let golden = include_str!("golden/query-every-member.json");
    assert_eq!(
        format!("{text}\n"),
        golden,
        "the golden text query-every-member.json differs; the text written now is:\n{text}"
    );
    assert_eq!(read_query(golden.as_bytes()), Ok(every_member()));
}
