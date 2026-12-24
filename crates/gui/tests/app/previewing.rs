//! What a closed document of a tree shows on its line, for a collection path and for the app.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::firestore::{cells, collection, menu_of, says, stocked};
use crate::pictures::{first, pictures};
use crate::querying::{last, types};
use crate::rig::Rig;
use crate::say::{assert_says, enabled, has};

const DIALOG: &str = "Preview of the documents";

fn tree(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.network.forget_sent();
    stage
}

fn dialog(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Actions for users");
    rig.click(stage, "MenuItem", "Preview of the documents…");
}

fn write(rig: &Rig, stage: &mut Stage<AppView>, field: &str, text: &str) {
    let field = last(stage, "TextInput", field);
    stage.click(&field);
    rig.press(stage, "secondary-a");
    types(rig, stage, text);
}

fn shows(stage: &mut Stage<AppView>, text: &str) -> bool {
    cells(stage).iter().any(|cell| cell == text)
}

#[test]
fn a_closed_document_shows_the_fields_or_the_template_that_was_chosen() {
    covers!(UI: "UX-209", "UX-210");
    let rig = stocked();
    let mut stage = tree(&rig);
    assert!(shows(&mut stage, "8 fields"), "nothing was chosen");
    dialog(&rig, &mut stage);
    assert!(!enabled(&mut stage, "As the settings say"));
    rig.click(&mut stage, "RadioButton", "Whole record");
    assert_says(&mut stage, "The first loaded document: {");
    pictures(&rig, &mut stage, "preview-whole", false);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Apply");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("Actions for users"));
    assert!(cells(&mut stage).iter().any(|cell| cell.starts_with("{")));
    pictures(&rig, &mut stage, "tree-previews", false);
    rig.adapt(&mut stage, first());
    // One that is open says how many fields follow; closed, it has its line again.
    let ada = stage.tree().starting("GridCell", "ada");
    stage.click(&ada);
    rig.press(&mut stage, "right");
    assert!(shows(&mut stage, "8 fields"));
    rig.press(&mut stage, "left");
    assert!(!shows(&mut stage, "8 fields"));

    dialog(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", "Chosen fields");
    rig.click(&mut stage, "Button", "Apply");
    assert_says(&mut stage, "Enter the path of a field.");
    write(&rig, &mut stage, "Fields", "age, address.city, a..b");
    assert_says(&mut stage, "a..b: ");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Dialog", DIALOG), "it is not one yet");
    write(&rig, &mut stage, "Fields", "age, address.city");
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "Dialog", DIALOG));
    let all = cells(&mut stage);
    assert!(
        all.iter()
            .any(|cell| cell.starts_with("age: 36, address.city: ")),
        "{all:?}"
    );

    dialog(&rig, &mut stage);
    assert_eq!(
        last(&mut stage, "TextInput", "Fields").value,
        "age, address.city"
    );
    rig.click(&mut stage, "RadioButton", "Template");
    write(&rig, &mut stage, "Template", "{$path} is {age");
    assert_says(&mut stage, "At character 12: this brace is not closed.");
    pictures(&rig, &mut stage, "preview-refused", true);
    rig.adapt(&mut stage, first());
    let template = "{$path} is {age}, read at {$readTime|yyyy}, {{{$size}}}";
    write(&rig, &mut stage, "Template", template);
    assert!(!says(&mut stage, "At character"));
    pictures(&rig, &mut stage, "preview-template", false);
    rig.adapt(&mut stage, first());
    rig.press(&mut stage, "enter");
    let all = cells(&mut stage);
    let ada = all
        .iter()
        .find(|cell| cell.starts_with("users/ada is 36, read at "));
    let ada = ada.unwrap_or_else(|| panic!("{all:?}"));
    assert!(ada.ends_with('}') && !ada.contains("{}"), "{ada}");

    // The other way to it, and back to what the settings say.
    menu_of(&rig, &mut stage, "GridCell", "berto");
    rig.click(&mut stage, "MenuItem", "Preview of the documents…");
    rig.click(&mut stage, "Button", "As the settings say");
    assert!(shows(&mut stage, "8 fields"));
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}

#[test]
fn the_choice_of_a_collection_path_goes_before_that_of_the_settings() {
    covers!(UI: "UX-209");
    let rig = stocked();
    let mut stage = tree(&rig);
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Change…");
    pictures(&rig, &mut stage, "preview-settings", true);
    rig.adapt(&mut stage, first());
    // Escape changes nothing.
    rig.click(&mut stage, "RadioButton", "Whole record");
    rig.press(&mut stage, "escape");
    assert_eq!(rig.setting("appearance.record_preview"), "none");
    rig.click(&mut stage, "Button", "Change…");
    rig.click(&mut stage, "RadioButton", "Template");
    write(&rig, &mut stage, "Template", "Age {age}");
    rig.press(&mut stage, "enter");
    assert_eq!(
        rig.setting("appearance.record_preview"),
        json!({"template": "Age {age}"})
    );
    assert_says(&mut stage, "Template");
    rig.click(&mut stage, "Tab", "users");
    assert!(shows(&mut stage, "Age 36"));
    dialog(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", "None");
    rig.click(&mut stage, "Button", "Apply");
    assert!(shows(&mut stage, "8 fields"));
    dialog(&rig, &mut stage);
    rig.click(&mut stage, "Button", "As the settings say");
    assert!(shows(&mut stage, "Age 36"));
    // The table has a column for each field, and none of this.
    rig.click(&mut stage, "RadioButton", "Table");
    rig.click(&mut stage, "Button", "Actions for users");
    assert!(!has(&mut stage, "MenuItem", "Preview of the documents…"));
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
}
