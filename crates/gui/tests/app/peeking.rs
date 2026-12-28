//! Peek: a document or a saved query over the tab, read-only, from every place that offers it.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::Stage;
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::editing::has;
use crate::firestore::{DEFAULT, collection, ids, menu_of, says, select, stocked, tabs};
use crate::library::{after_saves, dismissed};
use crate::pictures::{first, is_brief, pictures};
use crate::querying::last;
use crate::rig::{PROJECT, Rig, window};
use crate::shell::{is_sound, is_walked, windows};

/// The ways to read documents that were sent since the last look.
fn asked(rig: &Rig) -> Vec<String> {
    let sent = rig.network.sent();
    rig.network.forget_sent();
    let ours = sent.into_iter().filter(|it| it.starts_with("firestore."));
    ours.collect()
}

/// Presses the item of `role` that starts with `name` with Alt held.
fn alt(rig: &Rig, stage: &mut Stage<AppView>, role: &str, name: &str) {
    let node = stage.tree().starting(role, name);
    stage.click_with(node.middle(), MouseButton::Left, Modifiers::alt());
    rig.settle(stage);
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().map(|node| node.name.clone());
    node.unwrap_or_default()
}

/// The fields that the peek at `name` shows, each with its value.
fn peek(stage: &mut Stage<AppView>, name: &str) -> Vec<String> {
    let tree = stage.tree();
    let outer = tree.get("Dialog", &format!("Peek at {name}"));
    let inside = tree.nodes.iter().filter(|node| tree.is_inside(node, outer));
    inside
        .filter(|node| node.role == "Label" && !node.value.is_empty())
        .map(|node| format!("{}: {}", node.name, node.value))
        .collect()
}

fn is_open(stage: &mut Stage<AppView>) -> bool {
    let tree = stage.tree();
    let mut dialogs = tree.all("Dialog");
    dialogs.any(|node| node.name.starts_with("Peek at"))
}

const NOT_LOADED: &str = "It is not loaded in this tab";
const FROM_TAB: &str = "Nothing was read for it.";
const JUST_READ: &str = "as it was just read: one read.";

#[test]
fn a_row_is_peeked_at_from_memory_and_the_tab_stays_as_it_was() {
    covers!(UI: "UX-312", "UX-083");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    select(&rig, &mut stage, "0003", Modifiers::none());
    select(&rig, &mut stage, "0005", Modifiers::shift());
    let row = stage.tree().starting("GridCell", "0005");
    stage.scroll(row.middle(), (0.0, -40.0));
    rig.settle(&mut stage);
    let (listed, open) = (ids(&mut stage), tabs(&mut stage));
    rig.network.forget_sent();

    let stays = |stage: &mut Stage<AppView>| {
        assert!(!is_open(stage));
        assert!(says(stage, "3 selected"));
        assert_eq!((ids(stage), tabs(stage)), (listed.clone(), open.clone()));
    };
    rig.press(&mut stage, "shift-space");
    let inside = peek(&mut stage, "0005");
    assert!(inside.iter().any(|name| name == "number: 5"), "{inside:?}");
    assert!(says(&mut stage, FROM_TAB));
    // Everything that can be pressed in it leaves the document as it is.
    let tree = stage.tree();
    let outer = tree.get("Dialog", "Peek at 0005");
    let buttons = tree
        .all("Button")
        .filter(|node| tree.is_inside(node, outer))
        .map(|node| node.name.clone());
    assert_eq!(buttons.collect::<Vec<_>>(), ["Close", "Open in tab"]);
    for keys in ["delete", "f2", "enter"] {
        rig.press(&mut stage, "shift-tab");
        let on = focused(&mut stage);
        if keys != "enter" || (on != "Close" && on != "Open in tab") {
            rig.press(&mut stage, keys);
        }
    }
    assert!(!has(&mut stage, "TextInput", "number"));
    assert!(is_open(&mut stage) && asked(&rig).is_empty());
    rig.press(&mut stage, "escape");
    stays(&mut stage);
    // The focus is in the table again: the same key shows the same row.
    rig.press(&mut stage, "shift-space");
    assert!(has(&mut stage, "Dialog", "Peek at 0005"));
    rig.press(&mut stage, "escape");

    // A press with Alt shows the row under the pointer, and selects nothing.
    alt(&rig, &mut stage, "GridCell", "0009");
    assert!(has(&mut stage, "Dialog", "Peek at 0009"));
    rig.click(&mut stage, "Button", "Close");
    stays(&mut stage);
    menu_of(&rig, &mut stage, "GridCell", "0004");
    rig.click(&mut stage, "MenuItem", "Peek at the document");
    assert!(has(&mut stage, "Dialog", "Peek at 0004"));
    rig.press(&mut stage, "escape");
    stays(&mut stage);
    assert_eq!(asked(&rig), Vec::<String>::new());
}

#[test]
fn a_document_that_is_not_loaded_is_read_once_after_it_was_said() {
    covers!(UI: "UX-312", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "TreeItem", "teams");
    rig.click(&mut stage, "Tab", "teams");
    // The navigator lists the documents of a collection that is unfolded.
    let users = stage.tree().starting("TreeItem", "users");
    stage.click(&users);
    rig.settle(&mut stage);
    rig.press(&mut stage, "right");
    rig.click(&mut stage, "Tab", "users");
    let teams = stage.tree().starting("TreeItem", "teams");
    stage.click(&teams);
    rig.settle(&mut stage);
    let listed = ids(&mut stage);
    rig.network.forget_sent();

    alt(&rig, &mut stage, "TreeItem", "berto");
    assert!(says(&mut stage, NOT_LOADED) && says(&mut stage, "one read"));
    assert_eq!(asked(&rig), Vec::<String>::new());
    assert_eq!(focused(&mut stage), "Read the document");
    rig.press(&mut stage, "enter");
    assert_eq!(asked(&rig).len(), 1);
    assert!(says(&mut stage, JUST_READ));
    assert!(
        peek(&mut stage, "berto")
            .iter()
            .any(|name| name.contains("Berto Example"))
    );
    rig.press(&mut stage, "escape");
    assert!(!is_open(&mut stage));
    assert_eq!(ids(&mut stage), listed);

    // The menu says what it costs, so that nothing is asked again.
    menu_of(&rig, &mut stage, "TreeItem", "berto");
    assert!(says(&mut stage, "showing it is one read."));
    rig.click(&mut stage, "MenuItem", "Peek");
    assert_eq!(asked(&rig).len(), 1);
    rig.click(&mut stage, "Button", "Open in tab");
    assert!(!is_open(&mut stage));
    assert_eq!(tabs(&mut stage).last().unwrap(), "berto");
    assert!(says(&mut stage, "Berto Example"));
    assert_eq!(asked(&rig), Vec::<String>::new(), "it is not read again");
}

#[test]
fn a_document_that_went_while_its_menu_was_open_is_asked_for_first() {
    covers!(UI: "UX-312", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    assert!(!says(&mut stage, "one read"), "it is loaded");
    rig.network.firestore(|firestore| {
        firestore.remove(DEFAULT, "users/berto");
    });
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.network.forget_sent();
    // Enter goes down on the entry of the menu, and is held for longer than that takes.
    for _ in 0..20 {
        if focused(&mut stage) == "Peek at the document" {
            break;
        }
        stage.press("down");
    }
    stage.hold("enter");
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", "Peek at berto"));
    assert!(says(&mut stage, NOT_LOADED));
    assert_eq!(focused(&mut stage), "Read the document");
    stage.repeat("enter");
    stage.repeat("enter");
    stage.let_go("enter");
    rig.settle(&mut stage);
    assert_eq!(asked(&rig), Vec::<String>::new(), "nobody was told");
    rig.press(&mut stage, "enter");
    assert_eq!(asked(&rig).len(), 1);
    assert!(says(&mut stage, "No document at this path"));
}

#[test]
fn the_keys_of_a_peek_do_not_read_when_they_are_held() {
    covers!(UI: "UX-312", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    let team = stage.tree().starting("GridCell", "teams/blue");
    stage.click(&team);
    rig.settle(&mut stage);
    rig.network.forget_sent();
    stage.hold("shift-space");
    rig.settle(&mut stage);
    assert_eq!(focused(&mut stage), "Read the document");
    // Shift is let go first, as it often is.
    stage.repeat("shift-space");
    stage.repeat("space");
    stage.let_go("space");
    rig.settle(&mut stage);
    assert_eq!(asked(&rig), Vec::<String>::new());
    // Nor does another press before there was time to read it.
    rig.press(&mut stage, "space");
    assert_eq!(asked(&rig), Vec::<String>::new());
    rig.read(&mut stage);
    rig.press(&mut stage, "space");
    assert_eq!(asked(&rig).len(), 1);
}

#[test]
fn a_reference_is_peeked_at_from_its_cell_its_menu_and_the_details() {
    covers!(UI: "FS-204", "UX-312");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    rig.network.firestore(|firestore| {
        let elsewhere = "projects/demo-elsewhere/databases/(default)/documents/teams/red";
        firestore.put(
            DEFAULT,
            "links/one",
            json!({"far": {"referenceValue": elsewhere},
                "near": {"referenceValue":
                    format!("projects/{PROJECT}/databases/(default)/documents/teams/blue")},
                "none": {"referenceValue":
                    format!("projects/{PROJECT}/databases/(default)/documents/teams/none")}}),
        );
    });
    collection(&rig, &mut stage, "links");
    let open = tabs(&mut stage);
    rig.network.forget_sent();
    let near = stage.tree().starting("GridCell", "teams/blue");
    stage.click(&near);
    rig.press(&mut stage, "shift-space");
    assert!(has(&mut stage, "Dialog", "Peek at blue"));
    assert!(says(&mut stage, NOT_LOADED));
    assert!(asked(&rig).is_empty());
    rig.press(&mut stage, "enter");
    assert_eq!(asked(&rig).len(), 1);
    assert!(
        peek(&mut stage, "blue")
            .iter()
            .any(|name| name.contains("Blue"))
    );
    rig.press(&mut stage, "escape");

    menu_of(&rig, &mut stage, "GridCell", "teams/none");
    rig.click(&mut stage, "MenuItem", "Peek at what it refers to");
    assert!(says(&mut stage, "No document at this path"));
    rig.press(&mut stage, "escape");
    alt(&rig, &mut stage, "GridCell", "teams/blue");
    assert!(has(&mut stage, "Dialog", "Peek at blue"));
    rig.press(&mut stage, "escape");
    asked(&rig);
    // Another project is another connection's.
    alt(&rig, &mut stage, "GridCell", "projects/demo-elsewhere");
    assert!(!is_open(&mut stage));
    assert!(says(&mut stage, "It refers to another project"));

    // The link of a field does the same, in a peek and in the tab of a document.
    alt(&rig, &mut stage, "GridCell", "one");
    let inside = peek(&mut stage, "one");
    assert!(
        inside.iter().any(|name| name.starts_with("near: ")),
        "{inside:?}"
    );
    alt(&rig, &mut stage, "Button", "Open teams/blue");
    assert!(has(&mut stage, "Dialog", "Peek at blue"));
    assert!(says(&mut stage, NOT_LOADED));
    rig.press(&mut stage, "escape");
    assert!(!is_open(&mut stage));
    assert_eq!(tabs(&mut stage), open);
    let one = stage.tree().starting("GridCell", "one");
    stage.click(&one);
    rig.click(&mut stage, "Button", "Details");
    let link = stage.tree().starting("Button", "Open teams/blue");
    stage.click_with(link.middle(), MouseButton::Left, Modifiers::alt());
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", "Peek at blue"));
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "shift-space");
    assert!(has(&mut stage, "Dialog", "Peek at blue"));
    assert!(asked(&rig).is_empty() && tabs(&mut stage) == open);
}

#[test]
fn a_part_of_the_path_is_peeked_at_where_it_is_a_document() {
    covers!(UI: "UX-314", "UX-312");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "List subcollections");
    rig.click(&mut stage, "Button", "Collection orders");
    let open = tabs(&mut stage);
    rig.network.forget_sent();

    menu_of(&rig, &mut stage, "Button", "Document ada");
    let tree = stage.tree();
    let offers: Vec<_> = tree.all("MenuItem").map(|it| it.name.clone()).collect();
    assert_eq!(
        offers,
        [
            "Open",
            "Open in a new tab",
            "Peek",
            "Duplicate the document…",
            "Add a collection…",
            "Start after this document",
            "Delete the document…",
            "Save the document to a file…",
            "Copy the document as Typed JSON",
            "Copy as plain JSON, which loses types",
            "Copy the path up to here",
            "Copy ID"
        ]
    );
    pictures(&rig, &mut stage, "path-part-menu", false);
    rig.click(&mut stage, "MenuItem", "Peek");
    assert_eq!(asked(&rig).len(), 1);
    assert!(
        peek(&mut stage, "ada")
            .iter()
            .any(|name| name.contains("Ada Example"))
    );
    rig.press(&mut stage, "escape");
    assert_eq!(tabs(&mut stage), open);
    assert_eq!(focused(&mut stage), "Document ada");
    // With its keys the same is said first.
    rig.press(&mut stage, "shift-space");
    assert!(says(&mut stage, NOT_LOADED));
    rig.press(&mut stage, "escape");
    alt(&rig, &mut stage, "Button", "Document ada");
    assert!(says(&mut stage, NOT_LOADED));
    rig.press(&mut stage, "escape");

    // A collection is no item: the entry is there and says why it is not available.
    menu_of(&rig, &mut stage, "Button", "Collection users");
    let entry = stage.node("MenuItem", "Peek");
    assert!(entry.disabled);
    assert!(says(&mut stage, "Only a document or a saved query"));
    rig.press(&mut stage, "escape");
    alt(&rig, &mut stage, "Button", "Collection users");
    assert!(!is_open(&mut stage));
    assert_eq!(asked(&rig), Vec::<String>::new());
    assert_eq!(tabs(&mut stage), open);
}

/// The parts of the path that the menu of the further ones lists, opened by keyboard.
fn further(rig: &Rig, stage: &mut Stage<AppView>, menu: &str) -> Vec<String> {
    let more = stage.node("Button", menu);
    stage.click(&more);
    rig.settle(stage);
    let tree = stage.tree();
    let parts = tree.all("MenuItem").map(|it| it.name.clone()).collect();
    rig.press(stage, "escape");
    parts
}

#[test]
fn the_further_parts_of_a_path_show_their_own_ids() {
    covers!(UI: "UX-027");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Edit the path");
    stage.press("ctrl-a");
    // As the server makes them, of twenty letters each.
    let [customer, order, shipment] = [
        "k3JmZp0QxR7vT2sLw9Yb",
        "a8GhNc4DfU1eK6tXo5Wi",
        "q7BvRs2MjE9yC0zHl3Pn",
    ];
    let path = format!("customers/{customer}/orders/{order}/shipments/{shipment}/parcels");
    stage.enter(&path);
    rig.press(&mut stage, "enter");
    rig.adapt(&mut stage, window(360.0, 760.0));
    let more = "6 more parts of the path";
    // Whole for those who hear them.
    let parts: Vec<&str> = path.split('/').collect();
    let whole = (1..parts.len()).map(|count| parts[..count].join("/"));
    let mut names = vec![String::from("(default)")];
    names.extend(whole.take(5));
    assert_eq!(further(&rig, &mut stage, more), names);
    // Those who see them see where each ends: the beginnings are alike.
    rig.click(&mut stage, "Button", more);
    pictures(&rig, &mut stage, "path-further-ids", true);
}

#[test]
fn every_part_of_the_path_is_reached_in_a_narrow_window_and_by_keyboard() {
    covers!(UI: "UX-027", "UX-314", "UX-312", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Edit the path");
    stage.press("ctrl-a");
    stage.enter("users/ada/orders/o-1/lines");
    rig.press(&mut stage, "enter");
    pictures(&rig, &mut stage, "path-deep", false);
    // Neither end is cut where the bar has its controls beside it.
    let mut ends = |width| {
        rig.adapt(&mut stage, window(width, 800.0));
        let database = last(&mut stage, "Button", "Database (default)").width();
        [database, stage.node("Heading", "lines").width()]
    };
    let (whole, less) = (ends(1_920.0), ends(1_280.0));
    assert!(
        whole.iter().zip(less).all(|(a, b)| (a - b).abs() < 1.0),
        "{whole:?} {less:?}"
    );
    rig.adapt(&mut stage, window(360.0, 800.0));
    assert!(has(&mut stage, "Button", "Document o-1"));
    let more = "4 more parts of the path";
    assert_eq!(
        further(&rig, &mut stage, more),
        ["(default)", "users", "users/ada", "users/ada/orders"]
    );
    // Each has the menu that it has in the bar.
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", more);
    rig.click(&mut stage, "MenuItem", "users/ada");
    pictures(&rig, &mut stage, "path-further-menu", true);
    rig.adapt(&mut stage, window(360.0, 800.0));
    rig.click(&mut stage, "MenuItem", "Peek");
    assert!(has(&mut stage, "Dialog", "Peek at ada"));
    assert_eq!(asked(&rig).len(), 1);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", more);
    rig.click(&mut stage, "MenuItem", "(default)");
    rig.click(&mut stage, "MenuItem", "Open");
    assert_eq!(tabs(&mut stage).last().unwrap(), "(default)");

    // The last part is a stop of the Tab key, with its menu and its keys.
    for width in [360.0, 800.0, 1_920.0] {
        rig.adapt(&mut stage, window(width, 800.0));
        rig.click(&mut stage, "Button", "Edit the path");
        stage.press("ctrl-a");
        stage.enter("users/ada");
        rig.press(&mut stage, "enter");
        let place = stage.walk(true);
        let place = place.iter().find(|node| node.role == "Heading");
        assert_eq!(place.map(|node| &*node.name), Some("ada"), "{width}");
        for _ in 0..200 {
            if stage
                .tree()
                .focused()
                .is_some_and(|it| it.role == "Heading")
            {
                break;
            }
            stage.press("tab");
        }
        rig.network.forget_sent();
        rig.press(&mut stage, "shift-f10");
        assert!(has(&mut stage, "Menu", "Actions for ada"), "{width}");
        rig.press(&mut stage, "escape");
        assert_eq!(focused(&mut stage), "ada", "{width}");
        rig.press(&mut stage, "shift-space");
        assert!(has(&mut stage, "Dialog", "Peek at ada"), "{width}");
        assert!(says(&mut stage, FROM_TAB));
        rig.press(&mut stage, "escape");
        assert_eq!(asked(&rig), Vec::<String>::new());
        // Back to a place of another kind.
        rig.click(&mut stage, "Button", "Edit the path");
        stage.press("ctrl-a");
        stage.enter("teams");
        rig.press(&mut stage, "enter");
    }
}

#[test]
fn cards_and_the_tree_view_are_peeked_at_too() {
    covers!(UI: "UX-312", "UX-045");
    let rig = stocked();
    let mut stage = rig.mount(window(360.0, 800.0));
    let from = first();
    rig.adapt(&mut stage, from);
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.network.forget_sent();
    alt(&rig, &mut stage, "GridCell", "berto");
    assert!(has(&mut stage, "Dialog", "Peek at berto"));
    rig.press(&mut stage, "escape");
    rig.adapt(&mut stage, window(360.0, 800.0));
    rig.click(&mut stage, "RadioButton", "Table");
    let card = {
        let tree = stage.tree();
        let card = tree.nodes.iter().find(|node| {
            node.name.starts_with("berto") && ["Row", "ListItem", "Button"].contains(&&*node.role)
        });
        card.unwrap_or_else(|| panic!("no card")).clone()
    };
    stage.click_with(card.middle(), MouseButton::Left, Modifiers::alt());
    rig.settle(&mut stage);
    let sheet = stage.node("Dialog", "Peek at berto");
    assert!(
        sheet.width() >= 359.0,
        "it is a sheet over the whole window"
    );
    assert!(sheet.height() >= 700.0);
    rig.press(&mut stage, "escape");
    assert_eq!(asked(&rig), Vec::<String>::new());
    assert_eq!(tabs(&mut stage).len(), 2);
}

#[test]
fn a_saved_query_is_peeked_at_and_runs_nothing() {
    covers!(UI: "UX-312");
    let rig = stocked();
    let mut stage = after_saves(&rig);
    dismissed(&rig, &mut stage);
    let open = tabs(&mut stage);
    rig.network.forget_sent();
    alt(&rig, &mut stage, "TreeItem", "Everyone");
    assert!(says(&mut stage, "Nothing was run."));
    assert!(has(&mut stage, "Label", "Query"));
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "TreeItem", "Everyone");
    rig.click(&mut stage, "MenuItem", "Peek");
    pictures(&rig, &mut stage, "peek-saved-query", true);
    assert_eq!(tabs(&mut stage), open);
    rig.click(&mut stage, "Button", "Open in tab");
    assert!(!is_open(&mut stage));
    assert!(says(&mut stage, "Everyone"));
    assert_eq!(asked(&rig), Vec::<String>::new());
}

#[test]
fn a_document_that_could_not_be_read_says_why_and_is_read_again() {
    covers!(UI: "UX-312", "UX-006");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    alt(&rig, &mut stage, "GridCell", "teams/blue");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "datastore.entities.get"));
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.click(&mut stage, "Button", "Try again");
    assert!(says(&mut stage, JUST_READ));
}

#[test]
fn pictures_of_a_peek() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    alt(&rig, &mut stage, "GridCell", "teams/blue");
    pictures(&rig, &mut stage, "peek-not-loaded", true);
    rig.press(&mut stage, "escape");
    alt(&rig, &mut stage, "GridCell", "ada");
    pictures(&rig, &mut stage, "peek", false);
}

#[test]
fn a_peek_speaks_and_is_walked_in_every_window() {
    covers!(UI: "UX-083", "UX-121", "UX-123");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    for cell in ["teams/blue", "ada"] {
        alt(&rig, &mut stage, "GridCell", cell);
        for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
            rig.adapt(&mut stage, setup);
            is_sound("peek", setup, &mut stage);
            if is_brief(setup) || setup.pointer == Pointer::Fine {
                is_walked("peek", setup.width, &mut stage);
            }
        }
        rig.adapt(&mut stage, window(2_400.0, 1_000.0));
        rig.press(&mut stage, "escape");
    }
}
