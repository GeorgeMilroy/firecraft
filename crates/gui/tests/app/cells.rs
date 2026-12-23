//! Values edited in their cells of the table.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use serde_json::json;

use crate::editing::{beside, has, held, is_unsaved, others_set, part, select};
use crate::firestore::{collection, menu_of, says, stocked};
use crate::pictures::{ending, everywhere, first};
use crate::querying::last;
use crate::rig::Rig;

/// Double clicks the cell that shows `text`.
fn open(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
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
    for setup in everywhere() {
        // Rows are cards in the narrowest window, which has no cells.
        if setup.width > 360.0 {
            rig.adapt(&mut stage, setup);
            stage.matches(&format!("edit-cell-{}", ending(setup)));
        }
    }
}
