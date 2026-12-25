//! The application with the keyboard of a Mac, which every machine can play.

use firecraft_testkit::covers;
use gpui::{Modifiers, MouseButton};

use crate::firestore::{collection, select, stocked, tabs};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};

const PALETTE: &str = "Search or run a command";

#[test]
fn its_shortcuts_are_those_of_a_mac() {
    covers!(UI: "UX-140");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 4_000.0).mac());
    collection(&rig, &mut stage, "users");
    rig.press(&mut stage, "ctrl-k");
    assert!(!has(&mut stage, "Dialog", PALETTE));
    rig.press(&mut stage, "cmd-k");
    assert!(has(&mut stage, "Dialog", PALETTE));
    rig.press(&mut stage, "escape");

    // One tab goes from a collection to another, back and forward.
    let first = tabs(&mut stage);
    rig.click(&mut stage, "TreeItem", "teams");
    let second = tabs(&mut stage);
    assert_ne!(first, second);
    rig.press(&mut stage, "cmd-[");
    assert_eq!(tabs(&mut stage), first);
    rig.press(&mut stage, "cmd-]");
    assert_eq!(tabs(&mut stage), second);
    rig.press(&mut stage, "cmd-[");

    // Going back reads nothing until it is asked for.
    rig.click(&mut stage, "Button", "Load");

    // Cmd adds a row to those selected, and in the navigator it opens a tab beside.
    select(&rig, &mut stage, "berto", Modifiers::none());
    select(&rig, &mut stage, "fumiko", Modifiers::command());
    assert_says(&mut stage, "2 selected");
    let before = tabs(&mut stage);
    let teams = stage.node("TreeItem", "teams");
    stage.click_with(teams.middle(), MouseButton::Left, Modifiers::command());
    rig.settle(&mut stage);
    let after = tabs(&mut stage);
    assert!(after.starts_with(&before) && after.len() > before.len());
}

#[test]
fn a_reference_is_followed_with_cmd() {
    covers!(UI: "FS-204");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0).mac());
    collection(&rig, &mut stage, "users");
    let follow = |stage: &mut _, held| {
        select(&rig, stage, "teams/blue", held);
        tabs(stage)
    };
    let before = follow(&mut stage, Modifiers::control());
    assert_eq!(before, ["Shop, live", "users"], "Ctrl is not Cmd");
    let after = follow(&mut stage, Modifiers::command());
    assert_eq!(after, ["Shop, live", "users", "blue"]);
}

#[test]
fn its_shortcuts_are_named_as_on_a_mac() {
    covers!(UI: "UX-142");
    let rig = Rig::open();
    let mut stage = rig.mount(window(1_280.0, 4_000.0).mac());
    rig.press(&mut stage, "cmd-,");
    rig.click(&mut stage, "Button", "Behavior");
    assert_says(&mut stage, "Cmd+K");
    assert!(!says(&mut stage, "Ctrl+K"));
}
