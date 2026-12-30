//! The areas of the window that a key leads through (UX-390): in their order and round, each with
//! the focus where it was, and none under what lies over the window.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::app::front::firestore::collection::PanelView;

use crate::below::deep;
use crate::cells::open;
use crate::editing::{is_unsaved, part, select};
use crate::firestore::{collection, menu_of, stocked, tabs};
use crate::panel_views::{along, shows};
use crate::panels::{heads, in_use};
use crate::pictures::first;
use crate::pressing::in_a_browser;
use crate::querying::building;
use crate::rig::{Rig, window};
use crate::say::{has, says};
use crate::several::{peopled, result};

/// Each area as the tree has it. One that lies in another comes before that.
const AREAS: [(&str, &str, &str); 9] = [
    ("Navigation", "Navigator", "navigator"),
    ("Group", "Tab bar", "tabs"),
    ("Toolbar", "Path and view", "toolbar"),
    ("Toolbar", "Query and targets", "toolbar"),
    ("Group", "Query history", "query"),
    ("Form", "Query", "query"),
    ("Group", "Inspector", "details"),
    ("ContentInfo", "Status bar", "status bar"),
    ("Main", "Workspace", "view"),
];

/// The area that has the focus in it, whose ring can be seen.
#[track_caller]
fn area(stage: &mut Stage<AppView>) -> &'static str {
    assert!(!stage.rings().is_empty(), "no ring is seen");
    let tree = stage.tree();
    let owner = tree.focus_owner().expect("something has the focus");
    let is_around = |(role, name, _): &&(&str, &str, &str)| {
        let mut nodes = tree.nodes.iter();
        nodes.any(|it| it.role == *role && it.name == *name && tree.is_inside(owner, it))
    };
    let found = AREAS.iter().find(is_around);
    found.map_or("none", |(.., called)| called)
}

/// The areas that `key` leads to, one press after the other.
fn led(rig: &Rig, stage: &mut Stage<AppView>, key: &str, times: usize) -> Vec<&'static str> {
    let step = |_| {
        rig.press(stage, key);
        area(stage)
    };
    (0..times).map(step).collect()
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    tree.focus_owner()
        .map(ToString::to_string)
        .unwrap_or_default()
}

/// Users, ada and her orders in panels, the last one in use as a table, with the details open.
fn beside_panels(rig: &Rig) -> Stage<AppView> {
    let mut stage = along(rig, &["ada", "orders"], PanelView::Table);
    rig.click(&mut stage, "Button", "Details");
    select(rig, &mut stage, "o-03");
    rig.network.forget_sent();
    stage
}

#[test]
fn a_key_goes_through_the_areas_in_their_order_and_round() {
    covers!(UI: "UX-390", "UX-121");
    let rig = deep();
    let mut stage = beside_panels(&rig);
    let mut round = [
        "details",
        "status bar",
        "navigator",
        "tabs",
        "toolbar",
        "view",
        "details",
    ];
    assert_eq!(led(&rig, &mut stage, "f6", 7), round);
    round.reverse();
    assert_eq!(led(&rig, &mut stage, "shift-f6", 6), round[1..]);
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["view"]);
    // It is for the document of the same panel all the while, and asks for nothing.
    assert_eq!(in_use(&mut stage), "orders");
    assert!(has(&mut stage, "Complementary", "users/ada/orders/o-03"));
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn the_panel_in_use_is_one_stop_and_stays_in_use() {
    covers!(UI: "UX-390", "UX-214");
    let rig = deep();
    let mut stage = beside_panels(&rig);
    // Where a row of a table is current, the panels after it stay.
    shows(&rig, &mut stage, 0, PanelView::Table);
    // An earlier one, with others between it and the details.
    select(&rig, &mut stage, "berto");
    for (key, there) in [("f6", "details"), ("shift-f6", "view"), ("f6", "details")] {
        assert_eq!(led(&rig, &mut stage, key, 1), [there]);
        assert!(has(&mut stage, "Complementary", "users/berto"), "{key}");
    }
    // Another one comes into use with the pointer: the focus goes there, and not to what had it.
    select(&rig, &mut stage, "o-02");
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["details"]);
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["view"]);
    assert_eq!(in_use(&mut stage), "orders");
}

#[test]
fn it_leads_to_the_panel_in_use_and_not_to_one_that_was() {
    covers!(UI: "UX-390", "UX-214");
    let rig = deep();
    let mut stage = beside_panels(&rig);
    shows(&rig, &mut stage, 0, PanelView::Table);
    select(&rig, &mut stage, "berto");
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["details"]);
    // Another comes into use while the focus is in the details.
    stage.change(|view, window, cx| view.use_in_panels(2, window, cx));
    assert_eq!(area(&mut stage), "details");
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["view"]);
    assert_eq!(in_use(&mut stage), "orders");
    // What had the focus is not drawn any more: not the first panel, but the one in use has it.
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.click(&mut stage, "RadioButton", "Panels");
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["view"]);
    assert_eq!(in_use(&mut stage), "orders");
}

#[test]
fn a_place_without_a_table_has_its_first_control() {
    covers!(UI: "UX-390");
    let rig = stocked();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    let round = led(&rig, &mut stage, "f6", 6);
    assert!(
        round.contains(&"tabs") && round.contains(&"view"),
        "{round:?}"
    );
}

#[test]
fn a_text_that_it_leads_to_is_selected_as_after_tab() {
    covers!(UI: "UX-390", "UX-121");
    let rig = deep();
    let mut stage = beside_panels(&rig);
    rig.click(&mut stage, "SearchInput", "Filter orders");
    stage.enter("o-0");
    rig.settle(&mut stage);
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["details"]);
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["view"]);
    stage.enter("o-1");
    rig.settle(&mut stage);
    assert_eq!(stage.node("SearchInput", "Filter orders").value, "o-1");
}

#[test]
fn each_area_has_the_focus_again_where_it_was() {
    covers!(UI: "UX-390");
    let rig = deep();
    let mut stage = beside_panels(&rig);
    rig.click(&mut stage, "SearchInput", "Filter orders");
    let filter = focused(&mut stage);
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["details"]);
    rig.press(&mut stage, "tab");
    let second = focused(&mut stage);
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["view"]);
    assert_eq!(focused(&mut stage), filter);
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["details"]);
    assert_eq!(focused(&mut stage), second);
    // Also when it left the area in another way.
    let line = stage.tree().starting("GridCell", "o-01");
    stage.click(&line);
    rig.settle(&mut stage);
    let _ = led(&rig, &mut stage, "f6", 1);
    assert_eq!(focused(&mut stage), second);
}

#[test]
fn what_is_not_shown_is_passed_over() {
    covers!(UI: "UX-390");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada");
    let shown = ["status bar", "navigator", "tabs", "toolbar", "view"];
    assert_eq!(led(&rig, &mut stage, "f6", 5), shown);
    assert_eq!(stage.tree().focused().unwrap().name, "ada");
    rig.press(&mut stage, "secondary-b");
    assert!(!has(&mut stage, "Navigation", "Navigator"));
    assert_eq!(led(&rig, &mut stage, "f6", 2), ["status bar", "tabs"]);
    // The builder of the query comes after the toolbar.
    let mut stage = building(&rig);
    select(&rig, &mut stage, "ada");
    let back = ["query", "toolbar", "tabs"];
    assert_eq!(led(&rig, &mut stage, "shift-f6", 3), back);
}

#[test]
fn home_and_the_top_bar_lead_into_the_round_too() {
    covers!(UI: "UX-390");
    let rig = stocked();
    let mut stage = rig.mount(first());
    rig.press(&mut stage, "f6");
    assert_eq!(area(&mut stage), "view");
    collection(&rig, &mut stage, "users");
    for (key, there) in [("f6", "navigator"), ("shift-f6", "status bar")] {
        // Its menu gives the focus back to the button.
        rig.click(&mut stage, "Button", "Menu");
        rig.press(&mut stage, "escape");
        assert_eq!(led(&rig, &mut stage, key, 1), [there]);
    }
}

#[test]
fn the_drawer_is_the_navigator_and_closes_when_the_focus_goes_under_it() {
    covers!(UI: "UX-390", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(800.0, 900.0));
    rig.open_project(&mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-b");
    assert_eq!(area(&mut stage), "navigator");
    // It does not cover the status bar.
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["status bar"]);
    assert!(has(&mut stage, "Navigation", "Navigator"));
    assert_eq!(led(&rig, &mut stage, "f6", 2), ["navigator", "tabs"]);
    assert!(!has(&mut stage, "Navigation", "Navigator"));
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["status bar"]);
}

#[test]
fn one_area_at_a_time_is_shown_in_a_narrow_window() {
    covers!(UI: "UX-390", "UX-041");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.press(&mut stage, "f6");
    let round = led(&rig, &mut stage, "f6", 4);
    for area in ["tabs", "toolbar", "view", "status bar"] {
        assert!(round.contains(&area), "{area}: {round:?}");
    }
    assert_eq!(heads(&mut stage), ["orders"]);
}

#[test]
fn nothing_happens_under_a_dialog_or_a_menu() {
    covers!(UI: "UX-390", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada");
    let stays = |stage: &mut Stage<AppView>, what: &str| {
        let before = focused(stage);
        for key in ["f6", "shift-f6"] {
            rig.press(stage, key);
            assert_eq!(focused(stage), before, "{what}: {key}");
        }
    };
    rig.press(&mut stage, "secondary-k");
    stays(&mut stage, "the palette");
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "GridCell", "ada");
    stays(&mut stage, "a menu");
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "delete");
    let mut dialogs = stage.tree().nodes.into_iter();
    assert!(dialogs.any(|it| it.role.ends_with("Dialog")));
    stays(&mut stage, "a question");
}

#[test]
fn nothing_happens_under_an_open_list_and_the_editor_of_a_cell() {
    covers!(UI: "UX-390", "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add condition");
    rig.click(&mut stage, "ComboBox", "Operator");
    assert!(stage.tree().all("ListBoxOption").count() > 1);
    for key in ["f6", "shift-f6"] {
        rig.press(&mut stage, key);
        assert!(stage.tree().all("ListBoxOption").count() > 1, "{key}");
    }
    // Closed, it is a control as any other.
    rig.press(&mut stage, "escape");
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["toolbar"]);

    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right f2");
    let before = focused(&mut stage);
    for key in ["f6", "shift-f6"] {
        rig.press(&mut stage, key);
        assert!(has(&mut stage, "Button", "Save…"), "{key}");
        assert_eq!(focused(&mut stage), before, "{key}");
    }
}

/// The number in the cell of ada's age becomes 77, in a window where the details leave little room.
fn typing_an_age(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    rig.adapt(&mut stage, window(800.0, 800.0));
    open(rig, &mut stage, "36");
    rig.press(&mut stage, "secondary-a");
    stage.enter("77");
    rig.settle(&mut stage);
    stage
}

/// The value that is typed in the cell, whose editor is drawn.
fn typed(stage: &mut Stage<AppView>) -> String {
    part(stage, "age of ada", "TextInput", "Value").value
}

#[test]
fn a_cell_that_is_typed_in_comes_back_into_view_when_the_details_take_its_room() {
    covers!(UI: "UX-390", "UX-105", "UX-121");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    let before = focused(&mut stage);
    for open in [true, false] {
        rig.press(&mut stage, "secondary-i");
        rig.settle(&mut stage);
        assert_eq!(has(&mut stage, "Splitter", "Width of the details"), open);
        assert!(!says(&mut stage, "whose cell is not in view"), "{open}");
        assert_eq!(typed(&mut stage), "77");
        assert!(!stage.rings().is_empty(), "no ring is seen");
        let now = focused(&mut stage);
        let name = |it: &str| it.split(" at ").next().unwrap().to_owned();
        assert_eq!(name(&now), name(&before));
        // It lies over the window, so the keys stay in it.
        for key in ["f6", "shift-f6"] {
            rig.press(&mut stage, key);
            assert_eq!(focused(&mut stage), now, "{key}");
        }
    }
}

#[test]
fn the_keys_go_on_from_elsewhere_while_a_cell_is_edited() {
    covers!(UI: "UX-390", "UX-105", "UX-372");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    // From the drawer, which closes.
    rig.press(&mut stage, "secondary-b");
    assert!(focused(&mut stage).contains("Close navigator"));
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["tabs"]);
    assert!(!has(&mut stage, "Button", "Close navigator"));
    assert_eq!(typed(&mut stage), "77");
    // Back in the cell, where it was before, the key selects what is there (UX-372).
    rig.press(&mut stage, "f6 f6");
    assert!(focused(&mut stage).contains("Value"));
    stage.enter("8");
    rig.settle(&mut stage);
    assert_eq!(typed(&mut stage), "8");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn escape_on_the_table_closes_the_editor_of_a_cell_that_is_seen_over_it() {
    covers!(UI: "UX-105", "UX-372");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    to_edge(&mut stage, "Grid");
    // The details take the room of the cell. What is not seen is not dropped.
    rig.press(&mut stage, "secondary-i");
    to_edge(&mut stage, "Grid");
    rig.press(&mut stage, "escape");
    let line = "You are editing age of ada, whose cell is not in view.";
    assert!(says(&mut stage, line));
    rig.press(&mut stage, "secondary-i");
    // Nor is it from a control beside the table.
    to_edge(&mut stage, "Refresh");
    // The first one closes its tooltip.
    rig.press(&mut stage, "escape escape");
    assert_eq!(typed(&mut stage), "77");
    to_edge(&mut stage, "Grid");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Group", "age of ada"));
    assert!(!says(&mut stage, line));
    assert!(!is_unsaved(&mut stage, "users"));
    assert!(focused(&mut stage).starts_with("Grid"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_cell_without_room_gives_the_focus_to_the_line_that_leads_back_to_it() {
    covers!(UI: "UX-105", "UX-372", "UX-390");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    let button = "Go on editing ada";
    let low = window(800.0, 170.0);
    for again in ["the window", "the button"] {
        if again == "the button" {
            // Its buttons are in the editor too.
            stage.press("tab");
            assert!(focused(&mut stage).contains("Save"));
        }
        rig.adapt(&mut stage, low);
        rig.settle(&mut stage);
        assert!(!has(&mut stage, "Group", "age of ada"), "{again}");
        assert!(focused(&mut stage).contains(button), "{again}");
        assert_eq!(area(&mut stage), "view");
        // There is no room for it yet.
        rig.press(&mut stage, "enter");
        assert!(focused(&mut stage).contains(button), "{again}");
        if again == "the button" {
            // The focus is elsewhere when there is room again, and nothing takes it from there.
            assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["toolbar"]);
        }
        rig.adapt(&mut stage, window(800.0, 800.0));
        rig.settle(&mut stage);
        let now = focused(&mut stage);
        assert_eq!(now.contains("Value"), again == "the window", "{now}");
        assert_eq!(typed(&mut stage), "77");
    }
    // The caret is where it was: nothing was selected on the way.
    let field = part(&mut stage, "age of ada", "TextInput", "Value");
    stage.click(&field);
    rig.press(&mut stage, "end");
    rig.adapt(&mut stage, low);
    rig.adapt(&mut stage, window(800.0, 800.0));
    rig.settle(&mut stage);
    stage.enter("8");
    rig.settle(&mut stage);
    assert_eq!(typed(&mut stage), "778");
    // So it is when the editing begins where there is no room.
    rig.press(&mut stage, "escape");
    rig.adapt(&mut stage, low);
    rig.press(&mut stage, "f2");
    assert!(focused(&mut stage).contains(button));
    rig.adapt(&mut stage, window(800.0, 800.0));
    rig.settle(&mut stage);
    assert_eq!(typed(&mut stage), "36");
    assert!(focused(&mut stage).contains("Value"));
}

#[test]
fn find_and_the_keys_lead_to_the_way_back_where_no_row_is_seen() {
    covers!(UI: "UX-105", "UX-108", "UX-372", "UX-390");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    let button = "Go on editing ada";
    // At the first height there is room for a part of the row or for the line that leads back to it,
    // and at the other for none of the rows.
    for (height, there) in [(230.0, "Value"), (170.0, button)] {
        let low = window(800.0, height);
        to_edge(&mut stage, "Grid");
        rig.press(&mut stage, "secondary-f");
        rig.adapt(&mut stage, low);
        rig.settle(&mut stage);
        rig.press(&mut stage, "escape");
        assert!(!has(&mut stage, "SearchInput", "Find"), "{height}");
        stage.change(|_, _, cx| cx.notify());
        rig.settle(&mut stage);
        let now = focused(&mut stage);
        assert!(now.contains(button), "{height}: {now}");
        assert_eq!(area(&mut stage), "view", "{height}");
        rig.adapt(&mut stage, window(800.0, 800.0));
        rig.settle(&mut stage);
        // The table had the focus last.
        to_edge(&mut stage, "Grid");
        assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["toolbar"]);
        rig.adapt(&mut stage, low);
        // The line that leads back is there in the frame after.
        stage.change(|_, _, cx| cx.notify());
        rig.settle(&mut stage);
        rig.press(&mut stage, "f6");
        assert_eq!(stage.rings().len(), 1, "{height}");
        let now = focused(&mut stage);
        assert!(now.contains(there), "{height}: {now}");
        rig.adapt(&mut stage, window(800.0, 800.0));
        rig.settle(&mut stage);
    }
    // Where there are rows the table has the focus, though the cell is not in view.
    to_edge(&mut stage, "Grid");
    rig.press(&mut stage, "secondary-i");
    to_edge(&mut stage, "Grid");
    rig.press(&mut stage, "secondary-f escape");
    assert!(has(&mut stage, "Button", button));
    assert!(focused(&mut stage).starts_with("Grid"));
}

/// The way back stands in for the table, and for nothing else.
#[test]
fn the_keys_lead_to_no_cell_from_what_is_not_its_table() {
    covers!(UI: "UX-105", "UX-390");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    rig.press(&mut stage, "secondary-f");
    rig.adapt(&mut stage, window(800.0, 230.0));
    rig.settle(&mut stage);
    let find = focused(&mut stage);
    assert!(find.contains("Find"), "{find}");
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["toolbar"]);
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["view"]);
    assert_eq!(focused(&mut stage), find);
}

#[test]
fn an_escape_that_is_held_drops_nothing_that_was_typed() {
    covers!(UI: "UX-121", "UX-105", "UX-372");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    let hold = |stage: &mut Stage<AppView>| {
        stage.hold("escape");
        for _ in 0..3 {
            stage.repeat("escape");
        }
        stage.let_go("escape");
        rig.settle(stage);
    };
    // It closes Find, from its bar and from the table, and the question before a save.
    rig.press(&mut stage, "secondary-f");
    hold(&mut stage);
    assert!(!has(&mut stage, "SearchInput", "Find"));
    assert_eq!(typed(&mut stage), "77");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Dialog", "Save ada?"));
    hold(&mut stage);
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    assert_eq!(typed(&mut stage), "77");
    rig.press(&mut stage, "secondary-f");
    to_edge(&mut stage, "Grid");
    hold(&mut stage);
    assert!(!has(&mut stage, "SearchInput", "Find"));
    assert_eq!(typed(&mut stage), "77");
    // With Shift it is another key, on the table and in the editor.
    rig.press(&mut stage, "shift-escape");
    assert_eq!(typed(&mut stage), "77");
    let field = part(&mut stage, "age of ada", "TextInput", "Value");
    stage.click(&field);
    rig.press(&mut stage, "shift-escape");
    assert_eq!(typed(&mut stage), "77");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Group", "age of ada"));
}

#[test]
fn escape_on_the_table_closes_find_before_the_editor_of_a_cell() {
    covers!(UI: "UX-105", "UX-108", "UX-372");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    rig.press(&mut stage, "secondary-f");
    to_edge(&mut stage, "Grid");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "SearchInput", "Find"));
    assert_eq!(typed(&mut stage), "77");
    assert!(focused(&mut stage).starts_with("Grid"));
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Group", "age of ada"));
    assert!(!is_unsaved(&mut stage, "users"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn the_keys_go_on_from_find_and_not_from_the_cell_beside_it() {
    covers!(UI: "UX-390", "UX-108");
    let rig = stocked();
    let mut stage = typing_an_age(&rig);
    rig.press(&mut stage, "secondary-f");
    let find = focused(&mut stage);
    assert!(find.contains("Find"), "{find}");
    assert_eq!(led(&rig, &mut stage, "shift-f6", 1), ["toolbar"]);
    assert_eq!(led(&rig, &mut stage, "f6", 1), ["view"]);
    assert_eq!(focused(&mut stage), find);
    assert_eq!(typed(&mut stage), "77");
    // The bar stays open while the value is typed on.
    let field = part(&mut stage, "age of ada", "TextInput", "Value");
    stage.click(&field);
    rig.settle(&mut stage);
    let now = focused(&mut stage);
    for key in ["f6", "shift-f6"] {
        rig.press(&mut stage, key);
        assert_eq!(focused(&mut stage), now, "{key}");
    }
}

#[test]
fn a_panel_in_use_without_lines_shows_that_it_has_the_focus() {
    covers!(UI: "UX-390", "UX-214", "UX-121");
    let rig = deep();
    let mut stage = beside_panels(&rig);
    rig.press(&mut stage, "secondary-r");
    assert!(!has(&mut stage, "GridCell", "o-03"));
    for (key, there) in [("f6", "details"), ("shift-f6", "view")] {
        assert_eq!(led(&rig, &mut stage, key, 1), [there]);
    }
    assert!(focused(&mut stage).contains("orders"));
}

/// Goes with Tab to the edge that is called `name`.
fn to_edge(stage: &mut Stage<AppView>, name: &str) -> String {
    for _ in 0..200 {
        let now = focused(stage);
        if now.contains(name) {
            return now;
        }
        stage.press("tab");
    }
    panic!("Tab does not lead to {name}");
}

#[test]
fn an_edge_belongs_to_what_it_resizes() {
    covers!(UI: "UX-390", "UX-002");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    for (key, there) in [("f6", "tabs"), ("shift-f6", "status bar")] {
        let edge = to_edge(&mut stage, "Navigator width");
        assert_eq!(led(&rig, &mut stage, key, 1), [there]);
        let back = if key == "f6" { "shift-f6" } else { "f6" };
        rig.press(&mut stage, back);
        assert_eq!(focused(&mut stage), edge, "{key}");
    }
    rig.press(&mut stage, "secondary-\\");
    for (key, there) in [("f6", "status bar"), ("shift-f6", "toolbar")] {
        to_edge(&mut stage, "Between pane 1 and pane 2");
        assert_eq!(led(&rig, &mut stage, key, 1), [there]);
    }
}

#[test]
fn the_history_in_the_place_of_the_query_is_the_same_area() {
    covers!(UI: "UX-390", "FS-055");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Run");
    rig.click(&mut stage, "RadioButton", "History");
    select(&rig, &mut stage, "ada");
    let back = ["query", "toolbar", "tabs"];
    assert_eq!(led(&rig, &mut stage, "shift-f6", 3), back);
}

#[test]
fn a_result_of_several_targets_has_its_areas_too() {
    covers!(UI: "UX-390", "FS-211");
    let rig = peopled();
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Refuses);
    let mut stage = result(&rig);
    // It comes before the table, which has the focus all the same.
    assert!(has(&mut stage, "Button", "Try again"));
    // From the top bar, so that nothing in the tab had the focus before.
    rig.click(&mut stage, "Button", "Menu");
    rig.press(&mut stage, "escape");
    let round = ["navigator", "tabs", "toolbar", "view"];
    assert_eq!(led(&rig, &mut stage, "f6", 4), round);
    let tree = stage.tree();
    let owner = tree.focus_owner().unwrap();
    assert!(
        ["Grid", "GridCell"].contains(&owner.role.as_str()),
        "{owner}"
    );
}

#[test]
fn cards_have_the_focus_where_there_is_no_table() {
    covers!(UI: "UX-390", "UX-041");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    rig.press(&mut stage, "secondary-r");
    // It comes before the cards, which have the focus all the same.
    assert!(has(&mut stage, "Button", "Try again"));
    rig.click(&mut stage, "Button", "Menu");
    rig.press(&mut stage, "escape");
    assert_eq!(led(&rig, &mut stage, "f6", 3), ["tabs", "toolbar", "view"]);
    let tree = stage.tree();
    let owner = tree.focus_owner().unwrap();
    assert!(
        ["List", "ListItem"].contains(&owner.role.as_str()),
        "{owner}"
    );
}

#[test]
fn a_browser_keeps_f6_and_has_other_keys() {
    covers!(UI: "UX-390", "UX-140");
    let rig = in_a_browser();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada");
    let (before, count) = (focused(&mut stage), tabs(&mut stage).len());
    rig.press(&mut stage, "f6");
    rig.press(&mut stage, "shift-f6");
    assert_eq!(focused(&mut stage), before);
    assert_eq!(led(&rig, &mut stage, "alt-shift-[", 1), ["toolbar"]);
    assert_eq!(led(&rig, &mut stage, "alt-shift-]", 1), ["view"]);
    // As a browser reports them: by the sign that they write.
    assert_eq!(led(&rig, &mut stage, "alt-{", 1), ["toolbar"]);
    assert_eq!(led(&rig, &mut stage, "alt-}", 1), ["view"]);
    assert_eq!(tabs(&mut stage).len(), count);
}

#[test]
fn a_key_that_is_held_goes_on_by_one_area() {
    covers!(UI: "UX-390", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada");
    stage.hold("f6");
    stage.repeat("f6");
    stage.repeat("f6");
    stage.let_go("f6");
    assert_eq!(area(&mut stage), "status bar");
}

#[test]
fn the_palette_has_both_commands() {
    covers!(UI: "UX-390", "UX-025");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada");
    for (way, keys, there) in [("previous", "Shift+F6", "toolbar"), ("next", "F6", "view")] {
        let title = format!("Go to the {way} area of the window");
        rig.press(&mut stage, "secondary-k");
        stage.enter(&format!(">{title}"));
        rig.settle(&mut stage);
        assert_eq!(
            stage.tree().starting("ListBoxOption", &title).shortcut,
            keys
        );
        rig.press(&mut stage, "enter");
        assert_eq!(area(&mut stage), there);
    }
}

#[test]
fn what_it_leads_to_says_what_it_says_after_tab() {
    covers!(UI: "UX-390", "UX-083");
    let rig = stocked();
    let mut stage = rig.mount(Setup::new(1_280.0, 800.0));
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada");
    // There is nothing to go forward to.
    rig.press(&mut stage, "shift-f6");
    rig.press(&mut stage, "tab");
    // Round to it from the tabs, which have something to say too.
    let round = ["view", "status bar", "navigator", "tabs", "toolbar"];
    assert_eq!(led(&rig, &mut stage, "f6", 5), round);
    let owner = stage.tree().focus_owner().cloned().unwrap();
    assert!(owner.disabled && !owner.description.is_empty(), "{owner}");
    let shown = stage.picture();
    rig.press(&mut stage, "tab");
    rig.press(&mut stage, "shift-tab");
    assert!(shown == stage.picture(), "it says the same");
    rig.press(&mut stage, "escape");
    assert!(shown != stage.picture(), "it said something");
}

#[test]
fn of_several_panes_only_the_one_in_use_is_gone_through() {
    covers!(UI: "UX-390", "UX-310");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "secondary-\\");
    // Both have their details open.
    rig.click(&mut stage, "Button", "Load");
    assert_eq!(
        stage
            .tree()
            .all("Splitter")
            .filter(|it| it.name == "Width of the details")
            .count(),
        2
    );
    rig.press(&mut stage, "secondary-alt-]");
    let mut round = Vec::new();
    for _ in 0..8 {
        round.extend(led(&rig, &mut stage, "f6", 1));
        let tree = stage.tree();
        let owner = tree.focus_owner().unwrap();
        let other = tree.get("Group", "Pane 2 of 2");
        assert!(!tree.is_inside(owner, other), "{owner}");
        assert!(!other.description.contains("in use"));
    }
    assert!(round.contains(&"details"), "{round:?}");
}
