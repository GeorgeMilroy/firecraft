//! The shell: the four layouts, the navigator, the tabs, the switcher and the keyboard.

use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage, Tree};

use crate::pictures::furnished;
use crate::rig::{PROJECT, Rig, window};

pub const WIDTHS: [f32; 4] = [360.0, 800.0, 1_280.0, 1_920.0];

/// The tabs, in their order.
fn tabs(stage: &mut Stage<AppView>) -> Vec<String> {
    stage
        .tree()
        .all("Tab")
        .map(|tab| tab.name.clone())
        .collect()
}

fn title(stage: &mut Stage<AppView>, name: &str) -> bool {
    stage.tree().find("Heading", name).is_some()
}

/// Every screen a user reaches without adding anything, opened in `stage` one after another.
fn each_screen(rig: &Rig, setup: Setup, mut check: impl FnMut(&str, &mut Stage<AppView>)) {
    let mut stage = rig.mount(setup);
    check("home", &mut stage);
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    check("menu", &mut stage);
    for (offer, screen) in [
        ("Settings", "settings"),
        ("Move to group…", "group"),
        ("Remove key and its connections", "credential"),
        ("Remove", "remove"),
    ] {
        if stage.tree().all("Menu").next().is_none() {
            rig.click(&mut stage, "Button", "Actions for Shop, live");
        }
        rig.click(&mut stage, "MenuItem", offer);
        check(screen, &mut stage);
        stage.press("escape");
    }
    rig.open_project(&mut stage, "Shop, live");
    check("overview", &mut stage);
    let button = stage.tree().starting("Button", "Shop, live · ");
    stage.click(&button);
    check("switcher", &mut stage);
    stage.press("escape");
}

/// Everything in `stage` has a name, and every target the size `pointer` needs.
pub fn is_sound(screen: &str, setup: Setup, stage: &mut Stage<AppView>) {
    let least = if setup.pointer == Pointer::Coarse {
        43.9
    } else {
        23.9
    };
    let tree = stage.tree();
    let at = setup.width;
    assert_eq!(tree.problems(), Vec::<String>::new(), "{screen} at {at}");
    for node in tree.nodes.iter().filter(|node| node.takes_focus()) {
        // A finger drags the content, not the bar (UX-126); the edge of a field takes a press
        // too, and is not part of its node.
        let (least, edge) = match node.role.as_str() {
            "ScrollBar" | "Splitter" => (7.9, 0.0),
            "TextInput" | "SearchInput" | "PasswordInput" => (least, 2.0),
            _ => (least, 0.0),
        };
        assert!(
            node.width() >= least && node.height() + edge >= least,
            "{screen} at {at}, {:?}: {node} is too small",
            setup.pointer
        );
    }
}

/// Tab goes to every stop and round, and Shift+Tab goes to the same ones.
pub fn is_walked(screen: &str, width: f32, stage: &mut Stage<AppView>) {
    let there = stage.walk(true);
    let mut back = stage.walk(false);
    back.reverse();
    let ids = |nodes: &[firecraft_testkit::gui::Node]| {
        let mut ids: Vec<_> = nodes.iter().map(|node| node.id.clone()).collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&there), ids(&back), "{screen} at {width}");
    assert!(!there.is_empty(), "{screen} at {width}");
}

#[test]
fn every_screen_speaks_and_every_target_is_large_enough() {
    covers!(UI: "UX-044");
    let rig = furnished();
    for pointer in [Pointer::Fine, Pointer::Coarse] {
        for width in WIDTHS {
            let setup = window(width, 900.0).pointer(pointer);
            each_screen(&rig, setup, |screen, stage| is_sound(screen, setup, stage));
        }
    }
}

#[test]
fn the_keyboard_walks_every_screen_round_and_back() {
    covers!(UI: "UX-121");
    let rig = furnished();
    for width in WIDTHS {
        each_screen(&rig, window(width, 900.0), |screen, stage| {
            // A menu is walked with the arrows; Tab leaves it.
            if screen != "menu" {
                is_walked(screen, width, stage);
            }
        });
    }
}

#[test]
fn drawing_asks_nothing_of_the_network() {
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    rig.click(&mut stage, "Button", "Home");
    let row = stage.tree().starting("Button", "Shop, live, ");
    stage.hover(&row);
    for _ in 0..5 {
        rig.settle(&mut stage);
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn the_navigator_is_beside_the_workspace_over_it_or_in_its_place() {
    covers!(UI: "UX-041", "UX-042", "UX-043");
    let rig = furnished();

    // Beside it, resizable, from the start.
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let navigator = stage.node("Navigation", "Navigator");
    let workspace = stage.node("Main", "Workspace");
    assert!((right(&stage.tree(), "Navigation", "Navigator") - left(&workspace)).abs() < 1.0);
    stage.press("secondary-b");
    assert!(stage.tree().find("Navigation", "Navigator").is_none());
    stage.press("secondary-b");
    assert!((stage.node("Navigation", "Navigator").width() - navigator.width()).abs() < 1.0);

    // Over it, until it is closed.
    let mut stage = rig.mount(window(800.0, 800.0));
    assert!(stage.tree().find("Navigation", "Navigator").is_none());
    let before = stage.node("Main", "Workspace");
    stage.click_on("Button", "Show navigator");
    assert_eq!(stage.node("Main", "Workspace").bounds, before.bounds);
    stage.press("escape");
    assert!(stage.tree().find("Navigation", "Navigator").is_none());
    let focused = stage.tree().focused().cloned().unwrap();
    assert_eq!(focused.name, "Show navigator");

    // In its place.
    let mut stage = rig.mount(window(360.0, 760.0));
    stage.click_on("Button", "Show navigator");
    assert!(stage.tree().find("Main", "Workspace").is_none());
    stage.click_on("Button", "Back");
    assert!(stage.tree().find("Main", "Workspace").is_some());
}

fn left(node: &firecraft_testkit::gui::Node) -> f32 {
    node.bounds.unwrap()[0]
}

fn right(tree: &Tree, role: &str, name: &str) -> f32 {
    tree.get(role, name).bounds.unwrap()[2]
}

#[test]
fn the_navigator_is_resized_by_dragging_and_by_keys() {
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let before = stage.node("Navigation", "Navigator").width();
    let bar = stage.node("Splitter", "Navigator width");
    let (x, y) = bar.middle();
    stage.drag((x, y), (x + 60.0, y));
    let dragged = stage.node("Navigation", "Navigator").width();
    assert!(
        (dragged - before - 60.0).abs() < 2.0,
        "{before} to {dragged}"
    );

    let mut stops = 0;
    while stage
        .tree()
        .focused()
        .is_none_or(|node| node.role != "Splitter")
    {
        stage.press("tab");
        stops += 1;
        assert!(stops < 50, "the splitter is not reached");
    }
    stage.press("left");
    let narrower = stage.node("Navigation", "Navigator").width();
    assert!(narrower < dragged, "{dragged} to {narrower}");
}

#[test]
fn tabs_open_switch_move_pin_and_close() {
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    for name in ["Shop, live", "Analytics", "On this machine"] {
        rig.click(&mut stage, "Button", "Home");
        rig.open_project(&mut stage, name);
    }
    assert_eq!(
        tabs(&mut stage),
        ["Shop, live", "Analytics", "On this machine"]
    );

    rig.click(&mut stage, "Tab", "Shop, live");
    assert!(title(&mut stage, "Shop, live"));
    // Opening a project that has a tab goes to its tab.
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Analytics");
    assert_eq!(tabs(&mut stage).len(), 3);

    let menu = |stage: &mut Stage<AppView>, tab: &str, offer: &str| {
        let node = stage.node("Tab", tab);
        stage.click_with(
            node.middle(),
            gpui::MouseButton::Right,
            gpui::Modifiers::default(),
        );
        rig.click(stage, "MenuItem", offer);
    };
    menu(&mut stage, "Analytics", "Move tab left");
    assert_eq!(
        tabs(&mut stage),
        ["Analytics", "Shop, live", "On this machine"]
    );
    menu(&mut stage, "On this machine", "Pin tab");
    assert_eq!(tabs(&mut stage)[0], "On this machine");

    rig.click(&mut stage, "Tab", "On this machine");
    rig.press(&mut stage, "secondary-w");
    assert!(!tabs(&mut stage).contains(&String::from("On this machine")));
    rig.press(&mut stage, "secondary-shift-t");
    assert_eq!(tabs(&mut stage).len(), 3);
    menu(&mut stage, "Shop, live", "Close other tabs");
    assert!(tabs(&mut stage).contains(&String::from("Shop, live")));
    while !tabs(&mut stage).is_empty() {
        rig.press(&mut stage, "secondary-w");
    }
    assert!(title(&mut stage, "Projects"));
}

#[test]
fn the_switcher_goes_to_another_project_and_groups_by_credential() {
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.click(&mut stage, "Button", "Choose a connection");
    let tree = stage.tree();
    let dialog = tree.get("Dialog", "Connections");
    assert!(
        tree.is_inside(tree.focused().unwrap(), dialog) || tree.focused().unwrap().id == dialog.id
    );
    rig.click(&mut stage, "RadioButton", "Credential");
    assert_eq!(
        serde_json::Value::from("credential"),
        rig.setting("interface.switcher_grouping")
    );
    stage.press("down down enter");
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage).len(), 1);
    assert!(stage.tree().find("Dialog", "Connections").is_none());
}

#[test]
fn the_interface_scales_with_its_shortcut_and_holds_together() {
    covers!(UI: "UX-068");
    for percent in [80_u8, 200] {
        let rig = furnished();
        rig.set("appearance.scale_percent", percent);
        for width in WIDTHS {
            // At twice the size, the narrowest layout needs a window twice as wide (UX-042).
            let width = width.max(f32::from(percent) * 3.6);
            each_screen(&rig, window(width, 900.0), |screen, stage| {
                assert_eq!(
                    stage.tree().problems(),
                    Vec::<String>::new(),
                    "{screen} at {width}, {percent}%"
                );
            });
        }
    }
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Production, PROJECT);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let before = stage.node("Button", "Add project").height();
    rig.press(&mut stage, "secondary-=");
    assert!(stage.node("Button", "Add project").height() > before);
    rig.press(&mut stage, "secondary-0");
    assert!((stage.node("Button", "Add project").height() - before).abs() < 0.5);
}
