//! Firestore, reading only: what is said and kept when a read is declined, stopped or refused,
//! names that look like the interface's own, and collections and documents too long to be built
//! whole.

use firecraft_engine::commands::connections::{Remove, RemoveParams};
use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;
use serde_json::{Map, Value, json};

use crate::firestore::{
    DEFAULT, browse, collection, ids, items, menu_of, says, select, stocked, tabs,
};
use crate::pictures::{first, pictures};
use crate::rig::{PROJECT, Rig, window};

/// Opens or closes the item `name` with its chevron.
pub fn unfold(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let item = stage.node("TreeItem", name);
    let [left, top, _, _] = item.bounds.unwrap();
    let level = u16::try_from(item.level.unwrap()).unwrap();
    let inner = f32::from(level.saturating_sub(1));
    stage.click_at((left + 11.0 + 14.0 * inner, top + 12.0));
    rig.settle(stage);
}

fn held(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    tree.focused()
        .map_or_else(String::new, |it| it.name.clone())
}

/// Moves the focus from the item that has it to the "Load more" nearest the end of the tree.
fn to_load_more(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.press(stage, "end");
    for _ in 0..40 {
        if held(stage) == "Load more" {
            return;
        }
        rig.press(stage, "up");
    }
    panic!("nothing more is offered: {:?}", items(stage));
}

/// How many requests of Firestore were sent since the last look.
fn asked(rig: &Rig) -> usize {
    let sent = rig.network.sent();
    rig.network.forget_sent();
    sent.iter().filter(|it| it.contains("firestore.")).count()
}

#[test]
fn a_document_named_like_a_line_of_the_navigator_opens_as_itself() {
    covers!(UI: "FS-005");
    let names = [
        "!",
        "!again",
        "!at",
        "again",
        "busy",
        "failed",
        "firestore",
        "more",
        "none",
        "note",
        "nothing",
        "type",
        "unread",
        "unsaved",
    ];
    let rig = stocked();
    rig.set("behavior.firestore_page_size", 20);
    rig.network.firestore(|firestore| {
        for name in names {
            firestore.put(DEFAULT, &format!("things/{name}"), json!({}));
            firestore.put(DEFAULT, &format!("{name}/one"), json!({}));
        }
        for number in 0..40 {
            firestore.put(DEFAULT, &format!("things/z{number:02}"), json!({}));
        }
    });
    let mut stage = rig.mount(window(1_280.0, 1_900.0));
    collection(&rig, &mut stage, "things");
    unfold(&rig, &mut stage, "things");
    // More than one page, so that the navigator has its own "Load more" there.
    assert!(items(&mut stage).contains(&"Load more".to_owned()));
    for name in names {
        let _ = asked(&rig);
        let documents = stage.tree();
        let document = documents
            .all("TreeItem")
            .filter(|item| item.name == name)
            .max_by_key(|item| item.level)
            .unwrap()
            .clone();
        stage.click(&document);
        rig.settle(&mut stage);
        assert_eq!(asked(&rig), 1, "{name}");
        assert_eq!(tabs(&mut stage).last().unwrap(), name);
        assert!(says(&mut stage, "Collection things"), "{name}");
    }
}

#[test]
fn collections_that_are_drawn_alike_are_apart() {
    covers!(UI: "FS-005");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "like\u{202e}/first", json!({}));
        firestore.put(DEFAULT, "like\u{200b}/second", json!({}));
    });
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    let tree = stage.tree();
    let alike: Vec<_> = tree
        .all("Button")
        .filter(|row| row.name == "Collection like□")
        .cloned()
        .collect();
    assert_eq!(alike.len(), 2);
    stage.click(&alike[0]);
    rig.settle(&mut stage);
    let shown = ids(&mut stage);
    assert_eq!(shown, ["second"], "the zero width space sorts before");
}

#[test]
fn a_first_read_that_was_declined_leads_on_in_the_tab_and_in_the_navigator() {
    covers!(UI: "PRD-015");
    let rig = stocked();
    rig.set("safety.large_read_items", 10);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let _ = asked(&rig);
    stage.press("escape");
    rig.settle(&mut stage);
    assert!(says(&mut stage, "You chose not to read that much"));
    assert!(!says(&mut stage, "Reading the documents"));
    pictures(&rig, &mut stage, "firestore-declined", true);

    unfold(&rig, &mut stage, "users");
    stage.press("escape");
    rig.settle(&mut stage);
    assert_eq!(asked(&rig), 0);
    let shown = items(&mut stage);
    assert!(
        shown.iter().any(|it| it.contains("You chose not to")),
        "{shown:?}"
    );
    rig.click(&mut stage, "TreeItem", "Try again");
    rig.click(&mut stage, "Button", "Read on");
    assert!(items(&mut stage).contains(&"ada".to_owned()));
    rig.click(&mut stage, "Button", "Try again");
    rig.click(&mut stage, "Button", "Read on");
    assert_eq!(ids(&mut stage).len(), 7);
}

#[test]
fn a_refresh_that_is_refused_or_stopped_leaves_the_rows_and_says_so() {
    covers!(UI: "UX-160");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.click(&mut stage, "Button", "Load more");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    rig.click(&mut stage, "Button", "Refresh");
    let stands = |stage: &mut Stage<AppView>| {
        assert!(says(stage, "100 documents loaded, more may exist"));
        assert!(says(stage, "not refreshed: what is shown is from before"));
    };
    stands(&mut stage);
    pictures(&rig, &mut stage, "firestore-not-refreshed", true);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Try again");
    rig.click(&mut stage, "Button", "Stop");
    rig.network.gate.release();
    rig.settle(&mut stage);
    stands(&mut stage);
    // The next page is new, and the others are still from before (FS-012).
    rig.click(&mut stage, "Button", "Load more");
    assert!(says(&mut stage, "130 documents, all loaded"));
    assert!(says(
        &mut stage,
        "not refreshed: what is shown is from before"
    ));
    rig.click(&mut stage, "Button", "Try again");
    assert!(says(&mut stage, "130 documents, all loaded"));
    assert!(!says(&mut stage, "not refreshed"));
}

#[test]
fn an_error_is_selected_and_copied_beside_a_table_that_keeps_its_keys() {
    covers!(UI: "SEC-033", "UX-121", "FS-051");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    rig.click(&mut stage, "Button", "Refresh");
    stage.set_clipboard("as before");
    let message = stage.tree().get("Document", "Error message").clone();
    // Tab leads from the message to what can be done about it, and to nothing between.
    stage.click(&message);
    stage.press("tab");
    assert_eq!(stage.tree().focused().unwrap().role, "Button");
    stage.press("shift-tab");
    assert_eq!(stage.tree().focused().unwrap().id, message.id);
    assert_eq!(
        stage.clipboard().unwrap(),
        "as before",
        "only a copy writes"
    );
    stage.press("secondary-a secondary-c");
    let selected = stage.clipboard().unwrap();
    assert!(selected.contains("google.permission_denied"), "{selected}");
    rig.click(&mut stage, "Button", "Copy details");
    assert_eq!(stage.clipboard().unwrap(), selected);
    assert!(says(&mut stage, "Copied."));
    // In the table the same keys are the table's: the row is copied, and the arrows go on.
    let row = stage.tree().starting("GridCell", "0000");
    stage.click(&row);
    stage.press("down");
    assert!(stage.tree().focus_owner().unwrap().role != "Document");
    rig.press(&mut stage, "secondary-c");
    let copied = stage.clipboard().unwrap();
    assert!(
        copied.contains("0001") && !copied.contains("permission"),
        "{copied}"
    );
}

#[test]
fn paths_without_documents_are_offered_until_they_are_shown() {
    covers!(UI: "FS-008");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "users/none/orders/x", json!({}));
        firestore.mood = Mood::Refuses;
    });
    let show = "Show paths without documents";
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", show);
    assert!(says(&mut stage, "paths without documents were not read"));
    rig.click(&mut stage, "Button", "Actions for users");
    assert!(stage.tree().find("MenuItem", show).is_some());
    stage.press("escape");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    rig.click(&mut stage, "Button", "Try again");
    assert!(ids(&mut stage).iter().any(|id| id.starts_with("none")));
    rig.click(&mut stage, "Button", "Actions for users");
    assert!(
        stage
            .tree()
            .find("MenuItem", "Hide paths without documents")
            .is_some()
    );
}

#[test]
fn a_typed_database_that_is_not_saved_says_so_and_can_be_saved_again() {
    covers!(UI: "FS-004", "CON-104");
    let rig = stocked();
    rig.network
        .firestore(|firestore| firestore.put("archive-x", "daily/one", json!({})));
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", "Open a database by its ID");
    rig.click(&mut stage, "TextInput", "Database ID");
    stage.enter("archive-x");
    rig.saved.kv.cut_after(0);
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "archive-x");
    let kept = |rig: &Rig| {
        let connections = serde_json::to_string(&rig.connections()).unwrap();
        connections.contains("archive-x")
    };
    // In its tab, and in the navigator wherever the user goes.
    let said = "The database ID was not saved with the connection.";
    let tree = stage.tree();
    assert!(tree.all("Alert").any(|it| it.name.contains(said)));
    assert!(tree.all("TreeItem").any(|it| it.name.contains(said)));
    rig.saved.kv.restore();
    assert!(!kept(&rig));
    rig.click(&mut stage, "TreeItem", "Save archive-x again");
    assert!(kept(&rig));
    assert!(!says(&mut stage, said));
    assert!(items(&mut stage).contains(&"archive-x".to_owned()));
}

#[test]
fn what_the_navigator_reads_counts_for_no_tab() {
    covers!(UI: "PRD-050");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "teams");
    let counted = |stage: &mut Stage<AppView>, session: &str| {
        let button = stage.tree().starting("Button", session);
        stage.hover(&button);
        stage.advance(std::time::Duration::from_secs(2));
        let tree = stage.tree();
        let tip = tree
            .nodes
            .iter()
            .map(|it| format!("{} {}", it.name, it.description));
        let tip: Vec<String> = tip.filter(|it| it.contains("This tab")).collect();
        stage.point_at((640.0, 5.0));
        tip.join(" ")
    };
    let before = counted(&mut stage, "2 reads from the database");
    assert!(before.contains("This tab: 2 reads"), "{before}");
    unfold(&rig, &mut stage, "orders");
    let after = counted(&mut stage, "52 reads from the database");
    assert_eq!(
        after.split("This tab").nth(1),
        before.split("This tab").nth(1),
        "{after}"
    );
}

#[test]
fn a_copied_name_is_the_name_and_not_what_is_drawn() {
    covers!(UI: "FS-020", "UX-105");
    let name = "a\u{202e}b\u{7}c\nd\u{200b}";
    let long = format!("{}end", "n".repeat(1_200));
    let id = format!("doc{name}");
    let rig = stocked();
    let mut fields = Map::new();
    fields.insert(name.to_owned(), json!({"stringValue": "v"}));
    fields.insert(long.clone(), json!({"integerValue": "1"}));
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, &format!("odd/{id}"), Value::Object(fields));
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "odd");
    rig.click(&mut stage, "RadioButton", "Tree");
    let copy = |stage: &mut Stage<AppView>, start: &str| {
        let cell = stage.tree().starting("GridCell", start);
        stage.click(&cell);
        rig.press(stage, "secondary-c");
        stage.clipboard().unwrap()
    };
    assert_eq!(copy(&mut stage, "doc"), id);
    rig.press(&mut stage, "right");
    assert_eq!(copy(&mut stage, "a□b"), name);
    assert_eq!(copy(&mut stage, "nnn"), long);
    menu_of(&rig, &mut stage, "GridCell", "a□b");
    rig.click(&mut stage, "MenuItem", "Copy the name");
    assert_eq!(stage.clipboard().unwrap(), name);
}

#[test]
fn the_question_before_a_large_read_says_what_it_is_about() {
    covers!(UI: "PRD-015");
    // The digits of a large count are grouped as everywhere.
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for number in 0..1_100 {
            firestore.put(DEFAULT, &format!("logs/{number:04}"), json!({}));
        }
    });
    rig.set("behavior.firestore_page_size", 1_000);
    rig.set("safety.large_read_items", 1_050);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "logs");
    rig.click(&mut stage, "Button", "Load more");
    crate::say::assert_says(&mut stage, "Read so far: 1,000");
    drop(stage);

    let rig = stocked();
    rig.network.emulated(|firestore| {
        for number in 0..90 {
            firestore.put(DEFAULT, &format!("logs/{number:02}"), json!({}));
        }
    });
    rig.set("safety.large_read_items", 60);
    let mut stage = rig.mount(first());
    // The navigator asks about the orders while the tab shows the teams.
    collection(&rig, &mut stage, "teams");
    unfold(&rig, &mut stage, "orders");
    to_load_more(&rig, &mut stage);
    rig.press(&mut stage, "enter");
    let asks = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let dialog = tree
            .nodes
            .iter()
            .find(|it| it.role.ends_with("Dialog"))
            .unwrap()
            .clone();
        tree.nodes
            .iter()
            .filter(|it| it.id == dialog.id || tree.is_inside(it, &dialog))
            .map(|it| format!("{} {}\n", it.name, it.description))
            .collect::<String>()
    };
    let said = asks(&mut stage);
    for part in [
        "Shop, live",
        "Production",
        "Database: (default)",
        "Collection: orders",
        "Read so far: 50",
        "up to 50 documents",
        "100 documents read, each billed as one read",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert!(!said.contains("byte"), "nothing estimates them: {said}");
    stage.press("escape");
    rig.settle(&mut stage);

    rig.click(&mut stage, "Button", "Home");
    browse(&rig, &mut stage, "On this machine");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "logs");
    rig.click(&mut stage, "Button", "Load more");
    let said = asks(&mut stage);
    assert!(said.contains("On this machine") && said.contains("Collection: logs"));
    assert!(!said.contains("billed"), "{said}");
}

/// The positions, the number of items and whether more may exist; no count is taken yet (FS-010).
#[test]
fn a_navigator_of_ten_thousand_documents_builds_what_is_in_view() {
    covers!(UI: "UX-128");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for number in 0..10_000 {
            firestore.put(DEFAULT, &format!("many/{number:05}"), json!({}));
        }
    });
    rig.set("behavior.firestore_page_size", 1_000);
    rig.set("safety.large_read_items", 1_000_000);
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    unfold(&rig, &mut stage, "many");
    for first_new in (1_000..10_000).step_by(1_000) {
        for _ in 0..3 {
            rig.settle(&mut stage);
        }
        to_load_more(&rig, &mut stage);
        rig.press(&mut stage, "enter");
        for _ in 0..3 {
            rig.settle(&mut stage);
        }
        assert_eq!(held(&mut stage), format!("{first_new:05}"));
        if first_new < 9_000 {
            let tree = stage.node("Tree", "What the connection holds");
            assert_eq!(tree.description, "More may exist than is loaded here.");
        }
    }
    let built = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let count = tree.all("TreeItem").count();
        assert!((10..90).contains(&count), "{count} items are built");
        assert!(tree.all("TreeItem").all(|it| it.set_size > Some(10_000)));
    };
    built(&mut stage);
    let description = stage.node("Tree", "What the connection holds").description;
    assert_eq!(description, "What is open is loaded in full.");
    // The item with the focus is there and in view wherever the keys lead.
    let in_view = |stage: &mut Stage<AppView>| {
        stage.settle();
        let tree = stage.tree();
        let [_, top, _, bottom] = tree.focused().unwrap().bounds.unwrap();
        assert!(top >= 0.0 && bottom <= 800.0, "{top} to {bottom}");
    };
    for (key, name) in [
        ("home", "Overview"),
        ("end", "Firebase"),
        ("home", "Overview"),
    ] {
        rig.press(&mut stage, key);
        if name == "Overview" {
            assert_eq!(held(&mut stage), name);
        }
        in_view(&mut stage);
        built(&mut stage);
    }
    // Scrolling shows other items and leaves the focus where it is.
    stage.scroll((100.0, 400.0), (0.0, -120_000.0));
    for _ in 0..3 {
        stage.settle();
    }
    let shown = items(&mut stage);
    assert!(
        shown
            .iter()
            .any(|it| it.starts_with("04") || it.starts_with("05")),
        "{shown:?}"
    );
    built(&mut stage);
}

#[test]
fn the_details_of_six_thousand_fields_build_what_is_in_view() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut fields = Map::new();
    for number in 0..6_000 {
        // Values of one line and of many, so that the heights differ.
        let text = "line\n".repeat(number % 4);
        fields.insert(
            format!("f{number:04}"),
            json!({"stringValue": format!("{number} {text}")}),
        );
    }
    let team = json!({"referenceValue":
        format!("projects/{PROJECT}/databases/(default)/documents/teams/blue")});
    for name in ["f0002", "f3000", "f5999"] {
        fields.insert(name.to_owned(), team.clone());
    }
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "wide/one", Value::Object(fields)));
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "wide");
    for _ in 0..200 {
        rig.settle(&mut stage);
    }
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "one", Modifiers::none());
    let named = |stage: &mut Stage<AppView>| {
        stage.settle();
        let tree = stage.tree();
        let panel = tree.all("Complementary").next().unwrap().clone();
        let inside = tree.all("Label").filter(|it| tree.is_inside(it, &panel));
        let names: Vec<String> = inside
            .filter(|it| it.set_size == Some(6_000))
            .map(|it| it.name.clone())
            .collect();
        assert!((5..60).contains(&names.len()), "{} fields", names.len());
        names
    };
    let shown = named(&mut stage);
    assert_eq!(shown[..2], ["f0000", "f0001"]);
    // Tab goes from one reference to the next, however far away, and back.
    let filter = stage.node("SearchInput", "Filter fields and values");
    stage.click(&filter);
    let mut seen = Vec::new();
    for _ in 0..3 {
        for _ in 0..6 {
            rig.press(&mut stage, "tab");
            if held(&mut stage).starts_with("Open ") && held(&mut stage).contains("teams/blue") {
                break;
            }
        }
        let _ = named(&mut stage);
        let tree = stage.tree();
        let button = tree.focused().unwrap();
        let field = tree
            .all("Label")
            .find(|it| it.set_size.is_some() && tree.is_inside(button, it))
            .unwrap();
        seen.push(field.name.clone());
        let [_, top, _, bottom] = button.bounds.unwrap();
        assert!(top >= 0.0 && bottom <= 800.0, "{top} to {bottom}");
    }
    assert_eq!(seen, ["f0002", "f3000", "f5999"]);
}

#[test]
fn the_panel_of_the_databases_goes_with_its_connection() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.press(&mut stage, "secondary-shift-p");
    assert!(stage.tree().find("Dialog", "Databases").is_some());
    let kept = rig.connections();
    let shop = kept.iter().find(|view| view.name == "Shop, live").unwrap();
    let params = RemoveParams {
        connection: shop.id.clone(),
    };
    rig.call_confirming::<Remove>(params, "Shop, live").unwrap();
    rig.settle(&mut stage);
    assert!(stage.tree().find("Dialog", "Databases").is_none());
    // The keyboard still works: the focus is somewhere.
    rig.press(&mut stage, "tab");
    assert!(stage.tree().focused().is_some());
}

#[test]
fn the_list_of_the_databases_follows_what_is_typed() {
    covers!(UI: "CON-114");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-shift-p");
    let listed = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let dialog = tree.get("Dialog", "Databases").clone();
        let rows = tree.all("Button").filter(|it| tree.is_inside(it, &dialog));
        let names = rows.map(|it| it.name.split(',').next().unwrap().to_owned());
        names
            .filter(|it| [DEFAULT, "reports", "old-books"].contains(&it.as_str()))
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(&mut stage).len(), 3);
    let _ = asked(&rig);
    rig.click(&mut stage, "TextInput", "Database ID");
    stage.enter("rep");
    rig.settle(&mut stage);
    assert_eq!(listed(&mut stage), ["reports"]);
    stage.enter("x");
    rig.settle(&mut stage);
    assert_eq!(listed(&mut stage), Vec::<String>::new());
    assert!(says(&mut stage, "No database in the list matches"));
    assert_eq!(asked(&rig), 0);
    // The keyboard alone picks what is left.
    rig.press(&mut stage, "backspace");
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "reports");
}

/// Of the row, that the narrowest width loses nothing of where a document is.
#[test]
fn a_narrow_document_names_its_database() {
    covers!(UI: "PRD-009");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    assert!(!says(&mut stage, "In the database"));
    rig.adapt(&mut stage, window(360.0, 760.0));
    assert!(says(&mut stage, "In the database (default)"));
}

#[test]
fn a_refusal_names_who_answered() {
    covers!(UI: "FS-051");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "On this machine");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Invalid);
    rig.click(&mut stage, "TreeItem", "drafts");
    let tree = stage.tree();
    let said: Vec<_> = tree.all("Alert").map(|it| it.name.clone()).collect();
    assert!(
        said.iter()
            .any(|it| it.contains("The emulator answered: The request was refused.")),
        "{said:?}"
    );
    assert!(!says(&mut stage, "Google"));
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Invalid);
    rig.click(&mut stage, "Button", "Home");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Invalid);
    rig.click(&mut stage, "TreeItem", "users");
    assert!(says(
        &mut stage,
        "Google answered: The request was refused."
    ));
}

#[test]
fn no_name_for_assistive_technology_is_as_long_as_a_value() {
    covers!(UI: "FS-026");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        let long = json!({"s": {"stringValue": format!("<b>{}", "y".repeat(300_000))}});
        firestore.put(DEFAULT, "huge/one", long);
    });
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "huge");
    for view in ["Table", "Tree", "JSON"] {
        rig.click(&mut stage, "RadioButton", view);
        if view == "Tree" {
            let one = stage.tree().starting("GridCell", "one");
            stage.click(&one);
            rig.press(&mut stage, "right");
        }
        let tree = stage.tree();
        let said = |it: &firecraft_testkit::gui::Node| it.name.len().max(it.description.len());
        let longest = tree.nodes.iter().map(said).max().unwrap();
        assert!(longest < 5_000, "{view}: {longest}");
        // The markup is text like any other.
        let inert = |it: &firecraft_testkit::gui::Node| it.name.contains("<b>yyy");
        assert!(tree.nodes.iter().any(inert), "{view}");
    }
}

#[test]
fn the_filter_says_that_it_searches_what_is_loaded() {
    covers!(UI: "UX-161");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "teams");
    unfold(&rig, &mut stage, "orders");
    rig.click(&mut stage, "SearchInput", "Filter the navigator");
    // Below what fits, "Load more" stays.
    stage.enter("004");
    rig.settle(&mut stage);
    let shown = items(&mut stage);
    assert!(shown.contains(&"0049".to_owned()), "{shown:?}");
    assert!(shown.contains(&"Load more".to_owned()), "{shown:?}");
    assert!(!shown.contains(&"teams".to_owned()), "{shown:?}");
    // The hundredth document exists and is not loaded.
    stage.enter("999");
    rig.settle(&mut stage);
    assert!(says(&mut stage, "Nothing matches among what is loaded."));
    assert!(says(
        &mut stage,
        "There is more below items that do not match."
    ));
}

#[test]
fn trying_again_in_the_navigator_keeps_the_focus_at_what_it_loads() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mood = |mood: Mood| rig.network.firestore(|firestore| firestore.mood = mood);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "teams");
    // Presses "Try again" and looks at the focus while it loads and after it.
    let again = |stage: &mut Stage<AppView>| {
        mood(Mood::Answers);
        let again = stage.tree().starting("TreeItem", "Try again");
        rig.network.gate.hold();
        stage.click(&again);
        rig.settle(stage);
        assert_eq!(held(stage), "Loading");
        rig.network.gate.release();
        for _ in 0..3 {
            rig.settle(stage);
        }
        held(stage)
    };
    mood(Mood::Refuses);
    unfold(&rig, &mut stage, "orders");
    assert_eq!(again(&mut stage), "0000");
    let [_, top, _, bottom] = stage.tree().focused().unwrap().bounds.unwrap();
    assert!(top >= 0.0 && bottom <= 800.0, "{top} to {bottom}");

    // A next page.
    to_load_more(&rig, &mut stage);
    mood(Mood::Refuses);
    rig.press(&mut stage, "enter");
    assert_eq!(again(&mut stage), "0050");

    // A refresh of a list that has no more: the focus goes no further than its last document.
    // Left goes to the collection, and closes it.
    rig.press(&mut stage, "left");
    rig.press(&mut stage, "left");
    assert_eq!(held(&mut stage), "orders");
    unfold(&rig, &mut stage, "users");
    mood(Mood::Refuses);
    menu_of(&rig, &mut stage, "TreeItem", "users");
    rig.click(&mut stage, "MenuItem", "Refresh");
    let shown = items(&mut stage).join(" | ");
    assert!(shown.contains("The list was not refreshed"), "{shown}");
    let documents = ids_below(&mut stage, "users");
    assert_eq!(again(&mut stage), *documents.last().unwrap());
    assert!(!items(&mut stage).join(" | ").contains("not refreshed"));
}

/// The items right below the collection `name` in the navigator.
fn ids_below(stage: &mut Stage<AppView>, name: &str) -> Vec<String> {
    let tree = stage.tree();
    let from = tree.all("TreeItem").skip_while(|it| it.name != name);
    let mut from = from.peekable();
    let level = from.peek().unwrap().level;
    from.skip(1)
        .take_while(|it| it.level > level)
        .filter(|it| !it.name.contains(' '))
        .map(|it| it.name.clone())
        .collect()
}

/// A collection with a document of 600 fields of unequal height, whose details are open.
fn long_details(rig: &Rig) -> Stage<AppView> {
    let mut fields = Map::new();
    for number in 0..600_usize {
        let text = "line\n".repeat(number.wrapping_mul(7) % 9);
        fields.insert(
            format!("f{number:04}"),
            json!({"stringValue": format!("{number} {text}")}),
        );
    }
    let team = json!({"referenceValue":
        format!("projects/{PROJECT}/databases/(default)/documents/teams/blue")});
    fields.insert("f0300".to_owned(), team);
    rig.network.firestore(|firestore| {
        firestore.put(DEFAULT, "wide/one", Value::Object(fields));
        for number in 0..60 {
            firestore.put(DEFAULT, &format!("wide/z{number:02}"), json!({}));
        }
    });
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "wide");
    for _ in 0..30 {
        rig.settle(&mut stage);
    }
    rig.click(&mut stage, "Button", "Details");
    select(rig, &mut stage, "one", Modifiers::none());
    stage
}

/// The names of the fields in view in the details, with where each begins and ends.
fn fields_in_view(stage: &mut Stage<AppView>) -> Vec<(String, f32, f32)> {
    let tree = stage.tree();
    let panel = tree.all("Complementary").next().unwrap().bounds.unwrap();
    tree.all("Label")
        .filter(|it| it.set_size == Some(600))
        .map(|it| {
            let [_, top, _, bottom] = it.bounds.unwrap();
            (it.name.clone(), top, bottom)
        })
        .filter(|(_, _, bottom)| *bottom > panel[1] + 90.0 && *bottom <= panel[3] + 1.0)
        .collect()
}

/// That the same fields are in view where they were. The panel grows and shrinks with the lines
/// around it, and a part of a pixel is drawn as a whole one or none.
fn assert_in_place(now: &[(String, f32, f32)], before: &[(String, f32, f32)]) {
    assert_eq!(now.len(), before.len());
    for (now, before) in now.iter().zip(before) {
        assert_eq!(now.0, before.0);
        assert!((now.1 - before.1).abs() <= 1.0, "{now:?} {before:?}");
    }
}

const IN_DETAILS: (f32, f32) = (1_100.0, 450.0);

#[test]
fn the_details_stay_where_they_are_while_they_show_the_same_document() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = long_details(&rig);
    let to_the_link = |stage: &mut Stage<AppView>| {
        let filter = stage.node("SearchInput", "Filter fields and values");
        stage.click(&filter);
        for _ in 0..8 {
            rig.press(stage, "tab");
            if held(stage).contains("teams/blue") {
                return;
            }
        }
        panic!("no button for the reference");
    };
    to_the_link(&mut stage);
    // The page is on its way while the button has the focus.
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Load more");
    to_the_link(&mut stage);
    let before = fields_in_view(&mut stage);
    assert!(before.iter().any(|(name, _, _)| name == "f0300"));
    rig.network.gate.release();
    for _ in 0..10 {
        rig.settle(&mut stage);
    }
    assert!(says(&mut stage, "61 documents, all loaded"));
    assert!(held(&mut stage).contains("teams/blue"));
    assert_in_place(&fields_in_view(&mut stage), &before);

    // Another order of the rows, in which this one is the last.
    let id = stage.tree().starting("ColumnHeader", "ID");
    for _ in 0..2 {
        stage.click(&id);
        rig.settle(&mut stage);
    }
    let rows = ids(&mut stage);
    assert!(rows[0].starts_with('z'), "{rows:?}");
    assert_in_place(&fields_in_view(&mut stage), &before);
    // Another document is shown from its start.
    select(&rig, &mut stage, &rows[0], Modifiers::none());
    assert!(!says(&mut stage, "f0300"));
    stage.click(&id);
    rig.settle(&mut stage);
    select(&rig, &mut stage, "one", Modifiers::none());
    assert_eq!(fields_in_view(&mut stage)[0].0, "f0000");
}

#[test]
fn one_jump_leads_to_the_end_of_the_details() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = long_details(&rig);
    stage.scroll(IN_DETAILS, (0.0, -900_000.0));
    for _ in 0..8 {
        stage.settle();
    }
    let (last, _, _) = fields_in_view(&mut stage).pop().unwrap();
    assert_eq!(last, "f0599");
    // And the way back is free.
    stage.scroll(IN_DETAILS, (0.0, 150.0));
    for _ in 0..8 {
        stage.settle();
    }
    let (last, _, _) = fields_in_view(&mut stage).pop().unwrap();
    assert_ne!(last, "f0599");
}

/// While a request waits before it is sent again, the tab says why and how long.
#[test]
fn a_tab_says_that_a_request_waits_and_the_navigator_does_too() {
    covers!(UI: "ARC-052");
    const WHY: &str = "Google refused the request because of a limit or a quota.";
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Busy);
    rig.click(&mut stage, "Button", "Refresh");
    let line = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let line = tree.all("Status").find(|it| it.name.starts_with(WHY));
        line.cloned()
    };
    let shown = line(&mut stage).unwrap();
    assert!(shown.name.contains("Attempt 2 of 5 follows within"));
    pictures(&rig, &mut stage, "firestore-waiting", true);
    rig.click(&mut stage, "Button", "Stop");
    assert!(line(&mut stage).is_none());
}
