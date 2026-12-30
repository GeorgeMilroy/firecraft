//! The command palette: what it finds, in which order, and that it asks nobody for it.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::firestore::{DEFAULT, browse, collection, menu_of, stocked};
use crate::pictures::{first, furnished, pictures};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::{WIDTHS, is_sound, is_walked, windows};
use crate::vault::{PASS, protected, unlock, web};

const NAME: &str = "Search or run a command";

/// What is found, each with what it is.
fn found(stage: &mut Stage<AppView>) -> Vec<(String, String)> {
    stage
        .tree()
        .all("ListBoxOption")
        .map(|node| (node.name.clone(), node.description.clone()))
        .collect()
}

fn titles(stage: &mut Stage<AppView>) -> Vec<String> {
    found(stage).into_iter().map(|(title, _)| title).collect()
}

fn open(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.press(stage, "secondary-k");
    assert!(is_open(stage));
}

fn is_open(stage: &mut Stage<AppView>) -> bool {
    has(stage, "Dialog", NAME)
}

fn look_for(rig: &Rig, stage: &mut Stage<AppView>, words: &str) {
    stage.enter(words);
    rig.settle(stage);
}

fn pressed(stage: &mut Stage<AppView>, chip: &str) -> bool {
    stage.node("Button", chip).toggled.as_deref() == Some("True")
}

fn heading(stage: &mut Stage<AppView>, name: &str) -> bool {
    has(stage, "Heading", name)
}

#[test]
fn pictures_of_the_palette() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage);
    pictures(&rig, &mut stage, "palette", false);
    look_for(&rig, &mut stage, "@us");
    pictures(&rig, &mut stage, "palette-found", true);
    look_for(&rig, &mut stage, "qqq");
    pictures(&rig, &mut stage, "palette-nothing", true);
}

#[test]
fn it_opens_with_its_keys_and_its_button_and_gives_the_focus_back() {
    covers!(UI: "UX-025", "UX-044");
    let rig = furnished();
    for width in WIDTHS {
        let mut stage = rig.mount(window(width, 900.0));
        rig.click(&mut stage, "Button", NAME);
        assert!(is_open(&mut stage), "{width}");
        rig.press(&mut stage, "escape");
        assert!(!is_open(&mut stage), "{width}");
        let button = stage.node("Button", NAME);
        assert_eq!(
            stage.tree().focused().map(|node| node.id.clone()),
            Some(button.id)
        );
        open(&rig, &mut stage);
        rig.press(&mut stage, "secondary-k");
        assert!(!is_open(&mut stage), "the same keys close it at {width}");
    }
}

#[test]
fn it_speaks_and_can_be_walked_in_every_window() {
    covers!(UI: "UX-044");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage);
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("palette", setup, &mut stage);
    }
    is_walked("palette", WIDTHS[3], &mut stage);
    assert!(is_open(&mut stage), "the focus stays inside of it");
}

#[test]
fn going_to_another_tab_is_offered_where_the_pane_has_another() {
    covers!(UI: "UX-025", "UX-310");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_000.0));
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    const GOING: [&str; 3] = ["Next tab", "Previous tab", "Go to last tab"];
    // Two panes of one tab each.
    rig.press(&mut stage, "secondary-\\");
    open(&rig, &mut stage);
    let all = titles(&mut stage);
    for title in GOING {
        assert!(!all.iter().any(|one| one == title), "{title} moves nothing");
    }
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "TreeItem", "users");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    open(&rig, &mut stage);
    // The new tab is the last already.
    let all = titles(&mut stage);
    let is_offered = GOING.map(|title| all.iter().any(|one| one == title));
    assert_eq!(is_offered, [true, true, false], "{all:#?}");
    // They do what they say.
    let here = |stage: &mut Stage<AppView>| {
        stage.read(|view| view.front().workspace.focused_tab().map(|tab| tab.id()))
    };
    let new = here(&mut stage);
    look_for(&rig, &mut stage, "Previous tab");
    rig.press(&mut stage, "enter");
    let before = here(&mut stage);
    assert_ne!(before, new);
    for title in ["Go to last tab", "Next tab"] {
        open(&rig, &mut stage);
        look_for(&rig, &mut stage, title);
        rig.press(&mut stage, "enter");
        assert_eq!(here(&mut stage), new, "{title}");
        rig.press(&mut stage, "ctrl-shift-tab");
        assert_eq!(here(&mut stage), before);
    }
}

#[test]
fn the_groups_come_in_their_order_and_a_mark_keeps_to_one() {
    covers!(UI: "UX-316");
    let rig = furnished();
    let mut stage = rig.mount(first());
    open(&rig, &mut stage);
    look_for(&rig, &mut stage, "Theme");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Home");
    open(&rig, &mut stage);
    let all = titles(&mut stage);
    let at = |title: &str| {
        let at = all.iter().position(|one| one == title);
        at.unwrap_or_else(|| panic!("{title} is not in {all:#?}"))
    };
    assert_eq!(at("Theme"), 0, "what was used is first");
    assert!(at("Add project") < at("Shop, live"));
    assert!(at("Shop, live") < at("Density"));
    for (mark, group, inside, outside) in [
        ("#", "Recent", "Theme", "Density"),
        (">", "Commands", "Add project", "Shop, live"),
        ("@", "Go to", "Shop, live", "Add project"),
        ("!", "Utilities", "Density", "Shop, live"),
    ] {
        look_for(&rig, &mut stage, mark);
        let kept = titles(&mut stage);
        assert!(kept.iter().any(|one| one == inside), "{mark}: {kept:#?}");
        assert!(!kept.iter().any(|one| one == outside), "{mark}: {kept:#?}");
        assert!(pressed(&mut stage, group), "{group} is a chip");
        rig.press(&mut stage, "backspace");
        assert!(!pressed(&mut stage, group), "{group}");
        assert_eq!(titles(&mut stage), all, "after {mark}");
    }
    // What was used is there only while it is among what is looked for.
    look_for(&rig, &mut stage, "Density");
    let found = titles(&mut stage);
    assert!(found.iter().any(|one| one == "Density"), "{found:#?}");
    assert!(!found.iter().any(|one| one == "Theme"), "{found:#?}");
    look_for(&rig, &mut stage, "qqq");
    assert_eq!(titles(&mut stage), Vec::<String>::new());
    assert_says(&mut stage, "Nothing was found");
}

#[test]
fn places_say_their_connection_and_environment_and_nobody_is_asked() {
    covers!(UI: "UX-316", "UX-025");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Home");
    rig.network.forget_sent();
    open(&rig, &mut stage);
    let all = found(&mut stage);
    for (title, detail) in [
        ("Shop, live", "Connection · Production"),
        ("reports", "Database · Shop, live · Production"),
        (
            "orders",
            "Collection in (default) · Shop, live · Production",
        ),
        ("users", "Collection in (default) · Shop, live · Production"),
    ] {
        let one = (title.to_owned(), detail.to_owned());
        assert!(all.contains(&one), "{one:?} is not in {all:#?}");
    }
    let tab = all
        .iter()
        .find(|(_, detail)| detail.starts_with("Open tab"))
        .unwrap_or_else(|| panic!("no tab in {all:#?}"));
    assert_eq!(tab.1, "Open tab · Shop, live · Production");
    for words in ["ord", "zzz"] {
        look_for(&rig, &mut stage, words);
        rig.press(&mut stage, "down");
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn what_is_chosen_is_opened() {
    covers!(UI: "UX-025", "UX-316");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");

    // A collection seen before, found by a few of its letters.
    open(&rig, &mut stage);
    look_for(&rig, &mut stage, "@ordrs");
    assert_eq!(titles(&mut stage).first().unwrap(), "orders");
    rig.press(&mut stage, "enter");
    assert!(!is_open(&mut stage));
    let front = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let tab = tree.all("Tab").find(|tab| tab.selected == Some(true));
        tab.map(|tab| tab.name.clone()).unwrap_or_default()
    };
    assert!(front(&mut stage).contains("orders"));

    // A connection, with the pointer.
    open(&rig, &mut stage);
    look_for(&rig, &mut stage, "Analytics");
    let row = stage.node("ListBoxOption", "Analytics");
    stage.click(&row);
    rig.settle(&mut stage);
    assert!(heading(&mut stage, "Analytics"));

    // A command, and a setting.
    open(&rig, &mut stage);
    look_for(&rig, &mut stage, ">Add project");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "Use a service account key");
    rig.press(&mut stage, "escape");
    open(&rig, &mut stage);
    look_for(&rig, &mut stage, "!Density");
    rig.press(&mut stage, "enter");
    assert!(heading(&mut stage, "Settings"));
    assert!(says(&mut stage, "Density"));
    assert!(
        !says(&mut stage, "Reduce motion"),
        "the others are left out"
    );
}

#[test]
fn commands_show_their_keys_and_what_cannot_be_done_is_left_out() {
    covers!(UI: "UX-025");
    let rig = stocked();
    let mut stage = rig.mount(first());
    open(&rig, &mut stage);
    let titles_at_home = titles(&mut stage);
    assert!(!titles_at_home.iter().any(|one| one == "Refresh"));
    rig.press(&mut stage, "escape");
    collection(&rig, &mut stage, "users");
    open(&rig, &mut stage);
    let tree = stage.tree();
    let refresh = tree.find("ListBoxOption", "Refresh").unwrap();
    assert!(!refresh.shortcut.is_empty());
    assert!(
        tree.find("ListBoxOption", "Go forward in the tab")
            .is_none()
    );
    look_for(&rig, &mut stage, ">Refresh");
    rig.network.forget_sent();
    rig.press(&mut stage, "enter");
    assert!(!rig.network.sent().is_empty(), "it reads again");
}

#[test]
fn it_does_not_open_over_a_dialog() {
    covers!(UI: "UX-025");
    let rig = furnished();
    let mut stage = rig.mount(first());
    rig.click(&mut stage, "Button", "Add project");
    rig.press(&mut stage, "secondary-k");
    assert!(!is_open(&mut stage));
    rig.press(&mut stage, "escape");
    open(&rig, &mut stage);
}

#[test]
fn a_name_past_the_first_ones_is_found_by_its_beginning_without_a_request() {
    covers!(UI: "UX-316");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for number in 0..30 {
            firestore.put(
                "(default)",
                &format!("many{number:02}/one"),
                json!({"title": {"stringValue": "One"}}),
            );
        }
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    open(&rig, &mut stage);
    let last = "many29".to_owned();
    assert!(!titles(&mut stage).contains(&last));
    assert_says(&mut stage, "Not every known collection is listed.");
    look_for(&rig, &mut stage, "@many2");
    assert!(titles(&mut stage).contains(&last));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_tab_that_is_locked_offers_no_palette() {
    covers!(UI: "SEC-129");
    let rig = web(&protected());
    let mut stage = rig.mount(first());
    rig.press(&mut stage, "secondary-k");
    assert!(!is_open(&mut stage));
    assert!(!has(&mut stage, "Button", NAME));
    unlock(&rig, &mut stage, PASS);
    assert!(has(&mut stage, "Button", NAME));
    assert!(!is_open(&mut stage), "the keys pressed before did nothing");
}
