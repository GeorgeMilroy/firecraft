//! Editing one Firestore document and saving it: the typed fields, the whole as Typed JSON, what
//! is shown before it is sent, a document that others change meanwhile, and what is not saved.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use firecraft_engine::commands::activity::{List, ListParams, LookUp, LookUpParams};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Setup, Stage};
use serde_json::{Value, json};

use crate::firestore::{DEFAULT, collection, menu_of, says, stocked};
use crate::pictures::{first, pictures};
use crate::querying::{choose, last};
use crate::rig::{Rig, window};
use crate::say::fill;
use crate::shell::{Walked, is_sound, is_walked_as_before, windows};

/// What the document at `path` holds.
pub fn held(rig: &Rig, path: &str) -> Option<Value> {
    let mut held = None;
    rig.network
        .firestore(|firestore| held = firestore.fields(DEFAULT, path).cloned());
    held
}

/// Somebody else sets fields of the document at `path`.
pub fn others_set(rig: &Rig, path: &str, change: &Value) {
    let mut fields = held(rig, path).unwrap_or_else(|| json!({}));
    let into = fields.as_object_mut().unwrap();
    into.extend(change.as_object().unwrap().clone());
    rig.network
        .firestore(|firestore| firestore.change(DEFAULT, path, fields));
}

/// The control of `role` named `name` in the row of the field `field`.
pub fn part(stage: &mut Stage<AppView>, field: &str, role: &str, name: &str) -> Node {
    let tree = stage.tree();
    let row = tree.get("Group", field);
    let mut inside = tree.nodes.iter().filter(|node| tree.is_inside(node, row));
    inside
        .find(|node| node.role == role && node.name == name)
        .unwrap_or_else(|| panic!("{field} has no {role} {name}"))
        .clone()
}

/// Types `text` in place of what the field `name` in the row of `field` holds.
pub fn types(rig: &Rig, stage: &mut Stage<AppView>, field: &str, name: &str, text: &str) {
    let node = part(stage, field, "TextInput", name);
    stage.click(&node);
    stage.press("ctrl-a");
    if text.is_empty() {
        stage.press("backspace");
    }
    stage.enter(text);
    rig.settle(stage);
}

/// The collection `users` with the details beside it, which show `id`.
pub fn beside(rig: &Rig, id: &str) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Details");
    select(rig, &mut stage, id);
    stage
}

pub fn select(rig: &Rig, stage: &mut Stage<AppView>, id: &str) {
    let row = stage.tree().starting("GridCell", id);
    stage.click(&row);
    rig.settle(stage);
}

/// The same with the document being edited.
pub fn editing(rig: &Rig, id: &str) -> Stage<AppView> {
    let mut stage = beside(rig, id);
    rig.click(&mut stage, "Button", "Edit");
    stage
}

pub fn has(stage: &mut Stage<AppView>, role: &str, name: &str) -> bool {
    stage.tree().find(role, name).is_some()
}

pub fn is_unsaved(stage: &mut Stage<AppView>, tab: &str) -> bool {
    let tab = stage.tree().starting("Tab", tab);
    tab.description.contains("unsaved changes")
}

/// Goes over to the fields or the JSON of the editor, beside a table that has a JSON view too.
fn edit_as(rig: &Rig, stage: &mut Stage<AppView>, form: &str) {
    let form = last(stage, "RadioButton", form);
    stage.click(&form);
    rig.settle(stage);
}

/// Lets the waits between the tries of a request pass.
pub fn wait(rig: &Rig, stage: &mut Stage<AppView>) {
    for _ in 0..20 {
        rig.clock.advance(Duration::from_secs(30));
        rig.settle(stage);
    }
}

#[test]
fn a_change_is_shown_before_it_is_sent_and_then_shown_in_the_table() {
    covers!(UI: "FS-081", "FS-082", "UX-114", "UX-365");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let before = held(&rig, "users/ada").unwrap();
    assert!(stage.tree().get("Button", "Save…").disabled);
    types(&rig, &mut stage, "age", "Value", "9007199254740993");
    types(&rig, &mut stage, "address.city", "Value", "Porto");
    assert!(is_unsaved(&mut stage, "users"));
    assert!(says(&mut stage, "2 changed"));
    rig.network.forget_sent();
    rig.press(&mut stage, "ctrl-s");
    let dialog = stage.tree().get("Dialog", "Save ada?").clone();
    assert!(dialog.description.contains("2 changed"));
    for part in ["Shop, live", "Production", "users/ada"] {
        assert!(has(&mut stage, "Label", part), "{part}");
    }
    assert!(has(&mut stage, "ListItem", "Changed: age"));
    assert!(has(&mut stage, "ListItem", "Changed: address.city"));
    // Enter answers with what has the focus, which sends nothing.
    rig.press(&mut stage, "enter");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    assert!(rig.network.sent().is_empty());
    assert!(is_unsaved(&mut stage, "users"));
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let mut after = before;
    after["age"] = json!({"integerValue": "9007199254740993"});
    after["address"]["mapValue"]["fields"]["city"] = json!({"stringValue": "Porto"});
    assert_eq!(held(&rig, "users/ada"), Some(after));
    assert_eq!(rig.network.sent().len(), 1, "{:?}", rig.network.sent());
    assert!(has(&mut stage, "GridCell", "9007199254740993"));
    assert!(!is_unsaved(&mut stage, "users"));
    let tree = stage.tree();
    assert_eq!(tree.focused().map(|node| node.name.as_str()), Some("Edit"));
}

#[test]
fn fields_are_added_renamed_moved_and_removed_at_any_depth() {
    covers!(UI: "FS-081", "FS-084");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(
        &rig,
        &mut stage,
        "address.city",
        "Name of address.city",
        "town",
    );
    rig.click(&mut stage, "Button", "Move tags[0] down");
    let remove = part(&mut stage, "score", "Button", "Remove score");
    stage.click(&remove);
    rig.settle(&mut stage);
    choose(
        &rig,
        &mut stage,
        "Add a field of this type to address",
        "Integer",
    );
    // The focus is in the name of the new field.
    stage.enter("floor");
    rig.settle(&mut stage);
    types(&rig, &mut stage, "address.floor", "Value", "3");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let after = held(&rig, "users/ada").unwrap();
    assert_eq!(
        after["address"],
        json!({"mapValue": {"fields": {
            "town": {"stringValue": "Lisbon"},
            "geo": {"geoPointValue": {"latitude": 38.72, "longitude": -9.14}},
            "floor": {"integerValue": "3"},
        }}})
    );
    assert_eq!(
        after["tags"],
        json!({"arrayValue": {"values": [
            {"stringValue": "newsletter"}, {"stringValue": "early"}]}})
    );
    assert!(after.get("score").is_none());
}

/// The buttons at the end of a row are pressed in their middle, also where the fields are higher than
/// the pane and a bar is beside them.
#[test]
fn a_field_is_removed_by_a_click_with_a_bar_beside_it() {
    covers!(UI: "FS-084", "UX-085");
    for (count, has_bar) in [(3, false), (40, true)] {
        let rig = stocked();
        rig.network.firestore(|firestore| {
            let fields = (0..count).map(|at| (format!("f{at:02}"), json!({"integerValue": "1"})));
            let fields: serde_json::Map<String, Value> = fields.collect();
            firestore.put(DEFAULT, "users/ada", Value::Object(fields));
        });
        let mut stage = editing(&rig, "ada");
        let tree = stage.tree();
        let editor = tree.get("Form", "Fields being edited");
        let mut bars = tree
            .all("ScrollBar")
            .filter(|it| tree.is_inside(it, editor));
        assert_eq!(bars.next().is_some(), has_bar);
        for name in ["Remove f00", "Remove f01"] {
            stage.advance(Duration::from_millis(600));
            let button = stage.node("Button", name);
            stage.click(&button);
            rig.settle(&mut stage);
            assert!(!has(&mut stage, "Button", name), "{name}, a bar: {has_bar}");
        }
    }
}

/// What is typed into a Double is one, also where it reads as a whole number.
#[test]
fn a_whole_number_typed_into_a_double_stays_a_double() {
    covers!(UI: "FS-082", "UX-113");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "score", "Value", "42");
    assert!(!part(&mut stage, "score", "TextInput", "Value").invalid);
    rig.press(&mut stage, "ctrl-s");
    assert!(has(&mut stage, "ListItem", "Changed: score"));
    rig.click(&mut stage, "Button", "Save");
    let score = held(&rig, "users/ada").unwrap()["score"].clone();
    assert_eq!(score.as_object().unwrap().len(), 1, "{score}");
    assert_eq!(score["doubleValue"].as_f64(), Some(42.0), "{score}");
    let tree = stage.tree();
    let shown = tree.get("Label", "score");
    assert_eq!((&*shown.value, &*shown.description), ("42.0", "Double"));
}

/// The one that is kept is the one whose note was pressed, with its own value.
#[test]
fn the_other_field_of_a_name_is_replaced_when_the_user_says_so() {
    covers!(UI: "FS-084");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let before = held(&rig, "users/ada").unwrap();
    types(&rig, &mut stage, "name", "Name of name", "age");
    let tree = stage.tree();
    let named: Vec<&Node> = tree
        .all("TextInput")
        .filter(|field| field.name == "Name of age")
        .collect();
    assert_eq!(named.len(), 2);
    for field in named {
        assert!(field.invalid && field.description.starts_with("Another field"));
    }
    // Both say it; the one that was renamed holds the text.
    let renamed = tree
        .all("TextInput")
        .find(|field| field.value == "Ada Example")
        .unwrap()
        .middle();
    let replace = tree
        .all("Button")
        .filter(|button| button.name == "Replace the other one")
        .min_by(|a, b| {
            let far = |it: &Node| (it.middle().1 - renamed.1).abs();
            far(a).total_cmp(&far(b))
        })
        .unwrap()
        .clone();
    stage.click(&replace);
    rig.settle(&mut stage);
    assert!(!says(&mut stage, "Another field has this name"));
    rig.press(&mut stage, "ctrl-s");
    for item in ["Changed: age", "Removed: name"] {
        assert!(has(&mut stage, "ListItem", item), "{item}");
    }
    assert_eq!(rig.network.commits(), 0);
    rig.click(&mut stage, "Button", "Save");
    let mut after = before;
    let name = after.as_object_mut().unwrap().remove("name").unwrap();
    after["age"] = name;
    assert_eq!(held(&rig, "users/ada"), Some(after));
}

#[test]
fn a_value_is_put_in_before_the_one_that_is_named_and_an_array_in_none() {
    covers!(UI: "FS-081", "FS-084");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    for ending in ["Move tags[0] up", "Move tags[1] down"] {
        assert!(stage.node("Button", ending).disabled, "{ending}");
    }
    rig.click(&mut stage, "Button", "Insert a value before tags[1]");
    types(&rig, &mut stage, "tags[1]", "Value", "between");
    let select = last(&mut stage, "ComboBox", "Add a value of this type to tags");
    stage.click(&select);
    rig.settle(&mut stage);
    let array = stage.node("ListBoxOption", "Array");
    let why = "An array directly inside an array is not allowed on a Standard database.";
    assert!(array.disabled && array.description.contains(why), "{array}");
    assert!(!stage.node("ListBoxOption", "Map").disabled);
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let tags = ["early", "between", "newsletter"].map(|tag| json!({"stringValue": tag}));
    assert_eq!(
        held(&rig, "users/ada").unwrap()["tags"],
        json!({"arrayValue": {"values": tags}})
    );
}

#[test]
fn a_name_against_the_rules_is_marked_at_its_field() {
    covers!(UI: "UX-113", "UX-129");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let save = stage.node("Button", "Save…");
    assert!(
        save.disabled && save.description == "Nothing is changed.",
        "{save}"
    );
    types(&rig, &mut stage, "score", "Name of score", "__secret__");
    let wrong = part(&mut stage, "__secret__", "TextInput", "Name of __secret__");
    assert!(wrong.invalid, "{wrong}");
    let rule = "A field name cannot begin and end with two underscores";
    assert!(wrong.description.starts_with(rule), "{}", wrong.description);
    // It is said in its own row, and Save says it as well.
    let save = stage.node("Button", "Save…");
    assert!(save.disabled && save.description.contains(rule), "{save}");
    let tree = stage.tree();
    let row = tree.get("Group", "__secret__");
    let mut inside = tree.nodes.iter().filter(|node| tree.is_inside(node, row));
    assert!(
        inside.any(|node| node.role == "Label" && node.name.starts_with(rule)),
        "the row says nothing"
    );
    let age = part(&mut stage, "age", "TextInput", "Name of age");
    assert!(!age.invalid);
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    assert_eq!(rig.network.commits(), 0);
}

/// The names of the fields that are marked, each with the reason.
fn marked_names(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let fields = tree.all("TextInput");
    let marked = fields.filter(|field| field.invalid && field.name.starts_with("Name of"));
    marked.map(|field| field.description.clone()).collect()
}

/// Two fields without a name have the same one, but that is not what is wrong with them.
#[test]
fn a_new_field_is_marked_at_once_and_says_the_same_as_save() {
    covers!(UI: "UX-113", "UX-129");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    assert_eq!(marked_names(&mut stage), [""; 0]);
    let rule = "A field name cannot be empty";
    for count in 1..=2 {
        choose(&rig, &mut stage, "Add a field of this type", "String");
        let marked = marked_names(&mut stage);
        assert_eq!(marked.len(), count, "{marked:?}");
        assert!(
            marked.iter().all(|said| said.starts_with(rule)),
            "{marked:?}"
        );
        let save = stage.node("Button", "Save…");
        assert!(save.disabled && save.description.contains(rule), "{save}");
        assert!(!has(&mut stage, "Button", "Replace the other one"));
    }
    // With a name that both can have, it is.
    for _ in 0..2 {
        let tree = stage.tree();
        let new = tree.all("TextInput").find(|field| {
            field.invalid && field.name.starts_with("Name of") && field.value.is_empty()
        });
        stage.click(new.unwrap());
        stage.enter("new");
        rig.settle(&mut stage);
    }
    let marked = marked_names(&mut stage);
    assert_eq!(marked.len(), 2, "{marked:?}");
    let namesake = "Another field has this name.";
    assert!(
        marked.iter().all(|said| said.starts_with(namesake)),
        "{marked:?}"
    );
    assert!(has(&mut stage, "Button", "Replace the other one"));
}

#[test]
fn pictures_of_names_that_cannot_be_saved() {
    covers!(UI: "UX-129", "UX-046");
    let rig = stocked();
    let one = json!({"integerValue": "1"});
    rig.network.firestore(|firestore| {
        let fields = json!({"a": one, "b": one, "c": one});
        firestore.put(DEFAULT, "users/ada", fields);
    });
    let mut stage = in_its_tab(&rig);
    types(&rig, &mut stage, "a", "Name of a", "__secret__");
    types(&rig, &mut stage, "c", "Name of c", "b");
    pictures(&rig, &mut stage, "edit-wrong-name", true);
}

/// A vector has no control to type in or to change its type with, and Typed JSON takes no other
/// one in its place; the whole field may go.
#[test]
fn a_vector_is_left_as_it_is_or_removed_and_nothing_else() {
    covers!(UI: "FS-094", "FS-086", "UX-112");
    let rig = stocked();
    let vector = |second: f64| {
        json!({"mapValue": {"fields": {
            "__type__": {"stringValue": "__vector__"},
            "value": {"arrayValue": {"values": [
                {"doubleValue": 0.5}, {"doubleValue": second}]}},
        }}})
    };
    let before = json!({"embedding": vector(1.5), "name": {"stringValue": "a"}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/aaron", before.clone()));
    let mut stage = editing(&rig, "aaron");
    let tree = stage.tree();
    let row = tree.get("Group", "embedding");
    let inside = tree.nodes.iter().filter(|node| tree.is_inside(node, row));
    let controls: Vec<&str> = inside
        .filter(|node| ["ComboBox", "TextInput"].contains(&node.role.as_str()))
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(controls, [""; 0]);
    edit_as(&rig, &mut stage, "JSON");
    let text = "Fields as Typed JSON";
    let written = stage.node("MultilineTextInput", text).value;
    let write = |stage: &mut Stage<AppView>, typed: &str| {
        let field = stage.node("MultilineTextInput", text);
        stage.click(&field);
        stage.press("ctrl-a");
        stage.enter(typed);
        rig.settle(stage);
    };
    assert!(written.contains("1.5"), "{written}");
    write(&mut stage, &written.replace("1.5", "2.5"));
    let field = stage.node("MultilineTextInput", text);
    assert!(field.invalid);
    for part in ["embedding", "does not edit"] {
        assert!(field.description.contains(part), "{}", field.description);
    }
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save aaron?"));
    assert_eq!(held(&rig, "users/aaron"), Some(before));
    write(&mut stage, "{\"name\": \"a\"}");
    rig.press(&mut stage, "ctrl-s");
    assert!(has(&mut stage, "ListItem", "Removed: embedding"));
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(
        held(&rig, "users/aaron"),
        Some(json!({"name": {"stringValue": "a"}}))
    );
}

/// What is inside of it would be lost, and it cannot be written again by hand.
#[test]
fn a_map_that_holds_a_vector_is_offered_no_other_type() {
    covers!(UI: "FS-094", "FS-085");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        let holder = json!({"mapValue": {"fields": {"embedding": {"mapValue": {"fields": {
            "__type__": {"stringValue": "__vector__"},
            "value": {"arrayValue": {"values": [{"doubleValue": 0.5}]}},
        }}}}}});
        let plain = json!({"mapValue": {"fields": {}}});
        let fields = json!({"holder": holder, "plain": plain});
        firestore.put(DEFAULT, "users/aaron", fields);
    });
    let mut stage = editing(&rig, "aaron");
    assert!(has(&mut stage, "Group", "holder"));
    assert!(!has(&mut stage, "ComboBox", "Type of holder"));
    let select = part(&mut stage, "plain", "ComboBox", "Type of plain");
    assert_eq!(select.value, "Map");
    stage.click(&select);
    rig.settle(&mut stage);
    assert!(!stage.node("ListBoxOption", "String").disabled);
}

#[test]
fn two_fields_of_one_name_are_not_saved() {
    covers!(UI: "FS-084");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Name of name", "age");
    assert!(says(&mut stage, "Another field has this name"));
    assert!(stage.tree().get("Button", "Save…").disabled);
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_type_changes_only_after_the_new_value_was_shown() {
    covers!(UI: "FS-085", "FS-082", "UX-113");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "score", "Value", "9.5");
    choose(&rig, &mut stage, "Type of score", "Integer");
    assert!(says(&mut stage, "part of the old one is lost"));
    assert!(stage.node("Label", "Now").value.starts_with("9.5"));
    assert_eq!(stage.node("Label", "Becomes").value, "9");
    assert_eq!(part(&mut stage, "score", "TextInput", "Value").value, "9.5");
    rig.click(&mut stage, "Button", "Keep the type");
    assert_eq!(
        part(&mut stage, "score", "ComboBox", "Type of score").value,
        "Double"
    );
    choose(&rig, &mut stage, "Type of score", "Integer");
    rig.click(&mut stage, "Button", "Change it and lose that");
    assert_eq!(part(&mut stage, "score", "TextInput", "Value").value, "9");
    choose(&rig, &mut stage, "Type of age", "String");
    assert!(!says(&mut stage, "part of the old one is lost"));
    rig.click(&mut stage, "Button", "Change the type");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    let after = held(&rig, "users/ada").unwrap();
    assert_eq!(after["score"], json!({"integerValue": "9"}));
    assert_eq!(after["age"], json!({"stringValue": "36"}));
}

#[test]
fn what_cannot_be_read_as_its_type_is_kept_and_not_sent() {
    covers!(UI: "UX-113", "UX-365");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "age", "Value", "forty");
    assert!(part(&mut stage, "age", "TextInput", "Value").invalid);
    assert!(stage.tree().get("Button", "Save…").disabled);
    assert!(is_unsaved(&mut stage, "users"));
    // JSON cannot hold it, so that it stays where it is.
    edit_as(&rig, &mut stage, "JSON");
    assert!(says(&mut stage, "Correct this first"));
    assert_eq!(part(&mut stage, "age", "TextInput", "Value").value, "forty");
}

#[test]
fn a_document_is_edited_as_typed_json() {
    covers!(UI: "FS-086", "UX-112");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "age", "Value", "40");
    edit_as(&rig, &mut stage, "JSON");
    let json_of = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let mut fields = tree.nodes.iter();
        fields
            .find(|node| node.name == "Fields as Typed JSON")
            .unwrap()
            .clone()
    };
    let text = json_of(&mut stage);
    assert!(text.value.contains("\"age\": 40"), "{}", text.value);
    stage.click(&text);
    stage.press("ctrl-a");
    stage.enter("{\"name\": \"Ada\", ");
    rig.settle(&mut stage);
    assert!(json_of(&mut stage).invalid);
    assert!(stage.tree().get("Button", "Save…").disabled);
    edit_as(&rig, &mut stage, "Fields");
    assert_eq!(json_of(&mut stage).value, "{\"name\": \"Ada\", ");
    stage.press("ctrl-end");
    let text = json_of(&mut stage);
    stage.click(&text);
    stage.press("ctrl-a");
    stage.enter("{\"name\": \"Ada\", \"score\": {\"$double\": \"-0\"}}");
    rig.settle(&mut stage);
    rig.press(&mut stage, "ctrl-s");
    assert!(has(&mut stage, "ListItem", "Removed: joined"));
    rig.click(&mut stage, "Button", "Save");
    let after = held(&rig, "users/ada").unwrap();
    assert_eq!(after["name"], json!({"stringValue": "Ada"}));
    let score = after["score"]["doubleValue"].clone();
    assert!(score == json!(-0.0) || score == json!("-0"), "{score}");
    assert_eq!(after.as_object().unwrap().len(), 2);
}

#[test]
fn values_that_are_not_edited_and_rare_numbers_come_back_as_they_were() {
    covers!(UI: "FS-094", "FS-081");
    let rig = stocked();
    let vector = json!({"mapValue": {"fields": {
        "__type__": {"stringValue": "__vector__"},
        "value": {"arrayValue": {"values": [{"doubleValue": 0.5}, {"doubleValue": 1.5}]}},
    }}});
    let rare = json!({
        "embedding": vector,
        "nan": {"doubleValue": "NaN"},
        "zero": {"doubleValue": -0.0},
        "big": {"integerValue": "-9223372036854775808"},
        "at": {"timestampValue": "2026-05-04T03:02:01.123456Z"},
        "name": {"stringValue": "before"},
    });
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/aaron", rare.clone()));
    let mut stage = editing(&rig, "aaron");
    assert!(says(
        &mut stage,
        "FireCraft does not edit a value of this type"
    ));
    types(&rig, &mut stage, "name", "Value", "after");
    rig.press(&mut stage, "ctrl-s");
    assert!(has(&mut stage, "ListItem", "Changed: name"));
    assert!(!has(&mut stage, "ListItem", "Changed: nan"));
    rig.click(&mut stage, "Button", "Save");
    let mut after = rare;
    after["name"] = json!({"stringValue": "after"});
    let held = held(&rig, "users/aaron").unwrap();
    assert_eq!(held, after);
    let zero = held["zero"]["doubleValue"].as_f64().unwrap();
    assert!(zero.is_sign_negative());
}

#[test]
fn text_with_hidden_characters_is_shown_inert_and_edited_as_json() {
    covers!(UI: "FS-081");
    let rig = stocked();
    let mut stage = editing(&rig, "ghost");
    let tree = stage.tree();
    let row = tree.get("Group", "note");
    let inside: Vec<&Node> = tree
        .nodes
        .iter()
        .filter(|node| tree.is_inside(node, row))
        .collect();
    let mut fields = inside.iter().filter(|node| node.role == "TextInput");
    assert!(fields.all(|node| node.name != "Value"));
    assert!(tree.nodes.iter().all(|node| {
        !node.name.contains('\u{202e}')
            && !node.value.contains('\u{202e}')
            && !node.description.contains('\u{202e}')
    }));
    let json = part(&mut stage, "note", "Button", "Edit as JSON");
    stage.click(&json);
    rig.settle(&mut stage);
    let tree = stage.tree();
    let text = tree
        .nodes
        .iter()
        .find(|node| node.name == "Fields as Typed JSON")
        .unwrap();
    assert!(text.value.contains("\\u202e"), "{}", text.value);
}

#[test]
fn a_document_changed_by_others_is_saved_only_as_the_user_decides() {
    covers!(UI: "FS-088", "SEC-057", "UX-114");
    for overwrite in [false, true] {
        let rig = stocked();
        let mut stage = editing(&rig, "ada");
        types(&rig, &mut stage, "name", "Value", "Mine");
        types(&rig, &mut stage, "age", "Value", "37");
        let theirs = json!({"name": {"stringValue": "Theirs"}, "active": {"booleanValue": false}});
        others_set(&rig, "users/ada", &theirs);
        rig.press(&mut stage, "ctrl-s");
        rig.click(&mut stage, "Button", "Save");
        assert_eq!(
            held(&rig, "users/ada").unwrap()["age"],
            json!({"integerValue": "36"})
        );
        assert!(has(&mut stage, "Dialog", "ada changed while you edited it"));
        // It can be put off, and what was typed is still there.
        rig.press(&mut stage, "escape");
        assert!(is_unsaved(&mut stage, "users"));
        assert!(stage.tree().get("Button", "Save…").disabled);
        assert_eq!(rig.network.commits(), 1);
        rig.click(&mut stage, "Button", "Compare and decide");
        assert!(
            stage
                .tree()
                .get("Button", "Apply my changes to it")
                .disabled
        );
        if overwrite {
            rig.click(&mut stage, "Button", "Overwrite with mine");
            assert_eq!(rig.network.commits(), 1, "it asks before it overwrites");
            assert!(has(&mut stage, "AlertDialog", "Overwrite ada?"));
            rig.click(&mut stage, "Button", "Overwrite");
        } else {
            rig.click(&mut stage, "RadioButton", "Leave what is there");
            rig.click(&mut stage, "Button", "Apply my changes to it");
            assert_eq!(rig.network.commits(), 1, "it shows what is sent first");
            rig.click(&mut stage, "Button", "Save");
        }
        let after = held(&rig, "users/ada").unwrap();
        let (name, active) = if overwrite {
            ("Mine", true)
        } else {
            ("Theirs", false)
        };
        assert_eq!(after["name"], json!({"stringValue": name}));
        assert_eq!(after["active"], json!({"booleanValue": active}));
        assert_eq!(after["age"], json!({"integerValue": "37"}));
        assert!(!is_unsaved(&mut stage, "users"));
    }
}

#[test]
fn a_document_deleted_by_others_is_created_again_or_let_go() {
    covers!(UI: "FS-088");
    for again in [false, true] {
        let rig = stocked();
        let mut stage = editing(&rig, "ada");
        types(&rig, &mut stage, "name", "Value", "Mine");
        rig.network
            .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
        rig.press(&mut stage, "ctrl-s");
        rig.click(&mut stage, "Button", "Save");
        assert!(held(&rig, "users/ada").is_none());
        assert!(has(
            &mut stage,
            "Dialog",
            "ada was deleted while you edited it"
        ));
        if again {
            rig.click(&mut stage, "Button", "Create it again");
            if has(&mut stage, "Dialog", "Save ada?") || has(&mut stage, "Dialog", "Create ada?") {
                rig.confirm(&mut stage);
            }
            assert_eq!(
                held(&rig, "users/ada").unwrap()["name"],
                json!({"stringValue": "Mine"})
            );
        } else {
            rig.click(&mut stage, "Button", "Discard my changes");
            assert!(held(&rig, "users/ada").is_none());
        }
        assert!(!is_unsaved(&mut stage, "users"));
    }
}

/// What became of a save that others came between.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fate {
    /// The document was another one before it was sent.
    Refused,
    /// Its answer was lost; the log knows by now that it was made.
    Made,
    /// Its answer was lost, and the document does not tell.
    Unknown,
}

/// The answer to a save of `ada` was lost, others changed the document or deleted it, and the save
/// ended as `fate` says. The dialog for deciding is open.
fn decides(rig: &Rig, fate: Fate, deleted: bool) -> Stage<AppView> {
    let mut stage = in_its_tab(rig);
    types(rig, &mut stage, "name", "Value", "Mine");
    let others = || {
        if deleted {
            rig.network
                .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
        } else {
            others_set(rig, "users/ada", &json!({"name": {"stringValue": "Eve"}}));
        }
    };
    if fate == Fate::Refused {
        others();
    } else {
        rig.network.loses_the_next_commit(true);
    }
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    if fate != Fate::Refused {
        wait(rig, &mut stage);
        assert!(says(&mut stage, "Not known whether it is saved"));
        rig.network
            .firestore(|firestore| firestore.mood = Mood::Answers);
        if fate == Fate::Made {
            let connection = rig.connections().first().unwrap().id.clone();
            let listed = rig.call::<List>(ListParams::default()).unwrap();
            let params = LookUpParams {
                connection,
                database: String::from("(default)"),
                entry: listed.entries.first().unwrap().entry,
            };
            assert_eq!(rig.call::<LookUp>(params).unwrap().made, Some(true));
        }
        others();
        rig.click(&mut stage, "Button", "Read it to find out");
        rig.click(&mut stage, "Button", "Compare and decide");
    }
    stage
}

#[test]
fn deciding_about_a_document_says_what_became_of_this_save() {
    covers!(UI: "FS-088");
    let nothing = "Nothing was saved";
    for (fate, deleted, said) in [
        (Fate::Refused, false, nothing),
        (Fate::Refused, true, nothing),
        (
            Fate::Made,
            false,
            "The document was saved, and changed by someone else since.",
        ),
        (
            Fate::Made,
            true,
            "The document was saved, and deleted by someone else since.",
        ),
        (
            Fate::Unknown,
            false,
            "it is not known whether what you typed was saved",
        ),
        (
            Fate::Unknown,
            true,
            "it is not known whether what you typed was saved",
        ),
    ] {
        let rig = stocked();
        let mut stage = decides(&rig, fate, deleted);
        let title = if deleted {
            "ada was deleted while you edited it"
        } else {
            "ada changed while you edited it"
        };
        let tree = stage.tree();
        let dialog = tree.get("Dialog", title);
        let inside = tree
            .nodes
            .iter()
            .filter(|node| tree.is_inside(node, dialog));
        let mut words = dialog.description.clone();
        for node in inside {
            words.push_str(&node.name);
            words.push_str(&node.value);
        }
        assert!(words.contains(said), "{fate:?} {deleted}: {words}");
        assert_eq!(words.contains(nothing), fate == Fate::Refused, "{words}");
        assert!(!words.contains("was sent"), "{words}");
        if !deleted {
            let title = "What others changed";
            assert_eq!(words.contains(title), fate == Fate::Refused, "{words}");
        }
        // The editor below says the same, and so does the question whether to drop it.
        rig.press(&mut stage, "escape");
        assert!(says(&mut stage, said), "{fate:?} {deleted}");
        let label = "Waits for your choice";
        assert_eq!(says(&mut stage, label), fate != Fate::Refused);
        rig.click(&mut stage, "Button", "Discard…");
        assert!(has(&mut stage, "AlertDialog", "Discard your changes?"));
        let lost = says(&mut stage, "What you typed is not saved");
        assert_eq!(lost, fate == Fate::Refused, "{fate:?} {deleted}");
        let kept = says(&mut stage, "What was saved of it already is not taken back");
        assert_eq!(kept, fate != Fate::Refused, "{fate:?} {deleted}");
    }
}

#[test]
fn a_change_without_an_answer_is_not_said_to_be_not_made() {
    covers!(UI: "FS-088", "FS-302");
    let theirs = json!({"name": {"stringValue": "Eve"}});
    // A save.
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    rig.network
        .loses_the_next_commit_to("users/ada", theirs.clone());
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    wait(&rig, &mut stage);
    assert!(has(&mut stage, "Dialog", "ada changed while you edited it"));
    assert!(!says(&mut stage, "Nothing was saved"));
    assert!(says(&mut stage, "it is not known whether"));
    // A deletion.
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    crate::changing::act(&rig, &mut stage, "ada", "Delete the document…");
    rig.network
        .loses_the_next_commit_to("users/ada", theirs.clone());
    rig.click(&mut stage, "Button", "Delete the document");
    wait(&rig, &mut stage);
    let title = "It is not known whether anything was deleted";
    assert!(has(&mut stage, "Dialog", title));
    assert!(!says(&mut stage, "Nothing was deleted"));
    // An undo.
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    crate::changing::undo(&rig, &mut stage);
    rig.network
        .loses_the_next_commit_to("users/ada", theirs.clone());
    rig.confirm(&mut stage);
    wait(&rig, &mut stage);
    let title = "It is not known whether the change was undone";
    assert!(has(&mut stage, "Dialog", title));
    assert!(!says(&mut stage, "Nothing was undone"));
    // A new document, whose ID another one has now.
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Create a document");
    let id = last(&mut stage, "TextInput", "Document ID").value;
    choose(&rig, &mut stage, "Add a field of this type", "String");
    stage.enter("name");
    rig.settle(&mut stage);
    rig.network
        .loses_the_next_commit_to(&format!("users/{id}"), theirs);
    rig.confirm(&mut stage);
    wait(&rig, &mut stage);
    assert!(says(&mut stage, "It may be the one you sent"));
    rig.press(&mut stage, "escape");
    assert!(says(&mut stage, "Nothing more is sent"));
    assert!(!says(&mut stage, "No document is created"));
}

#[test]
fn a_save_whose_answer_was_lost_is_looked_up_and_not_sent_again() {
    covers!(UI: "FS-088");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    rig.network.loses_the_next_commit(true);
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    wait(&rig, &mut stage);
    let commits = rig.network.commits();
    assert!(is_unsaved(&mut stage, "users"));
    assert!(stage.tree().get("Button", "Save…").disabled);
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.click(&mut stage, "Button", "Read it to find out");
    assert_eq!(rig.network.commits(), commits);
    assert!(!is_unsaved(&mut stage, "users"));
}

#[test]
fn nothing_is_typed_while_a_save_is_under_way_and_closing_says_so() {
    covers!(UI: "UX-365", "FS-088");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    rig.press(&mut stage, "ctrl-s");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Save");
    assert!(says(&mut stage, "Saving the document"));
    let tree = stage.tree();
    assert!(tree.nodes.iter().all(|node| node.name != "Value"));
    rig.press(&mut stage, "ctrl-w");
    assert!(says(&mut stage, "Waiting until what was sent is answered"));
    assert!(has(&mut stage, "Tab", "users"));
    rig.click(&mut stage, "Button", "Stay");
    assert!(has(&mut stage, "Tab", "users"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(rig.network.commits(), 1);
    assert_eq!(
        held(&rig, "users/ada").unwrap()["name"],
        json!({"stringValue": "Mine"})
    );
    assert!(!is_unsaved(&mut stage, "users"));
}

type Way<'a> = &'a dyn Fn(&Rig, &mut Stage<AppView>);

#[test]
fn what_is_not_saved_is_asked_about_before_it_is_left() {
    covers!(UI: "UX-365");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    let question = "Leave changes that are not saved?";
    let refresh = |rig: &Rig, stage: &mut Stage<AppView>| rig.click(stage, "Button", "Refresh");
    let close = |rig: &Rig, stage: &mut Stage<AppView>| rig.press(stage, "ctrl-w");
    let other = |rig: &Rig, stage: &mut Stage<AppView>| rig.click(stage, "TreeItem", "teams");
    let back = |rig: &Rig, stage: &mut Stage<AppView>| rig.click(stage, "Button", "Back");
    let by_key = |rig: &Rig, stage: &mut Stage<AppView>| rig.press(stage, "alt-left");
    let ways: [Way; 5] = [&refresh, &close, &other, &back, &by_key];
    rig.network.forget_sent();
    for leave in ways {
        leave(&rig, &mut stage);
        assert!(has(&mut stage, "Dialog", question));
        assert!(has(&mut stage, "Label", "users/ada"));
        // It is asked once, and the safe choice has the focus.
        let tree = stage.tree();
        assert_eq!(tree.all("Dialog").count(), 1);
        assert_eq!(tree.focused().unwrap().name, "Stay");
        rig.press(&mut stage, "escape");
        assert_eq!(part(&mut stage, "name", "TextInput", "Value").value, "Mine");
    }
    assert!(rig.network.sent().is_empty());
    let may = stage.change(|view, window, cx| view.may_close(window, cx));
    assert!(!may);
    rig.settle(&mut stage);
    assert!(says(&mut stage, "Close FireCraft with changes"));
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "ctrl-w");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(
        held(&rig, "users/ada").unwrap()["name"],
        json!({"stringValue": "Mine"})
    );
    assert!(!has(&mut stage, "Tab", "users"));
}

/// What a browser's page is told, which is left without asking the view.
#[test]
fn whether_something_is_unsaved_in_any_tab_or_as_a_new_document_is_told_when_it_changes() {
    covers!(UI: "UX-365");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let heard = Rc::new(RefCell::new(Vec::new()));
    let hears = Rc::clone(&heard);
    stage.change(|view, _, cx| {
        view.tell_unsaved(move |unsaved| hears.borrow_mut().push(unsaved), cx);
    });
    rig.settle(&mut stage);
    assert!(heard.take().is_empty(), "nothing was typed yet");
    types(&rig, &mut stage, "name", "Value", "Mine");
    types(&rig, &mut stage, "name", "Value", "Mine too");
    assert_eq!(heard.take(), [true], "once, however much is typed");
    // Another tab in front changes nothing.
    rig.press(&mut stage, "ctrl-t");
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "ctrl-shift-tab");
    assert!(heard.take().is_empty());
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(heard.take(), [false]);

    // A new document belongs to no tab.
    menu_of(&rig, &mut stage, "TreeItem", "users");
    rig.click(&mut stage, "MenuItem", "New document…");
    assert!(heard.take().is_empty(), "it is empty");
    fill(&rig, &mut stage, "Document ID", "carla");
    assert_eq!(heard.take(), [true]);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Drop it");
    assert_eq!(heard.take(), [false]);
}

#[test]
fn another_row_or_view_leaves_the_edit_where_it_can_be_found_again() {
    covers!(UI: "UX-365");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    select(&rig, &mut stage, "berto");
    assert!(says(
        &mut stage,
        "changes that are not saved is not shown now"
    ));
    assert!(is_unsaved(&mut stage, "users"));
    // The document in front is another one: the shortcut saves nothing.
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.click(&mut stage, "Button", "Go on editing ada");
    assert_eq!(part(&mut stage, "name", "TextInput", "Value").value, "Mine");
    rig.click(&mut stage, "Button", "Discard…");
    assert!(has(&mut stage, "AlertDialog", "Discard your changes?"));
    rig.press(&mut stage, "escape");
    assert_eq!(part(&mut stage, "name", "TextInput", "Value").value, "Mine");
    rig.click(&mut stage, "Button", "Discard…");
    rig.click(&mut stage, "Button", "Discard the changes");
    assert!(!is_unsaved(&mut stage, "users"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_document_is_edited_in_its_own_tab() {
    covers!(UI: "FS-081", "UX-365", "FS-089");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    let tab = stage.tree().starting("Tab", "ada");
    stage.click(&tab);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "name", "Value", "Mine");
    assert!(is_unsaved(&mut stage, "ada"));
    assert!(!is_unsaved(&mut stage, "users"));
    let tabs = stage.tree().all("Tab").count();
    rig.click(&mut stage, "Button", "Open what team refers to");
    assert_eq!(stage.tree().all("Tab").count(), tabs.saturating_add(1));
    let tab = stage.tree().starting("Tab", "ada");
    stage.click(&tab);
    rig.settle(&mut stage);
    assert_eq!(part(&mut stage, "name", "TextInput", "Value").value, "Mine");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(
        held(&rig, "users/ada").unwrap()["name"],
        json!({"stringValue": "Mine"})
    );
    assert!(!is_unsaved(&mut stage, "ada"));
    let tab = stage.tree().starting("Tab", "users");
    stage.click(&tab);
    rig.settle(&mut stage);
    rig.click(&mut stage, "RadioButton", "JSON");
    assert!(
        says(&mut stage, "Mine") || {
            let tree = stage.tree();
            tree.nodes.iter().any(|node| node.value.contains("Mine"))
        }
    );
}

#[test]
fn a_read_only_connection_offers_no_change_and_says_why() {
    covers!(UI: "SEC-050");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    crate::firestore::browse(&rig, &mut stage, "Shop, staging");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "users");
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "ada");
    for name in ["Edit", "Create a document"] {
        let button = stage.tree().get("Button", name).clone();
        assert!(
            button.disabled && button.description.contains("read-only"),
            "{name}: {button:?}"
        );
    }
    menu_of(&rig, &mut stage, "GridCell", "ada");
    let tree = stage.tree();
    for name in [
        "Edit the document",
        "Duplicate the document…",
        "Delete the document…",
    ] {
        let item = tree.get("MenuItem", name);
        assert!(
            item.disabled && item.description.contains("read-only"),
            "{name}: {item:?}"
        );
    }
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "ColumnHeader", "age");
    let item = stage
        .tree()
        .starting("MenuItem", "In the 7 loaded documents");
    assert!(
        item.disabled && item.description.contains("read-only"),
        "{item:?}"
    );
    assert_eq!(rig.network.commits(), 0);
}

/// Shows each state of a change in windows of every width, to `check` each.
fn each_state(setups: &[Setup], check: impl Fn(&str, Setup, &mut Stage<AppView>)) {
    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    let every = |name: &str, stage: &mut Stage<AppView>| {
        for setup in setups {
            rig.adapt(stage, *setup);
            rig.settle(stage);
            check(name, *setup, stage);
        }
        rig.adapt(stage, first());
        rig.settle(stage);
    };
    types(&rig, &mut stage, "name", "Value", "Mine");
    every("edited fields", &mut stage);
    choose(&rig, &mut stage, "Type of age", "String");
    every("a type that changes", &mut stage);
    rig.click(&mut stage, "Button", "Keep the type");
    rig.press(&mut stage, "ctrl-w");
    every("leaving", &mut stage);
    rig.press(&mut stage, "escape");
    others_set(
        &rig,
        "users/ada",
        &json!({"name": {"stringValue": "Theirs"}}),
    );
    rig.press(&mut stage, "ctrl-s");
    every("what is changed", &mut stage);
    rig.click(&mut stage, "Button", "Save");
    every("two versions", &mut stage);
    rig.click(&mut stage, "Button", "Discard my changes");
    rig.click(&mut stage, "TreeItem", "users");
    rig.click(&mut stage, "Button", "Create a document");
    choose(&rig, &mut stage, "Add a field of this type", "Integer");
    every("a new document", &mut stage);
}

#[test]
fn every_state_of_a_change_speaks_and_its_targets_are_large_enough() {
    covers!(UI: "UX-044");
    each_state(&windows(&[Pointer::Fine, Pointer::Coarse]), is_sound);
}

#[test]
fn the_keyboard_walks_every_state_of_a_change() {
    covers!(UI: "UX-121");
    let walked = Walked::default();
    each_state(&windows(&[Pointer::Fine]), |state, setup, stage| {
        is_walked_as_before(&walked, state, setup.width, stage);
    });
}

#[test]
fn pictures_of_editing_beside_the_table() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "ada");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "address.city", "Value", "Porto");
    types(&rig, &mut stage, "age", "Value", "forty");
    pictures(&rig, &mut stage, "edit-details", false);
    types(&rig, &mut stage, "age", "Value", "40");
    choose(&rig, &mut stage, "Type of age", "String");
    pictures(&rig, &mut stage, "edit-details-type", true);
}

/// The document `ada` in its own tab, being edited.
pub fn in_its_tab(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    select(rig, &mut stage, "ada");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Edit");
    stage
}

#[test]
fn pictures_of_editing_a_document() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    types(&rig, &mut stage, "address.city", "Value", "Porto");
    pictures(&rig, &mut stage, "edit-document", false);
    let kinds = last(&mut stage, "ComboBox", "Type of address.city");
    stage.click(&kinds);
    rig.settle(&mut stage);
    pictures(&rig, &mut stage, "edit-types", true);
    rig.press(&mut stage, "escape");
    choose(&rig, &mut stage, "Type of age", "String");
    pictures(&rig, &mut stage, "edit-type", true);
    rig.click(&mut stage, "Button", "Keep the type");
    edit_as(&rig, &mut stage, "JSON");
    pictures(&rig, &mut stage, "edit-json", false);
    rig.press(&mut stage, "ctrl-s");
    pictures(&rig, &mut stage, "edit-review", false);
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "ctrl-w");
    pictures(&rig, &mut stage, "edit-leaving", true);
}

#[test]
fn pictures_of_a_save_that_did_not_go_through() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    types(&rig, &mut stage, "name", "Value", "Ada Lovelace");
    types(&rig, &mut stage, "age", "Value", "37");
    let theirs = json!({"name": {"stringValue": "Ada Byron"}, "active": {"booleanValue": false}});
    others_set(&rig, "users/ada", &theirs);
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    pictures(&rig, &mut stage, "edit-conflict", false);
    rig.press(&mut stage, "escape");
    pictures(&rig, &mut stage, "edit-meanwhile", true);

    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    types(&rig, &mut stage, "name", "Value", "Ada Lovelace");
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    pictures(&rig, &mut stage, "edit-deleted", true);

    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    types(&rig, &mut stage, "name", "Value", "Ada Lovelace");
    rig.network.loses_the_next_commit(false);
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    wait(&rig, &mut stage);
    assert!(says(&mut stage, "Outcome not known"));
    assert!(!says(&mut stage, "Permission problem"));
    pictures(&rig, &mut stage, "edit-unknown", true);
}
