//! What is new in the menus and on the keys, where something else holds it back: a database that
//! is marked read-only, before or while a question is open; a question over the window; and the
//! narrow window, which lists the rest of its status bar under a button.

use firecraft_engine::commands::connections::{SetReadOnlyMark, SetReadOnlyMarkParams};
use firecraft_engine::connections::view::ResourceKindName;
use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;

use crate::changing::act;
use crate::editing::{editing, has, held, is_unsaved, types as typed_into};
use crate::firestore::{DEFAULT, collection, menu_of, says, select, stocked, tabs};
use crate::menus::{closes, palette_offers, unfold, unfolded, usable};
use crate::querying::types;
use crate::rig::{Rig, window};

pub fn mark(rig: &Rig, read_only: bool) {
    let mut listed = rig.connections().into_iter();
    let shop = listed.find(|view| view.name == "Shop, live").unwrap();
    let params = SetReadOnlyMarkParams {
        connection: shop.id,
        kind: ResourceKindName::FirestoreDatabase,
        name: DEFAULT.to_owned(),
        read_only,
    };
    if read_only {
        rig.call_elsewhere::<SetReadOnlyMark>(params, "").unwrap();
    } else {
        rig.call_elsewhere::<SetReadOnlyMark>(params, DEFAULT)
            .unwrap();
    }
}

fn fills(rig: &Rig, stage: &mut Stage<AppView>, field: &str, text: &str) {
    let field = stage.tree().get("TextInput", field).clone();
    stage.click(&field);
    types(rig, stage, text);
}

/// Opens a question that ends in a change.
type Asks = fn(&Rig, &mut Stage<AppView>);

/// Every question that the menus and the keys open, with what it is about.
const QUESTIONS: [(&str, Asks); 8] = [
    ("add a collection", |rig, stage| {
        menu_of(rig, stage, "TreeItem", DEFAULT);
        rig.click(stage, "MenuItem", "Add a collection…");
        fills(rig, stage, "Collection ID", "reviews");
    }),
    ("a new document", |rig, stage| {
        menu_of(rig, stage, "TreeItem", "users");
        rig.click(stage, "MenuItem", "New document…");
        fills(rig, stage, "Document ID", "zoe");
    }),
    ("a new document by its key", |rig, stage| {
        select(rig, stage, "ada", Modifiers::none());
        rig.press(stage, "secondary-n");
        fills(rig, stage, "Document ID", "zoe");
    }),
    ("duplicate", |rig, stage| {
        act(rig, stage, "berto", "Duplicate the document…");
        fills(rig, stage, "Document ID", "zoe");
    }),
    ("delete by its key", |rig, stage| {
        select(rig, stage, "berto", Modifiers::none());
        rig.press(stage, "delete");
    }),
    ("delete in the navigator", |rig, stage| {
        menu_of(rig, stage, "TreeItem", "berto");
        rig.click(stage, "MenuItem", "Delete the document…");
    }),
    ("rename a field", |rig, stage| {
        select(rig, stage, "41", Modifiers::none());
        act(rig, stage, "41", "Rename the field in this document…");
        fills(rig, stage, "New name", "years");
    }),
    ("remove a field", |rig, stage| {
        select(rig, stage, "41", Modifiers::none());
        act(rig, stage, "41", "Remove the field from this document…");
    }),
];

fn dialogs(stage: &mut Stage<AppView>) -> usize {
    let tree = stage.tree();
    let all = tree.nodes.iter();
    all.filter(|node| node.role == "Dialog" || node.role == "AlertDialog")
        .count()
}

/// The table of `users`, with its documents in the navigator too.
fn table(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_920.0, 1_600.0));
    collection(rig, &mut stage, "users");
    unfold(rig, &mut stage, "users");
    stage
}

#[test]
fn nothing_is_sent_to_a_database_that_is_marked_while_the_question_is_open() {
    covers!(UI: "SEC-110", "SEC-052");
    for (what, asks) in QUESTIONS {
        let rig = stocked();
        let mut stage = table(&rig);
        let before = held(&rig, "users/berto");
        asks(&rig, &mut stage);
        assert!(dialogs(&mut stage) > 0, "{what} asks nothing");
        let tree = stage.tree();
        let typed = tree.all("TextInput").map(|it| it.value.clone());
        let typed: Vec<String> = typed.filter(|it| it == "reviews" || it == "zoe").collect();
        mark(&rig, true);
        rig.settle(&mut stage);
        // Pressed again and again it is refused each time.
        for _ in 0..3 {
            let tree = stage.tree();
            let mut dialog = tree.nodes.iter();
            let dialog = dialog
                .rfind(|node| node.role == "Dialog" || node.role == "AlertDialog")
                .cloned();
            let Some(dialog) = dialog else { break };
            let mut buttons = tree.nodes.iter();
            let main = buttons
                .rfind(|node| node.role == "Button" && tree.is_inside(node, &dialog))
                .unwrap()
                .clone();
            if main.disabled {
                break;
            }
            rig.confirm(&mut stage);
        }
        assert_eq!(rig.network.commits(), 0, "{what} was sent");
        assert_eq!(held(&rig, "users/berto"), before, "{what}");
        // The engine says the first, and what looks at the mark before it is sent the second.
        let why = [
            "The connection or the database is read-only.",
            "The database is marked read-only for this connection.",
        ];
        let said = why.iter().any(|why| says(&mut stage, why));
        assert!(said, "{what} says no reason");
        // What was typed is not lost by it.
        if let Some(typed) = typed.first() {
            let tree = stage.tree();
            let mut fields = tree.all("TextInput");
            assert!(fields.any(|it| it.value == *typed), "{what} lost {typed}");
        }
    }
}

#[test]
fn an_edit_of_a_database_that_is_marked_meanwhile_stays_and_is_not_sent() {
    covers!(UI: "SEC-110", "UX-365");
    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    typed_into(&rig, &mut stage, "age", "Value", "37");
    let before = held(&rig, "users/ada");
    mark(&rig, true);
    rig.settle(&mut stage);
    for _ in 0..2 {
        rig.press(&mut stage, "ctrl-s");
        if dialogs(&mut stage) > 0 {
            rig.confirm(&mut stage);
        }
    }
    assert_eq!(rig.network.commits(), 0);
    assert_eq!(held(&rig, "users/ada"), before);
    assert!(is_unsaved(&mut stage, "users"));
}

#[test]
fn a_database_marked_before_refuses_the_keys_with_the_reason() {
    covers!(UI: "SEC-110", "UX-140");
    let rig = stocked();
    mark(&rig, true);
    let mut stage = table(&rig);
    for key in ["secondary-n", "delete"] {
        select(&rig, &mut stage, "ada", Modifiers::none());
        rig.press(&mut stage, key);
        assert_eq!(dialogs(&mut stage), 0, "{key} opens a question");
        assert!(
            says(&mut stage, "The database is marked read-only"),
            "{key}"
        );
        rig.settle(&mut stage);
        stage.advance(std::time::Duration::from_secs(40));
    }
    // The mark taken away, the same keys ask.
    mark(&rig, false);
    rig.settle(&mut stage);
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "delete");
    assert!(has(&mut stage, "AlertDialog", "Delete ada?"));
    assert_eq!(rig.network.commits(), 0);
}

#[test]
fn a_question_that_holds_a_message_back_takes_no_key_for_what_is_behind_it() {
    covers!(UI: "UX-140", "UX-353", "SEC-052");
    let rig = stocked();
    let mut stage = table(&rig);
    let said = "(default) is read-only now";
    menu_of(&rig, &mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    assert!(says(&mut stage, said));
    menu_of(&rig, &mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "MenuItem", "Remove the read-only mark…");
    assert_eq!(dialogs(&mut stage), 1);
    assert!(!says(&mut stage, said), "it waits");
    let open = tabs(&mut stage);
    stage.set_clipboard("before");
    rig.network.forget_sent();
    for key in [
        "secondary-n",
        "delete",
        "secondary-enter",
        "secondary-c",
        "secondary-v",
        "f5",
    ] {
        rig.press(&mut stage, key);
        assert_eq!(dialogs(&mut stage), 1, "{key}");
        let asks = "Remove the read-only mark of (default)?";
        assert!(has(&mut stage, "Dialog", asks), "{key}");
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
    assert_eq!(tabs(&mut stage), open);
    // Then it is said, and the keys mean what is behind again.
    rig.press(&mut stage, "escape");
    assert_eq!(dialogs(&mut stage), 0);
    assert!(says(&mut stage, said));
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().as_deref(), Some("ada"));
}

#[test]
fn compact_opens_its_status_and_the_other_menus_one_after_the_other() {
    covers!(UI: "UX-005", "UX-028");
    let rig = stocked();
    let mut stage = unfolded(&rig);
    rig.click(&mut stage, "TreeItem", "users");
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.network.forget_sent();
    let status = |stage: &mut Stage<AppView>| {
        rig.click(stage, "Button", "Status");
        let entries = usable(&rig, stage);
        assert!(entries.contains("Test connection"), "{entries:?}");
        entries
    };
    let of_status = status(&mut stage);
    // One menu is open at a time, and Escape gives the focus back to its button.
    closes(&rig, &mut stage);
    assert_eq!(stage.tree().focused().unwrap().name, "Status");
    rig.click(&mut stage, "Button", "Actions for users");
    let entries = usable(&rig, &mut stage);
    assert!(entries.contains("Count the documents"), "{entries:?}");
    assert!(!entries.contains("Test connection"));
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
    status(&mut stage);
    closes(&rig, &mut stage);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    // The palette knows what the list does.
    rig.press(&mut stage, "secondary-k");
    stage.enter(">test connection");
    rig.settle(&mut stage);
    let tree = stage.tree();
    let mut found = tree.all("ListBoxOption");
    assert!(of_status.contains("Test connection"));
    assert!(found.any(|it| it.name.contains("Test connection")));
}
