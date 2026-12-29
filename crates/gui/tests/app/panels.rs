//! The panels of a collection (UX-214): a path is followed from one to the next,
//! with the pointer and with the keys, and each says what it holds and what it does not.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::below::deep;
use crate::changing::act;
use crate::firestore::{DEFAULT, collection, menu_of, tabs};
use crate::pictures::{first, pictures};
use crate::rig::{Rig, window};
use crate::say::{assert_says, fill, has, says};

/// The users in panels, with nothing sent since.
pub fn panels(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    rig.adapt(&mut stage, setup);
    rig.click(&mut stage, "RadioButton", "Panels");
    rig.network.forget_sent();
    stage
}

/// Shows what the panel at `at` among those that are drawn holds in the way that is called `view`,
/// with its button.
pub fn view_as(rig: &Rig, stage: &mut Stage<AppView>, at: usize, view: &str) {
    let tree = stage.tree();
    let mut buttons = tree
        .all("Button")
        .filter(|it| it.name.starts_with("View the panel "));
    stage.click(buttons.nth(at).unwrap());
    rig.settle(stage);
    rig.click(stage, "MenuItemRadio", view);
}

/// The names of the panels, from the first on.
pub fn heads(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let panels = tree.all("Group").filter(|it| it.name.starts_with("Panel "));
    panels
        .map(|it| it.name.rsplit(": ").next().unwrap().to_owned())
        .collect()
}

/// Presses the line that starts with `name`.
pub fn choose(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let line = stage.tree().starting("GridCell", name);
    stage.click(&line);
    rig.settle(stage);
}

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

/// The panel, by its name, that has the focus in it.
pub fn in_use(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let owner = tree.focus_owner().expect("something has the focus");
    let mut panels = tree.all("Group").filter(|it| it.name.starts_with("Panel "));
    let panel = panels.find(|it| it.name == owner.name || tree.is_inside(owner, it));
    let name = &panel.expect("a panel has the focus").name;
    name.rsplit(": ").next().unwrap().to_owned()
}

#[test]
fn a_path_is_followed_and_each_panel_is_read_when_it_is_asked_for() {
    covers!(UI: "FS-005", "FS-140", "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, window(1_600.0, 900.0));
    assert_eq!(heads(&mut stage), ["users"]);
    choose(&rig, &mut stage, "ada");
    // The names of its collections, and no document.
    assert_eq!(sent(&rig), 1);
    assert_eq!(heads(&mut stage), ["users", "ada"]);
    assert!(has(&mut stage, "GridCell", "orders") && has(&mut stage, "GridCell", "notes"));
    choose(&rig, &mut stage, "orders");
    assert_eq!(sent(&rig), 2);
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    assert!(has(&mut stage, "GridCell", "o-10") && !has(&mut stage, "GridCell", "o-11"));
    assert_says(&mut stage, "10 documents loaded, more may exist");
    rig.click(&mut stage, "Button", "Load more: orders");
    assert_eq!(sent(&rig), 3);
    assert!(has(&mut stage, "GridCell", "o-12"));
    assert_says(&mut stage, "12 documents");
    // A map is there with its document. What was open after it goes.
    choose(&rig, &mut stage, "address: ");
    assert_eq!(heads(&mut stage), ["users", "ada", "address"]);
    choose(&rig, &mut stage, "orders");
    assert!(has(&mut stage, "GridCell", "o-12"));
    assert_eq!(sent(&rig), 3, "both were there");
    // A value that holds no others leads nowhere.
    choose(&rig, &mut stage, "name: ");
    assert_eq!(heads(&mut stage), ["users", "ada"]);
}

#[test]
fn a_document_with_any_id_shows_what_is_below_it() {
    covers!(UI: "FS-005", "UX-110");
    for id in ["z b", "z50%", "z%41", "zñ:1"] {
        let rig = deep();
        rig.network.firestore(|firestore| {
            firestore.put(DEFAULT, &format!("users/{id}"), json!({}));
            firestore.put(DEFAULT, &format!("users/{id}/parts/é 1"), json!({}));
        });
        let mut stage = panels(&rig, window(1_600.0, 900.0));
        for name in [id, "parts", "é 1"] {
            choose(&rig, &mut stage, name);
        }
        assert_eq!(heads(&mut stage), ["users", id, "parts", "é 1"]);
        drop(stage);

        let mut stage = crate::below::tree(&rig);
        for (name, key) in [(id, "right"), ("Collections", "enter"), ("parts", "right")] {
            crate::below::on(&rig, &mut stage, name, key);
        }
        assert!(has(&mut stage, "GridCell", "é 1"), "{id}");
    }
}

#[test]
fn the_keys_move_in_a_panel_and_from_panel_to_panel() {
    covers!(UI: "UX-121");
    let rig = deep();
    let mut stage = panels(&rig, window(1_600.0, 900.0));
    choose(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right");
    assert_eq!(in_use(&mut stage), "ada");
    let before = sent(&rig);
    // Moving over the lines reads nothing.
    rig.press(&mut stage, "down up down");
    rig.press(&mut stage, "ctrl-a");
    assert_eq!(sent(&rig), before);
    assert_eq!(heads(&mut stage), ["users", "ada"]);
    rig.press(&mut stage, "space");
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    assert_eq!(in_use(&mut stage), "ada");
    rig.press(&mut stage, "right right");
    assert_eq!(heads(&mut stage), ["users", "ada", "orders", "o-01"]);
    assert_eq!(in_use(&mut stage), "o-01");
    rig.press(&mut stage, "left left left left");
    assert_eq!(in_use(&mut stage), "users");
    assert_eq!(heads(&mut stage).len(), 4, "the path stays");
    // Another document ends it.
    rig.press(&mut stage, "down right");
    assert_eq!(heads(&mut stage).len(), 2);
    rig.press(&mut stage, "left up enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "ada");
}

#[test]
fn a_menu_and_a_key_mean_the_line_of_the_panel_in_use() {
    covers!(UI: "UX-105", "UX-120", "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, window(1_600.0, 900.0));
    for name in ["ada", "orders", "o-01"] {
        choose(&rig, &mut stage, name);
    }
    let before = sent(&rig);
    // Its menu does not choose a line.
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    assert_eq!(heads(&mut stage).last().unwrap(), "o-01");
    rig.click(&mut stage, "MenuItem", "Copy path");
    assert_eq!(stage.clipboard().unwrap(), "users/ada/orders/o-02");
    menu_of(&rig, &mut stage, "GridCell", "orders");
    assert!(!has(&mut stage, "MenuItem", "Delete the document"));
    rig.click(&mut stage, "MenuItem", "Copy path");
    assert_eq!(stage.clipboard().unwrap(), "users/ada/orders");
    act(&rig, &mut stage, "total: ", "Copy the name");
    assert_eq!(stage.clipboard().unwrap(), "total");
    rig.press(&mut stage, "ctrl-c");
    assert_eq!(stage.clipboard().unwrap(), "1");
    assert_eq!(sent(&rig), before);
    // The key is for the panel with the focus, though others have a chosen line too.
    let line = stage.tree().starting("GridCell", "o-03");
    stage.click(&line);
    rig.settle(&mut stage);
    rig.press(&mut stage, "delete");
    assert_says(&mut stage, "users/ada/orders/o-03");
    assert!(!says(&mut stage, "Delete ada"));
}

#[test]
fn a_line_of_a_list_is_copied_with_the_key_that_its_menu_names() {
    covers!(UI: "UX-105", "UX-214", "UX-120");
    let rig = deep();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/zoe/orders/o-1", json!({}));
    });
    let mut stage = panels(&rig, window(1_600.0, 900.0));
    rig.click(&mut stage, "Button", "Actions for users");
    let shows_them = "Show paths without documents in users";
    rig.click(&mut stage, "MenuItem", shows_them);
    // The ID of a document, also where there is none any more, the name of a collection, a value.
    for (line, entry, text) in [
        ("zoe", "Copy ID", "zoe"),
        ("ada", "Copy ID", "ada"),
        ("orders", "Copy ID", "orders"),
        ("o-02", "Copy ID", "o-02"),
        ("total: ", "Copy the value", "2"),
    ] {
        choose(&rig, &mut stage, line);
        let before = sent(&rig);
        stage.set_clipboard("nothing");
        rig.press(&mut stage, "ctrl-c");
        assert_eq!(stage.clipboard().unwrap(), text, "{line}");
        menu_of(&rig, &mut stage, "GridCell", line);
        assert_eq!(stage.node("MenuItem", entry).shortcut, "Ctrl+C", "{line}");
        let tree = stage.tree();
        let named = tree.all("MenuItem").filter(|it| it.shortcut == "Ctrl+C");
        assert_eq!(named.count(), 1, "{line}");
        stage.set_clipboard("nothing");
        rig.click(&mut stage, "MenuItem", entry);
        assert_eq!(stage.clipboard().unwrap(), text, "{line}");
        assert_eq!(sent(&rig), before, "{line}: nothing is read for it");
    }
}

#[test]
fn the_key_copies_the_id_in_a_list_of_a_collection_group_too() {
    covers!(UI: "UX-105", "UX-214", "FS-046");
    let rig = deep();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/zoe/orders/o-01", json!({}));
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "TreeItem", "orders");
    let group = "Query the collection group with this ID";
    rig.click(&mut stage, "MenuItem", group);
    rig.click(&mut stage, "TextInput", "Below the document");
    stage.enter("users/ada");
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Run");
    let line = "users/ada/orders/o-01";
    // A table gives what its cell shows.
    let row = stage.tree().starting("GridCell", line);
    stage.click(&row);
    rig.press(&mut stage, "right left ctrl-c");
    assert!(stage.clipboard().unwrap().starts_with(line));
    rig.click(&mut stage, "RadioButton", "Panels");
    // The line shows the path, which tells it from others with the same ID.
    choose(&rig, &mut stage, line);
    stage.set_clipboard("nothing");
    rig.press(&mut stage, "ctrl-c");
    assert_eq!(stage.clipboard().unwrap(), "o-01");
    for (entry, text) in [("Copy ID", "o-01"), ("Copy path", line)] {
        menu_of(&rig, &mut stage, "GridCell", line);
        let keys = if entry == "Copy ID" { "Ctrl+C" } else { "" };
        assert_eq!(stage.node("MenuItem", entry).shortcut, keys);
        rig.click(&mut stage, "MenuItem", entry);
        assert_eq!(stage.clipboard().unwrap(), text);
    }
}

#[test]
fn a_second_press_opens_the_line_that_was_pressed_first() {
    covers!(UI: "UX-041");
    let rig = deep();
    let mut stage = panels(&rig, window(1_600.0, 900.0));
    let ada = stage.tree().starting("GridCell", "ada").middle();
    stage.click_at(ada);
    stage.push(ada, MouseButton::Left, Modifiers::none(), 2);
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage).last().unwrap(), "ada");
    // Where one panel is shown at a time, the first press leads to another panel.
    let rig = deep();
    let mut stage = panels(&rig, window(360.0, 700.0));
    let ada = stage.tree().starting("GridCell", "ada").middle();
    stage.click_at(ada);
    rig.settle(&mut stage);
    let open = tabs(&mut stage);
    let shown = heads(&mut stage);
    assert_eq!(shown, ["ada"]);
    stage.push(ada, MouseButton::Left, Modifiers::none(), 2);
    rig.settle(&mut stage);
    assert_eq!((tabs(&mut stage), heads(&mut stage)), (open, shown));
}

#[test]
fn one_panel_is_shown_where_there_is_no_room_for_two() {
    covers!(UI: "UX-040", "UX-041", "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, window(360.0, 700.0));
    assert!(!has(&mut stage, "Button", "Back to users"));
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    assert_eq!(heads(&mut stage), ["orders"]);
    assert_eq!(in_use(&mut stage), "orders");
    // A wider window shows the whole path, and this one the panel in use again.
    rig.adapt(&mut stage, window(1_600.0, 900.0));
    rig.settle(&mut stage);
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    rig.adapt(&mut stage, window(360.0, 700.0));
    rig.settle(&mut stage);
    assert_eq!(heads(&mut stage), ["orders"]);
    rig.click(&mut stage, "Button", "Back to ada");
    assert_eq!(heads(&mut stage), ["ada"]);
    assert_eq!(in_use(&mut stage), "ada");
    rig.click(&mut stage, "Button", "Back to users");
    assert_eq!(heads(&mut stage), ["users"]);
    assert_eq!(sent(&rig), 2);
}

#[test]
fn a_filter_leaves_what_it_lets_through_of_what_is_loaded() {
    covers!(UI: "UX-127", "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, window(1_600.0, 900.0));
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    let before = sent(&rig);
    fill(&rig, &mut stage, "Filter orders", "o-1");
    assert_says(&mut stage, "1 of 10 loaded");
    assert!(has(&mut stage, "GridCell", "o-10") && !has(&mut stage, "GridCell", "o-02"));
    assert!(has(&mut stage, "GridCell", "notes"), "the others stay");
    fill(&rig, &mut stage, "Filter orders", "nothing like it");
    assert_says(&mut stage, "None of what is loaded passes the filter.");
    assert_eq!(sent(&rig), before);
    // It is of this panel in this place.
    choose(&rig, &mut stage, "notes");
    assert!(has(&mut stage, "GridCell", "n-1"));
}

#[test]
fn a_panel_is_made_wider_and_they_scroll_sideways() {
    covers!(UI: "UX-042", "UX-085", "UX-120", "UX-121", "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, window(1_280.0, 800.0));
    let width = |stage: &mut Stage<AppView>, panel: &str| {
        let tree = stage.tree();
        let mut panels = tree.all("Group").filter(|it| it.name.starts_with("Panel "));
        panels.find(|it| it.name.ends_with(panel)).unwrap().width()
    };
    let usual = width(&mut stage, ": users");
    let edge = stage.node("Splitter", "Width of the panel users").middle();
    stage.drag(edge, (edge.0 + 100.0, edge.1));
    rig.settle(&mut stage);
    let now = width(&mut stage, ": users");
    assert!((now - usual - 100.0).abs() < 6.0, "{usual} {now}");
    let edge = stage.node("Splitter", "Width of the panel users").middle();
    stage.click_at(edge);
    rig.press(&mut stage, "left");
    let less = width(&mut stage, ": users");
    assert!((now - less - 8.0).abs() < 0.5, "{now} {less}");
    rig.press(&mut stage, "end");
    let across = |stage: &mut Stage<AppView>| has(stage, "ScrollBar", "Panels");
    assert!(!across(&mut stage));
    for name in ["ada", "orders", "o-01"] {
        choose(&rig, &mut stage, name);
    }
    assert!(across(&mut stage));
    // What is gone to comes into view.
    rig.press(&mut stage, "right");
    let view = stage.node("ScrollBar", "Panels").bounds.unwrap();
    let tree = stage.tree();
    let last = tree.all("Group").find(|it| it.name.ends_with(": o-01"));
    let last = last.unwrap().bounds.unwrap();
    assert!(
        last[0] >= view[0] - 1.0 && last[2] <= view[2] + 1.0,
        "{last:?} {view:?}"
    );
}

/// Chooses `name` and goes into the panel it leads to.
fn go_into(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    choose(rig, stage, name);
    rig.press(stage, "right");
}

/// The pictures of a state, and the window it was led up to in.
pub fn drawn(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    pictures(rig, stage, name, true);
    rig.adapt(stage, first());
}

#[test]
fn a_panel_says_what_is_on_its_way_stopped_or_refused() {
    covers!(UI: "UX-160", "UX-046");
    let rig = deep();
    let mut stage = panels(&rig, first());
    rig.network.gate.hold();
    go_into(&rig, &mut stage, "ada");
    assert_says(&mut stage, "Loading…");
    drawn(&rig, &mut stage, "panels-loading");
    rig.click(&mut stage, "Button", "Stop");
    rig.network.gate.release();
    rig.settle(&mut stage);
    // What the document holds is there without them.
    assert_says(&mut stage, "Its collections are not loaded.");
    assert!(!says(&mut stage, "Loading…"));
    assert!(!has(&mut stage, "GridCell", "orders"));
    // The notice of it covers a part of the panel.
    rig.click(&mut stage, "Button", "Dismiss");
    drawn(&rig, &mut stage, "panels-stopped");
    rig.click(&mut stage, "Button", "Load: ada");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    go_into(&rig, &mut stage, "orders");
    assert!(has(&mut stage, "Button", "Try again: orders"));
    assert!(!says(&mut stage, "No documents"));
    drawn(&rig, &mut stage, "panels-refused");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.click(&mut stage, "Button", "Try again: orders");
    assert!(has(&mut stage, "GridCell", "o-01"));
    drawn(&rig, &mut stage, "panels");
    fill(&rig, &mut stage, "Filter orders", "nothing like it");
    drawn(&rig, &mut stage, "panels-filtered");
}

#[test]
fn a_panel_says_that_it_is_empty_or_that_its_place_went() {
    covers!(UI: "UX-160", "UX-046");
    let rig = deep();
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "notes");
    go_into(&rig, &mut stage, "n-1");
    assert_says(&mut stage, "The document has no fields and no collections.");
    drawn(&rig, &mut stage, "panels-empty");
    // The map is not in the document any more when that is read again.
    choose(&rig, &mut stage, "address: ");
    rig.network.firestore(|firestore| {
        let fields = json!({"name": {"stringValue": "Ada"}});
        firestore.put(DEFAULT, "users/ada", fields);
    });
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    choose(&rig, &mut stage, "city: ");
    assert_eq!(in_use(&mut stage), "address");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_says(&mut stage, "It is not among what is loaded.");
    assert!(!has(&mut stage, "GridCell", "city: Lisbon, String"));
    // The keys still have a place to start from.
    assert_eq!(in_use(&mut stage), "address");
    rig.press(&mut stage, "left");
    assert_eq!(in_use(&mut stage), "ada");
}

#[test]
fn a_large_read_in_a_panel_waits_for_the_answer() {
    covers!(UI: "PRD-015", "UX-160");
    let rig = deep();
    rig.set("safety.large_read_items", 15);
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    go_into(&rig, &mut stage, "orders");
    let before = sent(&rig);
    rig.click(&mut stage, "Button", "Load more: orders");
    // Nothing is on its way.
    assert_says(&mut stage, "Read so far: 10");
    assert_says(&mut stage, "Waits for your answer");
    assert!(!says(&mut stage, "Loading…"));
    assert_eq!(sent(&rig), before);
    drawn(&rig, &mut stage, "panels-question");
    stage.press("escape");
    rig.settle(&mut stage);
    assert_eq!(sent(&rig), before);
    assert!(has(&mut stage, "GridCell", "o-10") && !has(&mut stage, "GridCell", "o-11"));
    stage.advance(Duration::from_millis(600));
    rig.click(&mut stage, "Button", "Try again: orders");
    rig.click(&mut stage, "Button", "Read on");
    assert!(has(&mut stage, "GridCell", "o-12"));
    assert_eq!(sent(&rig), before.saturating_add(1));
}

#[test]
fn a_panel_counts_the_documents_that_cannot_be_read() {
    covers!(UI: "SEC-061");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let held = json!({"heldField": {"heldType": "heldText"}});
        firestore.put(DEFAULT, "users/ada/notes/held-id", held);
    });
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "notes");
    assert_says(&mut stage, "1 document");
    assert_says(&mut stage, "cannot");
    for held in ["held-id", "heldField", "heldType", "heldText"] {
        assert!(!says(&mut stage, held), "{held}");
    }
}

/// The role and the name of what has the focus.
fn focused(stage: &mut Stage<AppView>) -> (String, String) {
    let tree = stage.tree();
    let owner = tree.focus_owner().expect("something has the focus");
    (owner.role.to_string(), owner.name.clone())
}

fn button(name: &str) -> (String, String) {
    ("Button".to_owned(), name.to_owned())
}

#[test]
fn what_asks_for_more_keeps_the_focus_until_all_is_there() {
    covers!(UI: "UX-121", "UX-160");
    let rig = deep();
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    assert_says(&mut stage, "10 documents loaded, more may exist");
    // Refused, it is the same button that tries again.
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    rig.click(&mut stage, "Button", "Load more: orders");
    assert_eq!(focused(&mut stage), button("Try again: orders"));
    assert_says(&mut stage, "10 documents loaded, more may exist");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    // The second of two quick presses is not a new wish.
    let refused = sent(&rig);
    rig.press(&mut stage, "enter");
    assert_eq!(sent(&rig), refused);
    assert_eq!(focused(&mut stage), button("Try again: orders"));
    stage.advance(Duration::from_millis(600));
    rig.network.gate.hold();
    rig.press(&mut stage, "enter");
    assert_eq!(focused(&mut stage), button("Load more: orders"));
    assert_says(&mut stage, "Loading…");
    assert_says(&mut stage, "10 documents loaded, more may exist");
    // It is pressed once.
    let before = sent(&rig);
    rig.press(&mut stage, "enter");
    assert_eq!(sent(&rig), before);
    drawn(&rig, &mut stage, "panels-more");
    rig.network.gate.release();
    rig.settle(&mut stage);
    // Then there is nothing to press, and the keys go on in the lines.
    assert!(!has(&mut stage, "Button", "Load more: orders"));
    assert_eq!(in_use(&mut stage), "orders");
    assert_says(&mut stage, "12 documents");
    assert!(!says(&mut stage, "more may exist"));
    rig.press(&mut stage, "secondary-end");
    let active = stage.tree().focused().unwrap().name.clone();
    assert_eq!(active, "o-12");
}

#[test]
fn a_panel_keeps_the_focus_when_its_lines_go() {
    covers!(UI: "UX-121");
    let rig = deep();
    for from in ["o-02", "Filter orders"] {
        let mut stage = panels(&rig, first());
        choose(&rig, &mut stage, "ada");
        choose(&rig, &mut stage, "orders");
        let role = if from == "o-02" {
            "GridCell"
        } else {
            "SearchInput"
        };
        let part = stage.tree().starting(role, from).clone();
        stage.click(&part);
        rig.settle(&mut stage);
        assert_eq!(in_use(&mut stage), "orders");
        rig.press(&mut stage, "secondary-r");
        assert_eq!(heads(&mut stage)[2], "orders");
        assert!(!has(&mut stage, "GridCell", "o-02"));
        assert_eq!(in_use(&mut stage), "orders", "{from}");
        // The lines have it as soon as they are there.
        stage.advance(Duration::from_millis(600));
        rig.click(&mut stage, "Button", "Load: orders");
        assert_eq!(focused(&mut stage), button("Load more: orders"));
        stage.advance(Duration::from_millis(600));
        rig.press(&mut stage, "enter");
        assert_eq!(focused(&mut stage).1, "Items of orders");
    }
}

/// The lines that a menu was opened from can go while it is open.
#[test]
fn a_menu_gives_the_focus_to_the_panel_when_its_line_went() {
    covers!(UI: "UX-121");
    for (parent_goes, panel) in [(false, "orders"), (true, "ada")] {
        for end in ["escape", "Copy path"] {
            let rig = deep();
            let mut stage = panels(&rig, first());
            choose(&rig, &mut stage, "ada");
            choose(&rig, &mut stage, "orders");
            choose(&rig, &mut stage, "o-02");
            rig.network.gate.hold();
            rig.press(&mut stage, "secondary-r");
            rig.press(&mut stage, "shift-f10");
            assert!(has(&mut stage, "MenuItem", "Copy path"));
            if parent_goes {
                rig.network
                    .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
            }
            rig.network.gate.release();
            rig.settle(&mut stage);
            if end == "escape" {
                rig.press(&mut stage, end);
            } else {
                rig.click(&mut stage, "MenuItem", end);
            }
            assert_eq!(in_use(&mut stage), panel, "{end}");
            assert!(!has(&mut stage, "GridCell", "o-02"));
        }
    }
}

/// What the menu led to keeps the focus, though the line went that the menu was of.
#[test]
fn a_dialog_that_a_menu_opened_has_the_focus_when_its_line_went() {
    covers!(UI: "UX-121");
    let rig = deep();
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    choose(&rig, &mut stage, "o-02");
    rig.network.gate.hold();
    rig.press(&mut stage, "secondary-r");
    rig.press(&mut stage, "shift-f10");
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Add a collection…");
    let tree = stage.tree();
    let dialog = tree.all("Dialog").next().unwrap();
    assert!(tree.is_inside(tree.focus_owner().unwrap(), dialog));
}

/// The second of two quick presses is not a new wish, but one on another button is.
#[test]
fn a_press_on_the_button_of_another_collection_is_not_lost() {
    covers!(UI: "PRD-015", "UX-160");
    let rig = deep();
    rig.network.firestore(|firestore| {
        for number in 2..=12 {
            let path = format!("users/ada/notes/n-{number:02}");
            firestore.put(DEFAULT, &path, json!({}));
        }
        // Three pages, so that the button is still there after the second.
        for number in 13..=25 {
            let path = format!("users/ada/orders/o-{number:02}");
            firestore.put(DEFAULT, &path, json!({}));
        }
    });
    let mut stage = panels(&rig, window(1_280.0, 900.0));
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "notes");
    choose(&rig, &mut stage, "orders");
    stage.advance(Duration::from_millis(600));
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Load more: orders");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Button", "Load more: orders"));
    choose(&rig, &mut stage, "notes");
    rig.network.forget_sent();
    // At once: a click of the rig lets the time pass that a button takes to come back.
    let button = stage.node("Button", "Load more: notes");
    stage.click(&button);
    rig.settle(&mut stage);
    assert_eq!(sent(&rig), 1);
    assert!(has(&mut stage, "GridCell", "n-12"));
}

#[test]
fn no_other_view_is_said_to_be_shown() {
    covers!(UI: "UX-160", "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, first());
    let ways = ["Table", "Tree", "JSON", "Panels"];
    let on = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        ways.map(|name| tree.get("RadioButton", name).toggled.as_deref() == Some("True"))
    };
    assert_eq!(on(&mut stage), [false, false, false, true]);
    rig.click(&mut stage, "RadioButton", "Table");
    assert_eq!(on(&mut stage), [true, false, false, false]);
}

#[test]
fn a_list_is_one_to_choose_from() {
    covers!(UI: "UX-120");
    let rig = deep();
    let mut stage = panels(&rig, first());
    let list = stage.node("Grid", "Items of users");
    assert!(!list.multiselectable);
}

#[test]
fn a_line_that_went_while_its_menu_was_open_is_said_to_be_gone() {
    covers!(UI: "UX-160");
    let rig = deep();
    let mut stage = panels(&rig, first());
    rig.network.gate.hold();
    rig.press(&mut stage, "secondary-r");
    menu_of(&rig, &mut stage, "GridCell", "dana");
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/dana"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Show in the next panel");
    assert_says(&mut stage, "It is not among what is loaded any more.");
    assert_eq!(heads(&mut stage), ["users"]);
}

#[test]
fn a_long_name_leaves_room_for_the_value() {
    covers!(UI: "UX-102");
    let rig = deep();
    let name = "the_name_of_a_field_that_is_longer_than_the_panel_is_wide";
    rig.network.firestore(|firestore| {
        let fields = json!({
            name: {"stringValue": "there"}, "null": {"nullValue": null},
            "empty": {"stringValue": ""}, "n": {"integerValue": "7"},
        });
        firestore.put(DEFAULT, "users/ada", fields);
    });
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    assert!(has(
        &mut stage,
        "GridCell",
        &format!("{name}: there, String")
    ));
    // Where one panel is shown at a time, that is the one with the long name.
    rig.press(&mut stage, "right");
    drawn(&rig, &mut stage, "panels-names");
}
