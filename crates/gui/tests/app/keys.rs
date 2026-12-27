//! A piece of work done from its start to its end without a pointer.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::held;
use crate::firestore::stocked;
use crate::pictures::first;
use crate::rig::Rig;
use crate::say::{assert_says, has};

/// Goes on with Tab until the focus is on the control of `role` whose name starts with `name`.
fn go(rig: &Rig, stage: &mut Stage<AppView>, role: &str, name: &str) {
    let mut met = Vec::new();
    for _ in 0..200 {
        let tree = stage.tree();
        if let Some(now) = tree.focused() {
            if now.role == role && now.name.starts_with(name) {
                return;
            }
            met.push(now.to_string());
        }
        rig.press(stage, "tab");
    }
    panic!("Tab does not reach {role} {name}: {met:#?}");
}

/// Goes on with `key` until the item in focus is `name`.
fn along(rig: &Rig, stage: &mut Stage<AppView>, key: &str, name: &str) {
    let mut met = Vec::new();
    for _ in 0..50 {
        let now = stage.tree().focused().map(|it| it.name.clone());
        let now = now.unwrap_or_default();
        if now.starts_with(name) {
            return;
        }
        met.push(now);
        rig.press(stage, key);
    }
    panic!("{key} does not reach {name}: {met:#?}");
}

#[test]
fn a_document_is_found_changed_and_saved_with_the_keyboard_alone() {
    covers!(UI: "PRD-010", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    go(&rig, &mut stage, "Button", "Shop, live, project ");
    rig.press(&mut stage, "enter");
    go(&rig, &mut stage, "Button", "Open Firestore");
    rig.press(&mut stage, "enter");
    go(&rig, &mut stage, "TreeItem", "");
    along(&rig, &mut stage, "down", "(default)");
    rig.press(&mut stage, "enter");
    go(&rig, &mut stage, "TreeItem", "");
    along(&rig, &mut stage, "down", "users");
    rig.press(&mut stage, "enter");
    go(&rig, &mut stage, "GridCell", "");
    along(&rig, &mut stage, "down", "ada");
    along(&rig, &mut stage, "right", "36");
    // Changed in its cell, and saved.
    rig.press(&mut stage, "enter");
    stage.press("secondary-a");
    stage.enter("37");
    rig.settle(&mut stage);
    rig.press(&mut stage, "secondary-s");
    if stage.tree().all("Dialog").next().is_some() {
        rig.read(&mut stage);
        go(&rig, &mut stage, "Button", "Save");
        rig.press(&mut stage, "enter");
    }
    let saved = held(&rig, "users/ada").unwrap();
    assert_eq!(saved["age"]["integerValue"], "37");
    // And from a menu, which opens and closes with keys.
    go(&rig, &mut stage, "Button", "Menu");
    rig.press(&mut stage, "enter");
    assert!(stage.tree().all("MenuItem").count() > 3);
    along(&rig, &mut stage, "down", "About FireCraft");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Heading", "About"));
    assert_says(&mut stage, "9.8.7");
}
