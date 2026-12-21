//! The difference view (UX-114): the comparison of two versions of a record field by field and
//! of two texts line by line, as pure functions with unit and property tests, and the view
//! that shows them side by side or inline, marks each difference with `+`, `−` or `~`, tells
//! assistive technology its kind and path, and steps through them.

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

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{DatabaseName, FieldPath, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name, tree};
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::data_views::diff::{
    ChangeKind, DiffPath, LineKind, Step, apply, diff_fields, diff_lines, first_text, hunks,
    second_text, update_mask,
};
use firecraft_ui::data_views::{DiffInput, DiffLayout, DiffState, DisplaySettings, diff_view};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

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

// ----- The comparison of two records ------------------------------------------------------------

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
    // The integer that became a double is a change: an integer never equals a double.
    let count = &diff.changes[1];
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
    assert_eq!(numbers.changes[0].kind, ChangeKind::Changed);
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
    assert_eq!(diff.changes[0].path, path(&[field("embedding")]));
    assert_eq!(diff.changes[0].kind, ChangeKind::Changed);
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

// ----- The view --------------------------------------------------------------------------------

/// Widths of the three size classes: Compact, Medium and wide.
const WIDTHS: [f32; 3] = [360.0, 800.0, 1280.0];
const HEIGHT: f32 = 420.0;

type Rig = Harness<'static, DiffState>;

fn mount(state: DiffState, mount: Mount) -> Rig {
    let settings = DisplaySettings::default();
    let this = this();
    mount.build(state, move |ui, state| {
        let input = DiffInput {
            label: "Changes to orders/o1",
            before_label: "As read",
            after_label: "Your changes",
            settings: &settings,
            this: &this,
            system: None,
        };
        diff_view(ui, "diff", state, &input);
    })
}

fn records() -> DiffState {
    let (before, after) = order_versions();
    DiffState::records(Some(&before), Some(&after))
}

fn status(harness: &Rig) -> String {
    harness
        .query_all_by_role(Role::Status)
        .map(|node| {
            let node = node.accesskit_node();
            node.label().or_else(|| node.value()).unwrap_or_default()
        })
        .find(|label| label.starts_with("Difference") || label.starts_with("No differences"))
        .unwrap_or_default()
}

#[test]
fn each_difference_is_told_with_its_kind_and_path() {
    covers!(UI: "UX-114", "UX-123");
    let harness = mount(records(), Mount::new(1280.0).height(HEIGHT).still());
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    let list = harness.get_by_role(Role::List);
    assert_eq!(
        list.accesskit_node().label().as_deref(),
        Some("Changes to orders/o1")
    );
    let items = harness
        .query_all_by_role(Role::ListItem)
        .map(|node| node.accesskit_node().label().unwrap_or_default())
        .collect::<Vec<_>>();
    assert!(
        items.contains(&String::from("Changed: address.city")),
        "{items:?}"
    );
    assert!(items.contains(&String::from("Removed: note")), "{items:?}");
    assert!(items.contains(&String::from("Added: shipped")), "{items:?}");
    // Both versions of a change are said, by their names.
    let city = harness.get_by_label("Changed: address.city");
    let description = city.accesskit_node().description().unwrap_or_default();
    assert!(description.contains("As read: Oslo"), "{description}");
    assert!(
        description.contains("Your changes: Bergen"),
        "{description}"
    );
    assert_eq!(status(&harness), "Difference 1 of 7: Changed: address.city");
}

#[test]
fn next_and_previous_difference_step_through_them() {
    covers!(UI: "UX-114");
    let mut harness = mount(records(), Mount::new(1280.0).height(HEIGHT).still());
    harness.get_by_label("Next difference").click();
    harness.run_ok();
    assert_eq!(harness.state().current(), 1);
    assert_eq!(status(&harness), "Difference 2 of 7: Changed: count");
    harness.get_by_label("Previous difference").click();
    harness.run_ok();
    harness.get_by_label("Previous difference").click();
    harness.run_ok();
    // Before the first, the last.
    assert_eq!(harness.state().current(), 6);
    // From the keyboard alone: the buttons are in the Tab order and take Enter.
    harness.get_by_label("Next difference").focus();
    harness.run_ok();
    harness.key_press(egui::Key::Enter);
    harness.run_ok();
    assert_eq!(harness.state().current(), 0);
}

#[test]
fn inline_or_side_by_side_at_the_users_choice() {
    covers!(UI: "UX-114");
    let mut harness = mount(records(), Mount::new(1280.0).height(HEIGHT).still());
    assert_eq!(harness.state().layout, DiffLayout::SideBySide);
    harness.get_by_label("Inline").click();
    harness.run_ok();
    assert_eq!(harness.state().layout, DiffLayout::Inline);
    assert!(harness.query_by_label("Changed: status").is_some());
    // Too narrow for two columns, the view sets them inline and says why side by side is off.
    let narrow = mount(records(), Mount::new(360.0).height(HEIGHT).still());
    assert!(
        tree::problems(&narrow).is_empty(),
        "{:#?}",
        tree::problems(&narrow)
    );
}

#[test]
fn two_texts_are_shown_line_by_line_with_their_marks() {
    covers!(UI: "UX-114");
    let state = DiffState::texts("a\nb\nc", "a\nB\nc\nd");
    let harness = mount(state, Mount::new(1280.0).height(HEIGHT).still());
    let items = harness
        .query_all_by_role(Role::ListItem)
        .map(|node| node.accesskit_node().label().unwrap_or_default())
        .collect::<Vec<_>>();
    assert!(
        items.contains(&String::from("Removed: line 2")),
        "{items:?}"
    );
    assert!(items.contains(&String::from("Added: line 2")), "{items:?}");
    assert!(items.contains(&String::from("Added: line 4")), "{items:?}");
    assert_eq!(harness.state().count(), 2);
}

#[test]
fn the_same_versions_say_so() {
    covers!(UI: "UX-114");
    let fields = map(&[("a", Value::Integer(1))]);
    let harness = mount(
        DiffState::records(Some(&fields), Some(&fields)),
        Mount::new(800.0).height(HEIGHT).still(),
    );
    assert!(
        harness
            .query_by_label("The two versions are the same.")
            .is_some()
    );
    assert_eq!(status(&harness), "No differences");
    let created = mount(
        DiffState::records(None, Some(&fields)),
        Mount::new(800.0).height(HEIGHT).still(),
    );
    assert!(created.query_by_label("As read does not exist.").is_some());
}

fn take_pictures(subject: &str, build: impl Fn() -> DiffState, after: impl Fn(&mut Rig)) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for width in WIDTHS {
            let mount_at = Mount::new(width).height(HEIGHT).theme(theme).still();
            let mut harness = mount(build(), mount_at);
            after(&mut harness);
            harness.run_ok();
            assert!(
                tree::problems(&harness).is_empty(),
                "{:#?}",
                tree::problems(&harness)
            );
            snapshot(&harness, &snapshot_name(subject, &mount_at)).unwrap();
        }
    }
}

#[test]
fn pictures_of_two_records_side_by_side() {
    covers!(UI: "UX-114");
    take_pictures("data-diff-records", records, |harness| {
        harness.state_mut().next();
    });
}

#[test]
fn pictures_of_two_records_inline() {
    covers!(UI: "UX-114");
    take_pictures(
        "data-diff-records-inline",
        || {
            let mut state = records();
            state.layout = DiffLayout::Inline;
            state
        },
        |_| {},
    );
}

#[test]
fn pictures_of_two_texts() {
    covers!(UI: "UX-114");
    take_pictures(
        "data-diff-texts",
        || {
            DiffState::texts(
                "{\n  \"city\": \"Oslo\",\n  \"count\": 2,\n  \"note\": \"door\"\n}",
                "{\n  \"city\": \"Bergen\",\n  \"count\": 2,\n  \"shipped\": true\n}",
            )
        },
        |_| {},
    );
}
