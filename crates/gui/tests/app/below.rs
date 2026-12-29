//! What the tree of a collection loads below its documents: a page at a time and when it is asked
//! for, or all of it at once (UX-110, UX-208), and the width of the names.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::Stage;
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::across::selected;
use crate::changing::act;
use crate::editing::{held, select};
use crate::firestore::{DEFAULT, cells, collection, ids, menu_of, stocked};
use crate::pictures::{first, pictures};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::{is_sound, is_walked, windows};

/// The shop, with more below `users/ada`: 12 orders, of which the first has a line, and a note.
pub fn deep() -> Rig {
    let rig = stocked();
    rig.set("behavior.firestore_page_size", 10);
    rig.network.firestore(|firestore| {
        for number in 1..=12 {
            let fields = json!({"total": {"doubleValue": f64::from(number)}});
            firestore.put(DEFAULT, &format!("users/ada/orders/o-{number:02}"), fields);
        }
        firestore.remove(DEFAULT, "users/ada/orders/o-1");
        let line = json!({"box": {"mapValue": {"fields": {"size": {"integerValue": "3"}}}}});
        firestore.put(DEFAULT, "users/ada/orders/o-01/lines/l-1", line);
        firestore.put(DEFAULT, "users/ada/notes/n-1", json!({}));
    });
    rig
}

/// The tree of the users, in a window that shows many rows.
pub fn tree(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.network.forget_sent();
    stage
}

/// Makes the row of `name` the active one and presses `keys`.
pub fn on(rig: &Rig, stage: &mut Stage<AppView>, name: &str, keys: &str) {
    let cell = stage.tree().starting("GridCell", name);
    stage.click(&cell);
    rig.press(stage, keys);
}

/// Expands everything below the row of `name`, which takes as many answers as there are requests.
pub fn expand(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    act(rig, stage, name, "Expand all");
    wait(rig, stage);
}

fn wait(rig: &Rig, stage: &mut Stage<AppView>) {
    for _ in 0..6 {
        rig.settle(stage);
    }
}

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

#[test]
fn collections_and_their_documents_are_loaded_when_they_are_opened() {
    covers!(UI: "UX-110", "FS-005", "FS-140");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    // Opening a document shows its fields, and reads nothing.
    assert_eq!(sent(&rig), 0);
    let at = |stage: &mut Stage<AppView>, name: &str| {
        let names = ids(stage);
        names.iter().position(|it| it == name).unwrap()
    };
    assert!(at(&mut stage, "Collections") > at(&mut stage, "address"));
    assert_says(&mut stage, "Not loaded. Press Enter to load them.");
    on(&rig, &mut stage, "Collections", "enter");
    assert_eq!(sent(&rig), 1);
    assert!(has(&mut stage, "GridCell", "notes") && has(&mut stage, "GridCell", "orders"));
    // A collection is read once it is opened, a page at a time.
    on(&rig, &mut stage, "orders", "right");
    assert_eq!(sent(&rig), 2);
    assert!(has(&mut stage, "GridCell", "o-10") && !has(&mut stage, "GridCell", "o-11"));
    assert_says(&mut stage, "10 documents loaded, more may exist");
    let more = stage.tree().starting("GridCell", "More may exist");
    stage.click(&more);
    stage.push(more.middle(), MouseButton::Left, Modifiers::none(), 2);
    rig.settle(&mut stage);
    assert_eq!(sent(&rig), 3);
    assert!(has(&mut stage, "GridCell", "o-12"));
    assert_says(&mut stage, "12 documents");
    assert!(!says(&mut stage, "More may exist"));
    // Closed and opened again, it is there.
    on(&rig, &mut stage, "orders", "left");
    assert!(!has(&mut stage, "GridCell", "o-02"));
    on(&rig, &mut stage, "orders", "right");
    assert!(has(&mut stage, "GridCell", "o-02"));
    assert_eq!(sent(&rig), 3);
    // A document below another is one like the others.
    on(&rig, &mut stage, "o-02", "enter");
    assert_eq!(crate::firestore::tabs(&mut stage).last().unwrap(), "o-02");
}

#[test]
fn in_a_narrow_window_a_long_name_leaves_room_for_the_values() {
    covers!(UI: "UX-208");
    let rig = stocked();
    let long = "a_field_name_that_is_long_enough_to_fill_a_narrow_pane_by_itself";
    rig.network.firestore(|firestore| {
        firestore.put(
            DEFAULT,
            "narrow/o1",
            json!({long: {"stringValue": "shown"}}),
        );
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "narrow");
    rig.click(&mut stage, "RadioButton", "Tree");
    on(&rig, &mut stage, "o1", "right");
    assert!(has(&mut stage, "GridCell", long));
    rig.adapt(&mut stage, window(360.0, 760.0));
    let value = stage.node("ColumnHeader", "Value");
    let right = value.bounds.unwrap()[2];
    assert!(right <= 360.0 && value.width() >= 60.0, "{value}");
}

/// Shift and an arrow go no further than the last of the parent.
#[test]
fn a_range_of_the_tree_ends_with_its_parent() {
    covers!(UI: "UX-104", "UX-208");
    let rig = stocked();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right down");
    let fields = held(&rig, "users/ada").unwrap().as_object().unwrap().len();
    for _ in 0..fields.saturating_add(4) {
        rig.press(&mut stage, "shift-down");
    }
    let tree = stage.tree();
    let chosen = tree.all("Row").filter(|row| row.selected == Some(true));
    let chosen: Vec<&str> = chosen.map(|row| row.name.as_str()).collect();
    assert_eq!(chosen.len(), fields, "{chosen:?}");
    assert!(!chosen.contains(&"Collections") && !chosen.contains(&"berto"));
}

#[test]
fn what_could_not_be_loaded_says_why_and_is_asked_for_again() {
    covers!(UI: "UX-110");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    on(&rig, &mut stage, "Collections", "enter");
    assert_says(&mut stage, "Press Enter to try again.");
    assert_says(&mut stage, "needs the permission datastore.entities.list");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    act(&rig, &mut stage, "Not loaded", "Load");
    assert!(has(&mut stage, "GridCell", "orders"));
}

#[test]
fn everything_below_a_node_is_expanded_and_collapsed() {
    covers!(UI: "UX-208", "FS-140");
    let rig = deep();
    let mut stage = tree(&rig);
    menu_of(&rig, &mut stage, "GridCell", "ada");
    assert_says(
        &mut stage,
        "Sends 1 request now. Deeper levels may need more.",
    );
    rig.click(&mut stage, "MenuItem", "Expand all");
    wait(&rig, &mut stage);
    // The collections of the 14 documents, and the pages of the 3 collections.
    assert_eq!(sent(&rig), 1 + 1 + 1 + 2 + 12 + 1 + 1);
    for name in ["size", "l-1", "o-12", "n-1", "geo"] {
        assert!(has(&mut stage, "GridCell", name), "{name}");
    }
    assert!(!has(&mut stage, "GridCell", "berto's"));
    act(&rig, &mut stage, "orders", "Collapse all");
    assert!(has(&mut stage, "GridCell", "n-1") && !has(&mut stage, "GridCell", "o-12"));
    // Below it, everything was closed too.
    on(&rig, &mut stage, "orders", "right");
    assert!(has(&mut stage, "GridCell", "o-12") && !has(&mut stage, "GridCell", "lines"));
    rig.network.forget_sent();
    expand(&rig, &mut stage, "orders");
    assert!(has(&mut stage, "GridCell", "l-1"));
    assert_eq!(sent(&rig), 0, "it is there");
    // A value, and one that holds nothing.
    act(&rig, &mut stage, "address", "Collapse all");
    assert!(!has(&mut stage, "GridCell", "geo"));
    expand(&rig, &mut stage, "address");
    assert!(has(&mut stage, "GridCell", "geo"));
    menu_of(&rig, &mut stage, "GridCell", "joined");
    assert!(!has(&mut stage, "MenuItem", "Expand all"));
}

#[test]
fn the_fields_of_a_document_in_its_tab_are_expanded_without_a_request() {
    covers!(UI: "UX-208");
    let rig = deep();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    on(&rig, &mut stage, "ada", "enter");
    rig.network.forget_sent();
    expand(&rig, &mut stage, "address");
    assert!(has(&mut stage, "GridCell", "geo"));
    act(&rig, &mut stage, "address", "Collapse all");
    assert!(!has(&mut stage, "GridCell", "geo"));
    assert!(
        !says(&mut stage, "Collections"),
        "it lists the fields alone"
    );
    assert_eq!(sent(&rig), 0);
}

#[test]
fn the_keys_go_into_a_node_and_back_to_what_holds_it() {
    covers!(UI: "UX-110", "UX-105");
    let rig = deep();
    let mut stage = tree(&rig);
    let active = |stage: &mut Stage<AppView>| stage.tree().focused().unwrap().name.clone();
    on(&rig, &mut stage, "ada", "right");
    let within = ids(&mut stage)[1].clone();
    assert_eq!(active(&mut stage), "ada", "it is opened first");
    rig.press(&mut stage, "down");
    assert_eq!(active(&mut stage), within);
    rig.press(&mut stage, "left");
    assert_eq!(active(&mut stage), "ada");
    assert!(ids(&mut stage).contains(&within), "it is still open");
    rig.press(&mut stage, "left");
    assert!(!ids(&mut stage).contains(&within));
    rig.press(&mut stage, "secondary-end");
    let last = ids(&mut stage).last().unwrap().clone();
    let row = stage.tree().focused().unwrap().bounds.unwrap()[1];
    let of_last = stage.tree().starting("GridCell", &last).bounds.unwrap()[1];
    assert!((row - of_last).abs() < 1.0, "{last}");
    rig.press(&mut stage, "secondary-home");
    assert_eq!(active(&mut stage), "ada");
    assert_eq!(sent(&rig), 0);
}

#[test]
fn the_mark_of_a_node_opens_and_closes_it_and_selects_nothing() {
    covers!(UI: "UX-110", "UX-104");
    let rig = deep();
    let mut stage = tree(&rig);
    select(&rig, &mut stage, "berto");
    for open in [true, false] {
        let ada = stage.tree().starting("GridCell", "ada");
        let mark = (ada.bounds.unwrap()[0] + 12.0, ada.middle().1);
        stage.push(mark, MouseButton::Left, Modifiers::none(), 1);
        stage.release(mark, MouseButton::Left, Modifiers::none());
        rig.settle(&mut stage);
        assert_eq!(has(&mut stage, "GridCell", "address"), open);
        assert_eq!(selected(&mut stage), ["berto"]);
    }
}

#[test]
fn what_is_on_its_way_says_so_and_is_asked_for_once() {
    covers!(UI: "UX-110", "FS-005");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "Collections", "enter");
    rig.network.forget_sent();
    rig.network.gate.hold();
    on(&rig, &mut stage, "orders", "right");
    assert_says(&mut stage, "Loading…");
    on(&rig, &mut stage, "orders", "left");
    assert!(!says(&mut stage, "Loading…"));
    on(&rig, &mut stage, "orders", "right");
    assert_says(&mut stage, "Loading…");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(has(&mut stage, "GridCell", "o-10") && !says(&mut stage, "Loading…"));
    assert_eq!(sent(&rig), 1);
    on(&rig, &mut stage, "More may exist", "enter");
    assert!(has(&mut stage, "GridCell", "o-12"));
    assert_eq!(sent(&rig), 2);
}

#[test]
fn many_requests_are_asked_about_first() {
    covers!(UI: "UX-208", "PRD-015");
    let rig = deep();
    rig.set("behavior.expand_all_requests", 3);
    let mut stage = tree(&rig);
    expand(&rig, &mut stage, "ada");
    // The collections, a page of the notes, and then the note's own collections and the orders.
    let asks = "Load everything below it?";
    assert!(has(&mut stage, "Dialog", asks));
    let before = sent(&rig);
    assert!(before <= 3);
    assert_says(&mut stage, "This needs");
    assert_says(&mut stage, "and deeper levels may need more.");
    assert_says(&mut stage, "asks again before it has sent more than");
    assert!(!says(&mut stage, "Loading…"), "nothing is on its way");
    // What was loaded until then stays.
    rig.click(&mut stage, "Button", "Cancel");
    assert!(!has(&mut stage, "Dialog", asks));
    assert_eq!(sent(&rig), before);
    assert!(has(&mut stage, "GridCell", "orders"));
    let focus = stage.tree().focus_owner().unwrap().role.clone();
    assert_eq!(focus, "TreeGrid", "the focus is where it was");

    expand(&rig, &mut stage, "orders");
    assert!(has(&mut stage, "Dialog", asks));
    rig.confirm(&mut stage);
    wait(&rig, &mut stage);
    assert!(
        has(&mut stage, "Dialog", asks),
        "it asks again for deeper levels"
    );
    for _ in 0..8 {
        if has(&mut stage, "Dialog", asks) {
            rig.confirm(&mut stage);
            wait(&rig, &mut stage);
        }
    }
    assert!(has(&mut stage, "GridCell", "l-1") && has(&mut stage, "GridCell", "o-12"));
}

#[test]
fn an_expansion_is_stopped_and_keeps_what_came() {
    covers!(UI: "UX-208");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "Collections", "enter");
    rig.network.gate.hold();
    act(&rig, &mut stage, "ada", "Expand all");
    assert_says(&mut stage, "Expanding: request 1 of at least");
    rig.click(&mut stage, "Button", "Stop");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_says(&mut stage, "Loading was stopped. What was loaded stays.");
    assert!(has(&mut stage, "GridCell", "orders"));
    assert!(!has(&mut stage, "GridCell", "o-01") && !says(&mut stage, "Expanding"));
}

#[test]
fn a_collection_below_a_document_is_no_part_of_it() {
    covers!(UI: "UX-110");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "Collections", "enter");
    // Neither the key that deletes nor the menu means the document around it.
    on(&rig, &mut stage, "orders", "delete");
    assert_eq!(stage.tree().all("AlertDialog").count(), 0);
    assert_eq!(stage.tree().all("Dialog").count(), 0);
    menu_of(&rig, &mut stage, "GridCell", "orders");
    assert!(!has(&mut stage, "MenuItem", "Delete the document"));
    assert!(!has(&mut stage, "MenuItem", "Edit the document"));
    rig.click(&mut stage, "MenuItem", "Copy path");
    assert_eq!(stage.clipboard().unwrap(), "users/ada/orders");
    // A document in it is named by its whole path where it could be mistaken.
    on(&rig, &mut stage, "orders", "right");
    on(&rig, &mut stage, "o-01", "delete");
    assert_says(&mut stage, "users/ada/orders/o-01");
}

fn edge(stage: &mut Stage<AppView>) -> (f32, f32) {
    let bounds = stage.node("ColumnHeader", "Name").bounds.unwrap();
    (bounds[2] - 3.0, f32::midpoint(bounds[1], bounds[3]))
}

#[test]
fn the_names_are_as_wide_as_they_are_or_as_the_user_makes_them() {
    covers!(UI: "UX-208", "UX-101");
    let rig = deep();
    let long = "a-name-that-takes-far-more-room-than-the-others";
    rig.network.firestore(|firestore| {
        let fields = json!({long: {"nullValue": null}});
        firestore.put(DEFAULT, "users/long", fields);
    });
    let mut stage = tree(&rig);
    let wide = |stage: &mut Stage<AppView>| stage.node("ColumnHeader", "Name").width();
    let closed = wide(&mut stage);
    on(&rig, &mut stage, "long", "right");
    let open = wide(&mut stage);
    assert!(open > closed + 100.0, "{closed} {open}");
    // Dragged, it stays so whatever is opened, and in every tab of the pattern, also later.
    let at = edge(&mut stage);
    stage.drag(at, (at.0 - 60.0, at.1));
    rig.settle(&mut stage);
    let dragged = wide(&mut stage);
    assert!((open - dragged - 60.0).abs() < 1.0, "{open} {dragged}");
    on(&rig, &mut stage, "long", "left");
    assert!((wide(&mut stage) - dragged).abs() < 1.0);
    let mut stage = tree(&rig);
    assert!((wide(&mut stage) - dragged).abs() < 1.0);
    // Two presses on its edge give it back to what it shows.
    let at = edge(&mut stage);
    for clicks in [1, 2] {
        stage.push(at, MouseButton::Left, Modifiers::none(), clicks);
        stage.release(at, MouseButton::Left, Modifiers::none());
    }
    rig.settle(&mut stage);
    assert!((wide(&mut stage) - closed).abs() < 1.0);
}

#[test]
fn find_goes_to_what_is_loaded_below_a_document() {
    covers!(UI: "UX-108", "UX-110");
    let rig = deep();
    let mut stage = tree(&rig);
    expand(&rig, &mut stage, "ada");
    act(&rig, &mut stage, "ada", "Collapse all");
    assert!(!cells(&mut stage).iter().any(|cell| cell == "l-1"));
    rig.press(&mut stage, "secondary-f");
    stage.enter("l-1");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "GridCell", "l-1"));
}

#[test]
fn the_tree_and_its_question_are_spoken_and_walked_at_every_width() {
    covers!(UI: "UX-044", "UX-121", "UX-208");
    let rig = deep();
    rig.set("behavior.expand_all_requests", 1);
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "Collections", "enter");
    on(&rig, &mut stage, "orders", "right");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("tree", setup, &mut stage);
        is_walked("tree", setup.width, &mut stage);
    }
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    expand(&rig, &mut stage, "ada");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("expand-all", setup, &mut stage);
        is_walked("expand-all", setup.width, &mut stage);
    }
}

#[test]
fn pictures_of_what_is_below_a_document() {
    covers!(UI: "UX-046");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "Collections", "enter");
    on(&rig, &mut stage, "orders", "right");
    on(&rig, &mut stage, "o-01", "right");
    pictures(&rig, &mut stage, "tree-below", true);
    rig.set("behavior.expand_all_requests", 5);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    expand(&rig, &mut stage, "ada");
    pictures(&rig, &mut stage, "tree-expand-all", true);
}
