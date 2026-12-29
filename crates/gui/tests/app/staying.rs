//! The focus stays where the user is when the control he pressed gives way to the one that ends
//! what it began, and when what is around it changes (UX-121).

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_gui::components::button;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, point, px,
};
use serde_json::json;

use crate::below::deep;
use crate::changing::act;
use crate::editing::{self, editing, held};
use crate::firestore::{DEFAULT, browse, collection, ids, menu_of, select, stocked, tabs};
use crate::panels::{choose, in_use, panels};
use crate::pictures::{first, furnished};
use crate::querying::{building, last, queries};
use crate::rig::network::Answer;
use crate::rig::{ADDRESS, Rig, window};
use crate::say::{has, says};
use crate::several::{peopled, result};

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let now = tree.focused().expect("something has the focus");
    now.name.clone()
}

/// Goes on with Tab to the button `name`, and presses it.
fn presses(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    for _ in 0..200 {
        if focused(stage) == name {
            Rig::comes(stage, name);
            rig.press(stage, "enter");
            return;
        }
        stage.press("tab");
    }
    panic!("Tab does not reach {name}");
}

#[test]
fn the_focus_goes_from_run_to_stop_and_back() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.network.gate.hold();
    presses(&rig, &mut stage, "Run");
    assert_eq!(focused(&mut stage), "Stop");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(focused(&mut stage), "Run");
}

#[test]
fn the_focus_goes_from_a_test_to_its_end_and_back() {
    covers!(UI: "UX-121");
    let rig = furnished();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    rig.network.gate.hold();
    presses(&rig, &mut stage, "Test again");
    assert_eq!(focused(&mut stage), "Cancel the test");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(focused(&mut stage), "Test again");
}

#[test]
fn the_focus_stays_on_the_ways_of_a_query() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    while focused(&mut stage) != "Builder" {
        stage.press("tab");
    }
    for way in ["JSON", "History"] {
        rig.press(&mut stage, "right");
        assert_eq!(focused(&mut stage), way);
    }
    for way in ["JSON", "Builder"] {
        rig.press(&mut stage, "left");
        assert_eq!(focused(&mut stage), way);
    }
}

#[test]
fn the_focus_stays_on_the_sections_of_the_settings() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    rig.press(&mut stage, "secondary-,");
    for section in ["Behavior", "Data"] {
        presses(&rig, &mut stage, section);
        assert_eq!(focused(&mut stage), section);
    }
}

#[test]
fn the_focus_goes_from_finding_emulators_to_its_end_and_back() {
    covers!(UI: "UX-121");
    let rig = Rig::open();
    let mut stage = rig.mount(first());
    // Home offers to look again once it was asked for.
    rig.press(&mut stage, "secondary-k");
    stage.enter(">Find emulators");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    rig.network.gate.hold();
    presses(&rig, &mut stage, "Find emulators again");
    assert_eq!(focused(&mut stage), "Stop looking");
    Rig::comes(&mut stage, "Stop looking");
    rig.press(&mut stage, "enter");
    assert_eq!(focused(&mut stage), "Find emulators again");
}

#[test]
fn the_focus_goes_from_more_collections_to_their_end() {
    covers!(UI: "UX-121");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for at in 0..400 {
            firestore.put(DEFAULT, &format!("more{at:04}/one"), json!({}));
        }
    });
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.network.gate.hold();
    // It is the last of what the tab shows, below hundreds of collections.
    while focused(&mut stage) != "Load more" {
        stage.press("shift-tab");
    }
    Rig::comes(&mut stage, "Load more");
    rig.press(&mut stage, "enter");
    assert_eq!(focused(&mut stage), "Stop");
}

/// The second of two quick presses of Enter, or of a double click, is not one of the button that
/// stops what the first began.
#[test]
fn two_quick_presses_do_not_stop_what_the_first_began() {
    covers!(UI: "UX-121");
    let begin = |name: &str| {
        let rig = furnished();
        let stage = match name {
            "Run" => {
                let rig = stocked();
                let stage = building(&rig);
                return (rig, stage);
            }
            "Find emulators again" => {
                let mut stage = rig.mount(first());
                rig.press(&mut stage, "secondary-k");
                stage.enter(">Find emulators");
                rig.settle(&mut stage);
                rig.press(&mut stage, "enter");
                stage
            }
            _ => {
                let mut stage = rig.mount(first());
                rig.open_project(&mut stage, "Shop, live");
                stage
            }
        };
        (rig, stage)
    };
    let both = [
        ("Run", "Stop"),
        ("Test again", "Cancel the test"),
        ("Find emulators again", "Stop looking"),
    ];
    for (starts, stops) in both {
        for by_key in [true, false] {
            let (rig, mut stage) = begin(starts);
            rig.network.gate.hold();
            if by_key {
                presses(&rig, &mut stage, starts);
                rig.press(&mut stage, "enter");
            } else {
                Rig::comes(&mut stage, starts);
                let at = stage.node("Button", starts);
                stage.click(&at);
                stage.click(&at);
                rig.settle(&mut stage);
            }
            assert!(
                has(&mut stage, "Button", stops),
                "{starts} by key: {by_key}"
            );
            // On purpose, the first press does it.
            stage.advance(Duration::from_millis(600));
            if by_key {
                rig.press(&mut stage, "enter");
            } else {
                // Run has a Stop in the foot as well.
                let tree = stage.tree();
                let stop = tree.all("Button").find(|it| it.name == stops);
                stage.click(&stop.unwrap().clone());
                rig.settle(&mut stage);
            }
            assert!(
                !has(&mut stage, "Button", stops),
                "{stops} by key: {by_key}"
            );
        }
    }
}

/// The same where the one that stops comes beside the other.
#[test]
fn a_double_click_on_load_more_loads_more() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let before = queries(&rig);
    rig.network.gate.hold();
    let at = stage.node("Button", "Load more");
    stage.click(&at);
    let stop = stage.node("Button", "Stop");
    stage.click(&stop);
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Button", "Stop"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(queries(&rig).checked_sub(before), Some(1));
    assert!(!says(&mut stage, "Stopped"));
}

/// The second press on Stop does not run the query again, nor does the second on Run when the query
/// was answered in between. Each would be read again.
#[test]
fn two_quick_presses_read_once() {
    covers!(UI: "UX-121");
    for by_key in [true, false] {
        for stops in [true, false] {
            let rig = stocked();
            let mut stage = building(&rig);
            let at = stage.node("Button", "Run");
            let press = |stage: &mut Stage<AppView>| {
                if by_key {
                    rig.press(stage, "enter");
                } else {
                    stage.click(&at);
                    rig.settle(stage);
                }
            };
            while by_key && focused(&mut stage) != "Run" {
                stage.press("tab");
            }
            rig.network.forget_sent();
            if stops {
                rig.network.gate.hold();
                press(&mut stage);
                stage.advance(Duration::from_millis(600));
                press(&mut stage);
                assert!(!has(&mut stage, "Button", "Stop"));
                rig.network.gate.release();
            } else {
                press(&mut stage);
            }
            let sent = queries(&rig);
            stage.advance(Duration::from_millis(400));
            press(&mut stage);
            let which = format!("by key: {by_key}, stops: {stops}");
            assert_eq!(queries(&rig), sent, "{which}");
            stage.advance(Duration::from_millis(200));
            press(&mut stage);
            assert_eq!(queries(&rig), sent.saturating_add(1), "{which}, on purpose");
        }
    }
}

/// The same with the shortcut, which runs a query that was changed at once.
#[test]
fn the_shortcut_runs_the_same_query_once() {
    covers!(UI: "UX-121", "UX-349");
    let rig = stocked();
    let mut stage = building(&rig);
    let limit = stage.node("TextInput", "Limit");
    stage.click(&limit);
    rig.network.forget_sent();
    rig.press(&mut stage, "secondary-enter");
    rig.press(&mut stage, "secondary-enter");
    assert_eq!(queries(&rig), 1);
    stage.press("secondary-a");
    stage.enter("2");
    rig.press(&mut stage, "secondary-enter");
    assert_eq!(queries(&rig), 2);
    stage.advance(Duration::from_millis(600));
    rig.press(&mut stage, "secondary-enter");
    assert_eq!(queries(&rig), 3);
}

/// Run of another tab is not the one that Stop gave way to.
#[test]
fn run_works_at_once_in_another_tab() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    menu_of(&rig, &mut stage, "TreeItem", "orders");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    rig.click(&mut stage, "Tab", "orders");
    if !has(&mut stage, "Button", "Run") {
        rig.click(&mut stage, "Button", "Query");
    }
    rig.click(&mut stage, "Tab", "users");
    rig.network.forget_sent();
    rig.network.gate.hold();
    let run = stage.node("Button", "Run");
    stage.click(&run);
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Button", "Stop"));
    rig.click(&mut stage, "Tab", "orders");
    let run = stage.node("Button", "Run");
    stage.click(&run);
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Button", "Stop"), "it runs as well");
}

/// A table that was scrolled with the pointer stays there when a key is pressed that is not for it,
/// and when the palette or another window gives the focus back.
#[test]
fn a_scrolled_table_stays_where_it_is() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let cell = stage.tree().all("GridCell").next().unwrap().clone();
    stage.click(&cell);
    rig.press(&mut stage, "right");
    let [left, top, ..] = cell.bounds.unwrap();
    stage.scroll((left + 5.0, top + 5.0), (0.0, -700.0));
    let there = ids(&mut stage);
    assert!(!there.contains(&cell.name), "{there:?}");
    rig.press(&mut stage, "secondary-0");
    assert_eq!(ids(&mut stage), there, "a shortcut");
    stage.scroll((left + 5.0, top + 5.0), (0.0, 0.0));
    rig.press(&mut stage, "secondary-k");
    rig.press(&mut stage, "escape");
    assert_eq!(stage.tree().focus_owner().unwrap().role, "Grid");
    assert_eq!(ids(&mut stage), there, "the palette");
    stage.go_away_and_back();
    rig.press(&mut stage, "secondary-0");
    assert_eq!(ids(&mut stage), there, "another window");
}

/// The page that the first click loads comes before the second.
#[test]
fn a_double_click_on_load_more_loads_one_page() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.network.forget_sent();
    let at = stage.node("Button", "Load more");
    for ms in [0, 400] {
        stage.advance(Duration::from_millis(ms));
        stage.click(&at);
        rig.settle(&mut stage);
        assert_eq!(queries(&rig), 1, "after {ms}");
    }
    assert!(
        has(&mut stage, "Button", "Load more"),
        "there is a third page"
    );
    stage.advance(Duration::from_millis(200));
    stage.click(&at);
    rig.settle(&mut stage);
    assert_eq!(queries(&rig), 2);
}

/// The second of two quick presses finds the answer to the first. It asks nobody again, whatever
/// has become of the button meanwhile.
#[test]
fn two_quick_presses_ask_once() {
    covers!(UI: "UX-121");
    let test = |rig: Rig| {
        let mut stage = rig.mount(first());
        rig.open_project(&mut stage, "Shop, live");
        (rig, stage)
    };
    let of_collections = || {
        let rig = stocked();
        rig.network.firestore(|firestore| {
            for at in 0..900 {
                firestore.put(DEFAULT, &format!("more{at:04}/one"), json!({}));
            }
        });
        let mut stage = rig.mount(first());
        browse(&rig, &mut stage, "Shop, live");
        rig.click(&mut stage, "TreeItem", DEFAULT);
        (rig, stage)
    };
    let mut wrong = Vec::new();
    for case in [
        "Test again",
        "Test connection",
        "Test again in the banner",
        "Find emulators again",
        "Load more",
        "List the subcollections again",
        "Calculate",
        "Load more from On this machine",
    ] {
        let (rig, mut stage) = match case {
            "Test again" | "Test connection" => test(furnished()),
            "Test again in the banner" => {
                let rig = stocked();
                let mut stage = rig.mount(first());
                collection(&rig, &mut stage, "users");
                rig.network.answer(Answer::Unreachable);
                rig.click(&mut stage, "Button", "Test connection");
                (rig, stage)
            }
            "Find emulators again" => {
                let rig = furnished();
                let mut stage = rig.mount(first());
                rig.press(&mut stage, "secondary-k");
                stage.enter(">Find emulators");
                rig.settle(&mut stage);
                rig.press(&mut stage, "enter");
                (rig, stage)
            }
            "Load more" => of_collections(),
            "Calculate" => {
                let rig = stocked();
                let mut stage = building(&rig);
                rig.click(&mut stage, "Button", "Add total");
                (rig, stage)
            }
            of_target if of_target.starts_with("Load more from") => {
                let rig = peopled();
                rig.network.emulated(|firestore| {
                    for age in 50..85 {
                        let fields = json!({"age": {"integerValue": age.to_string()}});
                        firestore.put(DEFAULT, &format!("users/more{age}"), fields);
                    }
                });
                rig.set("behavior.firestore_page_size", 10);
                let stage = result(&rig);
                (rig, stage)
            }
            _ => {
                let rig = stocked();
                let mut stage = rig.mount(first());
                collection(&rig, &mut stage, "users");
                select(&rig, &mut stage, "ada", Modifiers::none());
                rig.press(&mut stage, "enter");
                rig.click(&mut stage, "Button", "List subcollections");
                (rig, stage)
            }
        };
        stage.advance(Duration::from_millis(600));
        // The collections go under one another, with the button below the last.
        let lists = case == "Load more";
        if lists {
            stage.scroll((900.0, 400.0), (0.0, -100_000.0));
            stage.settle();
        }
        let tree = stage.tree();
        let name = case.trim_end_matches(" in the banner");
        let at = tree
            .all("Button")
            .filter(|it| {
                it.name == name || (it.name.starts_with(name) && name.ends_with("machine"))
            })
            .last();
        let at = at
            .unwrap_or_else(|| panic!("{case}: {:?}", tree.nodes))
            .clone();
        rig.network.forget_sent();
        // The answer to the first comes later than a second press would be held back for it alone.
        let press = |stage: &mut Stage<AppView>, ms: u64| {
            stage.advance(Duration::from_millis(ms));
            rig.network.gate.hold();
            // The button is further down then, and has the focus.
            if lists && !rig.network.sent().is_empty() {
                stage.press("enter");
            } else {
                stage.click(&at);
            }
            rig.settle(stage);
            stage.advance(Duration::from_millis(600));
            rig.network.gate.release();
            rig.settle(stage);
            rig.network.sent().len()
        };
        let once = press(&mut stage, 0);
        assert!(once > 0, "{case}");
        let twice = press(&mut stage, 0);
        let on_purpose = press(&mut stage, 0);
        if twice != once || on_purpose <= twice {
            wrong.push(format!("{case}: {once}, {twice}, {on_purpose}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The shortcut holds back the second run of one tab, and not the first of another.
#[test]
fn the_shortcut_runs_at_once_in_another_tab() {
    covers!(UI: "UX-121", "UX-349");
    let rig = stocked();
    let mut stage = building(&rig);
    menu_of(&rig, &mut stage, "TreeItem", "orders");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    rig.click(&mut stage, "Tab", "orders");
    if !has(&mut stage, "Button", "Run") {
        rig.click(&mut stage, "Button", "Query");
    }
    rig.network.forget_sent();
    for tab in ["orders", "users"] {
        rig.click(&mut stage, "Tab", tab);
        rig.press(&mut stage, "secondary-enter");
    }
    assert_eq!(queries(&rig), 2);
}

/// A button that is drawn for another project or another tab is not the one that waited there.
#[test]
fn a_button_of_another_place_takes_a_press_at_once() {
    covers!(UI: "UX-121");
    let rig = furnished();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, staging");
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Shop, live");
    rig.network.gate.hold();
    let test = stage.node("Button", "Test connection");
    stage.click(&test);
    rig.click(&mut stage, "Tab", "Shop, staging");
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.network.forget_sent();
    let test = stage.node("Button", "Test connection");
    stage.click(&test);
    rig.settle(&mut stage);
    assert!(!rig.network.sent().is_empty(), "Test connection");

    let rig = stocked();
    let mut stage = building(&rig);
    menu_of(&rig, &mut stage, "TreeItem", "orders");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    rig.click(&mut stage, "Tab", "orders");
    if !has(&mut stage, "Button", "Run") {
        rig.click(&mut stage, "Button", "Query");
    }
    rig.network.gate.hold();
    rig.press(&mut stage, "secondary-enter");
    assert!(has(&mut stage, "Button", "Stop"));
    rig.click(&mut stage, "Tab", "users");
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.network.forget_sent();
    let run = stage.node("Button", "Run");
    stage.click(&run);
    rig.settle(&mut stage);
    assert_eq!(queries(&rig), 1, "Run");
}

/// The second of two presses finds the tab read. The button and the shortcut do the same, so that
/// one after the other is held back too; another tab is not.
#[test]
fn two_quick_refreshes_read_once() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "TreeItem", "orders");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    rig.click(&mut stage, "Tab", "orders");
    let at = stage.node("Button", "Refresh");
    let press = |stage: &mut Stage<AppView>, by_key: bool, ms: u64| {
        stage.advance(Duration::from_millis(ms));
        rig.network.forget_sent();
        if by_key {
            stage.press("secondary-r");
        } else {
            stage.click(&at);
        }
        rig.settle(stage);
        rig.network.sent().len()
    };
    for (first, second) in [(false, false), (true, true), (false, true), (true, false)] {
        let case = format!("by key: {first}, {second}");
        assert!(press(&mut stage, first, 600) > 0, "{case}");
        assert_eq!(press(&mut stage, second, 0), 0, "{case}");
        assert_eq!(press(&mut stage, second, 599), 0, "{case}");
        assert!(press(&mut stage, second, 1) > 0, "{case}, on purpose");
    }
    rig.click(&mut stage, "Tab", "users");
    assert!(press(&mut stage, false, 0) > 0, "another tab");
    rig.click(&mut stage, "Tab", "orders");
    rig.click(&mut stage, "Tab", "users");
    assert_eq!(
        press(&mut stage, true, 0),
        0,
        "the same after a look at another"
    );
}

/// What "Load more" loaded stands in its place in the navigator, where the second press of two
/// opened it.
#[test]
fn a_double_click_on_load_more_in_the_navigator_opens_nothing() {
    covers!(UI: "UX-121");
    let rig = stocked();
    for by_key in [false, true] {
        let mut stage = rig.mount(window(1_280.0, 4_000.0));
        browse(&rig, &mut stage, "Shop, live");
        rig.click(&mut stage, "TreeItem", DEFAULT);
        let orders = stage.node("TreeItem", "orders");
        stage.click(&orders);
        rig.settle(&mut stage);
        stage.press("right");
        rig.settle(&mut stage);
        let tabs = |stage: &mut Stage<AppView>| {
            let tree = stage.tree();
            tree.all("Tab")
                .map(|it| it.name.clone())
                .collect::<Vec<_>>()
        };
        let items = |stage: &mut Stage<AppView>| stage.tree().all("TreeItem").count();
        let (before, few) = (tabs(&mut stage), items(&mut stage));
        let more = stage.node("TreeItem", "Load more");
        stage.click(&more);
        rig.settle(&mut stage);
        assert!(items(&mut stage) > few);
        rig.network.forget_sent();
        let press = |stage: &mut Stage<AppView>, count: usize| {
            if by_key {
                stage.press("enter");
            } else {
                stage.push(more.middle(), MouseButton::Left, Modifiers::none(), count);
                stage.release(more.middle(), MouseButton::Left, Modifiers::none());
            }
            rig.settle(stage);
        };
        press(&mut stage, 2);
        assert_eq!(rig.network.sent(), Vec::<String>::new(), "by key: {by_key}");
        assert_eq!(tabs(&mut stage), before, "by key: {by_key}");
        // It is opened by a press of its own.
        stage.advance(Duration::from_millis(600));
        press(&mut stage, 1);
        assert_ne!(tabs(&mut stage), before, "by key: {by_key}");
    }
}

/// Goes down the open menu to the entry that begins with `name`.
fn down_to(stage: &mut Stage<AppView>, name: &str) {
    for _ in 0..60 {
        let tree = stage.tree();
        let at = tree.active.clone().or_else(|| tree.focus.clone());
        let mut nodes = tree.nodes.iter();
        if nodes.any(|node| Some(&node.id) == at.as_ref() && node.name.starts_with(name)) {
            return;
        }
        stage.press("down");
    }
    panic!("Down does not reach {name}");
}

/// The second of two quick presses of Enter opens nothing, sends nothing and answers nothing in
/// the dialog that the first one opened, whatever has the focus there.
#[test]
fn two_quick_presses_do_not_answer_the_dialog_that_the_first_opened() {
    covers!(UI: "UX-121");
    let mut wrong = Vec::new();
    for name in [
        "Create a document",
        "Duplicate the document…",
        "Page size…",
        "Rename tab…",
        "Save",
        "Remove this field…",
    ] {
        for wait in [0, 150, 400] {
            let rig = stocked();
            let mut stage = if name == "Save" {
                building(&rig)
            } else {
                rig.mount(window(1_280.0, 1_000.0))
            };
            if name != "Save" {
                collection(&rig, &mut stage, "users");
            }
            match name {
                "Duplicate the document…" => {
                    menu_of(&rig, &mut stage, "GridCell", "ada");
                    down_to(&mut stage, name);
                }
                "Page size…" => {
                    rig.click(&mut stage, "Button", "Actions for users");
                    down_to(&mut stage, name);
                }
                "Remove this field…" => {
                    menu_of(&rig, &mut stage, "ColumnHeader", "age");
                    let entry = stage.tree().starting("MenuItem", "In the ").clone();
                    stage.click(&entry);
                    down_to(&mut stage, name);
                }
                "Rename tab…" => {
                    menu_of(&rig, &mut stage, "Tab", "users");
                    down_to(&mut stage, name);
                }
                _ => {
                    let far = (0..200).find(|_| {
                        stage.press("tab");
                        focused(&mut stage) == name
                    });
                    assert!(far.is_some(), "Tab does not reach {name}");
                }
            }
            rig.press_at_once(&mut stage, "enter");
            let open = |stage: &mut Stage<AppView>| {
                let tree = stage.tree();
                let dialog = tree.nodes.iter().find(|node| node.role == "Dialog");
                let shown = |of: &Node| {
                    let inside = tree.nodes.iter().filter(|node| tree.is_inside(node, of));
                    let said = |node: &Node| (node.name.clone(), node.value.clone(), node.invalid);
                    inside.map(said).collect::<Vec<_>>()
                };
                dialog.map(shown)
            };
            let before = open(&mut stage);
            assert!(before.is_some(), "{name} opens no dialog");
            rig.network.forget_sent();
            stage.advance(Duration::from_millis(wait));
            rig.press_at_once(&mut stage, "enter");
            let sent = rig.network.sent().len();
            if sent > 0 || open(&mut stage) != before {
                wrong.push(format!("{name} after {wait} ms: {sent} sent"));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// Enter that is meant for the dialog acts: once it was there for a moment, or at once after
/// something was typed or pressed in it.
#[test]
fn enter_answers_a_dialog_on_purpose() {
    covers!(UI: "UX-121");
    for how in [
        "after a moment",
        "typed",
        "pasted",
        "erased",
        "tab",
        "pressed",
    ] {
        let rig = stocked();
        let mut stage = rig.mount(window(1_280.0, 3_000.0));
        collection(&rig, &mut stage, "users");
        presses(&rig, &mut stage, "Create a document");
        assert_eq!(focused(&mut stage), "Document ID");
        match how {
            "after a moment" => stage.advance(Duration::from_millis(600)),
            "typed" => stage.enter("x"),
            "pasted" => {
                stage.set_clipboard("x");
                stage.press("ctrl-v");
            }
            "erased" => stage.press("backspace"),
            "tab" => stage.press("tab shift-tab"),
            _ => {
                let field = stage.node("TextInput", "Document ID");
                stage.click(&field);
            }
        }
        rig.press_at_once(&mut stage, "enter");
        assert_eq!(rig.network.commits(), 1, "{how}");
    }
}

#[test]
fn a_name_that_is_pasted_is_taken_with_enter_at_once() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "Tab", "users");
    down_to(&mut stage, "Rename tab…");
    rig.press_at_once(&mut stage, "enter");
    assert!(stage.tree().all("Dialog").next().is_some());
    stage.set_clipboard("People");
    rig.press_at_once(&mut stage, "ctrl-a ctrl-v enter");
    assert!(stage.tree().all("Dialog").next().is_none());
    assert!(has(&mut stage, "Tab", "People"));
}

/// However long Enter is pressed again and again, it answers nothing that nobody has read.
#[test]
fn a_run_of_enters_writes_nothing() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 3_000.0));
    collection(&rig, &mut stage, "users");
    presses(&rig, &mut stage, "Create a document");
    for wait in [300, 300, 300, 599] {
        stage.advance(Duration::from_millis(wait));
        rig.press_at_once(&mut stage, "enter");
        assert_eq!(rig.network.commits(), 0);
    }
    stage.advance(Duration::from_millis(600));
    rig.press_at_once(&mut stage, "enter");
    assert_eq!(rig.network.commits(), 1);
}

/// The second press on "Go on" does not write what was typed before the question.
#[test]
fn a_dialog_that_goes_on_after_a_question_waits_again() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 3_000.0));
    collection(&rig, &mut stage, "users");
    presses(&rig, &mut stage, "Create a document");
    stage.enter("gita");
    rig.press(&mut stage, "escape");
    assert!(says(&mut stage, "Drop what you typed?"));
    // By keyboard, as the second press of a double click has nothing under it.
    let far = (0..20).find(|_| {
        stage.press("tab");
        focused(&mut stage) == "Go on"
    });
    assert!(far.is_some(), "Tab does not reach it");
    stage.press("enter");
    assert_eq!(focused(&mut stage), "Document ID");
    rig.press_at_once(&mut stage, "enter");
    assert_eq!(rig.network.commits(), 0);
    assert!(has(&mut stage, "Dialog", "Create a document in users"));
    rig.press(&mut stage, "enter");
    assert_eq!(rig.network.commits(), 1);
}

/// Presses Enter, or clicks at `at` as the click number `count` of a double click.
fn presses_at(rig: &Rig, stage: &mut Stage<AppView>, at: (f32, f32), by_key: bool, count: usize) {
    if by_key {
        stage.press("enter");
    } else {
        stage.push(at, MouseButton::Left, Modifiers::none(), count);
        stage.release(at, MouseButton::Left, Modifiers::none());
    }
    rig.settle(stage);
}

/// Goes on with Tab to the control whose name begins with `name`.
fn tab_to(stage: &mut Stage<AppView>, name: &str) {
    let there = (0..300).any(|_| {
        stage.press("tab");
        focused(stage).starts_with(name)
    });
    assert!(there, "Tab does not reach {name}");
}

/// "Redo" comes where "Undo" was, in another notice. It is not meant by the second press.
#[test]
fn two_quick_presses_on_undo_do_not_ask_to_redo() {
    covers!(UI: "UX-121");
    for by_key in [false, true] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        act(&rig, &mut stage, "berto", "Delete the document…");
        rig.click(&mut stage, "Button", "Delete the document");
        assert!(held(&rig, "users/berto").is_none());
        stage.advance(Duration::from_millis(600));
        let undo = last(&mut stage, "Button", "Undo");
        if by_key {
            tab_to(&mut stage, "Undo");
        }
        presses_at(&rig, &mut stage, undo.middle(), by_key, 1);
        assert!(held(&rig, "users/berto").is_some(), "by key: {by_key}");
        let redo = last(&mut stage, "Button", "Redo");
        let [left, top, right, bottom] = redo.bounds.unwrap();
        let (x, y) = undo.middle();
        assert!((left..right).contains(&x) && (top..bottom).contains(&y));
        rig.network.forget_sent();
        for wait in [0, 599] {
            stage.advance(Duration::from_millis(wait));
            presses_at(&rig, &mut stage, undo.middle(), by_key, 2);
            assert_eq!(rig.network.sent(), Vec::<String>::new(), "by key: {by_key}");
            assert!(!says(&mut stage, "again?"), "by key: {by_key}, {wait}");
        }
        stage.advance(Duration::from_millis(600));
        if by_key {
            tab_to(&mut stage, "Redo");
        }
        presses_at(&rig, &mut stage, undo.middle(), by_key, 1);
        assert!(says(&mut stage, "Make the change of 1 document again?"));
    }
}

/// A row is opened or asked once by two quick presses, as a button is.
#[test]
fn two_quick_presses_on_a_row_ask_once() {
    covers!(UI: "UX-121");
    let mut wrong = Vec::new();
    for (role, name) in [
        ("Button", ADDRESS),
        ("Button", "Shop, live"),
        ("Button", "Collection users"),
        ("TreeItem", "orders"),
        ("GridCell", "ada"),
    ] {
        for by_key in [false, true] {
            if name == "ada" && !by_key {
                // The first click only selects it, and the second one opens it.
                continue;
            }
            let press = |presses: usize| {
                let rig = if name == ADDRESS {
                    let rig = Rig::open();
                    rig.sign_in();
                    rig
                } else {
                    stocked()
                };
                let mut stage = rig.mount(first());
                match (role, name) {
                    ("GridCell", _) => collection(&rig, &mut stage, "users"),
                    ("TreeItem", _) | (_, "Collection users") => {
                        browse(&rig, &mut stage, "Shop, live");
                        rig.click(&mut stage, "TreeItem", DEFAULT);
                    }
                    _ => {}
                }
                stage.advance(Duration::from_millis(600));
                let at = stage.tree().starting(role, name).middle();
                if by_key {
                    match role {
                        "GridCell" => select(&rig, &mut stage, name, Modifiers::none()),
                        "TreeItem" => {
                            let there = (0..40).any(|_| {
                                stage.press("down");
                                focused(&mut stage) == name
                            });
                            assert!(there);
                        }
                        _ => tab_to(&mut stage, name),
                    }
                }
                rig.network.forget_sent();
                for count in 1..=presses {
                    presses_at(&rig, &mut stage, at, by_key, count);
                }
                let tree = stage.tree();
                let there = tree.nodes.iter();
                let there =
                    there.filter(|it| matches!(it.role.as_str(), "Tab" | "Dialog" | "Heading"));
                let there: Vec<String> = there.map(|it| it.name.clone()).collect();
                (rig.network.sent(), there)
            };
            let (once, twice) = (press(1), press(2));
            if once != twice {
                wrong.push(format!("{name}, by key: {by_key}: {once:?}, {twice:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The account's row lists its projects again when that is asked for on purpose.
#[test]
fn a_row_takes_a_press_after_a_moment() {
    covers!(UI: "UX-121");
    for by_key in [false, true] {
        let rig = Rig::open();
        rig.sign_in();
        let mut stage = rig.mount(first());
        let at = stage.tree().starting("Button", ADDRESS).middle();
        if by_key {
            tab_to(&mut stage, ADDRESS);
        }
        let mut press = |ms: u64| {
            stage.advance(Duration::from_millis(ms));
            rig.network.forget_sent();
            presses_at(&rig, &mut stage, at, by_key, 1);
            !rig.network.sent().is_empty()
        };
        // One that is held back lets the time begin again.
        let done = [press(600), press(0), press(599), press(1), press(600)];
        let expected = [true, false, false, false, true];
        assert_eq!(done, expected, "by key: {by_key}");
    }
}

/// A refresh that was refused is asked for again at once, and one of something else that the tab
/// shows by now is no second one. What was opened a moment ago is not read again.
#[test]
fn a_refresh_is_held_back_only_after_one_that_read() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let mood = |mood: Mood| rig.network.firestore(|firestore| firestore.mood = mood);
    let refresh = |stage: &mut Stage<AppView>| {
        rig.network.forget_sent();
        stage.press("secondary-r");
        rig.settle(stage);
        !rig.network.sent().is_empty()
    };
    stage.advance(Duration::from_millis(600));
    mood(Mood::Refuses);
    assert!(refresh(&mut stage));
    assert!(refresh(&mut stage), "the first was refused");
    mood(Mood::Answers);
    assert!(refresh(&mut stage), "the second was refused");
    assert!(!refresh(&mut stage), "the third read");
    // Another place in the same tab.
    let orders = stage.node("TreeItem", "orders");
    stage.click(&orders);
    rig.settle(&mut stage);
    assert!(refresh(&mut stage), "another place");
    assert!(!refresh(&mut stage));
    // "Load" reads what the tab goes back to.
    rig.click(&mut stage, "Button", "Back");
    let load = stage.node("Button", "Load");
    stage.click(&load);
    rig.settle(&mut stage);
    assert!(!refresh(&mut stage), "it was loaded just now");
    stage.advance(Duration::from_millis(600));
    assert!(refresh(&mut stage));
}

/// The buttons know from the engine that a press began something, also where the answer is there
/// before the next frame.
#[test]
fn the_buttons_are_told_what_the_engine_begins() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let begun = |stage: &mut Stage<AppView>| stage.change(|_, _, cx| button::begun(cx)).unwrap();
    let before = begun(&mut stage);
    // It is there already.
    select(&rig, &mut stage, "ada", Modifiers::none());
    assert_eq!(begun(&mut stage), before);
    stage.press("secondary-r");
    rig.settle(&mut stage);
    assert!(begun(&mut stage) > before);
}

/// The second click comes before the next frame, so that the button is still drawn as it was.
#[test]
fn a_press_before_the_next_frame_asks_nothing_again() {
    covers!(UI: "UX-121");
    let mut wrong = Vec::new();
    for name in [
        "Run",
        "Calculate",
        "Load more",
        "Test connection",
        "Load",
        "Test again",
    ] {
        let sent = |clicks: usize| {
            let rig = if name.starts_with("Test") {
                furnished()
            } else {
                stocked()
            };
            let mut stage = match name {
                "Run" | "Calculate" => building(&rig),
                _ => rig.mount(first()),
            };
            match name {
                "Run" => {}
                "Calculate" => rig.click(&mut stage, "Button", "Add total"),
                "Load more" => collection(&rig, &mut stage, "orders"),
                "Load" => {
                    collection(&rig, &mut stage, "users");
                    let orders = stage.node("TreeItem", "orders");
                    stage.click(&orders);
                    rig.settle(&mut stage);
                    rig.click(&mut stage, "Button", "Back");
                }
                _ => rig.open_project(&mut stage, "Shop, live"),
            }
            stage.advance(Duration::from_millis(600));
            let (x, y) = stage.node("Button", name).middle();
            stage.point_at((x, y));
            rig.network.forget_sent();
            stage.change(|_, window, cx| {
                window.defer(cx, move |window, cx| {
                    let (button, position) = (MouseButton::Left, point(px(x), px(y)));
                    for click_count in 1..=clicks {
                        let down = MouseDownEvent {
                            button,
                            position,
                            click_count,
                            ..MouseDownEvent::default()
                        };
                        window.dispatch_event(PlatformInput::MouseDown(down), cx);
                        let up = MouseUpEvent {
                            button,
                            position,
                            click_count,
                            ..MouseUpEvent::default()
                        };
                        window.dispatch_event(PlatformInput::MouseUp(up), cx);
                    }
                });
            });
            rig.settle(&mut stage);
            rig.network.sent().len()
        };
        let (once, twice) = (sent(1), sent(2));
        if once == 0 || twice != once {
            wrong.push(format!("{name}: {once}, {twice}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// "Try again" in the navigator gives way to what it does and comes back under the same ID.
#[test]
fn two_quick_presses_on_try_again_in_the_navigator_ask_once() {
    covers!(UI: "UX-121");
    for by_key in [false, true] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        browse(&rig, &mut stage, "Shop, live");
        rig.network
            .firestore(|firestore| firestore.mood = Mood::Refuses);
        rig.click(&mut stage, "TreeItem", DEFAULT);
        let again = stage.node("TreeItem", "Try again").middle();
        if by_key {
            let there = (0..40).any(|_| {
                stage.press("down");
                focused(&mut stage) == "Try again"
            });
            assert!(there);
        }
        stage.advance(Duration::from_millis(600));
        rig.network.forget_sent();
        rig.network.gate.hold();
        presses_at(&rig, &mut stage, again, by_key, 1);
        assert!(!has(&mut stage, "TreeItem", "Try again"));
        rig.network.gate.release();
        rig.settle(&mut stage);
        assert!(has(&mut stage, "TreeItem", "Try again"));
        let once = rig.network.sent().len();
        assert!(once > 0);
        if by_key {
            // The focus went to the line that says why.
            stage.press("down");
            assert_eq!(focused(&mut stage), "Try again");
        }
        presses_at(&rig, &mut stage, again, by_key, 2);
        assert_eq!(rig.network.sent().len(), once, "by key: {by_key}");
        stage.advance(Duration::from_millis(600));
        presses_at(&rig, &mut stage, again, by_key, 1);
        assert!(rig.network.sent().len() > once, "by key: {by_key}");
    }
}

/// Where Enter closes or opens something and the focus moves by that, the second of two quick
/// presses does nothing to what has the focus then: it would open the document of the current row,
/// which is a read and another view.
#[test]
fn a_second_enter_does_nothing_where_the_first_one_moved_the_focus() {
    covers!(UI: "UX-121");
    let mut wrong = Vec::new();
    for name in [
        "Cancel",
        "Delete the document",
        "Close",
        "Close the details",
        "Close Find",
        "Copy path",
        "Load more: orders",
        "orders",
    ] {
        let press = |waits: &[u64]| {
            let in_panels = matches!(name, "Close Find" | "Load more: orders" | "orders");
            let rig = if in_panels { deep() } else { stocked() };
            let mut stage = if in_panels {
                panels(&rig, window(1_600.0, 900.0))
            } else {
                let mut stage = rig.mount(first());
                collection(&rig, &mut stage, "users");
                select(&rig, &mut stage, "berto", Modifiers::none());
                stage
            };
            match name {
                "Cancel" | "Delete the document" => {
                    rig.press(&mut stage, "delete");
                    tab_to(&mut stage, name);
                }
                "Close" => {
                    rig.press(&mut stage, "shift-space");
                    tab_to(&mut stage, name);
                }
                "Close the details" => {
                    rig.click(&mut stage, "Button", "Details");
                    select(&rig, &mut stage, "berto", Modifiers::none());
                    tab_to(&mut stage, name);
                }
                "Close Find" => {
                    choose(&rig, &mut stage, "ada");
                    rig.press(&mut stage, "secondary-f");
                    tab_to(&mut stage, name);
                }
                "Copy path" => {
                    menu_of(&rig, &mut stage, "GridCell", "berto");
                    down_to(&mut stage, name);
                }
                _ => {
                    choose(&rig, &mut stage, "ada");
                    if name == "orders" {
                        rig.press(&mut stage, "right");
                        let there = (0..40).any(|_| {
                            stage.press("down");
                            focused(&mut stage).starts_with(name)
                        });
                        assert!(there);
                    } else {
                        choose(&rig, &mut stage, "orders");
                        tab_to(&mut stage, name);
                    }
                }
            }
            stage.advance(Duration::from_millis(600));
            rig.network.forget_sent();
            for wait in waits {
                stage.advance(Duration::from_millis(*wait));
                rig.press_at_once(&mut stage, "enter");
            }
            let tree = stage.tree();
            let shown = tree.nodes.iter().filter(|it| {
                matches!(it.role.as_str(), "Tab" | "Dialog" | "AlertDialog" | "Group")
            });
            let shown: Vec<String> = shown.map(|it| it.name.clone()).collect();
            (rig.network.sent(), shown, focused(&mut stage))
        };
        let once = press(&[0]);
        // A run that is longer than the time as well.
        for waits in [&[0, 0][..], &[0, 300, 300, 300]] {
            let more = press(waits);
            if once != more {
                wrong.push(format!("{name}, {waits:?}: {once:?}, {more:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What has the focus takes Enter at once after another key, and after a moment without one.
#[test]
fn a_list_is_gone_through_with_enter_and_the_arrows() {
    covers!(UI: "UX-121");
    let rig = deep();
    let mut stage = panels(&rig, window(1_600.0, 900.0));
    choose(&rig, &mut stage, "ada");
    rig.press(&mut stage, "right");
    let there = (0..40).any(|_| {
        stage.press("down");
        focused(&mut stage).starts_with("orders")
    });
    assert!(there);
    // Enter leads to the panel of the collection, where a document has the focus.
    let shown = tabs(&mut stage);
    rig.press_at_once(&mut stage, "enter");
    assert_eq!(in_use(&mut stage), "orders");
    rig.press_at_once(&mut stage, "enter");
    assert_eq!(tabs(&mut stage), shown, "the second of two quick presses");
    // A key that moves there makes Enter one for it.
    rig.press_at_once(&mut stage, "down enter");
    assert_ne!(tabs(&mut stage), shown, "after an arrow key");
}

/// A space is a letter of a text, also at once in the field to which Enter moved the focus.
#[test]
fn a_space_is_typed_where_enter_moved_the_focus() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    presses(&rig, &mut stage, "Create a document");
    assert_eq!(focused(&mut stage), "Document ID");
    stage.change(|_, window, cx| {
        window.defer(cx, |window, cx| {
            let space = Keystroke::parse("space").unwrap();
            window.dispatch_keystroke(space, cx);
        });
    });
    rig.settle(&mut stage);
    let id = stage.node("TextInput", "Document ID").value;
    assert!(id.ends_with(' '), "{id:?}");
}

/// What the editor holds: the names and the values, from top to bottom.
fn written(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let typed = tree.all("TextInput");
    let typed = typed.filter(|it| it.name == "Value" || it.name.starts_with("Name of"));
    typed.map(|it| it.value.clone()).collect()
}

/// Every button in the row of a field or of a value acts on what the row holds. Where another value
/// comes to that row by the first of two quick presses, the second one does nothing to it.
#[test]
fn two_quick_presses_change_one_value() {
    covers!(UI: "UX-121");
    let text = |text: &str| json!({ "stringValue": text });
    let texts = || ["a", "b", "c", "d", "e"].map(text);
    let mut wrong = Vec::new();
    for (name, moved) in [
        ("Remove list[0]", None),
        ("Remove list[2]", None),
        ("Move list[4] up", Some(["a", "b", "e", "c", "d"])),
        ("Move list[0] down", Some(["b", "c", "a", "d", "e"])),
        ("Insert a value before list[1]", None),
        ("Remove map.a", None),
        ("Remove aa", None),
    ] {
        for by_key in [false, true] {
            let rig = stocked();
            let [a, b, c, d, e] = texts();
            let map = json!({ "mapValue": { "fields": { "a": a, "b": b, "c": c, "d": d } } });
            let list = json!({ "arrayValue": { "values": texts() } });
            rig.network.firestore(|firestore| {
                let fields = json!({ "aa": e, "ab": text("f"), "ac": text("g"), "ad": text("i"),
                    "list": list, "map": map });
                firestore.put(DEFAULT, "users/ada", fields);
            });
            let mut stage = editing(&rig, "ada");
            // What says how much changed and was removed is there before, so that it moves no row.
            editing::types(&rig, &mut stage, "ac", "Value", "h");
            rig.click(&mut stage, "Button", "Remove ad");
            let at = stage.node("Button", name).middle();
            if by_key {
                tab_to(&mut stage, name);
            }
            stage.advance(Duration::from_millis(600));
            let before = written(&mut stage);
            presses_at(&rig, &mut stage, at, by_key, 1);
            let once = written(&mut stage);
            assert_ne!(before, once, "{name}, by key: {by_key}");
            // The same button of another value is at that place now.
            let verb = name.split(' ').next().unwrap();
            let tree = stage.tree();
            let mut there = tree.all("Button").filter(|it| it.name.starts_with(verb));
            let is_there = there.any(|it| {
                let [left, top, right, bottom] = it.bounds.unwrap();
                (left..right).contains(&at.0) && (top..bottom).contains(&at.1)
            });
            assert!(is_there, "{name}, by key: {by_key}");
            // A run that is longer than the time as well.
            for (wait, count) in [(0, 2), (300, 3), (300, 4), (300, 5)] {
                stage.advance(Duration::from_millis(wait));
                presses_at(&rig, &mut stage, at, by_key, count);
                let now = written(&mut stage);
                if now != once {
                    wrong.push(format!(
                        "{name}, {by_key}, press {count}: {once:?}, {now:?}"
                    ));
                    break;
                }
            }
            // After a moment it is one that is wanted. With the keyboard the focus stays on the
            // button that moves the same value on, and else went to a value.
            stage.advance(Duration::from_millis(600));
            if by_key && moved.is_none() {
                tab_to(&mut stage, verb);
            }
            presses_at(&rig, &mut stage, at, by_key, 1);
            let slowly = written(&mut stage);
            if slowly == once {
                wrong.push(format!("{name}, {by_key}: a later press does nothing"));
            }
            if let Some(moved) = moved.filter(|_| by_key) {
                assert!(
                    slowly.windows(5).any(|it| it == moved),
                    "{name}: {slowly:?}"
                );
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A double click opens a row of a table when both clicks were on it. One before them does not count,
/// where the first of the two was on something that lay over the row.
#[test]
fn a_double_click_opens_what_both_clicks_were_on() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let row = stage.tree().starting("GridCell", "berto");
    let [left, top, _, bottom] = row.bounds.unwrap();
    let y = (top + bottom) / 2.0;
    let tree = stage.tree();
    let beside = tree.all("GridCell").filter_map(|it| it.bounds);
    let beside = beside.filter(|at| at[1] == top && at[0] > left);
    let beside = beside.map(|at| (at[0] + 20.0, y)).next().unwrap();
    let shows = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let others = tree.nodes.iter().filter(|it| it.role != "GridCell");
        let others: Vec<String> = others.map(|it| it.name.clone()).collect();
        (rig.network.sent(), others, focused(stage))
    };
    // The ID, which opens the document, and another column, whose cell is edited.
    for at in [row.middle(), beside] {
        stage.advance(Duration::from_millis(600));
        presses_at(&rig, &mut stage, at, false, 1);
        stage.press("delete");
        rig.settle(&mut stage);
        stage.advance(Duration::from_millis(600));
        rig.network.forget_sent();
        let cancel = stage.node("Button", "Cancel").middle();
        presses_at(&rig, &mut stage, cancel, false, 1);
        assert!(!has(&mut stage, "Button", "Cancel"));
        let before = shows(&mut stage);
        presses_at(&rig, &mut stage, at, false, 2);
        assert_eq!(shows(&mut stage), before);
        stage.advance(Duration::from_millis(600));
        presses_at(&rig, &mut stage, at, false, 1);
        presses_at(&rig, &mut stage, at, false, 2);
        assert_ne!(shows(&mut stage), before, "a double click opens it");
        rig.click(&mut stage, "TreeItem", "users");
    }
}

/// A read that broke off, or one that was stopped, is not begun again by a quick press when
/// documents came with it: they are counted.
#[test]
fn a_refresh_that_brought_documents_is_not_repeated_at_once() {
    covers!(UI: "UX-121");
    for (mood, expected) in [
        (Mood::Breaks(2), 1),
        (Mood::Breaks(0), 5),
        (Mood::Refuses, 5),
        (Mood::Answers, 1),
    ] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        // What is there already was read before the first of them, or came with one that broke off.
        for _ in 0..2 {
            stage.advance(Duration::from_millis(600));
            rig.network.firestore(|firestore| firestore.mood = mood);
            rig.network.forget_sent();
            for _ in 0..5 {
                stage.press("secondary-r");
                rig.settle(&mut stage);
            }
            assert_eq!(queries(&rig), expected, "{mood:?}");
        }
    }
}

/// The same goes for the lists of a database and for a document, which are answered whole or not.
#[test]
fn a_refresh_of_a_list_or_a_document_is_repeated_once_it_was_refused() {
    covers!(UI: "UX-121");
    for is_document in [false, true] {
        for (mood, expected) in [(Mood::Refuses, 3), (Mood::Answers, 1)] {
            let rig = stocked();
            let mut stage = rig.mount(first());
            collection(&rig, &mut stage, "users");
            if is_document {
                select(&rig, &mut stage, "ada", Modifiers::none());
                rig.press(&mut stage, "enter");
            } else {
                rig.click(&mut stage, "TreeItem", DEFAULT);
            }
            stage.advance(Duration::from_millis(600));
            rig.network.firestore(|firestore| firestore.mood = mood);
            rig.network.forget_sent();
            for _ in 0..3 {
                stage.press("secondary-r");
                rig.settle(&mut stage);
            }
            let sent = rig.network.sent();
            assert_eq!(sent.len(), expected, "{is_document}, {mood:?}: {sent:?}");
        }
    }
}

/// The next tab comes in the place of the one that is closed by its cross. A double click closes
/// one tab, and asks nothing about the changes of the other.
#[test]
fn a_double_click_on_the_cross_of_a_tab_closes_one() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "orders");
    let users = stage.node("TreeItem", "users").middle();
    stage.click_with(users, MouseButton::Middle, Modifiers::none());
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Details");
    editing::select(&rig, &mut stage, "ada");
    rig.click(&mut stage, "Button", "Edit");
    editing::types(&rig, &mut stage, "age", "Value", "37");
    let teams = stage.node("TreeItem", "teams").middle();
    stage.click_with(teams, MouseButton::Middle, Modifiers::none());
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage), ["Shop, live", "orders", "users", "teams"]);
    let cross = |stage: &mut Stage<AppView>, tab: &str| {
        let [_, top, right, bottom] = stage.node("Tab", tab).bounds.unwrap();
        (right - 16.0, (top + bottom) / 2.0)
    };
    let asks = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.nodes.iter().any(|it| it.role.ends_with("Dialog"))
    };
    let at = cross(&mut stage, "orders");
    stage.advance(Duration::from_millis(600));
    for count in 1..=2 {
        presses_at(&rig, &mut stage, at, false, count);
        assert_eq!(
            tabs(&mut stage),
            ["Shop, live", "users", "teams"],
            "{count}"
        );
        assert!(!asks(&mut stage), "{count}");
    }
    let there = cross(&mut stage, "users");
    assert!((there.0 - at.0).abs() < 12.0, "{there:?}, {at:?}");
    assert!(editing::is_unsaved(&mut stage, "users"));
    // That tab is closed after a question alone, which a double click does not answer.
    stage.advance(Duration::from_millis(600));
    for count in 1..=2 {
        presses_at(&rig, &mut stage, at, false, count);
        assert!(asks(&mut stage), "{count}");
    }
    assert!(editing::is_unsaved(&mut stage, "users"));
    // Where nothing is asked, the next one stays as well.
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    for name in ["users", "teams"] {
        let item = stage.node("TreeItem", name).middle();
        stage.click_with(item, MouseButton::Middle, Modifiers::none());
        rig.settle(&mut stage);
    }
    let at = cross(&mut stage, "orders");
    stage.advance(Duration::from_millis(600));
    for (wait, count) in [(0, 1), (0, 2), (600, 1)] {
        stage.advance(Duration::from_millis(wait));
        presses_at(&rig, &mut stage, at, false, count);
        let expected: &[&str] = if wait == 0 {
            &["Shop, live", "users", "teams"]
        } else {
            &["Shop, live", "teams"]
        };
        assert_eq!(tabs(&mut stage), expected);
    }
}

/// Clicks `times` times at `at`, `wait` milliseconds apart, as a system counts them that takes two
/// clicks within half a second for a double click.
fn steadily(
    rig: &Rig,
    stage: &mut Stage<AppView>,
    at: (f32, f32),
    button: MouseButton,
    (wait, times): (u64, usize),
) {
    stage.advance(Duration::from_millis(600));
    for number in 1..=times {
        let count = if wait < 500 { number } else { 1 };
        stage.push(at, button, Modifiers::none(), count);
        stage.release(at, button, Modifiers::none());
        rig.settle(stage);
        stage.advance(Duration::from_millis(wait));
    }
}

/// Steady clicks on one place close one tab after the other, by the cross and by the middle button.
/// Of a double click the first one counts alone.
#[test]
fn steady_clicks_close_one_tab_after_the_other() {
    covers!(UI: "UX-121");
    for button in [MouseButton::Left, MouseButton::Middle] {
        for (wait, times, left) in [(100, 2, 4), (250, 4, 2), (590, 4, 1)] {
            let rig = stocked();
            rig.network.firestore(|firestore| {
                for name in ["ta", "tb", "tc", "td", "te"] {
                    firestore.put(DEFAULT, &format!("{name}/one"), json!({}));
                }
            });
            let mut stage = rig.mount(first());
            collection(&rig, &mut stage, "ta");
            for name in ["tb", "tc", "td", "te"] {
                let item = stage.node("TreeItem", name).middle();
                stage.click_with(item, MouseButton::Middle, Modifiers::none());
                rig.settle(&mut stage);
            }
            let [_, top, right, bottom] = stage.node("Tab", "ta").bounds.unwrap();
            let at = (right - 16.0, f32::midpoint(top, bottom));
            steadily(&rig, &mut stage, at, button, (wait, times));
            let open = tabs(&mut stage);
            let open = open.iter().filter(|name| name.starts_with('t')).count();
            assert_eq!(open, left, "{button:?}, every {wait} ms");
        }
    }
}

/// The same goes for the parts of a query, which are only written, and for the values of its start.
#[test]
fn steady_clicks_remove_one_part_of_a_query_after_the_other() {
    covers!(UI: "UX-121");
    let buttons = |stage: &mut Stage<AppView>, name: &str| {
        let tree = stage.tree();
        let all = tree.all("Button").filter(|it| it.name.starts_with(name));
        all.map(Node::middle).collect::<Vec<_>>()
    };
    let goes = |rig: &Rig, stage: &mut Stage<AppView>, name: &str| {
        for (wait, times, gone) in [(100, 2, 1), (250, 3, 2)] {
            let there = buttons(stage, name);
            steadily(rig, stage, there[0], MouseButton::Left, (wait, times));
            let left = buttons(stage, name);
            let went = there.len().checked_sub(left.len());
            assert_eq!(went, Some(gone), "{name}, every {wait} ms");
        }
    };
    let rig = stocked();
    for (add, remove) in [
        ("Add condition", "Remove the condition"),
        ("Add group", "Remove the group"),
        ("Add order", "Remove the order"),
        ("Add field", "Return this field no more"),
        ("Add total", "Remove the total"),
    ] {
        let mut stage = building(&rig);
        rig.adapt(&mut stage, window(1_280.0, 1_600.0));
        for _ in 0..4 {
            // A group has the button too, above that of the query.
            let at = *buttons(&mut stage, add).last().unwrap();
            stage.click_with(at, MouseButton::Left, Modifiers::none());
            rig.settle(&mut stage);
        }
        goes(&rig, &mut stage, remove);
    }
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Columns");
    for name in ["aa", "ab", "ac", "ad"] {
        let field = stage.node("TextInput", "Add a column");
        stage.click(&field);
        stage.enter(&format!("address.{name}"));
        rig.press(&mut stage, "enter");
    }
    goes(&rig, &mut stage, "Remove address.");
}

/// The button stays where it is while the other values of a start grow into the room of the one that
/// went. Two quick presses take one value.
#[test]
fn two_quick_presses_remove_one_value_of_a_start() {
    covers!(UI: "UX-121");
    for by_key in [true, false] {
        let rig = stocked();
        let mut stage = building(&rig);
        rig.adapt(&mut stage, window(1_500.0, 1_600.0));
        for _ in 0..4 {
            rig.click(&mut stage, "Button", "Add order");
        }
        rig.click(&mut stage, "Button", "Add a start");
        for _ in 0..2 {
            rig.click(&mut stage, "Button", "Value of the next order");
        }
        let name = "Remove the last value";
        let fields = |stage: &mut Stage<AppView>| stage.tree().all("TextInput").count();
        let before = fields(&mut stage);
        let at = stage.node("Button", name).middle();
        if by_key {
            tab_to(&mut stage, name);
        }
        stage.advance(Duration::from_millis(600));
        for count in 1..=2 {
            presses_at(&rig, &mut stage, at, by_key, count);
            let gone = before.checked_sub(fields(&mut stage));
            assert_eq!(gone, Some(1), "by key: {by_key}, {count}");
            let now = stage.node("Button", name).middle();
            assert!((now.0 - at.0).abs() < 1.0, "{now:?}, {at:?}");
            assert!((now.1 - at.1).abs() < 1.0, "{now:?}, {at:?}");
        }
    }
}

/// "Replace the other one" takes a field away. Where three have one name, a double click takes one of
/// them, and a later press the next.
#[test]
fn two_quick_presses_replace_one_field_of_the_same_name() {
    covers!(UI: "UX-121", "FS-084");
    for by_key in [false, true] {
        let rig = stocked();
        let text = |text: &str| json!({ "stringValue": text });
        rig.network.firestore(|firestore| {
            let fields = json!({ "aa": text("a"), "ab": text("b"), "ac": text("c"),
                "ad": text("d") });
            firestore.put(DEFAULT, "users/ada", fields);
        });
        let mut stage = editing(&rig, "ada");
        for name in ["ab", "ac"] {
            editing::types(&rig, &mut stage, name, &format!("Name of {name}"), "aa");
        }
        rig.click(&mut stage, "Button", "Remove ad");
        let name = "Replace the other one";
        let at = |stage: &mut Stage<AppView>| {
            let tree = stage.tree();
            let button = tree.all("Button").find(|it| it.name == name).unwrap();
            button.middle()
        };
        let place = at(&mut stage);
        if by_key {
            tab_to(&mut stage, name);
        }
        stage.advance(Duration::from_millis(600));
        assert_eq!(written(&mut stage), ["aa", "a", "aa", "b", "aa", "c"]);
        for (wait, count) in [(0, 1), (0, 2), (300, 3), (300, 4), (300, 5)] {
            stage.advance(Duration::from_millis(wait));
            presses_at(&rig, &mut stage, place, by_key, count);
            let now = written(&mut stage);
            assert_eq!(now.len(), 4, "{by_key}, press {count}: {now:?}");
        }
        stage.advance(Duration::from_millis(600));
        if by_key {
            tab_to(&mut stage, name);
        }
        let place = at(&mut stage);
        presses_at(&rig, &mut stage, place, by_key, 1);
        assert_eq!(written(&mut stage).len(), 2, "by key: {by_key}");
    }
}

/// What came in answer has arrived, also where it is not what was asked for or too large to be taken:
/// quick presses of the shortcut read a collection, a list and a document once.
#[test]
fn an_answer_that_cannot_be_shown_is_not_asked_for_again_at_once() {
    covers!(UI: "UX-121");
    for mood in [Mood::Garbles, Mood::Overflows] {
        for place in ["a collection", "a list", "a document"] {
            let rig = stocked();
            let mut stage = rig.mount(first());
            collection(&rig, &mut stage, "users");
            if place == "a list" {
                rig.click(&mut stage, "TreeItem", DEFAULT);
            }
            if place == "a document" {
                select(&rig, &mut stage, "ada", Modifiers::none());
                rig.press(&mut stage, "enter");
            }
            rig.network.firestore(|firestore| firestore.mood = mood);
            // The first one, and one after it failed.
            for _ in 0..2 {
                stage.advance(Duration::from_millis(600));
                rig.network.forget_sent();
                for _ in 0..3 {
                    stage.press("secondary-r");
                    rig.settle(&mut stage);
                }
                let sent = rig.network.sent();
                assert_eq!(sent.len(), 1, "{place}, {mood:?}: {sent:?}");
            }
        }
    }
}

/// A document that holds what this version does not know has arrived, and its read is counted: quick
/// presses of the shortcut read it once.
#[test]
fn a_document_that_cannot_be_read_is_not_asked_for_again_at_once() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.network.firestore(|firestore| {
        let fields = json!({ "heldField": { "heldType": "heldText" } });
        firestore.put(DEFAULT, "users/ada", fields);
    });
    // The first one, and one after it failed.
    for _ in 0..2 {
        stage.advance(Duration::from_millis(600));
        rig.network.forget_sent();
        for _ in 0..4 {
            stage.press("secondary-r");
            rig.settle(&mut stage);
        }
        let sent = rig.network.sent();
        assert_eq!(sent.len(), 1, "{sent:?}");
    }
}
