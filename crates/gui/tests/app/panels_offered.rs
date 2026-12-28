//! The panels as the user comes to them (UX-214): from the views of a collection to a change in the
//! second panel, the view of each panel, its width, and which line the next panel is of.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Mode;
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use serde_json::json;

use crate::below::{deep, on};
use crate::changing::undo;
use crate::columns::headers;
use crate::editing::{held, part};
use crate::firestore::{collection, menu_of};
use crate::menus::closes;
use crate::panel_views::{along, cells_in, shows, wide};
use crate::panels::{choose, drawn, heads, in_use, panels, view_as};
use crate::pictures::first;
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};

/// The windows in which the way from the menu to a change is gone.
pub fn windows() -> impl Iterator<Item = Setup> {
    let modes = [Mode::Dark, Mode::Light];
    let of = move |width: f32| modes.map(|mode| window(width, 760.0).mode(mode));
    [1_280.0, 360.0].into_iter().flat_map(of)
}

pub fn is_active(rig: &Rig) -> bool {
    let ada = held(rig, "users/ada").unwrap();
    ada.get("active") == Some(&json!({"booleanValue": true}))
}

/// The views that the open menu offers, and the one that is on.
fn ways(stage: &mut Stage<AppView>) -> (Vec<String>, Vec<String>) {
    let tree = stage.tree();
    let is_on = |it: &&Node| it.toggled.as_deref() == Some("True");
    let names = |nodes: Vec<&Node>| nodes.iter().map(|it| it.name.clone()).collect();
    let all: Vec<&Node> = tree.all("MenuItemRadio").collect();
    let on = all.iter().copied().filter(is_on).collect();
    (names(all), names(on))
}

#[test]
fn the_pointer_alone_goes_from_the_menu_to_a_change_in_the_second_panel_and_its_undo() {
    covers!(UI: "UX-214", "UX-041");
    for setup in windows() {
        let rig = deep();
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        rig.adapt(&mut stage, setup);
        rig.click(&mut stage, "Button", "Actions for users");
        rig.click(&mut stage, "MenuItem", "View as");
        rig.click(&mut stage, "MenuItemRadio", "Panels");
        choose(&rig, &mut stage, "ada");
        assert_eq!(heads(&mut stage).last().unwrap(), "ada");
        let second = usize::from(setup.width > 1_000.0);
        view_as(&rig, &mut stage, second, "Tree");
        let value = stage.tree().starting("GridCell", "active");
        let at = value.middle();
        stage.click(&value);
        stage.double_click_at(at);
        rig.settle(&mut stage);
        let other = part(&mut stage, "active of ada", "RadioButton", "false");
        stage.click(&other);
        rig.settle(&mut stage);
        let save = part(&mut stage, "active of ada", "Button", "Save…");
        stage.click(&save);
        rig.settle(&mut stage);
        assert!(is_active(&rig), "nothing is written before the question");
        rig.click(&mut stage, "Button", "Save");
        assert!(!is_active(&rig), "{}", setup.width);
        undo(&rig, &mut stage);
        rig.click(&mut stage, "Button", "Undo the change");
        assert!(is_active(&rig), "{}", setup.width);
        assert_eq!(rig.network.commits(), 2);
        assert_eq!(heads(&mut stage).last().unwrap(), "ada");
        assert_eq!(stage.tree().problems(), Vec::<String>::new());
    }
}

#[test]
fn each_panel_is_shown_in_the_way_that_is_chosen_for_it() {
    covers!(UI: "UX-214", "UX-120");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    rig.network.forget_sent();
    let button = |stage: &mut Stage<AppView>, name: &str, view: &str| {
        let name = format!("View the panel {name} as, now {view}");
        stage.node("Button", &name)
    };
    // A document has no columns.
    let of_ada = button(&mut stage, "ada", "List");
    stage.click(&of_ada);
    let few = ["List", "Tree", "JSON"].map(String::from).to_vec();
    assert_eq!(ways(&mut stage), (few, vec!["List".into()]));
    closes(&rig, &mut stage);
    let of_orders = button(&mut stage, "orders", "List");
    stage.click(&of_orders);
    let all = ["List", "Table", "Tree", "JSON"].map(String::from).to_vec();
    assert_eq!(ways(&mut stage), (all, vec!["List".into()]));
    rig.click(&mut stage, "MenuItemRadio", "Table");
    assert!(has(&mut stage, "Grid", "Documents of users/ada/orders"));
    assert!(has(&mut stage, "Grid", "Items of ada"), "and no other");
    assert_eq!(in_use(&mut stage), "orders");
    // With the keys, from the button.
    let of_orders = button(&mut stage, "orders", "Table");
    stage.click(&of_orders);
    closes(&rig, &mut stage);
    let now = stage.tree().focused().unwrap().name.clone();
    assert_eq!(now, "View the panel orders as, now Table");
    rig.press(&mut stage, "enter");
    rig.press(&mut stage, "down down enter");
    assert!(has(&mut stage, "TreeGrid", "Tree of orders"));
    // From the menu of the tab, and from the palette, which leaves out what is so already.
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "View the panel orders as");
    assert_eq!(ways(&mut stage).1, ["Tree"]);
    rig.click(&mut stage, "MenuItemRadio", "JSON");
    assert!(!cells_in(&mut stage, "JSON of orders").is_empty());
    rig.press(&mut stage, "secondary-k");
    stage.enter("View the panel orders as");
    rig.settle(&mut stage);
    let offered = |name: &str| format!("View the panel orders as: {name}");
    assert!(has(&mut stage, "ListBoxOption", &offered("List")));
    assert!(!has(&mut stage, "ListBoxOption", &offered("JSON")));
    rig.click(&mut stage, "ListBoxOption", &offered("List"));
    assert!(has(&mut stage, "Grid", "Items of orders"));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn the_views_of_a_tab_are_chosen_from_its_menu_and_the_palette() {
    covers!(UI: "UX-214", "UX-028");
    let rig = deep();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Actions for users");
    assert!(!says(&mut stage, "View the panel"));
    rig.click(&mut stage, "MenuItem", "View as");
    let all = ["Table", "Tree", "JSON", "Panels"].map(String::from);
    assert_eq!(ways(&mut stage), (all.to_vec(), vec!["Table".into()]));
    rig.press(&mut stage, "escape");
    closes(&rig, &mut stage);
    rig.press(&mut stage, "secondary-k");
    stage.enter("View as: Panels");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert_eq!(heads(&mut stage), ["users"]);
    let on = stage.node("RadioButton", "Panels").toggled;
    assert_eq!(on.as_deref(), Some("True"));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

/// A menu goes on with the panel that it was opened for, and no other.
#[test]
fn a_view_is_chosen_for_no_panel_that_came_in_the_place_of_another() {
    covers!(UI: "UX-214");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    rig.click(&mut stage, "Button", "View the panel ada as, now List");
    // The second of the users is berto.
    stage.change(|view, window, cx| view.choose_in_panel(0, 1, window, cx));
    rig.settle(&mut stage);
    assert_eq!(heads(&mut stage), ["users", "berto"]);
    rig.click(&mut stage, "MenuItemRadio", "Tree");
    assert_says(&mut stage, "It is not shown any more, so nothing was done.");
    rig.click(&mut stage, "Button", "View the panel berto as, now List");
    assert_eq!(ways(&mut stage).1, ["List"]);
}

/// The question about the preview of a tree goes when no panel shows that tree any more.
#[test]
fn the_choice_of_a_preview_goes_with_the_tree_that_it_is_for() {
    covers!(UI: "UX-209");
    let rig = deep();
    let asks = |stage: &mut Stage<AppView>| {
        rig.click(stage, "Button", "Actions for users");
        rig.click(stage, "MenuItem", "Preview of the documents…");
        assert!(has(stage, "Dialog", "Preview of the documents"));
    };
    let is_asked = |stage: &mut Stage<AppView>| has(stage, "Dialog", "Preview of the documents");
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    asks(&mut stage);
    // What changes in another panel leaves it.
    stage.change(|view, window, cx| view.view_panel(1, PanelView::Json, window, cx));
    rig.settle(&mut stage);
    assert!(is_asked(&mut stage));
    stage.change(|view, window, cx| view.view_panel(2, PanelView::List, window, cx));
    rig.settle(&mut stage);
    assert!(!is_asked(&mut stage));
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("Actions for users"));
}

fn width(stage: &mut Stage<AppView>, panel: &str) -> f32 {
    let tree = stage.tree();
    let mut panels = tree.all("Group").filter(|it| it.name.starts_with("Panel "));
    panels.find(|it| it.name.ends_with(panel)).unwrap().width()
}

#[test]
fn a_panel_is_as_wide_as_the_user_made_it_also_after_a_restart() {
    covers!(UI: "UX-024", "UX-085");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    let usual = width(&mut stage, ": users");
    let edge = |stage: &mut Stage<AppView>, name: &str| {
        let name = format!("Width of the panel {name}");
        stage.node("Splitter", &name).middle()
    };
    let at = edge(&mut stage, "ada");
    stage.drag(at, (at.0 + 90.0, at.1));
    rig.settle(&mut stage);
    let made = width(&mut stage, ": ada");
    assert!((made - usual - 90.0).abs() < 6.0, "{usual} {made}");
    // Another view and another document leave it.
    shows(&rig, &mut stage, 1, PanelView::Tree);
    choose(&rig, &mut stage, "berto");
    assert!((width(&mut stage, ": berto") - made).abs() < 1.0);
    let at = edge(&mut stage, "users");
    stage.drag(at, (at.0 + 40.0, at.1));
    rig.settle(&mut stage);
    let first = width(&mut stage, ": users");
    assert!(first > usual + 30.0);
    // What changed in a tab is saved when the app next looks at it.
    rig.looks(&mut stage);
    rig.settle(&mut stage);
    drop(stage);

    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    again.network.firestore(crate::firestore::shop);
    let mut stage = again.mount(wide());
    again.settle(&mut stage);
    again.click(&mut stage, "Button", "Load");
    assert!((width(&mut stage, ": berto") - made).abs() < 1.0);
    assert!((width(&mut stage, ": users") - first).abs() < 1.0);
    // Two presses give it its usual width back.
    let at = edge(&mut stage, "berto");
    stage.double_click_at(at);
    again.settle(&mut stage);
    assert!((width(&mut stage, ": berto") - usual).abs() < 1.0);
}

/// The names of the cells that are said to be what the next panel shows.
fn leading(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let cells = tree.all("GridCell");
    let cells = cells.filter(|it| it.description.contains("Shown in the next panel"));
    cells.map(|it| it.name.clone()).collect()
}

#[test]
fn each_view_says_what_the_next_panel_shows() {
    covers!(UI: "UX-214", "UX-120");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "berto");
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    for view in [PanelView::Table, PanelView::Tree] {
        shows(&rig, &mut stage, 0, view);
        assert_eq!(leading(&mut stage), ["ada"], "{view:?}");
    }
    shows(&rig, &mut stage, 1, PanelView::Tree);
    assert_eq!(leading(&mut stage).len(), 2);
    assert!(leading(&mut stage).contains(&"orders".to_owned()));
    // It is the line of the next panel, and not the one that the keys are at.
    on(&rig, &mut stage, "berto", "down");
    assert!(leading(&mut stage).contains(&"ada".to_owned()));
    shows(&rig, &mut stage, 0, PanelView::Json);
    assert_says(&mut stage, "In the next panel: ada");
    // Nothing is after the last one.
    shows(&rig, &mut stage, 2, PanelView::Table);
    shows(&rig, &mut stage, 1, PanelView::List);
    assert_eq!(leading(&mut stage), Vec::<String>::new());
}

#[test]
fn what_a_table_in_a_panel_does_not_do_is_said() {
    covers!(UI: "UX-160");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    let cell = stage.tree().starting("GridCell", "o-02");
    stage.click(&cell);
    rig.press(&mut stage, "shift-right");
    assert_says(&mut stage, "No cells are taken in a panel, only rows.");
    assert_says(&mut stage, "as a table to take a block of cells.");
    let nothing = "Nothing is pasted into a panel.";
    stage.set_clipboard("7");
    rig.press(&mut stage, "secondary-v");
    assert_says(&mut stage, nothing);
    for cell in ["o-02", "2"] {
        menu_of(&rig, &mut stage, "GridCell", cell);
        assert!(!says(&mut stage, "Paste"), "{cell}");
        closes(&rig, &mut stage);
    }
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    closes(&rig, &mut stage);
    assert_eq!(rig.network.commits(), 0);
    // The table that it names takes both.
    menu_of(&rig, &mut stage, "GridCell", "o-02");
    closes(&rig, &mut stage);
    assert!(headers(&mut stage).contains(&"total".to_owned()));
    drop(stage);
    // So it is in the other views, each of which is asked for the first time.
    for view in [PanelView::List, PanelView::Tree, PanelView::Json] {
        let mut stage = along(&rig, &["ada", "orders"], view);
        let line = match view {
            PanelView::Json => cells_in(&mut stage, "JSON of orders").remove(1),
            _ => String::from("o-02"),
        };
        let line = stage.tree().starting("GridCell", &line);
        stage.click(&line);
        rig.settle(&mut stage);
        stage.set_clipboard("7");
        assert!(!says(&mut stage, nothing), "{view:?}");
        rig.press(&mut stage, "secondary-v");
        assert_says(&mut stage, nothing);
    }
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn cells_that_are_dragged_over_in_a_panel_are_said_to_select_rows() {
    covers!(UI: "UX-160", "UX-207");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Table);
    let at =
        |stage: &mut Stage<AppView>, name: &str| stage.tree().starting("GridCell", name).middle();
    let said = "No cells are taken in a panel, only rows.";
    let (from, below) = (at(&mut stage, "o-02"), at(&mut stage, "o-04"));
    stage.drag(from, below);
    rig.settle(&mut stage);
    assert_says(&mut stage, "3 selected");
    assert!(!says(&mut stage, said), "rows are what was meant");
    let beside = at(&mut stage, "5");
    stage.drag(from, beside);
    rig.settle(&mut stage);
    assert_says(&mut stage, "4 selected");
    assert_says(&mut stage, said);
}

#[test]
fn a_view_that_takes_no_paste_says_where_one_is_taken() {
    covers!(UI: "UX-160");
    let rig = deep();
    for view in ["Tree", "JSON"] {
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        rig.click(&mut stage, "RadioButton", view);
        let lines = stage.tree().all("GridCell").nth(1).cloned();
        stage.click(&lines.unwrap());
        stage.set_clipboard("7");
        rig.press(&mut stage, "secondary-v");
        assert_says(&mut stage, "View the collection as a table to paste.");
    }
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    on(&rig, &mut stage, "ada", "enter");
    let line = stage.tree().starting("GridCell", "age");
    stage.click(&line);
    stage.set_clipboard("7");
    rig.press(&mut stage, "secondary-v");
    assert_says(&mut stage, "Open its collection as a table to paste there.");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_tree_in_a_panel_has_the_preview_of_its_own_collection() {
    covers!(UI: "UX-209");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    shows(&rig, &mut stage, 0, PanelView::Tree);
    let line = |stage: &mut Stage<AppView>, grid: &str, text: &str| {
        cells_in(stage, grid).iter().any(|it| it == text)
    };
    let chooses = |stage: &mut Stage<AppView>, at: &str, text: &str| {
        let cell = stage.tree().starting("GridCell", at);
        stage.click(&cell);
        rig.click(stage, "Button", "Actions for users");
        rig.click(stage, "MenuItem", "Preview of the documents…");
        rig.click(stage, "RadioButton", "Template");
        let field = stage.node("TextInput", "Template");
        stage.click(&field);
        rig.press(stage, "secondary-a");
        stage.enter(text);
        rig.settle(stage);
        rig.press(stage, "enter");
    };
    chooses(&mut stage, "o-02", "Sum {total}");
    assert!(line(&mut stage, "Tree of orders", "Sum 2.0"));
    assert!(!says(&mut stage, "Sum 36"));
    chooses(&mut stage, "berto", "Age {age}");
    assert!(line(&mut stage, "Tree of users", "Age 41"));
    assert!(line(&mut stage, "Tree of orders", "Sum 2.0"));
    // One without a choice of its own follows the settings.
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Preview of the documents…");
    rig.click(&mut stage, "Button", "As the settings say");
    assert!(!line(&mut stage, "Tree of users", "Age 41"));
    rig.set("appearance.record_preview", json!({"template": "Is {age}"}));
    rig.follow(&mut stage);
    assert!(line(&mut stage, "Tree of users", "Is 41"));
    assert!(line(&mut stage, "Tree of orders", "Sum 2.0"));
}

#[test]
fn pictures_of_the_views_of_a_panel() {
    covers!(UI: "UX-046");
    let rig = deep();
    let mut stage = panels(&rig, first());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    shows(&rig, &mut stage, 0, PanelView::Table);
    shows(&rig, &mut stage, 1, PanelView::Tree);
    drawn(&rig, &mut stage, "panels-next");
    let button = stage.node("Button", "View the panel orders as, now List");
    stage.click(&button);
    drawn(&rig, &mut stage, "panels-view-menu");
}
