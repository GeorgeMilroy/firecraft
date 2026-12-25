//! Pasting into the cells of a table: what is on the clipboard is shown before it is sent, and
//! nothing is sent that does not fit. The clipboard is the one of the test.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;
use serde_json::{Value, json};

use crate::changing::undo;
use crate::editing::{has, held};
use crate::firestore::{collection, menu_of, says, select, stocked};
use crate::pictures::{first, pictures};
use crate::pressing::in_a_browser;
use crate::querying::choose;
use crate::rig::{PROJECT, Rig};
use crate::say::assert_says;
use crate::several::{peopled, result};

const DIALOG: &str = "Paste into the table";
const TYPE: &str = "Type of the values for fields that are not there yet";

fn people(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    rig.network.forget_sent();
    stage
}

/// Clicks the cell that begins with `cell` and pastes `text` there with the keys.
fn paste(rig: &Rig, stage: &mut Stage<AppView>, cell: &str, text: &str) {
    select(rig, stage, cell, Modifiers::none());
    stage.set_clipboard(text);
    rig.press(stage, "secondary-v");
}

fn age(rig: &Rig, id: &str) -> Value {
    held(rig, &format!("users/{id}"))
        .unwrap()
        .get("age")
        .cloned()
        .unwrap()
}

fn types_the_project(rig: &Rig, stage: &mut Stage<AppView>) {
    let field = stage.tree().starting("TextInput", "Type the project ID");
    stage.click(&field);
    stage.enter(PROJECT);
    rig.settle(stage);
}

#[test]
fn what_is_pasted_is_shown_and_agreed_to_before_it_is_sent() {
    covers!(UI: "UX-206", "FS-218", "SEC-052", "UX-114");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37\n41\n29\n");
    assert!(has(&mut stage, "Dialog", DIALOG));
    for part in ["Shop, live", "Production", "It falls on 3 documents."] {
        assert_says(&mut stage, part);
    }
    for part in ["users/ada", "36, Integer", "37, Integer", "29, Integer"] {
        assert_says(&mut stage, part);
    }
    assert_says(&mut stage, "1 holds what was pasted already");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.click(&mut stage, "Button", "Paste into 2 documents");
    // Values that are there are replaced: on Production the project is typed for that.
    assert!(has(&mut stage, "AlertDialog", "Paste into 2 documents?"));
    assert_eq!(rig.network.commits(), 0);
    types_the_project(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Paste into 2 documents");
    assert_eq!(rig.network.commits(), 1);
    let ages = ["ada", "berto", "chidi", "dana"].map(|id| age(&rig, id));
    let number = |text: &str| json!({"integerValue": text});
    assert_eq!(ages, ["37", "41", "29", "52"].map(number));
    assert!(has(&mut stage, "GridCell", "37"));
    undo(&rig, &mut stage);
    rig.confirm(&mut stage);
}

#[test]
fn a_paste_into_one_document_is_saved_as_an_edit_of_it() {
    covers!(UI: "UX-206", "SEC-052", "FS-302");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37");
    assert_says(&mut stage, "37, Integer");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_eq!(rig.network.commits(), 0);
    let tree = stage.tree();
    assert_eq!(tree.focused().unwrap().role, "GridCell", "where it began");
    rig.press(&mut stage, "secondary-v");
    // What was shown is the confirmation of one document.
    rig.click(&mut stage, "Button", "Paste into 1 document");
    assert_eq!(rig.network.commits(), 1);
    assert_eq!(age(&rig, "ada"), json!({"integerValue": "37"}));
    assert_says(&mut stage, "The document was saved.");
    undo(&rig, &mut stage);
}

#[test]
fn a_paste_begins_at_the_first_cell_of_the_block_that_is_taken() {
    covers!(UI: "UX-206", "UX-105");
    let rig = stocked();
    let mut stage = people(&rig);
    select(&rig, &mut stage, "41", Modifiers::none());
    rig.press(&mut stage, "shift-right");
    rig.press(&mut stage, "shift-up");
    stage.set_clipboard("37");
    rig.press(&mut stage, "secondary-v");
    assert_says(&mut stage, "users/ada");
    assert_says(&mut stage, "37, Integer");
}

#[test]
fn what_does_not_fit_is_named_and_nothing_is_sent() {
    covers!(UI: "UX-206", "FS-094");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37\nold\n");
    assert_says(&mut stage, "1 value cannot be written where it falls.");
    assert_says(
        &mut stage,
        "Row users/berto, field age: old is not of type Integer",
    );
    assert!(stage.node("Button", "Paste into 1 document").disabled);
    rig.press(&mut stage, "escape");
    // Larger than the rows there are.
    paste(&rig, &mut stage, "36", &"1\n".repeat(9));
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_says(&mut stage, "The pasted block is 9 rows by 1 columns");
    paste(&rig, &mut stage, "36", &"1\n".repeat(1_001));
    assert_says(&mut stage, "more than the 1000 cells");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn the_type_of_a_field_that_is_not_there_is_chosen_by_the_user() {
    covers!(UI: "UX-206", "FS-218");
    let rig = stocked();
    let mut stage = people(&rig);
    // The last row has no "active", in which the others hold a Boolean.
    select(&rig, &mut stage, "ghost", Modifiers::none());
    rig.press(&mut stage, "right");
    stage.set_clipboard("true");
    rig.press(&mut stage, "secondary-v");
    assert_says(&mut stage, "Choose the type of the values");
    assert!(stage.node("Button", "Paste").disabled);
    choose(&rig, &mut stage, TYPE, "Boolean");
    assert_says(&mut stage, "true, Boolean");
    rig.click(&mut stage, "Button", "Paste into 1 document");
    let ghost = held(&rig, "users/ghost").unwrap();
    assert_eq!(ghost["active"], json!({"booleanValue": true}));
}

#[test]
fn pasting_is_in_the_menu_and_the_palette_and_not_offered_where_nothing_is_edited() {
    covers!(UI: "UX-206", "UX-028", "FS-211");
    let rig = peopled();
    let mut stage = people(&rig);
    stage.set_clipboard("37");
    menu_of(&rig, &mut stage, "GridCell", "36");
    assert_eq!(stage.node("MenuItem", "Paste here…").shortcut, "Ctrl+V");
    rig.click(&mut stage, "MenuItem", "Paste here…");
    assert!(has(&mut stage, "Dialog", DIALOG));
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "secondary-k");
    stage.enter(">paste here");
    rig.settle(&mut stage);
    let tree = stage.tree();
    let mut offered = tree.all("ListBoxOption");
    assert!(offered.any(|it| it.name.contains("Paste here")));
    rig.press(&mut stage, "escape");
    // The rows of several targets are read-only.
    let mut stage = result(&rig);
    rig.network.forget_sent();
    stage.set_clipboard("37");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "secondary-v");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_says(&mut stage, "This result is read-only.");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_text_that_is_typed_takes_a_paste_itself() {
    covers!(UI: "UX-206", "UX-105");
    let rig = stocked();
    let mut stage = people(&rig);
    select(&rig, &mut stage, "36", Modifiers::none());
    rig.press(&mut stage, "enter");
    stage.set_clipboard("37");
    rig.press(&mut stage, "secondary-v");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_browser_is_asked_for_the_clipboard_only_with_the_keys() {
    covers!(UI: "UX-206", "SEC-033");
    let rig = in_a_browser();
    let mut stage = people(&rig);
    stage.set_clipboard("37");
    menu_of(&rig, &mut stage, "GridCell", "36");
    rig.click(&mut stage, "MenuItem", "Paste here…");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    assert_says(&mut stage, "to paste here.");
    // The key alone brings nothing either: the page hands the text over.
    rig.press(&mut stage, "secondary-v");
    assert!(!says(&mut stage, DIALOG));
}

#[test]
fn pictures_of_a_paste() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = people(&rig);
    paste(&rig, &mut stage, "36", "37\n41\n29\n");
    pictures(&rig, &mut stage, "paste-shown", false);
    rig.press(&mut stage, "escape");
    select(&rig, &mut stage, "fumiko", Modifiers::none());
    stage.set_clipboard("x\tno\nx\ttrue\n");
    rig.press(&mut stage, "secondary-v");
    pictures(&rig, &mut stage, "paste-refused", false);
}
