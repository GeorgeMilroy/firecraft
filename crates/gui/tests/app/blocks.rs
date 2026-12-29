//! Blocks of cells in the table of a collection and in that of several targets: what is copied of
//! them, what the menus and the palette offer for them, and what they leave alone.

use firecraft_gui::app::{AppView, blocks_collected};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::across::selected;
use crate::changing::{act, select_to, undo};
use crate::columns::{headers, of_header};
use crate::editing::select as pick;
use crate::firestore::{collection, menu_of, says, select, stocked};
use crate::menus::{palette_offers, usable};
use crate::panels::{panels, view_as};
use crate::pictures::{first, pictures};
use crate::querying::{building, run, types};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has};
use crate::several::{LOCAL, asks_where, confirm, peopled, result};
use crate::tree_copied::{TYPED, adds};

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

/// Rows are dragged over from ada to berto with the keys `held` while the answer to a change is on
/// its way. Escape gives back the documents that were selected, not what stands in their places by
/// then.
fn a_change_is_answered_during_a_drag(undone: bool, in_a_panel: bool, held: Modifiers) {
    let rig = stocked();
    let mut stage = if in_a_panel {
        let mut stage = panels(&rig, first());
        view_as(&rig, &mut stage, 0, "Table");
        stage
    } else {
        people(&rig)
    };
    act(&rig, &mut stage, "chidi", "Delete the document…");
    if undone {
        rig.click(&mut stage, "Button", "Delete the document");
        rig.click(&mut stage, "Button", "Refresh");
        assert!(!has(&mut stage, "GridCell", "chidi"));
        rig.network.gate.hold();
        undo(&rig, &mut stage);
        select_to(&rig, &mut stage, "dana", "emil");
    } else {
        rig.network.gate.hold();
        rig.click(&mut stage, "Button", "Delete the document");
        select_to(&rig, &mut stage, "chidi", "dana");
    }
    assert_eq!(selected(&mut stage).len(), 2);
    let at = |stage: &mut Stage<AppView>, id: &str| stage.tree().starting("GridCell", id).middle();
    let (from, to) = (at(&mut stage, "ada"), at(&mut stage, "berto"));
    let was = at(&mut stage, "dana");
    stage.push(from, MouseButton::Left, held, 1);
    stage.pull(to);
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(at(&mut stage, "dana").1 > was.1, undone, "chidi is back");
    rig.press(&mut stage, "escape");
    let active = |stage: &mut Stage<AppView>| stage.tree().focused().unwrap().name.clone();
    if undone {
        assert_eq!(selected(&mut stage), ["dana", "emil"]);
        assert_eq!(active(&mut stage), "emil");
        // A range goes on from where the last one began.
        stage.release(to, MouseButton::Left, Modifiers::none());
        rig.press(&mut stage, "shift-up");
        assert_eq!(selected(&mut stage), ["dana"]);
    } else {
        // The row of what is deleted stays until the next load, and is not selected any more.
        assert_eq!(selected(&mut stage), ["dana"]);
        assert_eq!(active(&mut stage), "dana");
        stage.release(to, MouseButton::Left, Modifiers::none());
    }
}

#[test]
fn escape_after_a_drag_during_which_an_undo_was_answered() {
    covers!(UI: "UX-207", "UX-121");
    a_change_is_answered_during_a_drag(true, false, Modifiers::none());
}

#[test]
fn escape_after_a_drag_during_which_an_undo_was_answered_with_the_key_that_adds() {
    covers!(UI: "UX-207", "UX-121");
    a_change_is_answered_during_a_drag(true, false, adds());
}

#[test]
fn escape_after_a_drag_during_which_a_deletion_was_answered() {
    covers!(UI: "UX-207", "UX-121");
    a_change_is_answered_during_a_drag(false, false, Modifiers::none());
}

#[test]
fn escape_after_a_drag_during_which_a_deletion_was_answered_with_the_key_that_adds() {
    covers!(UI: "UX-207", "UX-121");
    a_change_is_answered_during_a_drag(false, false, adds());
}

#[test]
fn escape_after_a_drag_during_which_a_change_was_answered_in_the_table_of_a_panel() {
    covers!(UI: "UX-207", "UX-121");
    a_change_is_answered_during_a_drag(true, true, adds());
    a_change_is_answered_during_a_drag(false, true, Modifiers::none());
}

const CUT: &str = "Only a part of the field address was read";

/// The query for the cities and the names of the people, which was run.
fn in_part(rig: &Rig) -> Stage<AppView> {
    let mut stage = asked_in_part(rig);
    run(rig, &mut stage);
    rig.adapt(&mut stage, window(1_280.0, 1_200.0));
    stage
}

fn asked_in_part(rig: &Rig) -> Stage<AppView> {
    let mut stage = building(rig);
    for field in ["address.city", "name"] {
        rig.click(&mut stage, "Button", "Add field");
        types(rig, &mut stage, field);
    }
    stage
}

/// Has `copy` copy, which is refused with the reason: of the address only the city was read.
fn is_refused(rig: &Rig, stage: &mut Stage<AppView>, copy: impl Fn(&mut Stage<AppView>)) {
    stage.set_clipboard("before");
    copy(stage);
    assert_says(stage, CUT);
    assert_eq!(copied(stage), "before");
    rig.click(stage, "Button", "Dismiss");
    assert!(!says(stage, CUT));
}

/// The entry `name` of the menu that is open says the reason and copies nothing.
fn is_not_offered(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let entry = stage.node("MenuItem", name);
    assert!(
        entry.disabled && entry.description.starts_with(CUT),
        "{entry}"
    );
    stage.click(&entry);
    rig.settle(stage);
    assert_eq!(copied(stage), "before");
}

#[test]
fn cells_of_a_field_known_in_part_are_not_copied_with_their_types() {
    covers!(UI: "UX-105", "FS-045", "UX-217");
    let rig = stocked();
    let mut stage = in_part(&rig);
    let press = |stage: &mut Stage<AppView>| rig.press(stage, TYPED);
    // A cell, a block of cells and whole rows.
    pick(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right");
    is_refused(&rig, &mut stage, press);
    rig.press(&mut stage, "secondary-c");
    assert!(copied(&mut stage).contains("Lisbon"));
    rig.press(&mut stage, "shift-right shift-down");
    assert_says(&mut stage, "2 × 2 cells");
    is_refused(&rig, &mut stage, press);
    menu_of(&rig, &mut stage, "GridCell", "Ada Example");
    is_not_offered(&rig, &mut stage, "Copy 2 × 2 cells as Typed JSON");
    rig.press(&mut stage, "escape escape");
    select_to(&rig, &mut stage, "ada", "berto");
    is_refused(&rig, &mut stage, press);
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Copy 2 rows as");
    is_not_offered(&rig, &mut stage, "Typed JSON");
    rig.press(&mut stage, "escape escape");
    let lisbon = stage.tree().starting("GridCell", "{").name.clone();
    menu_of(&rig, &mut stage, "GridCell", &lisbon);
    is_not_offered(&rig, &mut stage, "Copy the value as Typed JSON");
    // The sheet that copies columns.
    rig.click(&mut stage, "MenuItem", "Copy columns of 2 rows…");
    rig.click(&mut stage, "RadioButton", "JSON Lines");
    let copy = |stage: &mut Stage<AppView>| rig.click(stage, "Button", "Copy");
    is_refused(&rig, &mut stage, copy);
    // What is beside it was read whole, and so was a row that has no address.
    pick(&rig, &mut stage, "Ada Example");
    let typed = |stage: &mut Stage<AppView>| -> Value {
        rig.press(stage, TYPED);
        serde_json::from_str(&copied(stage)).unwrap()
    };
    assert_eq!(typed(&mut stage), json!([{"name": "Ada Example"}]));
    pick(&rig, &mut stage, "ghost");
    rig.press(&mut stage, "right");
    assert_eq!(typed(&mut stage), json!([{}]));
}

/// The city was asked for itself, so that a column of it is all there is of it.
#[test]
fn a_column_of_what_was_asked_for_inside_a_map_is_copied_with_its_types() {
    covers!(UI: "UX-105", "UX-106", "FS-045");
    let rig = stocked();
    let mut stage = in_part(&rig);
    of_header(
        &rig,
        &mut stage,
        "address",
        "Split into a column for each field",
    );
    assert_eq!(headers(&mut stage)[1..3], ["address.city", "name"]);
    pick(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right shift-right");
    assert_says(&mut stage, "1 × 2 cells");
    rig.press(&mut stage, TYPED);
    let typed: Value = serde_json::from_str(&copied(&mut stage)).unwrap();
    let ada = json!({"address": {"city": "Lisbon"}, "name": "Ada Example"});
    assert_eq!(typed, json!([ada]));
}

#[test]
fn a_result_of_several_targets_does_not_copy_a_part_as_if_it_were_whole() {
    covers!(UI: "UX-105", "FS-045", "FS-211", "UX-217");
    let rig = peopled();
    let mut stage = asked_in_part(&rig);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    rig.adapt(&mut stage, window(1_280.0, 1_200.0));
    let press = |stage: &mut Stage<AppView>| rig.press(stage, TYPED);
    pick(&rig, &mut stage, "berto");
    rig.press(&mut stage, "right");
    is_refused(&rig, &mut stage, press);
    rig.press(&mut stage, "shift-right");
    is_refused(&rig, &mut stage, press);
    menu_of(&rig, &mut stage, "GridCell", "Berto Example");
    is_not_offered(&rig, &mut stage, "Copy 1 × 2 cells as Typed JSON");
    is_not_offered(&rig, &mut stage, "Copy the rows as Typed JSON");
    // Not even the document itself is one.
    let refused = "Only some fields of the document were read, so it was not copied.";
    for copy in [
        "Copy the document as Typed JSON",
        "Copy as plain JSON, which loses types",
    ] {
        let entry = stage.node("MenuItem", copy);
        assert!(entry.disabled, "{entry}");
        assert!(entry.description.starts_with(refused), "{entry}");
    }
    rig.click(&mut stage, "MenuItem", "Copy columns of 1 row…");
    rig.click(&mut stage, "RadioButton", "JSON Lines");
    let copy = |stage: &mut Stage<AppView>| rig.click(stage, "Button", "Copy");
    is_refused(&rig, &mut stage, copy);
    let lisbon = stage.tree().starting("GridCell", "{").name.clone();
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "GridCell", &lisbon);
    is_not_offered(&rig, &mut stage, "Copy the value as Typed JSON");
    rig.press(&mut stage, "escape");
    // The names were asked for themselves.
    pick(&rig, &mut stage, "Berto Example");
    rig.press(&mut stage, TYPED);
    let typed: Value = serde_json::from_str(&copied(&mut stage)).unwrap();
    assert_eq!(typed, json!([{"name": "Berto Example"}]));
}
