//! One query on several targets: where it runs is asked, each target says its own, and an action
//! reaches the document of the row's own target.

use firecraft_engine::commands::connections::{Remove, RemoveParams};
use firecraft_engine::commands::saved_queries::{DatabaseParams, Save, SaveParams, ScopeParams};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Stage};
use serde_json::json;

use crate::firestore::{ids, menu_of, says, select, stocked, tabs};
use crate::library::older;
use crate::pictures::{first, pictures};
use crate::querying::{building, last, queries, types};
use crate::rig::{Rig, window};
use crate::shell::{is_sound, is_walked, windows};

const LIVE: &str = "Shop, live · Production / (default)";
const LOCAL: &str = "On this machine · Local / (default)";
const STAGING: &str = "Shop, staging · Staging · read-only / (default)";

/// The projects, of which the emulator has two of the same people and one of its own.
fn peopled() -> Rig {
    let rig = stocked();
    rig.network.emulated(|firestore| {
        for (id, name, age) in [("ada", "Ada Local", 90), ("zoe", "Zoe Local", 44)] {
            let fields = json!({
                "name": {"stringValue": name},
                "age": {"integerValue": age.to_string()},
                "boss": {"referenceValue":
                    "projects/demo-project/databases/(default)/documents/users/ada"},
            });
            firestore.put("(default)", &format!("users/{id}"), fields);
        }
    });
    rig
}

/// A query on the people of three connections, of which one was removed since.
fn saved_for_three(rig: &Rig) {
    let database = |name: &str| {
        let all = rig.connections();
        let connection = all.iter().find(|it| it.name == name).unwrap();
        DatabaseParams {
            connection: connection.id.clone(),
            database: String::from("(default)"),
        }
    };
    let gone = database("Analytics");
    let scope = vec![
        database("Shop, live"),
        gone.clone(),
        database("On this machine"),
    ];
    rig.call::<Save>(SaveParams {
        name: Some(String::from("Everywhere")),
        scope: Some(ScopeParams::Databases(scope)),
        query: Some(
            json!({"firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": {"from": [{"collectionId": "users"}]}}),
        ),
        ..SaveParams::default()
    })
    .unwrap();
    let params = RemoveParams {
        connection: gone.connection,
    };
    rig.call_confirming::<Remove>(params, "Analytics").unwrap();
}

/// Opens the question where the query of the tab in front runs.
fn asks_where(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Actions for the query");
    rig.click(stage, "MenuItem", "Run on several targets…");
}

/// Runs the query on what is chosen.
fn confirm(rig: &Rig, stage: &mut Stage<AppView>) {
    let run = last(stage, "Button", "Run");
    stage.click(&run);
    rig.settle(stage);
}

/// The result of the people above forty on the project and on the emulator.
fn result(rig: &Rig) -> Stage<AppView> {
    let mut stage = building(rig);
    older(rig, &mut stage);
    asks_where(rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(rig, &mut stage);
    stage
}

#[test]
fn pictures_of_a_query_on_several_targets() {
    covers!(UI: "UX-046");
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    pictures(&rig, &mut stage, "targets-choose", false);
    confirm(&rig, &mut stage);
    pictures(&rig, &mut stage, "targets-result", false);
}

#[test]
fn where_a_query_runs_is_asked_with_what_it_reads_and_nothing_is_sent_before() {
    covers!(UI: "FS-211", "PRD-015");
    let rig = peopled();
    let mut stage = building(&rig);
    // What is not written to its end is run nowhere.
    rig.click(&mut stage, "Button", "Add condition");
    rig.click(&mut stage, "Button", "Actions for the query");
    let item = last(&mut stage, "MenuItem", "Run on several targets…");
    assert!(item.disabled);
    rig.press(&mut stage, "escape");
    rig.click(&mut stage, "Button", "Clear");

    older(&rig, &mut stage);
    rig.network.forget_sent();
    asks_where(&rig, &mut stage);
    assert!(last(&mut stage, "CheckBox", LIVE).toggled.as_deref() == Some("True"));
    assert!(says(&mut stage, "1 target. At most 50 documents"));
    rig.click(&mut stage, "CheckBox", LOCAL);
    assert!(says(&mut stage, "2 targets. At most 100 documents"));
    // With no database there is nothing to run on, and the reason is in view.
    rig.click(&mut stage, "CheckBox", LIVE);
    rig.click(&mut stage, "CheckBox", LOCAL);
    assert!(last(&mut stage, "Button", "Run").disabled);
    assert!(says(&mut stage, "Choose"));
    rig.click(&mut stage, "CheckBox", LIVE);
    // A path is added with the keyboard, and one that is no collection says so.
    rig.click(&mut stage, "TextInput", "Another collection");
    types(&rig, &mut stage, "users/ada");
    rig.press(&mut stage, "enter");
    assert!(last(&mut stage, "TextInput", "Another collection").invalid);
    types(&rig, &mut stage, "/orders");
    rig.press(&mut stage, "enter");
    assert!(
        last(&mut stage, "CheckBox", "users/ada/orders")
            .toggled
            .as_deref()
            == Some("True")
    );
    assert!(says(&mut stage, "2 targets. At most 100 documents"));
    // Leaving the question reads nothing.
    rig.press(&mut stage, "escape");
    assert!(
        stage
            .tree()
            .find("Dialog", "Where should the query run?")
            .is_none()
    );
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert!(stage.tree().focused().is_some());
}

#[test]
fn each_row_names_its_target_and_opens_the_document_of_that_target() {
    covers!(UI: "FS-211", "FS-300", "UX-020", "FS-140");
    let rig = peopled();
    let mut stage = result(&rig);
    assert_eq!(
        tabs(&mut stage),
        ["Shop, live", "users", "users, several targets"]
    );
    // The Target column stays at the start, and the documents of a target are together.
    assert_eq!(
        ids(&mut stage),
        [
            format!("{LIVE} / users"),
            format!("{LIVE} / users"),
            format!("{LIVE} / users"),
            format!("{LOCAL} / users"),
            format!("{LOCAL} / users"),
        ]
    );
    for part in [
        "3 documents loaded, all there are",
        "2 documents loaded, all there are",
        "5 documents loaded",
        "2 of 2 targets read",
        "Shop, live / (default): at least 3 reads",
        "On this machine / (default): at least 2 reads, not billed",
    ] {
        assert!(says(&mut stage, part), "{part}");
    }
    // `ada` is in both, and only the local one is above forty.
    rig.network.forget_sent();
    menu_of(&rig, &mut stage, "GridCell", "ada");
    rig.click(&mut stage, "MenuItem", "Open in tab");
    assert_eq!(tabs(&mut stage).len(), 4);
    assert!(says(&mut stage, "On this machine"));
    assert!(says(&mut stage, "Ada Local") && !says(&mut stage, "Ada Example"));
    let tree = stage.tree();
    // The top bar and the status bar name the connection and its environment.
    for role in ["Button", "Status"] {
        let named = |it: &&Node| it.name.contains("On this machine · Local");
        assert!(tree.all(role).find(named).is_some(), "{role}");
    }
}

#[test]
fn a_result_is_read_only_and_goes_to_no_document_by_mistake() {
    covers!(UI: "FS-300", "SEC-061");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.network.forget_sent();
    for keys in ["delete", "f2", "enter", "secondary-d"] {
        select(&rig, &mut stage, "berto", gpui::Modifiers::none());
        rig.press(&mut stage, keys);
        rig.press(&mut stage, "escape");
        // Two of them open the document in its own tab, where it is edited.
        let opened = says(&mut stage, "Berto Example");
        assert_eq!(opened, ["enter", "f2"].contains(&keys), "{keys}");
        if opened {
            rig.click(&mut stage, "Tab", "users, several targets");
        }
    }
    assert_eq!(rig.network.commits(), 0);
    menu_of(&rig, &mut stage, "GridCell", "berto");
    let tree = stage.tree();
    let offered: Vec<&str> = tree.all("MenuItem").map(|it| &*it.name).collect();
    assert!(offered.contains(&"Open in tab"));
    for word in ["Delete", "Edit", "Duplicate", "Create", "Import"] {
        assert!(!offered.iter().any(|it| it.contains(word)), "{offered:?}");
    }
}

#[test]
fn rows_are_copied_with_their_target_and_typed_only_from_one_database() {
    covers!(UI: "FS-211", "UX-105");
    let rig = peopled();
    let mut stage = result(&rig);
    select(&rig, &mut stage, "berto", gpui::Modifiers::none());
    rig.press(&mut stage, "secondary-c");
    assert_eq!(stage.clipboard().as_deref(), Some("berto"));
    // All rows, of two databases.
    rig.press(&mut stage, "secondary-a");
    rig.press(&mut stage, "secondary-c");
    let copied = stage.clipboard().unwrap();
    assert_eq!(copied.lines().count(), 5, "{copied}");
    let lines: Vec<&str> = copied.lines().collect();
    assert!(
        lines[0].starts_with(&format!("{LIVE} / users\t")),
        "{copied}"
    );
    assert!(
        lines[4].starts_with(&format!("{LOCAL} / users\t")),
        "{copied}"
    );
    menu_of(&rig, &mut stage, "GridCell", "zoe");
    let typed = "Copy the rows as Typed JSON";
    assert!(last(&mut stage, "MenuItem", typed).disabled);
    rig.click(&mut stage, "MenuItem", "Copy the rows as CSV with a header");
    let copied = stage.clipboard().unwrap();
    assert!(copied.starts_with("__target__,"), "{copied}");
    // A selection of one database is a text of that database.
    select(&rig, &mut stage, "zoe", gpui::Modifiers::none());
    select(&rig, &mut stage, "ada", gpui::Modifiers::shift());
    menu_of(&rig, &mut stage, "GridCell", "zoe");
    rig.click(&mut stage, "MenuItem", typed);
    let copied = stage.clipboard().unwrap();
    assert!(
        copied.contains("Ada Local") && !copied.contains("Example"),
        "{copied}"
    );
}

#[test]
fn a_target_that_fails_says_so_in_its_line_and_is_read_again_alone() {
    covers!(UI: "FS-211", "UX-161");
    let rig = peopled();
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Refuses);
    let mut stage = result(&rig);
    assert_eq!(ids(&mut stage).len(), 3);
    assert!(says(&mut stage, "1 target is not complete"));
    assert!(says(&mut stage, "3 documents loaded, all there are"));
    pictures(&rig, &mut stage, "targets-refused", true);
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Answers);
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!((queries(&rig), ids(&mut stage).len()), (1, 5));
    assert!(says(&mut stage, "2 of 2 targets read"));
}

#[test]
fn a_run_on_many_targets_can_be_stopped_and_asks_before_a_large_read() {
    covers!(UI: "FS-211", "PRD-015");
    let rig = peopled();
    rig.set("safety.large_read_items", 60);
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    rig.network.forget_sent();
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    assert_eq!(queries(&rig), 0);
    assert!(says(&mut stage, "up to 100 documents"));
    assert!(says(&mut stage, "billed"));
    pictures(&rig, &mut stage, "targets-large", true);
    rig.press(&mut stage, "escape");
    assert_eq!(queries(&rig), 0);
    assert!(says(&mut stage, "No target was read."));

    rig.set("safety.large_read_items", 1_000);
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    rig.click(&mut stage, "Button", "Stop");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(stage.tree().find("Button", "Stop").is_none());
    assert!(stage.tree().all("GridCell").next().is_none());
}

#[test]
fn a_result_comes_back_unloaded_and_runs_again_when_it_is_asked() {
    covers!(UI: "FS-300", "UX-024");
    let rig = peopled();
    let mut stage = result(&rig);
    // The tab in front is loaded at once, and the others wait (UX-024).
    rig.click(&mut stage, "Tab", "Shop, live");
    rig.clock.advance(std::time::Duration::from_secs(10));
    rig.settle(&mut stage);
    drop(stage);
    let mut stage = rig.mount_again(first());
    rig.click(&mut stage, "Tab", "users, several targets");
    rig.network.forget_sent();
    assert!(says(
        &mut stage,
        "Loading it runs the query on 2 targets again"
    ));
    assert_eq!(queries(&rig), 0);
    pictures(&rig, &mut stage, "targets-restored", true);
    rig.click(&mut stage, "Button", "Load");
    assert_eq!((queries(&rig), ids(&mut stage).len()), (2, 5));
}

#[test]
fn the_question_and_the_result_are_spoken_and_walked_at_every_width() {
    covers!(UI: "UX-044", "UX-121");
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    let all = |stage: &mut Stage<AppView>, screen: &str| {
        for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
            rig.adapt(stage, setup);
            is_sound(screen, setup, stage);
        }
        for width in [360.0, 1_280.0] {
            rig.adapt(stage, window(width, 900.0));
            is_walked(screen, width, stage);
        }
    };
    all(&mut stage, "where it runs");
    confirm(&rig, &mut stage);
    // The keyboard goes on in the result.
    assert!(
        stage
            .tree()
            .focused()
            .is_some_and(|it| it.name == "Refresh")
    );
    all(&mut stage, "the result");
}

#[test]
fn a_saved_query_offers_and_reads_only_the_databases_it_is_saved_for() {
    covers!(UI: "FS-212", "FS-057");
    let rig = peopled();
    saved_for_three(&rig);
    let mut stage = building(&rig);
    rig.network.forget_sent();
    let row = stage.tree().starting("TreeItem", "Everywhere");
    stage.click_with(
        row.middle(),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Run on its databases…");
    // Neither another database nor another collection can be added.
    let tree = stage.tree();
    let dialog = tree.find("Dialog", "Where should the query run?").unwrap();
    let offered: Vec<_> = tree
        .all("CheckBox")
        .filter(|it| tree.is_inside(it, dialog))
        .map(|it| (it.name.clone(), it.disabled))
        .collect();
    assert_eq!(offered.len(), 4, "{offered:?}");
    assert_eq!(offered.iter().filter(|it| it.1).count(), 1, "{offered:?}");
    assert!(!offered.iter().any(|it| it.0 == STAGING), "{offered:?}");
    assert!(tree.find("TextInput", "Another collection").is_none());
    assert!(says(&mut stage, "Unknown connection"));
    pictures(&rig, &mut stage, "targets-scope", true);
    confirm(&rig, &mut stage);
    assert_eq!(queries(&rig), 2);
    assert_eq!(ids(&mut stage).len(), 9);
}
