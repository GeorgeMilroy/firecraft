//! A document saved to a file and loaded from one, and bytes that come from a file: nothing
//! typed is replaced without a question, and nothing is sent by a file alone.

use firecraft_gui::app::AppView;
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::editing::{beside, editing, types};
use crate::firestore::{DEFAULT, collection, menu_of, stocked};
use crate::inspecting::drawn;
use crate::menus::unfolded;
use crate::pictures::pictures;
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::several::{asks_where, confirm, peopled, result};
use crate::typed_json::{paste, typing};

const FILES: &str = "Save to a file or load from one";
const LOAD: &str = "Load the document from a file…";

fn file(name: &str) -> FakeFileSource {
    file_of(&json!({"name": name}))
}

fn file_of(data: &Value) -> FakeFileSource {
    let text = json!({
        "firecraft": "export",
        "formatVersion": 1,
        "service": "firestore",
        "documents": [{
            "path": "users/someone",
            "updateTime": "2025-01-02T03:04:05Z",
            "data": data,
        }],
    });
    FakeFileSource::new("mine.json", text.to_string().into_bytes())
}

fn load(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    rig.picker.choose_files(vec![file(name)]);
    rig.click(stage, "Button", FILES);
    rig.click(stage, "MenuItem", LOAD);
}

#[test]
fn a_document_is_saved_to_a_file_from_the_menus_and_from_its_editor() {
    covers!(UI: "FS-221");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let sent = rig.network.ever_sent().len();
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Save the document to a file…");
    let saved = String::from_utf8(contents.get().expect("a file was written")).unwrap();
    assert!(saved.contains("\"path\": \"users/ada\""), "{saved}");
    assert_eq!(rig.network.ever_sent().len(), sent, "nothing is read again");

    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "name", "Value", "Typed");
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    rig.click(&mut stage, "Button", FILES);
    rig.click(&mut stage, "MenuItem", "Save what is typed to a file…");
    let saved = String::from_utf8(contents.get().expect("a file was written")).unwrap();
    assert!(saved.contains("\"name\": \"Typed\""), "{saved}");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_file_is_loaded_into_the_editor_and_says_what_of_it_is_not_used() {
    covers!(UI: "FS-221");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    load(&rig, &mut stage, "Loaded");
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    assert!(
        text.value.contains("\"name\": \"Loaded\""),
        "{}",
        text.value
    );
    assert_says(&mut stage, "Loaded from mine.json.");
    assert_says(&mut stage, "The file is of users/someone.");
    assert_says(&mut stage, "Last changed ");
    assert_eq!(rig.network.commits(), 0);
    drawn(&rig, &mut stage, "document-loaded");
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));

    // What was loaded is lost to another file only after a question.
    load(&rig, &mut stage, "Another");
    let asks = "Replace what is typed in ada?";
    assert!(has(&mut stage, "Dialog", asks));
    pictures(&rig, &mut stage, "document-replaced", true);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Keep what is typed");
    assert!(!has(&mut stage, "Dialog", asks));
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    assert!(text.value.contains("Loaded"));

    // It is saved as everything that is typed is: after what it changes was shown.
    rig.click(&mut stage, "Button", "Save…");
    assert!(has(&mut stage, "Dialog", "Save ada?"));
    assert_eq!(rig.network.commits(), 0);
}

/// How many points of the text in view are drawn in another color than its ground.
fn ink(stage: &mut Stage<AppView>) -> usize {
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    let [left, top, right, bottom] = text.bounds.expect("it is drawn");
    let picture = stage.picture();
    let inside = |place: u32, from: f32, to: f32| {
        let place = place as f32;
        place > from + 12.0 && place < to - 12.0
    };
    // Below the bar of the editor, which stands over the text that is scrolled.
    let above = stage.node("Toolbar", "Typed JSON").bounds;
    let top = top.max(above.expect("it is drawn")[3]);
    // And above the foot of the window, below which a long text goes on.
    let bottom = bottom.min(1_500.0);
    let points = picture.enumerate_pixels();
    let points = points.filter(|(x, y, _)| inside(*x, left, right) && inside(*y, top, bottom));
    let mut colors = std::collections::HashMap::<_, usize>::new();
    for (.., color) in points {
        let count = colors.entry(*color).or_default();
        *count = count.saturating_add(1);
    }
    let all: usize = colors.values().sum();
    all.saturating_sub(colors.values().copied().max().unwrap_or_default())
}

/// The editor with `text`, scrolled to its end.
fn at_the_end_of(rig: &Rig, text: &str) -> Stage<AppView> {
    let mut stage = typing(rig);
    to_the_end_of(rig, &mut stage, text);
    stage
}

/// Puts `text` in the place of the one in the editor, and scrolls to its end.
fn to_the_end_of(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    paste(stage, text);
    rig.settle(stage);
    stage.press("ctrl-end");
    rig.settle(stage);
}

/// A text that is scrolled across, and one that is scrolled down.
fn scrolled_texts() -> [String; 2] {
    let lines: Vec<String> = (0..600).map(|number| format!("  {number}")).collect();
    [
        format!("{{\"s\":\"{}\"}}", "word ".repeat(2_000)),
        format!("{{\"numbers\": [\n{}\n]}}", lines.join(",\n")),
    ]
}

/// Wherever the text that was there was scrolled to, a file is shown from its beginning, as in an
/// editor that was not scrolled.
#[test]
fn a_file_is_shown_from_its_beginning_wherever_the_text_before_it_was_scrolled_to() {
    covers!(UI: "FS-221");
    let numbers: Vec<usize> = (0..600).collect();
    for data in [
        json!({"name": "x".repeat(33_000)}),
        json!({"others": numbers}),
        json!({"a": "word ".repeat(1_000), "others": numbers}),
        json!({"name": "short"}),
    ] {
        // One editor for each file: what is wanted is read before anything in it was scrolled.
        let rig = stocked();
        let mut stage = typing(&rig);
        let mut of = |before: &str| {
            to_the_end_of(&rig, &mut stage, before);
            rig.picker.choose_files(vec![file_of(&data)]);
            rig.click(&mut stage, "Button", FILES);
            rig.click(&mut stage, "MenuItem", LOAD);
            rig.click(&mut stage, "Button", "Replace it");
            ink(&mut stage)
        };
        let wanted = of("{}");
        assert!(wanted > 200, "{wanted}");
        for before in scrolled_texts() {
            let ink = of(&before);
            assert_eq!(ink, wanted, "{:.20} after {before:.20}", data.to_string());
        }
    }
}

/// The palette gives the focus back to the text, whose caret is at its beginning then.
#[test]
fn a_file_that_the_palette_loads_is_shown_from_its_beginning() {
    covers!(UI: "FS-221");
    let numbers: Vec<usize> = (0..600).collect();
    let rig = stocked();
    let [_, before] = scrolled_texts();
    let mut stage = at_the_end_of(&rig, &before);
    // How far the text begins below the bar of the editor, which stands over it.
    let below = |stage: &mut Stage<AppView>| {
        let bar = stage.node("Toolbar", "Typed JSON").bounds;
        top(stage) - bar.expect("it is drawn")[3]
    };
    assert!(below(&mut stage) < -1_000.0);
    rig.picker
        .choose_files(vec![file_of(&json!({"others": numbers}))]);
    rig.press(&mut stage, "ctrl-k");
    stage.enter("load the document ada from a file");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Replace it");
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    assert!(text.value.contains("others"), "{:.80}", text.value);
    assert!(below(&mut stage) >= 0.0);
    // What is typed goes there as well.
    stage.enter(" ");
    rig.settle(&mut stage);
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    assert!(text.value.starts_with(" {"), "{:.80}", text.value);
}

/// How far down the text begins that is scrolled up.
fn top(stage: &mut Stage<AppView>) -> f32 {
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    text.bounds.expect("it is drawn")[1]
}

/// Turns the wheel over the text, by how much it goes down.
fn wheel(rig: &Rig, stage: &mut Stage<AppView>, down: f32) {
    stage.point_at((1_100.0, 900.0));
    stage.wheel((1_100.0, 900.0), (0.0, down));
    rig.settle(stage);
}

/// A text stays where the user scrolls it to, wherever in its line the caret stands and however
/// far it is scrolled.
#[test]
fn a_text_is_scrolled_away_from_a_caret_at_any_place() {
    covers!(UI: "UX-216");
    let rig = stocked();
    let [_, text] = scrolled_texts();
    let mut stage = at_the_end_of(&rig, &text);
    for keys in ["", "left", "up up home", "up up end", "up up end left"] {
        for by in [100.0, 333.3, 1_000.0, 4_000.7] {
            stage.press("ctrl-end");
            for key in keys.split_whitespace() {
                stage.press(key);
            }
            rig.settle(&mut stage);
            let before = top(&mut stage);
            wheel(&rig, &mut stage, by);
            let moved = top(&mut stage) - before;
            assert!((moved - by).abs() < 1.0, "{moved} of {by} after {keys:?}");
        }
    }
}

/// What is done at a caret that is out of view is seen, also where the caret stays at its place.
#[test]
fn a_caret_comes_back_into_view_with_whatever_is_done_at_it() {
    covers!(UI: "UX-216");
    let rig = stocked();
    let [_, text] = scrolled_texts();
    // With a space at its beginning, which can be taken out without a word about it.
    let mut stage = at_the_end_of(&rig, &format!(" {text}"));
    // Nothing is after the end, which is as far as the text can be scrolled.
    let last = top(&mut stage);
    wheel(&rig, &mut stage, 2_000.0);
    rig.press(&mut stage, "delete");
    assert!((top(&mut stage) - last).abs() < 30.0, "delete at the end");
    stage.press("ctrl-home");
    rig.settle(&mut stage);
    let first = top(&mut stage);
    for key in ["ctrl-home", "home", "left", "delete", "ctrl-z", "ctrl-y"] {
        wheel(&rig, &mut stage, -2_000.0);
        assert!(top(&mut stage) < first - 1_000.0, "before {key}");
        rig.press(&mut stage, key);
        assert!((top(&mut stage) - first).abs() < 30.0, "{key}");
    }
}

/// The lines below a long one are in view too when the user scrolls down from its end.
#[test]
fn the_lines_below_a_long_one_are_seen_from_its_end() {
    covers!(UI: "UX-216");
    let rig = stocked();
    let [across, down] = scrolled_texts();
    let mut stage = at_the_end_of(&rig, &format!("{across}\n{down}"));
    stage.press("ctrl-home");
    stage.press("end");
    rig.settle(&mut stage);
    let before = top(&mut stage);
    wheel(&rig, &mut stage, -2_000.0);
    assert!(top(&mut stage) < before - 1_000.0);
    let ink = ink(&mut stage);
    assert!(ink > 200, "{ink}");
}

/// A caret that the user scrolled away from comes back into view with the key that moves it, also
/// within its row.
#[test]
fn a_caret_that_is_moved_along_its_row_comes_back_into_view() {
    covers!(UI: "UX-216");
    let rig = stocked();
    let [_, down] = scrolled_texts();
    let mut stage = at_the_end_of(&rig, &down);
    stage.press("ctrl-home");
    stage.press("end");
    rig.settle(&mut stage);
    let before = top(&mut stage);
    for key in ["left", "right"] {
        wheel(&rig, &mut stage, -2_000.0);
        assert!(top(&mut stage) < before - 1_000.0);
        rig.press(&mut stage, key);
        assert!((top(&mut stage) - before).abs() < 30.0, "{key}");
    }
}

/// What a key or a button puts in the place of a text that is scrolled is in view.
#[test]
fn a_text_that_is_written_again_or_undone_is_in_view() {
    covers!(UI: "UX-216");
    for before in scrolled_texts() {
        let rig = stocked();
        let mut stage = at_the_end_of(&rig, &before);
        let seen = |stage: &mut Stage<AppView>, what: &str| {
            let ink = ink(stage);
            assert!(ink > 200, "{what} after {before:.20} shows {ink} points");
        };
        seen(&mut stage, "the text");
        rig.click(&mut stage, "Button", "Format");
        seen(&mut stage, "Format");
        rig.press(&mut stage, "ctrl-z");
        seen(&mut stage, "undo");
        rig.press(&mut stage, "ctrl-y");
        seen(&mut stage, "redo");
        rig.press(&mut stage, "ctrl-z");
        for form in ["Fields", "JSON"] {
            let tree = stage.tree();
            let forms = tree.all("RadioButton").filter(|node| node.name == form);
            let left = |node: &&Node| node.bounds.map_or(0.0, |it| it[0]);
            let form = forms.max_by(|a, b| left(a).total_cmp(&left(b)));
            stage.click(&form.expect("the editor has both").clone());
            rig.settle(&mut stage);
        }
        seen(&mut stage, "the other form and back");
    }
}

#[test]
fn a_file_that_is_no_document_is_refused_with_the_reason() {
    covers!(UI: "FS-221");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let other = FakeFileSource::new("other.json", b"{\"a\": ".to_vec());
    rig.picker.choose_files(vec![other]);
    rig.click(&mut stage, "Button", FILES);
    rig.click(&mut stage, "MenuItem", LOAD);
    assert_says(
        &mut stage,
        "other.json was not loaded, and nothing was changed.",
    );
    assert!(!has(
        &mut stage,
        "MultilineTextInput",
        "Fields as Typed JSON"
    ));
}

/// What the open menu writes when the document is saved to a file.
fn written(rig: &Rig, stage: &mut Stage<AppView>) -> String {
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    rig.click(stage, "MenuItem", "Save the document to a file…");
    String::from_utf8(contents.get().expect("a file was written")).unwrap()
}

#[test]
fn a_document_is_saved_from_every_menu_that_stands_for_it() {
    covers!(UI: "FS-221");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let sent = rig.network.ever_sent().len();
    rig.click(&mut stage, "RadioButton", "Tree");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    assert!(written(&rig, &mut stage).contains("\"path\": \"users/berto\""));
    assert_eq!(rig.network.ever_sent().len(), sent, "nothing is read again");

    // One of the navigator is not loaded: it is opened first.
    let mut stage = unfolded(&rig);
    menu_of(&rig, &mut stage, "TreeItem", "chidi");
    let entry = stage.node("MenuItem", "Save the document to a file…");
    assert!(entry.description.contains("which is one read"));
    assert!(written(&rig, &mut stage).contains("\"path\": \"users/chidi\""));
    rig.click(&mut stage, "Button", "Actions for chidi");
    assert!(written(&rig, &mut stage).contains("\"path\": \"users/chidi\""));

    // In a result of several targets it is the document of the target of its row.
    let rig = peopled();
    let mut stage = result(&rig);
    menu_of(&rig, &mut stage, "GridCell", "ada");
    let text = written(&rig, &mut stage);
    assert!(
        text.contains("Ada Local") && !text.contains("Ada Example"),
        "{text}"
    );
}

#[test]
fn a_document_that_two_targets_brought_is_saved_as_the_target_of_its_row_has_it() {
    covers!(UI: "FS-221");
    let rig = stocked();
    let put = |id: usize, text: &str| {
        let fields = json!({"text": {"stringValue": text}});
        let path = format!("many/n{id:03}");
        rig.network
            .firestore(|firestore| firestore.put(DEFAULT, &path, fields.clone()));
    };
    // One more than a page holds.
    for id in 0..51 {
        put(id, "older");
    }
    let mut stage = rig.mount(window(1_280.0, 4_000.0));
    collection(&rig, &mut stage, "many");
    rig.click(&mut stage, "Button", "Query");
    asks_where(&rig, &mut stage);
    let field = stage.node("TextInput", "Another collection");
    stage.click(&field);
    stage.enter("many");
    rig.settle(&mut stage);
    rig.click(&mut stage, "CheckBox", "Every collection with this ID");
    rig.click(&mut stage, "Button", "Add");
    confirm(&rig, &mut stage);
    let more = |stage: &mut Stage<AppView>| -> Vec<Node> {
        let tree = stage.tree();
        let all = tree.all("Button");
        let more = all.filter(|it| it.name.starts_with("Load more from"));
        more.cloned().collect()
    };
    // Others change the last document after the first target brought it.
    let first = more(&mut stage);
    assert_eq!(first.len(), 2);
    stage.click(&first[0]);
    rig.settle(&mut stage);
    put(50, "newer");
    let second = more(&mut stage);
    assert_eq!(second.len(), 1);
    stage.click(&second[0]);
    rig.settle(&mut stage);

    for (row, text) in ["older", "newer"].into_iter().enumerate() {
        let tree = stage.tree();
        let cells: Vec<_> = tree
            .all("GridCell")
            .filter(|it| it.name.ends_with("n050"))
            .collect();
        assert_eq!(cells.len(), 2);
        stage.click_with(cells[row].middle(), MouseButton::Right, Modifiers::none());
        rig.settle(&mut stage);
        let file = written(&rig, &mut stage);
        assert!(file.contains(text), "{row} {file}");
    }
}

/// The document `held` with bytes, in its editor.
fn bytes(rig: &Rig) -> Stage<AppView> {
    rig.network.firestore(|firestore| {
        let fields = json!({"photo": {"bytesValue": "Rmlj"}});
        firestore.put(DEFAULT, "users/held", fields);
    });
    editing(rig, "held")
}

#[test]
fn bytes_are_loaded_from_a_file_up_to_the_size_that_a_value_may_have() {
    covers!(UI: "FS-081");
    let rig = stocked();
    let mut stage = bytes(&rig);
    let choose = |stage: &mut Stage<AppView>, bytes: Vec<u8>| {
        let source = FakeFileSource::new("photo.bin", bytes);
        rig.picker.choose_files(vec![source]);
        rig.click(stage, "Button", "Load from a file…");
    };
    choose(&mut stage, vec![1, 2, 3, 0xff]);
    assert_eq!(stage.node("TextInput", "Value").value, "AQID/w==");
    // A cancel changes nothing.
    rig.click(&mut stage, "Button", "Load from a file…");
    assert_eq!(stage.node("TextInput", "Value").value, "AQID/w==");

    // One byte more than a value of a Standard database may have.
    let most = 1_048_487;
    choose(&mut stage, vec![7; most + 1]);
    assert_says(
        &mut stage,
        "The file is too large, and nothing was changed.",
    );
    assert_says(&mut stage, "1,048,487 bytes");
    assert_eq!(stage.node("TextInput", "Value").value, "AQID/w==");
    choose(&mut stage, vec![7; most]);
    assert!(!says(&mut stage, "The file is too large"));
    assert!(
        !has(&mut stage, "TextInput", "Value"),
        "it is not typed over"
    );
    drawn(&rig, &mut stage, "bytes-loaded");
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Remove the bytes");
    assert_eq!(stage.node("TextInput", "Value").value, "");
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_second_file_waits_until_the_first_was_chosen_and_says_so() {
    covers!(UI: "FS-221");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    let waits = "Another file is being chosen";
    rig.picker.hold();
    for (offer, other) in [
        (LOAD, "Save what is typed to a file…"),
        ("Save what is typed to a file…", LOAD),
    ] {
        rig.click(&mut stage, "Button", FILES);
        rig.click(&mut stage, "MenuItem", offer);
        rig.click(&mut stage, "Button", FILES);
        let there = stage.node("MenuItem", offer);
        assert!(
            there.disabled && there.description.contains(waits),
            "{there:?}"
        );
        // One is saved while another is looked for: they are two windows.
        let other = stage.node("MenuItem", other);
        assert_eq!(other.disabled, offer != LOAD, "{other:?}");
        rig.press(&mut stage, "escape");
    }
    rig.picker.release();
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", FILES);
    assert!(!stage.node("MenuItem", LOAD).disabled);
}

#[test]
fn bytes_that_were_typed_while_a_file_was_chosen_are_kept() {
    covers!(UI: "FS-081", "UX-365");
    let rig = stocked();
    let mut stage = bytes(&rig);
    let source = || FakeFileSource::new("photo.bin", vec![1, 2, 3, 0xff]);
    rig.picker.hold();
    rig.picker.choose_files(vec![source()]);
    rig.click(&mut stage, "Button", "Load from a file…");
    types(&rig, &mut stage, "photo", "Value", "AAAA");
    rig.picker.release();
    rig.settle(&mut stage);
    assert_eq!(stage.node("TextInput", "Value").value, "AAAA");
    assert_says(
        &mut stage,
        "The bytes were changed while the file was being chosen",
    );
    // Asked for again, it takes their place.
    rig.picker.choose_files(vec![source()]);
    rig.click(&mut stage, "Button", "Load from a file…");
    assert_eq!(stage.node("TextInput", "Value").value, "AQID/w==");
    assert!(!says(&mut stage, "The bytes were changed"));
}
