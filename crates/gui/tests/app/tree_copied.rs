//! What the keyboard copies from a tree (UX-105): what is shown, or Typed JSON that can be read
//! back, in which nothing stands without its name.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::across::{ACROSS, add, expanded};
use crate::below::{deep, on, tree};
use crate::changing::{act, select_to};
use crate::editing::select;
use crate::firestore::{DEFAULT, menu_of, stocked};
use crate::panel_views::along;
use crate::panels::choose;
use crate::querying::{building, run, types};
use crate::rig::Rig;
use crate::say::{assert_says, says};

pub const TYPED: &str = "secondary-shift-c";

/// What the copy as Typed JSON writes, which has to be JSON.
fn typed(rig: &Rig, stage: &mut Stage<AppView>) -> Value {
    stage.set_clipboard("nothing");
    rig.press(stage, TYPED);
    let text = stage.clipboard().unwrap();
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{error}: {text}"))
}

fn plain(rig: &Rig, stage: &mut Stage<AppView>) -> String {
    rig.press(stage, "secondary-c");
    stage.clipboard().unwrap()
}

#[test]
fn a_document_of_the_tree_is_copied_as_its_fields() {
    covers!(UI: "UX-105");
    let rig = deep();
    let mut stage = tree(&rig);
    act(&rig, &mut stage, "ada", "Copy the document as Typed JSON");
    let of_the_menu = stage.clipboard().unwrap();
    select(&rig, &mut stage, "ada");
    assert_eq!(plain(&rig, &mut stage), "ada", "what is shown of it");
    let copied = typed(&rig, &mut stage);
    assert_eq!(stage.clipboard().unwrap(), of_the_menu);
    assert_eq!(copied["name"], "Ada Example");
    assert_eq!(copied["score"], json!({"$double": 9}));
    // Several are told apart by their IDs.
    select_to(&rig, &mut stage, "ada", "berto");
    let copied = typed(&rig, &mut stage);
    assert_eq!(copied.as_array().map(Vec::len), Some(2), "{copied}");
    assert_eq!(copied[0]["__id__"], "ada");
    assert_eq!(copied[1]["__id__"], "berto");
    assert_eq!(copied[1]["name"], "Berto Example");
}

#[test]
fn fields_of_the_tree_are_copied_under_their_names() {
    covers!(UI: "UX-105");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    select(&rig, &mut stage, "age");
    assert_eq!(typed(&rig, &mut stage), json!([{"age": 36}]));
    assert_eq!(plain(&rig, &mut stage), "age");
    select_to(&rig, &mut stage, "active", "age");
    let copied = typed(&rig, &mut stage);
    let names: Vec<&String> = copied[0].as_object().unwrap().keys().collect();
    assert_eq!(names, ["active", "address", "age"]);
    assert_eq!(copied[0]["address"]["city"], "Lisbon");
    // Inside a map and a list, where they stand.
    on(&rig, &mut stage, "address", "right");
    select(&rig, &mut stage, "city");
    let inner = json!([{"address": {"city": "Lisbon"}}]);
    assert_eq!(typed(&rig, &mut stage), inner);
    on(&rig, &mut stage, "tags", "right");
    select(&rig, &mut stage, "[1]");
    assert_eq!(typed(&rig, &mut stage), json!([{"tags": ["newsletter"]}]));
}

#[test]
fn names_that_no_program_reads_well_are_copied_as_they_are() {
    covers!(UI: "UX-105", "FS-020");
    let name = "a.b\u{202e}\"\n\u{7}";
    let rig = stocked();
    let mut fields = serde_json::Map::new();
    fields.insert(name.to_owned(), json!({"stringValue": name}));
    fields.insert(String::from("b"), json!({"integerValue": "1"}));
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/ada", Value::Object(fields)));
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    select(&rig, &mut stage, "a.b");
    let copied = typed(&rig, &mut stage);
    assert_eq!(copied, json!([{name: name}]));
    // What turns the direction of a text is not in it as itself.
    assert!(!stage.clipboard().unwrap().contains('\u{202e}'));
}

#[test]
fn a_copy_across_parents_says_what_it_copied() {
    covers!(UI: "UX-218", "UX-105", "UX-127");
    let rig = deep();
    let mut stage = expanded(&rig);
    rig.click(&mut stage, "Button", ACROSS);
    // Under one parent there is nothing to say.
    select_to(&rig, &mut stage, "o-02", "o-04");
    assert_eq!(plain(&rig, &mut stage), "o-02\no-03\no-04");
    assert!(!says(&mut stage, "Copied each"));
    select(&rig, &mut stage, "age");
    add(&rig, &mut stage, "o-02");
    add(&rig, &mut stage, "berto");
    assert_eq!(plain(&rig, &mut stage), "age\t36\no-02\nberto");
    assert_says(&mut stage, "Copied each of the 3 selected items.");
    let copied = typed(&rig, &mut stage);
    assert_says(
        &mut stage,
        "Copied each of the 3 selected items as Typed JSON.",
    );
    assert_eq!(copied[0], json!({"age": 36}));
    assert_eq!(
        copied[1],
        json!({"__id__": "o-02", "total": {"$double": 2}})
    );
    assert_eq!(copied[2]["__id__"], "berto");
    // A collection holds nothing of its own.
    add(&rig, &mut stage, "orders");
    let copied = typed(&rig, &mut stage);
    assert_eq!(copied.as_array().map(Vec::len), Some(3));
    assert_says(
        &mut stage,
        "1 selected item holds no value and was left out.",
    );
}

#[test]
fn what_holds_no_value_is_not_copied_as_json() {
    covers!(UI: "UX-105");
    let rig = deep();
    let mut stage = expanded(&rig);
    select(&rig, &mut stage, "orders");
    stage.set_clipboard("before");
    rig.press(&mut stage, TYPED);
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
    assert_says(&mut stage, "It holds no value, so nothing was copied.");
    assert_eq!(plain(&rig, &mut stage), "orders");
}

#[test]
fn a_document_known_in_part_is_not_copied_as_if_it_were_whole() {
    covers!(UI: "UX-105", "FS-045");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    types(&rig, &mut stage, "name");
    run(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", "Tree");
    select(&rig, &mut stage, "ada");
    stage.set_clipboard("before");
    let refused = "Only some fields of the document were read, so it was not copied.";
    rig.press(&mut stage, TYPED);
    assert_says(&mut stage, refused);
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
    // The menu says so before anything is chosen.
    menu_of(&rig, &mut stage, "GridCell", "ada");
    let copies = [
        "Copy the document as Typed JSON",
        "Copy as plain JSON, which loses types",
    ];
    for copy in copies {
        let entry = stage.node("MenuItem", copy);
        assert!(entry.disabled, "{entry}");
        assert!(entry.description.starts_with(refused), "{entry}");
        stage.click(&entry);
        rig.settle(&mut stage);
        assert_eq!(stage.clipboard().as_deref(), Some("before"));
    }
    rig.press(&mut stage, "escape");
    // The field that was read is known.
    on(&rig, &mut stage, "ada", "right");
    select(&rig, &mut stage, "name");
    assert_eq!(typed(&rig, &mut stage), json!([{"name": "Ada Example"}]));
}

/// Of `address` only the city was asked for, and where that is was not.
#[test]
fn a_field_known_in_part_is_not_copied_as_if_it_were_whole() {
    covers!(UI: "UX-105", "FS-045");
    let rig = stocked();
    let mut stage = building(&rig);
    for field in ["address.city", "name"] {
        rig.click(&mut stage, "Button", "Add field");
        types(&rig, &mut stage, field);
    }
    run(&rig, &mut stage);
    rig.click(&mut stage, "RadioButton", "Tree");
    on(&rig, &mut stage, "ada", "right");
    stage.set_clipboard("before");
    let refused = "Only a part of the field was read, so nothing was copied.";
    for with in ["address", "name"] {
        select_to(&rig, &mut stage, "address", with);
        rig.press(&mut stage, TYPED);
        assert_says(&mut stage, refused);
        assert_eq!(stage.clipboard().as_deref(), Some("before"));
        rig.click(&mut stage, "Button", "Dismiss");
    }
    select(&rig, &mut stage, "address");
    menu_of(&rig, &mut stage, "GridCell", "address");
    let entry = stage.node("MenuItem", "Copy the value as Typed JSON");
    assert!(entry.disabled && entry.description.starts_with(refused));
    rig.press(&mut stage, "escape");
    // The city itself is known, and stands in what holds it.
    on(&rig, &mut stage, "address", "right");
    select(&rig, &mut stage, "city");
    let city = json!([{"address": {"city": "Lisbon"}}]);
    assert_eq!(typed(&rig, &mut stage), city);
    // The panels show the same field.
    rig.click(&mut stage, "RadioButton", "Panels");
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "address");
    stage.set_clipboard("before");
    rig.press(&mut stage, TYPED);
    assert_says(&mut stage, refused);
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
    // And the document, of which not all was read either.
    choose(&rig, &mut stage, "ada");
    rig.press(&mut stage, TYPED);
    assert_says(&mut stage, "Only some fields of the document were read");
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
}

/// It is still shown, and can be all that is left of it.
#[test]
fn a_value_of_a_deleted_document_is_copied_and_the_document_is_not() {
    covers!(UI: "UX-105");
    let rig = deep();
    let mut stage = tree(&rig);
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    on(&rig, &mut stage, "berto", "right");
    select(&rig, &mut stage, "age");
    assert_eq!(typed(&rig, &mut stage), json!([{"age": 41}]));
    select(&rig, &mut stage, "berto");
    stage.set_clipboard("before");
    rig.press(&mut stage, TYPED);
    assert_says(&mut stage, "It holds no value, so nothing was copied.");
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
}

#[test]
fn everything_is_not_copied_while_a_document_cannot_be_read() {
    covers!(UI: "UX-105", "SEC-061");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/odd", json!({"x": {"laterValue": 1}}));
    });
    let mut stage = tree(&rig);
    select(&rig, &mut stage, "ada");
    rig.press(&mut stage, "secondary-a");
    stage.set_clipboard("before");
    rig.press(&mut stage, TYPED);
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
    assert_says(&mut stage, "cannot be read");
    // One that the user picks is known.
    select(&rig, &mut stage, "ada");
    assert_eq!(typed(&rig, &mut stage)["name"], "Ada Example");
}

#[test]
fn the_tree_of_a_panel_and_of_a_document_copy_the_same() {
    covers!(UI: "UX-105", "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada", "orders"], PanelView::Tree);
    select(&rig, &mut stage, "o-02");
    assert_eq!(typed(&rig, &mut stage), json!({"total": {"$double": 2}}));
    on(&rig, &mut stage, "o-02", "right");
    select(&rig, &mut stage, "total");
    let field = json!([{"total": {"$double": 2}}]);
    assert_eq!(typed(&rig, &mut stage), field);
    drop(stage);
    // The tab of a document shows its fields alone.
    let mut stage = tree(&rig);
    let cell = stage.tree().starting("GridCell", "ada");
    stage.double_click_at(cell.middle());
    rig.settle(&mut stage);
    select_to(&rig, &mut stage, "active", "age");
    let copied = typed(&rig, &mut stage);
    assert_eq!(copied[0]["age"], 36);
}

/// The line of a list is copied as the same item of a tree is, by the key and by the entry of its
/// menu that names the key.
#[test]
fn a_line_of_a_list_is_copied_as_typed_json_under_its_name() {
    covers!(UI: "UX-105", "UX-214");
    let rig = deep();
    let mut stage = along(&rig, &["ada"], PanelView::List);
    let of_document = "Copy the document as Typed JSON";
    let of_value = "Copy the value as Typed JSON";
    let ada = json!({"$geopoint": {"latitude": 38.72, "longitude": -9.14}});
    for (chosen, line, entry, text) in [
        (None, "age: ", of_value, json!([{"age": 36}])),
        (
            Some("address"),
            "geo: ",
            of_value,
            json!([{"address": {"geo": ada}}]),
        ),
        (
            Some("tags"),
            "[1]: ",
            of_value,
            json!([{"tags": ["newsletter"]}]),
        ),
        (
            Some("orders"),
            "o-02",
            of_document,
            json!({"total": {"$double": 2}}),
        ),
    ] {
        if let Some(chosen) = chosen {
            choose(&rig, &mut stage, chosen);
        }
        choose(&rig, &mut stage, line);
        rig.network.forget_sent();
        assert_eq!(typed(&rig, &mut stage), text, "{line}");
        let by_key = stage.clipboard();
        stage.set_clipboard("nothing");
        menu_of(&rig, &mut stage, "GridCell", line);
        assert_eq!(stage.node("MenuItem", entry).shortcut, "Ctrl+Shift+C");
        rig.click(&mut stage, "MenuItem", entry);
        assert_eq!(stage.clipboard(), by_key, "{line}");
        assert!(rig.network.sent().is_empty(), "{line}");
    }
    // A collection holds nothing of its own, and neither does a document that is gone.
    let holds_nothing = |stage: &mut Stage<AppView>| {
        stage.set_clipboard("before");
        rig.press(stage, TYPED);
        assert_says(stage, "It holds no value, so nothing was copied.");
        assert_eq!(stage.clipboard().as_deref(), Some("before"));
    };
    choose(&rig, &mut stage, "orders");
    holds_nothing(&mut stage);
    rig.click(&mut stage, "Button", "Dismiss");
    act(&rig, &mut stage, "o-02", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    choose(&rig, &mut stage, "o-02");
    holds_nothing(&mut stage);
}

/// The menu of a value of a tree names the key, and copies what the key does.
#[test]
fn the_menu_of_a_value_of_a_tree_copies_what_its_key_does() {
    covers!(UI: "UX-105", "UX-120");
    let rig = deep();
    let mut stage = tree(&rig);
    on(&rig, &mut stage, "ada", "right");
    on(&rig, &mut stage, "address", "right");
    select(&rig, &mut stage, "city");
    let by_key = typed(&rig, &mut stage);
    assert_eq!(by_key, json!([{"address": {"city": "Lisbon"}}]));
    menu_of(&rig, &mut stage, "GridCell", "city");
    let entry = "Copy the value as Typed JSON";
    assert_eq!(stage.node("MenuItem", entry).shortcut, "Ctrl+Shift+C");
    rig.click(&mut stage, "MenuItem", entry);
    let of_menu: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    assert_eq!(of_menu, by_key);
}

/// Dragging over the nodes selects them, and Escape gives back what was selected before it.
#[test]
fn nodes_are_dragged_over_and_escape_gives_back_what_was_selected() {
    covers!(UI: "UX-207");
    let rig = deep();
    let mut stage = tree(&rig);
    let selected = crate::across::selected;
    select_to(&rig, &mut stage, "dana", "emil");
    let at = |stage: &mut Stage<AppView>, id: &str| stage.tree().starting("GridCell", id).middle();
    let (from, to) = (at(&mut stage, "ada"), at(&mut stage, "chidi"));
    stage.push(from, MouseButton::Left, Modifiers::none(), 1);
    stage.pull(to);
    assert_eq!(selected(&mut stage), ["ada", "berto", "chidi"]);
    rig.press(&mut stage, "escape");
    assert_eq!(selected(&mut stage), ["dana", "emil"]);
    stage.release(to, MouseButton::Left, Modifiers::none());
    assert_eq!(selected(&mut stage), ["dana", "emil"]);
}

/// An answer that comes while the nodes are dragged over moves what is below it. Escape gives back
/// the documents that were selected, not what stands in their places by then.
fn an_answer_comes_during_a_drag(in_a_panel: bool, held: Modifiers) {
    let rig = deep();
    let (mut stage, [first, second, opened, one, two]) = if in_a_panel {
        let stage = along(&rig, &["ada", "orders"], PanelView::Tree);
        (stage, ["o-02", "o-03", "o-04", "o-05", "o-06"])
    } else {
        (tree(&rig), ["ada", "berto", "chidi", "dana", "emil"])
    };
    // The panels before it say where the path goes.
    let selected = |stage: &mut Stage<AppView>| {
        let mut all = crate::across::selected(stage);
        all.retain(|name| !in_a_panel || name.starts_with("o-"));
        all
    };
    on(&rig, &mut stage, opened, "right");
    rig.network.gate.hold();
    on(&rig, &mut stage, "Collections", "enter");
    assert_says(&mut stage, "Loading…");
    select_to(&rig, &mut stage, one, two);
    let at = |stage: &mut Stage<AppView>, id: &str| stage.tree().starting("GridCell", id).middle();
    let was = at(&mut stage, one);
    let (from, to) = (at(&mut stage, first), at(&mut stage, second));
    stage.push(from, MouseButton::Left, held, 1);
    stage.pull(to);
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(at(&mut stage, one).1 < was.1, "it moved up");
    if held.modified() {
        assert_eq!(selected(&mut stage), [first, second, one, two]);
        // What is dragged over comes to what was selected, wherever that is now.
        stage.pull(from);
        assert_eq!(selected(&mut stage), [first, one, two]);
    } else {
        assert_eq!(selected(&mut stage), [first, second]);
    }
    rig.press(&mut stage, "escape");
    assert_eq!(selected(&mut stage), [one, two]);
    // A range goes on from where the last one began.
    stage.release(to, MouseButton::Left, Modifiers::none());
    rig.press(&mut stage, "shift-up");
    assert_eq!(selected(&mut stage), [one]);
}

/// The key that adds to what is selected.
pub fn adds() -> Modifiers {
    Modifiers {
        control: true,
        ..Modifiers::none()
    }
}

#[test]
fn escape_after_a_drag_during_which_an_answer_came_in_a_tree() {
    covers!(UI: "UX-207", "UX-121");
    an_answer_comes_during_a_drag(false, Modifiers::none());
}

#[test]
fn escape_after_a_drag_during_which_an_answer_came_in_a_tree_with_the_key_that_adds() {
    covers!(UI: "UX-207", "UX-121");
    an_answer_comes_during_a_drag(false, adds());
}

#[test]
fn escape_after_a_drag_during_which_an_answer_came_in_a_panel() {
    covers!(UI: "UX-207", "UX-121");
    an_answer_comes_during_a_drag(true, Modifiers::none());
}

#[test]
fn escape_after_a_drag_during_which_an_answer_came_in_a_panel_with_the_key_that_adds() {
    covers!(UI: "UX-207", "UX-121");
    an_answer_comes_during_a_drag(true, adds());
}
