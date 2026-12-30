//! The menu of a tab, which acts on the tab it was opened on and on no other; where the focus is
//! after the dialogs that it opens; and what leaves an unsaved change.

use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::{editing, has, is_unsaved, part, select, types};
use crate::firestore::{collection, menu_of, says, stocked, tabs};
use crate::pictures::{first, furnished};
use crate::rig::{OTHER_PROJECT, PROJECT, Rig, window};
use crate::workspace::choose_with_keys;

const LEAVE: &str = "Leave changes that are not saved?";

/// Three projects, each in a tab, with the last one in front.
fn three(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    for name in ["Shop, live", "Analytics", "On this machine"] {
        rig.click(&mut stage, "Button", "Home");
        rig.open_project(&mut stage, name);
    }
    stage
}

fn choose(rig: &Rig, stage: &mut Stage<AppView>, tab: &str, offer: &str) {
    menu_of(rig, stage, "Tab", tab);
    rig.click(stage, "MenuItem", offer);
}

fn description(stage: &mut Stage<AppView>, tab: &str) -> String {
    stage.tree().starting("Tab", tab).description
}

fn in_focus(stage: &mut Stage<AppView>) -> (String, String) {
    let tree = stage.tree();
    let node = tree.focused().expect("nothing has the focus");
    (node.role.clone(), node.name.clone())
}

fn has_dialog(stage: &mut Stage<AppView>) -> bool {
    let tree = stage.tree();
    tree.nodes.iter().any(|node| node.role.ends_with("Dialog"))
}

fn names(of: &[&str]) -> Vec<String> {
    of.iter().map(ToString::to_string).collect()
}

/// The number of the pane in use, and the names of the tabs of each pane.
fn panes(stage: &mut Stage<AppView>) -> (usize, Vec<Vec<String>>) {
    stage.read(|view| {
        let workspace = &view.front().workspace;
        let order = workspace.pane_order();
        let names = order.iter().map(|pane| {
            let tabs = workspace.pane(*pane).unwrap().tabs();
            tabs.iter()
                .map(|tab| view.front().tab_title(tab.id()))
                .collect()
        });
        let used = order.iter().position(|it| *it == workspace.focused_pane());
        (used.unwrap(), names.collect())
    })
}

#[test]
fn every_entry_of_a_tabs_menu_acts_on_that_tab() {
    covers!(UI: "UX-028", "UX-021", "UX-307", "UX-309", "UX-310");
    let rig = furnished();
    let [shop, other, local] = ["Shop, live", "Analytics", "On this machine"];
    // Beside the middle tab, the others and those to its right are not the same.
    let cases: [(&str, &str, &[&str]); 6] = [
        (shop, "Close tab", &[other, local]),
        (other, "Close other tabs", &[other]),
        (other, "Close tabs to the right", &[shop, other]),
        (shop, "Move tab right", &[other, shop, local]),
        (shop, "Pin tab", &[shop, other, local]),
        (shop, "Duplicate tab", &[shop, shop, other, local]),
    ];
    for (tab, offer, after) in cases {
        let mut stage = three(&rig);
        choose(&rig, &mut stage, tab, offer);
        assert_eq!(tabs(&mut stage), after, "{offer}");
        if offer == "Pin tab" {
            assert!(description(&mut stage, shop).contains("inned"));
            assert!(!description(&mut stage, local).contains("inned"));
        }
    }
    let mut stage = three(&rig);
    choose(&rig, &mut stage, shop, "Rename tab…");
    stage.enter("Orders");
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage), ["Orders", other, local]);
    choose(&rig, &mut stage, "Orders", "Use the automatic title");
    assert_eq!(tabs(&mut stage), [shop, other, local]);
}

#[test]
fn a_tabs_menu_has_every_entry_and_says_why_one_is_disabled() {
    covers!(UI: "UX-028", "UX-021", "UX-083");
    let rig = furnished();
    let mut stage = three(&rig);
    let [first, middle] = ["Shop, live", "Analytics"].map(|tab| {
        menu_of(&rig, &mut stage, "Tab", tab);
        let tree = stage.tree();
        rig.press(&mut stage, "escape");
        tree
    });
    for offer in [
        "Close tab",
        "Close other tabs",
        "Close tabs to the right",
        "Pin tab",
        "Duplicate tab",
        "Rename tab…",
        "Change connection…",
        "Move tab left",
        "Move tab right",
        "Move tab to the next pane",
        "Split right",
        "Split below",
        "Go to the next pane",
        "Go to the previous pane",
    ] {
        let entry = middle.get("MenuItem", offer);
        assert!(!entry.disabled || !entry.description.is_empty(), "{entry}");
    }
    let why = "There is no place to move it to.";
    assert!(!middle.get("MenuItem", "Move tab left").disabled);
    let left = first.get("MenuItem", "Move tab left");
    assert!(left.disabled && left.description.contains(why), "{left}");
    let pane = middle.get("MenuItem", "Move tab to the next pane");
    let why = "There is only one pane.";
    assert!(pane.disabled && pane.description.contains(why), "{pane}");
}

#[test]
fn a_tabs_menu_changes_the_connection_of_that_tab() {
    covers!(UI: "UX-028", "UX-309");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Analytics");
    let before = description(&mut stage, "Analytics");
    choose(&rig, &mut stage, "users", "Change connection…");
    let local = stage.tree().starting("Button", "On this machine · ");
    stage.click(&local);
    rig.settle(&mut stage);
    let moved = description(&mut stage, "users");
    assert!(moved.starts_with("On this machine · Local"), "{moved}");
    assert_eq!(description(&mut stage, "Analytics"), before);
}

/// In two panes the menu of a tab in the pane that is not in use goes on from that tab's pane.
#[test]
fn the_menu_of_a_tab_in_another_pane_means_that_pane() {
    covers!(UI: "UX-028", "UX-022");
    let rig = furnished();
    let split = || {
        let mut stage = three(&rig);
        rig.press(&mut stage, "secondary-\\");
        let (used, tabs) = panes(&mut stage);
        assert_eq!((used, tabs.len()), (1, 2));
        stage
    };
    for (offer, used) in [("Go to the next pane", 1), ("Go to the previous pane", 1)] {
        let mut stage = split();
        choose(&rig, &mut stage, "Shop, live", offer);
        assert_eq!(panes(&mut stage).0, used, "{offer}");
    }
    let mut stage = split();
    choose(&rig, &mut stage, "Shop, live", "Move tab to the next pane");
    let (_, tabs) = panes(&mut stage);
    assert_eq!(tabs[0], ["Analytics", "On this machine"]);
    assert!(tabs[1].contains(&String::from("Shop, live")), "{tabs:?}");
}

#[test]
fn the_dialogs_of_a_tab_give_the_focus_back_to_it() {
    covers!(UI: "UX-121", "UX-307", "UX-309", "UX-365", "UX-372");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let tab = |name: &str| (String::from("Tab"), String::from(name));
    choose_with_keys(&rig, &mut stage, "users", "Rename tab…");
    stage.enter("People");
    rig.press(&mut stage, "enter");
    assert!(!has_dialog(&mut stage));
    assert_eq!(in_focus(&mut stage), tab("People"), "renamed");
    choose_with_keys(&rig, &mut stage, "People", "Rename tab…");
    rig.press(&mut stage, "escape");
    assert!(!has_dialog(&mut stage));
    assert_eq!(in_focus(&mut stage), tab("People"), "not renamed");
    // The question about what is not saved, answered with Stay.
    types(&rig, &mut stage, "age", "Value", "37");
    choose_with_keys(&rig, &mut stage, "People", "Close tab");
    assert!(has(&mut stage, "Dialog", LEAVE));
    rig.press(&mut stage, "escape");
    assert!(!has_dialog(&mut stage));
    assert_eq!(in_focus(&mut stage), tab("People"), "stayed");
    assert!(is_unsaved(&mut stage, "People"));
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    choose_with_keys(&rig, &mut stage, "users", "Change connection…");
    let local = stage.tree().starting("Button", "On this machine · ");
    for _ in 0..40 {
        if in_focus(&mut stage).1 == local.name {
            break;
        }
        stage.press("tab");
    }
    assert_eq!(in_focus(&mut stage).1, local.name);
    rig.press(&mut stage, "enter");
    assert!(!has_dialog(&mut stage));
    assert_eq!(in_focus(&mut stage), tab("users"), "another connection");
}

/// Where the window has room for one pane, one strip shows the tabs of all. A tab that is dragged
/// there goes to the pane of the tab it is dropped on, whichever pane is in use.
#[test]
fn a_drop_in_the_strip_of_all_panes_means_the_pane_of_the_tab_under_it() {
    covers!(UI: "UX-022", "UX-021");
    let rig = furnished();
    let [shop, other] = ["Shop, live", "Analytics"];
    let dragged = |from: usize, onto: usize| {
        let mut stage = rig.mount(window(1_920.0, 1_000.0));
        for name in [shop, other] {
            rig.click(&mut stage, "Button", "Home");
            rig.open_project(&mut stage, name);
        }
        rig.press(&mut stage, "secondary-\\");
        assert_eq!(
            panes(&mut stage),
            (1, vec![names(&[shop, other]), names(&[other])])
        );
        stage.resize(560.0, 800.0);
        rig.settle(&mut stage);
        // The pane in use comes first.
        assert_eq!(tabs(&mut stage), [other, shop, other]);
        let tree = stage.tree();
        let middle = |place: usize| tree.all("Tab").nth(place).unwrap().middle();
        stage.drag(middle(from), middle(onto));
        rig.settle(&mut stage);
        panes(&mut stage).1
    };
    // Within the pane that is not in use: it stays there.
    assert_eq!(dragged(2, 1), [names(&[other, shop]), names(&[other])]);
    // Onto the tab of the other pane.
    assert_eq!(dragged(1, 0), [names(&[other]), names(&[shop, other])]);
}

#[test]
fn the_connections_to_change_to_are_those_of_the_project_then_the_local_ones_then_the_rest() {
    covers!(UI: "UX-309");
    let rig = Rig::open();
    rig.add_key("Alpha", Tag::Production, PROJECT);
    rig.add_key("Other", Tag::Development, OTHER_PROJECT);
    rig.add_key("Same", Tag::Staging, PROJECT);
    let nearby = rig.add_emulator("Nearby");
    // The emulator's project is that of Alpha, and it comes first for that.
    let mut stage = rig.mount(first());
    let listed = |stage: &mut Stage<AppView>| -> Vec<String> {
        let tree = stage.tree();
        let dialog = tree.all("Dialog").next().expect("a dialog is open");
        let names = ["Alpha", "Other", "Same", "Nearby"];
        tree.nodes
            .iter()
            .filter(|node| tree.is_inside(node, dialog))
            .filter(|node| node.role == "Button" || node.role == "Heading")
            .filter_map(|node| {
                let parts = [
                    "Of the same project",
                    "On this computer",
                    "Other connections",
                ];
                let part = parts.into_iter().find(|part| node.name == *part);
                let name = names
                    .into_iter()
                    .find(|name| node.name.starts_with(&format!("{name} · ")));
                part.or(name.filter(|_| node.role == "Button"))
            })
            .map(str::to_owned)
            .collect()
    };
    assert!(!nearby.is_empty());
    rig.open_project(&mut stage, "Alpha");
    choose(&rig, &mut stage, "Alpha", "Change connection…");
    assert_eq!(
        listed(&mut stage),
        [
            "Of the same project",
            "Nearby",
            "Same",
            "Other connections",
            "Other"
        ]
    );
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Other");
    choose(&rig, &mut stage, "Other", "Change connection…");
    assert_eq!(
        listed(&mut stage),
        [
            "On this computer",
            "Nearby",
            "Other connections",
            "Alpha",
            "Same"
        ]
    );
    for tag in ["Staging", "Local", "Production"] {
        assert!(says(&mut stage, tag), "{tag}");
    }
}

// ----- what leaves an unsaved change -------------------------------------------------------------

/// Where there is nothing to go back or forward to, the keys do nothing and ask nothing.
#[test]
fn back_and_forward_with_nowhere_to_go_ask_nothing() {
    covers!(UI: "UX-023", "UX-365", "UX-141");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    // A tab of its own, which has been nowhere else.
    choose(&rig, &mut stage, "users", "Duplicate tab");
    rig.click(&mut stage, "Button", "Load");
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "ada");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "name", "Value", "Mine");
    for (name, why) in [
        ("Back", "nothing before this"),
        ("Forward", "to go forward to"),
    ] {
        let button = stage.node("Button", name);
        assert!(button.disabled, "{name}");
        assert!(button.description.contains(why), "{name}: {button:?}");
    }
    for keys in ["alt-left", "alt-right"] {
        rig.press(&mut stage, keys);
        assert!(!has_dialog(&mut stage), "{keys} asked");
        assert_eq!(part(&mut stage, "name", "TextInput", "Value").value, "Mine");
    }
    for word in ["Back", "Forward"] {
        rig.press(&mut stage, "secondary-k");
        stage.enter(word);
        rig.settle(&mut stage);
        let tree = stage.tree();
        let offered = tree
            .all("ListBoxOption")
            .find(|entry| entry.name.starts_with(word));
        assert!(offered.is_none(), "{offered:?}");
        rig.press(&mut stage, "escape");
    }
}

#[test]
fn forward_with_somewhere_to_go_asks_first() {
    covers!(UI: "UX-023", "UX-365", "UX-141");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "TreeItem", "teams");
    rig.click(&mut stage, "Button", "Back");
    rig.click(&mut stage, "Button", "Load");
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "ada");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "name", "Value", "Mine");
    for by_key in [true, false] {
        if by_key {
            rig.press(&mut stage, "alt-right");
        } else {
            rig.click(&mut stage, "Button", "Forward");
        }
        assert!(has(&mut stage, "Dialog", LEAVE), "{by_key}");
        assert_eq!(in_focus(&mut stage).1, "Stay");
        rig.press(&mut stage, "escape");
        assert_eq!(part(&mut stage, "name", "TextInput", "Value").value, "Mine");
        assert!(is_unsaved(&mut stage, "users"));
    }
}

#[test]
fn clearing_results_and_closing_other_tabs_ask_before_a_change_is_left() {
    covers!(UI: "UX-365", "UX-021", "UX-311");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    let before = tabs(&mut stage);
    assert_eq!(before, ["Shop, live", "users"]);
    rig.network.forget_sent();
    for way in [
        "Clear results",
        "Close other tabs",
        "Close tabs to the right",
    ] {
        if way == "Clear results" {
            rig.click(&mut stage, "Button", way);
        } else {
            choose(&rig, &mut stage, "Shop, live", way);
        }
        assert!(has(&mut stage, "Dialog", LEAVE), "{way} did not ask");
        assert!(has(&mut stage, "Label", "users/ada"), "{way}");
        rig.press(&mut stage, "escape");
        assert!(!has_dialog(&mut stage), "{way}");
        assert_eq!(tabs(&mut stage), before, "{way} went ahead");
        assert!(is_unsaved(&mut stage, "users"), "{way}");
        // The tab whose menu was used may be in front now.
        rig.click(&mut stage, "Tab", "users");
        let field = part(&mut stage, "name", "TextInput", "Value");
        assert_eq!(field.value, "Mine", "{way}");
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}
