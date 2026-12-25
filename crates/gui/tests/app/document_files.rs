//! A document saved to a file and loaded from one, and bytes that come from a file: nothing
//! typed is replaced without a question, and nothing is sent by a file alone.

use firecraft_gui::app::AppView;
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::editing::{beside, editing, types};
use crate::firestore::{DEFAULT, menu_of, stocked};
use crate::inspecting::drawn;
use crate::pictures::pictures;
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};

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
