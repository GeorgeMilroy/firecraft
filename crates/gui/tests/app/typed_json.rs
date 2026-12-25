//! A document typed as Typed JSON: written again with its indents, long lines wrapped, values of
//! every marker put in, what timestamps and references say, and web addresses.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::beside;
use crate::firestore::stocked;
use crate::pictures::pictures;
use crate::rig::{Rig, window};
use crate::say::{assert_says, enabled, says};

const TEXT: &str = "Fields as Typed JSON";

fn typing(rig: &Rig) -> Stage<AppView> {
    let mut stage = beside(rig, "ada");
    rig.click(&mut stage, "Button", "Edit");
    let tree = stage.tree();
    // The view of the table has a segment of the same name, at the left.
    let left = |node: &firecraft_testkit::gui::tree::Node| node.bounds.map_or(0.0, |it| it[0]);
    let json = tree
        .all("RadioButton")
        .filter(|node| node.name == "JSON")
        .max_by(|a, b| left(a).total_cmp(&left(b)))
        .expect("the editor has a segment for JSON")
        .clone();
    stage.click(&json);
    rig.settle(&mut stage);
    stage
}

fn holds(stage: &mut Stage<AppView>) -> String {
    stage.node("MultilineTextInput", TEXT).value
}

fn write(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    let node = stage.node("MultilineTextInput", TEXT);
    let [left, top, ..] = node.bounds.expect("it is drawn");
    stage.click_at((left + 20.0, top + 12.0));
    stage.press("ctrl-a");
    stage.enter(text);
    rig.settle(stage);
}

#[test]
fn format_sets_the_text_out_again_and_changes_no_value() {
    covers!(UI: "UX-216");
    let rig = stocked();
    let mut stage = typing(&rig);
    let typed =
        "{\"b\":1.50,\"a\":{\"$int\":\"9007199254740993\"},\"c\":{\"$double\":1e2},\"s\":\"1,0\"}";
    write(&rig, &mut stage, typed);
    rig.click(&mut stage, "Button", "Format");
    let written = holds(&mut stage);
    for line in [
        "  \"b\": 1.50,\n",
        "    \"$int\": \"9007199254740993\"\n",
        "    \"$double\": 1e2\n",
        "  \"s\": \"1,0\"\n",
    ] {
        assert!(written.contains(line), "{line} {written}");
    }
    // It is one step, and what cannot be read stays as it is.
    rig.press(&mut stage, "ctrl-z");
    assert_eq!(holds(&mut stage), typed);
    write(&rig, &mut stage, "{\"a\": }");
    rig.click(&mut stage, "Button", "Format");
    assert_eq!(holds(&mut stage), "{\"a\": }");
}

#[test]
fn long_lines_go_on_in_the_next_row_and_the_caret_with_them() {
    covers!(UI: "UX-216");
    let rig = stocked();
    let mut stage = typing(&rig);
    let long = "word ".repeat(40);
    write(
        &rig,
        &mut stage,
        &format!("{{\"a\": \"{long}\",\n\"b\": 1}}"),
    );
    let height = stage.node("MultilineTextInput", TEXT).height();
    rig.click(&mut stage, "Button", "Wrap lines");
    let node = stage.node("Button", "Wrap lines");
    assert_eq!(node.toggled.as_deref(), Some("True"));
    assert!(stage.node("MultilineTextInput", TEXT).height() > height);
    pictures(&rig, &mut stage, "typed-json-wrapped", true);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));

    // Down goes to the row below, which is in the same line of the text.
    let node = stage.node("MultilineTextInput", TEXT);
    stage.click(&node);
    rig.press(&mut stage, "ctrl-home");
    rig.press(&mut stage, "down");
    stage.enter("#");
    rig.settle(&mut stage);
    let text = holds(&mut stage);
    let line = text.split('\n').next().expect("a line");
    let at = line.find('#').expect("it was typed in the first line");
    assert!(at > 20 && at < 60, "{at}");
    // A press in the second row puts the caret there too.
    rig.press(&mut stage, "ctrl-z");
    let [left, top, ..] = node.bounds.expect("it is drawn");
    stage.click_at((left + 14.0, top + 30.0));
    stage.enter("#");
    rig.settle(&mut stage);
    let pressed = holds(&mut stage).find('#').expect("it was typed");
    assert!(pressed.abs_diff(at) <= 2, "{pressed} {at}");
}

#[test]
fn a_value_of_each_marker_is_put_in_where_the_caret_is() {
    covers!(UI: "FS-220");
    let rig = stocked();
    let mut stage = typing(&rig);
    write(&rig, &mut stage, "{\"at\": ");
    rig.click(&mut stage, "ComboBox", "Insert a typed value");
    let tree = stage.tree();
    let names: Vec<String> = tree
        .all("ListBoxOption")
        .map(|node| node.name.clone())
        .collect();
    for marker in [
        "$int",
        "$double",
        "$timestamp",
        "$geopoint",
        "$reference",
        "$bytes",
        "$vector",
        "$map",
    ] {
        assert!(
            names.iter().any(|name| name == marker),
            "{marker} {names:?}"
        );
    }
    rig.click(&mut stage, "ListBoxOption", "$timestamp");
    stage.enter("}");
    rig.settle(&mut stage);
    let text = holds(&mut stage);
    assert!(
        text.starts_with("{\"at\": {\"$timestamp\":") && text.ends_with("}}"),
        "{text}"
    );
    assert!(!says(&mut stage, "It cannot be saved"));
}

#[test]
fn a_timestamp_and_a_reference_say_behind_their_line_what_they_are() {
    covers!(UI: "FS-220");
    let rig = stocked();
    let mut stage = typing(&rig);
    let sent = rig.network.ever_sent().len();
    pictures(&rig, &mut stage, "typed-json", false);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    let text = "{\"r\": {\"$reference\": \"teams/blue\"}}";
    write(&rig, &mut stage, text);
    let node = stage.node("MultilineTextInput", TEXT);
    assert_eq!(node.description, "database (default), path teams/blue");
    assert_eq!(node.value, text, "it is no part of the text");
    assert_eq!(rig.network.ever_sent().len(), sent);
}

#[test]
fn the_address_at_the_caret_is_opened_after_the_question() {
    covers!(UI: "UX-216", "SEC-032");
    let rig = stocked();
    let mut stage = typing(&rig);
    write(&rig, &mut stage, "{\"a\": \"https://example.com/x\"");
    assert!(enabled(&mut stage, "Open link…"));
    rig.click(&mut stage, "Button", "Open link…");
    assert_says(&mut stage, "It leads to example.com");
    assert!(rig.opener.opened().is_empty());
    rig.click(&mut stage, "Button", "Cancel");
    write(&rig, &mut stage, "{\"a\": \"ftp://example.com/x\"");
    assert!(!enabled(&mut stage, "Open link…"));
}
