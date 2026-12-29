//! The columns of a result of several targets, the saved views it takes them from, a value shown
//! whole there, and where a query starts for one of its targets.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;

use crate::columns::{headers, of_header, wide};
use crate::firestore::{collection, ids, menu_of, says, select, stocked, tabs};
use crate::pictures::{first, pictures};
use crate::querying::{building, last, queries, run};
use crate::rig::Rig;
use crate::say::{assert_says, fill, has};
use crate::several::{LIVE, LOCAL, asks_where, confirm, peopled, result};

/// The names of the first columns after the one of the targets.
fn columns(stage: &mut Stage<AppView>, count: usize) -> Vec<String> {
    let all = headers(stage);
    assert_eq!(all.first().map(String::as_str), Some("Target"));
    all.into_iter().skip(1).take(count).collect()
}

fn saved_views(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Actions for the result");
    rig.click(stage, "MenuItem", "Saved views…");
}

#[test]
fn a_header_of_a_result_moves_pins_splits_and_hides_its_column() {
    covers!(UI: "UX-101", "UX-106", "UX-205");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.adapt(&mut stage, wide());
    rig.network.forget_sent();
    assert_eq!(columns(&mut stage, 4), ["ID", "active", "address", "age"]);
    of_header(&rig, &mut stage, "active", "Hide the column");
    assert_says(&mut stage, "1 column hidden");
    of_header(&rig, &mut stage, "age", "Pin to the left edge");
    of_header(
        &rig,
        &mut stage,
        "address",
        "Split into a column for each field",
    );
    assert_eq!(columns(&mut stage, 3), ["ID", "age", "address.city"]);
    pictures(&rig, &mut stage, "targets-columns", false);
    rig.adapt(&mut stage, wide());
    // The Target column stays the first, and there is nothing to do with it but choose others.
    menu_of(&rig, &mut stage, "ColumnHeader", "Target");
    assert!(!has(&mut stage, "MenuItem", "Hide the column"));
    rig.press(&mut stage, "escape");
    // The tab of the collection has the same layout, which its path has remembered.
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
    rig.click(&mut stage, "Tab", "users");
    assert_eq!(headers(&mut stage)[..3], ["ID", "age", "address.city"]);
}

#[test]
fn a_double_press_on_the_edge_of_a_header_gives_the_automatic_width_back() {
    covers!(UI: "UX-201", "UX-101");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.adapt(&mut stage, wide());
    for name in ["Target", "name"] {
        let bounds = |stage: &mut Stage<AppView>| stage.node("ColumnHeader", name).bounds.unwrap();
        let [left, top, right, bottom] = bounds(&mut stage);
        let (edge, y) = (right - 3.0, f32::midpoint(top, bottom));
        stage.drag((edge, y), (edge + 60.0, y));
        rig.settle(&mut stage);
        let dragged = bounds(&mut stage);
        assert!(
            (dragged[2] - right - 60.0).abs() < 1.0,
            "{name}: {dragged:?}"
        );
        stage.double_click_at((edge + 60.0, y));
        rig.settle(&mut stage);
        let fits = bounds(&mut stage);
        let width = fits[2] - fits[0];
        assert!((width - (right - left)).abs() < 1.0, "{name}: {fits:?}");
    }
}

#[test]
fn the_chooser_adds_and_shows_the_columns_of_a_result() {
    covers!(UI: "UX-101", "UX-200");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Columns");
    rig.click(&mut stage, "CheckBox", "address");
    let field = stage.node("TextInput", "Add a column");
    stage.click(&field);
    stage.enter("address.city");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "The column address.city is there now.");
    rig.press(&mut stage, "escape");
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("Columns"), "the focus is back");
    rig.click(&mut stage, "Button", "Columns");
    pictures(&rig, &mut stage, "targets-chooser", true);
    rig.adapt(&mut stage, wide());
    rig.press(&mut stage, "escape");
    let shown = headers(&mut stage);
    assert!(shown.contains(&"address.city".to_owned()), "{shown:?}");
    assert!(!shown.contains(&"address".to_owned()), "{shown:?}");
    // A copy of rows says what it leaves out, and has the columns as they are shown.
    select(&rig, &mut stage, "berto", Modifiers::none());
    rig.press(&mut stage, "secondary-a");
    rig.press(&mut stage, "secondary-c");
    assert_says(&mut stage, "The copy is without the 1 column");
    assert!(!stage.clipboard().unwrap().contains("$geopoint"));
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}

#[test]
fn a_result_takes_the_columns_of_a_saved_view_and_opens_with_the_default_one() {
    covers!(UI: "UX-213", "UX-101");
    let rig = peopled();
    let mut stage = result(&rig);
    of_header(&rig, &mut stage, "active", "Hide the column");
    saved_views(&rig, &mut stage);
    fill(&rig, &mut stage, "Save this view as", "Without active");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "The view was saved.");
    assert_says(&mut stage, "takes the columns of a view");
    rig.click(
        &mut stage,
        "Button",
        "Open this collection path with Without active",
    );
    pictures(&rig, &mut stage, "targets-views", false);
    rig.adapt(&mut stage, first());
    rig.press(&mut stage, "escape");
    assert_says(&mut stage, "Saved view: Without active");
    // What the pattern has remembered is changed there, and not in the tab with the view.
    rig.click(&mut stage, "Tab", "users");
    of_header(&rig, &mut stage, "address", "Hide the column");
    rig.click(&mut stage, "Tab", "users, several targets");
    assert_eq!(columns(&mut stage, 3), ["ID", "address", "age"]);
    // Another run of the same path opens with the view that has the star.
    rig.click(&mut stage, "Tab", "users");
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    assert_says(&mut stage, "Saved view: Without active");
    saved_views(&rig, &mut stage);
    rig.click(&mut stage, "Button", "No saved view");
    rig.press(&mut stage, "escape");
    assert!(!says(&mut stage, "Saved view: "));
}

#[test]
fn a_result_of_several_paths_has_columns_of_its_own_and_no_view() {
    covers!(UI: "UX-101", "UX-213");
    let rig = peopled();
    let mut stage = building(&rig);
    asks_where(&rig, &mut stage);
    fill(&rig, &mut stage, "Another collection", "orders");
    rig.press(&mut stage, "enter");
    confirm(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Columns");
    assert_says(&mut stage, "its targets are of several collection paths");
    rig.click(&mut stage, "CheckBox", "address");
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Actions for the result");
    assert!(last(&mut stage, "MenuItem", "Saved views…").disabled);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Tab", "users");
    assert_eq!(headers(&mut stage)[..3], ["ID", "active", "address"]);
}

#[test]
fn a_value_of_a_result_is_shown_whole_with_its_document() {
    covers!(UI: "UX-107");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.network.forget_sent();
    let cell = stage.tree().starting("GridCell", "{city:");
    let bounds = cell.bounds.unwrap();
    // The mark that ends the value, at the right edge of its cell.
    stage.click_at((bounds[2] - 12.0, f32::midpoint(bounds[1], bounds[3])));
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", "address of berto"));
    pictures(&rig, &mut stage, "targets-expanded", true);
    rig.adapt(&mut stage, first());
    rig.press(&mut stage, "secondary-c");
    assert!(stage.clipboard().unwrap().contains("city"));
    rig.press(&mut stage, "escape");
    assert_eq!(stage.tree().all("Dialog").count(), 0);
    menu_of(&rig, &mut stage, "GridCell", "zoe");
    rig.click(&mut stage, "MenuItem", "Expand value");
    assert!(has(&mut stage, "Dialog", "ID of zoe"));
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}

#[test]
fn a_query_starts_after_a_document_of_one_target_in_a_tab_of_its_own() {
    covers!(UI: "FS-207");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.network.forget_sent();
    menu_of(&rig, &mut stage, "GridCell", "zoe");
    pictures(&rig, &mut stage, "targets-row-menu", true);
    rig.adapt(&mut stage, first());
    let note = format!("in a tab of {LOCAL} / users");
    assert_says(&mut stage, &note);
    rig.click(&mut stage, "MenuItem", "Start after this document");
    assert_eq!(tabs(&mut stage).len(), 4);
    assert_eq!(queries(&rig), 0, "it is run by the user");
    assert_says(&mut stage, "On this machine");
    run(&rig, &mut stage);
    // `ada` is ninety there, and `zoe` forty-four.
    assert_eq!(ids(&mut stage), ["ada"]);
}

#[test]
fn a_result_scrolls_back_once_it_is_loaded_again() {
    covers!(UI: "UX-308");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.click(&mut stage, "Button", "Query");
    asks_where(&rig, &mut stage);
    confirm(&rig, &mut stage);
    let shown = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let cells = tree.all("GridCell").map(|cell| cell.name.clone());
        let ids = cells.filter(|name| name.len() == 4 && name.starts_with("00"));
        ids.collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut stage)[0], "0000");
    let at = stage.node("Grid", "Documents of all targets").middle();
    stage.scroll(at, (0.0, -400.0));
    let there = shown(&mut stage);
    assert_ne!(there[0], "0000");
    assert_eq!(ids(&mut stage)[0], format!("{LIVE} / orders"));
    rig.press(&mut stage, "secondary-w");
    rig.press(&mut stage, "secondary-shift-t");
    assert_says(&mut stage, "Not loaded");
    rig.click(&mut stage, "Button", "Load");
    assert_eq!(shown(&mut stage), there);
}
