//! Values edited in their cells of the table.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Setup, Stage};
use serde_json::json;

use crate::editing::{beside, has, held, is_unsaved, others_set, part, select, wait};
use crate::firestore::{DEFAULT, collection, menu_of, says, stocked};
use crate::pictures::{everywhere, first, pictures, pictures_with_room};
use crate::querying::last;
use crate::rig::{Rig, window};
use crate::say::fill;

/// Double clicks the cell that shows `text`.
pub fn open(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    let cell = stage.tree().starting("GridCell", text);
    stage.click(&cell);
    let at = cell.middle();
    stage.push(at, gpui::MouseButton::Left, gpui::Modifiers::none(), 2);
    stage.release(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    rig.settle(stage);
}

fn value(stage: &mut Stage<AppView>, cell: &str) -> Node {
    part(stage, cell, "TextInput", "Value")
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    tree.focused()
        .map(|node| node.name.clone())
        .unwrap_or_default()
}

#[test]
fn a_value_is_edited_in_its_cell_with_the_keyboard() {
    covers!(UI: "FS-095", "UX-105");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let cell = stage.tree().starting("GridCell", "36");
    stage.click(&cell);
    for start in ["enter", "f2"] {
        rig.press(&mut stage, start);
        assert_eq!(value(&mut stage, "age of ada").value, "36", "{start}");
        assert_eq!(focused(&mut stage), "Value");
        stage.press("ctrl-a");
        stage.enter("37");
        rig.settle(&mut stage);
        assert!(is_unsaved(&mut stage, "users"));
        rig.press(&mut stage, "escape");
        assert!(!has(&mut stage, "Group", "age of ada"));
        assert!(!is_unsaved(&mut stage, "users"));
        assert_eq!(focused(&mut stage), "36");
    }
    assert_eq!(rig.network.commits(), 0);
    for (commit, age) in [("enter", "37"), ("ctrl-s", "38")] {
        rig.press(&mut stage, "enter");
        stage.press("ctrl-a");
        stage.enter(age);
        rig.settle(&mut stage);
        rig.press(&mut stage, commit);
        assert!(has(&mut stage, "Dialog", "Save ada?"), "{commit}");
        assert!(has(&mut stage, "ListItem", "Changed: age"));
        // To go on typing sends nothing and loses nothing.
        rig.press(&mut stage, "escape");
        assert_eq!(value(&mut stage, "age of ada").value, age);
        assert_eq!(focused(&mut stage), "Value");
        rig.press(&mut stage, commit);
        // The pointer is where it pressed the last time.
        stage.advance(Duration::from_millis(600));
        rig.click(&mut stage, "Button", "Save");
        assert_eq!(
            held(&rig, "users/ada").unwrap()["age"],
            json!({"integerValue": age})
        );
        assert!(!has(&mut stage, "Group", "age of ada"));
        assert_eq!(focused(&mut stage), age);
    }
    assert_eq!(rig.network.commits(), 2);
}

#[test]
fn what_cannot_be_read_is_not_saved_from_its_cell() {
    covers!(UI: "FS-095", "UX-113", "FS-081");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let before = held(&rig, "users/ada");
    open(&rig, &mut stage, "36");
    let write = |stage: &mut Stage<AppView>, text: &str| {
        stage.press("ctrl-a");
        stage.enter(text);
        rig.settle(stage);
    };
    write(&mut stage, "two");
    for commit in ["ctrl-s", "enter"] {
        rig.press(&mut stage, commit);
        assert!(!has(&mut stage, "Dialog", "Save ada?"), "{commit}");
        let field = value(&mut stage, "age of ada");
        assert!(field.invalid && field.value == "two", "{commit}: {field}");
        assert!(
            field.description.starts_with("Enter a whole number"),
            "{commit}: {}",
            field.description
        );
        assert_eq!(focused(&mut stage), "Value", "{commit}");
    }
    assert_eq!(rig.network.commits(), 0);
    assert_eq!(held(&rig, "users/ada"), before);
    write(&mut stage, "-42");
    assert!(!value(&mut stage, "age of ada").invalid);
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let age = held(&rig, "users/ada").unwrap()["age"].clone();
    assert_eq!(age, json!({"integerValue": "-42"}));
}

#[test]
fn a_boolean_is_chosen_in_its_cell() {
    covers!(UI: "FS-095");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    open(&rig, &mut stage, "true");
    let truth = part(&mut stage, "active of ada", "RadioButton", "false");
    stage.click(&truth);
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(
        held(&rig, "users/ada").unwrap()["active"],
        json!({"booleanValue": false})
    );
}

#[test]
fn a_boolean_is_typed_in_and_left_with_the_keyboard() {
    covers!(UI: "FS-095", "UX-105", "UX-121");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let cell = stage.tree().starting("GridCell", "true");
    stage.click(&cell);
    rig.press(&mut stage, "enter");
    assert_eq!(focused(&mut stage), "true");
    assert_eq!(stage.tree().focused().unwrap().role, "RadioButton");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Group", "active of ada"));
    assert_eq!(stage.tree().focus_owner().unwrap().role, "Grid");
    // Chosen with the keys, it is dropped with Escape and saved with Enter.
    for end in ["escape", "enter"] {
        rig.press(&mut stage, "enter");
        rig.press(&mut stage, "right");
        assert_eq!(focused(&mut stage), "false");
        assert!(is_unsaved(&mut stage, "users"));
        rig.press(&mut stage, end);
        assert_eq!(has(&mut stage, "Dialog", "Save ada?"), end == "enter");
    }
    assert_eq!(rig.network.commits(), 0);
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(
        held(&rig, "users/ada").unwrap()["active"],
        json!({"booleanValue": false})
    );
    assert_eq!(focused(&mut stage), "false", "the focus returns");
}

#[test]
fn what_a_cell_cannot_hold_opens_the_document() {
    covers!(UI: "FS-095", "SEC-050");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    open(&rig, &mut stage, "{city:");
    assert!(has(&mut stage, "Heading", "ada"));
    assert!(!is_unsaved(&mut stage, "ada"));
}

#[test]
fn what_was_typed_in_a_cell_is_kept_when_the_user_goes_on_elsewhere() {
    covers!(UI: "FS-095", "UX-365");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    open(&rig, &mut stage, "36");
    stage.press("ctrl-a");
    stage.enter("forty");
    rig.settle(&mut stage);
    // It is no number: it can neither be sent nor is it dropped.
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    assert!(value(&mut stage, "age of ada").invalid);
    let chidi = stage.tree().starting("GridCell", "chidi");
    stage.click(&chidi);
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "Group", "age of ada"));
    assert!(is_unsaved(&mut stage, "users"));
    assert_eq!(value(&mut stage, "age").value, "forty");
    select(&rig, &mut stage, "chidi");
    assert!(says(&mut stage, "is not shown now"));
    // An unchanged cell is left without a trace.
    open(&rig, &mut stage, "28");
    let dana = stage.tree().starting("GridCell", "dana");
    stage.click(&dana);
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "Group", "age of chidi"));
    assert!(!has(&mut stage, "Button", "Go on editing chidi"));
    // The cell of the document that is edited goes on where it was typed.
    open(&rig, &mut stage, "36");
    assert_eq!(value(&mut stage, "age").value, "forty");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_cell_is_saved_under_the_rules_of_every_save() {
    covers!(UI: "FS-095", "FS-088");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    menu_of(&rig, &mut stage, "GridCell", "36");
    rig.click(&mut stage, "MenuItem", "Edit the value");
    stage.press("ctrl-a");
    stage.enter("37");
    rig.settle(&mut stage);
    others_set(&rig, "users/ada", &json!({"age": {"integerValue": "99"}}));
    let save = last(&mut stage, "Button", "Save…");
    stage.click(&save);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Save");
    assert!(has(&mut stage, "Dialog", "ada changed while you edited it"));
    assert_eq!(
        held(&rig, "users/ada").unwrap()["age"],
        json!({"integerValue": "99"})
    );
    rig.press(&mut stage, "escape");
    assert!(is_unsaved(&mut stage, "users"));
    assert!(has(&mut stage, "Button", "Compare and decide"));
}

/// The editor `name` lies over the cell under `column` in the row of `document`.
#[track_caller]
fn is_over(stage: &mut Stage<AppView>, name: &str, document: &str, column: &str) {
    let editor = stage.node("Group", name).bounds.unwrap();
    let row = stage.node("GridCell", document).bounds.unwrap();
    let header = stage.node("ColumnHeader", column).bounds.unwrap();
    let near = |a: f32, b: f32| (a - b).abs() < 2.0;
    assert!(near(editor[0], header[0]), "{editor:?} under {header:?}");
    assert!(near(editor[1], row[1]), "{editor:?} in {row:?}");
}

fn finds(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    rig.press(stage, "secondary-f");
    assert_eq!(focused(stage), "Find");
    stage.press("secondary-a");
    stage.enter(text);
    rig.settle(stage);
}

fn types(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    stage.press("ctrl-a");
    stage.enter(text);
    rig.settle(stage);
}

#[test]
fn find_ends_an_edit_in_which_nothing_was_typed() {
    covers!(UI: "UX-105", "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage, "36");
    assert!(has(&mut stage, "Group", "age of ada"));
    finds(&rig, &mut stage, "berto");
    assert!(!has(&mut stage, "Group", "age of ada"));
    assert!(!is_unsaved(&mut stage, "users"));
    rig.press(&mut stage, "escape");
    assert_eq!(focused(&mut stage), "berto");
}

#[test]
fn what_is_typed_in_a_cell_stays_over_it_while_find_goes_elsewhere() {
    covers!(UI: "UX-105", "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage, "36");
    types(&rig, &mut stage, "37");
    is_over(&mut stage, "age of ada", "ada", "age");
    for text in ["Ada Ex", "berto"] {
        finds(&rig, &mut stage, text);
        assert_eq!(value(&mut stage, "age of ada").value, "37", "{text}");
        is_over(&mut stage, "age of ada", "ada", "age");
    }
    // A step asked for from within the cell does not take the table back to it.
    let field = value(&mut stage, "age of ada");
    stage.click(&field);
    rig.press(&mut stage, "f3");
    assert_eq!(focused(&mut stage), "Find");
    is_over(&mut stage, "age of ada", "ada", "age");
    rig.press(&mut stage, "escape");
    assert_eq!(focused(&mut stage), "Value", "the typing goes on");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "ListItem", "Changed: age"));
    rig.click(&mut stage, "Button", "Save");
    let age = |id: &str| held(&rig, &format!("users/{id}")).unwrap()["age"].clone();
    assert_eq!(age("ada"), json!({"integerValue": "37"}));
    assert_eq!(age("berto"), json!({"integerValue": "41"}));
}

#[test]
fn a_cell_that_is_edited_out_of_view_is_named_and_led_back_to() {
    covers!(UI: "UX-105", "UX-108");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let cell = stage.tree().starting("GridCell", "0000");
    stage.click(&cell);
    rig.press(&mut stage, "right enter");
    types(&rig, &mut stage, "77");
    assert_eq!(value(&mut stage, "number of 0000").value, "77");
    finds(&rig, &mut stage, "0045");
    assert!(!has(&mut stage, "Group", "number of 0000"));
    let line = "You are editing number of 0000, whose cell is not in view.";
    assert!(says(&mut stage, line));
    // The line takes its room from the table, and not from the match.
    let grid = stage.node("Grid", "Documents of orders").bounds.unwrap();
    let found = stage.node("GridCell", "0045").bounds.unwrap();
    assert!(found[3] <= grid[3], "{found:?} in {grid:?}");
    everywhere_out_of_view(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Go on editing 0000");
    assert_eq!(value(&mut stage, "number of 0000").value, "77");
    is_over(&mut stage, "number of 0000", "0000", "number");
    assert_eq!(focused(&mut stage), "Value");
    assert!(!says(&mut stage, line));
    assert_eq!(rig.network.commits(), 0);
}

/// What becomes of a save that was sent while its cell was not in view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// Its answer was lost, and the document tells that it was made.
    Made,
    /// Its answer was lost, and it was not made.
    NotMade,
    /// Its answer was lost, and others changed the document since.
    Changed,
}

#[test]
fn a_cell_out_of_view_whose_save_has_no_answer_is_said_to_be_unsettled() {
    covers!(UI: "UX-105", "FS-088", "FS-095");
    for end in [End::Made, End::NotMade, End::Changed] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "orders");
        let cell = stage.tree().starting("GridCell", "0000");
        stage.click(&cell);
        rig.press(&mut stage, "right enter");
        types(&rig, &mut stage, "77");
        finds(&rig, &mut stage, "0045");
        let edited = "You are editing number of 0000";
        assert!(says(&mut stage, edited), "{end:?}");
        match end {
            End::Made => rig.network.loses_the_next_commit(true),
            End::NotMade => rig.network.loses_the_next_commit(false),
            End::Changed => rig
                .network
                .loses_the_next_commit_to("orders/0000", json!({"number": {"integerValue": "99"}})),
        }
        rig.press(&mut stage, "secondary-s");
        rig.click(&mut stage, "Button", "Save");
        wait(&rig, &mut stage);
        rig.network
            .firestore(|firestore| firestore.mood = Mood::Answers);
        if end == End::Changed {
            assert!(says(&mut stage, "it is not known whether"));
            rig.press(&mut stage, "escape");
        }
        // Nothing can be typed in it now, and nobody knows that nothing is saved.
        assert!(!says(&mut stage, edited), "{end:?}");
        assert!(!says(&mut stage, "changes that are not saved"), "{end:?}");
        assert!(says(&mut stage, "changes that are not settled yet"));
        assert!(is_unsaved(&mut stage, "orders"));
        if end == End::NotMade {
            pictures(&rig, &mut stage, "edit-cell-unsettled", true);
            rig.adapt(&mut stage, first());
        }
        let commits = rig.network.commits();
        // The cell itself leads to what there is to know, and takes nothing over it.
        rig.click(&mut stage, "Button", "Go on editing 0000");
        assert!(!has(&mut stage, "Group", "number of 0000"), "{end:?}");
        if end == End::Changed {
            assert!(says(&mut stage, "Waits for your choice"));
            assert!(has(&mut stage, "Button", "Compare and decide"));
        } else {
            assert!(says(&mut stage, "Not known whether it is saved"));
            rig.click(&mut stage, "Button", "Read it to find out");
            assert_eq!(is_unsaved(&mut stage, "orders"), end == End::NotMade);
        }
        if end == End::NotMade {
            assert_eq!(value(&mut stage, "number").value, "77");
            assert!(!stage.node("Button", "Save…").disabled);
        }
        assert_eq!(rig.network.commits(), commits, "{end:?}");
        assert!(!says(&mut stage, edited));
    }
}

/// Rows are cards in the narrowest window, which has no cells.
fn with_cells() -> Vec<Setup> {
    let mut setups = everywhere();
    setups.retain(|setup| setup.width > 360.0);
    setups
}

fn everywhere_out_of_view(rig: &Rig, stage: &mut Stage<AppView>) {
    pictures_with_room(rig, stage, "edit-cell-out-of-view", &with_cells());
    rig.adapt(stage, first());
}

#[test]
fn a_cell_that_is_edited_goes_with_its_row() {
    covers!(UI: "UX-105", "UX-103");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    menu_of(&rig, &mut stage, "ColumnHeader", "ID");
    let tree = stage.tree();
    let mut offered = tree.all("MenuItem");
    let falling = offered.find(|item| item.name.ends_with("falling"));
    stage.click(&falling.unwrap().clone());
    rig.settle(&mut stage);
    let cell = stage.tree().starting("GridCell", "0049");
    stage.click(&cell);
    rig.press(&mut stage, "right enter");
    types(&rig, &mut stage, "77");
    is_over(&mut stage, "number of 0049", "0049", "number");
    finds(&rig, &mut stage, "0048");
    // What comes now stands above it.
    rig.click(&mut stage, "Button", "Load more");
    assert!(!has(&mut stage, "GridCell", "0049"));
    assert!(!has(&mut stage, "Group", "number of 0049"));
    rig.click(&mut stage, "Button", "Go on editing 0049");
    assert_eq!(value(&mut stage, "number of 0049").value, "77");
    is_over(&mut stage, "number of 0049", "0049", "number");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_cell_that_is_typed_in_stays_in_view_when_rows_come_before_it() {
    covers!(UI: "UX-105", "FS-009");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    menu_of(&rig, &mut stage, "ColumnHeader", "number");
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, falling");
    let cell = stage.tree().starting("GridCell", "0049");
    stage.click(&cell);
    rig.press(&mut stage, "right enter");
    types(&rig, &mut stage, "7");
    // Beside Find, the rest of the window can be used while the cell is edited.
    rig.press(&mut stage, "secondary-f");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Load more");
    let field = value(&mut stage, "number of 0049");
    stage.click(&field);
    types(&rig, &mut stage, "77");
    rig.network.gate.release();
    rig.settle(&mut stage);
    is_over(&mut stage, "number of 0049", "0049", "number");
    assert_eq!(focused(&mut stage), "Value");
    assert_eq!(value(&mut stage, "number of 0049").value, "77");
}

#[test]
fn a_cell_that_is_edited_goes_with_its_column() {
    covers!(UI: "UX-105", "UX-101");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage, "36");
    types(&rig, &mut stage, "37");
    finds(&rig, &mut stage, "berto");
    // Its column goes to another place, and away.
    let choose = |stage: &mut Stage<AppView>, role: &str, choice: &str| {
        rig.click(stage, "Button", "Columns");
        rig.click(stage, role, choice);
        rig.press(stage, "escape");
    };
    choose(&mut stage, "Button", "Move age left");
    is_over(&mut stage, "age of ada", "ada", "age");
    choose(&mut stage, "CheckBox", "age");
    assert!(!has(&mut stage, "Group", "age of ada"));
    assert!(says(
        &mut stage,
        "You are editing age of ada, which has no cell in the table now."
    ));
    // Without a cell it goes on beside the table.
    rig.click(&mut stage, "Button", "Go on editing ada");
    assert_eq!(value(&mut stage, "age").value, "37");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn going_to_another_place_asks_first_and_leaves_the_cell_as_it_was() {
    covers!(UI: "UX-105", "UX-026");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage, "36");
    types(&rig, &mut stage, "37");
    rig.press(&mut stage, "secondary-p");
    fill(&rig, &mut stage, "Path", "orders");
    rig.press(&mut stage, "enter");
    assert!(has(
        &mut stage,
        "Dialog",
        "Leave changes that are not saved?"
    ));
    rig.click(&mut stage, "Button", "Stay");
    assert_eq!(value(&mut stage, "age of ada").value, "37");
    is_over(&mut stage, "age of ada", "ada", "age");
    assert!(is_unsaved(&mut stage, "users"));
    assert_eq!(rig.network.commits(), 0);
}

/// What is drawn in `cell`, without its colours: the places whose distance from the ground is at
/// least half of the largest one there.
fn shape(picture: &image::RgbaImage, cell: &Node) -> BTreeSet<(u32, u32)> {
    let [left, top, right, bottom] = cell.bounds.unwrap().map(|edge| edge.round() as u32);
    // Without the lines around the cell.
    let [left, top] = [left, top].map(|edge| edge.saturating_add(2));
    let [right, bottom] = [right, bottom].map(|edge| edge.saturating_sub(2));
    let places = (top..bottom).flat_map(|y| (left..right).map(move |x| (x, y)));
    let ground = picture.get_pixel(left, top).0;
    let far = |(x, y): (u32, u32)| {
        let seen = picture.get_pixel(x, y).0;
        let apart = seen.iter().zip(ground).map(|(a, b)| a.abs_diff(b));
        apart.max().unwrap()
    };
    let largest = places.clone().map(far).max().unwrap();
    places
        .filter(|at| largest > 16 && far(*at) >= largest / 2)
        .map(|(x, y)| (x.abs_diff(left), y.abs_diff(top)))
        .collect()
}

/// Documents whose field `v` has a type of its own in each, with what its cell says.
fn mixed(rig: &Rig) -> [(&'static str, serde_json::Value, &'static str); 7] {
    let values = [
        ("a", json!({"v": {"integerValue": "1"}}), "1, Integer"),
        ("b", json!({"v": {"stringValue": "1"}}), "1, String"),
        ("c", json!({"v": {"booleanValue": true}}), "true, Boolean"),
        ("d", json!({"v": {"nullValue": null}}), "null"),
        (
            "e",
            json!({"v": {"stringValue": ""}}),
            "empty string, String",
        ),
        ("f", json!({"v": {"stringValue": "\"\""}}), "\"\", String"),
        ("g", json!({"w": {"integerValue": "2"}}), "absent"),
    ];
    rig.network.firestore(|firestore| {
        for (id, fields, _) in &values {
            firestore.put(DEFAULT, &format!("mixed/{id}"), fields.clone());
        }
    });
    values
}

/// A column of many types: each cell says its own, and a field that is absent, null, an empty
/// string and a string that looks like the mark of one are four things, to the eye without its
/// colours too.
#[test]
fn each_cell_says_its_type_and_what_is_missing_is_told_apart() {
    covers!(UI: "FS-023", "UX-102");
    let rig = stocked();
    let values = mixed(&rig);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "mixed");
    let tree = stage.tree();
    let column = tree.starting("ColumnHeader", "v").column;
    let picture = stage.picture();
    let mut shapes = Vec::new();
    for (id, _, said) in &values {
        let row = tree.get("GridCell", id).row;
        let cell = tree
            .all("GridCell")
            .find(|cell| cell.row == row && cell.column == column)
            .unwrap();
        assert_eq!(cell.name, *said, "{id}");
        shapes.push((*said, shape(&picture, cell)));
    }
    for (at, (one, shape)) in shapes.iter().enumerate() {
        // An absent field is an empty cell.
        assert_eq!(shape.is_empty(), *one == "absent", "{one}");
        for (other, others) in &shapes[..at] {
            let apart = shape.symmetric_difference(others).count();
            assert!(apart > 10, "{one} and {other} are {apart} apart");
        }
    }
    pictures(&rig, &mut stage, "cells-of-many-types", true);
}

/// The longest line from left to right in `shape`.
fn longest(shape: &BTreeSet<(u32, u32)>) -> u32 {
    let mut runs: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for &(x, y) in shape {
        let before = x.checked_sub(1).and_then(|before| runs.get(&(before, y)));
        let run = before.map_or(1, |run| run.saturating_add(1));
        runs.insert((x, y), run);
    }
    runs.into_values().max().unwrap_or_default()
}

/// The label of the empty string has its edge in the details too, and a string with the same text
/// has none.
#[test]
fn the_details_tell_an_empty_string_from_its_label() {
    covers!(UI: "UX-102");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for (id, text) in [("a", ""), ("b", "\"\"")] {
            let fields = json!({"v": {"stringValue": text}});
            firestore.put(DEFAULT, &format!("empty/{id}"), fields);
        }
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "empty");
    rig.click(&mut stage, "Button", "Details");
    let mut lines = |id: &str| {
        rig.click(&mut stage, "GridCell", id);
        let field = stage.node("Label", "v");
        assert_eq!(field.value, "\"\"", "{id}");
        longest(&shape(&stage.picture(), &field))
    };
    let [empty, words] = ["a", "b"].map(&mut lines);
    assert!(empty > 16 && words < 12, "{empty} and {words}");
}

/// The list takes the height of the first card for all of them.
#[test]
fn cards_are_as_high_with_empty_strings_as_without() {
    covers!(UI: "UX-102", "UX-043");
    for empty in ["a", "b"] {
        let rig = stocked();
        rig.network.firestore(|firestore| {
            for id in ["a", "b", "c"] {
                let text = if id == empty { "" } else { "text" };
                let names = ["p", "q", "r", "s"];
                let fields = names.map(|name| (name.to_owned(), json!({"stringValue": text})));
                let fields = serde_json::Value::Object(fields.into_iter().collect());
                firestore.put(DEFAULT, &format!("notes/{id}"), fields);
            }
        });
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "notes");
        rig.adapt(&mut stage, window(360.0, 760.0));
        let tree = stage.tree();
        let edges = ["a", "b", "c"].map(|id| {
            let card = tree.starting("ListItem", &format!("{id}, "));
            assert_eq!(card.name.contains("empty string"), id == empty);
            let [_, top, _, bottom] = card.bounds.unwrap();
            (top, bottom)
        });
        let [first, second, third] = edges;
        let high = |(top, bottom): (f32, f32)| bottom - top;
        assert!((high(first) - high(second)).abs() < 0.5, "{edges:?}");
        assert!((high(second) - high(third)).abs() < 0.5, "{edges:?}");
        let gaps = [second.0 - first.1, third.0 - second.1];
        assert!(gaps.iter().all(|gap| *gap > 1.0), "{edges:?}");
    }
}

/// The type of a changed value is that of the cell, not one of its column.
#[test]
fn a_cell_is_edited_and_pasted_into_as_the_type_of_its_own_value() {
    covers!(UI: "FS-023");
    let rig = stocked();
    mixed(&rig);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "mixed");
    let field = |id: &str| held(&rig, &format!("mixed/{id}")).unwrap()["v"].clone();
    for (id, cell, value) in [
        ("a", "1, Integer", json!({"integerValue": "5"})),
        ("b", "1, String", json!({"stringValue": "5"})),
        ("e", "empty string", json!({"stringValue": "5"})),
    ] {
        open(&rig, &mut stage, cell);
        stage.press("ctrl-a");
        stage.enter("5");
        rig.settle(&mut stage);
        rig.press(&mut stage, "enter");
        // The pointer is where it pressed the last time.
        stage.advance(Duration::from_millis(600));
        rig.click(&mut stage, "Button", "Save");
        assert_eq!(field(id), value, "{id}");
    }
    for (id, cell, text, value) in [
        ("a", "5, Integer", "7", json!({"integerValue": "7"})),
        ("b", "5, String", "7", json!({"stringValue": "7"})),
        (
            "c",
            "true, Boolean",
            "false",
            json!({"booleanValue": false}),
        ),
        (
            "f",
            "\"\", String",
            "false",
            json!({"stringValue": "false"}),
        ),
    ] {
        crate::firestore::select(&rig, &mut stage, cell, gpui::Modifiers::none());
        stage.set_clipboard(text);
        rig.press(&mut stage, "secondary-v");
        rig.click(&mut stage, "Button", "Paste into 1 document");
        assert_eq!(field(id), value, "{id}");
    }
}

#[test]
fn pictures_of_a_cell() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage, "41");
    stage.press("ctrl-a");
    stage.enter("forty");
    rig.settle(&mut stage);
    pictures_with_room(&rig, &mut stage, "edit-cell", &with_cells());
}
