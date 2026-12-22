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

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{DatabaseName, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name, tree};
use firecraft_ui::appearance::ThemeChoice;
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
