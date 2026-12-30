//! What becomes of a pasted text with line breaks in the fields whose text goes to the server.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};

use crate::editing::{beside, editing, held, part};
use crate::fields::from_header;
use crate::firestore::{collection, stocked};
use crate::pictures::{ending, everywhere, first, is_brief, picture, pictures};
use crate::querying::{as_json, building, choose, condition, last};
use crate::rig::Rig;
use crate::say::{fill, has, says};

/// The widest window that is pictured, in which the names of the users are in view.
fn roomy() -> Setup {
    Setup::new(1_920.0, 1_080.0)
}

/// Pastes `text` over what `field` holds.
fn paste(rig: &Rig, stage: &mut Stage<AppView>, field: &Node, text: &str) {
    stage.click(field);
    stage.press("secondary-a");
    stage.set_clipboard(text);
    rig.press(stage, "secondary-v");
}

/// The field that `find` finds takes neither a text with a line break in it nor one that ends with
/// one, and says `said`. A text of one line is taken.
#[track_caller]
fn refuses(
    rig: &Rig,
    stage: &mut Stage<AppView>,
    said: &str,
    find: impl Fn(&mut Stage<AppView>) -> Node,
) {
    let held = find(stage).value;
    for text in ["one\ntwo", "one\r\ntwo", "one\n", "one\u{2028}two"] {
        let field = find(stage);
        paste(rig, stage, &field, text);
        let field = find(stage);
        assert_eq!(field.value, held, "{} took {text:?}", field.name);
        assert!(field.invalid, "{}", field.name);
        assert!(field.description.contains(said), "{}", field.description);
    }
    let field = find(stage);
    paste(rig, stage, &field, "one");
    let field = find(stage);
    assert_eq!(field.value, "one");
    assert!(!field.description.contains("line break"));
}

/// The field takes a text without the line break at its end, and none with several lines.
#[track_caller]
fn cuts_the_end(
    rig: &Rig,
    stage: &mut Stage<AppView>,
    text: &str,
    find: impl Fn(&mut Stage<AppView>) -> Node,
) {
    let field = find(stage);
    paste(rig, stage, &field, &format!("{text}\r\n"));
    assert_eq!(find(stage).value, text);
    let field = find(stage);
    paste(rig, stage, &field, &format!("{text}\n{text}"));
    let field = find(stage);
    assert_eq!(field.value, text);
    assert!(field.description.contains("has several lines"));
}

fn named(name: &'static str) -> impl Fn(&mut Stage<AppView>) -> Node {
    move |stage| last(stage, "TextInput", name)
}

const NAMES: &str = "a path or an ID in one line cannot show";
const AS_JSON: &str = "with \\n for the line break";

#[test]
fn the_fields_of_a_document_change_no_line_break_that_is_pasted() {
    covers!(UI: "FS-081", "FS-084", "UX-084");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    refuses(&rig, &mut stage, AS_JSON, |stage| {
        part(stage, "name", "TextInput", "Value")
    });
    cuts_the_end(&rig, &mut stage, "37", |stage| {
        part(stage, "age", "TextInput", "Value")
    });
    // The control is named after the field.
    refuses(&rig, &mut stage, AS_JSON, |stage| {
        let tree = stage.tree();
        let mut names = tree.all("TextInput");
        let name = names.find(|it| ["Name of age", "Name of one"].contains(&it.name.as_str()));
        name.unwrap().clone()
    });
    // Where it leads to, the text is written.
    let json = last(&mut stage, "RadioButton", "JSON");
    stage.click(&json);
    rig.settle(&mut stage);
    let json = last(&mut stage, "MultilineTextInput", "Fields as Typed JSON");
    paste(&rig, &mut stage, &json, "{\n  \"name\": \"one\\ntwo\"\n}");
    let json = last(&mut stage, "MultilineTextInput", "Fields as Typed JSON");
    assert_eq!(json.value, "{\n  \"name\": \"one\\ntwo\"\n}");
    assert!(!stage.node("Button", "Save…").disabled);
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_cell_changes_no_line_break_that_is_pasted() {
    covers!(UI: "FS-095", "UX-105", "UX-084");
    let rig = stocked();
    let mut stage = rig.mount(roomy());
    collection(&rig, &mut stage, "users");
    let cell = stage.tree().starting("GridCell", "Ada Example");
    stage.click(&cell);
    rig.press(&mut stage, "enter");
    let value = |stage: &mut Stage<AppView>| part(stage, "name of ada", "TextInput", "Value");
    let field = value(&mut stage);
    paste(&rig, &mut stage, &field, "one\ntwo");
    assert!(says(&mut stage, "Edit the whole document as JSON"));
    for setup in everywhere() {
        // The cell is in view here, and in the narrowest window rows are cards.
        if (setup.width - roomy().width).abs() < 1.0 {
            rig.adapt(&mut stage, setup);
            stage.matches(&format!("paste-refused-cell-{}", ending(setup)));
        }
    }
    rig.adapt(&mut stage, roomy());
    refuses(&rig, &mut stage, AS_JSON, value);
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_new_document_takes_its_id_as_it_is_or_not_at_all() {
    covers!(UI: "UX-084");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    rig.click(&mut stage, "Button", "Create a document");
    let id = last(&mut stage, "TextInput", "Document ID");
    paste(&rig, &mut stage, &id, "one\ntwo");
    pictures(&rig, &mut stage, "paste-refused-id", true);
    rig.adapt(&mut stage, crate::rig::window(1_280.0, 1_600.0));
    refuses(&rig, &mut stage, NAMES, named("Document ID"));
}

#[test]
fn a_field_of_many_documents_changes_no_line_break_that_is_pasted() {
    covers!(UI: "FS-218", "UX-084");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    from_header(
        &rig,
        &mut stage,
        "active",
        "Add this field where it is missing…",
    );
    refuses(&rig, &mut stage, NAMES, named("Field"));
    refuses(&rig, &mut stage, "one document at a time", named("Value"));
}

#[test]
fn a_query_changes_no_line_break_that_is_pasted() {
    covers!(UI: "FS-040", "FS-050", "UX-084");
    let refused = || {
        let rig = stocked();
        let mut stage = building(&rig);
        condition(&rig, &mut stage, "name", "==", "Ada");
        let value = last(&mut stage, "TextInput", "Value");
        paste(&rig, &mut stage, &value, "one\ntwo");
        (rig, stage)
    };
    // What one window scrolled to would stay so in the next.
    for setup in everywhere().into_iter().filter(|setup| is_brief(*setup)) {
        let (rig, mut stage) = refused();
        rig.adapt(&mut stage, setup);
        picture(&mut stage, "paste-refused-query", setup, true);
    }
    let (rig, mut stage) = refused();
    refuses(&rig, &mut stage, "Write the query as JSON", named("Value"));
    refuses(&rig, &mut stage, NAMES, named("Field"));
    cuts_the_end(&rig, &mut stage, "25", named("Limit"));
    choose(&rig, &mut stage, "Type", "Integer");
    cuts_the_end(&rig, &mut stage, "36", named("Value"));
    // The query is still the one that was typed.
    as_json(&rig, &mut stage);
    let json = stage.node("MultilineTextInput", "Query as JSON").value;
    for part in ["\"36\"", "\"one\"", "25"] {
        assert!(json.contains(part), "{part} in {json}");
    }
}

#[test]
fn a_text_to_search_for_takes_no_second_line() {
    covers!(UI: "UX-108", "UX-084");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.press(&mut stage, "secondary-f");
    let find = |stage: &mut Stage<AppView>| last(stage, "SearchInput", "Find");
    cuts_the_end(&rig, &mut stage, "Ada", find);
    pictures(&rig, &mut stage, "paste-refused-find", true);
    rig.adapt(&mut stage, first());
    fill(&rig, &mut stage, "Find", "berto");
    assert!(!says(&mut stage, "has several lines"));
    assert!(has(&mut stage, "GridCell", "berto"));
}

#[test]
fn json_that_is_pasted_keeps_the_tabs_and_separators_of_its_values() {
    covers!(UI: "UX-112", "FS-086");
    for (pasted, shown, value) in [
        ("a\tb", "a\\tb", "a\tb"),
        ("a\u{2028}b", "a\\u2028b", "a\u{2028}b"),
    ] {
        let rig = stocked();
        let mut stage = editing(&rig, "ada");
        let json = last(&mut stage, "RadioButton", "JSON");
        stage.click(&json);
        rig.settle(&mut stage);
        let field =
            |stage: &mut Stage<AppView>| last(stage, "MultilineTextInput", "Fields as Typed JSON");
        let json = field(&mut stage);
        paste(
            &rig,
            &mut stage,
            &json,
            &format!("{{\n\t\"name\": \"{pasted}\"\n}}"),
        );
        let json = field(&mut stage);
        assert_eq!(json.value, format!("{{\n  \"name\": \"{shown}\"\n}}"));
        rig.press(&mut stage, "ctrl-s");
        rig.click(&mut stage, "Button", "Save");
        assert_eq!(
            held(&rig, "users/ada"),
            Some(serde_json::json!({"name": {"stringValue": value}}))
        );
    }
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada");
    as_json(&rig, &mut stage);
    let json = stage.node("MultilineTextInput", "Query as JSON");
    paste(&rig, &mut stage, &json, &json.value.replace("Ada", "A\tda"));
    let now = stage.node("MultilineTextInput", "Query as JSON");
    assert_eq!(now.value, json.value.replace("Ada", "A\\tda"));
    assert!(!stage.node("Button", "Run").disabled);
}
