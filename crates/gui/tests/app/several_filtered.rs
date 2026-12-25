//! The local filter over the result of several targets.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::changing::act;
use crate::columns::wide;
use crate::firestore::{DEFAULT, menu_of, select};
use crate::pictures::pictures;
use crate::querying::{building, choose, condition, last, types};
use crate::say::{assert_says, has, says};
use crate::several::{LOCAL, asks_where, confirm, peopled, result};
use crate::shell::{is_sound, windows};

/// The IDs of the documents, whose column stands after that of the targets.
fn ids(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let cells = tree.all("GridCell").filter(|cell| cell.column == Some(1));
    cells.map(|cell| cell.name.clone()).collect()
}

#[test]
fn the_rows_of_all_targets_are_filtered_without_a_request() {
    covers!(UI: "FS-053", "FS-211");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Filter loaded rows");
    // The search has the focus.
    types(&rig, &mut stage, "a local");
    assert_eq!(ids(&mut stage), ["ada"]);
    assert_says(&mut stage, "1 of 5 loaded rows");
    assert!(says(&mut stage, "server's result may differ"));
    // The query ran, and takes no further condition.
    assert!(!has(&mut stage, "Button", "Run on server"));
    rig.click(&mut stage, "Button", "Clear the filter");
    assert_eq!(ids(&mut stage).len(), 5);
    condition(&rig, &mut stage, "age", ">", "");
    choose(&rig, &mut stage, "Type", "Integer");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "46");
    assert_eq!(ids(&mut stage), ["fumiko", "dana", "ada"]);
    pictures(&rig, &mut stage, "targets-filter", false);
    // What is done with a row is done with the document that it shows.
    select(&rig, &mut stage, "ada", gpui::Modifiers::none());
    act(&rig, &mut stage, "ada", "Copy the rows as Typed JSON");
    let copied = stage.clipboard().unwrap();
    assert!(copied.contains("Ada Local"), "{copied}");
    // Folded, it still says that not every row is there.
    rig.click(&mut stage, "Button", "Filter loaded rows");
    assert_says(&mut stage, "Loaded rows only: 3 of 5 loaded rows");
    rig.click(&mut stage, "Button", "Edit the filter");
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}

#[test]
fn a_filter_that_no_row_passes_says_so_and_is_cleared() {
    covers!(UI: "FS-053");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.click(&mut stage, "Button", "Filter loaded rows");
    types(&rig, &mut stage, "nobody at all");
    assert_says(&mut stage, "None of the loaded rows passes the filter.");
    assert_says(&mut stage, "5 documents loaded");
    rig.click(&mut stage, "Button", "Clear the filter");
    assert_eq!(ids(&mut stage).len(), 5);
}

#[test]
fn the_menu_of_a_header_adds_a_condition_to_it() {
    covers!(UI: "UX-205", "FS-053");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.adapt(&mut stage, wide());
    rig.network.forget_sent();
    menu_of(&rig, &mut stage, "ColumnHeader", "age");
    let offer = stage.node("MenuItem", "Filter by this column");
    assert!(offer.description.contains("filter of the loaded rows"));
    rig.click(&mut stage, "MenuItem", "Filter by this column");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "44");
    assert_eq!(ids(&mut stage), ["zoe"]);
    // That of the ID finds the same ID in every collection.
    rig.click(&mut stage, "Button", "Clear the filter");
    menu_of(&rig, &mut stage, "ColumnHeader", "ID");
    rig.click(&mut stage, "MenuItem", "Filter by this column");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "dana");
    assert_eq!(ids(&mut stage), ["dana"]);
    assert!(rig.network.sent().is_empty());
}

#[test]
fn it_says_that_what_cannot_be_read_is_not_in_it() {
    covers!(UI: "SEC-061", "FS-053", "FS-211");
    let rig = peopled();
    let odd = json!({"x": {"laterValue": 1}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/odd", odd));
    let mut stage = building(&rig);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Filter loaded rows");
    types(&rig, &mut stage, "odd");
    let said = "Not in it: 1 document that cannot be read here";
    assert_says(&mut stage, said);
    rig.click(&mut stage, "Button", "Filter loaded rows");
    assert!(says(&mut stage, said), "folded too");
}

#[test]
fn it_speaks_in_every_window() {
    covers!(UI: "UX-044");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.click(&mut stage, "Button", "Filter loaded rows");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("targets-filter", setup, &mut stage);
    }
}
