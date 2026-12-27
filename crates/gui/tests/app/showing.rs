//! How values are shown: what the display settings change on the screen, and that nothing which
//! is copied or edited changes with them.

use firecraft_gui::app::AppView;
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;
use serde_json::json;

use crate::below::{deep, expand, on, tree};
use crate::columns::wide;
use crate::editing::part;
use crate::firestore::{cells, collection, menu_of, select, stocked};
use crate::pictures::{first, pictures};
use crate::rig::{Rig, window};
use crate::say::{assert_says, fill, has};

/// The switch of the toolbar.
const PREVIEWS: &str = "Previews of maps and arrays in this view";

fn users(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(wide());
    collection(rig, &mut stage, "users");
    stage
}

fn shows(stage: &mut Stage<AppView>, text: &str) -> bool {
    cells(stage).iter().any(|cell| cell.contains(text))
}

/// Everything about how values look that is not the default.
fn all_changed(rig: &Rig) {
    let all = json!({
        "time_zone": "utc",
        "timestamp_format": "custom",
        "timestamp_pattern": "dd.MM.yyyy 'at' HH",
        "number_grouping": true,
        "fraction_digits": 1,
        "geopoint_format": "degrees_minutes_seconds",
        "id_length": 8,
        "string_quotes": true,
        "empty_string_label": "(empty)",
        "grid_lines": false,
        "data_font": "interface",
        "data_text_size": 16,
    });
    for (key, value) in all.as_object().unwrap() {
        rig.set(&format!("appearance.{key}"), value.clone());
    }
}

#[test]
fn a_table_and_its_details_follow_every_display_setting_without_a_request() {
    covers!(UI: "UX-212");
    let rig = stocked();
    let mut stage = users(&rig);
    assert!(shows(&mut stage, "Ada Example"));
    assert!(shows(&mut stage, "2024-02-11T09:30:00"));
    assert!(shows(&mut stage, "10.25"));
    rig.network.forget_sent();
    all_changed(&rig);
    rig.follow(&mut stage);
    rig.settle(&mut stage);
    for text in [
        "\"Ada Example\"",
        "11.02.2024 at 09",
        "10.2",
        "empty string",
    ] {
        assert!(shows(&mut stage, text), "{text}: {:?}", cells(&mut stage));
    }
    assert!(!shows(&mut stage, "10.25"));
    assert_says(&mut stage, "Shown approximately");
    select(&rig, &mut stage, "ada", Modifiers::none());
    if !has(&mut stage, "Button", "Close details") {
        rig.click(&mut stage, "Button", "Details");
    }
    // The panel says it of its own fields, and not the table beside it.
    let field = |stage: &mut Stage<AppView>, name: &str| stage.node("Label", name);
    let joined = field(&mut stage, "joined");
    assert_eq!(joined.value, "11.02.2024 at 09");
    let said = joined.description;
    assert!(said.contains("Shown approximately"), "{said}");
    assert!(
        said.contains("2024-02-11T09:30:00"),
        "in UTC, whole: {said}"
    );
    let name = field(&mut stage, "name");
    assert_eq!(name.value, "\"Ada Example\"");
    assert!(!name.description.contains("approximately"));
    pictures(&rig, &mut stage, "display-changed", true);
    rig.adapt(&mut stage, wide());
    rig.click(&mut stage, "RadioButton", "Tree");
    pictures(&rig, &mut stage, "display-changed-tree", true);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn what_is_copied_is_the_value_and_not_how_it_is_shown() {
    covers!(UI: "UX-212", "UX-066");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(
            crate::firestore::DEFAULT,
            "users/a-rather-long-identifier",
            json!({
                "age": {"integerValue": "1234567"},
                "score": {"doubleValue": 1234.5678},
                "joined": {"timestampValue": "2024-02-11T09:30:00.123456Z"},
                "name": {"stringValue": ""},
            }),
        );
    });
    all_changed(&rig);
    let mut stage = users(&rig);
    assert!(shows(&mut stage, "1,234,567"), "{:?}", cells(&mut stage));
    for (shown, exact) in [
        ("1,234,567", "1234567"),
        ("1,234.6", "1234.5678"),
        ("11.02.2024 at 09", "\"2024-02-11T09:30:00.123456Z\""),
    ] {
        let copies = |stage: &mut Stage<AppView>| {
            let cell = stage.tree().starting("GridCell", shown);
            stage.click(&cell);
            rig.press(stage, "secondary-c");
            stage.clipboard().unwrap_or_default()
        };
        assert_eq!(copies(&mut stage), exact, "{shown}");
        menu_of(&rig, &mut stage, "GridCell", shown);
        rig.click(&mut stage, "MenuItem", "Copy the value");
        let copied = stage.clipboard();
        assert_eq!(copied.as_deref(), Some(exact), "{shown}, from the menu");
    }
    // The ID is shortened on the screen alone.
    let long = "a-rather-long-identifier";
    let id = stage.tree().starting("GridCell", "a-rat");
    stage.click(&id);
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().as_deref(), Some(long));

    // In the tree as well.
    rig.click(&mut stage, "RadioButton", "Tree");
    let document = stage.tree().starting("GridCell", "a-rat");
    stage.click(&document);
    rig.press(&mut stage, "right");
    menu_of(&rig, &mut stage, "GridCell", "1,234,567");
    rig.click(&mut stage, "MenuItem", "Copy the value");
    assert_eq!(stage.clipboard().as_deref(), Some("1234567"));
}

/// What is loaded below a document is written as the documents of the table are, and so are its
/// tips, its copies and what is typed in its cells.
#[test]
fn what_is_below_a_document_of_the_tree_follows_the_display_settings() {
    covers!(UI: "UX-212", "UX-066", "UX-211");
    let rig = deep();
    let long = "a-rather-long-identifier";
    rig.network.firestore(|firestore| {
        firestore.put(
            crate::firestore::DEFAULT,
            &format!("users/ada/notes/{long}"),
            json!({
                "exact": {"doubleValue": 1234.5678},
                "seen": {"timestampValue": "2024-02-11T09:30:00.123456Z"},
                "text": {"stringValue": "word"},
            }),
        );
    });
    let mut stage = tree(&rig);
    expand(&rig, &mut stage, "ada");
    for text in [long, "1234.5678", "word"] {
        assert!(shows(&mut stage, text), "{text}");
    }
    rig.network.forget_sent();
    all_changed(&rig);
    rig.follow(&mut stage);
    rig.settle(&mut stage);
    for text in ["1,234.6", "11.02.2024 at 09", "\"word\""] {
        assert!(shows(&mut stage, text), "{text}: {:?}", cells(&mut stage));
    }
    let cut = stage.tree().starting("GridCell", "a-rat");
    assert!(!cut.name.contains(long), "{}", cut.name);
    let tip = stage.tree().starting("GridCell", "1,234.6").description;
    assert!(tip.contains("Shown approximately"), "{tip}");
    for (shown, exact) in [("1,234.6", "1234.5678"), ("a-rat", long)] {
        on(&rig, &mut stage, shown, "secondary-c");
        assert_eq!(stage.clipboard().as_deref(), Some(exact), "{shown}");
    }
    menu_of(&rig, &mut stage, "GridCell", "1,234.6");
    rig.click(&mut stage, "MenuItem", "Copy the value");
    assert_eq!(stage.clipboard().as_deref(), Some("1234.5678"));
    // What is typed is the value itself.
    on(&rig, &mut stage, "1,234.6", "enter");
    let of = format!("exact of {long}");
    let typed = part(&mut stage, &of, "TextInput", "Value").value;
    assert_eq!(typed, "1234.5678");
    rig.press(&mut stage, "escape");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

/// The names have the room that their text takes as Settings has it written.
#[test]
fn the_names_of_the_tree_are_as_wide_as_settings_has_them_written() {
    covers!(UI: "UX-208", "UX-212", "UX-346");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        let id = "users/an-identifier-of-25-signs";
        firestore.put(crate::firestore::DEFAULT, id, json!({}));
    });
    let mut stage = tree(&rig);
    let mut width = |key: &str, value: serde_json::Value| {
        rig.set(&format!("appearance.{key}"), value);
        rig.follow(&mut stage);
        rig.settle(&mut stage);
        stage.node("ColumnHeader", "Name").width()
    };
    let small = width("data_text_size", json!(12));
    let large = width("data_text_size", json!(16));
    assert!(large > small * 1.2, "{small} {large}");
    let cut = width("id_length", json!(8));
    assert!(cut < large - 60.0, "{cut} {large}");
}

#[test]
fn the_text_of_data_has_the_size_that_settings_gives_it_and_the_rows_have_room_for_it() {
    covers!(UI: "UX-346");
    let rig = stocked();
    let mut stage = users(&rig);
    let height = |stage: &mut Stage<AppView>| {
        let cell = stage.tree().starting("GridCell", "ada");
        cell.height()
    };
    let regular = height(&mut stage);
    rig.set("appearance.data_text_size", 16);
    rig.set("appearance.density", "compact");
    rig.follow(&mut stage);
    rig.settle(&mut stage);
    let large = height(&mut stage);
    rig.set("appearance.data_text_size", 12);
    rig.follow(&mut stage);
    rig.settle(&mut stage);
    let small = height(&mut stage);
    assert!(small < regular, "{small} {regular}");
    assert!(small < large, "{small} {large}");
}

#[test]
fn every_column_has_the_width_that_settings_fixes_until_it_is_dragged() {
    covers!(UI: "UX-201");
    let rig = stocked();
    let mut stage = users(&rig);
    let widths = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let headers: Vec<f32> = tree
            .all("ColumnHeader")
            .filter(|header| ["age", "name", "score"].contains(&header.name.as_str()))
            .map(firecraft_testkit::gui::Node::width)
            .collect();
        headers
    };
    let own = widths(&mut stage);
    assert!(own.windows(2).any(|two| (two[0] - two[1]).abs() > 1.0));
    rig.set("appearance.column_width", 120);
    rig.set("appearance.fixed_column_width", true);
    rig.follow(&mut stage);
    rig.settle(&mut stage);
    let fixed = widths(&mut stage);
    assert!(fixed.len() >= 2, "{fixed:?}");
    assert!(
        fixed.iter().all(|width| (width - 120.0).abs() < 1.5),
        "{fixed:?}"
    );
    // The one that is dragged has a width of its own from then on, and no other.
    let bounds = stage.node("ColumnHeader", "age").bounds.unwrap();
    let edge = (bounds[2] - 3.0, f32::midpoint(bounds[1], bounds[3]));
    stage.drag(edge, (edge.0 + 60.0, edge.1));
    rig.settle(&mut stage);
    let dragged = |stage: &mut Stage<AppView>| {
        let width = stage.node("ColumnHeader", "age").width();
        let name = stage.node("ColumnHeader", "name").width();
        ((width - 180.0).abs() < 1.5, (name - 120.0).abs() < 1.5)
    };
    assert_eq!(dragged(&mut stage), (true, true));
    rig.set("appearance.column_width", 121);
    rig.follow(&mut stage);
    rig.settle(&mut stage);
    assert_eq!(dragged(&mut stage), (true, true), "it stays as it was left");
}

#[test]
fn a_card_marks_what_it_does_not_show_exactly() {
    covers!(UI: "UX-212", "UX-066");
    let rig = stocked();
    all_changed(&rig);
    let mut stage = users(&rig);
    rig.adapt(&mut stage, window(360.0, 760.0));
    let card = stage.tree().starting("ListItem", "ada").name.clone();
    assert!(card.contains("city: \"Lisbon\""), "{card}");
    let after = |text: &str| card.split(text).nth(1).unwrap_or_default().to_owned();
    let marked = |text: &str| after(text).starts_with(", Shown approximately");
    assert!(marked("joined: 11.02.2024 at 09"), "{card}");
    assert!(!marked("age: 36"), "{card}");
}

#[test]
fn previews_are_switched_for_one_view_which_keeps_that_over_a_restart() {
    covers!(UI: "UX-204");
    let rig = stocked();
    let mut stage = users(&rig);
    assert!(shows(&mut stage, "city"), "{:?}", cells(&mut stage));
    rig.network.forget_sent();
    let on = stage.node("Button", PREVIEWS);
    assert_eq!(on.toggled.as_deref(), Some("True"));
    rig.click(&mut stage, "Button", PREVIEWS);
    assert!(!shows(&mut stage, "city"), "{:?}", cells(&mut stage));
    // Another view follows Settings, and so does this one no longer.
    rig.set("appearance.inline_previews", false);
    rig.set("appearance.inline_previews", true);
    rig.follow(&mut stage);
    assert!(!shows(&mut stage, "city"));
    rig.click(&mut stage, "RadioButton", "Tree");
    let off = stage.node("Button", PREVIEWS);
    assert_eq!(
        off.toggled.as_deref(),
        Some("False"),
        "the tree is the same view"
    );
    rig.click(&mut stage, "RadioButton", "Table");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    drop(stage);

    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    let mut stage = again.mount(wide());
    again.settle(&mut stage);
    again.click(&mut stage, "Button", "Load");
    assert_eq!(
        stage.node("Button", PREVIEWS).toggled.as_deref(),
        Some("False")
    );
}

#[test]
fn a_narrow_window_switches_previews_from_the_menu() {
    covers!(UI: "UX-204");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.adapt(&mut stage, window(360.0, 760.0));
    assert!(!has(&mut stage, "Button", PREVIEWS));
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Hide previews of maps and arrays");
    rig.click(&mut stage, "Button", "Actions for users");
    assert!(has(
        &mut stage,
        "MenuItem",
        "Show previews of maps and arrays"
    ));
}

#[test]
fn a_text_setting_is_typed_and_one_that_cannot_be_is_refused_beside_it() {
    covers!(UI: "UX-212");
    let rig = Rig::open();
    let mut stage = rig.mount(window(1_280.0, 6_000.0));
    rig.press(&mut stage, "secondary-,");
    fill(&rig, &mut stage, "Label of an empty string", "(leer)");
    rig.press(&mut stage, "enter");
    assert_eq!(rig.setting("appearance.empty_string_label"), "(leer)");
    fill(&rig, &mut stage, "Length of identifiers", "7");
    rig.press(&mut stage, "enter");
    assert_eq!(rig.setting("appearance.id_length"), "none");
    assert!(stage.node("TextInput", "Length of identifiers").invalid);
    fill(&rig, &mut stage, "Length of identifiers", "12");
    rig.press(&mut stage, "enter");
    assert_eq!(rig.setting("appearance.id_length"), 12);
    fill(&rig, &mut stage, "Length of identifiers", "");
    rig.press(&mut stage, "enter");
    assert_eq!(rig.setting("appearance.id_length"), "none");
}

#[test]
fn the_numbers_of_the_interface_are_grouped_as_settings_says_and_those_of_data_are_not() {
    covers!(UI: "UX-212");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for number in 5_000..6_100 {
            firestore.put(
                crate::firestore::DEFAULT,
                &format!("many/{number:05}"),
                json!({"n": {"integerValue": number.to_string()}}),
            );
        }
    });
    rig.set("behavior.firestore_page_size", 1_000);
    rig.set("safety.large_read_items", 100_000);
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "many");
    assert_says(&mut stage, "1,000 ");
    assert!(shows(&mut stage, "5000") && !shows(&mut stage, "5,000"));
    rig.set("appearance.digit_grouping", "none");
    rig.follow(&mut stage);
    rig.settle(&mut stage);
    assert!(!crate::say::says(&mut stage, "1,000 "));
    assert_says(&mut stage, "1000 ");
}
