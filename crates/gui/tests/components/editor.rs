//! The editors of typed values, the field with suggestions and the field of several lines.

use std::rc::Rc;

use firecraft_gui::components::button::Button;
use firecraft_gui::components::editor::{Allowed, Changed, ValueEditor};
use firecraft_gui::components::field::{Breaks, TextField};
use firecraft_gui::components::suggest::{Event, SuggestField, Suggestion};
use firecraft_gui::keys;
use firecraft_model::firestore::{DatabaseName, Edition, Kind};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use firecraft_ui_core::data_views::editors::{BytesForm, Draft};
use gpui::prelude::*;
use gpui::{Context, Entity, EntityInputHandler, Focusable, Subscription, Window, div};

struct Held<V> {
    view: Entity<V>,
    log: Vec<String>,
    _events: Subscription,
}

impl<V: Render> Render for Held<V> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(
            div()
                .p_4()
                .w_full()
                .child(self.view.clone())
                .child(Button::new("next", "Next")),
        )
    }
}

const KINDS: [Kind; 11] = [
    Kind::String,
    Kind::Integer,
    Kind::Double,
    Kind::Boolean,
    Kind::Timestamp,
    Kind::Reference,
    Kind::GeoPoint,
    Kind::Bytes,
    Kind::Null,
    Kind::Array,
    Kind::Map,
];

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn editor(draft: Draft, kinds: &[Kind]) -> Stage<Held<ValueEditor>> {
    let allowed = Allowed {
        this: this(),
        edition: Edition::Standard,
        kinds: kinds.to_vec(),
        items: None,
        level: 0,
        breaks: Breaks::of_text("Write it elsewhere."),
    };
    let mut stage = Setup::new(480.0, 600.0).mount(|window, cx| {
        let view = cx.new(|cx| ValueEditor::new(draft, allowed, window, cx));
        let events = cx.subscribe(&view, |held: &mut Held<_>, _, _: &Changed, _| {
            held.log.push("changed".into());
        });
        Held {
            view,
            log: Vec::new(),
            _events: events,
        }
    });
    stage.settle();
    stage
}

/// What the editor holds, as the JSON of its value, or why it is none.
fn value(stage: &mut Stage<Held<ValueEditor>>) -> Result<String, String> {
    stage.change(|held, _, cx| {
        let draft = held.view.read(cx).draft();
        draft
            .value(&this(), Edition::Standard)
            .map(|value| {
                let value = firecraft_model::typed_json::encode(&value, &this());
                firecraft_model::json::write(&value, firecraft_model::json::Style::Compact)
            })
            .map_err(|error| error.message)
    })
}

fn choose(stage: &mut Stage<Held<ValueEditor>>, kind: &str) {
    stage.click_on("ComboBox", "Type");
    stage.click_on("ListBoxOption", kind);
}

#[test]
fn every_type_has_an_editor_of_its_own() {
    covers!(UI: "FS-081");
    let mut stage = editor(Draft::String(String::new()), &KINDS);
    // An empty text is a value; an empty number is none, and that is not said as a mistake.
    assert_eq!(value(&mut stage).unwrap(), r#""""#);
    let entered = [
        ("Integer", "Value", "42", "42"),
        ("Double", "Value", "0.5", "0.5"),
        (
            "Timestamp",
            "Value",
            "2024-02-11T09:30:00+01:00",
            r#"{"$timestamp":"2024-02-11T08:30:00.000000Z"}"#,
        ),
        (
            "Reference",
            "Path",
            "teams/blue",
            r#"{"$reference":"teams/blue"}"#,
        ),
        ("Bytes", "Value", "Rmlj", r#"{"$bytes":"Rmlj"}"#),
    ];
    for (kind, field, typed, wanted) in entered {
        let mut stage = editor(Draft::Null, &KINDS);
        choose(&mut stage, kind);
        assert!(!stage.node("TextInput", field).invalid, "{kind}");
        assert!(value(&mut stage).is_err() || kind == "Bytes", "{kind}");
        stage.click_on("TextInput", field);
        stage.enter(typed);
        assert_eq!(value(&mut stage).unwrap(), wanted, "{kind}");
    }

    let mut stage = editor(Draft::Null, &KINDS);
    choose(&mut stage, "Boolean");
    stage.click_on("RadioButton", "true");
    assert_eq!(value(&mut stage).unwrap(), "true");
    choose(&mut stage, "Null");
    assert_eq!(value(&mut stage).unwrap(), "null");
    choose(&mut stage, "Geopoint");
    stage.click_on("TextInput", "Latitude");
    stage.enter("38.72");
    stage.press("tab");
    stage.enter("-9.14");
    assert!(value(&mut stage).unwrap().contains("-9.14"));
}

#[test]
fn what_is_typed_stays_and_what_is_wrong_is_said_at_its_field() {
    covers!(UI: "FS-081");
    let mut stage = editor(Draft::Integer(String::new()), &KINDS);
    stage.click_on("TextInput", "Value");
    stage.enter("12x");
    let field = stage.node("TextInput", "Value");
    assert!(field.invalid);
    assert!(field.description.contains("whole number"), "{field:?}");
    // As a text the same is a value, and it is still there.
    choose(&mut stage, "String");
    assert_eq!(value(&mut stage).unwrap(), r#""12x""#);
    assert!(!stage.node("TextInput", "Value").invalid);
}

#[test]
fn bytes_are_shown_in_either_form_and_a_reference_may_lead_elsewhere() {
    covers!(UI: "FS-081");
    let bytes = Draft::Bytes {
        text: "Rmlj".into(),
        form: BytesForm::Base64,
    };
    let mut stage = editor(bytes, &KINDS);
    stage.click_on("RadioButton", "Hex");
    assert_eq!(stage.node("TextInput", "Value").value, "466963");
    assert_eq!(value(&mut stage).unwrap(), r#"{"$bytes":"Rmlj"}"#);

    choose(&mut stage, "Reference");
    stage.click_on("TextInput", "Path");
    stage.press("secondary-a");
    stage.enter("teams/blue");
    stage.click_on("CheckBox", "In another database");
    assert!(value(&mut stage).is_err());
    stage.click_on("TextInput", "Database");
    stage.enter("reports");
    assert!(value(&mut stage).unwrap().contains("reports"));
}

#[test]
fn a_list_grows_and_shrinks_with_the_keyboard_alone() {
    covers!(UI: "FS-081", "FS-041");
    // Without a choice of types, as the operator `in` takes its values.
    let mut stage = editor(Draft::Array(Vec::new()), &[Kind::Array]);
    assert!(stage.tree().find("ComboBox", "Type").is_none());
    stage.press("tab");
    stage.press("enter");
    stage.enter("open");
    assert_eq!(value(&mut stage).unwrap(), r#"["open"]"#);
    // The next one is of the type of the one before it.
    stage.press("tab tab enter");
    stage.enter("paid");
    assert_eq!(value(&mut stage).unwrap(), r#"["open","paid"]"#);
    // An array takes no array on a Standard database.
    let second = stage.tree().all("ComboBox").nth(1).unwrap().clone();
    stage.click(&second);
    assert!(stage.tree().find("ListBoxOption", "Array").is_none());
    stage.press("escape");
    stage.click_on("Button", "Remove 1");
    assert_eq!(value(&mut stage).unwrap(), r#"["paid"]"#);
    assert_eq!(stage.tree().focused().unwrap().role, "TextInput");
    // The next one comes where the first was pressed.
    stage.advance(std::time::Duration::from_millis(600));
    stage.click_on("Button", "Remove 1");
    assert_eq!(value(&mut stage).unwrap(), "[]");
    assert_eq!(stage.tree().focused().unwrap().name, "Add a value");
}

#[test]
fn a_map_says_which_name_is_wrong() {
    covers!(UI: "FS-081");
    let mut stage = editor(Draft::Map(Vec::new()), &[Kind::Map]);
    stage.press("tab enter");
    stage.enter("city");
    stage.press("tab tab");
    stage.enter("Lisbon");
    assert_eq!(value(&mut stage).unwrap(), r#"{"city":"Lisbon"}"#);
    stage.press("tab tab enter");
    stage.enter("city");
    assert!(value(&mut stage).is_err());
    let wrong = stage
        .tree()
        .all("TextInput")
        .filter(|it| it.invalid)
        .count();
    assert!(wrong >= 1);
}

fn suggesting() -> Stage<Held<SuggestField>> {
    let mut stage = Setup::new(320.0, 240.0).mount(|window, cx| {
        let field = cx.new(|cx| TextField::new("Field", Breaks::AtEnd, window, cx));
        let source = Rc::new(|typed: &str| {
            let known = ["address", "address.city", "age"].into_iter();
            let found = known.filter(|name| name.contains(typed) && *name != typed);
            found
                .map(|name| Suggestion {
                    text: name.into(),
                    detail: "String".into(),
                })
                .collect()
        });
        let view = cx.new(|cx| SuggestField::new(field, "Fields", source, cx));
        let events = cx.subscribe(&view, |held: &mut Held<_>, _, event: &Event, _| {
            held.log.push(format!("{event:?}"));
        });
        Held {
            view,
            log: Vec::new(),
            _events: events,
        }
    });
    stage.press("tab");
    stage
}

fn offered(stage: &mut Stage<Held<SuggestField>>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("ListBoxOption")
        .map(|it| it.name.clone())
        .collect()
}

fn logged(stage: &mut Stage<Held<SuggestField>>) -> Vec<String> {
    stage.change(|held, _, _| std::mem::take(&mut held.log))
}

/// What was typed and what is marked stay, so the list goes with its field and does not close.
#[test]
fn what_a_field_offers_is_as_wide_as_the_field_in_a_window_of_another_size() {
    covers!(UI: "UX-372");
    let mut stage = suggesting();
    stage.press("down down");
    for width in [600.0, 320.0] {
        stage.resize_and_wait(width, 240.0);
        let tree = stage.tree();
        let list = tree.get("ListBox", "Fields");
        let field = tree.get("TextInput", "Field");
        let right = |node: &Node| node.bounds.unwrap()[2];
        assert!((right(list) - right(field)).abs() < 24.0, "{list}, {field}");
        assert_eq!(offered(&mut stage).len(), 3, "{width}");
    }
}

#[test]
fn a_field_offers_what_completes_it_and_keeps_the_focus() {
    covers!(UI: "UX-121", "FS-054");
    let mut stage = suggesting();
    // The focus alone opens nothing.
    assert!(offered(&mut stage).is_empty());
    stage.press("down");
    assert_eq!(offered(&mut stage).len(), 3);
    stage.press("escape");
    assert!(offered(&mut stage).is_empty());
    stage.enter("addr");
    assert_eq!(offered(&mut stage), ["address", "address.city"]);
    logged(&mut stage);
    // Enter without a marked entry is that of the field.
    stage.press("enter");
    assert_eq!(logged(&mut stage), ["Submitted"]);
    stage.press("down down enter");
    assert_eq!(logged(&mut stage), ["Changed", "Taken"]);
    assert_eq!(stage.node("TextInput", "Field").value, "address.city");
    assert!(offered(&mut stage).is_empty());
    assert_eq!(stage.tree().focused().unwrap().name, "Field");

    // With the pointer.
    stage.press("secondary-a");
    stage.enter("a");
    stage.click_on("ListBoxOption", "age");
    assert_eq!(stage.node("TextInput", "Field").value, "age");
    assert_eq!(stage.tree().focused().unwrap().name, "Field");
    // A change that leaves the field leaves no list behind.
    stage.press("secondary-a");
    stage.enter("a");
    stage.press("tab");
    assert!(offered(&mut stage).is_empty());
}

fn writing(text: &'static str) -> Stage<Held<TextField>> {
    writing_on(Setup::new(400.0, 300.0), text)
}

fn writing_on(setup: Setup, text: &'static str) -> Stage<Held<TextField>> {
    let mut stage = setup.mount(|window, cx| {
        let view = cx.new(|cx| {
            TextField::new("Code", Breaks::Kept, window, cx)
                .code(None, 1_000_000)
                .text(text)
        });
        let events = cx.subscribe(&view, |held: &mut Held<_>, _, event, _| {
            held.log.push(format!("{event:?}"));
        });
        Held {
            view,
            log: Vec::new(),
            _events: events,
        }
    });
    stage.press("tab");
    stage
}

fn written(stage: &mut Stage<Held<TextField>>) -> String {
    stage.change(|held, _, cx| held.view.read(cx).value().to_owned())
}

#[test]
fn a_field_of_several_lines_is_written_in_and_left_with_tab() {
    covers!(UI: "UX-121", "UX-084");
    let mut stage = writing("");
    assert_eq!(stage.tree().focused().unwrap().role, "MultilineTextInput");
    stage.enter("{");
    stage.press("enter");
    stage.enter("\"a\": 1,");
    stage.press("enter");
    stage.enter("\"b\": 2");
    // A line begins as far in as the one before it, further after a brace.
    assert_eq!(written(&mut stage), "{\n  \"a\": 1,\n  \"b\": 2");
    // Up and Down keep the column.
    stage.press("up up down down");
    stage.enter("5");
    assert_eq!(written(&mut stage), "{\n  \"a\": 1,\n  \"b\": 25");
    stage.press("home");
    stage.enter("x");
    stage.press("up end");
    stage.enter("y");
    assert_eq!(written(&mut stage), "{\n  \"a\": 1,y\nx  \"b\": 25");
    // The pointer finds the line and the column.
    let field = stage.node("MultilineTextInput", "Code");
    let [left, top, ..] = field.bounds.unwrap();
    stage.click_at((left + 9.0, top + 14.0));
    stage.enter("z");
    assert!(
        written(&mut stage).starts_with("z{"),
        "{}",
        written(&mut stage)
    );
    // What is pasted keeps its lines, and one step takes it back.
    let before = written(&mut stage);
    stage.press("secondary-a");
    stage.set_clipboard("[\r\n\t1\r\n]");
    stage.press("secondary-v");
    assert_eq!(written(&mut stage), "[\n  1\n]");
    stage.press("secondary-z");
    assert_eq!(written(&mut stage), before);
    stage.press("tab");
    assert_eq!(written(&mut stage), before);
}

#[test]
fn a_field_of_several_lines_answers_the_keys_of_a_mac() {
    covers!(UI: "UX-084");
    let mut stage = writing_on(Setup::new(400.0, 300.0).mac(), "one\ntwo\nthree");
    stage.press("cmd-up");
    stage.enter("a");
    stage.press("cmd-down");
    stage.enter("z");
    assert_eq!(written(&mut stage), "aone\ntwo\nthreez");
    stage.press("cmd-shift-up");
    stage.enter("x");
    assert_eq!(written(&mut stage), "x");
    stage.press("cmd-z cmd-a cmd-x");
    assert_eq!(written(&mut stage), "");
    // The keys of the other systems do nothing here.
    stage.enter("b");
    stage.press("ctrl-home");
    stage.enter("c");
    assert_eq!(written(&mut stage), "bc");
}

#[test]
fn what_the_system_enters_into_json_is_taken_as_a_paste_is() {
    covers!(UI: "UX-112");
    let mut stage = writing("");
    for text in ["{\t\"a\": \"", "b\tc", "\"}"] {
        stage.change(|held, window, cx| {
            held.view.update(cx, |field, cx| {
                field.replace_text_in_range(None, text, window, cx);
            });
        });
    }
    assert_eq!(written(&mut stage), "{  \"a\": \"b\\tc\"}");
}

/// The field alone, without what holds back the repeats of a key that was pressed elsewhere.
struct Alone(Entity<SuggestField>);

impl Render for Alone {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// An Enter that is held was not pressed for the entry that is marked by now.
#[test]
fn a_held_enter_takes_no_suggestion() {
    covers!(UI: "UX-121", "FS-054");
    let mut stage = Setup::new(320.0, 240.0).mount(|window, cx| {
        let field = cx.new(|cx| TextField::new("Field", Breaks::AtEnd, window, cx));
        window.focus(&field.focus_handle(cx), cx);
        let source = Rc::new(|_: &str| {
            vec![Suggestion {
                text: "address".into(),
                detail: "String".into(),
            }]
        });
        Alone(cx.new(|cx| SuggestField::new(field, "Fields", source, cx)))
    });
    let value = |stage: &mut Stage<Alone>| {
        stage.change(|alone, _, cx| alone.0.read(cx).field().read(cx).value().to_owned())
    };
    stage.press("down down");
    stage.repeat("enter");
    assert_eq!(value(&mut stage), "");
    stage.press("enter");
    assert_eq!(value(&mut stage), "address");
}
