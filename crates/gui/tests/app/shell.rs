//! The shell: the four layouts, the navigator, the tabs, the switcher and the keyboard.

use std::cell::RefCell;
use std::collections::HashMap;

use firecraft_engine::commands::connections::SetReadOnlyMark;
use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage, Tree};

use crate::firestore::{menu_of, stocked};
use crate::pictures::furnished;
use crate::querying::building;
use crate::rig::network::Answer;
use crate::rig::{PROJECT, Rig, window};

/// A window in which every screen here is whole at twice its size.
const HIGH: f32 = 4_000.0;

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

/// Every screen a user reaches without adding anything, opened one after another in a window as
/// `first`, and seen as each of `setups`.
fn each_screen(
    rig: &Rig,
    first: Setup,
    setups: &[Setup],
    mut check: impl FnMut(&str, Setup, &mut Stage<AppView>),
) {
    let mut stage = rig.mount(first);
    let mut everywhere = |screen: &str, stage: &mut Stage<AppView>| {
        for setup in setups {
            rig.adapt(stage, *setup);
            check(screen, *setup, stage);
        }
        rig.adapt(stage, first);
    };
    everywhere("home", &mut stage);
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    everywhere("menu", &mut stage);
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
        everywhere(screen, &mut stage);
        stage.press("escape");
    }
    rig.open_project(&mut stage, "Shop, live");
    everywhere("overview", &mut stage);
    let button = stage.tree().starting("Button", "Shop, live · ");
    stage.click(&button);
    everywhere("switcher", &mut stage);
    stage.press("escape");
    // From Expanded up the sidebar was there from the start.
    for setup in setups {
        rig.adapt(&mut stage, *setup);
        if stage.tree().find("Navigation", "Navigator").is_none() {
            stage.press("secondary-b");
            check("sidebar", *setup, &mut stage);
            stage.press("secondary-b");
        }
    }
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
    lies_beside_bars(screen, at, &tree);
}

/// No bar lies on the middle of a button that it scrolls, nor on any part of a small one.
fn lies_beside_bars(screen: &str, width: f32, tree: &Tree) {
    let bars = tree.all("ScrollBar").filter_map(|bar| {
        let at = bar.bounds?;
        (at[3] - at[1] > at[2] - at[0]).then_some((bar, at))
    });
    for (bar, [left, top, right, bottom]) in bars {
        let Some(area) = bar.inside.last() else {
            continue;
        };
        for button in tree.all("Button").filter(|it| it.inside.contains(area)) {
            let Some([from, above, to, below]) = button.bounds else {
                continue;
            };
            let middle = f32::midpoint(from, to);
            let across = if to - from < 60.0 { to - 0.5 } else { middle };
            let along = f32::midpoint(above, below);
            let is_on = (left..right).contains(&across) && (top..bottom).contains(&along);
            assert!(!is_on, "{screen} at {width}: {bar} lies on {button}");
        }
    }
}

/// Tab goes to every stop and round, and Shift+Tab goes to the same ones.
pub fn is_walked(screen: &str, width: f32, stage: &mut Stage<AppView>) -> Vec<Node> {
    let there = stage.walk(true);
    let mut back = stage.walk(false);
    back.reverse();
    let ids = |nodes: &[Node]| {
        let mut ids: Vec<_> = nodes.iter().map(|node| node.id.clone()).collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&there), ids(&back), "{screen} at {width}");
    has_every_control(screen, width, &there, stage);
    there
}

/// Tab stopped at every control that is drawn, and not only at the same ones in both directions.
fn has_every_control(screen: &str, width: f32, stops: &[Node], stage: &mut Stage<AppView>) {
    const CONTROLS: &[&str] = &[
        "Button",
        "CheckBox",
        "ComboBox",
        "Link",
        "MultilineTextInput",
        "PasswordInput",
        "SearchInput",
        "Switch",
        "TextInput",
    ];
    assert!(!stops.is_empty(), "{screen} at {width}");
    let tree = stage.tree();
    // Under a dialog nothing can be reached. What the drawer of the navigator covers is not told.
    let over = (tree.nodes.iter()).rfind(|it| it.role.ends_with("Dialog"));
    let missed: Vec<String> = (tree.nodes.iter())
        .filter(|it| CONTROLS.contains(&it.role.as_str()))
        .filter(|it| over.is_none_or(|over| tree.is_inside(it, over)))
        .filter(|it| stops.iter().all(|stop| stop.id != it.id))
        .map(ToString::to_string)
        .collect();
    assert_eq!(missed, Vec::<String>::new(), "{screen} at {width}");
}

/// What each window showed when it was walked, for a test that walks many states in each.
pub type Walked = RefCell<HashMap<String, Vec<String>>>;

/// As [`is_walked`], with less drawn at 1920 points, where nothing is arranged otherwise than at
/// 1280: there Tab has to make the same stops in the same order as it did at 1280 in the same
/// state, which `walked` keeps, and Shift+Tab is not pressed. Where that window was not walked
/// before, this one is walked both ways.
pub fn is_walked_as_before(walked: &Walked, screen: &str, width: f32, stage: &mut Stage<AppView>) {
    let told = |stops: &[Node]| -> Vec<String> {
        let told = |it: &Node| format!("{} {:?}", it.role, it.name);
        stops.iter().map(told).collect()
    };
    let before = walked.borrow().get(screen).cloned();
    match before {
        Some(before) if width == WIDTHS[3] => {
            let there = stage.walk(true);
            assert_eq!(
                told(&there),
                before,
                "{screen} at {width} and at {}",
                WIDTHS[2]
            );
            has_every_control(screen, width, &there, stage);
        }
        _ => {
            let there = is_walked(screen, width, stage);
            if width == WIDTHS[2] {
                let _ = walked.borrow_mut().insert(screen.to_owned(), told(&there));
            }
        }
    }
}

/// Windows of every width class, for a mouse and for a finger.
pub fn windows(pointers: &[Pointer]) -> Vec<Setup> {
    pointers
        .iter()
        .flat_map(|pointer| WIDTHS.map(|width| window(width, 900.0).pointer(*pointer)))
        .collect()
}

#[test]
fn every_screen_speaks_and_every_target_is_large_enough() {
    covers!(UI: "UX-044");
    let rig = furnished();
    // Opened in the narrowest window with a finger, and walked below in the widest.
    let first = window(WIDTHS[0], 900.0).pointer(Pointer::Coarse);
    let setups = windows(&[Pointer::Fine, Pointer::Coarse]);
    each_screen(&rig, first, &setups, is_sound);
}

#[test]
fn the_keyboard_walks_every_screen_round_and_back() {
    covers!(UI: "UX-121");
    let rig = furnished();
    let first = window(WIDTHS[3], 900.0);
    let setups = windows(&[Pointer::Fine]);
    each_screen(&rig, first, &setups, |screen, setup, stage| {
        // A menu is walked with the arrows; Tab leaves it.
        if screen != "menu" {
            is_walked(screen, setup.width, stage);
        }
    });
}

#[test]
fn drawing_asks_nothing_of_the_network() {
    covers!(UI: "UX-360", "UX-361");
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
    // Home uses the whole window.
    assert!(stage.tree().find("Navigation", "Navigator").is_none());
    assert!(stage.tree().find("Button", "Hide navigator").is_none());
    stage.press("secondary-b");
    rig.open_project(&mut stage, "Shop, live");
    let navigator = stage.node("Navigation", "Navigator");
    let workspace = stage.node("Main", "Workspace");
    assert!((right(&stage.tree(), "Navigation", "Navigator") - left(&workspace)).abs() < 1.0);
    stage.press("secondary-b");
    assert!(stage.tree().find("Navigation", "Navigator").is_none());
    stage.press("secondary-b");
    assert!((stage.node("Navigation", "Navigator").width() - navigator.width()).abs() < 1.0);
    // Whether it is beside the workspace is kept while the window has no room for it.
    for beside in [true, false] {
        assert_eq!(navigator_shown(&mut stage), beside);
        rig.adapt(&mut stage, window(800.0, 800.0));
        assert!(!navigator_shown(&mut stage));
        rig.adapt(&mut stage, window(1_280.0, 800.0));
        assert_eq!(navigator_shown(&mut stage), beside);
        rig.press(&mut stage, "secondary-b");
    }

    // Over it, until it is closed.
    let mut stage = rig.mount(window(800.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    assert!(stage.tree().find("Navigation", "Navigator").is_none());
    let before = stage.node("Main", "Workspace");
    stage.click_on("Button", "Show navigator");
    assert!(right(&stage.tree(), "Navigation", "Navigator") > left(&before));
    stage.press("escape");
    assert!(stage.tree().find("Navigation", "Navigator").is_none());
    assert_eq!(stage.node("Main", "Workspace").bounds, before.bounds);
    let focused = stage.tree().focused().cloned().unwrap();
    assert_eq!(focused.name, "Show navigator");

    // In its place.
    let mut stage = rig.mount(window(360.0, 760.0));
    rig.open_project(&mut stage, "Shop, live");
    stage.click_on("Button", "Show navigator");
    assert!(stage.tree().find("Main", "Workspace").is_none());
    stage.click_on("Button", "Back");
    assert!(stage.tree().find("Main", "Workspace").is_some());
}

fn navigator_shown(stage: &mut Stage<AppView>) -> bool {
    stage.tree().find("Navigation", "Navigator").is_some()
}

fn in_focus(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().expect("nothing has the focus");
    node.name.clone()
}

/// Goes on with Tab until the control `name` has the focus.
fn tab_to(stage: &mut Stage<AppView>, name: &str) {
    for _ in 0..200 {
        let tree = stage.tree();
        if tree.focused().is_some_and(|node| node.name == name) {
            return;
        }
        stage.press("tab");
    }
    panic!("{name} is not reached");
}

#[test]
fn every_way_of_closing_the_navigator_gives_the_focus_back_to_what_opened_it() {
    covers!(UI: "UX-121");
    let rig = furnished();
    // Over the workspace, and in its place. The tab had the focus when the shortcut was pressed.
    for (width, inside) in [(800.0, "Close navigator"), (360.0, "Back")] {
        let mut stage = rig.mount(window(width, 800.0));
        rig.open_project(&mut stage, "Shop, live");
        rig.click(&mut stage, "Tab", "Shop, live");
        for close in ["escape", "button", "shortcut", "toggle", "class change"] {
            rig.press(&mut stage, "secondary-b");
            assert!(navigator_shown(&mut stage), "{width}, {close}");
            assert_eq!(in_focus(&mut stage), inside, "{width}, {close}");
            match close {
                "escape" => rig.press(&mut stage, close),
                "button" => rig.press(&mut stage, "enter"),
                "shortcut" => rig.press(&mut stage, "secondary-b"),
                "toggle" => rig.click(&mut stage, "Button", "Hide navigator"),
                _ => stage.resize(if width > 500.0 { 360.0 } else { 800.0 }, 800.0),
            }
            rig.settle(&mut stage);
            assert!(!navigator_shown(&mut stage), "{width}, {close}");
            let back = if close == "toggle" {
                // The press on it gave it the focus, which was not in the navigator any more.
                "Show navigator"
            } else {
                "Shop, live"
            };
            assert_eq!(in_focus(&mut stage), back, "{width}, {close}");
            if close == "toggle" {
                rig.click(&mut stage, "Tab", "Shop, live");
            }
        }
    }
}

#[test]
fn the_navigators_button_moves_the_focus_with_the_keyboard_and_not_with_the_pointer() {
    covers!(UI: "UX-121");
    let rig = furnished();
    for (width, inside) in [
        (360.0, Some("Back")),
        (800.0, Some("Close navigator")),
        (1_280.0, None),
    ] {
        let mut stage = rig.mount(window(width, 800.0));
        rig.open_project(&mut stage, "Shop, live");
        if inside.is_none() {
            stage.click_on("Button", "Hide navigator");
        }
        // The pointer leaves the focus on what it pressed, and Escape closes from there.
        stage.click_on("Button", "Show navigator");
        assert!(navigator_shown(&mut stage), "{width}");
        assert_eq!(in_focus(&mut stage), "Hide navigator", "{width}");
        if inside.is_some() {
            stage.press("escape");
        } else {
            stage.click_on("Button", "Hide navigator");
        }
        assert!(!navigator_shown(&mut stage), "{width}");
        assert_eq!(in_focus(&mut stage), "Show navigator", "{width}");
        for key in ["enter", "space"] {
            rig.press(&mut stage, key);
            assert!(navigator_shown(&mut stage), "{width}, {key}");
            let expected = inside.unwrap_or("Hide navigator");
            assert_eq!(in_focus(&mut stage), expected, "{width}, {key}");
            // The second of two quick presses would do nothing.
            stage.advance(std::time::Duration::from_millis(600));
            rig.press(&mut stage, key);
            assert!(!navigator_shown(&mut stage), "{width}, {key}");
            assert_eq!(in_focus(&mut stage), "Show navigator", "{width}, {key}");
            stage.advance(std::time::Duration::from_millis(600));
        }
    }
}

#[test]
fn escape_closes_the_navigator_and_leaves_a_focus_that_is_outside_of_it() {
    covers!(UI: "UX-121", "UX-083");
    let rig = furnished();
    for width in [360.0, 800.0] {
        let mut stage = rig.mount(window(width, 800.0));
        rig.open_project(&mut stage, "Shop, live");
        stage.click_on("Button", "Show navigator");
        for _ in 0..20 {
            if in_focus(&mut stage) == "Home" {
                break;
            }
            stage.press("shift-tab");
        }
        let before = in_focus(&mut stage);
        assert_eq!(before, "Home", "{width}");
        // The user went to it, so that its tooltip is shown: it is on top and closes first.
        stage.press("escape");
        assert!(navigator_shown(&mut stage), "{width}");
        stage.press("escape");
        assert!(!navigator_shown(&mut stage), "{width}");
        let after = in_focus(&mut stage);
        assert!(
            after == before || after == "Show navigator",
            "{width}: {after}"
        );
        // Nothing is left to close.
        stage.press("escape");
        assert_eq!(in_focus(&mut stage), after, "{width}");
    }
}

/// Whether the control in focus shows its tooltip: Escape changes the picture, and leaves the focus
/// and the navigator as they were.
fn escape_puts_a_tooltip_away(stage: &mut Stage<AppView>) -> bool {
    let (focus, open) = (in_focus(stage), navigator_shown(stage));
    let shown = stage.picture();
    stage.press("escape");
    let away = stage.picture();
    shown != away && in_focus(stage) == focus && navigator_shown(stage) == open
}

/// The command that opened the navigator is over once the user goes on with Tab.
#[test]
fn a_control_that_tab_comes_back_to_shows_its_tooltip_after_a_command() {
    covers!(UI: "UX-083", "UX-372");
    let rig = furnished();
    for (width, name) in [(800.0, "Close navigator"), (360.0, "Back")] {
        let mut stage = rig.mount(window(width, 800.0));
        rig.open_project(&mut stage, "Shop, live");
        rig.click(&mut stage, "Tab", "Shop, live");
        rig.press(&mut stage, "secondary-b");
        assert_eq!(in_focus(&mut stage), name);
        rig.press(&mut stage, "tab");
        assert_ne!(in_focus(&mut stage), name);
        rig.press(&mut stage, "shift-tab");
        assert_eq!(in_focus(&mut stage), name);
        if width > 500.0 {
            assert!(escape_puts_a_tooltip_away(&mut stage), "{width}");
        }
        // The page's button says "Back" on itself and has no tooltip: one press closes it.
        stage.press("escape");
        assert!(!navigator_shown(&mut stage), "{width}");
        assert_eq!(in_focus(&mut stage), "Shop, live", "{width}");
    }
}

/// Shortcuts of the app, a letter and an answered palette do not end what Tab shows.
#[test]
fn tab_shows_tooltips_after_the_shortcuts_of_the_app() {
    covers!(UI: "UX-083");
    let rig = furnished();
    for keys in [
        "secondary-b",
        "secondary-k escape",
        "a",
        "escape",
        "f9",
        "enter",
    ] {
        let mut stage = rig.mount(window(1_280.0, 800.0));
        rig.open_project(&mut stage, "Shop, live");
        rig.click(&mut stage, "Tab", "Shop, live");
        for key in keys.split(' ') {
            rig.press(&mut stage, key);
        }
        tab_to(&mut stage, "Home");
        assert!(escape_puts_a_tooltip_away(&mut stage), "{keys}");
    }
}

#[test]
fn what_the_navigator_covers_is_not_reached_with_tab() {
    covers!(UI: "UX-121", "UX-372");
    let rig = furnished();
    let mut stage = rig.mount(window(800.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    let workspace = stage.node("Main", "Workspace").bounds;
    let covered: Vec<Node> = {
        let tree = stage.tree();
        let main = tree.get("Main", "Workspace");
        let inside = tree.nodes.iter().filter(|node| tree.is_inside(node, main));
        inside.cloned().collect()
    };
    assert!(covered.iter().any(Node::takes_focus));
    stage.click_on("Button", "Show navigator");
    let navigator = stage.node("Navigation", "Navigator");
    for forward in [true, false] {
        let stops = stage.walk(forward);
        let tree = stage.tree();
        let reached = stops
            .iter()
            .find(|stop| covered.iter().any(|it| it.id == stop.id));
        assert!(reached.is_none(), "{reached:?}");
        // It is no trap either: the bar stays in reach.
        for name in ["Close navigator", "Navigator width", "Home"] {
            assert!(stops.iter().any(|stop| stop.name == name), "{name}");
        }
        assert!(stops.iter().any(|stop| tree.is_inside(stop, &navigator)));
        // Nor is it told to assistive technology.
        assert!(tree.find("Main", "Workspace").is_none());
        assert!(
            covered
                .iter()
                .all(|it| tree.nodes.iter().all(|node| node.id != it.id))
        );
    }
    stage.click_on("Button", "Close navigator");
    assert_eq!(stage.node("Main", "Workspace").bounds, workspace);
}

/// The drawer that was open when the window became wide does not lie over the field or the tab that
/// has the focus when the window is narrow again: the keys would act on what nobody sees.
#[test]
fn a_navigator_that_a_layout_closed_does_not_come_back_over_what_has_the_focus() {
    covers!(UI: "UX-040", "UX-372");
    for narrow in [800.0, 360.0] {
        for (role, name) in [("TextInput", "Limit"), ("Tab", "users")] {
            let rig = stocked();
            let mut stage = building(&rig);
            stage.resize(narrow, 1_600.0);
            rig.settle(&mut stage);
            rig.press(&mut stage, "secondary-b");
            assert!(navigator_shown(&mut stage));
            stage.resize(1_280.0, 1_600.0);
            rig.settle(&mut stage);
            rig.click(&mut stage, role, name);
            stage.resize(narrow, 1_600.0);
            rig.settle(&mut stage);
            assert!(!navigator_shown(&mut stage), "{narrow}, {name}");
            assert_eq!(in_focus(&mut stage), name, "{narrow}");
            // It opens as ever.
            rig.press(&mut stage, "secondary-b");
            assert!(navigator_shown(&mut stage), "{narrow}, {name}");
        }
    }
}

/// What lies over the drawer gives the focus back to a button that went with it meanwhile.
#[test]
fn a_navigator_that_a_layout_closed_under_a_palette_or_a_question_hands_its_focus_on() {
    covers!(UI: "UX-372");
    let rig = furnished();
    for over in ["palette", "dialog"] {
        for widths in [&[1_280.0][..], &[1_280.0, 800.0], &[360.0], &[360.0, 800.0]] {
            let mut stage = rig.mount(window(800.0, 800.0));
            rig.open_project(&mut stage, "Shop, live");
            rig.click(&mut stage, "Tab", "Shop, live");
            rig.press(&mut stage, "secondary-b");
            assert_eq!(in_focus(&mut stage), "Close navigator");
            rig.press(&mut stage, "secondary-k");
            if over == "dialog" {
                stage.enter(">Add project");
                rig.settle(&mut stage);
                rig.press(&mut stage, "enter");
                assert!(stage.tree().all("Dialog").next().is_some());
            }
            for width in widths {
                stage.resize(*width, 800.0);
                rig.settle(&mut stage);
            }
            rig.press(&mut stage, "escape");
            rig.settle(&mut stage);
            assert_eq!(in_focus(&mut stage), "Shop, live", "{over}, {widths:?}");
        }
    }
}

/// Opens something over the navigator while its item `users` has the focus: the menu of the item,
/// a dialog that this menu opens, the palette, or a dialog that the palette opens.
fn open_from_users(rig: &Rig, stage: &mut Stage<AppView>, way: &str, over: &str) {
    if way == "pointer" {
        menu_of(rig, stage, "TreeItem", "users");
    } else {
        // The item has the focus and its ring in a frame of its own.
        menu_of(rig, stage, "TreeItem", "users");
        rig.press(stage, "escape");
        assert_eq!(in_focus(stage), "users");
        rig.press(stage, way);
    }
    if over.starts_with("menu") {
        assert!(stage.tree().all("MenuItem").next().is_some(), "{way}");
    }
    match over {
        "menu, dialog" => {
            rig.click(stage, "MenuItem", "New document…");
            assert!(stage.tree().all("Dialog").next().is_some(), "{way}");
        }
        "palette, dialog" => {
            stage.enter(">Add project");
            rig.settle(stage);
            rig.press(stage, "enter");
            assert!(stage.tree().all("Dialog").next().is_some(), "{way}");
        }
        _ => {}
    }
}

/// The focus is noted when something is opened over the navigator, and not in the last frame
/// before: a press of the pointer moves the focus and opens the menu at once.
#[test]
fn what_lies_over_the_navigator_gives_the_focus_to_something_drawn_whatever_the_layout_became() {
    covers!(UI: "UX-372");
    let rig = stocked();
    let ways = [
        ("pointer", "menu"),
        ("shift-f10", "menu"),
        ("pointer", "menu, dialog"),
        ("shift-f10", "menu, dialog"),
        ("secondary-k", "palette"),
        ("secondary-k", "palette, dialog"),
    ];
    // The first width is the one in which it is opened.
    let widths = [
        &[1_280.0, 800.0][..],
        &[1_280.0, 360.0],
        &[1_280.0, 800.0, 1_280.0],
        &[1_280.0, 360.0, 800.0, 1_280.0],
        &[800.0, 360.0],
        &[800.0, 1_280.0],
        &[800.0, 360.0, 800.0],
        &[360.0, 800.0],
        &[360.0, 1_280.0],
    ];
    let mut wrong = Vec::new();
    for (way, over) in ways {
        for widths in widths {
            let mut stage = building(&rig);
            let first = widths.first().copied().unwrap_or_default();
            stage.resize(first, 1_600.0);
            rig.settle(&mut stage);
            if first < 1_280.0 {
                rig.click(&mut stage, "Button", "Show navigator");
            }
            open_from_users(&rig, &mut stage, way, over);
            for width in widths.iter().skip(1) {
                stage.resize(*width, 1_600.0);
                rig.settle(&mut stage);
            }
            rig.press(&mut stage, "escape");
            rig.settle(&mut stage);
            let tree = stage.tree();
            assert!(tree.all("Dialog").chain(tree.all("Menu")).next().is_none());
            let drawn = navigator_shown(&mut stage);
            let wanted = if drawn { "users" } else { "Show navigator" };
            let has = tree.focused().map(|node| node.name.clone());
            if has.as_deref() != Some(wanted) {
                wrong.push(format!("{way}, {over}, {widths:?}: {has:?}, not {wanted}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A list that opens in a dialog remembers a control of the dialog. What the dialog itself opened
/// over is not forgotten for that.
#[test]
fn a_list_in_a_dialog_over_the_navigator_does_not_hide_what_the_dialog_lies_over() {
    covers!(UI: "UX-372");
    let rig = stocked();
    for narrow in [800.0, 360.0] {
        let mut stage = building(&rig);
        stage.resize(1_280.0, 1_600.0);
        rig.settle(&mut stage);
        open_from_users(&rig, &mut stage, "pointer", "menu, dialog");
        let list = stage
            .tree()
            .starting("ComboBox", "Add a field of this type");
        stage.click(&list);
        rig.settle(&mut stage);
        assert!(stage.tree().all("ListBox").next().is_some());
        stage.resize(narrow, 1_600.0);
        rig.settle(&mut stage);
        assert!(!navigator_shown(&mut stage));
        assert!(stage.tree().all("ListBox").next().is_some());
        rig.press(&mut stage, "escape");
        assert!(stage.tree().all("ListBox").next().is_none());
        assert!(stage.tree().all("Dialog").next().is_some());
        rig.press(&mut stage, "escape");
        assert!(stage.tree().all("Dialog").next().is_none());
        assert_eq!(in_focus(&mut stage), "Show navigator", "{narrow}");
    }
}

/// A narrow window has no room for some controls of a wide one.
#[test]
fn what_closes_after_its_opener_went_leaves_the_focus_on_something() {
    covers!(UI: "UX-372");
    let rig = stocked();
    let buttons = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let names = tree.all("Button").map(|node| node.name.clone());
        names.collect::<Vec<_>>()
    };
    let mut stage = building(&rig);
    stage.resize(1_280.0, 1_600.0);
    rig.settle(&mut stage);
    let wide = buttons(&mut stage);
    stage.resize(360.0, 1_600.0);
    rig.settle(&mut stage);
    let narrow = buttons(&mut stage);
    let gone: Vec<&String> = wide.iter().filter(|it| !narrow.contains(it)).collect();
    assert!(gone.len() > 1, "{wide:?}, {narrow:?}");
    let mut wrong = Vec::new();
    for name in gone {
        stage.resize(1_280.0, 1_600.0);
        rig.settle(&mut stage);
        tab_to(&mut stage, name);
        rig.press(&mut stage, "secondary-k");
        stage.resize(360.0, 1_600.0);
        rig.settle(&mut stage);
        rig.press(&mut stage, "escape");
        rig.settle(&mut stage);
        if stage.tree().focused().is_none() {
            wrong.push(name);
        }
    }
    assert!(wrong.is_empty(), "nothing has the focus after {wrong:?}");
}

/// A control of a dialog that goes away while it has the focus, over a navigator that a layout
/// closed: the dialog keeps the focus, and what the navigator had is not forgotten.
#[test]
fn a_button_that_goes_away_in_a_dialog_does_not_spend_the_focus_that_the_navigator_owes() {
    covers!(UI: "UX-372");
    let rig = stocked();
    let mut stage = building(&rig);
    stage.resize(1_280.0, 1_600.0);
    rig.settle(&mut stage);
    open_from_users(&rig, &mut stage, "pointer", "menu, dialog");
    rig.click(&mut stage, "TextInput", "Document ID");
    stage.enter("zoe");
    rig.press(&mut stage, "escape");
    stage.resize(800.0, 1_600.0);
    rig.settle(&mut stage);
    assert!(!navigator_shown(&mut stage));
    rig.click(&mut stage, "Button", "Go on");
    assert!(stage.tree().find("Button", "Go on").is_none());
    assert!(stage.tree().all("Dialog").next().is_some());
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Drop it");
    assert!(stage.tree().all("Dialog").next().is_none());
    assert_eq!(in_focus(&mut stage), "Show navigator");
}

/// With the pointer it moves no focus, unless it lies over what has it.
#[test]
fn a_navigator_opened_over_a_field_with_the_pointer_takes_its_focus() {
    covers!(UI: "UX-372");
    let rig = stocked();
    let mut stage = building(&rig);
    stage.resize(800.0, 1_600.0);
    rig.settle(&mut stage);
    rig.click(&mut stage, "TextInput", "Limit");
    rig.press(&mut stage, "secondary-k");
    stage.enter("navigator");
    rig.settle(&mut stage);
    let offer = stage.tree();
    let offer = (offer.nodes.iter())
        .find(|node| node.name.starts_with("Show or hide the navigator"))
        .expect("the palette offers it");
    stage.click(offer);
    rig.settle(&mut stage);
    assert!(navigator_shown(&mut stage));
    assert_eq!(in_focus(&mut stage), "Close navigator");
    stage.press("escape");
    assert_eq!(in_focus(&mut stage), "Limit");
}

#[test]
fn a_layout_that_hides_the_navigator_hands_its_focus_to_the_toggle() {
    covers!(UI: "UX-040", "UX-121");
    for hide in ["class change", "shortcut"] {
        for from in ["Navigator width", "Filter the navigator"] {
            let rig = furnished();
            let mut stage = rig.mount(window(1_280.0, 800.0));
            rig.open_project(&mut stage, "Shop, live");
            if from == "Navigator width" {
                tab_to(&mut stage, from);
            } else {
                stage.click_on("SearchInput", from);
            }
            if hide == "shortcut" {
                rig.press(&mut stage, "secondary-b");
            } else {
                stage.resize(800.0, 800.0);
            }
            rig.settle(&mut stage);
            assert!(!navigator_shown(&mut stage), "{hide}, {from}");
            assert_eq!(in_focus(&mut stage), "Show navigator", "{hide}, {from}");
        }
    }
    let rig = furnished();
    // Its closing button is drawn over the workspace alone, and not beside it. What opened it
    // is drawn there, and has the focus.
    let mut stage = rig.mount(window(800.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    rig.click(&mut stage, "Tab", "Shop, live");
    rig.press(&mut stage, "secondary-b");
    assert_eq!(in_focus(&mut stage), "Close navigator");
    stage.resize(1_280.0, 800.0);
    rig.settle(&mut stage);
    assert!(navigator_shown(&mut stage));
    assert_eq!(in_focus(&mut stage), "Shop, live");
}

#[test]
fn the_navigator_over_the_workspace_is_resized_within_what_the_window_holds() {
    covers!(UI: "UX-002", "UX-121");
    let rig = furnished();
    let mut stage = rig.mount(window(800.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-b");
    let width = |stage: &mut Stage<AppView>| stage.node("Navigation", "Navigator").width();
    let before = width(&mut stage);
    let (x, y) = stage.node("Splitter", "Navigator width").middle();
    stage.drag((x, y), (x + 30.0, y));
    assert!(navigator_shown(&mut stage), "dragging it does not close it");
    let dragged = width(&mut stage);
    assert!(
        (dragged - before - 30.0).abs() < 2.0,
        "{before} to {dragged}"
    );
    // However far it is dragged, some of the workspace is left to press.
    stage.drag((x + 30.0, y), (790.0, y));
    let widest = width(&mut stage);
    assert!(widest > dragged && widest < 700.0, "{widest}");
    // It is one of the stops while the navigator is open.
    tab_to(&mut stage, "Navigator width");
    stage.press("left");
    let kept = width(&mut stage);
    assert!(kept < widest, "{widest} to {kept}");
    stage.press("escape");
    assert!(!navigator_shown(&mut stage));
    rig.press(&mut stage, "secondary-b");
    assert!((width(&mut stage) - kept).abs() < 1.0, "it is kept");
}

#[test]
fn what_a_held_shortcut_opened_is_not_closed_by_its_repeats() {
    covers!(UI: "UX-121");
    let rig = crate::firestore::stocked();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    crate::firestore::collection(&rig, &mut stage, "users");
    for key in ["secondary-k", "secondary-p"] {
        let is_open = |stage: &mut Stage<AppView>| stage.tree().all("Dialog").next().is_some();
        assert!(!is_open(&mut stage), "{key}");
        stage.hold(key);
        for _ in 0..3 {
            assert!(is_open(&mut stage), "{key}");
            stage.repeat(key);
        }
        assert!(is_open(&mut stage), "{key}");
        stage.let_go(key);
        // Another press closes it.
        rig.press(&mut stage, key);
        assert!(!is_open(&mut stage), "{key}");
    }
}

#[test]
fn the_shortcuts_of_the_scale_repeat_while_they_are_held_and_no_other_does() {
    covers!(UI: "UX-068", "UX-121");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let scale = |stage: &mut Stage<AppView>| {
        stage.read(|view| (view.front().preferences().scale * 100.0).round() as i32)
    };
    let first = scale(&mut stage);
    for key in ["secondary-=", "secondary--"] {
        let before = scale(&mut stage);
        stage.hold(key);
        rig.settle(&mut stage);
        let once = scale(&mut stage);
        assert_ne!(once, before, "{key}");
        stage.repeat(key);
        rig.settle(&mut stage);
        let twice = scale(&mut stage);
        assert_ne!(twice, once, "{key} does not repeat");
        stage.let_go(key);
    }
    assert_eq!(scale(&mut stage), first);
    rig.open_project(&mut stage, "Shop, live");
    stage.hold("secondary-b");
    assert!(!navigator_shown(&mut stage));
    stage.repeat("secondary-b");
    rig.settle(&mut stage);
    assert!(!navigator_shown(&mut stage), "a held shortcut acts once");
    stage.let_go("secondary-b");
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
    rig.open_project(&mut stage, "Shop, live");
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
    // Last: Clippy reports `stops += 1` above when a constant stands before it.
    covers!(UI: "UX-002", "UX-121");
}

#[test]
fn tabs_open_switch_move_pin_and_close() {
    covers!(UI: "UX-021", "UX-305", "UX-308");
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
    // The cross at the end of a tab is for the pointer alone, and told to nobody.
    let cross = |stage: &mut Stage<AppView>, tab: &str| {
        let [_, top, right, bottom] = stage.node("Tab", tab).bounds.unwrap();
        stage.advance(std::time::Duration::from_secs(1));
        stage.click_at((right - 14.0, f32::midpoint(top, bottom)));
        rig.settle(stage);
    };
    cross(&mut stage, "On this machine");
    assert_eq!(tabs(&mut stage), ["Analytics", "Shop, live"]);
    rig.press(&mut stage, "secondary-shift-t");
    assert_eq!(tabs(&mut stage).len(), 3);
    menu(&mut stage, "On this machine", "Pin tab");
    assert_eq!(tabs(&mut stage)[0], "On this machine");
    // A pinned tab has no cross to close it by mistake.
    cross(&mut stage, "On this machine");
    assert_eq!(tabs(&mut stage).len(), 3);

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
    covers!(UI: "UX-003", "CON-108");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.open_project(&mut stage, "Analytics");
    let button = stage.tree().starting("Button", "Analytics · ");
    stage.click(&button);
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
    assert_eq!(tabs(&mut stage).len(), 2);
    assert!(stage.tree().find("Dialog", "Connections").is_none());
}

/// Opens the switcher from the tab of the connection `name`.
pub fn switches(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    rig.open_project(stage, name);
    let button = stage.tree().starting("Button", &format!("{name} · "));
    stage.click(&button);
    rig.settle(stage);
    assert!(stage.tree().find("Dialog", "Connections").is_some());
}

#[test]
fn the_switcher_offers_a_search_above_eight_connections() {
    covers!(UI: "UX-003");
    let rig = Rig::open();
    for at in 0..8 {
        rig.add_key(&format!("Project {at}"), Tag::Development, PROJECT);
    }
    let search = "Search connections";
    let mut stage = rig.mount(window(1_280.0, 800.0));
    switches(&rig, &mut stage, "Project 0");
    assert!(stage.tree().find("SearchInput", search).is_none());
    rig.add_key("Orders", Tag::Production, PROJECT);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    switches(&rig, &mut stage, "Project 0");
    // It has the focus.
    assert_eq!(stage.tree().focused().unwrap().name, search);
    stage.enter("orders");
    rig.settle(&mut stage);
    let tree = stage.tree();
    let dialog = tree.get("Dialog", "Connections");
    let listed: Vec<&str> = tree
        .all("Button")
        .filter(|it| tree.is_inside(it, dialog) && it.name.contains(" · "))
        .map(|it| it.name.as_str())
        .collect();
    assert_eq!(listed, ["Orders · Production"]);
}

#[test]
fn the_switchers_grouping_is_read_again_at_the_next_start() {
    covers!(UI: "CON-108");
    let groups_by = |stage: &mut Stage<AppView>| {
        ["Your groups", "Credential"]
            .map(|it| stage.node("RadioButton", it).toggled.as_deref() == Some("True"))
    };
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    switches(&rig, &mut stage, "Analytics");
    assert_eq!(groups_by(&mut stage), [true, false]);
    rig.click(&mut stage, "RadioButton", "Credential");
    drop(stage);
    let later = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    let mut stage = later.mount(window(1_280.0, 800.0));
    // The tabs of the last time are open again.
    later.click(&mut stage, "Button", "Home");
    switches(&later, &mut stage, "Analytics");
    assert_eq!(groups_by(&mut stage), [false, true]);
}

#[test]
fn the_path_says_what_is_open_and_goes_to_the_projects_of_a_group() {
    covers!(UI: "UX-123");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    assert!(says(&mut stage, "Status", "No connection"));
    rig.open_project(&mut stage, "Shop, staging");
    assert!(says(&mut stage, "Label", "Staging · Read-only"));
    assert!(says(&mut stage, "Button", "Database (default)"));
    let status = stage.tree().starting("Status", "Online · ");
    assert!(status.name.contains("Shop, staging · Staging · read-only"));

    rig.click(&mut stage, "Button", "Shop");
    rig.click(&mut stage, "MenuItem", "Shop");
    let live = stage.tree().starting("MenuItem", "Shop, live");
    stage.click(&live);
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage), ["Shop, staging", "Shop, live"]);
    assert!(says(&mut stage, "Label", "Production · Read and write"));
    rig.click(&mut stage, "Button", "Home");
    assert!(says(&mut stage, "Status", "No connection"));
    assert!(!says(&mut stage, "Label", "Production · Read and write"));
}

fn says(stage: &mut Stage<AppView>, role: &str, name: &str) -> bool {
    stage.tree().find(role, name).is_some()
}

#[test]
fn the_sidebar_shows_how_each_service_answered_and_is_filtered() {
    covers!(UI: "CON-002");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    let items = |stage: &mut Stage<AppView>| -> Vec<String> {
        let tree = stage.tree();
        tree.all("TreeItem").map(|item| item.name.clone()).collect()
    };
    assert_eq!(items(&mut stage)[..2], ["Overview", "Firestore"]);
    for (answer, word) in [
        (Answer::Refused, "Refused"),
        (Answer::Reachable, "Reachable"),
    ] {
        rig.network.answer(answer);
        rig.click(&mut stage, "Button", "Test connection");
        let storage = stage.node("TreeItem", "Cloud Storage");
        assert_eq!(storage.description, word);
        // Firestore, which is browsed here, speaks up only when something is wrong.
        let firestore = stage.node("TreeItem", "Firestore");
        let refused = answer == Answer::Refused;
        assert_eq!(firestore.description.starts_with(word), refused);
    }

    stage.click_on("SearchInput", "Filter the navigator");
    stage.enter("fire");
    assert_eq!(items(&mut stage), ["Firestore"]);
    stage.enter("nothing like it");
    assert_eq!(items(&mut stage), Vec::<String>::new());
    assert!(says(
        &mut stage,
        "Label",
        "Nothing matches among what is loaded."
    ));
}

#[test]
fn the_interface_scales_with_its_shortcut_and_holds_together() {
    covers!(UI: "UX-068", "UX-124");
    for percent in [80_u8, 200] {
        let rig = furnished();
        rig.set("appearance.scale_percent", percent);
        // At twice the size, the narrowest layout needs a window twice as wide (UX-042).
        let high =
            |height: f32| WIDTHS.map(|width| window(width.max(f32::from(percent) * 3.6), height));
        // As windows are, and so high that nothing has to be scrolled to.
        let setups = [high(900.0), high(HIGH)].concat();
        each_screen(&rig, setups[0], &setups, |screen, setup, stage| {
            assert_eq!(
                stage.tree().problems(),
                Vec::<String>::new(),
                "{screen} at {}, {percent}%",
                setup.width
            );
            if setup.height >= HIGH {
                assert_eq!(
                    stage.tree().misplaced(setup.width, setup.height),
                    Vec::<String>::new(),
                    "{screen} at {}, {percent}%",
                    setup.width
                );
            }
        });
    }
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Production, PROJECT);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    let before = stage.node("Button", "Add project").height();
    rig.press(&mut stage, "secondary-=");
    assert!(stage.node("Button", "Add project").height() > before);
    rig.press(&mut stage, "secondary-0");
    assert!((stage.node("Button", "Add project").height() - before).abs() < 0.5);
    // By a tenth each time, to twice and to four fifths of the size, and no further.
    let percent = || rig.setting("appearance.scale_percent");
    assert_eq!(percent(), 100);
    for (keys, step, last) in [("secondary-=", 10, 200), ("secondary--", -10, 80)] {
        let mut now = percent().as_i64().unwrap();
        while now != last {
            now = now.saturating_add(step);
            rig.press(&mut stage, keys);
            assert_eq!(percent(), now, "{keys}");
        }
        rig.press(&mut stage, keys);
        assert_eq!(percent(), last, "{keys}");
    }
}

/// The default database is marked read-only and the connection is not: both bars say so.
#[test]
fn a_database_marked_read_only_is_said_in_both_bars() {
    covers!(UI: "SEC-110");
    let rig = Rig::open();
    let id = rig.add_key("Shop", Tag::Production, PROJECT);
    let mark = serde_json::json!({
        "connection": id, "kind": "firestore_database", "name": "(default)", "read_only": true,
    });
    rig.call_elsewhere::<SetReadOnlyMark>(serde_json::from_value(mark).unwrap(), "")
        .unwrap();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.open_project(&mut stage, "Shop");
    let tree = stage.tree();
    assert!(
        tree.find("Label", "Production · Database read-only")
            .is_some()
    );
    let status = tree.all("Status").find(|node| node.name.contains("Shop"));
    assert!(status.unwrap().name.ends_with("database read-only"));
}

/// The button is still there while the test it started runs, and keeps the focus.
#[test]
fn testing_from_the_status_bar_keeps_the_focus() {
    covers!(UI: "UX-121");
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Production, PROJECT);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.open_project(&mut stage, "Shop");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Test connection");
    let tree = stage.tree();
    let focused = tree.focused().unwrap();
    assert!(focused.name == "Test connection" && focused.disabled);
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(stage.tree().focused().unwrap().name, "Test connection");
}

/// Turning the wheel over a bar, which does not scroll, draws nothing. A window that is narrower
/// than the narrowest layout is scrolled sideways as a whole.
#[test]
fn the_wheel_over_a_bar_draws_nothing() {
    covers!(UI: "UX-085", "UX-042");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    let bar = (640.0, 790.0);
    stage.point_at(bar);
    stage.settle();
    let before = stage.drawn();
    for _ in 0..10 {
        stage.wheel(bar, (0.0, -30.0));
    }
    assert_eq!(stage.drawn(), before);
    rig.adapt(&mut stage, window(300.0, 700.0));
    rig.settle(&mut stage);
    stage.wheel((150.0, 690.0), (-40.0, 0.0));
    stage.settle();
    let across = stage.node("ScrollBar", "Window, across");
    assert_eq!(across.number, Some(40.0));
}
