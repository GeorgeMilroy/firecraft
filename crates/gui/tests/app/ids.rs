//! IDs and numbers that are generated on this device (UX-317), from the palette.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::has;
use crate::firestore::{ids, says, stocked};
use crate::pictures::pictures;
use crate::querying::{building, types};
use crate::rig::Rig;
use crate::shell::{is_sound, is_walked, windows};

const TITLE: &str = "Generate an ID";
const INSERT: &str = "Insert into the text field";

/// Does the command `name` of the palette.
fn command(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    rig.press(stage, "secondary-k");
    stage.enter("!");
    stage.enter(name);
    rig.settle(stage);
    rig.press(stage, "enter");
}

fn focus(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    tree.focus_owner()
        .map_or_else(String::new, |it| it.name.clone())
}

fn shown(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let all: Vec<_> = tree.all("Status").map(|it| it.name.clone()).collect();
    all.last().cloned().unwrap()
}

#[test]
fn one_is_copied_or_inserted_where_the_focus_was() {
    covers!(UI: "UX-317", "SEC-033");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "TextInput", "Limit");
    types(&rig, &mut stage, "1");
    rig.network.forget_sent();
    stage.set_clipboard("mine");
    command(&rig, &mut stage, "Generate an integer");
    assert!(has(&mut stage, "Dialog", TITLE));
    // The range has the focus, and Enter draws from it.
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "77");
    rig.press(&mut stage, "tab");
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "77");
    assert!(stage.node("Button", INSERT).disabled);
    rig.press(&mut stage, "enter");
    assert_eq!(shown(&mut stage), "77");
    rig.click(&mut stage, "Button", INSERT);
    assert!(!has(&mut stage, "Dialog", TITLE));
    // It goes in where the cursor was, which is there again.
    assert_eq!(stage.node("TextInput", "Limit").value, "177");
    assert_eq!(focus(&mut stage), "Limit");
    assert_eq!(stage.clipboard().as_deref(), Some("mine"));

    // With the focus on no text it can be copied alone.
    let grid = ids(&mut stage).first().cloned().unwrap();
    crate::firestore::select(&rig, &mut stage, &grid, gpui::Modifiers::none());
    command(&rig, &mut stage, "Generate a document ID");
    assert!(!has(&mut stage, "Button", INSERT));
    let made = shown(&mut stage);
    assert_eq!(made.len(), 20);
    rig.click(&mut stage, "Button", "Generate");
    let made_next = shown(&mut stage);
    assert_ne!(made, made_next);
    rig.click(&mut stage, "Button", "Copy");
    assert_eq!(stage.clipboard(), Some(made_next));
    assert!(says(&mut stage, "The ID was copied."));
    assert!(!has(&mut stage, "Dialog", TITLE));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_kind_that_is_not_settled_says_so_and_escape_leaves_the_text_alone() {
    covers!(UI: "UX-317", "UX-083");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "TextInput", "Limit");
    types(&rig, &mut stage, "1");
    command(&rig, &mut stage, "Generate a UUID");
    let made = shown(&mut stage);
    assert_eq!(made.len(), 36);
    for kind in [
        "UUID, version 7",
        "NanoID",
        "KSUID",
        "Realtime Database push ID",
    ] {
        let node = stage.tree().starting("RadioButton", kind).clone();
        assert!(node.disabled, "{kind}");
        stage.click(&node);
        rig.settle(&mut stage);
        assert_eq!(shown(&mut stage), made);
    }
    // The first takes away the reason that is shown at the one with the focus.
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", TITLE));
    assert_eq!(stage.node("TextInput", "Limit").value, "1");
    assert_eq!(focus(&mut stage), "Limit");
    // A finger has no Escape.
    command(&rig, &mut stage, "Generate a short ID");
    assert_eq!(shown(&mut stage).len(), 8);
    let close = crate::querying::last(&mut stage, "Button", "Close");
    stage.click(&close);
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "Dialog", TITLE));
    assert_eq!(stage.node("TextInput", "Limit").value, "1");
}

#[test]
fn pictures_of_generating_an_id() {
    covers!(UI: "UX-046", "UX-044", "UX-140");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "TextInput", "Limit");
    command(&rig, &mut stage, "Generate an integer");
    pictures(&rig, &mut stage, "ids", false);
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("ids", setup, &mut stage);
    }
    is_walked("ids", 1_920.0, &mut stage);
}
