//! Firestore, reading only: the databases and collections in the sidebar, the tabs, the details,
//! copying, the question before a large read and the count of what was read.

use firecraft_engine::commands::connections::{AddEmulator, AddEmulatorParams, SetReadOnlyMark};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::{Documents, Mood};
use firecraft_testkit::gui::{Setup, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::pictures::{ending, everywhere, first, furnished, is_brief, pictures};
use crate::rig::network::Answer;
use crate::rig::{PROJECT, Rig, window};
use crate::say::assert_says;
use crate::shell::{is_sound, is_walked, windows};

pub const DEFAULT: &str = "(default)";

fn person(name: &str, age: i64, born: &str) -> Value {
    json!({
        "name": {"stringValue": name},
        "age": {"integerValue": age.to_string()},
        "active": {"booleanValue": age % 2 == 0},
        "joined": {"timestampValue": born},
        "score": {"doubleValue": f64::from(i32::try_from(age).unwrap()) / 4.0},
        "address": {"mapValue": {"fields": {
            "city": {"stringValue": "Lisbon"},
            "geo": {"geoPointValue": {"latitude": 38.72, "longitude": -9.14}},
        }}},
        "tags": {"arrayValue": {"values": [
            {"stringValue": "early"}, {"stringValue": "newsletter"}]}},
        "team": {"referenceValue":
            format!("projects/{PROJECT}/databases/(default)/documents/teams/blue")},
    })
}

/// A small shop.
pub fn shop(firestore: &mut Documents) {
    firestore.list(PROJECT, DEFAULT, &json!({}));
    firestore.list(
        PROJECT,
        "reports",
        &json!({"locationId": "eur3", "databaseEdition": "ENTERPRISE"}),
    );
    firestore.list(
        PROJECT,
        "old-books",
        &json!({"type": "DATASTORE_MODE", "locationId": "us-east1"}),
    );
    let people = [
        ("ada", "Ada Example", 36, "2024-02-11T09:30:00Z"),
        ("berto", "Berto Example", 41, "2024-03-02T14:05:12.250Z"),
        ("chidi", "Chidi Example", 28, "2024-04-19T07:00:00Z"),
        ("dana", "Dana Example", 52, "2024-06-30T21:45:09Z"),
        ("emil", "Emil Example", 33, "2024-09-01T12:00:00Z"),
        ("fumiko", "Fumiko Example", 47, "2025-01-15T03:20:00Z"),
    ];
    for (id, name, age, born) in people {
        firestore.put(DEFAULT, &format!("users/{id}"), person(name, age, born));
    }
    // A document that lacks fields, holds null and an empty string, and hostile text.
    firestore.put(
        DEFAULT,
        "users/ghost",
        json!({
            "name": {"stringValue": ""},
            "age": {"nullValue": null},
            "note": {"stringValue": "=HYPERLINK(\"http://example.com\")\u{202e}txt.exe"},
        }),
    );
    firestore.put(
        DEFAULT,
        "users/ada/orders/o-1",
        json!({"total": {"doubleValue": 12.5}}),
    );
    firestore.put(
        DEFAULT,
        "teams/blue",
        json!({"title": {"stringValue": "Blue"}}),
    );
    for number in 0..130 {
        firestore.put(
            DEFAULT,
            &format!("orders/{number:04}"),
            json!({"number": {"integerValue": number.to_string()},
                "paid": {"booleanValue": number % 3 == 0}}),
        );
    }
}

/// The projects of [`furnished`] with a small shop in the first.
pub fn stocked() -> Rig {
    let rig = furnished();
    rig.network.firestore(shop);
    rig.network.emulated(|firestore| {
        firestore.put(
            DEFAULT,
            "drafts/one",
            json!({"title": {"stringValue": "First"}}),
        );
    });
    rig
}

pub fn items(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("TreeItem").map(|item| item.name.clone()).collect()
}

/// Opens the project and shows its databases.
pub fn browse(rig: &Rig, stage: &mut Stage<AppView>, project: &str) {
    rig.open_project(stage, project);
    rig.click(stage, "Button", "Open Firestore");
}

/// The tab of the collection `id` of the default database.
pub fn collection(rig: &Rig, stage: &mut Stage<AppView>, id: &str) {
    browse(rig, stage, "Shop, live");
    rig.click(stage, "TreeItem", DEFAULT);
    rig.click(stage, "TreeItem", id);
}

pub fn says(stage: &mut Stage<AppView>, part: &str) -> bool {
    let tree = stage.tree();
    tree.nodes
        .iter()
        .any(|node| node.name.contains(part) || node.description.contains(part))
}

/// Opens the menu of the row of the table that starts with `name`.
pub fn menu_of(rig: &Rig, stage: &mut Stage<AppView>, role: &str, name: &str) {
    let node = stage.tree().starting(role, name);
    stage.click_with(node.middle(), MouseButton::Right, Modifiers::none());
    rig.settle(stage);
}

#[test]
fn pictures_of_a_collection() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    pictures(&rig, &mut stage, "firestore-table", false);
    rig.click(&mut stage, "Button", "Details");
    let row = stage.tree().starting("GridCell", "chidi");
    stage.click(&row);
    rig.settle(&mut stage);
    pictures(&rig, &mut stage, "firestore-details", false);
    rig.click(&mut stage, "RadioButton", "Tree");
    rig.press(&mut stage, "tab");
    pictures(&rig, &mut stage, "firestore-tree", false);
    rig.click(&mut stage, "RadioButton", "JSON");
    pictures(&rig, &mut stage, "firestore-json", false);
}

#[test]
fn pictures_of_a_long_collection() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    pictures(&rig, &mut stage, "firestore-more", true);
    menu_of(&rig, &mut stage, "GridCell", "0002");
    pictures(&rig, &mut stage, "firestore-menu", true);
}

#[test]
fn pictures_of_a_document() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let row = stage.tree().starting("GridCell", "ada");
    stage.click(&row);
    rig.press(&mut stage, "enter");
    pictures(&rig, &mut stage, "firestore-document", false);
}

#[test]
fn pictures_of_a_database() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    pictures(&rig, &mut stage, "firestore-database", false);
}

#[test]
fn pictures_of_refusals() {
    covers!(UI: "UX-046");
    let rig = stocked();
    rig.network
        .firestore(|firestore| firestore.listing = Mood::Refuses);
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    pictures(&rig, &mut stage, "firestore-listing-refused", true);
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    rig.click(&mut stage, "TreeItem", "users");
    pictures(&rig, &mut stage, "firestore-refused", true);
}

/// The navigator with documents unfolded, in windows that show it beside the data, over it and
/// in its place, and what it says when nothing answers or an emulator does.
#[test]
fn pictures_of_the_navigator() {
    covers!(UI: "UX-046");
    let rig = stocked();
    rig.set("network.retry_attempts", 1);
    for setup in everywhere().into_iter().filter(|setup| is_brief(*setup)) {
        let shown = |stage: &mut Stage<AppView>| {
            if stage.tree().find("Navigation", "Navigator").is_none() {
                rig.press(stage, "secondary-b");
            }
        };
        let mut stage = rig.mount(setup);
        browse(&rig, &mut stage, "Shop, live");
        rig.click(&mut stage, "TreeItem", DEFAULT);
        shown(&mut stage);
        rig.click(&mut stage, "TreeItem", "users");
        shown(&mut stage);
        for item in ["users", "ada"] {
            let item = stage.node("TreeItem", item);
            let [left, top, _, _] = item.bounds.unwrap();
            // The chevron, before the icon.
            let inner = f32::from(
                u16::try_from(item.level.unwrap())
                    .unwrap()
                    .saturating_sub(1),
            );
            stage.click_at((left + 11.0 + 14.0 * inner, top + 12.0));
            rig.settle(&mut stage);
        }
        stage.matches(&format!("firestore-navigator-{}", ending(setup)));

        let mut stage = rig.mount(setup);
        browse(&rig, &mut stage, "On this machine");
        stage.matches(&format!("firestore-emulator-{}", ending(setup)));

        let mut stage = rig.mount(setup);
        rig.open_project(&mut stage, "Analytics");
        rig.network.answer(Answer::Unreachable);
        rig.click(&mut stage, "Button", "Test again");
        rig.click(&mut stage, "Button", "Open Firestore");
        stage.matches(&format!("firestore-unreachable-{}", ending(setup)));
        rig.network.answer(Answer::Reachable);
    }
}

#[test]
fn pictures_of_the_questions_and_the_states() {
    covers!(UI: "UX-046");
    let rig = stocked();
    rig.set("safety.large_read_items", 60);
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-shift-p");
    pictures(&rig, &mut stage, "firestore-databases", true);
    stage.press("escape");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "orders");
    rig.click(&mut stage, "Button", "Load more");
    pictures(&rig, &mut stage, "firestore-large-read", true);
    stage.press("escape");
    rig.click(&mut stage, "TreeItem", "users");
    rig.click(&mut stage, "Button", "Back");
    pictures(&rig, &mut stage, "firestore-not-loaded", true);
    rig.click(&mut stage, "TreeItem", "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "List subcollections");
    rig.click(&mut stage, "RadioButton", "Metadata");
    pictures(&rig, &mut stage, "firestore-metadata", true);
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    rig.click(&mut stage, "Button", "Refresh");
    pictures(&rig, &mut stage, "firestore-gone", true);
}

pub fn cells(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("GridCell").map(|cell| cell.name.clone()).collect()
}

/// The IDs of the documents in view, in the order of the rows.
pub fn ids(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let first = tree
        .all("GridCell")
        .map(|cell| cell.column)
        .min()
        .expect("the table has cells");
    tree.all("GridCell")
        .filter(|cell| cell.column == first)
        .map(|cell| cell.name.clone())
        .collect()
}

pub fn select(rig: &Rig, stage: &mut Stage<AppView>, id: &str, modifiers: Modifiers) {
    let cell = stage.tree().starting("GridCell", id);
    stage.click_with(cell.middle(), MouseButton::Left, modifiers);
    rig.settle(stage);
}

pub fn tabs(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("Tab").map(|tab| tab.name.clone()).collect()
}

#[test]
fn opening_firestore_shows_the_databases_and_their_collections() {
    covers!(UI: "FS-001", "FS-005");
    let rig = stocked();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    let asked = |rig: &Rig| {
        let sent = rig.network.sent();
        sent.iter()
            .filter(|sent| sent.starts_with("firestore."))
            .count()
    };
    assert_eq!(asked(&rig), 0, "opening a project asks nothing");
    rig.click(&mut stage, "Button", "Open Firestore");
    assert_eq!(asked(&rig), 1, "{:?}", rig.network.sent());
    let shown = items(&mut stage);
    for database in [DEFAULT, "old-books", "reports"] {
        assert!(shown.contains(&database.to_owned()), "{shown:?}");
    }
    assert!(!shown.contains(&"users".to_owned()));
    // One press shows the database and what it holds, with one request.
    rig.click(&mut stage, "TreeItem", DEFAULT);
    assert_eq!(asked(&rig), 2);
    let shown = items(&mut stage);
    let at = |name: &str| shown.iter().position(|item| item == name);
    assert!(at("orders") < at("teams") && at("teams") < at("users"));
    assert!(says(&mut stage, "nam5"));
    // Folding and unfolding asks nothing again.
    rig.press(&mut stage, "left");
    rig.press(&mut stage, "right");
    assert_eq!(asked(&rig), 2);
}

#[test]
fn documents_and_their_subcollections_unfold_in_the_navigator() {
    covers!(UI: "FS-005", "FS-006");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.press(&mut stage, "right");
    assert!(items(&mut stage).contains(&"ada".to_owned()));
    // The document is reached and unfolded with the keyboard alone.
    rig.press(&mut stage, "down");
    let there = stage.tree().focused().cloned().unwrap();
    assert_eq!(there.name, "ada");
    assert_eq!(there.level, Some(4));
    let before = rig.network.sent().len();
    rig.press(&mut stage, "right");
    assert_eq!(rig.network.sent().len(), before.saturating_add(1));
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "enter");
    assert_eq!(ids(&mut stage), ["o-1"]);
    assert!(says(&mut stage, "Document ada"));
}

#[test]
fn a_long_collection_loads_page_by_page_in_the_navigator() {
    covers!(UI: "FS-006", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.press(&mut stage, "right");
    let of_all = |stage: &mut Stage<AppView>| {
        let here = stage.tree().focused().cloned().unwrap();
        (here.name, here.set_size.unwrap())
    };
    let (_, before) = of_all(&mut stage);
    let sent = rig.network.sent().len();
    // To the last of the 50 documents, and to what is below it.
    for _ in 0..50 {
        rig.press(&mut stage, "down");
    }
    assert_eq!(of_all(&mut stage).0, "0049");
    rig.press(&mut stage, "down");
    assert_eq!(of_all(&mut stage).0, "Load more");
    // While the page is on its way the focus stays where it was, and then it is on the first of
    // the new documents (UX-121).
    rig.network.gate.hold();
    rig.press(&mut stage, "enter");
    assert_eq!(of_all(&mut stage).0, "Loading");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(rig.network.sent().len(), sent.saturating_add(1));
    let after = before.saturating_add(50);
    assert_eq!(of_all(&mut stage), (String::from("0050"), after));
    rig.press(&mut stage, "up");
    assert_eq!(of_all(&mut stage).0, "0049");
}

#[test]
fn filtering_the_navigator_asks_nothing() {
    covers!(UI: "FS-005");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let before = rig.network.sent().len();
    rig.click(&mut stage, "SearchInput", "Filter the navigator");
    stage.enter("ORD");
    rig.settle(&mut stage);
    let shown = items(&mut stage);
    assert!(shown.contains(&"orders".to_owned()), "{shown:?}");
    assert!(shown.contains(&DEFAULT.to_owned()), "what holds it stays");
    assert!(!shown.contains(&"users".to_owned()), "{shown:?}");
    assert!(!shown.contains(&"reports".to_owned()), "{shown:?}");
    assert_eq!(rig.network.sent().len(), before);
}

#[test]
fn refreshing_the_databases_shows_a_new_one_and_marks_one_that_is_gone() {
    covers!(UI: "CON-111", "FS-201");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.network.firestore(|firestore| {
        *firestore = Documents::new();
        firestore.list(PROJECT, DEFAULT, &json!({}));
        firestore.list(PROJECT, "archive", &json!({}));
    });
    menu_of(&rig, &mut stage, "TreeItem", "Firestore");
    rig.click(&mut stage, "MenuItem", "List the databases again");
    let shown = items(&mut stage);
    assert!(shown.contains(&"archive".to_owned()), "{shown:?}");
    assert!(shown.contains(&DEFAULT.to_owned()), "{shown:?}");
    let gone = stage.node("TreeItem", "reports");
    assert!(
        gone.description.contains("no longer lists"),
        "{}",
        gone.description
    );
}

#[test]
fn a_refused_listing_names_the_permission_and_an_id_can_be_typed() {
    covers!(UI: "FS-004");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        firestore.listing = Mood::Refuses;
        firestore.put(DEFAULT, "users/ada", json!({}));
        firestore.put("reports", "daily/one", json!({}));
    });
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    assert!(says(&mut stage, "datastore.databases.list"));
    assert!(items(&mut stage).contains(&DEFAULT.to_owned()));

    // An ID that cannot be one is refused under the field, and nothing is sent.
    rig.click(&mut stage, "TreeItem", "Open a database by its ID");
    let before = rig.network.sent().len();
    rig.click(&mut stage, "TextInput", "Database ID");
    stage.enter("My database");
    rig.press(&mut stage, "enter");
    assert!(says(
        &mut stage,
        "only lower-case letters, digits and hyphens"
    ));
    assert_eq!(rig.network.sent().len(), before);

    rig.press(&mut stage, "secondary-a");
    stage.enter("reports");
    rig.press(&mut stage, "enter");
    assert!(stage.tree().find("Dialog", "Databases").is_none());
    let shown = items(&mut stage);
    assert!(shown.contains(&"daily".to_owned()), "{shown:?}");
    let kept = rig.connections();
    let shop = kept.iter().find(|view| view.name == "Shop, live").unwrap();
    assert!(format!("{:?}", serde_json::to_value(shop).unwrap()).contains("reports"));
}

#[test]
fn a_typed_id_that_opens_nothing_is_not_kept() {
    covers!(UI: "FS-004");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::NoDatabase);
    rig.click(&mut stage, "TreeItem", "Open a database by its ID");
    rig.click(&mut stage, "TextInput", "Database ID");
    stage.enter("mistyped");
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "No database with this ID"));
    let kept = serde_json::to_string(&rig.connections()).unwrap();
    assert!(!kept.contains("mistyped"), "{kept}");
}

#[test]
fn a_database_that_does_not_open_says_why() {
    covers!(UI: "FS-003");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    let before = rig.network.sent().len();
    rig.click(&mut stage, "TreeItem", "old-books");
    assert!(says(&mut stage, "DATASTORE_MODE"));
    assert!(says(&mut stage, "firestore.database_unsupported"));
    assert_eq!(tabs(&mut stage), ["Shop, live"]);
    assert_eq!(rig.network.sent().len(), before, "nothing is sent to it");
}

#[test]
fn a_project_whose_last_test_failed_asks_nothing_until_the_user_does() {
    covers!(UI: "UX-366");
    let rig = stocked();
    // A request that fails is sent again a moment later; here it fails at once.
    rig.set("network.retry_attempts", 1);
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    rig.network.answer(Answer::Unreachable);
    rig.click(&mut stage, "Button", "Test again");
    let before = rig.network.sent().len();
    rig.click(&mut stage, "Button", "Open Firestore");
    assert_eq!(rig.network.sent().len(), before);
    assert!(says(&mut stage, "The last test did not reach Firestore"));
    // It still does not answer, and the navigator says so in place of the databases.
    rig.click(&mut stage, "TreeItem", "Try again");
    assert!(rig.network.sent().len() > before);
    assert!(!items(&mut stage).contains(&"users".to_owned()));
    assert!(says(&mut stage, "Nothing answered"));
    rig.network.answer(Answer::Reachable);
    rig.click(&mut stage, "TreeItem", "Try again");
    assert!(items(&mut stage).contains(&"reports".to_owned()));
}

#[test]
fn an_emulator_offers_what_can_be_opened_and_says_it_makes_any_database() {
    covers!(UI: "FS-173");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "On this machine");
    assert!(
        rig.network
            .sent()
            .iter()
            .all(|sent| !sent.ends_with("/databases"))
    );
    assert!(says(&mut stage, "a mistyped ID opens an empty database"));
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "drafts");
    assert_eq!(ids(&mut stage), ["one"]);
}

#[test]
fn emulators_without_firestore_say_so_and_offer_nothing() {
    covers!(UI: "UX-366");
    let rig = stocked();
    rig.call::<AddEmulator>(AddEmulatorParams {
        project_id: Some(PROJECT.to_owned()),
        name: Some(String::from("Accounts only")),
        authentication: Some(String::from("127.0.0.1:9099")),
        ..Default::default()
    })
    .unwrap();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Accounts only");
    let entry = stage.node("TreeItem", "Firestore");
    assert!(entry.description.contains("names no Firestore emulator"));
    assert_eq!(entry.expanded, None);
    rig.network.forget_sent();
    stage.click(&entry);
    rig.settle(&mut stage);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn what_is_empty_says_so() {
    covers!(UI: "UX-160");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    // A database without a collection, in the navigator and in its tab.
    rig.click(&mut stage, "TreeItem", "reports");
    assert!(items(&mut stage).contains(&"No collections".to_owned()));
    assert_eq!(tabs(&mut stage).last().unwrap(), "reports");
    // A collection whose documents went before it was opened.
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "teams/blue"));
    rig.click(&mut stage, "TreeItem", "teams");
    assert!(says(&mut stage, "No documents"));
}

#[test]
fn a_table_grows_by_pages_and_says_how_far_it_is() {
    covers!(UI: "FS-009", "FS-044");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    assert!(says(&mut stage, "50 documents loaded, more may exist"));
    let top = ids(&mut stage);
    assert_eq!(top[..2], ["0000", "0001"]);
    rig.click(&mut stage, "Button", "Load more");
    assert!(says(&mut stage, "100 documents loaded, more may exist"));
    assert_eq!(ids(&mut stage), top, "what was in view stays there");
    rig.click(&mut stage, "Button", "Load more");
    assert!(says(&mut stage, "130 documents, all loaded"));
    assert!(stage.tree().find("Button", "Load more").is_none());
    // Back a page at a time, as far as the first, without a request.
    let sent = rig.network.sent().len();
    for left in ["100", "50"] {
        rig.click(&mut stage, "Button", "Previous");
        let said = format!("{left} documents loaded, more may exist");
        assert!(says(&mut stage, &said), "{said}");
    }
    assert!(stage.tree().find("Button", "Previous").is_none());
    assert_eq!((ids(&mut stage), rig.network.sent().len()), (top, sent));
    rig.click(&mut stage, "Button", "Load more");
    assert!(says(&mut stage, "100 documents loaded, more may exist"));
    assert_eq!(rig.network.sent().iter().skip(sent).count(), 1);
    // A document that arrives later is not read by drawing.
    let before = rig.network.sent().len();
    rig.settle(&mut stage);
    assert_eq!(rig.network.sent().len(), before);
}

#[test]
fn only_the_rows_in_view_are_built() {
    covers!(UI: "UX-110");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for number in 0..1_000 {
            let fields = json!({"n": {"integerValue": number.to_string()}});
            firestore.put(DEFAULT, &format!("many/{number:05}"), fields);
        }
    });
    rig.set("behavior.firestore_page_size", 1_000);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "many");
    // Its answer arrives in many pieces.
    for _ in 0..50 {
        rig.settle(&mut stage);
    }
    assert!(says(&mut stage, "1,000 documents"));
    for view in ["Table", "Tree", "JSON"] {
        rig.click(&mut stage, "RadioButton", view);
        let drawn = stage.tree().all("Row").count();
        assert!((10..80).contains(&drawn), "{view} draws {drawn} rows");
    }
    rig.adapt(&mut stage, window(360.0, 760.0));
    rig.click(&mut stage, "RadioButton", "Table");
    let drawn = stage.tree().all("ListItem").count();
    assert!((2..30).contains(&drawn), "{drawn} cards");
}

#[test]
fn a_header_adds_its_column_to_the_order_with_shift_and_from_its_menu() {
    covers!(UI: "UX-202", "UX-103", "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    let header =
        |stage: &mut Stage<AppView>, name: &str| stage.tree().starting("ColumnHeader", name);
    let press = |stage: &mut Stage<AppView>, name: &str, held: Modifiers| {
        let at = header(stage, name).middle();
        stage.click_with(at, MouseButton::Left, held);
        rig.settle(stage);
    };
    press(&mut stage, "active", Modifiers::none());
    assert_says(&mut stage, "Sorted loaded rows");
    assert!(!header(&mut stage, "active").description.contains("Number"));
    press(&mut stage, "age", Modifiers::shift());
    press(&mut stage, "age", Modifiers::shift());
    assert_says(&mut stage, "Sorted loaded rows by 2 columns");
    let sorted = ["ghost", "fumiko", "berto", "emil", "dana", "ada", "chidi"];
    assert_eq!(ids(&mut stage), sorted);
    for (name, place, way) in [("active", 1, "Ascending"), ("age", 2, "Descending")] {
        let node = header(&mut stage, name);
        let said = format!("Number {place} of 2 in the order");
        assert!(node.description.ends_with(&said), "{}", node.description);
        assert_eq!(node.sort.as_deref(), Some(way));
    }
    // With the keys, and out of the order again after both directions.
    rig.press(&mut stage, "shift-enter");
    assert_eq!(header(&mut stage, "age").sort, None);
    menu_of(&rig, &mut stage, "ColumnHeader", "age");
    rig.click(&mut stage, "MenuItem", "Sort by this column too, falling");
    assert_eq!(ids(&mut stage), sorted);
    menu_of(&rig, &mut stage, "ColumnHeader", "active");
    rig.click(&mut stage, "MenuItem", "Take this column out of the order");
    assert_eq!(ids(&mut stage)[..2], ["dana", "fumiko"]);
    // Without Shift the order begins anew.
    press(&mut stage, "active", Modifiers::shift());
    press(&mut stage, "active", Modifiers::none());
    assert_eq!(header(&mut stage, "age").sort, None);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn pictures_of_an_order_by_several_columns() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "ColumnHeader", "active");
    rig.click(&mut stage, "MenuItem", "Sort, rising");
    menu_of(&rig, &mut stage, "ColumnHeader", "age");
    rig.click(&mut stage, "MenuItem", "Sort by this column too, falling");
    pictures(&rig, &mut stage, "sort-several", false);
    menu_of(&rig, &mut stage, "ColumnHeader", "active");
    pictures(&rig, &mut stage, "sort-several-menu", true);
}

#[test]
fn several_columns_sort_only_what_is_loaded_when_that_is_asked_for() {
    covers!(UI: "UX-202", "UX-103");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    menu_of(&rig, &mut stage, "ColumnHeader", "paid");
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, falling");
    let at = stage.tree().starting("ColumnHeader", "number").middle();
    stage.click_with(at, MouseButton::Left, Modifiers::shift());
    rig.settle(&mut stage);
    // More may exist, so the click only offers it.
    assert_eq!(ids(&mut stage)[0], "0000");
    rig.click(
        &mut stage,
        "MenuItem",
        "Sort loaded rows only by this column too, falling",
    );
    assert_eq!(ids(&mut stage)[0], "0048");
    assert_says(&mut stage, "Loaded rows only are sorted, by 2 columns");
    menu_of(&rig, &mut stage, "ColumnHeader", "number");
    rig.click(&mut stage, "MenuItem", "Sort on the server");
    rig.click(
        &mut stage,
        "MenuItem",
        "By the 2 columns that sort the loaded rows",
    );
    assert_eq!(ids(&mut stage)[0], "0129");
    assert_says(&mut stage, "Sorted by the server");
    let node = stage.tree().starting("ColumnHeader", "number");
    assert!(node.description.contains("Number 2 of 2"));
}

#[test]
fn a_header_sorts_what_is_loaded_and_says_so() {
    covers!(UI: "UX-103");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let header = |stage: &mut Stage<AppView>, name: &str| {
        let header = stage.tree().starting("ColumnHeader", name);
        stage.click(&header);
        rig.settle(stage);
    };
    let sent = rig.network.sent().len();
    header(&mut stage, "age");
    assert_eq!(ids(&mut stage)[..2], ["ghost", "chidi"]);
    assert!(says(&mut stage, "Sorted loaded rows"));
    header(&mut stage, "age");
    assert_eq!(ids(&mut stage)[0], "dana");
    header(&mut stage, "age");
    assert_eq!(ids(&mut stage)[0], "ada");

    // Where more may exist it asks first.
    rig.click(&mut stage, "TreeItem", "orders");
    let sent = rig.network.sent().len().saturating_sub(sent);
    assert_eq!(sent, 1, "only the first page of the orders");
    header(&mut stage, "number");
    assert_eq!(ids(&mut stage)[0], "0000");
    rig.click(&mut stage, "MenuItem", "Sort loaded rows only, falling");
    assert_eq!(ids(&mut stage)[0], "0049");
    assert!(says(&mut stage, "Loaded rows only are sorted"));
}

#[test]
fn rows_are_selected_with_the_pointer_and_the_keys() {
    covers!(UI: "UX-104");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "berto", Modifiers::none());
    select(&rig, &mut stage, "dana", Modifiers::shift());
    assert!(says(&mut stage, "3 selected"));
    select(
        &rig,
        &mut stage,
        "fumiko",
        Modifiers {
            control: true,
            ..Modifiers::none()
        },
    );
    assert!(says(&mut stage, "4 selected"));
    rig.press(&mut stage, "secondary-a");
    assert!(says(&mut stage, "7 selected"));
    // Enter opens the active document.
    rig.press(&mut stage, "enter");
    assert_eq!(tabs(&mut stage).last().unwrap(), "fumiko");
}

#[test]
fn the_views_switch_without_reading_again() {
    covers!(UI: "FS-020");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let before = rig.network.sent().len();
    rig.click(&mut stage, "RadioButton", "Tree");
    assert!(cells(&mut stage).iter().any(|cell| cell == "8 fields"));
    let ada = stage.tree().starting("GridCell", "ada");
    stage.click(&ada);
    rig.press(&mut stage, "right");
    assert!(cells(&mut stage).iter().any(|cell| cell == "address"));
    rig.click(&mut stage, "RadioButton", "JSON");
    assert!(says(&mut stage, "\"$timestamp\""));
    rig.click(&mut stage, "RadioButton", "Plain");
    assert!(!says(&mut stage, "\"$timestamp\""));
    rig.click(&mut stage, "Button", "Fold all");
    assert!(stage.tree().all("Row").count() < 5);
    rig.click(&mut stage, "RadioButton", "Table");
    assert_eq!(ids(&mut stage).len(), 7);
    assert_eq!(rig.network.sent().len(), before);
}

#[test]
fn a_narrow_window_shows_cards_and_a_table_when_asked() {
    covers!(UI: "UX-043", "FS-021");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.adapt(&mut stage, window(360.0, 760.0));
    let card = stage.tree().starting("ListItem", "ada, ");
    for field in ["active: ", "address: ", "age: 36", "joined: "] {
        assert!(card.name.contains(field), "{}", card.name);
    }
    assert!(!card.name.contains("score"), "{}", card.name);
    rig.click(&mut stage, "Button", "Show as table");
    assert_eq!(ids(&mut stage)[0], "ada");
    rig.click(&mut stage, "Button", "Show as table");
    let card = stage.tree().starting("ListItem", "berto, ");
    stage.click(&card);
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage).last().unwrap(), "berto");
}

#[test]
fn a_document_shows_its_fields_and_leads_to_what_it_refers_to() {
    covers!(UI: "FS-028", "UX-023");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    // The navigator marks the nearest place it shows.
    assert_eq!(stage.node("TreeItem", "users").selected, Some(true));
    let address = stage.tree().starting("GridCell", "address");
    stage.click(&address);
    rig.press(&mut stage, "right");
    assert!(cells(&mut stage).iter().any(|cell| cell == "city"));

    // Its subcollections are listed when asked.
    assert!(stage.tree().find("Button", "Collection orders").is_none());
    rig.click(&mut stage, "Button", "List subcollections");
    assert!(stage.tree().find("Button", "Collection orders").is_some());

    rig.click(&mut stage, "RadioButton", "Metadata");
    assert!(says(&mut stage, "users/ada"));
    assert!(says(&mut stage, "Size, estimated"));
    rig.click(&mut stage, "RadioButton", "Fields");

    let team = stage.tree().starting("GridCell", "team");
    stage.click_with(team.middle(), MouseButton::Right, Modifiers::none());
    rig.click(&mut stage, "MenuItem", "Open what it refers to");
    assert!(tabs(&mut stage).contains(&"blue".to_owned()));
    // Back leads to the document, which is read again only when the user says so.
    let before = rig.network.sent().len();
    rig.click(&mut stage, "Button", "Back");
    assert!(says(&mut stage, "Not loaded"));
    assert_eq!(rig.network.sent().len(), before);
    rig.click(&mut stage, "Button", "Load");
    assert!(cells(&mut stage).iter().any(|cell| cell == "Ada Example"));
}

#[test]
fn a_document_that_was_deleted_is_said_to_be_gone() {
    covers!(UI: "FS-007", "FS-008");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.network
        .firestore(|firestore| firestore.remove(DEFAULT, "users/ada"));
    rig.click(&mut stage, "Button", "Refresh");
    assert!(says(&mut stage, "The document is gone"));
    assert!(!cells(&mut stage).contains(&"Ada Example".to_owned()));

    // A path that never had one, with a collection below it.
    rig.click(&mut stage, "Button", "Collection users");
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Show paths without documents");
    assert!(says(&mut stage, "No document"));
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "No document at this path"));
    // What lies below it is listed without being asked for.
    assert!(stage.tree().find("Button", "List subcollections").is_none());
    assert!(stage.tree().find("Button", "Collection orders").is_some());
}

#[test]
fn the_details_follow_the_selection() {
    covers!(UI: "FS-027");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Details");
    assert!(says(
        &mut stage,
        "Select a document to see its fields here."
    ));
    let before = rig.network.sent().len();
    select(&rig, &mut stage, "chidi", Modifiers::none());
    assert!(stage.tree().find("Complementary", "chidi").is_some());
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "space");
    assert!(stage.tree().find("Complementary", "dana").is_some());
    assert_eq!(rig.network.sent().len(), before);
}

#[test]
fn a_large_read_asks_first() {
    covers!(UI: "PRD-015");
    let rig = stocked();
    rig.set("safety.large_read_items", 60);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let before = rig.network.sent().len();
    rig.click(&mut stage, "Button", "Load more");
    assert!(says(&mut stage, "100 documents read"));
    assert_eq!(rig.network.sent().len(), before);
    stage.press("escape");
    rig.settle(&mut stage);
    assert_eq!(rig.network.sent().len(), before);
    assert!(says(&mut stage, "50 documents loaded"));
    rig.click(&mut stage, "Button", "Load more");
    rig.click(&mut stage, "Button", "Read on");
    assert!(says(&mut stage, "100 documents loaded"));
    assert_eq!(rig.network.sent().len(), before.saturating_add(1));
}

#[test]
fn the_status_bar_counts_reads_and_keeps_the_emulators_apart() {
    covers!(UI: "FS-144");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let real = "51 reads from the database (default) in this session";
    assert!(stage.tree().find("Button", real).is_some());
    rig.click(&mut stage, "Button", "Home");
    browse(&rig, &mut stage, "On this machine");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "drafts");
    let counted = "Emulator requests, not billed: 2 reads";
    let button = stage.tree().starting("Button", counted);
    stage.click(&button);
    rig.click(&mut stage, "MenuItem", "Count from zero again");
    let _ = stage
        .tree()
        .starting("Button", "Emulator requests, not billed: 0 reads");
    // The other connection's count stays.
    rig.click(&mut stage, "Tab", "orders");
    assert!(stage.tree().find("Button", real).is_some());
}

#[test]
fn cells_rows_paths_and_documents_are_copied() {
    covers!(UI: "UX-105");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().unwrap(), "ada");
    rig.press(&mut stage, "secondary-shift-c");
    let typed: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    assert_eq!(typed, json!([{"__id__": "ada"}]));

    select(&rig, &mut stage, "berto", Modifiers::shift());
    rig.press(&mut stage, "secondary-c");
    let copied = stage.clipboard().unwrap();
    let lines: Vec<&str> = copied.lines().collect();
    assert_eq!(lines.len(), 2, "{copied}");
    assert!(lines[0].starts_with("ada\ttrue\t{"), "{copied}");
    assert!(lines[1].contains("\tBerto Example\t"), "{copied}");

    let offer = |stage: &mut Stage<AppView>, id: &str, offers: &[&str]| {
        menu_of(&rig, stage, "GridCell", id);
        for offer in offers {
            rig.click(stage, "MenuItem", offer);
        }
        stage.clipboard().unwrap()
    };
    assert_eq!(offer(&mut stage, "ada", &["Copy path"]), "users/ada");
    let document = offer(&mut stage, "ada", &["Copy the document as Typed JSON"]);
    assert!(document.contains("$geopoint"), "{document}");

    // A text that a spreadsheet would run as a formula is kept from it.
    select(&rig, &mut stage, "ghost", Modifiers::none());
    let csv = offer(
        &mut stage,
        "ghost",
        &["Copy 1 row as", "CSV, which loses types"],
    );
    assert!(csv.contains("'=HYPERLINK"), "{csv}");
    assert!(!csv.contains(",\"=HYPERLINK"), "{csv}");
}

#[test]
fn a_late_answer_changes_no_other_tab() {
    covers!(UI: "ARC-047");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    // The answer for the users waits while the tab goes on to the teams.
    rig.network.gate.hold();
    rig.click(&mut stage, "TreeItem", "users");
    assert!(says(&mut stage, "Reading the documents"));
    rig.click(&mut stage, "TreeItem", "teams");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(ids(&mut stage), ["blue"]);
    // And a tab that was closed meanwhile does not come back.
    rig.network.gate.hold();
    rig.click(&mut stage, "TreeItem", "users");
    rig.press(&mut stage, "secondary-w");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(tabs(&mut stage), ["Shop, live"]);
    assert!(!says(&mut stage, "Ada Example"));
}

/// Leads through the screens and checks each in every one of `setups`.
fn each_screen(setups: &[Setup], mut check: impl FnMut(&str, Setup, &mut Stage<AppView>)) {
    let rig = stocked();
    let mut stage = rig.mount(first());
    let mut everywhere = |screen: &str, stage: &mut Stage<AppView>| {
        for setup in setups {
            rig.adapt(stage, *setup);
            check(screen, *setup, stage);
        }
        rig.adapt(stage, first());
    };
    browse(&rig, &mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-shift-p");
    everywhere("databases", &mut stage);
    stage.press("escape");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    everywhere("database", &mut stage);
    rig.click(&mut stage, "TreeItem", "users");
    everywhere("cards or table", &mut stage);
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "ada", Modifiers::none());
    everywhere("table with details", &mut stage);
    for view in ["Tree", "JSON"] {
        rig.click(&mut stage, "RadioButton", view);
        everywhere(view, &mut stage);
    }
    rig.click(&mut stage, "RadioButton", "Table");
    select(&rig, &mut stage, "ada", Modifiers::none());
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "List subcollections");
    everywhere("document", &mut stage);
    rig.click(&mut stage, "RadioButton", "Metadata");
    everywhere("metadata", &mut stage);
}

#[test]
fn every_screen_of_firestore_speaks_and_its_targets_are_large_enough() {
    covers!(UI: "UX-044", "UX-120", "UX-126");
    each_screen(&windows(&[Pointer::Fine, Pointer::Coarse]), is_sound);
}

#[test]
fn the_keyboard_walks_every_screen_of_firestore() {
    covers!(UI: "UX-121");
    each_screen(&windows(&[Pointer::Fine]), |screen, setup, stage| {
        is_walked(screen, setup.width, stage);
    });
}

#[test]
fn a_read_only_connection_says_so_over_its_data() {
    covers!(UI: "SEC-051");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Home");
    browse(&rig, &mut stage, "Shop, staging");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "users");
    for setup in everywhere() {
        rig.adapt(&mut stage, setup);
        let tree = stage.tree();
        let shown = |word: &str| tree.nodes.iter().any(|node| node.name.contains(word));
        assert!(shown("Read-only"), "at {}", setup.width);
        assert!(shown("Staging"), "at {}", setup.width);
    }
}

/// The lock is that of the database in front, not that of the default one.
#[test]
fn the_lock_follows_the_database_that_is_shown() {
    covers!(UI: "SEC-110");
    let rig = stocked();
    let id = (rig.connections().iter())
        .find(|view| view.name == "Shop, live")
        .unwrap()
        .id
        .clone();
    let mark = json!({
        "connection": id, "kind": "firestore_database", "name": "reports", "read_only": true,
    });
    rig.call_elsewhere::<SetReadOnlyMark>(serde_json::from_value(mark).unwrap(), "")
        .unwrap();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    browse(&rig, &mut stage, "Shop, live");
    let bars = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let locked = tree
            .find("Label", "Production · Database read-only")
            .is_some();
        let status = tree
            .all("Status")
            .any(|node| node.name.ends_with("database read-only"));
        assert_eq!(locked, status);
        locked
    };
    assert!(!bars(&mut stage));
    let reports = stage.tree().starting("TreeItem", "reports").clone();
    assert!(
        format!("{} {}", reports.name, reports.description).contains("Read-only"),
        "{reports:?}"
    );
    stage.click(&reports);
    rig.settle(&mut stage);
    assert!(bars(&mut stage));
}
