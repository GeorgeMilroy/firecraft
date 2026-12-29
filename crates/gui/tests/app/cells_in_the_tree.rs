//! Values edited in their cells of the tree (UX-211), under the rules of the table.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::below::{deep, expand, on, tree};
use crate::changing::act;
use crate::editing::{held, is_unsaved, others_set, part};
use crate::firestore::{DEFAULT, collection, menu_of, tabs};
use crate::pictures::pictures;
use crate::querying::last;
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::is_sound;

fn types(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    stage.press("ctrl-a");
    stage.enter(text);
    rig.settle(stage);
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().map(|node| node.name.clone());
    node.unwrap_or_default()
}

const TYPED: &str = "Fields as Typed JSON";

/// The value that the row of `name` shows.
fn value_of(stage: &mut Stage<AppView>, name: &str) -> String {
    let tree = stage.tree();
    let row = tree.starting("GridCell", name).row;
    let cells = tree.all("GridCell").filter(|cell| cell.row == row);
    let last = cells.max_by_key(|cell| cell.column);
    last.map(|cell| cell.name.clone()).unwrap_or_default()
}

#[test]
fn a_value_is_edited_in_the_tree_from_its_name_and_from_its_cell() {
    covers!(UI: "UX-211", "UX-105");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    let age = stage.tree().starting("GridCell", "age");
    stage.click(&age);
    for start in ["enter", "f2"] {
        rig.press(&mut stage, start);
        assert_eq!(
            part(&mut stage, "age of ada", "TextInput", "Value").value,
            "36"
        );
        assert_eq!(focused(&mut stage), "Value");
        types(&rig, &mut stage, "37");
        assert!(is_unsaved(&mut stage, "users"));
        rig.press(&mut stage, "escape");
        assert!(!has(&mut stage, "Group", "age of ada"));
        assert!(!is_unsaved(&mut stage, "users"));
        assert_eq!(focused(&mut stage), "36", "the cell of the value");
    }
    assert_eq!(rig.network.commits(), 0);
    // It lies over the cell of the value.
    rig.press(&mut stage, "enter");
    let editor = stage.node("Group", "age of ada").bounds.unwrap();
    let head = stage.node("ColumnHeader", "Value").bounds.unwrap();
    assert!((editor[0] - head[0]).abs() < 2.0);
    types(&rig, &mut stage, "37");
    rig.press(&mut stage, "ctrl-s");
    assert!(has(&mut stage, "Dialog", "Save ada?"));
    assert!(has(&mut stage, "ListItem", "Changed: age"));
    rig.click(&mut stage, "Button", "Save");
    let age = held(&rig, "users/ada").unwrap()["age"].clone();
    assert_eq!(age, json!({"integerValue": "37"}));
    assert_eq!(value_of(&mut stage, "age"), "37");
    assert_eq!(focused(&mut stage), "37", "the focus returns");
    assert_eq!(rig.network.commits(), 1);
}

#[test]
fn a_boolean_is_left_with_the_keyboard() {
    covers!(UI: "UX-211", "UX-121");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "active", "enter");
    assert!(has(&mut stage, "Group", "active of ada"));
    assert_eq!(stage.tree().focused().unwrap().role, "RadioButton");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Group", "active of ada"));
    assert_eq!(stage.tree().focus_owner().unwrap().role, "TreeGrid");
    assert_eq!(focused(&mut stage), "true", "the cell of the value");
}

#[test]
fn a_value_in_a_map_and_one_of_a_document_below_are_edited_where_they_are() {
    covers!(UI: "UX-211");
    let rig = deep();
    let mut stage = tree(&rig);
    expand(&rig, &mut stage, "ada");
    on(&rig, &mut stage, "size", "enter");
    let field = part(&mut stage, "box.size of l-1", "TextInput", "Value");
    assert_eq!(field.value, "3");
    types(&rig, &mut stage, "4");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    let line = "users/ada/orders/o-01/lines/l-1";
    assert_eq!(
        held(&rig, line).unwrap()["box"],
        json!({"mapValue": {"fields": {"size": {"integerValue": "4"}}}})
    );
    assert_eq!(value_of(&mut stage, "size"), "4", "the tree shows it");
    // The menu leads there too, and others' changes are never overwritten in silence.
    menu_of(&rig, &mut stage, "GridCell", "size");
    rig.click(&mut stage, "MenuItem", "Edit the value");
    types(&rig, &mut stage, "5");
    others_set(&rig, line, &json!({"box": {"integerValue": "9"}}));
    let save = last(&mut stage, "Button", "Save…");
    stage.click(&save);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Save");
    assert!(has(&mut stage, "Dialog", "l-1 changed while you edited it"));
    assert_eq!(
        held(&rig, line).unwrap()["box"],
        json!({"integerValue": "9"})
    );
}

#[test]
fn what_is_not_typed_in_a_cell_of_the_tree_says_so() {
    covers!(UI: "UX-211");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let fields = json!({
            "list": {"arrayValue": {"values": [{"stringValue": "inside"}]}},
            "none": {"nullValue": null},
            "vector": {"mapValue": {"fields": {
                "__type__": {"stringValue": "__vector__"},
                "value": {"arrayValue": {"values": [{"doubleValue": 0.5}]}},
            }}},
            "other": {"referenceValue": "projects/other/databases/(default)/documents/a/b"},
        });
        firestore.put(DEFAULT, "users/zoe", fields);
    });
    let mut stage = tree(&rig);
    let before = tabs(&mut stage);
    expand(&rig, &mut stage, "zoe");
    for (name, said) in [
        ("[0]", "It is in an array."),
        ("none", "This value is not typed in its cell."),
        ("vector", "This value is not typed in its cell."),
    ] {
        for key in ["enter", "f2"] {
            on(&rig, &mut stage, name, key);
            assert_says(&mut stage, said);
            assert!(!says(&mut stage, "of zoe, which"));
            assert!(
                !has(&mut stage, "Group", &format!("{name} of zoe")),
                "{name} {key}"
            );
            // The next one has to say it anew.
            for _ in 0..stage
                .tree()
                .all("Button")
                .filter(|it| it.name == "Dismiss")
                .count()
            {
                let dismiss = last(&mut stage, "Button", "Dismiss");
                stage.click(&dismiss);
                rig.settle(&mut stage);
            }
            assert!(!says(&mut stage, said), "{name} {key}");
        }
    }
    menu_of(&rig, &mut stage, "GridCell", "[0]");
    let edit = stage.node("MenuItem", "Edit the value");
    assert!(
        edit.disabled && edit.description.contains("It is in an array."),
        "{edit}"
    );
    rig.press(&mut stage, "escape");
    // What holds others is closed and opened, as before.
    on(&rig, &mut stage, "list", "enter");
    assert!(!has(&mut stage, "GridCell", "[0]"));
    assert_eq!(tabs(&mut stage), before);
    assert_eq!(rig.network.commits(), 0);
}

/// A text that is too long for a line is not typed in its cell, and what was typed of its document
/// as a large text, which is judged after a pause, is gone on with where it is typed.
#[test]
fn a_large_text_is_not_typed_in_a_cell_of_the_tree() {
    covers!(UI: "UX-211", "UX-112", "UX-365");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let large = "large ".repeat(60_000);
        let fields = json!({"bio": {"stringValue": large}, "size": {"integerValue": "1"}});
        firestore.put(DEFAULT, "users/zoe", fields);
    });
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "zoe", "right");
    on(&rig, &mut stage, "bio", "enter");
    assert_says(&mut stage, "This value is not typed in its cell.");
    assert!(!has(&mut stage, "Group", "bio of zoe"));
    // Another value of the same document is.
    on(&rig, &mut stage, "size", "enter");
    assert!(has(&mut stage, "Group", "size of zoe"));
    rig.press(&mut stage, "escape");
    // It is typed as JSON in a tab of the document.
    act(&rig, &mut stage, "zoe", "Open in a new tab");
    let goes_to = |stage: &mut Stage<AppView>, tab: &str| {
        let tab = stage.tree().starting("Tab", tab);
        stage.click(&tab);
        rig.settle(stage);
    };
    goes_to(&mut stage, "zoe");
    rig.click(&mut stage, "Button", "Edit");
    let json = last(&mut stage, "RadioButton", "JSON");
    stage.click(&json);
    rig.settle(&mut stage);
    let [left, top, ..] = stage.node("MultilineTextInput", TYPED).bounds.unwrap();
    stage.click_at((left + 20.0, top + 12.0));
    stage.press("ctrl-home");
    stage.press("right");
    // Nothing judges it before the tree is asked, since no time passes.
    stage.enter("\"a\": 1,");
    goes_to(&mut stage, "users");
    on(&rig, &mut stage, "size", "enter");
    assert!(!has(&mut stage, "Group", "size of zoe"), "no second edit");
    let text = stage.node("MultilineTextInput", TYPED).value;
    assert!(text.starts_with("{\"a\": 1,"), "what was typed stays");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_value_of_a_deleted_document_is_not_edited() {
    covers!(UI: "UX-211", "FS-205");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "berto", "right");
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    assert!(held(&rig, "users/berto").is_none());
    rig.network.forget_sent();
    on(&rig, &mut stage, "berto", "right");
    on(&rig, &mut stage, "age", "enter");
    assert!(!has(&mut stage, "Group", "age of berto"));
    assert_says(&mut stage, "The document was deleted, so its values cannot");
    assert!(rig.network.sent().is_empty());
}

#[test]
fn what_was_typed_in_the_tree_is_never_lost() {
    covers!(UI: "UX-211", "UX-365");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "age", "enter");
    types(&rig, &mut stage, "forty");
    // It is no number, so it is neither sent nor dropped.
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    let chidi = stage.tree().starting("GridCell", "chidi");
    stage.click(&chidi);
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "Group", "age of ada"));
    assert!(is_unsaved(&mut stage, "users"));
    rig.click(&mut stage, "Button", "Go on editing ada");
    assert_eq!(part(&mut stage, "age", "TextInput", "Value").value, "forty");
    assert_eq!(rig.network.commits(), 0);
    // One in which nothing was typed is left without a trace.
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "age", "enter");
    let chidi = stage.tree().starting("GridCell", "chidi");
    stage.click(&chidi);
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "Group", "age of ada"));
    assert!(!is_unsaved(&mut stage, "users"));
}

#[test]
fn a_value_is_edited_in_the_tab_of_its_document() {
    covers!(UI: "UX-211");
    let rig = deep();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    collection(&rig, &mut stage, "users");
    on(&rig, &mut stage, "ada", "enter");
    on(&rig, &mut stage, "age", "enter");
    types(&rig, &mut stage, "37");
    is_sound("a value of a document", window(1_280.0, 800.0), &mut stage);
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(
        held(&rig, "users/ada").unwrap()["age"],
        json!({"integerValue": "37"})
    );
    assert_eq!(value_of(&mut stage, "age"), "37");
}

#[test]
fn a_reference_is_edited_in_its_cell_and_followed_from_its_name() {
    covers!(UI: "UX-211", "FS-089");
    let rig = deep();
    rig.network.firestore(|firestore| {
        let path = format!("projects/{PROJECT}/databases/(default)/documents/users/berto");
        let fields = json!({"friend": {"referenceValue": path}});
        firestore.put(DEFAULT, "users/zoe", fields);
    });
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "zoe", "right");
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "end");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Group", "friend of zoe"));
    rig.press(&mut stage, "escape");
    on(&rig, &mut stage, "friend", "enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "berto");
}

#[test]
fn pictures_of_a_cell_of_the_tree() {
    covers!(UI: "UX-046");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "age", "enter");
    types(&rig, &mut stage, "37");
    pictures(&rig, &mut stage, "tree-edit-cell", true);
}
