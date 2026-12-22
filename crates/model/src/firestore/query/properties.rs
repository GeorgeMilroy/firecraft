//! Property tests of the query model: the query JSON round trip (FS-303), the disjunctive
//! normal form and its counts (FS-049), `starts with` and `between` (FS-206), the order of
//! values (UX-202, KC-489), the local filter against the emulator's observed answers (KC-545,
//! KC-616, KC-617, KC-490, KC-489), and the limits of FS-048 (QA-061).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: sizes and boundaries are computed far from any overflow"
)]

use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use super::*;
use crate::firestore::properties::{double, integer, name, this_database, value};
use crate::firestore::{
    Document, DocumentPath, Edition, FieldPath, Kind, MAX_FIELD_PATH_BYTES, Map, Value,
};
use crate::json::Style;

fn field(text: &str) -> FieldPath {
    FieldPath::parse(text).unwrap()
}

/// Whether a value survives the REST form unchanged: a map that has the shape of a vector is
/// read back as one (FS-025), which no generated query should hold.
fn rest_safe(value: &Value) -> bool {
    match value {
        Value::Map(map) => {
            !(map.get("__type__") == Some(&Value::String("__vector__".to_owned()))
                && map.len() == 2
                && map.get("value").is_some())
                && map.iter().all(|(_, value)| rest_safe(value))
        }
        Value::Array(items) => items.iter().all(rest_safe),
        _ => true,
    }
}

fn operand_value() -> impl Strategy<Value = Value> {
    value(2).prop_filter("survives the REST form", rest_safe)
}

/// A field path a query can hold: within the limit of a path (FS-093), which the reader of the
/// query JSON enforces.
fn field_path() -> impl Strategy<Value = FieldPath> {
    prop::collection::vec(name(), 1..3)
        .prop_map(|segments| FieldPath::new(segments).unwrap())
        .prop_filter("a path within its limit", |path| {
            path.byte_len() <= MAX_FIELD_PATH_BYTES
        })
}

fn id() -> impl Strategy<Value = String> {
    hostile_text(6)
        .prop_map(|text| text.replace('/', ""))
        .prop_filter("an ID segment", |text| {
            matches!(ParentSegment::parse(text), Some(ParentSegment::Id(_)))
        })
}

fn target() -> impl Strategy<Value = Target> {
    let parent = prop::collection::vec(
        (
            id(),
            prop_oneof![
                id().prop_map(ParentSegment::Id),
                Just(ParentSegment::Wildcard("uid".to_owned())),
            ],
        ),
        0..3,
    )
    .prop_map(|pairs| {
        pairs
            .into_iter()
            .flat_map(|(collection, document)| [ParentSegment::Id(collection), document])
            .collect::<Vec<_>>()
    });
    (parent, id(), any::<bool>()).prop_map(|(parent, collection_id, all_descendants)| Target {
        parent,
        collection_id,
        all_descendants,
    })
}

const PARAMETERS: [&str; 3] = ["p0", "p1", "p2"];

fn operand(parameters: usize) -> impl Strategy<Value = Operand> {
    let names: Vec<String> = PARAMETERS
        .iter()
        .take(parameters)
        .map(|name| (*name).to_owned())
        .collect();
    if names.is_empty() {
        operand_value().prop_map(Operand::Value).boxed()
    } else {
        prop_oneof![
            4 => operand_value().prop_map(Operand::Value),
            1 => prop::sample::select(names).prop_map(Operand::Parameter),
        ]
        .boxed()
    }
}

fn condition(parameters: usize) -> impl Strategy<Value = Condition> {
    prop_oneof![
        3 => (field_path(), prop::sample::select(FieldOperator::ALL.to_vec()), operand(parameters))
            .prop_map(|(field, op, operand)| Condition::Field { field, op, operand }),
        1 => (field_path(), prop::sample::select(UnaryOperator::ALL.to_vec()))
            .prop_map(|(field, op)| Condition::Unary { field, op }),
    ]
}

fn group_operator() -> impl Strategy<Value = GroupOperator> {
    prop_oneof![Just(GroupOperator::And), Just(GroupOperator::Or)]
}

fn filter(parameters: usize) -> impl Strategy<Value = Filter> {
    condition(parameters)
        .prop_map(Filter::Condition)
        .prop_recursive(3, 16, 3, |inner| {
            (group_operator(), prop::collection::vec(inner, 1..4))
                .prop_map(|(op, filters)| Filter::Group { op, filters })
        })
}

fn direction() -> impl Strategy<Value = Direction> {
    prop_oneof![Just(Direction::Ascending), Just(Direction::Descending)]
}

fn cursor(orders: usize, parameters: usize) -> impl Strategy<Value = Option<Cursor>> {
    prop::option::of(
        (
            prop::collection::vec(operand(parameters), 0..=orders),
            any::<bool>(),
        )
            .prop_map(|(values, before)| Cursor { values, before }),
    )
}

fn aggregation() -> impl Strategy<Value = Aggregation> {
    let function = prop_oneof![
        prop::option::of(1_i64..=i64::MAX).prop_map(|up_to| AggregationFunction::Count { up_to }),
        field_path().prop_map(AggregationFunction::Sum),
        field_path().prop_map(AggregationFunction::Average),
    ];
    (prop::option::of(hostile_text(6)), function)
        .prop_map(|(alias, function)| Aggregation { alias, function })
}

fn kind() -> impl Strategy<Value = Kind> {
    prop::sample::select(vec![
        Kind::Null,
        Kind::Boolean,
        Kind::Integer,
        Kind::Double,
        Kind::Timestamp,
        Kind::String,
        Kind::Bytes,
        Kind::Reference,
        Kind::GeoPoint,
        Kind::Array,
        Kind::Map,
    ])
}

/// Any query FireCraft can store: every member, parameters used where they are declared.
fn query() -> impl Strategy<Value = Query> {
    (
        0..=PARAMETERS.len(),
        prop::collection::vec(
            (field_path(), direction()).prop_map(|(field, direction)| Order { field, direction }),
            0..3,
        ),
    )
        .prop_flat_map(|(parameters, orders)| {
            let declared = prop::collection::vec(
                (
                    kind(),
                    prop_oneof![Just(WhenEmpty::Error), Just(WhenEmpty::DropCondition)],
                ),
                parameters,
            );
            (
                (
                    prop::option::of(prop::sample::select(vec![
                        "(default)".to_owned(),
                        "other-db".to_owned(),
                    ])),
                    target(),
                    prop::option::of(filter(parameters)),
                    Just(orders.clone()),
                    cursor(orders.len(), parameters),
                    cursor(orders.len(), parameters),
                ),
                (
                    prop::option::of(0_u32..=i32::MAX as u32),
                    prop::option::of(1_u32..=MAX_LIMIT),
                    // An empty projection is none, and is read back as none (KC-626).
                    prop::option::of(prop::collection::vec(field_path(), 1..3)),
                    declared,
                    prop::collection::vec(aggregation(), 0..7),
                ),
            )
        })
        .prop_map(
            |(
                (database, target, filter, orders, start_at, end_at),
                (offset, limit, projection, declared, aggregations),
            )| Query {
                database,
                target,
                filter,
                orders,
                start_at,
                end_at,
                offset,
                limit,
                projection,
                parameters: declared
                    .into_iter()
                    .enumerate()
                    .map(|(index, (kind, when_empty))| Parameter {
                        name: PARAMETERS[index].to_owned(),
                        kind,
                        when_empty,
                    })
                    .collect(),
                aggregations,
            },
        )
}

// Documents and conditions over a small pool of fields and values, so that conditions match
// often enough for the equivalence to mean something.

fn small_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Boolean),
        (-2_i64..3).prop_map(Value::Integer),
        prop::sample::select(vec![-1.0, 0.0, 1.0, 2.5, f64::NAN]).prop_map(Value::Double),
        prop::sample::select(vec!["", "a", "ab", "b"]).prop_map(|s| Value::String(s.to_owned())),
        prop::collection::vec((-1_i64..2).prop_map(Value::Integer), 0..3).prop_map(Value::Array),
    ]
}

const FIELDS: [&str; 3] = ["a", "b", "c"];

fn small_condition() -> impl Strategy<Value = Condition> {
    let field = prop::sample::select(FIELDS.to_vec()).prop_map(field);
    prop_oneof![
        3 => (field.clone(), prop::sample::select(FieldOperator::ALL.to_vec()), small_value())
            .prop_map(|(field, op, value)| {
                let operand = if op.takes_list() && !matches!(value, Value::Array(_)) {
                    Value::Array(vec![value])
                } else {
                    value
                };
                Condition::field(field, op, operand)
            }),
        1 => (field, prop::sample::select(UnaryOperator::ALL.to_vec()))
            .prop_map(|(field, op)| Condition::Unary { field, op }),
    ]
}

fn small_filter() -> impl Strategy<Value = Filter> {
    small_condition()
        .prop_map(Filter::Condition)
        .prop_recursive(4, 24, 4, |inner| {
            (group_operator(), prop::collection::vec(inner, 0..4))
                .prop_map(|(op, filters)| Filter::Group { op, filters })
        })
}

fn small_document() -> impl Strategy<Value = Document> {
    prop::collection::vec((prop::sample::select(FIELDS.to_vec()), small_value()), 0..4).prop_map(
        |fields| Document {
            path: DocumentPath::from_text("c/d").unwrap(),
            fields: fields
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
            create_time: None,
            update_time: None,
        },
    )
}

fn holding(name: &str, value: Value) -> Document {
    Document {
        path: DocumentPath::from_text("c/d").unwrap(),
        fields: [(name.to_owned(), value)].into_iter().collect(),
        create_time: None,
        update_time: None,
    }
}

/// How many equalities `condition` joins with OR.
fn values_joined(condition: &Condition) -> u64 {
    match condition {
        Condition::Field {
            op: FieldOperator::In | FieldOperator::ArrayContainsAny,
            operand: Operand::Value(Value::Array(items)),
            ..
        } => items.len().max(1) as u64,
        _ => 1,
    }
}

fn matches_with(condition: Condition, document: &Document) -> bool {
    condition_matches(&condition, document, &this_database())
}

/// Text near the edges that FS-206 names: U+10FFFF, the surrogate range, ASCII.
fn prefix_text() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            prop::sample::select(vec![
                '\u{10ffff}',
                '\u{d7ff}',
                '\u{e000}',
                'a',
                'b',
                'z',
                '\u{7f}',
                '\u{80}'
            ]),
            any::<char>(),
        ],
        0..4,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn a_query_reads_back_from_its_json(query in query()) {
        covers!(P: "FS-303");
        let text = write_query(&query, Style::Compact);
        prop_assert_eq!(read_query(text.as_bytes()), Ok(query.clone()));
        let indented = write_query(&query, Style::Indented);
        prop_assert_eq!(read_query(indented.as_bytes()), Ok(query));
    }

    #[test]
    fn the_normal_form_is_equivalent_and_counted(filter in small_filter(), document in small_document()) {
        covers!(P: "FS-049");
        let this = this_database();
        let form = disjunctive_normal_form(&filter);
        let by_form = form.iter().any(|disjunction| {
            disjunction.iter().all(|condition| condition_matches(condition, &document, &this))
        });
        prop_assert_eq!(filter_matches(&filter, &document, &this), by_form);
        // A disjunction holding an `in` or an `array-contains-any` is one for each of its values
        // (KC-628), each with every condition of it.
        let copies = |disjunction: &Vec<&Condition>| {
            disjunction.iter().map(|condition| values_joined(condition)).product::<u64>()
        };
        prop_assert_eq!(disjunction_count(&filter), form.iter().map(copies).sum::<u64>());
        prop_assert_eq!(
            dnf_condition_count(&filter),
            form.iter().map(|each| copies(each) * each.len() as u64).sum::<u64>()
        );
    }

    #[test]
    fn starts_with_matches_exactly_the_strings_with_the_prefix(
        prefix in prefix_text(),
        rest in prefix_text(),
        other in prefix_text(),
        extend in any::<bool>(),
    ) {
        covers!(P: "FS-206");
        let candidate = if extend { format!("{prefix}{rest}") } else { other };
        let row = holding("a", Value::String(candidate.clone()));
        let conditions = starts_with(&field("a"), &prefix);
        let matched = conditions.into_iter().all(|condition| matches_with(condition, &row));
        prop_assert_eq!(matched, candidate.starts_with(&prefix));
        // A non-string never matches a range on a string.
        let number = holding("a", Value::Integer(1));
        prop_assert!(!starts_with(&field("a"), &prefix).into_iter().all(|c| matches_with(c, &number)));
    }

    #[test]
    fn between_matches_the_inclusive_range_of_one_type(
        low in small_value(),
        high in small_value(),
        candidate in small_value(),
    ) {
        covers!(P: "FS-206");
        let row = holding("a", candidate.clone());
        let [first, second] = between(&field("a"), low.clone().into(), high.clone().into());
        let matched = matches_with(first, &row) && matches_with(second, &row);
        let same_type = type_order(&candidate) == type_order(&low)
            && type_order(&candidate) == type_order(&high);
        // A range condition never matches null or NaN, nor anything through them.
        let equals_nothing =
            |value: &Value| matches!(value, Value::Null) || matches!(value, Value::Double(n) if n.is_nan());
        let direct = same_type
            && ![&low, &high, &candidate].into_iter().any(equals_nothing)
            && compare_values(&low, &candidate).is_le()
            && compare_values(&candidate, &high).is_le();
        prop_assert_eq!(matched, direct);
    }

    #[test]
    fn the_order_of_values_is_total_and_consistent_with_equality(
        a in value(2),
        b in value(2),
        c in value(2),
    ) {
        covers!(P: "QA-061");
        prop_assert!(compare_values(&a, &a).is_eq());
        prop_assert_eq!(compare_values(&a, &b), compare_values(&b, &a).reverse());
        if compare_values(&a, &b).is_le() && compare_values(&b, &c).is_le() {
            prop_assert!(compare_values(&a, &c).is_le());
        }
        if compare_values(&a, &b).is_eq() {
            prop_assert_eq!(compare_values(&a, &c), compare_values(&b, &c));
        }
        // Equality of JOB-040 implies equality in the order.
        if a == b {
            prop_assert!(values_equal(&a, &b));
        }
    }

    #[test]
    fn numbers_order_exactly_across_integers_and_doubles(
        a in integer(),
        b in double(),
        c in integer(),
    ) {
        covers!(P: "QA-061");
        let (x, y, z) = (Value::Integer(a), Value::Double(b), Value::Integer(c));
        if compare_values(&x, &y).is_le() && compare_values(&y, &z).is_le() {
            prop_assert!(a <= c);
        }
        prop_assert_eq!(compare_values(&x, &z), a.cmp(&c));
    }

    #[test]
    fn a_range_condition_matches_only_its_operands_type(
        mut rows in Just(vec![
            Value::Integer(7), Value::Double(10.5), Value::String("9".to_owned()),
            Value::String("abc".to_owned()), Value::Boolean(true),
        ]).prop_shuffle(),
    ) {
        covers!(P: "QA-061");
        // KC-545: `> 5` matches 7 and 10.5 only; `> "5"` matches "9" and "abc" only.
        rows.dedup();
        let documents: Vec<Document> = rows.iter().cloned().map(|value| holding("n", value)).collect();
        let this = this_database();
        let matched = |operand: Value| -> Vec<Value> {
            let filter = Filter::Condition(Condition::field(field("n"), FieldOperator::GreaterThan, operand));
            let mut found: Vec<Value> = filter_documents(&documents, &filter, &this)
                .into_iter()
                .filter_map(|row| row.fields.get("n").cloned())
                .collect();
            found.sort_by(compare_values);
            found
        };
        prop_assert_eq!(matched(Value::Integer(5)), vec![Value::Integer(7), Value::Double(10.5)]);
        prop_assert_eq!(
            matched(Value::String("5".to_owned())),
            vec![Value::String("9".to_owned()), Value::String("abc".to_owned())]
        );
    }

    #[test]
    fn integers_and_doubles_of_one_value_are_equal_in_every_filter(
        order in Just((0..8_usize).collect::<Vec<_>>()).prop_shuffle(),
        double_operand in any::<bool>(),
    ) {
        covers!(P: "QA-061");
        // KC-616: `n` holds 1, 1.0, 2, 2.5 and "1"; `a` holds [1], [1.0] and [2]; one more
        // document holds neither.
        let all: Vec<(&str, &str, Value)> = vec![
            ("n1", "n", Value::Integer(1)),
            ("n1d", "n", Value::Double(1.0)),
            ("n2", "n", Value::Integer(2)),
            ("n25", "n", Value::Double(2.5)),
            ("ns", "n", Value::String("1".to_owned())),
            ("a1", "a", Value::Array(vec![Value::Integer(1)])),
            ("a1d", "a", Value::Array(vec![Value::Double(1.0)])),
            ("a2", "a", Value::Array(vec![Value::Integer(2)])),
        ];
        let documents: Vec<Document> = order
            .iter()
            .map(|index| {
                let (id, name, value) = &all[*index];
                let mut row = holding(name, value.clone());
                row.path = DocumentPath::from_text(&format!("c/{id}")).unwrap();
                row
            })
            .chain(std::iter::once(holding("other", Value::Null)))
            .collect();
        let one = if double_operand { Value::Double(1.0) } else { Value::Integer(1) };
        let this = this_database();
        let ids = |path: &str, op: FieldOperator, operand: Value| -> Vec<String> {
            let filter = Filter::Condition(Condition::field(field(path), op, operand));
            let mut found: Vec<String> = filter_documents(&documents, &filter, &this)
                .into_iter()
                .map(|row| row.path.id().to_owned())
                .collect();
            found.sort();
            found
        };
        let list = Value::Array(vec![one.clone()]);
        prop_assert_eq!(ids("n", FieldOperator::Equal, one.clone()), vec!["n1", "n1d"]);
        prop_assert_eq!(ids("n", FieldOperator::In, list.clone()), vec!["n1", "n1d"]);
        prop_assert_eq!(ids("n", FieldOperator::NotEqual, one.clone()), vec!["n2", "n25", "ns"]);
        prop_assert_eq!(ids("n", FieldOperator::NotIn, list.clone()), vec!["n2", "n25", "ns"]);
        prop_assert_eq!(ids("a", FieldOperator::ArrayContains, one), vec!["a1", "a1d"]);
        prop_assert_eq!(ids("a", FieldOperator::ArrayContainsAny, list), vec!["a1", "a1d"]);
    }

    #[test]
    fn integers_and_doubles_compare_exactly_beyond_two_to_the_53(swap in any::<bool>()) {
        covers!(P: "QA-061");
        // KC-617: 2⁵³+1 as an integer and 2⁵³ as a double are not equal.
        let integer = holding("n", Value::Integer(9_007_199_254_740_993));
        let double = holding("n", Value::Double(9_007_199_254_740_992.0));
        let documents = if swap { vec![double.clone(), integer.clone()] } else { vec![integer.clone(), double.clone()] };
        let this = this_database();
        let found = |operand: Value| {
            let filter = Filter::Condition(Condition::field(field("n"), FieldOperator::Equal, operand));
            filter_documents(&documents, &filter, &this).into_iter().cloned().collect::<Vec<_>>()
        };
        prop_assert_eq!(found(Value::Integer(9_007_199_254_740_993)), vec![integer]);
        prop_assert_eq!(found(Value::Double(9_007_199_254_740_992.0)), vec![double]);
    }

    #[test]
    fn absent_fields_and_null_are_excluded_as_the_server_excludes_them(
        order in Just(vec![
            Some(Value::Null), Some(Value::Integer(1)), Some(Value::Integer(2)), None,
        ]).prop_shuffle(),
    ) {
        covers!(P: "QA-061");
        // KC-490: `!=` and `not-in` exclude documents without the field, and neither matches
        // null; a `!=` or `not-in` whose operand holds null matches nothing, as the emulator
        // answers.
        let documents: Vec<Document> = order
            .iter()
            .map(|value| match value {
                Some(value) => holding("n", value.clone()),
                None => holding("other", Value::Integer(0)),
            })
            .collect();
        let this = this_database();
        let found = |op: FieldOperator, operand: Value| {
            let filter = Filter::Condition(Condition::field(field("n"), op, operand));
            let mut values: Vec<Value> = filter_documents(&documents, &filter, &this)
                .into_iter()
                .filter_map(|row| row.fields.get("n").cloned())
                .collect();
            values.sort_by(compare_values);
            values
        };
        prop_assert_eq!(found(FieldOperator::NotEqual, Value::Integer(1)), vec![Value::Integer(2)]);
        prop_assert_eq!(
            found(FieldOperator::NotIn, Value::Array(vec![Value::Integer(1)])),
            vec![Value::Integer(2)]
        );
        prop_assert_eq!(found(FieldOperator::NotEqual, Value::Null), Vec::<Value>::new());
        prop_assert_eq!(
            found(FieldOperator::NotIn, Value::Array(vec![Value::Null, Value::Integer(5)])),
            Vec::<Value>::new()
        );
    }

    #[test]
    fn null_and_nan_are_equal_to_nothing_in_a_condition(
        order in Just(vec![
            Value::Null,
            Value::Double(f64::NAN),
            Value::Integer(1),
            Value::Array(vec![Value::Null]),
            Value::Array(vec![Value::Double(f64::NAN)]),
            Value::Array(vec![Value::Integer(1)]),
        ]).prop_shuffle(),
    ) {
        covers!(P: "QA-061");
        // As the emulator answers: only IS_NULL and IS_NAN find null and NaN; `!=` and
        // `not-in` match NaN; a range condition never matches NaN.
        let documents: Vec<Document> = order
            .iter()
            .map(|value| {
                let mut row = holding("n", value.clone());
                let id = match value {
                    Value::Null => "null",
                    Value::Double(_) => "nan",
                    Value::Integer(_) => "one",
                    Value::Array(items) => match items.as_slice() {
                        [Value::Null] => "a_null",
                        [Value::Double(_)] => "a_nan",
                        _ => "a_one",
                    },
                    _ => "other",
                };
                row.path = DocumentPath::from_text(&format!("c/{id}")).unwrap();
                row
            })
            .collect();
        let this = this_database();
        let ids = |op: FieldOperator, operand: Value| -> Vec<String> {
            let filter = Filter::Condition(Condition::field(field("n"), op, operand));
            let mut found: Vec<String> = filter_documents(&documents, &filter, &this)
                .into_iter()
                .map(|row| row.path.id().to_owned())
                .collect();
            found.sort();
            found
        };
        let none: Vec<String> = Vec::new();
        let nan = || Value::Double(f64::NAN);
        let list = Value::Array;
        for operand in [Value::Null, nan()] {
            prop_assert_eq!(ids(FieldOperator::Equal, operand.clone()), none.clone());
            prop_assert_eq!(ids(FieldOperator::In, list(vec![operand.clone()])), none.clone());
            prop_assert_eq!(ids(FieldOperator::ArrayContains, operand.clone()), none.clone());
            prop_assert_eq!(
                ids(FieldOperator::ArrayContainsAny, list(vec![operand.clone()])),
                none.clone()
            );
            for op in [
                FieldOperator::LessThan,
                FieldOperator::LessThanOrEqual,
                FieldOperator::GreaterThan,
                FieldOperator::GreaterThanOrEqual,
            ] {
                prop_assert_eq!(ids(op, operand.clone()), none.clone());
            }
        }
        prop_assert_eq!(ids(FieldOperator::NotEqual, Value::Null), none.clone());
        prop_assert_eq!(ids(FieldOperator::NotIn, list(vec![Value::Null])), none.clone());
        let all_but_null = vec!["a_nan", "a_null", "a_one", "nan", "one"];
        prop_assert_eq!(ids(FieldOperator::NotEqual, nan()), all_but_null.clone());
        prop_assert_eq!(ids(FieldOperator::NotIn, list(vec![nan()])), all_but_null);
        prop_assert_eq!(ids(FieldOperator::NotEqual, Value::Integer(1)), vec!["a_nan", "a_null", "a_one", "nan"]);
        prop_assert_eq!(ids(FieldOperator::LessThanOrEqual, Value::Integer(1)), vec!["one"]);
        prop_assert_eq!(ids(FieldOperator::GreaterThanOrEqual, Value::Integer(-5)), vec!["one"]);
    }

    #[test]
    fn values_of_different_types_sort_in_the_order_of_the_register(
        values in Just(vec![
            Value::Null,
            Value::Boolean(false),
            Value::Double(f64::NAN),
            Value::Integer(-3),
            Value::Timestamp(crate::firestore::Timestamp::EPOCH),
            Value::String("z".to_owned()),
            Value::Bytes(vec![0]),
            Value::Reference(crate::firestore::Reference {
                database: this_database(),
                path: DocumentPath::from_text("a/b").unwrap(),
            }),
            Value::GeoPoint(crate::firestore::GeoPoint { latitude: 0.0, longitude: 0.0 }),
            Value::Array(vec![]),
            Value::Vector(vec![1.0]),
            Value::Map(Map::new()),
        ]).prop_shuffle(),
    ) {
        covers!(P: "QA-061");
        // KC-489: null, boolean, number (NaN lowest), timestamp, string, bytes, reference,
        // geopoint, array, vector, map.
        let mut sorted = values;
        sorted.sort_by(compare_values);
        let kinds: Vec<Kind> = sorted.iter().map(Value::kind).collect();
        prop_assert_eq!(kinds, vec![
            Kind::Null, Kind::Boolean, Kind::Double, Kind::Integer, Kind::Timestamp, Kind::String,
            Kind::Bytes, Kind::Reference, Kind::GeoPoint, Kind::Array, Kind::Vector, Kind::Map,
        ]);
    }

    #[test]
    fn a_list_is_refused_exactly_above_its_limit(count in 0_usize..45, which in 0_usize..3) {
        covers!(P: "QA-061");
        let (op, limit) = [
            (FieldOperator::In, MAX_IN_VALUES),
            (FieldOperator::ArrayContainsAny, MAX_ARRAY_CONTAINS_ANY_VALUES),
            (FieldOperator::NotIn, MAX_NOT_IN_VALUES),
        ][which];
        let mut query = Query::new(Target::collection("c").unwrap());
        query.filter = Some(Filter::Condition(Condition::field(
            field("a"),
            op,
            Value::Array((0..count).map(|index| Value::Integer(index as i64)).collect()),
        )));
        prop_assert_eq!(check_query(&query, Edition::Standard).is_err(), count > limit);
        prop_assert!(check_query(&query, Edition::Enterprise).is_ok());
    }

    #[test]
    fn the_disjunction_limit_follows_the_count(filter in small_filter()) {
        covers!(P: "QA-061", "FS-049");
        let mut query = Query::new(Target::collection("c").unwrap());
        query.filter = Some(filter.clone());
        let refused = query_violations(&query).iter().any(|v| v.rule == QueryRule::Disjunctions);
        prop_assert_eq!(refused, disjunction_count(&filter) > MAX_DISJUNCTIONS);
    }

    #[test]
    fn any_parent_of_ids_and_wildcards_reads_back_equal(parent in parent_with_brace_ids()) {
        covers!(P: "FS-303");
        let target = Target {
            parent,
            collection_id: "c".to_owned(),
            all_descendants: false,
        };
        prop_assert!(target.is_well_formed());
        // The text of the parent alone, and the whole query JSON.
        let text = target.parent_text();
        let read: Vec<ParentSegment> = if text.is_empty() {
            Vec::new()
        } else {
            text.split('/').map(ParentSegment::parse).collect::<Option<_>>().unwrap()
        };
        prop_assert_eq!(&read, &target.parent);
        let query = Query::new(target);
        let written = write_query(&query, Style::Compact);
        prop_assert_eq!(read_query(written.as_bytes()), Ok(query));
    }
}

/// An ID shaped like a wildcard, `{name}`, or with braces at both ends around anything.
fn brace_id() -> impl Strategy<Value = String> {
    prop_oneof![
        prop::sample::select(&["uid", "p0", "_", "x1"][..]).prop_map(|name| format!("{{{name}}}")),
        hostile_text(4).prop_map(|inner| format!("{{{}}}", inner.replace('/', ""))),
        prop::sample::select(
            &[
                "{}", "{{}}", "{{uid}}", "{{{a}}}", "{", "}", "}{", "{a", "a}"
            ][..]
        )
        .prop_map(str::to_owned),
    ]
}

/// A parent of collection IDs and document IDs or wildcards, the IDs among them shaped like
/// wildcards or wrapped in braces.
fn parent_with_brace_ids() -> impl Strategy<Value = Vec<ParentSegment>> {
    let any_id = prop_oneof![2 => id(), 3 => brace_id()];
    prop::collection::vec(
        (
            any_id.clone(),
            prop_oneof![
                2 => any_id.prop_map(ParentSegment::Id),
                1 => prop::sample::select(&["uid", "p0", "_"][..])
                    .prop_map(|name| ParentSegment::Wildcard(name.to_owned())),
            ],
        ),
        0..4,
    )
    .prop_map(|pairs| {
        pairs
            .into_iter()
            .flat_map(|(collection, document)| [ParentSegment::Id(collection), document])
            .collect()
    })
}

/// A query as a builder or a caller may hand one to the checks: any query FireCraft can store,
/// then pushed past what its query JSON holds in one of the ways the checks must catch (groups
/// nested deep, a limit, offset or `upTo` out of range, a vector parameter).
fn query_to_check() -> impl Strategy<Value = Query> {
    (
        query(),
        0_usize..40,
        prop::option::of(any::<u32>()),
        prop::option::of(any::<u32>()),
        prop::option::of(any::<i64>()),
        any::<bool>(),
    )
        .prop_map(|(mut query, levels, limit, offset, up_to, vector)| {
            if let Some(mut filter) = query.filter.take() {
                for level in 0..levels {
                    let op = if level % 2 == 0 {
                        GroupOperator::And
                    } else {
                        GroupOperator::Or
                    };
                    filter = Filter::group(op, vec![filter]);
                }
                query.filter = Some(filter);
            }
            if limit.is_some() {
                query.limit = limit;
            }
            if offset.is_some() {
                query.offset = offset;
            }
            if let (Some(up_to), Some(first)) = (up_to, query.aggregations.first_mut()) {
                first.function = AggregationFunction::Count { up_to: Some(up_to) };
            }
            if let (true, Some(first)) = (vector, query.parameters.first_mut()) {
                first.kind = Kind::Vector;
            }
            query
        })
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn whatever_the_check_accepts_reads_back_from_its_json(query in query_to_check()) {
        covers!(P: "FS-303");
        // Enterprise lets every edition limit pass, so it accepts the most.
        if check_query(&query, Edition::Enterprise).is_ok() {
            let text = write_query(&query, Style::Compact);
            prop_assert_eq!(read_query(text.as_bytes()), Ok(query));
        }
    }
}
