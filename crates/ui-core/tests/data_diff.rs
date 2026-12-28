//! The comparison of two versions of a record field by field, and of two texts line by line
//! (UX-114), as pure functions with unit and property tests. The view that shows them is tested
//! in `crates/ui/tests/data_diff.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

#[path = "support/values.rs"]
mod values;

use firecraft_model::firestore::{FieldPath, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_ui_core::data_views::diff::{
    ChangeKind, Counts, DiffPath, LineKind, Step, apply, diff_fields, diff_lines, first_text,
    hunks, second_text, update_mask,
};

fn map(fields: &[(&str, Value)]) -> Map {
    fields
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn path(steps: &[Step]) -> DiffPath {
    DiffPath(steps.to_vec())
}

fn field(name: &str) -> Step {
    Step::Field(name.to_owned())
}

/// Two versions of an order: a nested field changed, one removed, one added, an item of an
/// array changed and one added at its end, and a number that became a double.
fn order_versions() -> (Map, Map) {
    let before = map(&[
        ("status", text("open")),
        ("count", Value::Integer(2)),
        ("note", text("leave at the door")),
        (
            "address",
            Value::Map(map(&[("city", text("Oslo")), ("zip", text("0150"))])),
        ),
        ("tags", Value::Array(vec![text("new"), text("gift")])),
    ]);
    let after = map(&[
        ("status", text("shipped")),
        ("count", Value::Double(2.0)),
        (
            "address",
            Value::Map(map(&[("city", text("Bergen")), ("zip", text("0150"))])),
        ),
        (
            "tags",
            Value::Array(vec![text("new"), text("paid"), text("express")]),
        ),
        ("shipped", Value::Boolean(true)),
    ]);
    (before, after)
}

#[test]
fn two_records_are_compared_field_by_field_at_every_depth() {
    covers!("FS-086");
    let (before, after) = order_versions();
    let diff = diff_fields(Some(&before), Some(&after));
    let listed = diff
        .changes
        .iter()
        .map(|change| (change.kind, change.path.text()))
        .collect::<Vec<_>>();
    assert_eq!(
        listed,
        vec![
            (ChangeKind::Changed, String::from("address.city")),
            (ChangeKind::Changed, String::from("count")),
            (ChangeKind::Removed, String::from("note")),
            (ChangeKind::Added, String::from("shipped")),
            (ChangeKind::Changed, String::from("status")),
            (ChangeKind::Changed, String::from("tags[1]")),
            (ChangeKind::Added, String::from("tags[2]")),
        ]
    );
    // How many there are of each kind is kept beside the list, those in maps and arrays included.
    let counts = Counts {
        added: 2,
        changed: 4,
        removed: 1,
    };
    assert_eq!(diff.changes.counts(), counts);
    // The integer that became a double is a change: an integer never equals a double.
    let count = diff.changes.get(1).unwrap();
    assert_eq!(count.before, Some(Value::Integer(2)));
    assert_eq!(count.after, Some(Value::Double(2.0)));
    assert!(!diff.is_same());
    assert_eq!(apply(Some(&before), &diff), Some(after));
}

#[test]
fn sameness_is_that_of_job_040() {
    covers!("JOB-040");
    // Every NaN is the same NaN; −0.0 and +0.0 differ; 1 and 1.0 differ.
    let same = diff_fields(
        Some(&map(&[("x", Value::Double(f64::NAN))])),
        Some(&map(&[(
            "x",
            Value::Double(f64::from_bits(0x7ff8_0000_0000_0001)),
        )])),
    );
    assert!(same.is_same(), "{same:?}");
    let zeros = diff_fields(
        Some(&map(&[("x", Value::Double(0.0))])),
        Some(&map(&[("x", Value::Double(-0.0))])),
    );
    assert_eq!(zeros.changes.len(), 1);
    let numbers = diff_fields(
        Some(&map(&[("x", Value::Integer(1))])),
        Some(&map(&[("x", Value::Double(1.0))])),
    );
    assert_eq!(numbers.changes.get(0).unwrap().kind, ChangeKind::Changed);
}

#[test]
fn a_value_firecraft_does_not_edit_is_compared_whole() {
    covers!("FS-094");
    let reserved = |inner: i64| {
        Value::Map(map(&[
            ("__type__", text("__vector__")),
            ("value", Value::Integer(inner)),
        ]))
    };
    let diff = diff_fields(
        Some(&map(&[("embedding", reserved(1))])),
        Some(&map(&[("embedding", reserved(2))])),
    );
    assert_eq!(diff.changes.len(), 1);
    assert_eq!(
        diff.changes.get(0).unwrap().path,
        path(&[field("embedding")])
    );
    assert_eq!(diff.changes.get(0).unwrap().kind, ChangeKind::Changed);
}

#[test]
fn a_record_created_or_deleted_is_every_field_added_or_removed() {
    covers!("FS-086");
    let fields = map(&[("a", Value::Integer(1)), ("b", Value::Null)]);
    let created = diff_fields(None, Some(&fields));
    assert!(!created.before_exists && created.after_exists);
    assert!(
        created
            .changes
            .iter()
            .all(|change| change.kind == ChangeKind::Added)
    );
    assert_eq!(apply(None, &created), Some(fields.clone()));
    let deleted = diff_fields(Some(&fields), None);
    assert!(
        deleted
            .changes
            .iter()
            .all(|change| change.kind == ChangeKind::Removed)
    );
    assert_eq!(apply(Some(&fields), &deleted), None);
    assert!(diff_fields(None, None).is_same());
}

#[test]
fn the_mask_names_changed_fields_and_whole_arrays() {
    covers!("FS-086");
    let (before, after) = order_versions();
    let diff = diff_fields(Some(&before), Some(&after));
    let mask = update_mask(&diff.changes)
        .iter()
        .map(FieldPath::format)
        .collect::<Vec<_>>();
    // A field inside a map by its full path, an array once by its field, a removed field.
    assert_eq!(
        mask,
        vec!["address.city", "count", "note", "shipped", "status", "tags"]
    );
    // A name holding a dot is quoted as one field (FS-084, KC-572).
    let dotted = diff_fields(
        Some(&map(&[("a.b", Value::Integer(1))])),
        Some(&map(&[("a.b", Value::Integer(2))])),
    );
    let mask = update_mask(&dotted.changes);
    assert_eq!(mask[0].format(), "`a.b`");
    assert_eq!(mask[0].segments(), ["a.b"]);
}

#[test]
fn a_shorter_array_is_cut_at_its_end() {
    covers!("FS-086");
    let before = map(&[(
        "items",
        Value::Array(vec![
            Value::Integer(1),
            Value::Integer(2),
            Value::Integer(3),
        ]),
    )]);
    let after = map(&[("items", Value::Array(vec![Value::Integer(9)]))]);
    let diff = diff_fields(Some(&before), Some(&after));
    let kinds = diff
        .changes
        .iter()
        .map(|change| (change.kind, change.path.text()))
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec![
            (ChangeKind::Changed, String::from("items[0]")),
            (ChangeKind::Removed, String::from("items[1]")),
            (ChangeKind::Removed, String::from("items[2]")),
        ]
    );
    assert_eq!(apply(Some(&before), &diff), Some(after));
}

// ----- The comparison of two texts ------------------------------------------------------------

#[test]
fn two_texts_are_compared_line_by_line() {
    covers!("FS-086");
    let before = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}";
    let after = "{\n  \"a\": 1,\n  \"b\": 20,\n  \"c\": 3,\n  \"d\": 4\n}";
    let lines = diff_lines(before, after);
    let kinds = lines.iter().map(|line| line.kind).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec![
            LineKind::Same,
            LineKind::Same,
            LineKind::Removed,
            LineKind::Removed,
            LineKind::Added,
            LineKind::Added,
            LineKind::Added,
            LineKind::Same,
        ]
    );
    assert_eq!(first_text(&lines), before);
    assert_eq!(second_text(&lines), after);
    let found = hunks(&lines);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, ChangeKind::Changed);
    // Each line keeps its number in its own text.
    assert_eq!(lines[4].after, Some(3));
    assert_eq!(lines[2].before, Some(3));
}

#[test]
fn texts_too_long_to_compare_closely_are_still_compared_truly() {
    covers!("FS-086");
    let before = (0..3_000)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let after = (0..3_000)
        .map(|n| (n * 7).to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let lines = diff_lines(&before, &after);
    assert_eq!(first_text(&lines), before);
    assert_eq!(second_text(&lines), after);
}

proptest! {
    #![proptest_config(config(256))]

    // The difference of a record with itself is empty, and applying the difference of two
    // records to the first gives the second (UX-114, the confirmation FS-084 shows).
    #[test]
    fn a_record_differs_from_itself_in_nothing_and_its_changes_give_the_second(
        (first, second) in values::two_versions(3)
    ) {
        covers!(P: "FS-084");
        prop_assert!(diff_fields(Some(&first), Some(&first)).is_same());
        let diff = diff_fields(Some(&first), Some(&second));
        prop_assert_eq!(apply(Some(&first), &diff), Some(second.clone()));
        // "Same" is JOB-040's equality.
        prop_assert_eq!(diff.changes.is_empty(), first == second);
        let count = |kind| diff.changes.iter().filter(|change| change.kind == kind).count();
        let counts = Counts {
            added: count(ChangeKind::Added),
            changed: count(ChangeKind::Changed),
            removed: count(ChangeKind::Removed),
        };
        prop_assert_eq!(diff.changes.counts(), counts);
        // Every field the mask lists is a field of one version or the other.
        for path in update_mask(&diff.changes) {
            let top = &path.segments()[0];
            prop_assert!(first.get(top).is_some() || second.get(top).is_some());
        }
    }

    #[test]
    fn a_text_comparison_gives_back_both_texts(
        before in prop::collection::vec(prop::sample::select(&["a", "b", "c", "", "{", "}"][..]), 0..30),
        after in prop::collection::vec(prop::sample::select(&["a", "b", "c", "", "{", "}"][..]), 0..30),
    ) {
        covers!(P: "FS-084");
        let before = before.join("\n");
        let after = after.join("\n");
        let lines = diff_lines(&before, &after);
        prop_assert_eq!(first_text(&lines), before.clone());
        prop_assert_eq!(second_text(&lines), after);
        prop_assert!(hunks(&diff_lines(&before, &before)).is_empty());
    }
}
