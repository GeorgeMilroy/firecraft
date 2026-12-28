//! Find in the panels (UX-108): it goes through all that is loaded in the panel in use, whichever
//! way that shows it, and says which panel it is.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use serde_json::json;

use crate::below::{deep, on};
use crate::columns::of_header;
use crate::finding::{current, find, position};
use crate::firestore::DEFAULT;
use crate::panel_views::{along, cells_in, in_text, shows};
use crate::panels::{choose, drawn, heads, in_use};
use crate::rig::Rig;
use crate::say::{assert_says, fill, has, says};
use crate::shell::{is_sound, is_walked, windows};

/// Makes the panel use the line that starts with `name`.
fn uses(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    choose(rig, stage, name);
}

#[test]
fn the_lines_of_a_list_are_stepped_through_without_a_read() {
    covers!(UI: "UX-108");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::List);
    uses(&rig, &mut stage, "o-02");
    let before = rig.network.sent().len();
    let path = heads(&mut stage);
    find(&rig, &mut stage, "o-0");
    assert_says(&mut stage, "Searches what is loaded in the panel orders");
    assert_eq!(position(&mut stage), "1 of 9");
    rig.press(&mut stage, "enter enter");
    assert_eq!(position(&mut stage), "3 of 9");
    assert_eq!(current(&mut stage, "GridCell"), ["o-03"]);
    // It chooses nothing, and Escape leaves the focus on the match.
    assert_eq!(heads(&mut stage), path);
    rig.press(&mut stage, "escape");
    assert_eq!(stage.tree().all("Search").count(), 0);
    assert_eq!(in_use(&mut stage), "orders");
    assert_eq!(stage.tree().focused().unwrap().name, "o-03");
    assert_eq!(rig.network.sent().len(), before);
}

#[test]
fn a_match_stays_the_active_line_of_a_list_that_was_not_gone_to_before() {
    covers!(UI: "UX-108");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::List);
    on(&rig, &mut stage, "orders", "right");
    assert_eq!(in_use(&mut stage), "orders");
    find(&rig, &mut stage, "o-0");
    rig.press(&mut stage, "enter enter");
    rig.click(&mut stage, "Button", "Load more: orders");
    assert_eq!(position(&mut stage), "3 of 9");
    rig.click(&mut stage, "Button", "Close Find");
    assert_eq!(stage.tree().focused().unwrap().name, "o-03");
}

#[test]
fn the_name_and_the_value_of_a_line_are_searched() {
    covers!(UI: "UX-108");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::List);
    uses(&rig, &mut stage, "name: ");
    find(&rig, &mut stage, "ada ex");
    assert_eq!(position(&mut stage), "1 of 1");
    assert!(current(&mut stage, "GridCell")[0].starts_with("name: "));
    fill(&rig, &mut stage, "Find", "tags");
    assert_eq!(position(&mut stage), "1 of 1");
}

#[test]
fn the_panel_that_is_gone_to_is_the_one_that_is_searched() {
    covers!(UI: "UX-108");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    uses(&rig, &mut stage, "o-02");
    find(&rig, &mut stage, "o-1");
    assert_eq!(position(&mut stage), "1 of 1");
    assert_eq!(current(&mut stage, "GridCell"), ["o-10"]);
    uses(&rig, &mut stage, "age: ");
    assert_says(&mut stage, "Searches what is loaded in the panel ada");
    assert_eq!(position(&mut stage), "No matches");
    assert!(current(&mut stage, "GridCell").is_empty());
    fill(&rig, &mut stage, "Find", "ada");
    // As a tree it is searched as one.
    shows(&rig, &mut stage, 1, PanelView::Tree);
    assert_says(&mut stage, "Searches what is loaded in the panel ada");
    assert_eq!(position(&mut stage), "1 of 1");
}

#[test]
fn the_cells_of_a_table_are_searched_and_what_is_not_is_said() {
    covers!(UI: "UX-108", "UX-101", "SEC-061");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let held = json!({"x": {"heldType": 1}});
        firestore.put(DEFAULT, "users/ada/orders/z-held", held);
    });
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    uses(&rig, &mut stage, "o-02");
    find(&rig, &mut stage, "10");
    // The ID and the total of the same document.
    assert_eq!(position(&mut stage), "1 of 2");
    assert!(!says(&mut stage, "cannot be read"));
    of_header(&rig, &mut stage, "total", "Hide the column");
    assert_eq!(position(&mut stage), "1 of 1");
    assert_says(&mut stage, "hidden");
    rig.click(&mut stage, "Button", "Load more: orders");
    assert_says(&mut stage, "cannot be read");
}

#[test]
fn a_match_in_a_closed_node_of_a_panel_opens_it() {
    covers!(UI: "UX-108", "UX-110");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::Tree);
    on(&rig, &mut stage, "age", "up");
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 1");
    let found = current(&mut stage, "GridCell");
    assert!(found.len() == 1 && found[0].contains("Lisbon"), "{found:?}");
    let shown = cells_in(&mut stage, "Tree of ada");
    assert!(shown.iter().any(|cell| cell == "city"));
    // In the tree of a value, only what that holds is searched.
    rig.press(&mut stage, "escape");
    shows(&rig, &mut stage, 1, PanelView::List);
    choose(&rig, &mut stage, "address: ");
    shows(&rig, &mut stage, 2, PanelView::Tree);
    on(&rig, &mut stage, "city", "up");
    find(&rig, &mut stage, "ada");
    assert_eq!(position(&mut stage), "No matches");
    fill(&rig, &mut stage, "Find", "lisbon");
    assert_eq!(position(&mut stage), "1 of 1");
    // That opens nothing in the tree of the document, which shows the same map.
    rig.press(&mut stage, "escape");
    shows(&rig, &mut stage, 1, PanelView::Tree);
    on(&rig, &mut stage, "address", "left");
    assert!(
        !cells_in(&mut stage, "Tree of ada")
            .iter()
            .any(|it| it == "city")
    );
    on(&rig, &mut stage, "city", "up");
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 1");
    assert!(
        !cells_in(&mut stage, "Tree of ada")
            .iter()
            .any(|it| it == "city")
    );
}

#[test]
fn a_match_in_a_folded_text_of_a_panel_unfolds_it() {
    covers!(UI: "UX-108", "UX-111");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::Json);
    let line = cells_in(&mut stage, "JSON of ada").remove(1);
    in_text(&rig, &mut stage, &line, "Fold all");
    let folded = cells_in(&mut stage, "JSON of ada").len();
    find(&rig, &mut stage, "lisbon");
    assert_eq!(position(&mut stage), "1 of 1");
    let found = current(&mut stage, "GridCell");
    assert!(found.len() == 1 && found[0].contains("Lisbon"), "{found:?}");
    assert!(cells_in(&mut stage, "JSON of ada").len() > folded);
}

#[test]
fn what_the_filter_of_a_panel_leaves_out_is_not_found() {
    covers!(UI: "UX-108", "FS-053");
    let rig = deep();
    for view in [
        PanelView::List,
        PanelView::Table,
        PanelView::Tree,
        PanelView::Json,
    ] {
        let mut stage = along(&rig, &["ada", "orders"], view);
        fill(&rig, &mut stage, "Filter orders", "o-1");
        find(&rig, &mut stage, "o-0");
        assert_eq!(position(&mut stage), "No matches", "{view:?}");
        fill(&rig, &mut stage, "Find", "o-1");
        assert_ne!(position(&mut stage), "No matches", "{view:?}");
    }
}

#[test]
fn find_in_the_panels_is_spoken_and_walked_at_every_width() {
    covers!(UI: "UX-044", "UX-121", "UX-046");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::List);
    uses(&rig, &mut stage, "o-02");
    find(&rig, &mut stage, "o-0");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("panels-find", setup, &mut stage);
        is_walked("panels-find", setup.width, &mut stage);
    }
    let mut stage = along(&rig, &["ada", "orders"], PanelView::List);
    uses(&rig, &mut stage, "o-02");
    find(&rig, &mut stage, "o-0");
    drawn(&rig, &mut stage, "panels-find");
    assert!(has(&mut stage, "Button", "Next match"));
}

#[test]
fn a_panel_without_lines_has_the_focus_when_find_closes_over_it() {
    covers!(UI: "UX-108", "UX-121");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::List);
    uses(&rig, &mut stage, "o-02");
    find(&rig, &mut stage, "o-0");
    fill(&rig, &mut stage, "Filter orders", "nothing");
    fill(&rig, &mut stage, "Find", "o");
    rig.press(&mut stage, "escape");
    assert_eq!(stage.tree().all("Search").count(), 0);
    assert_eq!(in_use(&mut stage), "orders");
}
