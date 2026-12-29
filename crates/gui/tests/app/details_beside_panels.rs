//! The details beside the panels (UX-002, FS-027): one place for the tab, which follows the panel in
//! use, names the path of the document, and reads nothing. What is typed there stays with its
//! document.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use serde_json::json;

use crate::across_in_panels::add;
use crate::below::{deep, on};
use crate::changing::act;
use crate::editing::{held, is_unsaved, others_set, part, select, types};
use crate::firestore::{DEFAULT, menu_of, tabs};
use crate::inspecting::drawn;
use crate::meaning::peeks;
use crate::panel_views::{along, shows, wide};
use crate::panels::{choose, heads, in_use, panels};
use crate::querying::{building, run};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::{is_sound, is_walked};

const EDGE: &str = "Width of the details";

/// The document whose details are shown, by its path.
fn shown(stage: &mut Stage<AppView>) -> Option<String> {
    let tree = stage.tree();
    let mut details = tree.all("Complementary");
    details
        .find(|it| it.name.contains('/'))
        .map(|it| it.name.clone())
}

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

/// Users as a table, ada, and her orders as a table, with the details open.
fn both(rig: &Rig) -> Stage<AppView> {
    let mut stage = along(rig, &["ada", "orders"], PanelView::Table);
    shows(rig, &mut stage, 0, PanelView::Table);
    rig.click(&mut stage, "Button", "Details");
    rig.network.forget_sent();
    stage
}

#[test]
fn they_are_of_the_current_document_of_the_panel_in_use() {
    covers!(UI: "FS-027", "UX-214", "UX-002");
    let rig = deep();
    let mut stage = both(&rig);
    assert!(has(&mut stage, "Splitter", EDGE));
    assert_eq!(shown(&mut stage), None);
    assert_says(
        &mut stage,
        "Select a document in the panel users to see its fields here.",
    );
    select(&rig, &mut stage, "o-03");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));
    select(&rig, &mut stage, "berto");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/berto"));
    assert_says(&mut stage, "Berto Example");
    // Each panel keeps its own.
    rig.click(&mut stage, "SearchInput", "Filter orders");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));
    // The panel of a document has that one, whichever of its lines is the active one.
    rig.click(&mut stage, "SearchInput", "Filter ada");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada"));
    assert_eq!(sent(&rig), 0, "nothing is read for them");
    // Their other sections are of the same document.
    let json = stage.tree();
    let json = json.all("RadioButton").filter(|it| it.name == "JSON");
    let json = json.last().unwrap().clone();
    stage.click(&json);
    rig.settle(&mut stage);
    assert_says(&mut stage, "\"$timestamp\"");
    select(&rig, &mut stage, "o-02");
    assert_says(&mut stage, "\"$double\": 2");
    assert!(!says(&mut stage, "\"$timestamp\""));
    assert_eq!(sent(&rig), 0);
    // Any line of the panel of a document leaves them of that one.
    choose(&rig, &mut stage, "address");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada"));
}

#[test]
fn the_panel_in_use_stays_in_view_when_they_open() {
    covers!(UI: "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    rig.adapt(&mut stage, window(1_280.0, 900.0));
    select(&rig, &mut stage, "o-03");
    rig.press(&mut stage, "secondary-i");
    let end = |stage: &mut Stage<AppView>, name: &str| {
        let tree = stage.tree();
        tree.starting("Splitter", name).bounds.unwrap()
    };
    let panel = end(&mut stage, "Width of the panel orders");
    let details = end(&mut stage, EDGE);
    assert!(panel[2] <= details[2], "{panel:?} is behind {details:?}");
}

#[test]
fn the_panel_in_use_stays_in_view_when_there_is_less_room() {
    covers!(UI: "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders", "o-03"], PanelView::List);
    let edge = stage.node("Splitter", "Width of the panel users");
    stage.click(&edge);
    rig.press(&mut stage, "end");
    choose(&rig, &mut stage, "o-03");
    // The end of the panel in use, when there is an edge that can be seen.
    let end = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let edge = tree.starting("Splitter", "Width of the panel orders");
        edge.bounds.unwrap()[2]
    };
    let mut before = end(&mut stage);
    for width in [1_100.0, 1_040.0, 900.0] {
        rig.adapt(&mut stage, window(width, 900.0));
        rig.settle(&mut stage);
        let now = end(&mut stage);
        assert!(now <= width + 4.0, "{now} of {width}");
        assert!(now <= before, "{now} was {before}");
        before = now;
    }
    // Also from one panel at a time, before which all of them had room.
    rig.adapt(&mut stage, wide());
    stage.scroll((700.0, 500.0), (4_000.0, 0.0));
    rig.settle(&mut stage);
    rig.adapt(&mut stage, window(360.0, 900.0));
    rig.settle(&mut stage);
    assert_eq!(heads(&mut stage), ["orders"]);
    rig.adapt(&mut stage, window(900.0, 900.0));
    rig.settle(&mut stage);
    assert!(end(&mut stage) <= 904.0);
}

#[test]
fn the_panel_in_use_stays_in_view_when_the_zoom_takes_room() {
    covers!(UI: "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    // It fits as it is, and no longer from the first step of the zoom on.
    rig.adapt(&mut stage, window(800.0, 900.0));
    select(&rig, &mut stage, "o-03");
    let edges = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        ["users", "orders"].map(|name| {
            let edge = tree.starting("Splitter", &format!("Width of the panel {name}"));
            edge.bounds.unwrap()[2]
        })
    };
    let [mut first, last] = edges(&mut stage);
    assert!((700.0..=801.0).contains(&last), "{last}");
    // With one more there is room for one panel only.
    for step in 1..=2 {
        rig.press(&mut stage, "secondary-=");
        rig.settle(&mut stage);
        let [users, orders] = edges(&mut stage);
        // Half of the handle lies over the edge.
        assert!((780.0..=808.0).contains(&orders), "{step}: {orders}");
        assert!(users < first, "{step}: {users}, they were scrolled");
        first = users;
    }
}

#[test]
fn the_panel_in_use_does_not_go_behind_them_in_a_narrower_window() {
    covers!(UI: "UX-214", "UX-041");
    let rig = deep();
    let mut stage = both(&rig);
    select(&rig, &mut stage, "o-03");
    for width in [1_600.0, 1_280.0, 1_000.0, 800.0] {
        rig.adapt(&mut stage, window(width, 900.0));
        rig.settle(&mut stage);
        let tree = stage.tree();
        let panel = tree.starting("Splitter", "Width of the panel orders");
        let details = tree.starting("Splitter", EDGE);
        let [panel, details] = [panel, details].map(|it| it.bounds.unwrap());
        assert!(panel[2] <= details[2], "{width}: {panel:?}, {details:?}");
    }
}

#[test]
fn a_panel_in_use_that_was_scrolled_away_stays_away() {
    covers!(UI: "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders", "o-03"], PanelView::List);
    rig.adapt(&mut stage, window(1_000.0, 900.0));
    rig.settle(&mut stage);
    let first = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let edge = tree.starting("Splitter", "Width of the panel users");
        edge.bounds.unwrap()[2]
    };
    // The last one is in use, and the first one is looked at.
    rig.click(&mut stage, "SearchInput", "Filter o-03");
    let last = first(&mut stage);
    stage.scroll((700.0, 500.0), (4_000.0, 0.0));
    rig.settle(&mut stage);
    let there = first(&mut stage);
    assert!(there > last + 20.0, "it was scrolled");
    rig.adapt(&mut stage, window(940.0, 900.0));
    rig.settle(&mut stage);
    assert!((first(&mut stage) - there).abs() < 2.0);
}

#[test]
fn a_tree_a_list_and_a_text_have_a_current_document_too() {
    covers!(UI: "FS-027", "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    rig.click(&mut stage, "Button", "Details");
    choose(&rig, &mut stage, "berto");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/berto"));
    shows(&rig, &mut stage, 0, PanelView::Tree);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "Collections", "enter");
    on(&rig, &mut stage, "orders", "right");
    select(&rig, &mut stage, "o-02");
    // The row that is marked is of a document below that of the panel.
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-02"));
    shows(&rig, &mut stage, 0, PanelView::Json);
    let tree = stage.tree();
    let line = tree.all("GridCell");
    let mut line = line.filter(|it| it.name.contains("Berto Example"));
    let line = line.next().expect("the text holds the name").clone();
    stage.click(&line);
    rig.settle(&mut stage);
    assert_eq!(shown(&mut stage).as_deref(), Some("users/berto"));
}

#[test]
fn a_document_that_went_is_said_to_be_gone() {
    covers!(UI: "FS-027");
    let rig = deep();
    let mut stage = both(&rig);
    select(&rig, &mut stage, "o-03");
    act(&rig, &mut stage, "o-03", "Delete the document…");
    stage.enter(crate::rig::PROJECT);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, "users/ada/orders/o-03").is_none());
    assert_eq!(shown(&mut stage), None);
    assert_says(
        &mut stage,
        "The document users/ada/orders/o-03 is gone. It was deleted since it was read.",
    );
    // Once that is undone they are there again.
    rig.click(&mut stage, "Button", "Undo");
    rig.settle(&mut stage);
    assert!(held(&rig, "users/ada/orders/o-03").is_some());
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));
}

#[test]
fn a_path_without_a_document_has_no_details() {
    covers!(UI: "FS-027");
    let rig = deep();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/zoe/orders/o-1", json!({}));
    });
    let mut stage = panels(&rig, wide());
    rig.click(&mut stage, "Button", "Actions for users");
    let shows_them = "Show paths without documents in users";
    rig.click(&mut stage, "MenuItem", shows_them);
    rig.click(&mut stage, "Button", "Details");
    choose(&rig, &mut stage, "zoe");
    assert_eq!(shown(&mut stage), None);
    assert_says(&mut stage, "There is no document at users/zoe.");
    assert!(!has(&mut stage, "Button", "Edit"));
}

#[test]
fn what_is_typed_stays_with_its_document_when_another_panel_is_used() {
    covers!(UI: "UX-365");
    let rig = deep();
    // Another document of the same ID, which must stay as it is.
    let other = json!({"total": {"doubleValue": 100.0}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/o-03", other.clone()));
    let mut stage = both(&rig);
    select(&rig, &mut stage, "o-03");
    if shown(&mut stage).as_deref() == Some("users/o-03") {
        let cells = stage.tree();
        let cell = cells.all("GridCell").filter(|it| it.name == "o-03");
        let cell = cell.last().unwrap().clone();
        stage.click(&cell);
        rig.settle(&mut stage);
    }
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));
    rig.click(&mut stage, "Button", "Edit");
    assert_says(&mut stage, "Editing o-03");
    assert_says(&mut stage, "users/ada/orders/o-03");
    types(&rig, &mut stage, "total", "Value", "7.5");
    assert!(is_unsaved(&mut stage, "users"));
    // The edit is of the document at that path, and not of the other one.
    select(&rig, &mut stage, "o-03");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/o-03"));
    assert!(!says(&mut stage, "Editing o-03"));
    // Another panel, another document: what was typed is not shown for it, and not lost.
    select(&rig, &mut stage, "berto");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/berto"));
    assert_says(&mut stage, "changes that are not saved is not shown now");
    assert!(is_unsaved(&mut stage, "users"));
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save o-03?"), "nor saved");
    assert_eq!(rig.network.commits(), 0);
    rig.click(&mut stage, "Button", "Go on editing o-03");
    let field = part(&mut stage, "total", "TextInput", "Value");
    assert_eq!(field.value, "7.5");
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    assert_eq!(tabs(&mut stage), ["Shop, live", "users"]);
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(rig.network.commits(), 1);
    let total = |path: &str| held(&rig, path).unwrap()["total"]["doubleValue"].as_f64();
    assert_eq!(total("users/ada/orders/o-03"), Some(7.5));
    assert_eq!(total("users/o-03"), Some(100.0));
    assert!(!is_unsaved(&mut stage, "users"));
}

#[test]
fn a_path_that_ends_leaves_what_was_typed_to_go_on_with() {
    covers!(UI: "UX-365");
    let rig = deep();
    let mut stage = both(&rig);
    select(&rig, &mut stage, "o-03");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "total", "Value", "7.5");
    // No panel shows the orders any more.
    shows(&rig, &mut stage, 0, PanelView::List);
    choose(&rig, &mut stage, "berto");
    assert_eq!(heads(&mut stage), ["users", "berto"]);
    assert!(is_unsaved(&mut stage, "users"));
    rig.press(&mut stage, "ctrl-w");
    assert!(has(
        &mut stage,
        "Dialog",
        "Leave changes that are not saved?"
    ));
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Go on editing o-03");
    let field = part(&mut stage, "total", "TextInput", "Value");
    assert_eq!(field.value, "7.5");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn what_others_wrote_is_not_overwritten_from_beside_the_panels() {
    covers!(UI: "FS-088");
    let rig = deep();
    let mut stage = both(&rig);
    select(&rig, &mut stage, "o-03");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "total", "Value", "7.5");
    let theirs = json!({"total": {"doubleValue": 50.0}});
    others_set(&rig, "users/ada/orders/o-03", &theirs);
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(held(&rig, "users/ada/orders/o-03"), Some(theirs));
    assert!(is_unsaved(&mut stage, "users"));
}

#[test]
fn they_open_and_close_with_the_keyboard_and_the_panel_has_the_focus_again() {
    covers!(UI: "UX-002", "UX-121");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    select(&rig, &mut stage, "o-03");
    rig.press(&mut stage, "secondary-i");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    // A second quick press would be of the same one.
    stage.advance(Duration::from_millis(700));
    rig.click(&mut stage, "Button", "Close the details");
    assert_eq!(shown(&mut stage), None);
    assert!(!has(&mut stage, "Splitter", EDGE));
    assert_eq!(in_use(&mut stage), "orders");
    rig.press(&mut stage, "secondary-i");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));

    // In a window with drawers they stand beside the panels as well.
    rig.adapt(&mut stage, window(800.0, 900.0));
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));
    // Where one region is shown at a time they are a page: the document in its tab.
    rig.adapt(&mut stage, window(360.0, 800.0));
    assert_eq!(shown(&mut stage), None);
    assert!(!has(&mut stage, "Splitter", EDGE));
    let count = tabs(&mut stage).len();
    rig.press(&mut stage, "secondary-i");
    assert!(has(&mut stage, "Button", "Edit"), "{:?}", tabs(&mut stage));
    assert_says(&mut stage, "o-03");
    // It takes the place of the collection, and has no tab of its own.
    assert_eq!(tabs(&mut stage).len(), count);
}

#[test]
fn a_document_that_was_read_in_part_is_called_so() {
    covers!(UI: "FS-045", "UX-120");
    let rig = deep();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    stage.enter("name");
    rig.settle(&mut stage);
    run(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", "Panels");
    choose(&rig, &mut stage, "ada");
    rig.press(&mut stage, "secondary-i");
    // The panel of the document reads all of it, the one of the query only what was asked for.
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada (partial)"));
    assert_says(&mut stage, "ada (partial)");
    // The path that can be seen has no mark: it is the path.
    assert!(has(&mut stage, "Label", "users/ada"));
}

#[test]
fn closing_them_gives_the_focus_to_a_panel_without_a_line_too() {
    covers!(UI: "UX-121");
    let rig = deep();
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/aaa", json!({})));
    let mut stage = along(&rig, &["aaa"], PanelView::List);
    rig.click(&mut stage, "Button", "Details");
    stage.change(|view, window, cx| view.use_in_panels(1, window, cx));
    assert_eq!(shown(&mut stage).as_deref(), Some("users/aaa"));
    rig.click(&mut stage, "Button", "Close the details");
    assert_eq!(in_use(&mut stage), "aaa");
}

#[test]
fn a_row_that_is_edited_from_its_menu_is_edited_beside_the_panels() {
    covers!(UI: "FS-081", "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    rig.click(&mut stage, "MenuItem", "Edit the document");
    assert_says(&mut stage, "Editing o-02");
    assert_eq!(tabs(&mut stage), ["Shop, live", "users"]);
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    let field = part(&mut stage, "total", "TextInput", "Value");
    assert_eq!(field.value, "2");
}

#[test]
fn of_several_the_one_with_its_details_is_peeked_at() {
    covers!(UI: "UX-312", "UX-214");
    let rig = deep();
    let mut stage = both(&rig);
    select(&rig, &mut stage, "o-02");
    for id in ["o-03", "o-04", "o-04"] {
        add(&rig, &mut stage, id);
    }
    // The row that was taken out again is the active one, and not among the two.
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada/orders/o-03"));
    let offers = peeks(&rig, &mut stage);
    assert_eq!(offers.len(), 1, "{offers:?}");
    assert!(offers[0].0.contains("o-03"), "{offers:?}");
}

#[test]
fn find_searches_the_details_that_have_the_focus() {
    covers!(UI: "UX-108");
    let rig = deep();
    let mut stage = both(&rig);
    select(&rig, &mut stage, "berto");
    let filter = stage.node("SearchInput", "Filter fields and values");
    stage.click(&filter);
    rig.press(&mut stage, "secondary-f");
    stage.enter("Berto Example");
    rig.settle(&mut stage);
    assert_says(&mut stage, "Searches the fields in the details");
}

#[test]
fn they_are_open_again_after_a_restart_with_what_a_list_has_chosen() {
    covers!(UI: "UX-024", "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::List);
    rig.click(&mut stage, "Button", "Details");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada"));
    drop(stage);
    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    again.network.firestore(crate::firestore::shop);
    let mut stage = again.mount(wide());
    again.settle(&mut stage);
    again.click(&mut stage, "Button", "Load");
    assert_eq!(shown(&mut stage).as_deref(), Some("users/ada"));
}

#[test]
fn they_speak_and_are_walked_and_pictured() {
    covers!(UI: "UX-044", "UX-121", "UX-046");
    let rig = deep();
    let mut stage = both(&rig);
    // Each panel that the walk brings into use has a current document, without a link of its own.
    select(&rig, &mut stage, "ghost");
    select(&rig, &mut stage, "o-03");
    for width in [800.0, 1_280.0, 1_920.0] {
        let setup = window(width, 900.0);
        rig.adapt(&mut stage, setup);
        is_sound("details beside panels", setup, &mut stage);
        is_walked("details beside panels", width, &mut stage);
    }
    select(&rig, &mut stage, "o-03");
    drawn(&rig, &mut stage, "panels-details");
    rig.adapt(&mut stage, wide());
    rig.click(&mut stage, "Button", "Edit");
    drawn(&rig, &mut stage, "panels-details-edit");
}
