use std::time::Duration;

use firecraft_gui::components::menu::{Entry, Item, MenuButton};
use firecraft_gui::icons::Icon;
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, SharedString, Subscription, Window, div};

pub struct Bar {
    /// Whether the button is at the right edge of the window.
    at_end: bool,
    button: Entity<MenuButton>,
    chosen: Vec<SharedString>,
    _events: Subscription,
}

impl Render for Bar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let bar = div()
            .p_4()
            .flex()
            .w_full()
            .when(self.at_end, |el| el.justify_end());
        keys::root(bar.child(self.button.clone()))
    }
}

fn entries() -> Vec<Entry> {
    vec![
        Item::new("open", "Open")
            .icon(Icon::Folder)
            .shortcut("Enter")
            .into(),
        Item::new("copy", "Copy as")
            .entries(vec![
                Item::new("json", "JSON").into(),
                Item::new("path", "Path").into(),
                Item::new("more", "More")
                    .entries(vec![Item::new("code", "Code").into()])
                    .into(),
            ])
            .into(),
        Item::new("pin", "Pinned").checked(true).into(),
        Entry::Separator,
        Item::new("delete", "Delete")
            .danger()
            .disabled("Read-only.")
            .into(),
        Item::new("details", "Details").into(),
    ]
}

fn stage(width: f32) -> Stage<Bar> {
    stage_of(width, false, entries())
}

fn stage_of(width: f32, at_end: bool, entries: Vec<Entry>) -> Stage<Bar> {
    Setup::new(width, 420.0).mount(|_, cx| {
        let button = cx.new(|_| MenuButton::new("Actions", None, entries));
        let events = cx.subscribe(&button, |bar: &mut Bar, _, id, _| {
            bar.chosen.push(id.clone())
        });
        Bar {
            at_end,
            button,
            chosen: Vec::new(),
            _events: events,
        }
    })
}

fn now(stage: &mut Stage<Bar>) -> String {
    stage
        .tree()
        .focused()
        .map(|node| node.name.clone())
        .unwrap_or_default()
}

fn chosen(stage: &mut Stage<Bar>) -> Vec<SharedString> {
    stage.change(|bar, _, _| std::mem::take(&mut bar.chosen))
}

#[test]
fn the_keys_go_through_a_menu_and_its_submenus() {
    covers!(UI: "UX-081", "UX-086", "UX-121");
    let mut stage = stage(900.0);
    stage.press("tab enter");
    assert_eq!(now(&mut stage), "Open");
    assert_eq!(stage.node("Button", "Actions").expanded, Some(true));
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert_eq!(tree.get("MenuItem", "Open").shortcut, "Enter");
    assert_eq!(
        tree.get("MenuItemCheckBox", "Pinned").toggled.as_deref(),
        Some("True")
    );
    let copy = tree.get("MenuItem", "Copy as");
    assert!(copy.popup && copy.expanded == Some(false));
    assert_eq!((copy.position, copy.set_size), (Some(2), Some(5)));

    stage.press("down right");
    assert_eq!(now(&mut stage), "JSON");
    stage.press("up right");
    assert_eq!(now(&mut stage), "Code");
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert!(tree.is_inside(tree.get("MenuItem", "Code"), tree.get("Menu", "More")));
    let (inner, outer) = (tree.get("Menu", "More"), tree.get("Menu", "Copy as"));
    assert!(inner.bounds.unwrap()[0] >= outer.bounds.unwrap()[2] - 8.0);
    stage.press("left escape");
    assert_eq!(now(&mut stage), "Copy as");
    stage.press("d");
    assert_eq!(now(&mut stage), "Delete");
    stage.press("enter");
    assert!(
        chosen(&mut stage).is_empty(),
        "a disabled item is not chosen"
    );
    stage.press("d");
    assert_eq!(now(&mut stage), "Details");
    stage.advance(Duration::from_secs(2));
    stage.press("p");
    assert_eq!(now(&mut stage), "Pinned");
    stage.press("escape");
    assert_eq!(now(&mut stage), "Actions");
    stage.press("space down right down enter");
    assert_eq!(chosen(&mut stage), ["path"]);
    assert_eq!(now(&mut stage), "Actions");
    assert!(stage.tree().all("Menu").next().is_none());
}

/// An entry is chosen as quickly as the user finds it: a letter or an arrow key shows that the next
/// Enter is meant for the menu. The second of two quick presses is not.
#[test]
fn an_entry_is_chosen_at_once_after_a_letter_or_an_arrow() {
    covers!(UI: "UX-086", "UX-121");
    for (keys, count) in [
        ("enter", 0),
        ("space", 0),
        ("p enter", 1),
        ("down down enter", 1),
    ] {
        for opens in ["enter", "space"] {
            let mut stage = stage(900.0);
            stage.press("tab");
            stage.press(opens);
            stage.press(keys);
            let done = chosen(&mut stage).len();
            assert_eq!(done, count, "{opens}, then {keys}");
        }
    }
}

/// A key that is held was pressed for something else, such as opening the menu.
#[test]
fn a_key_that_is_held_chooses_nothing() {
    covers!(UI: "UX-086", "UX-121");
    for key in ["enter", "space"] {
        let mut stage = stage(900.0);
        stage.press("tab enter down");
        stage.hold(key);
        assert_eq!(now(&mut stage), "JSON", "{key} opens the submenu");
        stage.repeat(key);
        assert_eq!(now(&mut stage), "JSON", "{key}");
        stage.go_away_and_back();
        stage.repeat(key);
        stage.let_go(key);
        assert!(chosen(&mut stage).is_empty(), "{key}");
    }
    let mut stage = stage(900.0);
    stage.press("tab enter");
    // The second of two quick presses is not meant for the menu.
    stage.advance(Duration::from_millis(600));
    stage.hold("enter");
    stage.repeat("enter");
    stage.let_go("enter");
    assert_eq!(chosen(&mut stage).len(), 1);
    assert!(stage.tree().all("Menu").next().is_none());
}

#[test]
fn the_pointer_opens_submenus_chooses_and_closes() {
    covers!(UI: "UX-121");
    let mut stage = stage(900.0);
    stage.click_on("Button", "Actions");
    assert_eq!(stage.tree().all("Menu").count(), 1);
    let copy = stage.node("MenuItem", "Copy as");
    stage.hover(&copy);
    stage.click_on("MenuItem", "Path");
    assert_eq!(chosen(&mut stage), ["path"]);
    assert_eq!(now(&mut stage), "Actions");

    stage.click_on("Button", "Actions");
    stage.click_at((880.0, 400.0));
    assert!(stage.tree().all("Menu").next().is_none());
    // A press on the button itself closes it, and does not open it again.
    stage.click_on("Button", "Actions");
    stage.click_on("Button", "Actions");
    assert!(stage.tree().all("Menu").next().is_none());
    assert_eq!(now(&mut stage), "Actions");
    stage.click_on("Button", "Actions");
    stage.press("tab");
    assert!(stage.tree().all("Menu").next().is_none());
    assert!(chosen(&mut stage).is_empty());
}

/// Of the widths and scales that the row names, the narrowest at the usual scale, for a menu.
#[test]
fn a_submenu_stays_in_a_narrow_window() {
    covers!(UI: "PRD-009");
    let mut stage = stage(360.0);
    stage.press("tab enter down right up right");
    for name in ["Actions", "Copy as", "More"] {
        let menu = stage.node("Menu", name);
        if name != "Actions" {
            let [left, _, right, _] = menu.bounds.unwrap();
            assert!(left >= 0.0 && right <= 360.0, "{menu}");
        }
    }
    assert_eq!(now(&mut stage), "Code");
}

/// Its button is at another place there, and so is what is open beside its item.
#[test]
fn a_menu_goes_with_its_button_in_a_window_of_another_size() {
    covers!(UI: "UX-372");
    for (keys, current) in [("tab enter", "Open"), ("tab enter down right", "JSON")] {
        let mut stage = stage_of(900.0, true, entries());
        stage.press(keys);
        for width in [560.0, 1_200.0] {
            stage.resize_and_wait(width, 420.0);
            let tree = stage.tree();
            let place = |role, name| tree.get(role, name).bounds.unwrap();
            let button = place("Button", "Actions");
            let item = place("MenuItem", "Copy as");
            assert!(item[1] >= button[3], "{width}: {item:?}");
            let is_there = item[2] > button[0] && item[2] <= width;
            assert!(is_there, "{width}: {item:?}");
            if let Some(inner) = tree.find("Menu", "Copy as") {
                let inner = inner.bounds.unwrap();
                assert!((item[0] - inner[2]).abs() < 12.0, "{width}: {inner:?}");
            }
            assert_eq!(now(&mut stage), current, "{width}");
        }
    }
}

#[test]
fn a_submenu_never_lies_over_the_item_that_opens_it() {
    covers!(UI: "UX-081");
    let long = "A tab with a long name · A connection with a name · Production";
    for (width, at_end) in [(900.0, true), (900.0, false), (360.0, true), (360.0, false)] {
        let inner = Item::new("long", long).into();
        let entries = vec![
            Item::new("first", "First").into(),
            Item::new("closed", "Recently closed")
                .entries(vec![inner])
                .into(),
        ];
        let mut stage = stage_of(width, at_end, entries);
        stage.click_on("Button", "Actions");
        // The pointer opens it on its way, and the press that follows chooses nothing in it.
        stage.click_on("MenuItem", "Recently closed");
        assert!(chosen(&mut stage).is_empty(), "{width}, {at_end}");
        let tree = stage.tree();
        let [left, top, right, bottom] = tree.get("Menu", "Recently closed").bounds.unwrap();
        assert!(left >= 0.0 && right <= width, "{width}, {at_end}");
        let item = tree.get("MenuItem", "Recently closed").bounds.unwrap();
        assert!(
            left >= item[2] || right <= item[0] || top >= item[3] || bottom <= item[1],
            "{width}, {at_end}: it covers its item"
        );
        stage.click_on("MenuItem", long);
        assert_eq!(chosen(&mut stage), ["long"]);
    }
}

#[test]
fn one_of_several_entries_is_the_one_that_is_chosen() {
    covers!(UI: "UX-081", "UX-120");
    let views = [("table", false), ("tree", true)];
    let views = views.map(|(id, chosen)| Item::new(id, id).one_of(chosen).into());
    let mut stage = stage_of(900.0, false, views.into());
    stage.press("tab enter");
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    let on = |name: &str| tree.get("MenuItemRadio", name).toggled.clone();
    assert_eq!(on("table").as_deref(), Some("False"));
    assert_eq!(on("tree").as_deref(), Some("True"));
    // The second of two quick presses is not meant for the menu.
    stage.advance(Duration::from_millis(600));
    stage.press("enter");
    assert_eq!(chosen(&mut stage), ["table"]);
}

/// Where there is no room beside an item, its submenu can open over it. The press that was meant for
/// the item chooses nothing there.
#[test]
fn a_press_on_an_item_chooses_nothing_of_the_submenu_that_opens_over_it() {
    covers!(UI: "UX-081");
    let inner = (0..12).map(|at| Item::new(format!("in-{at}"), format!("Inner {at}")).into());
    let mut all: Vec<Entry> = (0..5)
        .map(|at| Item::new(format!("item-{at}"), format!("Item {at}")).into())
        .collect();
    all.push(
        Item::new("more", "More of it")
            .entries(inner.collect())
            .into(),
    );
    let mut stage = stage_of(320.0, false, all);
    stage.click_on("Button", "Actions");
    let item = stage.node("MenuItem", "More of it");
    stage.click(&item);
    let tree = stage.tree();
    let under = |it: &&Node| {
        let [left, top, right, bottom] = it.bounds.unwrap();
        let (x, y) = item.middle();
        it.name.starts_with("Inner") && left < x && x < right && top < y && y < bottom
    };
    let over = tree.all("MenuItem").find(under);
    let over = over.expect("it lies over the item").clone();
    assert_eq!(chosen(&mut stage), Vec::<SharedString>::new());
    // Once it was there to be seen, a press at the same place is for it.
    stage.advance(Duration::from_secs(1));
    stage.click(&item);
    let id = over.name.replace("Inner ", "in-");
    assert_eq!(chosen(&mut stage), [SharedString::from(id)]);
}
