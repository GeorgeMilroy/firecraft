//! What a user does shows in the first frame after it, before anything that takes time has begun.
//! How long that frame takes, and that work shows its progress after a tenth of a second, is seen
//! on the reference machine (ARC-064).

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Stage, Tree};

use crate::editing::{beside, types};
use crate::firestore::{collection, stocked};
use crate::pictures::first;
use crate::rig::Rig;

/// The first frame after `act` shows what `there` looks for, which was not there before.
#[track_caller]
fn at_once(
    stage: &mut Stage<AppView>,
    what: &str,
    there: impl Fn(&Tree) -> bool,
    act: impl FnOnce(&mut Stage<AppView>) -> Option<Tree>,
) {
    assert!(!there(&stage.tree()), "{what}: it is there already");
    let frame = act(stage).unwrap_or_else(|| panic!("{what}: nothing is drawn"));
    assert!(there(&frame), "{what}: the first frame does not show it");
}

fn shows<'a>(role: &'a str, name: &'a str) -> impl Fn(&Tree) -> bool + 'a {
    move |tree| tree.find(role, name).is_some()
}

fn click<'a>(
    role: &'a str,
    name: &'a str,
) -> impl FnOnce(&mut Stage<AppView>) -> Option<Tree> + 'a {
    move |stage| {
        let node = stage.node(role, name);
        stage.click_and_look(&node)
    }
}

fn press(key: &str) -> impl FnOnce(&mut Stage<AppView>) -> Option<Tree> + '_ {
    move |stage| stage.press_and_look(key)
}

fn open(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    stage
}

#[test]
fn an_action_shows_in_the_first_frame_after_its_input() {
    covers!(UI: "ARC-064");
    let rig = stocked();
    let mut stage = open(&rig);
    for view in ["JSON", "Tree", "Table"] {
        let is_on = |tree: &Tree| {
            let choice = tree.get("RadioButton", view);
            choice.toggled.as_deref() == Some("True") || choice.selected == Some(true)
        };
        at_once(&mut stage, view, is_on, click("RadioButton", view));
    }
    at_once(
        &mut stage,
        "a panel",
        shows("Form", "Query"),
        click("Button", "Query"),
    );
    at_once(
        &mut stage,
        "a menu",
        shows("MenuItem", "Settings"),
        click("Button", "Menu"),
    );
    rig.press(&mut stage, "escape");
    let is_open = |tree: &Tree| tree.all("Dialog").count() > 0;
    at_once(&mut stage, "the palette", is_open, press("secondary-k"));
    rig.press(&mut stage, "escape");
    let is_away = |tree: &Tree| tree.find("Navigation", "Navigator").is_none();
    at_once(&mut stage, "the navigator", is_away, press("secondary-b"));
    let is_sorted = |tree: &Tree| tree.get("ColumnHeader", "age").sort.is_some();
    at_once(
        &mut stage,
        "a sort",
        is_sorted,
        click("ColumnHeader", "age"),
    );
    let ada = stage.tree().starting("GridCell", "ada");
    let is_selected = |tree: &Tree| tree.get("Row", "ada").selected == Some(true);
    at_once(&mut stage, "a row", is_selected, |stage| {
        stage.click_and_look(&ada)
    });
    at_once(
        &mut stage,
        "Settings",
        shows("Heading", "Settings"),
        press("secondary-,"),
    );
}

/// What has to wait for a server says so in that frame, which is all there is for as long as
/// nothing answers.
#[test]
fn work_that_begins_shows_its_progress_in_the_first_frame() {
    covers!(UI: "ARC-064");
    let rig = stocked();
    let mut stage = open(&rig);
    let works = shows("Button", "Stop");
    rig.network.gate.hold();
    at_once(&mut stage, "a refresh", &works, click("Button", "Refresh"));
    rig.settle(&mut stage);
    assert!(works(&stage.tree()), "and goes on saying it");
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.network.gate.hold();
    at_once(
        &mut stage,
        "a collection",
        &works,
        click("TreeItem", "orders"),
    );
    rig.network.gate.release();
    rig.settle(&mut stage);
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "age", "Value", "37");
    rig.press(&mut stage, "ctrl-s");
    rig.network.gate.hold();
    let saves = |tree: &Tree| {
        let mut nodes = tree.nodes.iter();
        nodes.any(|node| node.busy || node.name.contains("Saving"))
    };
    at_once(&mut stage, "a save", saves, click("Button", "Save"));
    rig.network.gate.release();
    rig.settle(&mut stage);
}
