//! The query commands' pure rules: the read time's age, the large read, the meter's path of a
//! query, the checks' refusal and the cursor of the next page.

use firecraft_model::firestore::query::{
    Condition, FieldOperator, Filter, GroupOperator, ParentSegment, Query, Target,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, Edition, FieldPath, Map, Timestamp, Value,
};
use firecraft_model::{FactValue, UtcTime};
use firecraft_testkit::covers;

use super::{
    LargeRead, MAX_VIOLATIONS_LISTED, ReadAsk, check_violations, judge_large_read,
    large_read_confirmation, query_path_key, read_cursor, read_time_usable, write_cursor,
};
use crate::meter::PathKey;

const MINUTE_MILLIS: i64 = 60_000;

fn at_millis(millis: i64) -> Timestamp {
    Timestamp::from_micros(millis.saturating_mul(1_000)).unwrap()
}

/// FS-011: a later page is read at the first page's time while it is less than 55 minutes old
/// by the device clock; at 55 minutes and after, it is read at the current time. A time ahead of
/// the clock is not old.
#[test]
fn the_first_pages_read_time_is_used_while_it_is_less_than_fifty_five_minutes_old() {
    covers!("FS-011");
    let first = 1_766_102_400_000_i64;
    let read = at_millis(first);
    let now = |minutes: i64, extra: i64| {
        UtcTime::from_millis_since_epoch(
            first
                .saturating_add(minutes.saturating_mul(MINUTE_MILLIS))
                .saturating_add(extra),
        )
    };
    assert!(read_time_usable(read, now(0, 0)));
    assert!(read_time_usable(read, now(54, 59_999)));
    assert!(!read_time_usable(read, now(55, 0)));
    assert!(!read_time_usable(read, now(60, 0)));
    assert!(read_time_usable(read, now(-10, 0)));
    // Microseconds count: 55 minutes less one microsecond is still young.
    let precise = Timestamp::from_micros(first.saturating_mul(1_000).saturating_add(1)).unwrap();
    assert!(read_time_usable(precise, now(55, 0)));
}

/// PRD-015 through the pages of FS-009: the total judged is what is loaded plus what the page can
/// deliver; at the threshold nothing is asked, one above it is, and a confirmation reads no
/// further than its number and confirms nothing once that many are loaded.
#[test]
fn a_read_is_asked_about_above_the_threshold_and_reads_no_further_than_confirmed() {
    covers!("FS-009");
    let judged = |loaded, size, threshold, confirmed| {
        judge_large_read(&ReadAsk::of_listing(loaded, size), threshold, confirmed)
    };
    assert_eq!(judged(950, 50, 1_000, None), LargeRead::Within);
    assert_eq!(judged(0, 1_000, 1_000, None), LargeRead::Within);
    let asked = LargeRead::Unconfirmed { least: 1_000 };
    assert_eq!(judged(951, 50, 1_000, None), asked);
    assert_eq!(judged(0, 1_001, 1_000, None), asked);
    // A number below the threshold confirms nothing.
    assert_eq!(judged(951, 50, 1_000, Some(999)), asked);
    for number in [1_000, 5_000] {
        assert_eq!(
            judged(951, 50, 1_000, Some(number)),
            LargeRead::Confirmed { number }
        );
    }
    let page = ReadAsk::of_listing(951, 50);
    assert_eq!(page.page_within(Some(1_000)), 49);
    assert_eq!(page.page_within(Some(5_000)), 50);
    assert_eq!(page.page_within(None), 50);
    assert_eq!(page.page_within(Some(900)), 0);
    // Once that many are loaded it asks for a number that reads on.
    assert_eq!(
        judged(1_000, 50, 1_000, Some(1_000)),
        LargeRead::Unconfirmed { least: 1_001 }
    );
    assert_eq!(ReadAsk::of_listing(u64::MAX, 50).total(), u64::MAX);
}

/// What an offset skips counts, what the query's own limit leaves is what can come, and a run on
/// several targets is judged by its total.
#[test]
fn what_a_query_can_read_counts_its_offset_its_limit_and_its_targets() {
    covers!("FS-009", "FS-044");
    let mut query = Query::new(Target::collection("users").unwrap());
    let ask = |query: &Query, loaded, times| ReadAsk::of_query(query, loaded, 50, times);
    assert_eq!(ask(&query, 0, 1).total(), 50);
    assert_eq!(ask(&query, 0, 3).total(), 150);
    query.limit = Some(60);
    assert_eq!(ask(&query, 0, 1).page, 50);
    assert_eq!(ask(&query, 50, 1).page, 10);
    assert_eq!(ask(&query, 60, 1).page, 0);
    // Nothing is sent for an empty page, whatever was loaded.
    assert_eq!(
        judge_large_read(&ask(&query, 60, 1), 1, None),
        LargeRead::Within
    );
    query.offset = Some(500);
    let skipping = ask(&query, 50, 1);
    assert_eq!(skipping.total(), 560);
    assert_eq!(ask(&query, 0, 3).total(), 1_650);
    assert_eq!(skipping.page_within(Some(553)), 3);
    assert_eq!(
        judge_large_read(&skipping, 100, Some(550)),
        LargeRead::Unconfirmed { least: 551 }
    );
}

/// PRD-015, SEC-059: the confirmation of a large read is a number not less than the threshold,
/// in at most 20 decimal digits with no leading zero, one above `u64::MAX` taken as `u64::MAX`;
/// anything else confirms nothing.
#[test]
fn the_confirmation_of_a_large_read_is_compared_as_a_number() {
    covers!("FS-009");
    assert_eq!(large_read_confirmation("1000", 1_000), Some(1_000));
    assert_eq!(large_read_confirmation("1001", 1_000), Some(1_001));
    assert_eq!(large_read_confirmation("999", 1_000), None);
    assert_eq!(large_read_confirmation("01000", 1_000), None);
    assert_eq!(large_read_confirmation("1,000", 1_000), None);
    assert_eq!(large_read_confirmation(" 1000", 1_000), None);
    assert_eq!(large_read_confirmation("+1000", 1_000), None);
    assert_eq!(large_read_confirmation("", 1_000), None);
    assert_eq!(large_read_confirmation("0", 1), None);
    assert_eq!(
        large_read_confirmation("18446744073709551615", 1),
        Some(u64::MAX)
    );
    assert_eq!(
        large_read_confirmation("99999999999999999999", 1),
        Some(u64::MAX)
    );
    assert_eq!(large_read_confirmation("100000000000000000000", 1), None);
}

/// PRD-052: a query is counted under its collection path with its document IDs, a collection
/// group under its collection ID, whatever its parent.
#[test]
fn a_query_is_metered_under_its_collection_path_or_its_group() {
    covers!("PRD-052");
    let target = Target::collection("users/alice/orders").unwrap();
    assert_eq!(
        query_path_key(&target),
        PathKey::Path("users/alice/orders".to_owned())
    );
    assert_eq!(
        query_path_key(&Target::collection("users").unwrap()),
        PathKey::Path("users".to_owned())
    );
    let group = Target::group(
        vec![
            ParentSegment::Id("users".to_owned()),
            ParentSegment::Id("alice".to_owned()),
        ],
        "orders",
    )
    .unwrap();
    assert_eq!(query_path_key(&group), PathKey::Group("orders".to_owned()));
    let root_group = Target::group(Vec::new(), "orders").unwrap();
    assert_eq!(
        query_path_key(&root_group),
        PathKey::Group("orders".to_owned())
    );
}

fn field(name: &str) -> FieldPath {
    FieldPath::of(name).unwrap()
}

/// A query on `c` with `conditions` `in` lists of 31 values each.
fn with_long_in_lists(conditions: usize) -> Query {
    let mut query = Query::new(Target::collection("c").unwrap());
    let list = Value::Array((0..31).map(Value::Integer).collect());
    query.filter = Some(Filter::Group {
        op: GroupOperator::And,
        filters: (0..conditions)
            .map(|number| {
                Filter::Condition(Condition::field(
                    field(&format!("f{number}")),
                    FieldOperator::In,
                    list.clone(),
                ))
            })
            .collect(),
    });
    query
}

fn facts(error: &firecraft_model::Error, name: &str) -> Vec<FactValue> {
    error
        .facts()
        .iter()
        .filter(|fact| fact.name.as_str() == name)
        .map(|fact| fact.value.clone())
        .collect()
}

/// FS-048: on Standard, or an unknown edition, every violation is in the one refusal, each
/// beginning with its rule, at most 100 and then the count of the rest; on Enterprise the limits
/// Google gives for Standard are warnings and the query is sent.
#[test]
fn every_violation_is_in_the_refusal_and_on_enterprise_they_are_warnings() {
    covers!("FS-048");
    let query = with_long_in_lists(3);
    let refused = check_violations(&query, Edition::Standard).unwrap_err();
    assert_eq!(refused.code().as_str(), "firestore.query_invalid");
    let rules = facts(&refused, "rule");
    assert!(rules.len() >= 3, "{refused:?}");
    assert!(
        rules
            .iter()
            .take(3)
            .all(|rule| *rule == FactValue::from(firecraft_model::text!("in_values")))
    );
    assert_eq!(
        facts(&refused, "condition")
            .into_iter()
            .take(3)
            .collect::<Vec<_>>(),
        [1_usize, 2, 3].map(FactValue::from)
    );
    assert!(facts(&refused, "more").is_empty());
    let warned = check_violations(&query, Edition::Enterprise).unwrap();
    assert_eq!(warned.len(), rules.len());

    // Far more violations than are listed: the first 100, then how many more.
    let many = with_long_in_lists(130);
    let refused = check_violations(&many, Edition::Standard).unwrap_err();
    let listed = facts(&refused, "rule").len();
    assert_eq!(listed, MAX_VIOLATIONS_LISTED);
    let all = firecraft_model::firestore::query::query_violations(&many).len();
    assert_eq!(
        facts(&refused, "more"),
        [FactValue::from(all.saturating_sub(MAX_VIOLATIONS_LISTED))]
    );

    // A query that breaks nothing is sent, with no warning.
    let fine = Query::new(Target::collection("c").unwrap());
    assert!(
        check_violations(&fine, Edition::Standard)
            .unwrap()
            .is_empty()
    );
}

/// FS-044: the cursor of the next page is the last document as it came, its hidden fields
/// included, given back unchanged; one of another database, or text that is no cursor, is
/// refused.
#[test]
fn the_cursor_of_the_next_page_reads_back_the_last_document() {
    covers!("FS-044");
    let database = DatabaseName::new("demo-project", "(default)").unwrap();
    let mut nested = Map::new();
    nested.insert("hidden", Value::Double(2.5));
    let mut fields = Map::new();
    fields.insert("n", Value::Integer(i64::MAX));
    fields.insert("m", Value::Map(nested));
    fields.insert("s", Value::String("a \"quoted\" text".to_owned()));
    let last = Document {
        path: DocumentPath::from_text("users/al ice").unwrap(),
        fields,
        create_time: None,
        update_time: None,
    };
    let cursor = write_cursor(&last, &database);
    assert!(!cursor.contains('\n'));
    assert_eq!(read_cursor(&cursor, &database).unwrap(), last);

    let other = DatabaseName::new("demo-project", "other").unwrap();
    let refused = read_cursor(&cursor, &other).unwrap_err();
    assert_eq!(refused.code().as_str(), "firestore.cursor_invalid");
    assert_eq!(
        refused.fact("rule"),
        Some(FactValue::from(firecraft_model::text!("other_database")))
    );
    for text in ["", "not json", "{}", r#"{"name":"users/alice"}"#] {
        let refused = read_cursor(text, &database).unwrap_err();
        assert_eq!(
            refused.fact("rule"),
            Some(FactValue::from(firecraft_model::text!("not_readable"))),
            "{text}"
        );
    }
}
