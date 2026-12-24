//! The dialog of the saved views of a collection.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::firestore::{DEFAULT, browse, collection, ids, stocked, tabs};
use crate::pictures::{first, pictures};
use crate::querying::{choose, condition, last, types};
use crate::rig::Rig;
use crate::say::{assert_says, fill, has};

fn dialog(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Actions for users");
    rig.click(stage, "MenuItem", "Saved views…");
}

/// The users over 40, ordered by a column, saved as `Over forty`.
fn over_forty(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    condition(rig, &mut stage, "age", ">", "");
    choose(rig, &mut stage, "Type", "Integer");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(rig, &mut stage, "40");
    assert_eq!(ids(&mut stage), ["berto", "dana", "fumiko"]);
    dialog(rig, &mut stage);
    fill(rig, &mut stage, "Save this view as", "Over forty");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "The view was saved.");
    stage
}

#[test]
fn a_view_opened_on_another_connection_shows_no_value_of_its_filter() {
    covers!(UI: "UX-213");
    let rig = stocked();
    rig.network.emulated(|firestore| {
        for (id, age) in [("ivo", "30"), ("jana", "50")] {
            let age = json!({"age": {"integerValue": age}});
            firestore.put(DEFAULT, &format!("users/{id}"), age);
        }
    });
    let mut stage = over_forty(&rig);
    pictures(&rig, &mut stage, "views-saved", false);
    rig.adapt(&mut stage, first());
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", "Saved views"));
    assert_says(&mut stage, "Saved view: Over forty");

    rig.click(&mut stage, "Button", "Home");
    browse(&rig, &mut stage, "On this machine");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "users");
    rig.network.forget_sent();
    dialog(&rig, &mut stage);
    assert_says(&mut stage, "Its filter has no values here");
    rig.click(&mut stage, "Button", "Over forty");
    assert_says(&mut stage, "without the values of its local filter");
    pictures(&rig, &mut stage, "views-elsewhere", false);
    rig.adapt(&mut stage, first());
    rig.press(&mut stage, "escape");
    assert_eq!(ids(&mut stage), ["ivo", "jana"], "nothing is filtered away");
    let field = last(&mut stage, "TextInput", "Field");
    assert_eq!(field.value, "age");
    let value = last(&mut stage, "TextInput", "Value");
    assert_eq!(value.value, "");
    let tree = stage.tree();
    let said = tree
        .nodes
        .iter()
        .flat_map(|it| [&it.name, &it.value, &it.description]);
    let leaks: Vec<_> = said.filter(|text| text.contains("40")).collect();
    assert!(leaks.is_empty(), "{leaks:?}");
    assert_says(&mut stage, "Enter a value.");
    pictures(&rig, &mut stage, "view-without-values", true);
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}

#[test]
fn a_view_is_replaced_renamed_and_deleted_from_the_keyboard_and_only_when_asked() {
    covers!(UI: "UX-213");
    let rig = stocked();
    let mut stage = over_forty(&rig);
    // The name is there already.
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "has this name");
    pictures(&rig, &mut stage, "views-taken", true);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Replace it");
    assert_says(&mut stage, "The saved view was replaced.");
    assert!(!stage.node("TextInput", "Save this view as").invalid);

    rig.click(&mut stage, "Button", "Rename Over forty");
    pictures(&rig, &mut stage, "views-renaming", true);
    rig.adapt(&mut stage, first());
    types(&rig, &mut stage, "Older");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Button", "Older"));
    assert_says(&mut stage, "Saved view: Older");

    rig.click(&mut stage, "Button", "Delete Older");
    pictures(&rig, &mut stage, "views-deleting", true);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Keep it");
    assert!(has(&mut stage, "Button", "Older"));
    rig.click(&mut stage, "Button", "Delete Older");
    rig.click(&mut stage, "Button", "Delete the view");
    assert!(!has(&mut stage, "Button", "Older"));
    assert_says(&mut stage, "No view is saved");
    // The focus is still in the dialog, which Escape closes.
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", "Saved views"));
    assert_eq!(ids(&mut stage).len(), 3, "the tab stays as it was");
}

#[test]
fn a_collection_opens_with_the_view_that_has_the_star() {
    covers!(UI: "UX-101", "UX-213");
    let rig = stocked();
    let mut stage = over_forty(&rig);
    rig.click(
        &mut stage,
        "Button",
        "Open this collection path with Over forty",
    );
    // The tab without the view stays without it.
    rig.click(&mut stage, "Button", "No saved view");
    rig.press(&mut stage, "escape");
    assert_eq!(ids(&mut stage).len(), 7);
    rig.press(&mut stage, "secondary-w");
    assert!(!tabs(&mut stage).iter().any(|tab| tab.contains("users")));
    rig.click(&mut stage, "TreeItem", "users");
    assert_eq!(ids(&mut stage), ["berto", "dana", "fumiko"]);
    assert_says(&mut stage, "Saved view: Over forty");
}
