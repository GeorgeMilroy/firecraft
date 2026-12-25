//! The copy of the columns that the user chooses, of the rows that are selected: as CSV, JSON or
//! JSON Lines, with or without the types, and each value once.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;
use serde_json::{Value, json};

use crate::blocks::drag;
use crate::columns::{of_header, wide};
use crate::firestore::{DEFAULT, collection, menu_of, select, stocked};
use crate::menus::{palette_offers, usable};
use crate::pictures::{first, pictures};
use crate::querying::last;
use crate::rig::Rig;
use crate::say::{assert_says, has};
use crate::several::{peopled, result};

const OF_COLUMN: &str = "Copy values of the column…";

fn people(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(wide());
    collection(rig, &mut stage, "users");
    stage
}

fn copied(stage: &mut Stage<AppView>) -> String {
    stage.clipboard().unwrap_or_default()
}

/// Chooses JSON in the sheet; the view of the tab has the same name.
fn as_json(rig: &Rig, stage: &mut Stage<AppView>) {
    let choice = last(stage, "RadioButton", "JSON");
    stage.click(&choice);
    rig.settle(stage);
}

/// Selects the rows from `from` to `to`.
fn rows(rig: &Rig, stage: &mut Stage<AppView>, from: &str, to: &str) {
    select(rig, stage, from, Modifiers::none());
    select(rig, stage, to, Modifiers::shift());
}

#[test]
fn a_column_is_copied_from_its_header_once_for_each_value() {
    covers!(UI: "UX-217", "UX-205", "SEC-033");
    let rig = stocked();
    let mut stage = people(&rig);
    let header = stage.tree().starting("ColumnHeader", "active");
    stage.click_with(header.middle(), gpui::MouseButton::Right, Modifiers::none());
    rig.settle(&mut stage);
    let offer = stage.node("MenuItem", OF_COLUMN);
    assert!(offer.disabled && offer.description.contains("No row is selected."));
    rig.press(&mut stage, "escape");

    rows(&rig, &mut stage, "ada", "emil");
    rig.network.forget_sent();
    of_header(&rig, &mut stage, "active", OF_COLUMN);
    assert_says(&mut stage, "Copy columns of 5 rows");
    assert_says(&mut stage, "CSV keeps no types");
    assert_eq!(stage.clipboard(), None);
    rig.click(&mut stage, "CheckBox", "Only unique values");
    rig.click(&mut stage, "Button", "Copy");
    assert_eq!(copied(&mut stage), "active\r\ntrue\r\nfalse\r\n");
    assert_says(&mut stage, "The values of 2 rows were copied.");
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("active"), "the focus is back");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn columns_are_copied_as_json_and_as_json_lines_with_and_without_types() {
    covers!(UI: "UX-217");
    let rig = stocked();
    let mut stage = people(&rig);
    for name in ["address", "note"] {
        of_header(&rig, &mut stage, name, "Hide the column");
    }
    rows(&rig, &mut stage, "ada", "berto");
    menu_of(&rig, &mut stage, "GridCell", "ada");
    let offer = stage.node("MenuItem", "Copy columns of 2 rows…");
    assert!(offer.description.contains("2 columns"));
    rig.click(&mut stage, "MenuItem", "Copy columns of 2 rows…");
    // The column of the cell is chosen, and those that are hidden are not there.
    assert!(!has(&mut stage, "CheckBox", "address"));
    rig.click(&mut stage, "CheckBox", "score");
    rig.click(&mut stage, "RadioButton", "JSON Lines");
    rig.click(&mut stage, "Button", "Copy");
    let lines: Vec<Value> = copied(&mut stage)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1], json!({"__id__": "berto", "score": 10.25}));

    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Copy columns of 2 rows…");
    rig.click(&mut stage, "CheckBox", "joined");
    as_json(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Copy");
    let typed: Value = serde_json::from_str(&copied(&mut stage)).unwrap();
    assert!(typed[0]["joined"].is_object(), "{typed}");
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Copy columns of 2 rows…");
    rig.click(&mut stage, "CheckBox", "joined");
    as_json(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", "With their types, as Typed JSON");
    assert_says(&mut stage, "Plain JSON keeps no types.");
    rig.click(&mut stage, "Button", "Copy");
    let plain: Value = serde_json::from_str(&copied(&mut stage)).unwrap();
    assert!(plain[0]["joined"].is_string(), "{plain}");
}

#[test]
fn rows_without_a_value_are_left_out_of_json_and_counted() {
    covers!(UI: "UX-217");
    let rig = stocked();
    let mut stage = people(&rig);
    let copy = |stage: &mut Stage<AppView>, form: &str, unique: bool| {
        of_header(&rig, stage, "active", OF_COLUMN);
        let form = last(stage, "RadioButton", form);
        stage.click(&form);
        rig.settle(stage);
        if unique {
            rig.click(stage, "CheckBox", "Only unique values");
        }
        rig.click(stage, "Button", "Copy");
        copied(stage)
    };
    rows(&rig, &mut stage, "ada", "ghost");
    let all: Value = serde_json::from_str(&copy(&mut stage, "JSON", false)).unwrap();
    assert_eq!(all, json!([true, false, true, true, false, false]));
    let left_out = "1 row has no value in this column and was left out.";
    assert_says(
        &mut stage,
        &format!("The values of 6 rows were copied. {left_out}"),
    );
    assert_eq!(copy(&mut stage, "JSON Lines", true), "true\nfalse");
    assert_says(
        &mut stage,
        &format!("The values of 2 rows were copied. {left_out}"),
    );
    let csv = copy(&mut stage, "CSV", false);
    assert_eq!(csv.lines().count(), 8, "it keeps an empty line: {csv}");
    assert_says(&mut stage, "The values of 7 rows were copied.");
    // Of the one that has none there is nothing to copy.
    select(&rig, &mut stage, "ghost", Modifiers::none());
    assert_eq!(copy(&mut stage, "JSON", false), csv);
    assert_says(&mut stage, "Nothing was copied.");
}

#[test]
fn what_a_spreadsheet_would_run_is_changed_unless_that_is_turned_off() {
    covers!(UI: "UX-217");
    let rig = stocked();
    let mut stage = people(&rig);
    of_header(&rig, &mut stage, "address", "Hide the column");
    select(&rig, &mut stage, "ghost", Modifiers::none());
    let guard = "Change values that a spreadsheet would run as a formula";
    for on in [true, false] {
        of_header(&rig, &mut stage, "note", OF_COLUMN);
        if !on {
            rig.click(&mut stage, "CheckBox", guard);
        }
        rig.click(&mut stage, "Button", "Copy");
        let text = copied(&mut stage);
        assert_eq!(text.contains("'=HYPERLINK"), on, "{text}");
        assert!(text.contains("=HYPERLINK"));
    }
}

#[test]
fn a_block_chooses_its_columns_and_all_rows_need_every_document() {
    covers!(UI: "UX-217", "UX-105", "SEC-061");
    let rig = stocked();
    let mut stage = people(&rig);
    drag(&rig, &mut stage, "berto", "chidi");
    rig.press(&mut stage, "shift-right");
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    rig.click(&mut stage, "MenuItem", "Copy columns of 2 rows…");
    rig.click(&mut stage, "Button", "Copy");
    assert_eq!(
        copied(&mut stage),
        "__id__,active\r\nberto,false\r\nchidi,true\r\n"
    );
    // One that cannot be read comes while the sheet is open.
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "secondary-a");
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/held-id", json!({"x": {"heldType": 1}}));
    });
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    rig.press(&mut stage, "secondary-a");
    of_header(&rig, &mut stage, "age", OF_COLUMN);
    rig.network.gate.release();
    rig.settle(&mut stage);
    if has(&mut stage, "Button", "Copy") {
        rig.click(&mut stage, "Button", "Copy");
    }
    assert!(!copied(&mut stage).starts_with("age"));
    assert_says(&mut stage, "cannot be read here");
}

#[test]
fn columns_of_a_result_are_copied_with_their_targets() {
    covers!(UI: "UX-217", "FS-211", "UX-028");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.adapt(&mut stage, wide());
    rows(&rig, &mut stage, "berto", "zoe");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    let mut entries = usable(&rig, &mut stage);
    entries.retain(|entry| entry.starts_with("Copy"));
    assert!(
        entries
            .iter()
            .any(|entry| entry.starts_with("Copy columns"))
    );
    rig.press(&mut stage, "escape");
    palette_offers(&rig, &mut stage, &entries);
    of_header(&rig, &mut stage, "age", OF_COLUMN);
    rig.click(&mut stage, "CheckBox", "Target");
    rig.click(&mut stage, "RadioButton", "JSON Lines");
    let typed = stage.node("CheckBox", "With their types, as Typed JSON");
    assert!(typed.disabled && typed.toggled.as_deref() == Some("False"));
    assert_says(&mut stage, "The rows are of several databases");
    rig.click(&mut stage, "Button", "Copy");
    let text = copied(&mut stage);
    let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(last["age"], json!(44), "{text}");
    assert!(
        last["__target__"]
            .as_str()
            .unwrap()
            .contains("On this machine")
    );
}

#[test]
fn pictures_of_the_columns_to_copy() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rows(&rig, &mut stage, "ada", "emil");
    of_header(&rig, &mut stage, "address", "Hide the column");
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Copy columns of 5 rows…");
    rig.click(&mut stage, "CheckBox", "age");
    rig.click(&mut stage, "RadioButton", "JSON Lines");
    rig.click(&mut stage, "CheckBox", "Only unique values");
    pictures(&rig, &mut stage, "copy-columns", false);
}
