//! The keys that do something with what has the focus: running, creating, deleting, and the query
//! as a text; and the list of all keys.

use std::cell::Cell;
use std::rc::Rc;

use firecraft_gui::app::AppView;
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::{InputPreference, KeyDownEvent, Keystroke, Modifiers, PlatformInput};

use crate::changing::select_to;
use crate::editing::{has, held};
use crate::firestore::{collection, ids, menu_of, says, select, shop, stocked, tabs};
use crate::pictures::first;
use crate::querying::{building, condition, queries, types};
use crate::rig::{Rig, window};

const AGE: &str = r#"{"from": [{"collectionId": "users"}], "limit": 5}"#;

/// The same connections and documents in a browser.
pub fn in_a_browser() -> Rig {
    let rig = stocked();
    let web = Rig::over(PlatformKind::Web, Some(&rig.saved));
    web.network.firestore(shop);
    web
}

fn limit(stage: &mut Stage<AppView>) -> String {
    stage.node("TextInput", "Limit").value
}

#[test]
fn a_query_is_run_from_wherever_it_is_written() {
    covers!(UI: "UX-140", "UX-349");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    rig.network.forget_sent();
    // The focus is in the value still.
    rig.press(&mut stage, "secondary-enter");
    assert_eq!((queries(&rig), ids(&mut stage).len()), (1, 1));

    // One that is no query yet says why, and sends nothing.
    rig.click(&mut stage, "Button", "Add condition");
    rig.network.forget_sent();
    rig.press(&mut stage, "secondary-enter");
    assert_eq!(queries(&rig), 0);
    assert!(stage.tree().all("Status").count() > 0);
    // Nor is a folded one run, which the user does not see.
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    rig.press(&mut stage, "secondary-enter");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn something_new_is_created_where_the_focus_is() {
    covers!(UI: "UX-140", "UX-349");
    for (rig, key, shown) in [
        (stocked(), "secondary-n", "Ctrl+N"),
        (in_a_browser(), "alt-n", "Alt+N"),
    ] {
        let mut stage = rig.mount(window(1_280.0, 1_000.0));
        collection(&rig, &mut stage, "users");
        rig.click(&mut stage, "Button", "Actions for users");
        let entry = stage
            .tree()
            .starting("MenuItem", "Create a document")
            .clone();
        assert_eq!(entry.shortcut, shown);
        rig.press(&mut stage, "escape");
        select(&rig, &mut stage, "ada", Modifiers::none());
        rig.press(&mut stage, key);
        assert!(
            has(&mut stage, "Dialog", "Create a document in users"),
            "{key}"
        );
        rig.press(&mut stage, "escape");
        // The database, in the navigator.
        menu_of(&rig, &mut stage, "TreeItem", crate::firestore::DEFAULT);
        rig.press(&mut stage, "escape");
        rig.press(&mut stage, key);
        assert!(says(
            &mut stage,
            "A collection exists only while it holds a document"
        ));
        assert_eq!(rig.network.commits(), 0);
    }
}

#[test]
fn what_has_the_focus_is_deleted_only_after_a_question() {
    covers!(UI: "UX-140", "UX-141", "UX-349", "SEC-052");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "GridCell", "berto");
    let entry = stage.node("MenuItem", "Delete the document…");
    assert_eq!(entry.shortcut, "Delete");
    rig.press(&mut stage, "escape");
    select_to(&rig, &mut stage, "berto", "dana");
    rig.press(&mut stage, "delete");
    assert!(has(&mut stage, "AlertDialog", "Delete 3 documents?"));
    assert_eq!(rig.network.commits(), 0);
    // The key does not answer its own question.
    rig.press(&mut stage, "delete");
    assert_eq!(rig.network.commits(), 0);
    rig.press(&mut stage, "escape");

    // In the tree it is the field on the line, or the document.
    rig.click(&mut stage, "RadioButton", "Tree");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "right");
    select(&rig, &mut stage, "age", Modifiers::none());
    rig.press(&mut stage, "delete");
    assert!(!has(&mut stage, "AlertDialog", "Delete ada?"));
    assert!(says(&mut stage, "Remove"));
    rig.press(&mut stage, "escape");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "delete");
    assert!(has(&mut stage, "AlertDialog", "Delete ada?"));
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "RadioButton", "Table");
    // A narrow window shows them as cards.
    rig.adapt(&mut stage, window(400.0, 1_600.0));
    menu_of(&rig, &mut stage, "ListItem", "chidi");
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "delete");
    assert!(has(&mut stage, "AlertDialog", "Delete chidi?"));
    rig.confirm(&mut stage);
    assert_eq!(held(&rig, "users/chidi"), None);
    assert_eq!(rig.network.commits(), 1);
}

#[test]
fn a_key_changes_a_text_and_not_what_is_around_it() {
    covers!(UI: "UX-140", "UX-343", "SEC-052");
    let rig = stocked();
    let mut stage = building(&rig);
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.click(&mut stage, "TextInput", "Limit");
    types(&rig, &mut stage, "12");
    rig.press(&mut stage, "home");
    rig.press(&mut stage, "delete");
    assert_eq!(limit(&mut stage), "2");
    assert!(stage.tree().all("AlertDialog").next().is_none());
    // Copied and pasted is the text that is selected, and not the query.
    rig.press(&mut stage, "secondary-a");
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().as_deref(), Some("2"));
    stage.set_clipboard("7");
    rig.press(&mut stage, "secondary-v");
    assert_eq!(limit(&mut stage), "7");
}

#[test]
fn the_query_is_copied_and_pasted_with_the_builder_in_focus() {
    covers!(UI: "UX-343", "UX-140", "SEC-033");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "TextInput", "Limit");
    types(&rig, &mut stage, "3");
    // A button of the builder has the focus.
    rig.click(&mut stage, "RadioButton", "Builder");
    rig.press(&mut stage, "secondary-c");
    let copied = stage.clipboard().unwrap();
    assert!(copied.contains("\"firecraft\""), "{copied}");
    stage.set_clipboard(AGE);
    rig.press(&mut stage, "secondary-v");
    assert_eq!(limit(&mut stage), "5");
    stage.set_clipboard(&copied);
    rig.press(&mut stage, "secondary-v");
    assert_eq!(limit(&mut stage), "3");
    stage.set_clipboard("not a query");
    rig.press(&mut stage, "secondary-v");
    assert!(says(&mut stage, "What was pasted is not a query"));
    assert_eq!(limit(&mut stage), "3");
    // Among the documents the keys copy what is selected there.
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().as_deref(), Some("ada"));
}

#[test]
fn a_page_reads_the_clipboard_only_when_the_browser_hands_it_over() {
    covers!(UI: "UX-343", "SEC-033");
    let rig = in_a_browser();
    let mut stage = building(&rig);
    stage.set_clipboard(AGE);
    rig.click(&mut stage, "Button", "Actions for the query");
    rig.click(&mut stage, "MenuItem", "Paste a query");
    assert!(says(&mut stage, "Press Ctrl+V to paste the query here."));
    // The builder has the focus then, and reads nothing by itself.
    rig.press(&mut stage, "secondary-v");
    assert_eq!(limit(&mut stage), "");
    // What is typed there goes nowhere.
    types(&rig, &mut stage, "9");
    assert_eq!(limit(&mut stage), "");
    let hands = |stage: &mut Stage<AppView>| {
        stage.change(|view, window, cx| view.hand_over(AGE, window, cx));
        rig.settle(stage);
    };
    // A text that is typed takes what is pasted itself.
    rig.click(&mut stage, "TextInput", "Limit");
    hands(&mut stage);
    assert_eq!(limit(&mut stage), "");
    rig.click(&mut stage, "RadioButton", "Builder");
    hands(&mut stage);
    assert_eq!(limit(&mut stage), "5");
}

/// Whether what has the focus takes a letter as text, as the platform asks before it shows the
/// keyboard of a touch screen.
fn takes_text(stage: &mut Stage<AppView>) -> bool {
    let taken = Rc::new(Cell::new(None));
    let seen = Rc::clone(&taken);
    stage.change(|_, window, cx| {
        let watch = cx.intercept_keystrokes(move |event, _, _| {
            seen.set(Some(
                event.input_preference == InputPreference::CharacterInput,
            ));
        });
        window.defer(cx, move |window, cx| {
            let event = KeyDownEvent {
                keystroke: Keystroke {
                    key: "x".to_owned(),
                    key_char: Some("x".to_owned()),
                    ..Keystroke::default()
                },
                is_held: false,
                prefer_character_input: true,
            };
            window.dispatch_event(PlatformInput::KeyDown(event), cx);
            drop(watch);
        });
    });
    taken.get().unwrap()
}

#[test]
fn a_builder_that_waits_for_a_paste_calls_up_no_keyboard() {
    covers!(UI: "UX-343");
    let rig = in_a_browser();
    let mut stage = building(&rig);
    rig.click(&mut stage, "TextInput", "Limit");
    assert!(takes_text(&mut stage));
    rig.click(&mut stage, "RadioButton", "Builder");
    assert!(!takes_text(&mut stage));
}

/// The names of the shortcuts that Settings lists.
fn listed(rig: &Rig, stage: &mut Stage<AppView>) -> Vec<String> {
    rig.press(stage, "f1");
    let tree = stage.tree();
    let named = tree.all("Label").map(|it| it.name.clone());
    named.filter(|it| it.contains(": ")).collect()
}

#[test]
fn every_key_is_listed_that_the_platform_answers() {
    covers!(UI: "UX-142", "UX-140");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 4_000.0));
    let all = listed(&rig, &mut stage).join("\n");
    for keys in [
        "Ctrl+K",
        "Ctrl+P",
        "Ctrl+Shift+P",
        "Ctrl+T",
        "Ctrl+W",
        "Ctrl+Tab",
        "Ctrl+Shift+Tab",
        "Ctrl+1",
        "Ctrl+9",
        "Ctrl+Shift+T",
        "Alt+Left",
        "Alt+Right",
        "Ctrl+Alt+]",
        "Ctrl+Alt+[",
        "Ctrl+Alt+Shift+]",
        "Ctrl+\\",
        "Ctrl+B",
        "F6",
        "Shift+F6",
        "Shift+F10",
        "Ctrl+Enter",
        "Ctrl+R",
        "Ctrl+F",
        "F3",
        "Shift+F3",
        "Ctrl+N",
        "F2",
        "Ctrl+S",
        "Esc",
        "Ctrl+A",
        "Delete",
        "Ctrl+C",
        "Ctrl+Shift+C",
        "Ctrl+V",
        "Ctrl+=",
        "Ctrl+-",
        "Ctrl+0",
        "Ctrl+,",
        "F1",
        "Shift+Space",
    ] {
        let there = all.lines().any(|line| line.ends_with(&format!(": {keys}")));
        let plus = keys == "Ctrl+=" && all.contains("Ctrl++");
        assert!(
            there || plus || all.contains(&format!(": {keys} ")),
            "{keys}: {all}"
        );
    }

    let rig = in_a_browser();
    let mut stage = rig.mount(window(1_280.0, 4_000.0));
    let all = listed(&rig, &mut stage).join("\n");
    for keys in ["Alt+N", "Ctrl+Enter", "Alt+Shift+]", "Alt+Shift+["] {
        assert!(all.contains(keys), "{keys}: {all}");
    }
    for keys in [
        "F6",
        "Shift+F6",
        "Ctrl+N",
        "Ctrl+Shift+T",
        "Ctrl+Shift+P",
        "F3",
        "Ctrl+T",
    ] {
        let there = all.lines().any(|line| line.ends_with(&format!(": {keys}")));
        assert!(!there, "{keys}: {all}");
    }
}

#[test]
fn a_browser_keeps_the_keys_that_reopen_its_own_tab() {
    covers!(UI: "UX-140", "UX-308");
    for (rig, comes_back) in [(stocked(), true), (in_a_browser(), false)] {
        let mut stage = rig.mount(first());
        collection(&rig, &mut stage, "users");
        let open = tabs(&mut stage);
        rig.press(&mut stage, if comes_back { "secondary-w" } else { "alt-w" });
        assert_ne!(tabs(&mut stage), open);
        rig.press(&mut stage, "secondary-shift-t");
        assert_eq!(tabs(&mut stage) == open, comes_back);
    }
}
