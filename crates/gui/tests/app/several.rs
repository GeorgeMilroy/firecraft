//! One query on several targets: where it runs is asked, each target says its own, and an action
//! reaches the document of the row's own target.

use firecraft_engine::commands::connections::{Remove, RemoveParams};
use firecraft_engine::commands::saved_queries::{DatabaseParams, Save, SaveParams, ScopeParams};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};
use serde_json::json;

use crate::across::selected;
use crate::editing::{has, held};
use crate::firestore::{collection, ids, menu_of, says, select, stocked, tabs};
use crate::library::older;
use crate::pictures::{first, pictures};
use crate::querying::{building, last, queries, run, types};
use crate::rig::{Rig, window};
use crate::shell::{is_sound, is_walked, windows};
use crate::tree_copied::adds;

pub const LIVE: &str = "Shop, live · Production / (default)";
pub const LOCAL: &str = "On this machine · Local / (default)";
const STAGING: &str = "Shop, staging · Staging · read-only / (default)";

/// The projects, of which the emulator has two of the same people and one of its own.
pub fn peopled() -> Rig {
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
pub fn saved_for_three(rig: &Rig) {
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
pub fn asks_where(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Actions for the query");
    rig.click(stage, "MenuItem", "Run on several targets…");
}

/// Runs the query on what is chosen.
pub fn confirm(rig: &Rig, stage: &mut Stage<AppView>) {
    let run = last(stage, "Button", "Run");
    stage.click(&run);
    rig.settle(stage);
}

/// The result of the people above forty on the project and on the emulator.
pub fn result(rig: &Rig) -> Stage<AppView> {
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
    covers!(UI: "FS-211", "FS-300", "UX-020");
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
        "at least 3 reads from this database",
        "at least 2 reads from this database, not billed",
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

/// The line of a target says so when its later pages had to be read at another time than its first,
/// and no other line does.
#[test]
fn a_target_whose_pages_are_of_two_times_says_both() {
    covers!(UI: "FS-011", "FS-211");
    let rig = peopled();
    rig.network.emulated(|firestore| {
        for age in 50..62 {
            let fields = json!({"age": {"integerValue": age.to_string()}});
            firestore.put("(default)", &format!("users/more{age}"), fields);
        }
    });
    rig.set("behavior.firestore_page_size", 10);
    let mut stage = result(&rig);
    let of_two = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let lines = tree
            .all("ListItem")
            .filter(|it| it.name.contains(" / users"));
        let lines = lines.map(|it| it.name.contains("The rows are of two times: "));
        lines.collect::<Vec<_>>()
    };
    assert_eq!(of_two(&mut stage), [false, false]);
    // Another program changes something, and the first page is too old to be read on from its time.
    rig.network.emulated(|firestore| {
        firestore.change(
            "(default)",
            "users/zoe",
            json!({"age": {"integerValue": "45"}}),
        );
    });
    rig.clock.advance(std::time::Duration::from_hours(24 * 400));
    rig.click(
        &mut stage,
        "Button",
        &format!("Load more from {LOCAL} / users"),
    );
    assert!(says(&mut stage, "14 documents loaded, all there are"));
    assert_eq!(of_two(&mut stage), [false, true]);
}

/// A target whose refresh is refused keeps its rows, says so, and goes on from where they end.
#[test]
fn a_target_whose_refresh_is_refused_keeps_its_rows_and_can_be_loaded_further() {
    covers!(UI: "FS-211");
    let rig = peopled();
    rig.network.emulated(|firestore| {
        for age in 50..62 {
            let fields = json!({"age": {"integerValue": age.to_string()}});
            firestore.put("(default)", &format!("users/more{age}"), fields);
        }
    });
    rig.set("behavior.firestore_page_size", 10);
    let mut stage = result(&rig);
    let shown = ids(&mut stage);
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Refuses);
    rig.click(&mut stage, "Button", "Refresh");
    assert_eq!(ids(&mut stage), shown);
    assert!(says(&mut stage, "10 documents loaded, not read again"));
    assert!(says(&mut stage, "This target was not read again"));
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Answers);
    let more = format!("Load more from {LOCAL} / users");
    rig.click(&mut stage, "Button", &more);
    assert!(says(&mut stage, "14 documents loaded"));
}

/// The lists of a narrow window and of what was closed name it no less than its tab does.
#[test]
fn a_result_of_two_connections_is_listed_as_that() {
    covers!(UI: "UX-004", "UX-021", "UX-308");
    let rig = peopled();
    let mut stage = result(&rig);
    let named = "users, several targets · 2 connections, Production among them";
    stage.resize(360.0, 800.0);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "All tabs");
    let tree = stage.tree();
    assert!(tree.find("MenuItem", named).is_some());
    let of_one = "users · Shop, live · Production";
    assert!(tree.find("MenuItem", of_one).is_some());
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "secondary-w");
    rig.click(&mut stage, "Button", "Menu");
    rig.click(&mut stage, "MenuItem", "Recently closed");
    assert!(stage.tree().find("MenuItem", named).is_some());
}

/// Beside another pane its bar says how much care it asks for, as that of a collection does.
#[test]
fn a_result_names_its_environment_beside_other_panes() {
    covers!(UI: "UX-022", "UX-004");
    let rig = peopled();
    let mut stage = result(&rig);
    let tags = |stage: &mut Stage<AppView>, name: &str| {
        let tree = stage.tree();
        let bars: Vec<&Node> = tree
            .all("Toolbar")
            .filter(|it| it.name == "Query and targets")
            .collect();
        let tags = tree.nodes.iter().filter(|it| it.name == name);
        let tags = tags.filter(|tag| bars.iter().any(|bar| tree.is_inside(tag, bar)));
        (bars.len(), tags.count())
    };
    assert_eq!(tags(&mut stage, "Production"), (1, 0));
    stage.resize(1_920.0, 1_000.0);
    rig.settle(&mut stage);
    rig.press(&mut stage, "secondary-\\");
    assert_eq!(tags(&mut stage, "Production"), (2, 2));

    // One that reads the emulator alone says that.
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LIVE);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    stage.resize(1_920.0, 1_000.0);
    rig.settle(&mut stage);
    rig.press(&mut stage, "secondary-\\");
    assert_eq!(tags(&mut stage, "Local"), (2, 2));
}

/// A tab of two connections is neither the one nor the other: it names how many there are, and has
/// the look of the one that asks for most care.
#[test]
fn a_result_of_two_connections_is_named_as_that_and_looks_like_production() {
    covers!(UI: "UX-004", "UX-005", "FS-300");
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    asks_where(&rig, &mut stage);
    // The tab begins on the project, and the emulator is no less in it.
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    let named = "2 connections, Production among them";
    let tree = stage.tree();
    let tab = tree.find("Tab", "users, several targets").unwrap();
    assert_eq!(tab.description, format!("{named} · Query result"));
    for role in ["Button", "Status"] {
        assert!(tree.find(role, named).is_some(), "{role}");
    }
    assert!(tree.find("Button", "Test connection").is_none());
    assert!(!tree.all("Status").any(|it| it.name.contains("Shop, live")));
    let mut buttons = tree.all("Button");
    let meter = buttons.find(|it| {
        it.name
            .ends_with("from the databases of this result in this session")
    });
    let meter = meter.unwrap().clone();
    assert!(
        meter.name.contains(" · at least 2 reads, not billed"),
        "{meter}"
    );
    stage.click(&meter);
    rig.settle(&mut stage);
    for name in ["Shop, live", "On this machine"] {
        let _ = last(
            &mut stage,
            "MenuItem",
            &format!("Count {name} from zero again"),
        );
    }
    rig.press(&mut stage, "escape");
    // The tab of the collection is of one, and named after it.
    rig.click(&mut stage, "Tab", "users");
    let tree = stage.tree();
    assert!(tree.find("Button", "Shop, live · Production").is_some());
    let status = tree.all("Status").find(|it| it.name.contains("Shop, live"));
    assert!(status.is_some());
}

/// The rows of a target whose connection cannot be read stay, whichever target it is, and the tab,
/// both bars, the banner and its line say so. Nothing is asked of it until it can be read again.
#[test]
fn a_result_keeps_the_rows_of_a_connection_that_cannot_be_read() {
    covers!(UI: "UX-004", "UX-005", "FS-300");
    let why = "The connection cannot be read, or it is not saved any more";
    for (name, target) in [("On this machine", LOCAL), ("Shop, live", LIVE)] {
        let rig = peopled();
        let mut stage = result(&rig);
        let rows = ids(&mut stage);
        assert_eq!(rows.len(), 5);
        assert!(has(&mut stage, "Label", "Production · Read and write"));
        stage.change(|view, _, cx| view.lose_connection(name, cx));
        rig.looks(&mut stage);
        rig.settle(&mut stage);
        assert_eq!(ids(&mut stage), rows, "{name}");
        let named = "2 connections, Production among them · one of them cannot be read";
        let tree = stage.tree();
        let tab = tree.find("Tab", "users, several targets").unwrap();
        assert_eq!(tab.description, format!("{named} · Query result"));
        for role in ["Button", "Status"] {
            assert!(tree.find(role, named).is_some(), "{role}");
        }
        let access = "Production · one of them cannot be read";
        assert!(tree.find("Label", access).is_some());
        let mut lines = tree.all("ListItem");
        let line = lines.find(|it| it.name.starts_with(target)).unwrap();
        assert!(line.name.contains("documents loaded"), "{line}");
        assert!(line.name.contains(why), "{line}");
        assert!(!line.name.contains("so nothing is read"), "{line}");
        let banner = format!("{name} · ");
        let banner = |text: &str| text.starts_with(&banner) && text.contains("stays in view");
        assert!(tree.nodes.iter().any(|it| banner(&it.name)), "{name}");
        // What is asked of the document says why nothing is done, and sends nothing.
        rig.network.forget_sent();
        let row = if name == "Shop, live" { "berto" } else { "zoe" };
        menu_of(&rig, &mut stage, "GridCell", row);
        rig.click(&mut stage, "MenuItem", "Open in tab");
        assert!(says(&mut stage, "Nothing was done. "));
        assert!(rig.network.sent().is_empty());
        rig.click(&mut stage, "Button", "Dismiss");
        // The other target is read again, and these rows stay.
        rig.click(&mut stage, "Button", "Refresh");
        assert_eq!(queries(&rig), 1, "{name}");
        assert_eq!(ids(&mut stage), rows, "{name}");
        assert!(says(&mut stage, "1 of 2 targets read"));
        let tree = stage.tree();
        let mut lines = tree.all("ListItem");
        let spoken = &lines.find(|it| it.name.starts_with(target)).unwrap().name;
        let from_before = "documents loaded, not read again with the others";
        assert!(spoken.contains(from_before), "{spoken}");
        assert!(!spoken.contains(".,"), "{spoken}");
        // Once its connection is back it is read alone.
        let again = |stage: &mut Stage<AppView>| {
            let tree = stage.tree();
            let named = format!("Read {target}");
            let mut buttons = tree.all("Button");
            buttons.find(|it| it.name.starts_with(&named)).cloned()
        };
        assert!(again(&mut stage).is_none());
        stage.change(|view, _, cx| view.close_connections(cx));
        rig.looks(&mut stage);
        rig.settle(&mut stage);
        rig.network.forget_sent();
        let button = again(&mut stage).expect("it can be read alone");
        stage.click(&button);
        rig.settle(&mut stage);
        assert_eq!(queries(&rig), 1, "{name}");
        assert_eq!(ids(&mut stage), rows, "{name}");
        assert!(says(&mut stage, "2 of 2 targets read"));
        assert!(again(&mut stage).is_none());
    }
}

/// More of the first target comes before the rows of the second while cells are dragged over.
#[test]
fn escape_goes_back_to_the_same_document_when_rows_came_during_a_drag() {
    covers!(UI: "UX-207", "FS-211");
    let rig = peopled();
    rig.network.firestore(|firestore| {
        for at in 0..30 {
            let fields = json!({"age": {"integerValue": "50"}});
            firestore.put("(default)", &format!("users/p{at:02}"), fields);
        }
    });
    rig.set("behavior.firestore_page_size", 10);
    let mut stage = result(&rig);
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));
    let active = |stage: &mut Stage<AppView>| {
        let on = stage.tree().focused().unwrap().clone();
        (on.name, on.row)
    };
    rig.click(&mut stage, "GridCell", "zoe");
    let (name, row) = active(&mut stage);
    assert_eq!(name, "zoe");
    rig.network.gate.hold();
    let more = stage.tree().starting("Button", "Load more");
    stage.click(&more);
    rig.looks(&mut stage);
    rig.click(&mut stage, "GridCell", "zoe");
    let at = |stage: &mut Stage<AppView>, id: &str| stage.node("GridCell", id).middle();
    let (from, to) = (at(&mut stage, "p00"), at(&mut stage, "p02"));
    stage.push(from, MouseButton::Left, Modifiers::none(), 1);
    stage.pull(to);
    assert_ne!(active(&mut stage).0, "zoe");
    rig.network.gate.release();
    rig.settle(&mut stage);
    rig.press(&mut stage, "escape");
    let now = active(&mut stage);
    assert!(now.0 == "zoe" && now.1 > row, "{now:?} after {row:?}");
    stage.release(to, MouseButton::Left, Modifiers::none());
}

/// A target that was left out is read by itself: only once no page of another one is on its way,
/// and a read of it that was declined is tried again as it was, for it alone.
#[test]
fn a_target_that_was_left_out_is_read_and_tried_again_by_itself() {
    covers!(UI: "FS-211", "PRD-015");
    let rig = peopled();
    rig.network.emulated(|firestore| {
        for at in 0..60 {
            let fields = json!({"age": {"integerValue": "50"}});
            firestore.put("(default)", &format!("users/p{at:02}"), fields);
        }
    });
    rig.set("safety.large_read_items", 1_000);
    let mut stage = result(&rig);
    stage.change(|view, _, cx| view.lose_connection("Shop, live", cx));
    rig.looks(&mut stage);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Refresh");
    stage.change(|view, _, cx| view.close_connections(cx));
    rig.looks(&mut stage);
    rig.settle(&mut stage);
    let button = |stage: &mut Stage<AppView>, what: &str| {
        let tree = stage.tree();
        let mut all = tree.all("Button");
        all.find(|it| it.name.starts_with(what)).cloned().unwrap()
    };
    let alone = format!("Read {LIVE}");
    assert!(!button(&mut stage, &alone).disabled);
    rig.network.forget_sent();
    rig.network.gate.hold();
    let more = button(&mut stage, "Load more");
    stage.click(&more);
    rig.looks(&mut stage);
    let waits = button(&mut stage, &alone);
    assert!(waits.disabled);
    let why = "Another target is being read.";
    assert!(waits.description.contains(why), "{waits}");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(queries(&rig), 1);

    rig.set("safety.large_read_items", 10);
    rig.settle(&mut stage);
    let read = button(&mut stage, &alone);
    stage.click(&read);
    rig.settle(&mut stage);
    rig.press(&mut stage, "escape");
    assert!(says(&mut stage, "One target was not read again"));
    rig.set("safety.large_read_items", 1_000);
    rig.settle(&mut stage);
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!(queries(&rig), 1, "the other target is not read");
    assert!(says(&mut stage, "2 of 2 targets read"));
}

/// The question before a large read is put anew when one of its targets went, and a press that was
/// meant for the one before reads nothing.
#[test]
fn a_large_read_is_asked_anew_when_one_of_its_targets_is_removed() {
    covers!(UI: "PRD-015");
    let rig = peopled();
    rig.set("safety.large_read_items", 60);
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    rig.network.forget_sent();
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    assert!(says(&mut stage, "up to 100 documents"));
    rig.read(&mut stage);
    let button = last(&mut stage, "Button", "Read on");
    stage.hover(&button);
    let all = rig.connections();
    let local = all.iter().find(|it| it.name == "On this machine").unwrap();
    let params = RemoveParams {
        connection: local.id.clone(),
    };
    rig.call_confirming::<Remove>(params, "On this machine")
        .unwrap();
    rig.settle(&mut stage);
    assert!(says(&mut stage, "up to 50 documents"));
    assert!(!says(&mut stage, "100 documents"));
    stage.click(&button);
    rig.settle(&mut stage);
    assert_eq!(queries(&rig), 0);
    rig.click(&mut stage, "Button", "Read on");
    assert_eq!((queries(&rig), ids(&mut stage).len()), (1, 3));
}

#[test]
fn pictures_of_a_result_with_a_connection_that_cannot_be_read() {
    covers!(UI: "UX-046");
    let rig = peopled();
    let mut stage = result(&rig);
    stage.change(|view, _, cx| view.lose_connection("On this machine", cx));
    rig.looks(&mut stage);
    rig.settle(&mut stage);
    pictures(&rig, &mut stage, "targets-connection-lost", false);
}

/// Twenty databases with their reads leave room for the documents in the smallest window, with the
/// list of the targets open and folded away.
#[test]
fn twenty_databases_leave_room_for_the_documents_in_a_narrow_window() {
    covers!(UI: "FS-211", "UX-046");
    let rig = peopled();
    let all = rig.connections();
    let local = all.iter().find(|it| it.name == "On this machine").unwrap();
    let connection = local.id.clone();
    let name = |at: usize| format!("archive-of-the-year-20{at:02}");
    rig.network.emulated(|firestore| {
        for at in 0..20 {
            let fields = json!({"name": {"stringValue": format!("Person {at:02}")}});
            firestore.put(&name(at), &format!("users/p{at:02}"), fields);
        }
    });
    let shop = all.iter().find(|it| it.name == "Shop, live").unwrap();
    let mut databases = vec![DatabaseParams {
        connection: shop.id.clone(),
        database: String::from("(default)"),
    }];
    databases.extend((1..20).map(|at| DatabaseParams {
        connection: connection.clone(),
        database: name(at),
    }));
    rig.call::<Save>(SaveParams {
        name: Some(String::from("Every year")),
        scope: Some(ScopeParams::Databases(databases)),
        query: Some(
            json!({"firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": {"from": [{"collectionId": "users"}]}}),
        ),
        ..SaveParams::default()
    })
    .unwrap();
    let mut stage = building(&rig);
    let row = stage.tree().starting("TreeItem", "Every year");
    stage.click_with(
        row.middle(),
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Run on its databases…");
    confirm(&rig, &mut stage);
    assert!(says(&mut stage, "20 of 20 targets read"));
    for folded in [false, true] {
        if folded {
            rig.adapt(&mut stage, first());
            rig.click(&mut stage, "Button", "Targets");
        }
        let picture = if folded {
            "targets-many-folded"
        } else {
            "targets-many"
        };
        pictures(&rig, &mut stage, picture, false);
        rig.adapt(&mut stage, window(360.0, 640.0));
        let cells = stage.tree();
        let seen: Vec<&Node> = cells
            .all("GridCell")
            .filter(|it| it.height() > 0.0)
            .collect();
        let rows: std::collections::BTreeSet<_> = seen.iter().filter_map(|it| it.row).collect();
        assert!(rows.len() >= 4, "{folded}: {rows:?}");
        // One figure for all of them, which is the same as before.
        assert!(says(&mut stage, "19 reads, not billed"));
        assert_eq!(
            says(&mut stage, "1 read from this database, not billed"),
            !folded
        );
    }
}

#[test]
fn what_is_typed_as_another_collection_is_added_or_cleared_before_the_run() {
    covers!(UI: "FS-211", "UX-083");
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    asks_where(&rig, &mut stage);
    assert!(!last(&mut stage, "Button", "Run").disabled);
    rig.click(&mut stage, "TextInput", "Another collection");
    types(&rig, &mut stage, "orders");
    assert!(last(&mut stage, "Button", "Run").disabled);
    assert!(says(&mut stage, "Add the collection that you typed"));
    rig.click(&mut stage, "Button", "Add");
    assert!(says(&mut stage, "2 targets. At most 100 documents"));
    assert!(!last(&mut stage, "Button", "Run").disabled);
    rig.click(&mut stage, "TextInput", "Another collection");
    types(&rig, &mut stage, "users/ada");
    rig.press(&mut stage, "enter");
    assert!(
        last(&mut stage, "Button", "Run").disabled,
        "it is still there"
    );
    rig.press(&mut stage, "secondary-a");
    rig.press(&mut stage, "backspace");
    assert!(!last(&mut stage, "Button", "Run").disabled);
}

/// What is selected stays selected when a document before it is deleted.
#[test]
fn a_row_stays_selected_when_a_document_before_it_is_deleted() {
    covers!(UI: "FS-211", "UX-207");
    let rig = peopled();
    let mut stage = result(&rig);
    let before = ids(&mut stage).len();
    let chosen = |stage: &mut Stage<AppView>| -> Vec<String> {
        let tree = stage.tree();
        let rows = tree.all("Row").filter(|it| it.selected == Some(true));
        rows.map(|it| it.name.clone()).collect()
    };
    let all: Vec<String> = {
        let tree = stage.tree();
        tree.all("GridCell")
            .filter(|it| it.column == Some(1))
            .map(|it| it.name.clone())
            .collect()
    };
    let (gone, stays) = (all[0].clone(), all[1].clone());
    select(&rig, &mut stage, &stays, gpui::Modifiers::none());
    let selected = chosen(&mut stage);
    assert_eq!(selected.len(), 1, "{all:?}");
    rig.click(&mut stage, "Tab", "users");
    menu_of(&rig, &mut stage, "GridCell", &gone);
    rig.click(&mut stage, "MenuItem", "Delete the document…");
    rig.click(&mut stage, "Button", "Delete the document");
    rig.click(&mut stage, "Tab", "users, several targets");
    assert_eq!(ids(&mut stage).len(), before);
    let marked = format!("{gone} · Deleted");
    assert!(stage.tree().find("GridCell", &marked).is_some());
    assert_eq!(chosen(&mut stage), selected);
}

/// The answer to a deletion comes while others are dragged over.
#[test]
fn escape_selects_no_document_again_that_was_deleted_during_a_drag() {
    covers!(UI: "FS-211", "UX-207");
    for held in [Modifiers::none(), adds()] {
        let rig = peopled();
        let mut stage = result(&rig);
        let tree = stage.tree();
        let cells = tree.all("GridCell").filter(|it| it.column == Some(1));
        let all: Vec<String> = cells.map(|it| it.name.clone()).collect();
        let [gone, stays, from, to] = &all[..4] else {
            panic!("{all:?}")
        };
        rig.click(&mut stage, "Tab", "users");
        menu_of(&rig, &mut stage, "GridCell", gone);
        rig.click(&mut stage, "MenuItem", "Delete the document…");
        rig.network.gate.hold();
        rig.click(&mut stage, "Button", "Delete the document");
        rig.click(&mut stage, "Tab", "users, several targets");
        select(&rig, &mut stage, gone, Modifiers::none());
        select(&rig, &mut stage, stays, Modifiers::shift());
        assert_eq!(selected(&mut stage).len(), 2);
        let at = |stage: &mut Stage<AppView>, id: &str| stage.node("GridCell", id).middle();
        let (from, to) = (at(&mut stage, from), at(&mut stage, to));
        stage.push(from, MouseButton::Left, held, 1);
        stage.pull(to);
        rig.network.gate.release();
        rig.settle(&mut stage);
        assert!(has(&mut stage, "GridCell", &format!("{gone} · Deleted")));
        rig.press(&mut stage, "escape");
        let now = selected(&mut stage);
        assert!(now.len() == 1 && now[0].contains(stays.as_str()), "{now:?}");
        assert_eq!(stage.tree().focused().unwrap().name, *stays);
        stage.release(to, MouseButton::Left, Modifiers::none());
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

// ----- the saved queries that fit a collection --------------------------------------------------

/// Saves a query as `name` for the default database of the connection `of`.
fn kept(rig: &Rig, name: &str, of: &str, query: serde_json::Value) {
    let all = rig.connections();
    let connection = all.iter().find(|it| it.name == of).unwrap().id.clone();
    let database = String::from("(default)");
    rig.call::<Save>(SaveParams {
        name: Some(name.to_owned()),
        scope: Some(ScopeParams::Databases(vec![DatabaseParams {
            connection,
            database,
        }])),
        query: Some(query),
        ..SaveParams::default()
    })
    .unwrap();
}

/// The people whose age is `age`.
fn aged(age: u32) -> serde_json::Value {
    json!({"firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": {"from": [{"collectionId": "users"}],
            "where": {"fieldFilter": {"field": {"fieldPath": "age"}, "op": "EQUAL",
                "value": {"integerValue": age.to_string()}}}}})
}

/// The names of the chips, in their order.
fn chips(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let Some(bar) = tree.find("Toolbar", "Saved queries for this collection") else {
        return Vec::new();
    };
    let inside = tree.all("Button").filter(|it| tree.is_inside(it, bar));
    let names = inside.filter_map(|it| it.name.strip_prefix("Run "));
    names.map(str::to_owned).collect()
}

#[test]
fn the_saved_queries_that_fit_are_chips_that_run_and_are_edited() {
    covers!(UI: "FS-213", "UX-046");
    let rig = peopled();
    for number in 10..19 {
        kept(&rig, &format!("Aged {number}"), "Shop, live", aged(number));
    }
    kept(&rig, "Aged 36", "Shop, live", aged(36));
    kept(&rig, "Of the emulator", "On this machine", aged(1));
    let teams = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": {"from": [{"collectionId": "teams"}]}});
    kept(&rig, "Teams", "Shop, live", teams);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    // Those of this collection on this connection, eight of them.
    assert_eq!(chips(&mut stage).len(), 8);
    assert_eq!(chips(&mut stage)[0], "Aged 10");
    pictures(&rig, &mut stage, "query-chips", false);
    rig.adapt(&mut stage, first());
    // The pencil writes it and reads nothing.
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Edit Aged 11");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert_eq!(last(&mut stage, "TextInput", "Value").value, "11");
    // The rest are in the menu, and run from there.
    rig.click(&mut stage, "Button", "More");
    rig.click(&mut stage, "MenuItem", "Aged 36");
    rig.click(&mut stage, "MenuItem", "Run");
    assert_eq!(
        (queries(&rig), ids(&mut stage)),
        (1, vec![String::from("ada")])
    );
    // One click runs one.
    rig.click(&mut stage, "Button", "Run Aged 12");
    assert_eq!(queries(&rig), 2);
    // Another collection has its own.
    rig.click(&mut stage, "TreeItem", "teams");
    assert_eq!(chips(&mut stage), ["Teams"]);
}

#[test]
fn a_chip_that_asks_is_answered_first_and_one_that_cannot_run_says_why() {
    covers!(UI: "FS-213", "FS-057", "UX-083");
    let rig = peopled();
    let asks = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
        "parameters": [{"name": "least", "type": "integerValue"}],
        "structuredQuery": {"from": [{"collectionId": "users"}],
            "where": {"fieldFilter": {"field": {"fieldPath": "age"}, "op": "GREATER_THAN",
                "value": {"$parameter": "least"}}}}});
    kept(&rig, "Asks", "Shop, live", asks);
    // Two list operators: beyond Standard edition, which this database is.
    let both = |op: &str, field: &str| {
        json!({"fieldFilter": {"field": {"fieldPath": field}, "op": op,
            "value": {"arrayValue": {"values": [{"integerValue": "1"}]}}}})
    };
    let beyond = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": {"from": [{"collectionId": "users"}],
            "where": {"compositeFilter": {"op": "AND", "filters":
                [both("NOT_IN", "age"), both("IN", "score")]}}}});
    kept(&rig, "Beyond", "Shop, live", beyond);
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    let beyond = stage.node("Button", "Run Beyond");
    assert!(
        beyond.disabled && beyond.description.contains("edition"),
        "{beyond}"
    );
    assert!(!stage.node("Button", "Edit Beyond").disabled);
    rig.click(&mut stage, "Button", "Run Asks");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    assert!(stage.tree().nodes.iter().any(|it| it.role == "Dialog"));
    let tree = stage.tree();
    let dialog = tree.nodes.iter().find(|it| it.role == "Dialog").unwrap();
    let field = tree.all("TextInput").find(|it| tree.is_inside(it, dialog));
    let field = field.unwrap().clone();
    stage.click(&field);
    types(&rig, &mut stage, "45");
    confirm(&rig, &mut stage);
    assert_eq!((queries(&rig), ids(&mut stage).len()), (1, 2));
}

#[test]
fn the_current_query_is_saved_in_one_step_and_renamed_at_once() {
    covers!(UI: "FS-213");
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    run(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Actions for the query");
    let offered = last(&mut stage, "MenuItem", "Save current query");
    assert!(!offered.disabled);
    rig.press(&mut stage, "escape");
    // With the builder folded away it stands over the results.
    rig.click(&mut stage, "Button", "Query");
    rig.click(&mut stage, "Button", "Save current query");
    rig.click(&mut stage, "Button", "Query");
    let [name] = chips(&mut stage).try_into().unwrap();
    assert!(name.starts_with("users 2025-12-19T00:00:"), "{name}");
    // It is saved as it is, so there is nothing more to save.
    assert!(stage.tree().find("Button", "Save current query").is_none());
    pictures(&rig, &mut stage, "query-saved-now", true);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Rename");
    assert_eq!(last(&mut stage, "TextInput", "Name").value, name);
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "Older");
    rig.press(&mut stage, "enter");
    assert_eq!(chips(&mut stage), ["Older"]);
}

#[test]
fn the_chips_are_spoken_and_walked_at_every_width() {
    covers!(UI: "FS-213", "UX-044", "UX-121");
    let rig = peopled();
    for number in 10..14 {
        kept(&rig, &format!("Aged {number}"), "Shop, live", aged(number));
    }
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("the chips", setup, &mut stage);
    }
    for width in [360.0, 1_280.0] {
        rig.adapt(&mut stage, window(width, 900.0));
        is_walked("the chips", width, &mut stage);
    }
}

/// Opens the form that saves the query of the tab for databases that are chosen.
fn saves_for_some(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Save");
    types(rig, stage, "People");
    rig.click(stage, "RadioButton", "Chosen databases");
}

#[test]
fn a_query_is_saved_for_databases_of_several_connections() {
    covers!(UI: "FS-056", "FS-212");
    let rig = peopled();
    let mut stage = building(&rig);
    rig.network.forget_sent();
    saves_for_some(&rig, &mut stage);
    let here = |stage: &mut Stage<AppView>, name: &str| {
        let node = stage.node("CheckBox", name);
        node.toggled.as_deref() == Some("True")
    };
    // The one of the tab is chosen at first; none cannot be saved, and the form says so.
    assert!(here(&mut stage, LIVE) && !here(&mut stage, LOCAL));
    rig.click(&mut stage, "CheckBox", LIVE);
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "Choose at least one database."));
    rig.click(&mut stage, "CheckBox", LIVE);
    rig.click(&mut stage, "CheckBox", LOCAL);
    assert!(!says(&mut stage, "Choose at least one database."));
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "The query was saved."));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    // It asks to run on both, and on nothing else.
    menu_of(&rig, &mut stage, "TreeItem", "People");
    rig.click(&mut stage, "MenuItem", "Run on its databases…");
    assert!(here(&mut stage, LIVE) && here(&mut stage, LOCAL));
    let tree = stage.tree();
    let offered = tree.all("CheckBox").map(|it| it.name.clone());
    let offered: Vec<_> = offered.filter(|it| it.ends_with("(default)")).collect();
    assert_eq!(offered, [LIVE, LOCAL]);
    rig.press(&mut stage, "escape");
}

#[test]
fn pictures_of_saving_for_several_databases() {
    covers!(UI: "UX-046", "UX-044", "UX-140");
    let rig = peopled();
    let mut stage = building(&rig);
    saves_for_some(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    pictures(&rig, &mut stage, "saved-for-several", false);
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("saved-for-several", setup, &mut stage);
    }
    is_walked("saved-for-several", 1_920.0, &mut stage);
}

/// It is no refresh that left the target out, and its line does not say so.
#[test]
fn a_target_whose_changed_document_cannot_be_read_again_says_that() {
    covers!(UI: "FS-205");
    let rig = peopled();
    let mut stage = result(&rig);
    let source = stage.tree().starting("Tab", "users").clone();
    stage.click(&source);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Details");
    crate::editing::select(&rig, &mut stage, "berto");
    rig.click(&mut stage, "Button", "Edit");
    crate::editing::types(&rig, &mut stage, "address.city", "Value", "Porto");
    // Others write it too, before FireCraft finds out whether its own change was made, and then it
    // cannot be read.
    let mut theirs = held(&rig, "users/berto").unwrap();
    theirs["address"]["mapValue"]["fields"]["city"] = json!({"stringValue": "Porto"});
    theirs["email"] = json!({"stringValue": "berto@example.com"});
    // The commit is sent again and refused, and one read tells that the change was made.
    rig.network
        .loses_the_next_commit_and_answers(2, "users/berto", theirs);
    rig.press(&mut stage, "ctrl-s");
    rig.confirm(&mut stage);
    crate::editing::wait(&rig, &mut stage);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    let several = stage.tree().starting("Tab", "users, several").clone();
    stage.click(&several);
    rig.settle(&mut stage);
    let line = |stage: &mut Stage<AppView>| stage.tree().starting("ListItem", LIVE).name.clone();
    let said = line(&mut stage);
    assert!(
        said.contains("3 documents loaded, and what is shown may be from before a change"),
        "{said}"
    );
    assert!(!said.contains("with the others"), "{said}");
    let notice = "A document that was changed could not be read again";
    assert!(says(&mut stage, notice));
    rig.click(&mut stage, "Button", "Try again");
    assert!(line(&mut stage).contains("3 documents loaded, all there are"));
    assert!(!says(&mut stage, notice));
}
