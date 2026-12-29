//! A document typed as Typed JSON: written again with its indents, long lines wrapped, values of
//! every marker put in, what timestamps and references say, and web addresses.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::data_views::list::touched;
use firecraft_ui_core::tokens::data::CHECK_PAUSE;
use serde_json::json;

use crate::editing::{beside, held, in_its_tab};
use crate::firestore::{DEFAULT, stocked};
use crate::pictures::pictures;
use crate::rig::{Rig, window};
use crate::say::{assert_says, enabled, has, says};

const TEXT: &str = "Fields as Typed JSON";

pub fn typing(rig: &Rig) -> Stage<AppView> {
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

/// The tab of the document, which shows its editor in a window of any width.
#[test]
fn pictures_of_typed_json() {
    covers!(UI: "UX-216", "FS-220");
    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    rig.click(&mut stage, "RadioButton", "JSON");
    pictures(&rig, &mut stage, "typed-json", false);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    write(&rig, &mut stage, &long_lines());
    rig.click(&mut stage, "Button", "Wrap lines");
    pictures(&rig, &mut stage, "typed-json-wrapped", true);
}

/// A text with a line that is longer than a window is wide.
fn long_lines() -> String {
    format!("{{\"a\": \"{}\",\n\"b\": 1}}", "word ".repeat(40))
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
    paste(&mut stage, &long_lines());
    rig.settle(&mut stage);
    let height = stage.node("MultilineTextInput", TEXT).height();
    rig.click(&mut stage, "Button", "Wrap lines");
    let node = stage.node("Button", "Wrap lines");
    assert_eq!(node.toggled.as_deref(), Some("True"));
    assert!(stage.node("MultilineTextInput", TEXT).height() > height);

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

/// What is wrong is said at the field with its place, and Save says why it does nothing.
#[test]
fn a_mistake_is_said_with_its_line_and_column_and_keeps_it_from_being_saved() {
    covers!(UI: "UX-112", "FS-086", "UX-129");
    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    rig.click(&mut stage, "RadioButton", "JSON");
    let why = |stage: &mut Stage<AppView>| {
        let save = stage.node("Button", "Save…");
        assert!(save.disabled);
        save.description
    };
    assert_eq!(why(&mut stage), "Nothing is changed.");
    write(
        &rig,
        &mut stage,
        "{\n  \"status\": \"open\",\n  \"count\": ,\n  \"__secret__\": 1\n}",
    );
    let node = stage.node("MultilineTextInput", TEXT);
    assert!(node.invalid);
    assert!(node.description.starts_with("Line 3, column "), "{node}");
    let said = why(&mut stage);
    assert!(node.description.contains(&said), "{said}");
    rig.press(&mut stage, "ctrl-s");
    assert!(!has(&mut stage, "Dialog", "Save ada?"));
    assert_eq!(rig.network.commits(), 0);
    pictures(&rig, &mut stage, "typed-json-wrong", true);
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
    let text = "{\"r\": {\"$reference\": \"teams/blue\"}}";
    write(&rig, &mut stage, text);
    let node = stage.node("MultilineTextInput", TEXT);
    assert_eq!(node.description, "database (default), path teams/blue");
    assert_eq!(node.value, text, "it is no part of the text");
    // A time is told as the settings write it.
    for (settings, hint) in [
        (vec![], "2024-05-01T12:34:56.000000Z"),
        (
            vec![
                ("time_zone", "utc"),
                ("timestamp_format", "custom"),
                ("timestamp_pattern", "dd.MM.yyyy 'at' HH"),
            ],
            "01.05.2024 at 12",
        ),
    ] {
        for (key, value) in settings {
            rig.set(&format!("appearance.{key}"), value);
        }
        rig.follow(&mut stage);
        let text = "{\"t\": {\"$timestamp\": \"2024-05-01T12:34:56Z\"}}";
        write(&rig, &mut stage, text);
        let said = stage.node("MultilineTextInput", TEXT).description;
        assert_eq!(said, hint);
    }
    // It is there to be seen as well, however long the line is.
    let long = format!(
        "{{\"s\": \"{}\", \"r\": {{\"$reference\": \"teams/red\"}}}}",
        "x".repeat(400)
    );
    paste(&mut stage, &long);
    rig.settle(&mut stage);
    let seen = "In the line of the caret: database (default), path teams/red";
    let node = stage.node("Label", seen);
    let [left, _, right, _] = node.bounds.expect("it is drawn");
    assert!(left >= 0.0 && right <= 1_280.0, "{node:?}");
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
    assert!(rig.opener.opened().is_empty());
    rig.click(&mut stage, "Button", "Open link…");
    rig.click(&mut stage, "Button", "Open in the browser");
    let opened = rig.opener.opened();
    let opened: Vec<String> = opened.iter().map(ToString::to_string).collect();
    assert_eq!(opened, ["https://example.com/x"]);
    write(&rig, &mut stage, "{\"a\": \"ftp://example.com/x\"");
    assert!(!enabled(&mut stage, "Open link…"));
}

/// Compact JSON of at least `least` bytes, all in one line.
pub fn in_one_line(least: usize) -> String {
    let mut text = String::from("{");
    for number in 0.. {
        if text.len() >= least {
            break;
        }
        text.push_str(&format!(
            "\"k{number}\":{{\"a\":{number},\"b\":true,\"s\":\"word\"}},"
        ));
    }
    text.push_str("\"last\":1}");
    text
}

/// Pasted, because every typed character is a frame of its own.
pub fn paste(stage: &mut Stage<AppView>, text: &str) {
    let node = stage.node("MultilineTextInput", TEXT);
    let [left, top, ..] = node.bounds.expect("it is drawn");
    stage.click_at((left + 20.0, top + 12.0));
    stage.press("secondary-a");
    stage.set_clipboard(text);
    stage.press("secondary-v");
}

/// One row of a megabyte cannot be drawn in time, so that a long line goes on in the next row
/// whether that was asked for or not. The text stays what it is.
#[test]
fn a_line_that_is_too_long_for_one_row_goes_on_in_the_next_in_any_case() {
    covers!(UI: "UX-216", "UX-112");
    let rig = stocked();
    let mut stage = typing(&rig);
    let height = |stage: &mut Stage<AppView>| stage.node("MultilineTextInput", TEXT).height();
    let wraps = |stage: &mut Stage<AppView>| {
        let node = stage.node("Button", "Wrap lines");
        (node.toggled.as_deref() == Some("True"), node.disabled)
    };
    paste(&mut stage, &in_one_line(8_000));
    let low = height(&mut stage);
    assert_eq!(wraps(&mut stage), (false, false));

    let text = in_one_line(20_000);
    paste(&mut stage, &text);
    assert!(height(&mut stage) > low * 3.0);
    assert_eq!(wraps(&mut stage), (true, true));
    assert_says(&mut stage, "A line of this text is longer than 16 KiB");
    assert_eq!(holds(&mut stage), text);
    // The caret is typed at where it stands: at the end, a row above it, and in the middle.
    stage.press("backspace");
    stage.enter(",\"x\":2}");
    let typed = format!("{},\"x\":2}}", text.strip_suffix('}').expect("a brace"));
    assert_eq!(holds(&mut stage), typed);
    stage.press("up");
    stage.press("end");
    stage.press("home");
    stage.press("right");
    stage.enter(" ");
    let spaced = typed.replacen('{', "{ ", 1);
    assert_eq!(holds(&mut stage), spaced);
    assert!(!is_invalid(&mut stage));
    // What is drawn of it follows each key, as a text that is another one is drawn.
    let typed = first_lines(&mut stage);
    stage.press("secondary-z");
    let before = first_lines(&mut stage);
    assert!(before != typed, "a key is not drawn");
    stage.press("ctrl-y");
    assert!(
        first_lines(&mut stage) == typed,
        "what is drawn is not the text"
    );

    // Set out in lines, it is as the user has it again.
    rig.click(&mut stage, "Button", "Format");
    assert_eq!(wraps(&mut stage), (false, false));
}

/// What is said of a value goes with it when the text becomes an earlier one, also while a large
/// text waits to be judged.
#[test]
fn undoing_leaves_no_mark_and_no_hint_at_another_place() {
    covers!(UI: "UX-112", "FS-220");
    let rig = stocked();
    let mut stage = with_flags(&rig, 150_000);
    let hint = |stage: &mut Stage<AppView>| stage.node("MultilineTextInput", TEXT).description;
    let of = "\"r\":{\"$reference\":\"teams/blue\"},";
    stage.set_clipboard(of);
    stage.press("secondary-v");
    stage.advance(CHECK_PAUSE);
    assert_eq!(hint(&mut stage), "database (default), path teams/blue");
    stage.press("secondary-z");
    // The line has no such value any more, and nothing was judged yet.
    assert_eq!(hint(&mut stage), "");
}

/// How the beginning of the text is drawn.
fn first_lines(stage: &mut Stage<AppView>) -> image::RgbaImage {
    let node = stage.node("MultilineTextInput", TEXT);
    let [left, top, ..] = node.bounds.expect("it is drawn");
    let picture = stage.picture();
    let scale = picture.width() as f32 / 1_280.0;
    let at = |place: f32| ((place + 12.0) * scale).round() as u32;
    let size = (200.0 * scale).round() as u32;
    image::imageops::crop_imm(&picture, at(left), at(top), size, size).to_image()
}

/// The place that was wrong is not marked in the text that was there before: what is drawn of it is
/// the same before and after it is judged.
#[test]
fn undoing_leaves_the_mark_of_a_mistake_nowhere() {
    covers!(UI: "UX-112");
    let rig = stocked();
    let mut stage = with_flags(&rig, 150_000);
    let whole = first_lines(&mut stage);
    stage.enter("#");
    stage.advance(CHECK_PAUSE);
    assert!(is_invalid(&mut stage));
    stage.press("secondary-z");
    assert!(first_lines(&mut stage) == whole, "a mark is left");
}

/// Going over to the fields judges a large text: when that is refused, the text is marked at once.
#[test]
fn a_large_text_that_is_not_taken_over_is_marked_at_once() {
    covers!(UI: "UX-112");
    let rig = stocked();
    let mut stage = with_flags(&rig, 150_000);
    stage.enter("#");
    assert!(!is_invalid(&mut stage));
    let tree = stage.tree();
    let fields = tree.all("RadioButton").find(|node| node.name == "Fields");
    stage.click(&fields.expect("the other form is offered").clone());
    assert_says(&mut stage, "Correct this first");
    assert!(is_invalid(&mut stage), "the text is not marked");
}

/// Whether the text is marked as one that cannot be saved.
fn is_invalid(stage: &mut Stage<AppView>) -> bool {
    stage.node("MultilineTextInput", TEXT).invalid
}

/// The document of `count` booleans in its editor, with the caret behind the first brace.
pub fn with_flags(rig: &Rig, count: usize) -> Stage<AppView> {
    let flags = vec![json!({"booleanValue": true}); count];
    with_fields(rig, json!({"flags": {"arrayValue": {"values": flags}}}))
}

/// The same of a document of these `fields`.
fn with_fields(rig: &Rig, fields: serde_json::Value) -> Stage<AppView> {
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/ada", fields));
    let mut stage = typing(rig);
    let node = stage.node("MultilineTextInput", TEXT);
    let [left, top, ..] = node.bounds.expect("it is drawn");
    stage.click_at((left + 20.0, top + 12.0));
    stage.press("ctrl-home");
    stage.press("right");
    stage
}

/// How many values a short text would remove from a document is counted once, when the text is
/// judged, and not again for the bar of the editor or for the question with every frame.
#[test]
fn what_a_text_changes_is_not_counted_again_with_every_frame() {
    covers!(UI: "UX-112", "FS-086");
    let reads = |count: usize| {
        let rig = stocked();
        let mut stage = with_flags(&rig, count);
        stage.press("ctrl-a");
        paste(&mut stage, r#"{"flags": [true]}"#);
        let removed = format!("{} removed", count.saturating_sub(1));
        assert_says(&mut stage, &removed);
        let in_a_frame = |stage: &mut Stage<AppView>| {
            let before = touched();
            stage.settle();
            touched().saturating_sub(before)
        };
        let typing = in_a_frame(&mut stage);
        rig.press(&mut stage, "ctrl-s");
        assert!(has(&mut stage, "Dialog", "Save ada?"));
        assert_says(&mut stage, &format!("This is what is sent: {removed}."));
        [typing, in_a_frame(&mut stage)]
    };
    assert_eq!(
        reads(4_000),
        reads(1_000),
        "in a frame of the bar, of the question"
    );
}

/// A save that removes something takes no press in the first moment of its question, as a second
/// press of what opened it would be; one that removes nothing is sent at once.
#[test]
fn a_save_that_removes_something_does_not_take_a_press_too_soon() {
    covers!(UI: "SEC-052", "FS-086");
    for (text, removes) in [
        (r#"{"flags": [true]}"#, true),
        (r#"{"flags": [true, true, true], "a": 1}"#, false),
    ] {
        let rig = stocked();
        let mut stage = with_flags(&rig, 3);
        stage.press("ctrl-a");
        paste(&mut stage, text);
        rig.press(&mut stage, "ctrl-s");
        assert!(has(&mut stage, "Dialog", "Save ada?"));
        stage.click_on("Button", "Save");
        rig.follow(&mut stage);
        assert_eq!(rig.network.commits(), usize::from(!removes), "{text}");
        if removes {
            stage.advance(Duration::from_millis(600));
            stage.click_on("Button", "Save");
            rig.follow(&mut stage);
            assert_eq!(rig.network.commits(), 1, "{text}");
        }
    }
}

/// A large text waits for a pause to be judged, and what is saved is what is typed by then. The
/// clock of the window stands still between a key and what follows it.
#[test]
fn what_is_saved_of_a_large_text_is_what_is_typed_now() {
    covers!(UI: "UX-112", "FS-086");
    let rig = stocked();
    let mut stage = with_flags(&rig, 150_000);
    let asks = |stage: &mut Stage<AppView>| has(stage, "Dialog", "Save ada?");
    let commits = |rig: &Rig| rig.network.commits();

    // What was typed last is judged, though the pause is not over.
    stage.enter("\"a\": 1,");
    assert!(!is_invalid(&mut stage));
    rig.press(&mut stage, "ctrl-s");
    assert!(asks(&mut stage));
    assert!(has(&mut stage, "ListItem", "Added: a"));
    rig.press(&mut stage, "escape");

    // The last verdict was that it can be saved, which is not so any more.
    stage.enter("#");
    assert!(!is_invalid(&mut stage), "it was judged with the key");
    assert!(enabled(&mut stage, "Save…"));
    rig.press(&mut stage, "ctrl-s");
    assert!(!asks(&mut stage));
    assert!(is_invalid(&mut stage), "nothing says why it is not saved");
    assert!(!enabled(&mut stage, "Save…"));
    stage.press("backspace");
    assert!(enabled(&mut stage, "Save…"));
    stage.enter("#");
    stage.click_on("Button", "Save…");
    rig.follow(&mut stage);
    assert!(!asks(&mut stage) && is_invalid(&mut stage));

    // The last verdict was that it cannot be, and it can.
    let node = stage.node("MultilineTextInput", TEXT);
    let [left, top, ..] = node.bounds.expect("it is drawn");
    stage.click_at((left + 20.0, top + 12.0));
    stage.press("end");
    stage.press("backspace");
    stage.press("backspace");
    stage.press("backspace");
    stage.enter("2,");
    rig.press(&mut stage, "ctrl-s");
    assert!(asks(&mut stage));
    assert_eq!(commits(&rig), 0);
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(commits(&rig), 1);
    let sent = held(&rig, "users/ada").expect("it is there");
    assert_eq!(sent["a"], json!({"integerValue": "2"}));
}

#[test]
fn a_large_text_is_judged_after_a_pause_and_a_small_one_with_every_key() {
    covers!(UI: "UX-112", "UX-365");
    let rig = stocked();
    let mut stage = with_flags(&rig, 150_000);
    let half = CHECK_PAUSE.checked_div(2).expect("two is not zero");
    stage.enter("#");
    stage.advance(half);
    stage.enter("#");
    stage.advance(half);
    assert!(!is_invalid(&mut stage), "each key begins the pause again");
    // It is not saved all the same, and is not left without a question.
    rig.click(&mut stage, "Button", "Discard…");
    assert!(has(&mut stage, "AlertDialog", "Discard your changes?"));
    rig.press(&mut stage, "escape");
    stage.advance(CHECK_PAUSE);
    assert!(is_invalid(&mut stage));

    let rig = stocked();
    let mut stage = with_flags(&rig, 10);
    stage.enter("#");
    assert!(is_invalid(&mut stage));

    // A text of a quarter of a mebibyte is a large one: checking it takes most of a key's time.
    for (size, at_once) in [(240 * 1_024, true), (260 * 1_024, false)] {
        paste(&mut stage, &in_one_line(size));
        stage.advance(CHECK_PAUSE);
        assert!(!is_invalid(&mut stage));
        stage.enter("#");
        assert_eq!(is_invalid(&mut stage), at_once, "{size}");
    }
}

/// The size that a warning names is that of the text that was judged last. While another one waits
/// to be judged, it says so.
#[test]
fn the_size_of_a_text_that_was_typed_since_is_said_to_be_from_before() {
    covers!(UI: "FS-029", "UX-112");
    let rig = stocked();
    let text = "x".repeat(950_000);
    let mut stage = with_fields(&rig, json!({"text": {"stringValue": text}}));
    let before = "Before what was typed last: The document has about";
    let close = "close to the 1,048,576 that a document of this database may have";
    assert_says(&mut stage, close);
    assert!(!says(&mut stage, before));
    stage.enter("\"a\": 1,");
    assert_says(&mut stage, before);
    assert_says(&mut stage, close);
    stage.advance(CHECK_PAUSE);
    assert_says(&mut stage, close);
    assert!(!says(&mut stage, before));
}

/// So do the numbers of what is added, changed and removed.
#[test]
fn the_changes_of_a_text_that_was_typed_since_are_said_to_be_from_before() {
    covers!(UI: "UX-112", "FS-086");
    let rig = stocked();
    let mut stage = with_flags(&rig, 150_000);
    let bar = |stage: &mut Stage<AppView>, said: &str| {
        let tree = stage.tree();
        tree.all("Label").any(|label| label.name == said)
    };
    stage.enter("\"a\": 1,");
    assert!(bar(&mut stage, "Not saved"), "nothing is known of it yet");
    stage.advance(CHECK_PAUSE);
    assert!(bar(&mut stage, "1 added"));
    stage.enter("\"b\": 1,");
    assert!(bar(&mut stage, "Before what was typed last: 1 added"));
    assert!(!bar(&mut stage, "1 added"));
    stage.advance(CHECK_PAUSE);
    assert!(bar(&mut stage, "2 added"));
}

/// The caret stays in view wherever a key takes it, in a window that is 1,600 points high.
#[test]
fn the_caret_is_brought_into_view_at_either_end() {
    covers!(UI: "UX-112");
    let rig = stocked();
    let mut stage = with_flags(&rig, 200);
    for wrapped in [false, true] {
        if wrapped {
            rig.click(&mut stage, "Button", "Wrap lines");
            let node = stage.node("MultilineTextInput", TEXT);
            let [left, top, ..] = node.bounds.expect("it is drawn");
            stage.click_at((left + 20.0, top.max(200.0) + 12.0));
        }
        let top = |stage: &mut Stage<AppView>| {
            let node = stage.node("MultilineTextInput", TEXT);
            node.bounds.expect("it is drawn")
        };
        stage.press("ctrl-home");
        let [_, first, ..] = top(&mut stage);
        stage.press("ctrl-end");
        stage.settle();
        let [_, above, _, below] = top(&mut stage);
        assert!(
            above < first - 1_000.0 && below < 1_600.0,
            "{above} {below}"
        );
        stage.press("ctrl-home");
        stage.settle();
        let [_, back, ..] = top(&mut stage);
        assert!((back - first).abs() < 1.0, "{back} {first}");
    }
}

/// What is said of the value at the caret takes one line, however many the line of the text has.
#[test]
fn the_hint_of_the_caret_takes_the_same_room_wherever_it_is() {
    covers!(UI: "FS-220");
    let rig = stocked();
    let mut stage = typing(&rig);
    let of = |name: usize| format!("{{\"$reference\": \"teams/number-{name}\"}}");
    let many: Vec<String> = (0..300).map(of).collect();
    let long = format!("{{\"$reference\": \"teams/{}\"}}", "long ".repeat(200));
    let text = format!(
        "{{\n\"n\": 1,\n\"r\": [{}],\n\"l\": {long}\n}}",
        many.join(", ")
    );
    // Pasted, because every typed character is a frame of its own.
    let node = stage.node("MultilineTextInput", TEXT);
    stage.click(&node);
    stage.press("secondary-a");
    stage.set_clipboard(&text);
    stage.press("secondary-v");
    rig.settle(&mut stage);
    let place = |stage: &mut Stage<AppView>| {
        let node = stage.node("MultilineTextInput", TEXT);
        node.bounds.expect("it is drawn")[1]
    };
    let seen = |stage: &mut Stage<AppView>, name: usize| {
        let said =
            format!("In the line of the caret: database (default), path teams/number-{name}");
        let node = stage.node("Label", &said);
        let [_, top, _, bottom] = node.bounds.expect("it is drawn");
        assert!(bottom - top < 40.0, "{node:?}");
    };
    // At the end of the text, where nothing is said.
    let top = place(&mut stage);
    stage.press("ctrl-home");
    assert_eq!(place(&mut stage), top);
    stage.press("down");
    stage.press("down");
    seen(&mut stage, 0);
    assert_eq!(place(&mut stage), top);
    // To the end of the first value, and into the second.
    let first = format!("\"r\": [{}", of(0)).len();
    for _ in 0..first {
        stage.press("right");
    }
    seen(&mut stage, 0);
    stage.press("right");
    seen(&mut stage, 1);
    stage.press("end");
    seen(&mut stage, 299);
    assert_eq!(place(&mut stage), top);
    // One that is longer than the room for it is cut.
    stage.press("down");
    stage.press("end");
    let tree = stage.tree();
    let cut = tree.starting(
        "Label",
        "In the line of the caret: database (default), path teams/long",
    );
    let [_, above, _, below] = cut.bounds.expect("it is drawn");
    assert!(below - above < 40.0, "{cut:?}");
    assert_eq!(place(&mut stage), top);
}

/// In a narrow window what is said is cut as well: the text of it is one line high and inside its
/// room, and the text below does not move.
#[test]
fn a_long_hint_is_cut_in_a_narrow_window() {
    covers!(UI: "FS-220");
    let rig = stocked();
    let mut stage = in_its_tab(&rig);
    rig.click(&mut stage, "RadioButton", "JSON");
    let hint = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let said = tree.starting("Label", "In the line of the caret: ");
        said.bounds.expect("it is drawn")
    };
    let of = |id: &str| format!("{{\n\"r\": {{\"$reference\": \"teams/{id}\"}}}}");
    for wide in [360.0, 1_280.0] {
        rig.adapt(&mut stage, window(wide, 900.0));
        let mut seen = Vec::new();
        for id in ["a", &"long ".repeat(200)] {
            paste(&mut stage, &of(id));
            rig.settle(&mut stage);
            let [left, above, right, below] = hint(&mut stage);
            let text = stage.node("MultilineTextInput", TEXT).bounds;
            let [_, top, ..] = text.expect("it is drawn");
            assert!(left >= 0.0 && right <= wide, "{left} {right}");
            assert!(below <= top, "{below} {top}");
            seen.push([above, below, top]);
        }
        let [short, long] = seen.as_slice() else {
            panic!("{seen:?}");
        };
        assert_eq!(short, long, "{wide}");
    }
}

/// A document of 150,000 booleans, whose text is above a mebibyte while it is well within the
/// limits of a document, is written in as any other.
#[test]
fn a_document_that_opens_takes_typing_formatting_and_snippets_up_to_the_same_limit() {
    covers!(UI: "UX-112", "UX-216", "FS-220");
    let rig = stocked();
    let flags = vec![json!({"booleanValue": true}); 150_000];
    let fields = json!({"flags": {"arrayValue": {"values": flags}}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/ada", fields));
    let mut stage = typing(&rig);
    let before = holds(&mut stage).len();
    assert!(before > 1_048_576, "{before}");
    // Behind the first brace, where the text begins.
    let node = stage.node("MultilineTextInput", TEXT);
    let [left, top, ..] = node.bounds.expect("it is drawn");
    stage.click_at((left + 20.0, top + 12.0));
    stage.press("ctrl-home");
    stage.press("right");
    stage.enter("\"a\": 1,");
    rig.settle(&mut stage);
    assert_eq!(holds(&mut stage).len().checked_sub(before), Some(7));
    assert!(!says(&mut stage, "would be larger"));
    rig.click(&mut stage, "Button", "Format");
    assert!(holds(&mut stage).starts_with("{\n  \"a\": 1,\n"));
    stage.press("ctrl-home");
    stage.press("right");
    stage.enter("\"at\": ,");
    stage.press("left");
    rig.click(&mut stage, "ComboBox", "Insert a typed value");
    rig.click(&mut stage, "ListBoxOption", "$timestamp");
    assert!(holds(&mut stage).starts_with("{\"at\": {\"$timestamp\""));
    assert!(!says(&mut stage, "It cannot be saved"));
}

/// How far the row of the caret is from the upper and the lower edge of what is seen of the text.
/// The caret is in the last row but `below`, each of which is `row` high.
fn room(stage: &mut Stage<AppView>, below: f32, row: f32) -> (f32, f32) {
    let [.., end] = stage
        .node("MultilineTextInput", TEXT)
        .bounds
        .expect("it is drawn");
    let [_, top, _, bottom] = stage
        .node("ScrollBar", "Fields")
        .bounds
        .expect("the text is longer than the window");
    let to = end - below * row;
    (to - row - top, bottom - to)
}

const LINES: usize = 600;
/// How many rows are below the caret.
const BELOW: usize = 40;

/// A long text in the tab of a document, with the caret near its end and at the lower edge of what
/// is seen, and how high a row is at 100% and at 125%.
fn long_text(rig: &Rig, wraps: bool) -> (Stage<AppView>, f32, f32) {
    let mut stage = in_its_tab(rig);
    rig.click(&mut stage, "RadioButton", "JSON");
    let line = |at: usize| {
        // Those after the caret take one row in any case.
        let long = if at < LINES - BELOW - 40 { at % 60 } else { 1 };
        format!("\"k{at}\": \"{}\"", "word ".repeat(long))
    };
    let lines: Vec<String> = (1..LINES - 1).map(line).collect();
    let text = format!("{{\n{}\n}}", lines.join(",\n"));
    rig.adapt(&mut stage, window(1_280.0, 800.0));
    paste(&mut stage, &["1"; LINES].join("\n"));
    rig.settle(&mut stage);
    let row = height(&mut stage) / LINES as f32;
    rig.set("appearance.scale_percent", 125);
    rig.settle(&mut stage);
    let larger = height(&mut stage) / LINES as f32;
    rig.set("appearance.scale_percent", 100);
    rig.settle(&mut stage);
    // The next text is put in at a click into the first row.
    rig.press(&mut stage, "ctrl-home");
    if wraps {
        rig.click(&mut stage, "Button", "Wrap lines");
    }
    paste(&mut stage, &text);
    rig.settle(&mut stage);
    rig.press(&mut stage, "ctrl-end");
    for _ in 0..BELOW + 35 {
        stage.press("up");
    }
    for _ in 0..35 {
        stage.press("down");
    }
    sees(&mut stage, "at first", row);
    (stage, row, larger)
}

fn height(stage: &mut Stage<AppView>) -> f32 {
    stage.node("MultilineTextInput", TEXT).height()
}

#[track_caller]
fn sees(stage: &mut Stage<AppView>, what: &str, row: f32) {
    let (over, under) = room(stage, BELOW as f32, row);
    assert!(over > -2.0 && under > -2.0, "{what}: {over} {under}");
}

/// The caret is seen on whatever moves the rows of a long text: the interface scale, the room for
/// long lines that are wrapped, and the height of the window.
#[test]
fn the_caret_of_a_long_text_is_seen_when_the_layout_changes() {
    covers!(UI: "UX-216", "UX-085");
    for wraps in [false, true] {
        let rig = stocked();
        let (mut stage, row, larger) = long_text(&rig, wraps);
        let was = height(&mut stage);
        for what in ["no side bar", "the side bar"] {
            // What is shown beside the tabs is kept, which no button of the test asked for.
            rig.by_a_dialog("settings.set");
            rig.press(&mut stage, "ctrl-b");
            sees(&mut stage, what, row);
            let same = (height(&mut stage) - was).abs() < 1.0;
            assert_eq!(same, !wraps || what == "the side bar", "{what}");
        }
        rig.adapt(&mut stage, window(1_280.0, 600.0));
        rig.settle(&mut stage);
        sees(&mut stage, "a lower window", row);
        rig.adapt(&mut stage, window(1_280.0, 800.0));
        rig.settle(&mut stage);
        rig.set("appearance.scale_percent", 125);
        rig.settle(&mut stage);
        sees(&mut stage, "125%", larger);
        rig.set("appearance.scale_percent", 100);
        rig.settle(&mut stage);
        sees(&mut stage, "100%", row);
    }
}

/// Presses "Wrap lines" with the pointer or with the keyboard, which then has the focus.
fn wrap_lines(rig: &Rig, stage: &mut Stage<AppView>, by_key: bool) {
    let focused = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.focused().map(|node| node.name.clone())
    };
    if by_key {
        for _ in 0..10 {
            if focused(stage).as_deref() == Some("Wrap lines") {
                break;
            }
            stage.press("shift-tab");
        }
        assert_eq!(focused(stage).as_deref(), Some("Wrap lines"));
        rig.press(stage, "space");
    } else {
        rig.click(stage, "Button", "Wrap lines");
    }
    assert_eq!(focused(stage).as_deref(), Some("Wrap lines"));
}

/// The button takes the focus and keeps it. The caret is seen after it as before it, and a text
/// that is scrolled away from its caret stays there.
#[test]
fn wrapping_long_lines_leaves_the_caret_in_view() {
    covers!(UI: "UX-216", "UX-085", "UX-121");
    for by_key in [false, true] {
        let rig = stocked();
        let (mut stage, row, _) = long_text(&rig, false);
        let low = height(&mut stage);
        for what in ["wrapped", "not wrapped"] {
            wrap_lines(&rig, &mut stage, by_key);
            sees(&mut stage, what, row);
            let higher = height(&mut stage) - low;
            assert_eq!(higher > 1_000.0, what == "wrapped", "{higher}");
        }
        // The editor has the focus again, and is scrolled far from the caret.
        rig.press(&mut stage, "tab");
        for _ in 0..10 {
            if stage.tree().focused().is_some_and(|node| node.name == TEXT) {
                break;
            }
            stage.press("tab");
        }
        rig.press(&mut stage, "right");
        sees(&mut stage, "the next key", row);
        stage.scroll((700.0, 500.0), (0.0, 5_000.0));
        rig.settle(&mut stage);
        let top = |stage: &mut Stage<AppView>| {
            let node = stage.node("MultilineTextInput", TEXT);
            node.bounds.expect("it is drawn")[1]
        };
        let before = top(&mut stage);
        for what in ["wrapped", "not wrapped"] {
            wrap_lines(&rig, &mut stage, by_key);
            let after = top(&mut stage);
            assert!((after - before).abs() < 2.0, "{what}: {before} {after}");
        }
    }
}

/// How far the text is scrolled down, seen from the area that it is in.
fn scrolled(stage: &mut Stage<AppView>) -> f32 {
    let mut top = |role, name| {
        let node = stage.node(role, name);
        node.bounds.expect("it is drawn")[1]
    };
    top("ScrollBar", "Fields") - top("MultilineTextInput", TEXT)
}

/// The palette takes the focus and gives it back. The caret is seen after it if it was before,
/// whatever changed meanwhile, and a text that is scrolled away stays there.
#[test]
fn the_palette_leaves_a_long_text_where_it_is() {
    covers!(UI: "UX-216", "UX-085", "UX-121");
    let rig = stocked();
    let (mut stage, row, larger) = long_text(&rig, false);
    for (percent, row) in [(125, larger), (100, row)] {
        rig.press(&mut stage, "secondary-k");
        rig.set("appearance.scale_percent", percent);
        rig.settle(&mut stage);
        sees(&mut stage, "under the palette", row);
        rig.press(&mut stage, "escape");
        assert!(stage.tree().focused().is_some_and(|node| node.name == TEXT));
        sees(&mut stage, "after the palette", row);
    }
    stage.wheel((700.0, 500.0), (0.0, 5_000.0));
    rig.settle(&mut stage);
    let before = scrolled(&mut stage);
    rig.press(&mut stage, "secondary-k");
    rig.press(&mut stage, "escape");
    assert!(stage.tree().focused().is_some_and(|node| node.name == TEXT));
    let after = scrolled(&mut stage);
    assert!((after - before).abs() < 2.0, "{before} {after}");
}

/// A window that is narrower than the narrowest layout scrolls as a whole, and what is in it stays
/// as it was.
#[test]
fn a_long_text_stays_where_it_is_when_the_window_scrolls_as_a_whole() {
    covers!(UI: "UX-216", "UX-085", "UX-042");
    let rig = stocked();
    let (mut stage, ..) = long_text(&rig, false);
    rig.set("appearance.scale_percent", 200);
    rig.adapt(&mut stage, window(740.0, 800.0));
    rig.settle(&mut stage);
    stage.wheel((370.0, 600.0), (0.0, 5_000.0));
    rig.settle(&mut stage);
    let before = scrolled(&mut stage);
    for width in [700.0, 740.0] {
        rig.adapt(&mut stage, window(width, 800.0));
        rig.settle(&mut stage);
        let scrolls = stage.tree().find("ScrollBar", "Window, across").is_some();
        assert_eq!(scrolls, width < 720.0, "{width}");
        let after = scrolled(&mut stage);
        assert!((after - before).abs() < 2.0, "{width}: {before} {after}");
    }
}
