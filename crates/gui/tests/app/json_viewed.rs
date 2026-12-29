//! The JSON of what is loaded, which is for reading: how it folds, is copied and searched, and what
//! it says of its types (UX-111, FS-027).

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::{Value, json};

use crate::finding::{current, find, position};
use crate::firestore::{DEFAULT, collection, stocked};
use crate::pictures::{first, pictures};
use crate::rig::{Rig, window};
use crate::say::assert_says;

/// The JSON of a collection of one document, all of it in view.
fn json_of(fields: &Value) -> (Rig, Stage<AppView>) {
    let rig = stocked();
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "alone/one", fields.clone()));
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "alone");
    rig.click(&mut stage, "RadioButton", "JSON");
    (rig, stage)
}

fn order() -> Value {
    json!({
        "address": {"mapValue": {"fields": {
            "city": {"stringValue": "London"}, "zip": {"stringValue": "N1"}}}},
        "count": {"integerValue": "3"},
        "placed": {"timestampValue": "2024-05-01T12:34:56Z"},
        "tags": {"arrayValue": {"values": [{"stringValue": "new"}, {"stringValue": "paid"}]}},
    })
}

/// The lines in view, in their order.
fn lines(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let mut all: Vec<_> = tree.all("GridCell").collect();
    all.sort_by(|a, b| a.middle().1.total_cmp(&b.middle().1));
    all.iter().map(|line| line.name.trim().to_owned()).collect()
}

fn trimmed(text: &str) -> Vec<String> {
    text.lines().map(|line| line.trim().to_owned()).collect()
}

#[test]
fn the_json_is_for_reading_and_its_regions_fold_with_the_pointer_and_the_keys() {
    covers!(UI: "UX-111", "UX-123");
    let (rig, mut stage) = json_of(&order());
    assert_says(
        &mut stage,
        "Read-only. Typed JSON keeps the type of every value.",
    );
    assert_eq!(stage.tree().all("MultilineTextInput").count(), 0);
    let all = lines(&mut stage);
    let address = all
        .iter()
        .position(|line| line.starts_with("\"address\""))
        .unwrap();
    rig.click(&mut stage, "Button", "Fold all");
    let folded = lines(&mut stage);
    assert!(folded.len() < 3, "{folded:?}");
    rig.click(&mut stage, "Button", "Unfold all");
    assert_eq!(lines(&mut stage), all);

    // Left folds the region of the line, and Right opens it.
    let first = stage.tree().starting("GridCell", &all[0]);
    stage.click(&first);
    rig.press(&mut stage, "secondary-home");
    for _ in 0..address {
        rig.press(&mut stage, "down");
    }
    rig.press(&mut stage, "left");
    let folded = lines(&mut stage);
    // Its two fields and the bracket that ends it.
    assert_eq!(folded.len().saturating_add(3), all.len(), "{folded:?}");
    assert!(!folded.iter().any(|line| line.contains("London")));
    rig.press(&mut stage, "right");
    assert_eq!(lines(&mut stage), all);
    rig.press(&mut stage, "secondary-end");
    let focused = stage.tree().focused().unwrap().name.trim().to_owned();
    assert_eq!(Some(&focused), all.last());
}

#[test]
fn all_of_the_json_is_copied_as_it_is_shown() {
    covers!(UI: "UX-111", "FS-027");
    let (rig, mut stage) = json_of(&order());
    rig.click(&mut stage, "Button", "Copy all");
    let typed = stage.clipboard().unwrap();
    assert_eq!(trimmed(&typed), lines(&mut stage));
    let read: Value = serde_json::from_str(&typed).unwrap();
    let written = json!({"one": {
        "address": {"city": "London", "zip": "N1"},
        "count": 3,
        "placed": {"$timestamp": "2024-05-01T12:34:56.000000Z"},
        "tags": ["new", "paid"],
    }});
    assert_eq!(read, written);
    // What is folded is copied too.
    rig.click(&mut stage, "Button", "Fold all");
    stage.set_clipboard("nothing");
    rig.click(&mut stage, "Button", "Copy all");
    assert_eq!(stage.clipboard().unwrap(), typed);
    rig.click(&mut stage, "Button", "Unfold all");

    rig.click(&mut stage, "RadioButton", "Plain");
    assert_says(
        &mut stage,
        "Read-only. Plain JSON loses the types of values.",
    );
    rig.click(&mut stage, "Button", "Copy all");
    let plain = stage.clipboard().unwrap();
    assert_eq!(trimmed(&plain), lines(&mut stage));
    let mut without = written;
    without["one"]["placed"] = json!("2024-05-01T12:34:56.000000Z");
    let read: Value = serde_json::from_str(&plain).unwrap();
    assert_eq!(read, without);
    pictures(&rig, &mut stage, "json-plain", true);
}

/// Two documents, of which each is under the limit.
#[test]
fn a_json_above_a_mebibyte_is_not_folded_but_still_copied_and_searched() {
    covers!(UI: "UX-111");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for id in ["a", "b"] {
            let text = |at: usize| json!({"stringValue": format!("{at} {}", "x".repeat(1_000))});
            let fields: serde_json::Map<String, Value> = (0..600)
                .map(|at| (format!("field{at:03}"), text(at)))
                .collect();
            firestore.put(DEFAULT, &format!("large/{id}"), Value::Object(fields));
        }
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "large");
    rig.click(&mut stage, "RadioButton", "JSON");
    assert_says(
        &mut stage,
        "Read-only. The text is above 1 MiB, so it is drawn without colors and folding.",
    );
    for button in ["Fold all", "Unfold all"] {
        let button = stage.node("Button", button);
        assert!(button.disabled, "{button}");
        assert_eq!(button.description, "The text is too large to fold.");
    }
    rig.click(&mut stage, "Button", "Copy all");
    let copied: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    let text = copied.to_string();
    assert!(text.contains("\"599 xxx") && text.len() > 1 << 20);
    find(&rig, &mut stage, "field599");
    // It is searched between frames.
    for _ in 0..50 {
        stage.advance(Duration::from_millis(2));
    }
    assert_eq!(position(&mut stage), "1 of 2");
    assert!(current(&mut stage, "GridCell")[0].contains("field599"));
}
