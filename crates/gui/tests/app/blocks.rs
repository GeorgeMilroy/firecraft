//! Blocks of cells in the table of a collection and in that of several targets: what is copied of
//! them, what the menus and the palette offer for them, and what they leave alone.

use firecraft_gui::app::{AppView, blocks_collected};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::firestore::{collection, menu_of, says, select, stocked};
use crate::menus::{palette_offers, usable};
use crate::pictures::{first, pictures};
use crate::rig::Rig;
use crate::say::{assert_says, has};
use crate::several::{peopled, result};

/// Drags from the first cell that begins with `from` to the first one that begins with `to`.
pub fn drag(rig: &Rig, stage: &mut Stage<AppView>, from: &str, to: &str) {
    let tree = stage.tree();
    let from = tree.starting("GridCell", from).middle();
    let to = tree.starting("GridCell", to).middle();
    stage.drag(from, to);
    rig.settle(stage);
}

fn people(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    stage
}

fn copied(stage: &mut Stage<AppView>) -> String {
    stage.clipboard().unwrap_or_default()
}

#[test]
fn a_block_is_copied_as_text_and_as_typed_json() {
    covers!(UI: "UX-105", "UX-207", "SEC-033");
    let rig = stocked();
    let mut stage = people(&rig);
    rig.network.forget_sent();
    drag(&rig, &mut stage, "berto", "chidi");
    rig.press(&mut stage, "shift-right");
    assert_says(&mut stage, "2 × 2 cells");
    assert_eq!(stage.clipboard(), None, "taking it copies nothing");
    rig.press(&mut stage, "secondary-c");
    assert_eq!(copied(&mut stage), "berto\tfalse\nchidi\ttrue");
    rig.press(&mut stage, "secondary-shift-c");
    let typed: Value = serde_json::from_str(&copied(&mut stage)).unwrap();
    assert_eq!(
        typed,
        json!([{"__id__": "berto", "active": false}, {"__id__": "chidi", "active": true}])
    );
    assert_eq!(rig.network.sent(), Vec::<String>::new());

    // Its menu copies the same cells, and leaves the block there.
    menu_of(&rig, &mut stage, "GridCell", "chidi");
    rig.click(&mut stage, "MenuItem", "Copy 2 × 2 cells");
    assert_eq!(copied(&mut stage), "berto\tfalse\nchidi\ttrue");
    assert_says(&mut stage, "2 × 2 cells");
    // Over another row the menu is for that row.
    menu_of(&rig, &mut stage, "GridCell", "emil");
    assert!(!has(&mut stage, "MenuItem", "Copy 2 × 2 cells"));
    rig.press(&mut stage, "escape");
    assert!(!says(&mut stage, "2 × 2 cells"));
}

#[test]
fn drawing_the_size_of_a_block_looks_at_none_of_its_cells() {
    covers!(UI: "UX-105", "UX-207", "FS-211");
    for several in [false, true] {
        let rig = peopled();
        let mut stage = if several { result(&rig) } else { people(&rig) };
        drag(&rig, &mut stage, "berto", "dana");
        assert_says(&mut stage, "3 × 1 cells");
        let before = blocks_collected();
        // Each of these draws the foot anew.
        rig.press(&mut stage, "shift-right");
        assert_says(&mut stage, "3 × 2 cells");
        rig.press(&mut stage, "shift-right");
        assert_says(&mut stage, "3 × 3 cells");
        assert_eq!(blocks_collected(), before, "{several}");
        // A copy does.
        rig.press(&mut stage, "secondary-c");
        assert_eq!(copied(&mut stage).lines().count(), 3);
        assert!(blocks_collected() > before);
    }
}

#[test]
fn what_the_menu_of_a_block_offers_is_in_the_palette() {
    covers!(UI: "UX-028", "UX-105");
    for several in [false, true] {
        let rig = peopled();
        let mut stage = if several { result(&rig) } else { people(&rig) };
        drag(&rig, &mut stage, "berto", "dana");
        rig.press(&mut stage, "shift-right");
        menu_of(&rig, &mut stage, "GridCell", "dana");
        let mut entries = usable(&rig, &mut stage);
        entries.retain(|entry| entry.contains("cells"));
        assert!(entries.len() > 1, "{several}: {entries:?}");
        entries.insert(String::from("Copy the value"));
        rig.press(&mut stage, "escape");
        palette_offers(&rig, &mut stage, &entries);
    }
}

#[test]
fn a_block_is_no_choice_of_documents() {
    covers!(UI: "UX-104", "FS-216");
    let rig = stocked();
    let mut stage = people(&rig);
    select(&rig, &mut stage, "ada", Modifiers::none());
    select(&rig, &mut stage, "chidi", Modifiers::shift());
    assert_says(&mut stage, "3 selected");
    drag(&rig, &mut stage, "berto", "emil");
    rig.press(&mut stage, "shift-right");
    assert!(!says(&mut stage, "3 selected"));
    // What is done with a document is for the one the block was taken to, and names it.
    menu_of(&rig, &mut stage, "GridCell", "emil");
    assert!(has(&mut stage, "MenuItem", "Delete the document…"));
    assert!(!has(&mut stage, "MenuItem", "Delete 4 documents…"));
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "delete");
    assert_says(&mut stage, "Cells are taken, and not the documents");
    assert_eq!(stage.tree().all("AlertDialog").count(), 0);
    // The first closes the message, and the second gives the block up.
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    assert!(!says(&mut stage, "4 × 2 cells"));
    rig.press(&mut stage, "delete");
    assert_eq!(stage.tree().all("AlertDialog").count(), 1);
}

#[test]
fn the_details_stay_while_a_block_is_taken() {
    covers!(UI: "UX-105", "FS-027");
    let rig = stocked();
    let mut stage = people(&rig);
    rig.click(&mut stage, "Button", "Details");
    let from = stage.tree().starting("GridCell", "berto").middle();
    let to = stage.tree().starting("GridCell", "dana").middle();
    stage.push(from, MouseButton::Left, Modifiers::none(), 1);
    rig.settle(&mut stage);
    let before = stage.tree().starting("GridCell", "dana").middle();
    stage.pull(to);
    rig.settle(&mut stage);
    // The table does not get wider or narrower under the pointer.
    assert_eq!(stage.tree().starting("GridCell", "dana").middle(), before);
    assert_says(&mut stage, "Berto Example");
    stage.release(to, MouseButton::Left, Modifiers::none());
}

#[test]
fn a_block_ends_with_the_load_and_stays_while_more_rows_come() {
    covers!(UI: "UX-207");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    drag(&rig, &mut stage, "0001", "0003");
    assert_says(&mut stage, "3 × 1 cells");
    rig.click(&mut stage, "Button", "Load more");
    assert_says(&mut stage, "100 documents loaded");
    assert_says(&mut stage, "3 × 1 cells");
    rig.click(&mut stage, "Button", "Refresh");
    assert!(!says(&mut stage, "3 × 1 cells"));
    // In another order the block would be of other cells.
    drag(&rig, &mut stage, "0001", "0003");
    menu_of(&rig, &mut stage, "ColumnHeader", "ID");
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, falling");
    assert!(!says(&mut stage, "3 × 1 cells"));
}

#[test]
fn a_block_of_a_result_has_typed_json_only_from_one_database() {
    covers!(UI: "UX-105", "FS-211");
    let rig = peopled();
    let mut stage = result(&rig);
    // The last document of the project and the first of the emulator.
    drag(&rig, &mut stage, "berto", "zoe");
    rig.press(&mut stage, "secondary-c");
    let text = copied(&mut stage);
    assert!(
        text.starts_with("berto\n") && text.ends_with("\nzoe"),
        "{text}"
    );
    rig.press(&mut stage, "secondary-shift-c");
    assert_says(&mut stage, "Nothing was copied");
    assert_eq!(copied(&mut stage), text);
    drag(&rig, &mut stage, "berto", "dana");
    rig.press(&mut stage, "secondary-shift-c");
    let typed: Value = serde_json::from_str(&copied(&mut stage)).unwrap();
    assert_eq!(
        typed,
        json!([{"__id__": "berto"}, {"__id__": "fumiko"}, {"__id__": "dana"}])
    );
}

#[test]
fn pictures_of_a_block() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = people(&rig);
    drag(&rig, &mut stage, "berto", "dana");
    rig.press(&mut stage, "shift-right shift-right");
    pictures(&rig, &mut stage, "firestore-block", false);
}
