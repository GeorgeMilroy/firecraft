//! Go to path, and going to a document of a collection by its ID.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::firestore::{DEFAULT, browse, collection, ids, stocked, tabs};
use crate::pictures::{first, pictures};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::{WIDTHS, is_sound, is_walked, windows};

const NAME: &str = "Go to path";

fn is_open(stage: &mut Stage<AppView>) -> bool {
    has(stage, "Dialog", NAME)
}

fn types(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    stage.press("secondary-a");
    stage.enter(text);
    rig.settle(stage);
}

fn offered(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let all = tree.all("ListBoxOption");
    all.map(|one| format!("{}: {}", one.name, one.description))
        .collect()
}

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

/// The shop, whose root collections were listed, one of which is named as a database is.
fn listed() -> (Rig, Stage<AppView>) {
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "reports/first", json!({}));
        firestore.put("reports", "weekly/1", json!({}));
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    (rig, stage)
}

#[test]
fn pictures_of_going_to_a_path() {
    covers!(UI: "UX-046");
    let (rig, mut stage) = listed();
    rig.press(&mut stage, "secondary-p");
    types(&rig, &mut stage, "re");
    pictures(&rig, &mut stage, "going-names", true);
    types(&rig, &mut stage, "reports/weekly");
    pictures(&rig, &mut stage, "going-two-ways", true);
    types(&rig, &mut stage, "users/__ada__");
    rig.press(&mut stage, "enter");
    pictures(&rig, &mut stage, "going-refused", false);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Home");
    rig.press(&mut stage, "secondary-p");
    pictures(&rig, &mut stage, "going-connection", true);
}

#[test]
fn names_seen_before_complete_a_path_and_enter_opens_it() {
    covers!(UI: "UX-026", "FS-007");
    let (rig, mut stage) = listed();
    let before = sent(&rig);
    rig.press(&mut stage, "secondary-p");
    assert!(is_open(&mut stage));
    assert_says(&mut stage, "In (default) · Shop, live");
    types(&rig, &mut stage, "te");
    assert_eq!(offered(&mut stage), ["teams: Collection in (default)"]);
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "enter");
    assert_eq!(stage.node("TextInput", "Path").value, "teams");
    assert!(is_open(&mut stage), "taking a name opens nothing");
    assert_eq!(sent(&rig), before, "and nothing was sent");
    stage.enter("/blue");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert!(!is_open(&mut stage));
    assert!(sent(&rig) > before);
    assert!(has(&mut stage, "Heading", "blue"));
    // It opened in the tab that showed the same connection, and Back leads to what it showed.
    rig.click(&mut stage, "Button", "Back");
    assert!(has(&mut stage, "Heading", "users"));
}

#[test]
fn a_path_that_can_be_read_in_two_ways_waits_for_the_choice() {
    covers!(UI: "UX-026", "FS-007");
    let (rig, mut stage) = listed();
    rig.press(&mut stage, "secondary-p");
    let before = sent(&rig);
    types(&rig, &mut stage, "reports/weekly");
    for way in [
        "reports/weekly, Document in (default)",
        "weekly, Collection in reports",
    ] {
        assert!(has(&mut stage, "Button", way), "{way}");
    }
    // However often Enter is pressed, neither is opened, nor by the button.
    rig.press(&mut stage, "enter enter");
    let says_so = |stage: &mut Stage<AppView>| {
        let field = stage.node("TextInput", "Path");
        assert!(is_open(stage), "neither is opened");
        assert!(field.description.contains("Choose below which"));
        let focused = stage.tree().focused().map(|node| node.id.clone());
        assert_eq!(focused, Some(field.id));
    };
    says_so(&mut stage);
    types(&rig, &mut stage, "reports/weekly");
    rig.click(&mut stage, "Button", "Open");
    says_so(&mut stage);
    assert_eq!(sent(&rig), before);
    // Down leads to the first of them, and to the other.
    rig.press(&mut stage, "down down");
    rig.press(&mut stage, "enter");
    assert!(!is_open(&mut stage));
    assert_eq!(ids(&mut stage), ["1"]);
}

#[test]
fn a_path_that_breaks_a_rule_is_refused_under_the_field() {
    covers!(UI: "UX-026", "FS-007");
    let (rig, mut stage) = listed();
    let (before, open) = (sent(&rig), tabs(&mut stage));
    rig.press(&mut stage, "secondary-p");
    for (path, why) in [
        ("users//x", "Segment 2 is empty."),
        ("users/..", "one or two dots"),
        ("", "Type a path."),
    ] {
        types(&rig, &mut stage, path);
        if path.is_empty() {
            stage.press("secondary-a");
            rig.press(&mut stage, "backspace");
        }
        rig.press(&mut stage, "enter");
        let field = stage.node("TextInput", "Path");
        assert!(field.description.contains(why), "{}", field.description);
        let focused = stage.tree().focused().map(|node| node.id.clone());
        assert_eq!(focused, Some(field.id));
    }
    assert_eq!(sent(&rig), before);
    rig.press(&mut stage, "escape");
    assert!(!is_open(&mut stage));
    assert_eq!(tabs(&mut stage), open);
}

/// The refusal puts the focus into the field, which has it already. What is typed on after another
/// window was in front goes on with the text.
#[test]
fn a_path_that_was_refused_is_typed_on_after_another_window() {
    covers!(UI: "UX-372");
    let (rig, mut stage) = listed();
    rig.press(&mut stage, "secondary-p");
    types(&rig, &mut stage, "users//x");
    rig.press(&mut stage, "enter");
    let path = |stage: &mut Stage<AppView>| stage.node("TextInput", "Path").value.clone();
    assert!(!stage.node("TextInput", "Path").description.is_empty());
    stage.enter("yy");
    let typed = path(&mut stage);
    stage.go_away_and_back();
    stage.enter("Z");
    assert_eq!(path(&mut stage), format!("{typed}Z"));
}

#[test]
fn a_text_of_several_lines_is_refused_and_names_no_other_document() {
    covers!(UI: "FS-007", "FS-200");
    let (rig, mut stage) = listed();
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "orders/a b", json!({})));
    let before = sent(&rig);
    rig.press(&mut stage, "secondary-p");
    types(&rig, &mut stage, "orders/");
    let pastes = |stage: &mut Stage<AppView>, field: &str, held: &str| {
        for text in [
            "a\nb",
            "a\r\nb",
            "ada\n",
            "a\u{2028}b",
            "a\u{2029}b",
            "a\u{b}b",
        ] {
            stage.set_clipboard(text);
            rig.press(stage, "secondary-v");
            let node = stage.node("TextInput", field);
            assert_eq!(node.value, held, "{text:?}");
            assert!(node.description.contains("holds a line break"));
        }
    };
    pastes(&mut stage, "Path", "orders/");
    pictures(&rig, &mut stage, "going-lines", true);
    // What is typed next is taken, and the reason goes.
    stage.enter("a");
    rig.settle(&mut stage);
    let field = stage.node("TextInput", "Path");
    assert_eq!(field.value, "orders/a");
    assert!(!field.description.contains("line break"));
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "TreeItem", "orders");
    let listed = sent(&rig);
    assert_eq!(listed, before.saturating_add(1));
    rig.click(&mut stage, "Button", "Actions for orders");
    rig.click(&mut stage, "MenuItem", "Go to a document");
    pastes(&mut stage, "Document ID", "");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Dialog", "Go to a document"));
    assert_eq!(sent(&rig), listed);
}

#[test]
fn a_whole_name_that_was_pasted_opens_its_path() {
    covers!(UI: "FS-007");
    let (rig, mut stage) = listed();
    rig.press(&mut stage, "secondary-p");
    let before = sent(&rig);
    types(
        &rig,
        &mut stage,
        "projects/demo-other/databases/(default)/documents/users/ada",
    );
    rig.press(&mut stage, "enter");
    let field = stage.node("TextInput", "Path");
    let why = "a name in the project demo-other";
    assert!(field.description.contains(why), "{}", field.description);
    pictures(&rig, &mut stage, "going-other-project", true);
    assert_eq!(sent(&rig), before);
    types(
        &rig,
        &mut stage,
        "projects/demo-project/databases/(default)/documents/users/ada",
    );
    rig.press(&mut stage, "enter");
    assert!(!is_open(&mut stage));
    assert!(has(&mut stage, "Heading", "ada"));
}

#[test]
fn the_panel_gives_the_focus_back_and_the_palette_offers_it() {
    covers!(UI: "UX-026", "UX-121");
    let (rig, mut stage) = listed();
    let had = stage.tree().focused().map(|node| node.id.clone());
    rig.press(&mut stage, "secondary-p");
    rig.press(&mut stage, "secondary-p");
    assert!(!is_open(&mut stage), "the same keys close it");
    let has_now = stage.tree().focused().map(|node| node.id.clone());
    assert_eq!(has_now, had);
    rig.press(&mut stage, "secondary-k");
    types(&rig, &mut stage, "@go to path");
    rig.press(&mut stage, "enter");
    assert!(is_open(&mut stage));
}

#[test]
fn a_view_without_a_connection_asks_for_one_first() {
    covers!(UI: "UX-026");
    let (rig, mut stage) = listed();
    rig.click(&mut stage, "Button", "Home");
    let before = sent(&rig);
    rig.press(&mut stage, "secondary-p");
    types(&rig, &mut stage, "live");
    let tree = stage.tree();
    let panel = tree.get("Dialog", NAME);
    let mut inside = tree.all("Button").filter(|one| tree.is_inside(one, panel));
    assert!(!inside.any(|one| one.name.starts_with("Shop, staging")));
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "In (default) · Shop, live");
    assert_eq!(sent(&rig), before);
    types(&rig, &mut stage, "users");
    rig.press(&mut stage, "enter");
    assert!(ids(&mut stage).contains(&"ada".to_owned()));
}

#[test]
fn a_document_is_opened_by_its_id_whether_it_is_loaded_or_not() {
    covers!(UI: "FS-200");
    let (rig, mut stage) = listed();
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "orders/ (x) ", json!({})));
    rig.click(&mut stage, "TreeItem", "orders");
    let asks = |rig: &Rig, stage: &mut Stage<AppView>| {
        rig.click(stage, "Button", "Actions for orders");
        rig.click(stage, "MenuItem", "Go to a document");
    };
    asks(&rig, &mut stage);
    types(&rig, &mut stage, "a/b");
    rig.press(&mut stage, "enter");
    let field = stage.node("TextInput", "Document ID");
    assert!(field.description.contains("slash"), "{}", field.description);
    types(&rig, &mut stage, " (x) ");
    rig.press(&mut stage, "enter");
    assert!(!says(&mut stage, "No document at this path"));
    assert!(stage.tree().find("Heading", " (x) ").is_some());
    // One that is not there follows the same way as a path.
    rig.click(&mut stage, "Button", "Back");
    rig.click(&mut stage, "Button", "Load");
    asks(&rig, &mut stage);
    types(&rig, &mut stage, "nobody");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "No document at this path");
}

#[test]
fn it_speaks_and_can_be_walked_in_every_window() {
    covers!(UI: "UX-044");
    let (rig, mut stage) = listed();
    rig.press(&mut stage, "secondary-p");
    types(&rig, &mut stage, "reports/weekly");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("going", setup, &mut stage);
    }
    is_walked("going", WIDTHS[3], &mut stage);
    assert!(is_open(&mut stage), "the focus stays inside of it");
}

#[test]
fn it_opens_from_an_overview_for_its_default_database() {
    covers!(UI: "UX-026");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 800.0));
    browse(&rig, &mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-p");
    assert_says(&mut stage, "In (default) · Shop, live");
    types(&rig, &mut stage, "orders/0001");
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Heading", "0001"));
}

#[test]
fn a_database_that_becomes_known_meanwhile_leaves_no_path_waiting() {
    covers!(UI: "UX-026", "FS-007");
    for text in ["reports/weekly", "reports"] {
        let rig = stocked();
        let mut stage = rig.mount(first());
        rig.open_project(&mut stage, "Shop, live");
        rig.network.gate.hold();
        rig.click(&mut stage, "Button", "Open Firestore");
        rig.press(&mut stage, "secondary-p");
        // All of it at once, so that nothing was asked about a part of it.
        stage.set_clipboard(text);
        rig.press(&mut stage, "secondary-v");
        rig.network.gate.release();
        rig.settle(&mut stage);
        assert!(has(&mut stage, "TreeItem", "reports"), "it is known now");
        rig.press(&mut stage, "enter");
        assert!(!is_open(&mut stage), "{text} goes on waiting");
    }
}
