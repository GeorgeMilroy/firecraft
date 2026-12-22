//! What a query asks, in words short enough for a line: how a run is told from another in a list.

use firecraft_i18n::tr;
use firecraft_model::firestore::query::{
    Condition, Direction, Filter, GroupOperator, Operand, Query,
};
use firecraft_model::firestore::{DatabaseName, Value};

use super::form::{Function, Operator};
use super::in_short;
use crate::data_views::settings::DisplaySettings;
use crate::data_views::value::{ShowContext, display_text, inert};
use crate::dates::SystemTime;
use crate::tokens::query::{LINE_CHARACTERS, VALUE_CHARACTERS};

fn cut(text: &str, characters: usize) -> String {
    if text.chars().nth(characters).is_none() {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(characters).collect();
    short.push('…');
    short
}

fn said(filter: &Filter, value: &dyn Fn(&Value) -> String, inner: bool) -> String {
    match filter {
        Filter::Condition(condition) => {
            let field = inert(&condition.field_path().format()).0;
            match condition {
                Condition::Unary { op, .. } => format!("{field} {}", Operator::Is(*op).label()),
                Condition::Field { op, operand, .. } => {
                    let operand = match operand {
                        Operand::Value(one) => value(one),
                        Operand::Parameter(name) => format!("${}", inert(name).0),
                    };
                    format!("{field} {} {operand}", op.symbol().as_str())
                }
            }
        }
        Filter::Group { op, filters } => {
            let all: Vec<String> = filters.iter().map(|it| said(it, value, true)).collect();
            let joined = all.join(&match op {
                GroupOperator::And => tr!(" and "),
                GroupOperator::Or => tr!(" or "),
            });
            if inner { format!("({joined})") } else { joined }
        }
    }
}

/// The conditions, the orders and what is calculated, its values as they are shown elsewhere and
/// all of it inert and bounded. None when the query asks for the whole collection.
#[must_use]
pub fn in_words(
    query: &Query,
    this: &DatabaseName,
    display: (DisplaySettings, &SystemTime),
) -> Option<String> {
    let context = ShowContext {
        settings: &display.0,
        this,
        system: Some(display.1),
    };
    let value = |value: &Value| match value {
        // Told from a number that is written the same.
        Value::String(text) => format!("\"{}\"", cut(&inert(text).0, VALUE_CHARACTERS)),
        _ => cut(
            &inert(&display_text(Some(value), &context)).0,
            VALUE_CHARACTERS,
        ),
    };
    let mut parts = Vec::new();
    parts.extend(query.filter.as_ref().map(|it| said(it, &value, false)));
    if !query.orders.is_empty() {
        let orders = query.orders.iter().map(|order| {
            let field = inert(&order.field.format()).0;
            match order.direction {
                Direction::Ascending => field,
                Direction::Descending => tr!("{field} descending", field = field),
            }
        });
        let orders: Vec<String> = orders.collect();
        parts.push(tr!("ordered by {fields}", fields = orders.join(", ")));
    }
    for aggregation in &query.aggregations {
        use firecraft_model::firestore::query::AggregationFunction as Of;
        let of = |function: Function, field: &firecraft_model::firestore::FieldPath| {
            format!("{} {}", function.label(), inert(&field.format()).0)
        };
        parts.push(match &aggregation.function {
            Of::Count { .. } => Function::Count.label(),
            Of::Sum(field) => of(Function::Sum, field),
            Of::Average(field) => of(Function::Average, field),
        });
    }
    // The rest is counted.
    let rest = Query {
        filter: None,
        orders: Vec::new(),
        ..query.clone()
    };
    parts.extend(in_short(&rest));
    (!parts.is_empty()).then(|| cut(&parts.join(" · "), LINE_CHARACTERS))
}

#[cfg(test)]
mod tests {
    use firecraft_model::firestore::DatabaseName;
    use firecraft_model::firestore::query::read_pasted;
    use firecraft_testkit::covers;
    use serde_json::json;
    use std::sync::Arc;

    use super::in_words;
    use crate::data_views::settings::DisplaySettings;
    use crate::dates::SystemTime;

    #[test]
    fn a_query_is_told_in_a_line_that_is_inert_and_bounded() {
        covers!("FS-055", "SEC-128");
        let this = DatabaseName::new("p", "(default)").unwrap();
        let system = SystemTime::new(Arc::new(firecraft_ports::fakes::FakeTimeFormat::default()));
        let words = |query: serde_json::Value| {
            let query = read_pasted(query.to_string().as_bytes(), &this).unwrap();
            in_words(&query, &this, (DisplaySettings::default(), &system))
        };
        let filter = |value: &str| {
            json!({"fieldFilter": {"field": {"fieldPath": "status"}, "op": "EQUAL",
                "value": {"stringValue": value}}})
        };
        let from = json!([{"collectionId": "orders"}]);
        assert_eq!(words(json!({"from": from})), None);
        let said = words(
            json!({"from": from, "limit": 3, "where": {"compositeFilter": {
            "op": "OR", "filters": [filter("paid"), filter("a\u{202e}b")]}},
            "orderBy": [{"field": {"fieldPath": "total"}, "direction": "DESCENDING"}]}),
        )
        .unwrap();
        assert!(
            said.starts_with("status == ") && said.contains(" or status == "),
            "{said}"
        );
        assert!(said.contains("ordered by total descending"), "{said}");
        assert!(
            said.ends_with("at most 3") && !said.contains('\u{202e}'),
            "{said}"
        );
        let long = words(json!({"from": from, "where": filter(&"x".repeat(5_000))})).unwrap();
        assert!(long.chars().count() < 60, "{long}");
    }
}
