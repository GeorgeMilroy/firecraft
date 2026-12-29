//! What the window holds at every width, down to the smallest one, and how the keyboard goes
//! through it: which regions there are, in which order Tab reaches what is in them, and what Escape
//! and a held shortcut do there.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage, Tree};

use crate::firestore::{collection, stocked};
use crate::pictures::furnished;
use crate::querying::building;
use crate::rig::window;
use crate::say::{fill, has};
use crate::shell::is_walked;

/// The smallest window that the app asks its host for (UX-042).
const SMALLEST: (f32, f32) = (360.0, 320.0);
/// The least height of what stands between the bars in it: some rows.
const LEAST_CONTENT: f32 = 180.0;
/// The regions of the shell that are there whatever is shown, and the navigator.
const REGIONS: [(&str, &str); 4] = [
    ("Banner", "Top bar"),
    ("Navigation", "Navigator"),
    ("Main", "Workspace"),
    ("ContentInfo", "Status bar"),
];

/// The part that two boxes share, as wide and high as it is.
fn shared(one: [f32; 4], other: [f32; 4]) -> (f32, f32) {
    (
        one[2].min(other[2]) - one[0].max(other[0]),
        one[3].min(other[3]) - one[1].max(other[1]),
    )
}

fn in_focus(stage: &mut Stage<AppView>) -> Node {
    let tree = stage.tree();
    tree.focused().expect("nothing has the focus").clone()
}

fn has_menu(tree: &Tree) -> bool {
    tree.all("Menu").next().is_some()
}

/// Goes on with `key` until the control `name` has the focus.
fn goes_to(stage: &mut Stage<AppView>, key: &str, name: &str) {
    for _ in 0..200 {
        stage.press(key);
        if in_focus(stage).name == name {
            return;
        }
    }
    panic!("{key} does not reach {name}");
}

/// Goes through the whole window with Tab. Every control comes into view when it is reached: with
/// its whole ring, or, where it is as wide as the window, from its start and with most of it.
fn comes_into_view(screen: &str, stage: &mut Stage<AppView>, (width, height): (f32, f32)) {
    let stops = is_walked(screen, width, stage);
    for _ in 0..stops.len() {
        stage.step("tab");
        let rings = stage.rings();
        let owner = {
            let tree = stage.tree();
            tree.focus_owner().expect("nothing has the focus").clone()
        };
        let at = owner.bounds.expect("it has bounds");
        let (across, along) = shared(at, [0.0, 0.0, width, height]);
        let is_large = owner.width() > width - 8.0 || owner.height() > height / 2.0;
        assert!(
            across > 0.0 && along > 0.0,
            "{screen}, {width} by {height}: {owner} is out of view"
        );
        if is_large {
            assert!(
                at[0] >= 0.0 && across >= owner.width().min(width) * 0.75,
                "{screen}, {width} by {height}: of {owner} only {across} is seen"
            );
        } else {
            assert_eq!(
                rings.len(),
                1,
                "{screen}, {width} by {height}: the ring of {owner} is not whole"
            );
        }
    }
}

/// The regions are there once each, with their role and their name, and none lies over another.
/// The navigator is beside the workspace from Expanded up, and over it or in its place below that.
#[test]
fn the_shell_has_its_regions_in_every_class() {
    covers!(UI: "UX-001");
    let rig = furnished();
    for (width, beside, page) in [
        (400.0, false, true),
        (800.0, false, false),
        (1_280.0, true, false),
        (1_920.0, true, false),
    ] {
        let mut stage = rig.mount(window(width, 900.0));
        rig.open_project(&mut stage, "Shop, live");
        let there = |tree: &Tree| -> Vec<&str> {
            let is_there = |(role, name): &(&str, &str)| {
                let found: Vec<&str> = tree.all(role).map(|it| it.name.as_str()).collect();
                assert!(found.is_empty() || found == [*name], "{width}: {found:?}");
                !found.is_empty()
            };
            REGIONS
                .iter()
                .filter(|it| is_there(it))
                .map(|(role, _)| *role)
                .collect()
        };
        let tree = stage.tree();
        let mut expected = vec!["Banner", "Main", "ContentInfo"];
        if beside {
            expected.insert(1, "Navigation");
        }
        assert_eq!(there(&tree), expected, "{width}");
        assert_eq!(tree.problems(), Vec::<String>::new(), "{width}");
        let boxes: Vec<_> = REGIONS
            .iter()
            .filter_map(|(role, name)| tree.find(role, name))
            .collect();
        for (at, one) in boxes.iter().enumerate() {
            for other in boxes.iter().skip(at.saturating_add(1)) {
                let (across, along) = shared(one.bounds.unwrap(), other.bounds.unwrap());
                assert!(
                    across <= 1.0 || along <= 1.0,
                    "{width}: {one} lies over {other}"
                );
            }
        }
        // Opened where it was not there, it takes the place of the workspace: as a page of its
        // own, or over it.
        if !beside {
            rig.press(&mut stage, "secondary-b");
            let tree = stage.tree();
            assert_eq!(
                there(&tree),
                ["Banner", "Navigation", "ContentInfo"],
                "{width}"
            );
            let navigator = tree.get("Navigation", "Navigator").width();
            assert_eq!(navigator >= width - 1.0, page, "{width}: {navigator}");
        }
    }
}

/// A window that is narrower than the narrowest layout shows a part of it, and Tab brings the rest
/// into view.
#[test]
fn every_control_is_reached_in_a_window_narrower_than_the_layout() {
    covers!(UI: "UX-042");
    let rig = furnished();
    let size = (300.0, 700.0);
    let mut stage = rig.mount(window(size.0, size.1));
    let bar = stage.node("Banner", "Top bar");
    assert!((bar.width() - 360.0).abs() < 1.0, "{bar}");
    comes_into_view("Home", &mut stage, size);
    rig.press(&mut stage, "secondary-,");
    comes_into_view("Settings", &mut stage, size);
    // By its keys, since it may be scrolled out of view.
    goes_to(&mut stage, "shift-tab", "Home");
    rig.press(&mut stage, "enter");
    rig.open_project(&mut stage, "Shop, live");
    comes_into_view("a project", &mut stage, size);
    // From 360 points up the layout is as wide as the window.
    for width in [360.0, 800.0, 1_920.0] {
        rig.adapt(&mut stage, window(width, size.1));
        let bar = stage.node("Banner", "Top bar");
        assert!((bar.width() - width).abs() < 1.0, "{width}: {bar}");
    }
}

#[test]
fn in_the_smallest_window_the_bars_some_content_and_every_control_are_there() {
    covers!(UI: "UX-042", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(window(SMALLEST.0, SMALLEST.1));
    let check = |screen: &str, content: (&str, &str), stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let whole = [0.0, 0.0, SMALLEST.0, SMALLEST.1];
        for (role, name) in [REGIONS[0], content, REGIONS[3]] {
            let node = tree.get(role, name);
            let (across, along) = shared(node.bounds.unwrap(), whole);
            assert!(
                (across - node.width()).abs() < 1.0 && (along - node.height()).abs() < 1.0,
                "{screen}: {node} is cut"
            );
        }
        let room = tree.get(content.0, content.1).height();
        assert!(room >= LEAST_CONTENT, "{screen}: {room} points");
        comes_into_view(screen, stage, SMALLEST);
    };
    check("Home", REGIONS[2], &mut stage);
    rig.press(&mut stage, "secondary-,");
    check("Settings", REGIONS[2], &mut stage);
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Shop, live");
    check("a project", REGIONS[2], &mut stage);
    rig.press(&mut stage, "secondary-b");
    check("the navigator", REGIONS[1], &mut stage);
}

/// Tab goes down the window, and from left to right in what stands side by side: it goes back up
/// once, from the last stop to the first.
#[test]
fn the_keyboard_goes_in_reading_order_with_its_ring_in_the_window() {
    covers!(UI: "UX-121");
    let rig = furnished();
    for width in [360.0, 800.0, 1_920.0] {
        // So high that nothing scrolls.
        let height = 7_000.0;
        let mut stage = rig.mount(window(width, height));
        for screen in ["Home", "Settings"] {
            if screen == "Settings" {
                rig.press(&mut stage, "secondary-,");
            }
            let stops = is_walked(screen, width, &mut stage);
            for _ in 0..stops.len() {
                stage.step("tab");
                let rings = stage.rings();
                assert_eq!(
                    rings.len(),
                    1,
                    "{screen} at {width}: {:?}",
                    in_focus(&mut stage).name
                );
                let [left, top, right, bottom] = rings[0];
                assert!(
                    left >= -1.0 && top >= -1.0 && right <= width + 1.0 && bottom <= height + 1.0,
                    "{screen} at {width}: the ring is at {rings:?}"
                );
            }
            let next = stops.iter().skip(1).chain(stops.first());
            let back: Vec<String> = stops
                .iter()
                .zip(next)
                .filter(|(from, to)| {
                    let ([_, top, right, _], [left, ..]) =
                        (from.bounds.unwrap(), to.bounds.unwrap());
                    to.middle().1 < top && left < right
                })
                .map(|(from, to)| format!("{from} to {to}"))
                .collect();
            assert_eq!(back.len(), 1, "{screen} at {width}: {back:#?}");
        }
    }
}

#[test]
fn escape_closes_a_menu_over_the_navigator_and_then_the_navigator() {
    covers!(UI: "UX-121");
    let rig = furnished();
    let mut stage = rig.mount(window(800.0, 800.0));
    rig.open_project(&mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-b");
    let navigator = |stage: &mut Stage<AppView>| has(stage, "Navigation", "Navigator");
    stage.click_on("Button", "Menu");
    let tree = stage.tree();
    assert!(has_menu(&tree) && navigator(&mut stage));
    rig.press(&mut stage, "escape");
    assert!(!has_menu(&stage.tree()));
    assert!(navigator(&mut stage), "one Escape closed both");
    rig.press(&mut stage, "escape");
    assert!(!navigator(&mut stage));
}

#[test]
fn escape_with_nothing_open_leaves_the_focus_and_the_text_as_they_are() {
    covers!(UI: "UX-121");
    let rig = furnished();
    for width in [400.0, 800.0, 1_280.0] {
        let mut stage = rig.mount(window(width, 800.0));
        rig.press(&mut stage, "secondary-,");
        fill(&rig, &mut stage, "Search settings", "theme");
        rig.press(&mut stage, "escape");
        let field = in_focus(&mut stage);
        assert_eq!(
            (field.name.as_str(), field.value.as_str()),
            ("Search settings", "theme"),
            "{width}"
        );
        for name in ["Home", "Menu"] {
            goes_to(&mut stage, "shift-tab", name);
            // The first may put a tooltip away.
            for _ in 0..2 {
                rig.press(&mut stage, "escape");
                assert_eq!(in_focus(&mut stage).name, name, "{width}");
            }
        }
        let field = stage.tree();
        let field = field.nodes.iter().find(|it| it.name == "Search settings");
        assert_eq!(field.unwrap().value, "theme", "{width}");
    }
}

/// In the narrowest layout the navigator is a page of its own. What is under it is neither told nor
/// reached, and is as it was once the page is closed.
#[test]
fn what_is_under_the_page_of_the_navigator_is_kept_and_not_told() {
    covers!(UI: "UX-040", "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    stage.resize(400.0, 1_600.0);
    rig.settle(&mut stage);
    fill(&rig, &mut stage, "Limit", "7");
    let under = |stage: &mut Stage<AppView>| -> Vec<Node> {
        let tree = stage.tree();
        let Some(main) = tree.find("Main", "Workspace") else {
            return Vec::new();
        };
        let inside = tree.nodes.iter().filter(|it| tree.is_inside(it, main));
        inside.filter(|it| it.takes_focus()).cloned().collect()
    };
    let before = under(&mut stage);
    assert!(before.iter().any(|it| it.name == "Limit"));
    rig.press(&mut stage, "secondary-b");
    let tree = stage.tree();
    let told = tree.nodes.iter().find(|it| {
        let mut before = before.iter();
        before.any(|under| under.id == it.id)
    });
    assert!(told.is_none(), "{told:?}");
    let stops = stage.walk(true);
    let reached = stops.iter().find(|stop| {
        let mut before = before.iter();
        before.any(|under| under.id == stop.id)
    });
    assert!(reached.is_none(), "{reached:?}");
    rig.press(&mut stage, "escape");
    if has(&mut stage, "Navigation", "Navigator") {
        // The first put a tooltip away.
        rig.press(&mut stage, "escape");
    }
    let names = |nodes: &[Node]| -> Vec<String> {
        nodes
            .iter()
            .map(|it| format!("{} {}", it.name, it.value))
            .collect()
    };
    assert_eq!(names(&under(&mut stage)), names(&before));
    assert_eq!(stage.node("TextInput", "Limit").value, "7");
}

/// What a held shortcut sends again does nothing more, and nothing of it comes to the field that
/// has the focus.
#[test]
fn a_held_shortcut_acts_once_and_its_repeats_reach_nothing_else() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    fill(&rig, &mut stage, "Limit", "7");
    let edge = "Width of the details";
    let open = |stage: &mut Stage<AppView>| {
        (
            has(stage, "Navigation", "Navigator"),
            has(stage, "Splitter", edge),
        )
    };
    assert_eq!(open(&mut stage), (true, false));
    for (key, after) in [
        ("secondary-b", (false, false)),
        ("secondary-i", (false, true)),
    ] {
        stage.hold(key);
        rig.settle(&mut stage);
        assert_eq!(open(&mut stage), after, "{key}");
        for _ in 0..7 {
            stage.repeat(key);
            rig.settle(&mut stage);
            assert_eq!(open(&mut stage), after, "{key} acted again");
        }
        stage.let_go(key);
        let field = in_focus(&mut stage);
        assert_eq!(
            (field.name.as_str(), field.value.as_str()),
            ("Limit", "7"),
            "{key}"
        );
    }
}

#[test]
fn the_menu_shows_its_ring_to_the_keyboard_and_not_to_the_pointer() {
    covers!(UI: "UX-121");
    let rig = furnished();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    rig.click(&mut stage, "Button", "Menu");
    rig.click(&mut stage, "MenuItem", "About FireCraft");
    assert!(!has_menu(&stage.tree()));
    assert_eq!(stage.rings(), Vec::<[f32; 4]>::new());
    // The same of a menu that is closed without a choice.
    let menu = stage.node("Button", "Menu");
    stage.click(&menu);
    assert!(has_menu(&stage.tree()));
    stage.click_at((640.0, 600.0));
    assert!(!has_menu(&stage.tree()));
    assert_eq!(stage.rings(), Vec::<[f32; 4]>::new());
    goes_to(&mut stage, "tab", "Menu");
    rig.press(&mut stage, "enter");
    assert!(has_menu(&stage.tree()));
    rig.press(&mut stage, "escape");
    assert!(!has_menu(&stage.tree()));
    assert_eq!(in_focus(&mut stage).name, "Menu");
    assert_eq!(stage.rings().len(), 1);
}

/// Home and a table in the smallest window.
#[test]
fn pictures_of_the_smallest_window() {
    covers!(UI: "UX-046", "UX-042");
    let rig = stocked();
    let setup = window(SMALLEST.0, SMALLEST.1);
    let mut stage = rig.mount(setup);
    stage.matches("smallest-home-light-360");
    drop(stage);
    let mut stage = rig.mount(window(1_280.0, 800.0));
    collection(&rig, &mut stage, "users");
    rig.adapt(&mut stage, setup);
    rig.settle(&mut stage);
    stage.matches("smallest-table-light-360");
}
