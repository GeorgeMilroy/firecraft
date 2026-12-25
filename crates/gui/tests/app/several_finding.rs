//! Find in the result of several targets.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::finding::{current, find, position};
use crate::firestore::{DEFAULT, menu_of};
use crate::meaning::offers;
use crate::pictures::pictures;
use crate::querying::building;
use crate::say::{assert_says, fill, has};
use crate::several::{LIVE, LOCAL, asks_where, confirm, peopled, result};

fn cell(stage: &mut Stage<AppView>) -> String {
    let found = current(stage, "GridCell");
    assert_eq!(found.len(), 1, "{found:?}");
    found.join(" ")
}

#[test]
fn the_documents_of_all_targets_are_searched_without_a_read() {
    covers!(UI: "UX-108", "FS-211");
    let rig = peopled();
    let mut stage = result(&rig);
    let before = rig.network.sent().len();
    find(&rig, &mut stage, "example");
    assert_eq!(position(&mut stage), "1 of 3");
    assert_says(&mut stage, "Searches loaded content only");
    assert!(cell(&mut stage).starts_with("Berto"));
    pictures(&rig, &mut stage, "targets-find", false);
    // One of the other target, and the target that each row names.
    fill(&rig, &mut stage, "Find", "zoe local");
    assert_eq!(position(&mut stage), "1 of 1");
    assert!(cell(&mut stage).starts_with("Zoe Local"));
    fill(&rig, &mut stage, "Find", "shop, live");
    assert_eq!(position(&mut stage), "1 of 3");
    assert!(cell(&mut stage).starts_with(LIVE));
    rig.press(&mut stage, "f3 f3 f3");
    assert_eq!(position(&mut stage), "1 of 3", "round and round");
    // Escape in the table closes it, and marks nothing any more.
    let of_it = stage.tree().starting("GridCell", "Zoe Local");
    stage.click(&of_it);
    rig.settle(&mut stage);
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Search", "Find"));
    assert!(current(&mut stage, "GridCell").is_empty());
    assert_eq!(rig.network.sent().len(), before);
}

#[test]
fn a_column_that_is_hidden_is_not_searched_and_counted() {
    covers!(UI: "UX-108", "FS-211");
    let rig = peopled();
    let mut stage = result(&rig);
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 3");
    menu_of(&rig, &mut stage, "ColumnHeader", "address");
    rig.click(&mut stage, "MenuItem", "Hide the column");
    assert_eq!(position(&mut stage), "No matches");
    assert!(crate::say::says(&mut stage, "hidden column"));
}

#[test]
fn the_current_match_stays_on_its_document_when_one_before_it_comes() {
    covers!(UI: "UX-108", "FS-211");
    let rig = peopled();
    let mut stage = result(&rig);
    find(&rig, &mut stage, "example");
    rig.press(&mut stage, "f3 f3");
    assert_eq!(position(&mut stage), "3 of 3");
    let at = cell(&mut stage);
    assert!(at.starts_with("Dana"), "{at}");
    let gil = json!({"name": {"stringValue": "Gil Example"}, "age": {"integerValue": "45"}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/gil", gil));
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(position(&mut stage), "4 of 4");
    assert_eq!(cell(&mut stage), at);
}

#[test]
fn what_cannot_be_read_is_not_searched_and_said() {
    covers!(UI: "SEC-061", "UX-108", "FS-211");
    let rig = peopled();
    let odd = json!({"x": {"laterValue": 1}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/odd", odd));
    let mut stage = building(&rig);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    find(&rig, &mut stage, "odd");
    assert_eq!(position(&mut stage), "No matches");
    assert_says(&mut stage, "Not in it: 1 document that cannot be read here");
}

#[test]
fn the_menu_and_the_palette_offer_it() {
    covers!(UI: "UX-108", "UX-028");
    let rig = peopled();
    let mut stage = result(&rig);
    let found = offers(&rig, &mut stage, "find in what");
    assert_eq!(found, ["Find in what is loaded"]);
    rig.press(&mut stage, "escape escape");
    rig.click(&mut stage, "Button", "Actions for the result");
    rig.click(&mut stage, "MenuItem", "Find in what is loaded");
    assert!(has(&mut stage, "Search", "Find"));
    // Its own tab has the bar, and another tab searches its own.
    rig.click(&mut stage, "Tab", "users");
    assert!(has(&mut stage, "Search", "Find"));
}
