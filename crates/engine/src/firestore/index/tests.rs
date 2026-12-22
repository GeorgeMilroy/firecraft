//! The index a refused query may need (FS-051).

use firecraft_model::firestore::query::{
    Condition, Direction, FieldOperator, Filter, GroupOperator, Order, ParentSegment, Query,
    Target, UnaryOperator,
};
use firecraft_model::firestore::{FieldPath, Value};
use firecraft_testkit::covers;

use super::{IndexMode, IndexScope, index_needed};

fn field(name: &str) -> FieldPath {
    FieldPath::of(name).unwrap()
}

fn listed(query: &Query) -> Vec<(String, IndexMode)> {
    index_needed(query)
        .fields
        .into_iter()
        .map(|field| (field.field, field.mode))
        .collect()
}

fn entry(name: &str, mode: IndexMode) -> (String, IndexMode) {
    (name.to_owned(), mode)
}

/// FS-051: equality fields in the order of the conditions, ascending; then the array field;
/// then the order sent (FS-209) with its directions, the document name left out when it is last
/// and ascending; a field already listed is not listed again.
#[test]
fn the_index_lists_equalities_then_the_array_then_the_order_sent() {
    covers!("FS-051");
    let mut query = Query::new(Target::collection("users/alice/orders").unwrap());
    query.filter = Some(Filter::Group {
        op: GroupOperator::And,
        filters: vec![
            Filter::Condition(Condition::field(
                field("status"),
                FieldOperator::Equal,
                Value::String("open".to_owned()),
            )),
            Filter::Condition(Condition::field(
                field("tags"),
                FieldOperator::ArrayContains,
                Value::String("a".to_owned()),
            )),
            Filter::Condition(Condition::field(
                field("total"),
                FieldOperator::GreaterThan,
                Value::Integer(5),
            )),
            Filter::Condition(Condition::field(
                field("region"),
                FieldOperator::In,
                Value::Array(vec![Value::String("eu".to_owned())]),
            )),
            Filter::Condition(Condition::Unary {
                field: field("note"),
                op: UnaryOperator::IsNull,
            }),
        ],
    });
    query.orders = vec![
        Order::new(field("status"), Direction::Ascending),
        Order::new(field("placed"), Direction::Descending),
    ];
    let index = index_needed(&query);
    assert_eq!(index.collection_id, "orders");
    assert_eq!(index.scope, IndexScope::Collection);
    // The order sent is status, placed, then total (an inequality) and the document name in the
    // direction of the last order, descending, which is listed.
    assert_eq!(
        listed(&query),
        [
            entry("status", IndexMode::Ascending),
            entry("region", IndexMode::Ascending),
            entry("tags", IndexMode::ArrayContains),
            entry("placed", IndexMode::Descending),
            entry("total", IndexMode::Descending),
            entry("__name__", IndexMode::Descending),
        ]
    );
}

/// FS-051: a collection group is named with its scope; the document name last and ascending is
/// left out; conditions inside an OR group count in their order too.
#[test]
fn a_collection_group_is_named_with_its_scope_and_an_ascending_name_left_out() {
    covers!("FS-051");
    let mut query = Query::new(
        Target::group(
            vec![
                ParentSegment::Id("users".to_owned()),
                ParentSegment::Id("alice".to_owned()),
            ],
            "orders",
        )
        .unwrap(),
    );
    query.filter = Some(Filter::Group {
        op: GroupOperator::Or,
        filters: vec![
            Filter::Condition(Condition::field(
                field("a"),
                FieldOperator::Equal,
                Value::Integer(1),
            )),
            Filter::Condition(Condition::field(
                field("b"),
                FieldOperator::ArrayContainsAny,
                Value::Array(vec![Value::Integer(1)]),
            )),
        ],
    });
    query.orders = vec![Order::new(field("a"), Direction::Ascending)];
    let index = index_needed(&query);
    assert_eq!(index.scope, IndexScope::CollectionGroup);
    assert_eq!(index.collection_id, "orders");
    assert_eq!(
        listed(&query),
        [
            entry("a", IndexMode::Ascending),
            entry("b", IndexMode::ArrayContains),
        ]
    );
    // With no condition and no order: nothing but the name, which is left out.
    let plain = Query::new(Target::collection("c").unwrap());
    assert!(listed(&plain).is_empty());
}
