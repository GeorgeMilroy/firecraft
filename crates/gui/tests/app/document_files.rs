//! A document saved to a file and loaded from one, and bytes that come from a file: nothing
//! typed is replaced without a question, and nothing is sent by a file alone.

use firecraft_gui::app::AppView;
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::editing::{beside, editing, types};
use crate::firestore::{DEFAULT, collection, menu_of, stocked};
use crate::inspecting::drawn;
use crate::menus::unfolded;
use crate::pictures::pictures;
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::several::{asks_where, confirm, peopled, result};

const FILES: &str = "Save to a file or load from one";
const LOAD: &str = "Load the document from a file…";

fn file(name: &str) -> FakeFileSource {
    let text = json!({
        "firecraft": "export",
        "formatVersion": 1,
        "service": "firestore",
        "documents": [{
            "path": "users/someone",
            "updateTime": "2025-01-02T03:04:05Z",
            "data": {"name": name},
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
