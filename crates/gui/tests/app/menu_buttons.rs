//! The buttons that open a menu or a list below themselves: the first press opens it, the next one
//! closes it, and the button says which it is.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};

use crate::firestore::{collection, stocked};
use crate::pictures::furnished;
use crate::querying::building;
use crate::rig::{Rig, window};
use crate::say::has;

/// The buttons in view that say that they have a menu, by role, name and place.
fn with_menu(stage: &mut Stage<AppView>, height: f32) -> Vec<Node> {
    let tree = stage.tree();
    let buttons = tree.all("Button").filter(|it| it.popup && !it.disabled);
    let in_view = |it: &&Node| it.middle().1 > 0.0 && it.middle().1 < height;
    buttons.filter(in_view).cloned().collect()
}

fn now(stage: &mut Stage<AppView>, button: &Node) -> Node {
    let tree = stage.tree();
    let is_it = |it: &&Node| it.role == "Button" && it.name == button.name && it.id == button.id;
    let found = tree.nodes.iter().find(is_it);
    found.unwrap_or_else(|| panic!("{button} is gone")).clone()
}

/// Presses `button` twice with the pointer. `opened` is the role of what it opens.
#[track_caller]
fn opens_and_closes(rig: &Rig, stage: &mut Stage<AppView>, button: &Node, opened: &str) {
    let is_there = |stage: &mut Stage<AppView>| stage.tree().all(opened).next().is_some();
    assert_eq!(button.expanded, Some(false), "{button}");
    stage.click(button);
    rig.settle(stage);
    assert!(is_there(stage), "{button} opens nothing");
    assert_eq!(now(stage, button).expanded, Some(true), "{button}");
    stage.click(button);
    rig.settle(stage);
    assert!(!is_there(stage), "{button} pressed again");
    let after = now(stage, button);
    assert_eq!(after.expanded, Some(false), "{button}");
    let tree = stage.tree();
    let focused = tree.focused().map(|it| it.id.clone());
    assert_eq!(focused, Some(after.id), "{button} has not the focus");
    assert_eq!(stage.rings(), Vec::<[f32; 4]>::new(), "{button}");
}

/// Every button in view that has a menu, one after the other. Returns their names.
fn all_of(rig: &Rig, stage: &mut Stage<AppView>, height: f32) -> Vec<String> {
    let buttons = with_menu(stage, height);
    for button in &buttons {
        opens_and_closes(rig, stage, button, "Menu");
    }
    buttons.into_iter().map(|it| it.name).collect()
}

#[test]
fn a_menu_is_closed_by_a_second_press_of_its_button() {
    covers!(UI: "UX-081", "UX-120", "UX-372");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    let home = all_of(&rig, &mut stage, 900.0);
    assert!(home.contains(&String::from("Menu")), "{home:?}");
    assert!(home.len() > 3, "{home:?}");
    rig.open_project(&mut stage, "Shop, live");
    let project = all_of(&rig, &mut stage, 900.0);
    assert!(project.len() > 1, "{project:?}");
    let rig = stocked();
    let mut stage = building(&rig);
    let query = all_of(&rig, &mut stage, 900.0);
    assert!(query.len() > 2, "{query:?}");
    // Where the status bar has one, there is room above it alone.
    rig.adapt(&mut stage, window(400.0, 800.0));
    let narrow = all_of(&rig, &mut stage, 800.0);
    assert!(narrow.contains(&String::from("Status")), "{narrow:?}");
}

#[test]
fn the_other_lists_below_a_button_are_closed_by_a_second_press_too() {
    covers!(UI: "UX-081", "UX-372");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    collection(&rig, &mut stage, "users");
    for starts in [
        "Shop, live",
        "Database ",
        "Columns",
        "Search or run a command",
    ] {
        let tree = stage.tree();
        let button = tree
            .all("Button")
            .find(|it| it.name.starts_with(starts) && it.expanded == Some(false))
            .unwrap_or_else(|| panic!("no button {starts}"))
            .clone();
        opens_and_closes(&rig, &mut stage, &button, "Dialog");
    }
}

#[test]
fn a_menu_goes_with_its_button_when_the_window_gets_another_size() {
    covers!(UI: "UX-372");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Actions for users");
    for width in [1_000.0, 500.0, 1_280.0] {
        stage.resize_and_wait(width, 1_000.0);
        let tree = stage.tree();
        let button = tree.get("Button", "Actions for users").bounds.unwrap();
        let item = tree.all("MenuItem").next().unwrap().bounds.unwrap();
        assert!(
            (0.0..24.0).contains(&(item[1] - button[3])),
            "{width}: {item:?}"
        );
        assert!(
            item[0] < button[2] && item[2] > button[0],
            "{width}: {item:?}"
        );
    }
}

/// A wider window says what the menu held, and has no such button.
#[test]
fn a_menu_whose_button_goes_with_the_width_closes_and_leaves_the_focus_in_view() {
    covers!(UI: "UX-372", "UX-121");
    for with_keys in [true, false] {
        let rig = stocked();
        let mut stage = rig.mount(window(1_280.0, 800.0));
        collection(&rig, &mut stage, "users");
        rig.adapt(&mut stage, window(360.0, 800.0));
        let button = stage.node("Button", "Status");
        if with_keys {
            for _ in 0..200 {
                if stage.tree().focused().is_some_and(|it| it.id == button.id) {
                    break;
                }
                stage.press("tab");
            }
            rig.press(&mut stage, "enter");
        } else {
            stage.click(&button);
        }
        assert!(has(&mut stage, "Menu", "Status"));
        stage.resize_and_wait(1_280.0, 800.0);
        assert!(!has(&mut stage, "Button", "Status"));
        assert!(!has(&mut stage, "Menu", "Status"), "{with_keys}");
        // It is on what had it last under the menu, or else on the documents.
        let tree = stage.tree();
        let (owner, view) = (tree.focus_owner().unwrap(), tree.get("Main", "Workspace"));
        assert!(
            owner.id != view.id && tree.is_inside(owner, view),
            "{owner}"
        );
        assert_eq!(owner.role == "Grid", !with_keys, "{owner}");
        assert_eq!(stage.rings().len(), usize::from(with_keys));
    }
}

#[test]
fn a_menu_opened_with_the_keyboard_gives_the_focus_and_its_ring_back() {
    covers!(UI: "UX-121", "UX-372");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    let menu = stage.node("Button", "Menu");
    for closes in ["escape", "tab"] {
        for _ in 0..200 {
            stage.press("tab");
            if stage.tree().focused().is_some_and(|it| it.id == menu.id) {
                break;
            }
        }
        rig.press(&mut stage, "enter");
        assert_eq!(now(&mut stage, &menu).expanded, Some(true));
        rig.press(&mut stage, closes);
        let after = now(&mut stage, &menu);
        assert_eq!(after.expanded, Some(false), "{closes}");
        let tree = stage.tree();
        assert_eq!(tree.focused().map(|it| &it.id), Some(&menu.id), "{closes}");
        assert_eq!(stage.rings().len(), 1, "{closes}");
    }
}
