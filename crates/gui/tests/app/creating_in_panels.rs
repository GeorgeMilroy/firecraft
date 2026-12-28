//! What is done with a collection while panels show it: each action is for the panel in use, or
//! says what it is of (UX-214).

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use serde_json::json;

use crate::below::deep;
use crate::editing::held;
use crate::firestore::{DEFAULT, collection};
use crate::menus::closes;
use crate::panel_views::{shows, wide};
use crate::panels::{choose, heads, panels};
use crate::pictures::first;
use crate::rig::{Rig, window};
use crate::say::{assert_says, has};
use crate::sheets::group_in_panels;

const OWN: &str = "Create a document";
const ORDERS: &str = "Create a document in orders";

/// Does what the button does that is called `name`, by the key, the menu and the palette too. Each
/// time the dialog is for the collection `id`, whose path is `path`.
fn creates_in(rig: &Rig, stage: &mut Stage<AppView>, name: &str, (id, path): (&str, &str)) {
    let dialog = format!("Create a document in {id}");
    let asks = |stage: &mut Stage<AppView>, by: &str| {
        assert!(has(stage, "Dialog", &dialog), "{by}: {path}");
        assert_says(stage, &format!("In the collection {path}"));
        rig.press(stage, "escape");
        assert!(!has(stage, "Dialog", &dialog), "{by}: {path}");
    };
    rig.press(stage, "secondary-n");
    asks(stage, "the key");
    rig.click(stage, "Button", name);
    asks(stage, "the button");
    rig.click(stage, "Button", "Actions for users");
    rig.click(stage, "MenuItem", &format!("{name}…"));
    asks(stage, "the menu");
    rig.press(stage, "secondary-k");
    stage.enter(OWN);
    rig.settle(stage);
    let tree = stage.tree();
    let found = tree.all("ListBoxOption").map(|it| it.name.clone());
    let found: Vec<String> = found.filter(|it| it.starts_with(OWN)).collect();
    drop(tree);
    let away = if name == OWN {
        format!("{OWN}…")
    } else {
        format!("{OWN} in {path}…")
    };
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found.iter().all(|it| it.starts_with(&away)), "{found:?}");
    rig.press(stage, "enter");
    asks(stage, "the palette");
}

#[test]
fn a_document_is_created_in_the_collection_of_the_panel_in_use() {
    covers!(UI: "UX-214", "UX-140", "UX-028", "UX-041");
    for width in [1_280.0, 360.0] {
        let rig = deep();
        let mut stage = panels(&rig, window(width, 900.0));
        creates_in(&rig, &mut stage, OWN, ("users", "users"));
        // A document and what is in one are of the collection that it is in.
        choose(&rig, &mut stage, "ada");
        creates_in(&rig, &mut stage, OWN, ("users", "users"));
        choose(&rig, &mut stage, "orders");
        let there = ("orders", "users/ada/orders");
        if width > 1_000.0 {
            // Which panel is in use decides, and not which are shown.
            creates_in(&rig, &mut stage, OWN, ("users", "users"));
            rig.press(&mut stage, "right");
        }
        for view in [
            PanelView::Table,
            PanelView::Tree,
            PanelView::Json,
            PanelView::List,
        ] {
            let at = if width > 1_000.0 { 2 } else { 0 };
            shows(&rig, &mut stage, at, view);
            creates_in(&rig, &mut stage, ORDERS, there);
        }
        choose(&rig, &mut stage, "o-01");
        if width > 1_000.0 {
            rig.press(&mut stage, "right");
        }
        assert_eq!(heads(&mut stage).last().unwrap(), "o-01");
        creates_in(&rig, &mut stage, ORDERS, there);
        assert_eq!(rig.network.commits(), 0);
        assert_eq!(stage.tree().problems(), Vec::<String>::new());
    }
}

#[test]
fn a_document_that_is_created_in_a_panel_is_listed_there() {
    covers!(UI: "UX-214", "FS-205");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    rig.press(&mut stage, "right");
    rig.click(&mut stage, "Button", ORDERS);
    let field = stage.node("TextInput", "Document ID");
    stage.click(&field);
    stage.press("ctrl-a");
    stage.enter("o-00");
    rig.settle(&mut stage);
    rig.confirm(&mut stage);
    assert_eq!(rig.network.commits(), 1);
    assert_eq!(held(&rig, "users/ada/orders/o-00"), Some(json!({})));
    assert_eq!(held(&rig, "users/o-00"), None);
    assert!(has(&mut stage, "GridCell", "o-00"));
    assert_eq!(heads(&mut stage), ["users", "ada", "orders"]);
}

#[test]
fn a_collection_group_in_panels_has_no_place_for_a_document_but_its_documents_do() {
    covers!(UI: "UX-214", "FS-046");
    let rig = deep();
    let mut stage = group_in_panels(&rig);
    let creates = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let all = tree.all("Button").map(|it| it.name.clone());
        all.filter(|it| it.starts_with(OWN)).collect::<Vec<_>>()
    };
    assert_eq!(creates(&mut stage), Vec::<String>::new());
    rig.press(&mut stage, "secondary-n");
    assert_eq!(stage.tree().all("Dialog").count(), 0);
    assert_says(&mut stage, "Collection group c: 4 documents, all loaded");
    assert!(has(
        &mut stage,
        "Button",
        "Filter loaded rows of the collection group c"
    ));
    crate::changing::act(&rig, &mut stage, "c/a0", "Show in the next panel");
    let line = stage.node("GridCell", "c").clone();
    stage.click(&line);
    rig.settle(&mut stage);
    // The panel of the document is in use: it is in the collection `c` at the top.
    assert_eq!(creates(&mut stage), ["Create a document in c"]);
    rig.press(&mut stage, "secondary-n");
    assert_says(&mut stage, "In the collection c");
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "right");
    rig.press(&mut stage, "secondary-n");
    assert_says(&mut stage, "In the collection c/a0/c");
}

#[test]
fn a_long_name_of_a_collection_is_cut_in_the_foot_and_said_whole() {
    covers!(UI: "UX-214", "UX-041");
    let name = "the_name_of_a_collection_that_is_longer_than_a_window";
    let rig = deep();
    rig.network.firestore(|firestore| {
        for path in [format!("{name}/a"), format!("{name}/a/{name}/b")] {
            firestore.put(DEFAULT, &path, json!({}));
        }
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, name);
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.click(&mut stage, "RadioButton", "Panels");
    choose(&rig, &mut stage, "a");
    choose(&rig, &mut stage, name);
    // The two have the same name, and which is meant is said by the dialog.
    for button in [
        format!("Create a document in {name}"),
        format!("Filter loaded rows of {name}"),
    ] {
        let [left, _, right, _] = stage.node("Button", &button).bounds.unwrap();
        assert!(left >= 0.0 && right <= 360.0, "{button}: {left} {right}");
    }
    rig.press(&mut stage, "secondary-n");
    assert_says(&mut stage, &format!("In the collection {name}/a/{name}"));
}

#[test]
fn what_is_of_the_tab_alone_says_so_beside_panels() {
    covers!(UI: "UX-214", "UX-028", "UX-120", "FS-053");
    let rig = deep();
    let mut stage = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    rig.press(&mut stage, "right");
    assert_says(&mut stage, "users: 7 documents, all loaded");
    for name in ["Filter loaded rows of users", "Query of users"] {
        assert!(has(&mut stage, "Button", name), "{name}");
    }
    let of_the_tab = [
        "Show paths without documents in users",
        "Saved views of users…",
        "Count the documents of users",
    ];
    let of_the_panel = [
        "Go to a document in orders",
        "Query the collection group orders",
    ];
    rig.click(&mut stage, "Button", "Actions for users");
    for name in of_the_tab.iter().chain(&of_the_panel) {
        assert!(has(&mut stage, "MenuItem", name), "{name}");
    }
    rig.click(&mut stage, "MenuItem", "Go to a document in orders");
    stage.enter("o-03");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "Actions for o-03");

    // Another view shows the collection of the tab alone, and names nothing twice.
    let mut stage = panels(&rig, wide());
    rig.click(&mut stage, "RadioButton", "Table");
    for name in ["Filter loaded rows", "Query", OWN] {
        assert!(has(&mut stage, "Button", name), "{name}");
    }
    rig.click(&mut stage, "Button", "Actions for users");
    for name in ["Go to a document", "Saved views…", "Count the documents"] {
        assert!(has(&mut stage, "MenuItem", name), "{name}");
    }
    closes(&rig, &mut stage);
}
