//! The menus of what Firestore holds, complete for each kind of thing, and the command palette,
//! which offers what they do.

use std::collections::BTreeSet;

use firecraft_engine::commands::connections::{AddResource, AddResourceParams, SetReadOnlyMark};
use firecraft_engine::connections::view::ResourceKindName;
use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::editing::{has, held};
use crate::firestore::{DEFAULT, browse, collection, menu_of, says, select, stocked, tabs};
use crate::library::{listed, older, save};
use crate::pictures::{first, pictures};
use crate::querying::{building, last, types};
use crate::rig::{Rig, window};
use crate::several::{peopled, result};

fn open_items(stage: &mut Stage<AppView>) -> Vec<Node> {
    let tree = stage.tree();
    // What is chosen already is nothing to choose.
    let others = tree.all("MenuItemRadio");
    let others = others.filter(|it| it.toggled.as_deref() != Some("True"));
    tree.all("MenuItem").chain(others).cloned().collect()
}

/// The entries of the open menu that can be chosen, those of its inner menus among them.
pub fn usable(rig: &Rig, stage: &mut Stage<AppView>) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    let outer = open_items(stage);
    let names: BTreeSet<String> = outer.iter().map(|it| it.name.clone()).collect();
    for entry in outer.iter().filter(|it| !it.disabled) {
        if entry.expanded.is_none() {
            all.insert(entry.name.clone());
            continue;
        }
        rig.click(stage, "MenuItem", &entry.name);
        let inner = open_items(stage).into_iter();
        let inner = inner.filter(|it| !it.disabled && !names.contains(&it.name));
        let inner: Vec<String> = inner.map(|it| it.name).collect();
        assert!(!inner.is_empty(), "{} opens nothing", entry.name);
        all.extend(inner);
        rig.press(stage, "left");
    }
    all
}

/// The words of `text` without the signs around them.
fn words_of(text: &str) -> Vec<String> {
    let words = text.split_whitespace();
    let words = words.map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()));
    words
        .map(str::to_lowercase)
        .filter(|it| !it.is_empty())
        .collect()
}

/// That the palette, opened over what is in front, offers each of `entries`: under a title that
/// holds all its words, whatever name it adds.
pub fn palette_offers(rig: &Rig, stage: &mut Stage<AppView>, entries: &BTreeSet<String>) {
    assert!(entries.len() > 2, "{entries:?}");
    rig.press(stage, "secondary-k");
    // Commands alone, for as long as it is open.
    stage.enter(">");
    for entry in entries {
        stage.press("secondary-a");
        stage.enter(entry.trim_end_matches('…'));
        rig.settle(stage);
        let tree = stage.tree();
        let titles: Vec<String> = tree
            .all("ListBoxOption")
            .map(|it| it.name.clone())
            .collect();
        let words = words_of(entry);
        let is_there = titles.iter().any(|title| {
            let title = words_of(title);
            words.iter().all(|word| title.contains(word))
        });
        assert!(is_there, "{entry} is not in the palette: {titles:#?}");
    }
    rig.press(stage, "secondary-k");
}

/// Unfolds the item `name` of the navigator.
pub fn unfold(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let item = stage.node("TreeItem", name);
    let [left, top, _, _] = item.bounds.unwrap();
    let level = u16::try_from(item.level.unwrap()).unwrap();
    stage.click_at((left + 11.0 + 14.0 * (f32::from(level) - 1.0), top + 12.0));
    rig.settle(stage);
}

/// The navigator with the documents of `users` unfolded, and the tab of the database in front.
pub fn unfolded(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    browse(rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    unfold(rig, &mut stage, "users");
    stage
}

/// Opens the menu of the row that starts with `id`, in the column of `cell`.
fn cell_menu(rig: &Rig, stage: &mut Stage<AppView>, cell: &str) {
    select(rig, stage, cell, Modifiers::none());
    menu_of(rig, stage, "GridCell", cell);
}

pub fn closes(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.press(stage, "escape");
    assert!(open_items(stage).is_empty());
}

#[test]
fn every_entry_of_a_menu_of_the_navigator_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = stocked();
    let mut stage = unfolded(&rig);
    for item in [DEFAULT, "users", "ada"] {
        menu_of(&rig, &mut stage, "TreeItem", item);
        let entries = usable(&rig, &mut stage);
        closes(&rig, &mut stage);
        // Closing the menu gave the focus back to the item.
        palette_offers(&rig, &mut stage, &entries);
    }
}

#[test]
fn a_database_is_marked_and_taken_off_the_list_from_its_menus_and_the_palette() {
    covers!(UI: "UX-028", "SEC-110", "CON-042");
    let rig = stocked();
    let mut shop = rig.connections().into_iter();
    let shop = shop.find(|it| it.name == "Shop, live").unwrap().id;
    rig.call::<AddResource>(AddResourceParams {
        connection: shop.clone(),
        kind: ResourceKindName::FirestoreDatabase,
        name: "archive".to_owned(),
    })
    .unwrap();
    let marked = |rig: &Rig| {
        let views = rig.connections();
        let view = views.iter().find(|it| it.id == shop).unwrap();
        let one = view.resources.iter().find(|it| it.name == "archive");
        one.map(|it| it.read_only)
    };
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    browse(&rig, &mut stage, "Shop, live");
    menu_of(&rig, &mut stage, "TreeItem", "archive");
    let entries = usable(&rig, &mut stage);
    for entry in ["Mark as read-only", "Take off the list"] {
        assert!(entries.contains(entry), "{entries:?}");
    }
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
    menu_of(&rig, &mut stage, "TreeItem", "archive");
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    assert_eq!(marked(&rig), Some(true));

    // Its own tab offers the same, and so does the palette over it.
    rig.click(&mut stage, "TreeItem", "archive");
    rig.click(&mut stage, "Button", "Actions for archive");
    let entries = usable(&rig, &mut stage);
    assert!(
        entries.contains("Remove the read-only mark…"),
        "{entries:?}"
    );
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
    rig.press(&mut stage, "secondary-k");
    stage.enter(">take off the list");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Dialog", "Take archive off the list?"));
    assert_eq!(marked(&rig), Some(true), "it asks first");
    rig.confirm(&mut stage);
    assert_eq!(marked(&rig), None);
}

#[test]
fn every_entry_of_a_menu_of_a_cell_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    // A value and a reference; the ID is met in the tree.
    for cell in ["Berto Example", "teams/blue"] {
        cell_menu(&rig, &mut stage, cell);
        let entries = usable(&rig, &mut stage);
        closes(&rig, &mut stage);
        palette_offers(&rig, &mut stage, &entries);
    }
}

#[test]
fn every_entry_of_a_menu_of_a_column_and_of_a_place_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "ColumnHeader", "name");
    let entries = usable(&rig, &mut stage);
    closes(&rig, &mut stage);
    select(&rig, &mut stage, "Berto Example", Modifiers::none());
    palette_offers(&rig, &mut stage, &entries);
    // The database, as a part of the path.
    let part = last(&mut stage, "Button", "Database (default)");
    stage.click_with(part.middle(), MouseButton::Right, Modifiers::none());
    rig.settle(&mut stage);
    let entries = usable(&rig, &mut stage);
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
}

#[test]
fn every_entry_of_a_menu_of_a_document_in_the_path_is_in_the_palette() {
    covers!(UI: "UX-028", "UX-314");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "List subcollections");
    rig.click(&mut stage, "Button", "Collection orders");
    // None of its documents is selected, whose menu has the same entries.
    menu_of(&rig, &mut stage, "Button", "Document ada");
    let entries = usable(&rig, &mut stage);
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
}

#[test]
fn every_entry_of_a_menu_of_a_collection_and_of_its_query_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = stocked();
    let mut stage = building(&rig);
    for menu in ["Actions for users", "Actions for the query"] {
        rig.click(&mut stage, "Button", menu);
        let entries = usable(&rig, &mut stage);
        closes(&rig, &mut stage);
        palette_offers(&rig, &mut stage, &entries);
    }
}

#[test]
fn every_entry_of_a_menu_of_the_tree_and_the_text_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "Tree");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "right");
    for node in ["ada", "age", "team"] {
        cell_menu(&rig, &mut stage, node);
        let entries = usable(&rig, &mut stage);
        closes(&rig, &mut stage);
        palette_offers(&rig, &mut stage, &entries);
    }
    // The document in a tab of its own, and its fields.
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    cell_menu(&rig, &mut stage, "age");
    let entries = usable(&rig, &mut stage);
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
    rig.click(&mut stage, "Button", "Actions for ada");
    let entries = usable(&rig, &mut stage);
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
}

#[test]
fn every_entry_of_a_menu_of_what_is_kept_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = stocked();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Run");
    save(&rig, &mut stage, "Older", "People");
    for item in ["People", "Older"] {
        menu_of(&rig, &mut stage, "TreeItem", item);
        let entries = usable(&rig, &mut stage);
        closes(&rig, &mut stage);
        palette_offers(&rig, &mut stage, &entries);
    }
    rig.click(&mut stage, "RadioButton", "History");
    let run = listed(&mut stage).remove(0);
    let run = last(&mut stage, "Button", &format!("Actions for {run}"));
    stage.click(&run);
    rig.settle(&mut stage);
    let entries = usable(&rig, &mut stage);
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
}

#[test]
fn every_entry_of_a_menu_of_a_result_of_several_databases_is_in_the_palette() {
    covers!(UI: "UX-028", "FS-301");
    let rig = peopled();
    let mut stage = result(&rig);
    let cell = stage.tree().starting("GridCell", "ada").clone();
    stage.click(&cell);
    rig.settle(&mut stage);
    menu_of(&rig, &mut stage, "GridCell", "ada");
    let entries = usable(&rig, &mut stage);
    closes(&rig, &mut stage);
    palette_offers(&rig, &mut stage, &entries);
}

#[test]
fn what_cannot_be_written_is_offered_with_the_reason() {
    covers!(UI: "FS-301");
    let rig = stocked();
    let shop = rig
        .connections()
        .into_iter()
        .find(|it| it.name == "Shop, live");
    let id = shop.unwrap().id;
    let mark = serde_json::from_value(json!({
        "connection": id, "kind": "firestore_database", "name": "(default)", "read_only": true,
    }))
    .unwrap();
    rig.call_elsewhere::<SetReadOnlyMark>(mark, "").unwrap();
    let mut stage = unfolded(&rig);
    let writes = [
        ("users", vec!["New document…"]),
        (
            "ada",
            vec![
                "Duplicate the document…",
                "Add a collection…",
                "Delete the document…",
            ],
        ),
        (DEFAULT, vec!["Add a collection…"]),
    ];
    for (item, entries) in writes {
        menu_of(&rig, &mut stage, "TreeItem", item);
        for entry in entries {
            let entry = stage.node("MenuItem", entry);
            assert!(entry.disabled, "{}", entry.name);
            assert!(
                entry.description.contains("read-only"),
                "{}",
                entry.description
            );
        }
        closes(&rig, &mut stage);
    }
    rig.click(&mut stage, "TreeItem", "users");
    rig.adapt(&mut stage, window(2_400.0, 1_000.0));
    cell_menu(&rig, &mut stage, "Ada Example");
    for entry in [
        "Edit the value",
        "Change the type…",
        "Rename the field in this document…",
        "Remove the field from this document…",
    ] {
        assert!(stage.node("MenuItem", entry).disabled, "{entry}");
    }
}

#[test]
fn a_document_of_the_navigator_is_read_before_something_is_done_with_it() {
    covers!(UI: "FS-301", "FS-090", "FS-091");
    let rig = stocked();
    let mut stage = unfolded(&rig);
    let act = |stage: &mut Stage<AppView>, item: &str, entry: &str| {
        menu_of(&rig, stage, "TreeItem", item);
        let entry = stage.node("MenuItem", entry);
        assert!(entry.description.contains("which is one read"));
        rig.network.forget_sent();
        stage.click(&entry);
        rig.settle(stage);
    };
    act(&mut stage, "berto", "Copy as plain JSON, which loses types");
    assert_eq!(tabs(&mut stage), ["Shop, live", "berto"]);
    let copied: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    assert_eq!(copied["age"], json!(41));
    let read = rig.network.sent();
    assert_eq!(
        read.iter().filter(|it| it.ends_with(":batchGet")).count(),
        1,
        "{read:?}"
    );

    act(&mut stage, "chidi", "Duplicate the document…");
    assert!(has(&mut stage, "Dialog", "Duplicate chidi"));
    rig.press(&mut stage, "escape");
    act(&mut stage, "dana", "Delete the document…");
    assert!(has(&mut stage, "AlertDialog", "Delete dana?"));
    assert_eq!(rig.network.commits(), 0, "it asks first");
    rig.confirm(&mut stage);
    assert_eq!(held(&rig, "users/dana"), None);

    // One that went meanwhile is not mistaken for another.
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/emil"));
    act(&mut stage, "emil", "Delete the document…");
    assert!(says(
        &mut stage,
        "There is no document at this path, so nothing was done."
    ));
    assert_eq!(rig.network.commits(), 1);
}

#[test]
fn a_query_starts_after_a_document_of_the_navigator() {
    covers!(UI: "FS-207");
    let rig = stocked();
    let mut stage = unfolded(&rig);
    menu_of(&rig, &mut stage, "TreeItem", "dana");
    rig.network.forget_sent();
    rig.click(&mut stage, "MenuItem", "Start after this document");
    assert_eq!(tabs(&mut stage).last().unwrap(), "users");
    assert_eq!(
        rig.network.sent(),
        Vec::<String>::new(),
        "it waits for the user"
    );
    rig.click(&mut stage, "Button", "Run");
    let shown = crate::firestore::ids(&mut stage);
    assert_eq!(shown, ["emil", "fumiko", "ghost"]);
}

#[test]
fn a_field_is_changed_from_its_own_menu() {
    covers!(UI: "FS-301", "FS-084", "FS-085", "FS-095");
    let rig = stocked();
    let mut stage = rig.mount(window(1_920.0, 1_200.0));
    collection(&rig, &mut stage, "users");
    cell_menu(&rig, &mut stage, "41");
    rig.click(&mut stage, "MenuItem", "Rename the field in this document…");
    let name = stage.tree().get("TextInput", "New name").clone();
    stage.click(&name);
    types(&rig, &mut stage, "years");
    rig.confirm(&mut stage);
    if has(&mut stage, "Dialog", "Rename a field in 1 document?") {
        rig.confirm(&mut stage);
    }
    let berto = held(&rig, "users/berto").unwrap();
    assert_eq!(berto["years"], json!({"integerValue": "41"}));
    assert!(berto.get("age").is_none());
    assert!(
        held(&rig, "users/ada").unwrap().get("age").is_some(),
        "no other"
    );

    // In the tree, below a map; an item of an array is changed with its document.
    rig.click(&mut stage, "RadioButton", "Tree");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "right");
    for field in ["address", "tags"] {
        select(&rig, &mut stage, field, Modifiers::none());
        rig.press(&mut stage, "right");
    }
    cell_menu(&rig, &mut stage, "early");
    let remove = stage.node("MenuItem", "Remove the field from this document…");
    assert!(remove.disabled && remove.description.contains("in an array"));
    closes(&rig, &mut stage);
    cell_menu(&rig, &mut stage, "city");
    rig.click(&mut stage, "MenuItem", "Change the type…");
    let tree = stage.tree();
    let options: Vec<&str> = tree
        .all("ListBoxOption")
        .map(|it| it.name.as_str())
        .collect();
    assert!(options.contains(&"Integer"), "{options:?}");
    let list = tree.all("ComboBox").find(|it| it.expanded == Some(true));
    assert_eq!(list.unwrap().name, "Type of address.city");
}

#[test]
fn a_collection_is_added_with_its_first_document() {
    covers!(UI: "FS-219");
    let rig = stocked();
    let mut stage = unfolded(&rig);
    menu_of(&rig, &mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "MenuItem", "Add a collection…");
    assert!(says(
        &mut stage,
        "A collection exists only while it holds a document"
    ));
    let confirm = |stage: &mut Stage<AppView>| {
        rig.click(stage, "Button", "Create");
    };
    for (name, wrong) in [
        ("", "Enter a name for the collection."),
        ("a/b", "The name of a collection cannot hold a slash."),
        ("__mine__", "begin and end with two underscores"),
        ("..", "cannot be one or two dots alone"),
    ] {
        let field = stage.tree().get("TextInput", "Collection ID").clone();
        stage.click(&field);
        stage.press("ctrl-a");
        stage.press("backspace");
        stage.enter(name);
        rig.settle(&mut stage);
        confirm(&mut stage);
        assert!(says(&mut stage, wrong), "{name}");
        assert_eq!(rig.network.commits(), 0);
    }
    let field = stage.tree().get("TextInput", "Collection ID").clone();
    stage.click(&field);
    stage.press("ctrl-a");
    stage.enter("reviews");
    rig.settle(&mut stage);
    let id = last(&mut stage, "TextInput", "Document ID").value;
    confirm(&mut stage);
    assert_eq!(held(&rig, &format!("reviews/{id}")), Some(json!({})));
    assert!(crate::firestore::items(&mut stage).contains(&"reviews".to_owned()));

    // Below a document, whose own tab need not be open.
    menu_of(&rig, &mut stage, "TreeItem", "ada");
    rig.click(&mut stage, "MenuItem", "Add a collection…");
    assert!(says(&mut stage, "Below the document users/ada"));
    let field = stage.tree().get("TextInput", "Collection ID").clone();
    stage.click(&field);
    types(&rig, &mut stage, "carts");
    let id = last(&mut stage, "TextInput", "Document ID").value;
    confirm(&mut stage);
    assert_eq!(
        held(&rig, &format!("users/ada/carts/{id}")),
        Some(json!({}))
    );
}

#[test]
fn a_reference_is_followed_in_a_new_tab() {
    covers!(UI: "FS-204");
    let rig = stocked();
    let mut stage = rig.mount(window(2_400.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    let selected = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.all("Row")
            .filter(|it| it.selected == Some(true))
            .count()
    };
    select(&rig, &mut stage, "berto", Modifiers::none());
    let before = selected(&mut stage);
    // The keyboard is not a Mac's, whatever this machine is; `mac` has the click with Cmd.
    let team = stage.tree().starting("GridCell", "teams/blue").clone();
    stage.click_with(team.middle(), MouseButton::Left, Modifiers::control());
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "blue"]);
    rig.click(&mut stage, "Tab", "users");
    assert_eq!(selected(&mut stage), before, "the click selected nothing");
    // On another value it is a click that selects.
    select(&rig, &mut stage, "Chidi Example", Modifiers::control());
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "blue"]);
    menu_of(&rig, &mut stage, "GridCell", "teams/blue");
    rig.click(
        &mut stage,
        "MenuItem",
        "Open what it refers to in a new tab",
    );
    assert_eq!(tabs(&mut stage), ["Shop, live", "users", "blue", "blue"]);
}

#[test]
fn the_menu_key_opens_the_menu_of_the_data() {
    covers!(UI: "UX-028");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    collection(&rig, &mut stage, "users");
    for view in ["Table", "Tree", "JSON"] {
        rig.click(&mut stage, "RadioButton", view);
        let cell = stage.tree().all("GridCell").next().unwrap().clone();
        stage.click(&cell);
        rig.settle(&mut stage);
        for key in ["menu", "shift-f10"] {
            rig.press(&mut stage, key);
            assert!(!open_items(&mut stage).is_empty(), "{key} in {view}");
            closes(&rig, &mut stage);
        }
    }
}

#[test]
fn a_collection_is_counted_when_the_user_asks() {
    covers!(UI: "FS-010");
    let rig = stocked();
    let mut stage = unfolded(&rig);
    let counts = |rig: &Rig| {
        let sent = rig.network.sent();
        sent.iter()
            .filter(|it| it.contains("runAggregationQuery"))
            .count()
    };
    assert_eq!(counts(&rig), 0, "nothing is counted by itself");
    menu_of(&rig, &mut stage, "TreeItem", "orders");
    rig.click(&mut stage, "MenuItem", "Count the documents");
    assert_eq!(counts(&rig), 1);
    assert!(says(&mut stage, "Documents in orders: 130, as of "));
    let item = stage.node("TreeItem", "orders");
    assert!(
        item.description.starts_with("Counted as of "),
        "{}",
        item.description
    );

    // In a tab it is of what is shown, over the documents, and no run.
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Run");
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Count the documents");
    assert!(says(&mut stage, "Of the query: "));
    assert!(says(&mut stage, "As of "));
    assert!(!says(
        &mut stage,
        "Not of the query whose documents are shown"
    ));
    let group = stage.tree().get("Group", "Totals").clone();
    let tree = stage.tree();
    let number = tree
        .all("Status")
        .find(|it| tree.is_inside(it, &group) && it.name == "Count 3");
    assert!(number.is_some(), "berto, dana and fumiko");
}

#[test]
fn pictures_of_the_menus() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "GridCell", "ada");
    pictures(&rig, &mut stage, "menu-document", false);
    rig.press(&mut stage, "escape");
    menu_of(&rig, &mut stage, "GridCell", "Berto Example");
    pictures(&rig, &mut stage, "menu-cell", false);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Count the documents");
    pictures(&rig, &mut stage, "counted", false);
}

#[test]
fn pictures_of_adding_a_collection() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "Button", "Actions for (default)");
    pictures(&rig, &mut stage, "menu-database", true);
    rig.adapt(&mut stage, first());
    if open_items(&mut stage).is_empty() {
        rig.click(&mut stage, "Button", "Actions for (default)");
    }
    rig.click(&mut stage, "MenuItem", "Add a collection…");
    rig.click(&mut stage, "Button", "Create");
    pictures(&rig, &mut stage, "collection-added", false);
}
