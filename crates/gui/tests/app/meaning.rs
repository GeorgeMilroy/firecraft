//! What stays selected in the views of a collection, and what ends the selection.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};

use crate::changing::select_to;
use crate::editing::select;
use crate::firestore::{collection, menu_of, stocked};
use crate::querying::run;
use crate::rig::{Rig, window};

/// Shows the rows in `view`, or as cards.
fn show(rig: &Rig, stage: &mut Stage<AppView>, view: &str) {
    let width = if view == "Cards" { 400.0 } else { 1_280.0 };
    rig.adapt(stage, window(width, 1_600.0));
    rig.settle(stage);
    let view = if view == "Cards" { "Table" } else { view };
    rig.click(stage, "RadioButton", view);
}

/// Points at the document `id` in `view`.
fn point(rig: &Rig, stage: &mut Stage<AppView>, view: &str, id: &str) {
    match view {
        // A click opens it; the menu, once closed, leaves the card the active one.
        "Cards" => {
            menu_of(rig, stage, "ListItem", id);
            rig.press(stage, "escape");
        }
        "JSON" => select(rig, stage, &format!("  \"{id}\": {{")),
        _ => select(rig, stage, id),
    }
}

fn users(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(rig, &mut stage, "users");
    stage
}

#[test]
fn a_refresh_and_a_run_end_the_selection_in_every_view() {
    covers!(UI: "UX-207");
    for again in ["Refresh", "Run"] {
        for view in ["Table", "Tree", "JSON"] {
            let rig = stocked();
            let mut stage = users(&rig);
            show(&rig, &mut stage, view);
            if again == "Run" {
                rig.click(&mut stage, "Button", "Query");
            }
            point(&rig, &mut stage, view, "berto");
            rig.press(&mut stage, "shift-down");
            assert_eq!(selected(&mut stage).len(), 2, "{view}");
            if again == "Run" {
                run(&rig, &mut stage);
            } else {
                rig.click(&mut stage, "Button", again);
            }
            assert_eq!(selected(&mut stage).len(), 0, "{again}, {view}");
        }
    }
    // The tab of a document, and one that is not in front while it is read again.
    let rig = stocked();
    let mut stage = users(&rig);
    show(&rig, &mut stage, "Tree");
    select_to(&rig, &mut stage, "berto", "dana");
    show(&rig, &mut stage, "Table");
    rig.click(&mut stage, "Button", "Refresh");
    show(&rig, &mut stage, "Tree");
    assert_eq!(selected(&mut stage).len(), 0);
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "enter");
    select_to(&rig, &mut stage, "age", "name");
    assert!(selected(&mut stage).len() > 1);
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(selected(&mut stage).len(), 0);
}

/// The rows that are shown as selected.
fn selected(stage: &mut Stage<AppView>) -> Vec<Node> {
    let tree = stage.tree();
    let rows = tree.all("Row").filter(|row| row.selected == Some(true));
    rows.cloned().collect()
}

#[test]
fn a_selected_text_stays_whole_when_it_is_folded_and_when_a_page_comes() {
    covers!(UI: "UX-105", "UX-111", "UX-207");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 5_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "JSON");
    point(&rig, &mut stage, "JSON", "ada");
    rig.press(&mut stage, "secondary-a secondary-c");
    let whole = stage.clipboard().unwrap();
    assert!(whole.starts_with("{\n") && whole.ends_with("\n}"));
    for keys in ["left", "right"] {
        rig.press(&mut stage, keys);
        rig.press(&mut stage, "secondary-c");
        assert_eq!(stage.clipboard().unwrap(), whole, "{keys}");
    }
    // Folded as a whole and opened again.
    for button in ["Fold all", "Unfold all"] {
        rig.click(&mut stage, "Button", button);
        assert!(!selected(&mut stage).is_empty());
    }
    let row = stage.tree().starting("GridCell", "  \"ada\"");
    menu_of(&rig, &mut stage, "GridCell", &row.name);
    rig.press(&mut stage, "escape secondary-c");
    assert_eq!(stage.clipboard().unwrap(), whole);

    collection_again(&rig, &mut stage);
    point(&rig, &mut stage, "JSON", "0000");
    rig.press(&mut stage, "secondary-a");
    rig.click(&mut stage, "Button", "Load more");
    let line = stage.tree().starting("GridCell", "  \"0001\"");
    menu_of(&rig, &mut stage, "GridCell", &line.name);
    rig.press(&mut stage, "escape secondary-c");
    let text = stage.clipboard().unwrap();
    assert!(text.starts_with("{\n") && text.contains("\"0049\"") && !text.contains("\"0050\""));
}

/// The orders as JSON.
fn collection_again(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "TreeItem", "orders");
    rig.click(stage, "RadioButton", "JSON");
}

#[test]
fn a_selected_tree_stays_selected_when_a_node_is_folded_and_opened_again() {
    covers!(UI: "UX-105", "UX-110", "UX-207");
    let rig = stocked();
    let mut stage = users(&rig);
    show(&rig, &mut stage, "Tree");
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right secondary-a");
    let names = |stage: &mut Stage<AppView>| -> Vec<String> {
        selected(stage).into_iter().map(|row| row.name).collect()
    };
    let all = names(&mut stage);
    assert!(all.len() > 7);
    rig.press(&mut stage, "left");
    assert_eq!(names(&mut stage).len(), 7);
    rig.press(&mut stage, "right");
    assert_eq!(names(&mut stage), all);
    // What the user selects next is all there is.
    rig.press(&mut stage, "left");
    select(&rig, &mut stage, "berto");
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right");
    assert_eq!(names(&mut stage), ["ada"]);
}
