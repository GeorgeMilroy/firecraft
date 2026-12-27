//! The acceptance scenarios A1 to A9 and A11 of the Firestore specification
//! (`docs/specs/007-firestore.md`, section 12), each played to its end by a user of the desktop
//! interface: the keyboard, the pointer and the accessibility tree on one side, the real engine,
//! store and client between, and the pinned emulator on the other (QA-052). Each test starts a
//! suite of its own, so none meets the data of another. One test more plays what A2 and A7 do
//! together: a page that comes back after the user changed what it held.
//!
//! The browser's half of FS-170, the same scenarios in the web app, is not proven here.

#[path = "scenarios/play.rs"]
mod play;

use firecraft_testkit::covers;
use gpui::Modifiers;
use serde_json::{Value, json};

use play::Play;

fn text(value: &str) -> Value {
    json!({"stringValue": value})
}

fn whole(value: i64) -> Value {
    json!({"integerValue": value.to_string()})
}

/// 120 orders, `n000` to `n119`, of which every third is paid.
fn orders() -> Vec<(String, Value)> {
    (0..120)
        .map(|at| {
            let status = if at % 3 == 0 { "paid" } else { "open" };
            let fields = json!({"status": text(status), "total": whole(at)});
            (format!("orders/n{at:03}"), fields)
        })
        .collect()
}

fn names(range: std::ops::Range<usize>) -> Vec<String> {
    range.map(|at| format!("n{at:03}")).collect()
}

/// Adds the condition `field` `operator`, whose value has the type of the loaded ones.
fn condition(play: &mut Play, field: &str, operator: &str) {
    play.click("Button", "Add condition");
    play.types(field);
    play.keys("escape");
    play.choose("Operator", operator);
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn nested_data_with_a_missing_parent() {
    covers!(E: "FS-170", "QA-052");
    covers!(C: "FS-005", "FS-007");
    let mut play = Play::start(&[("users/u1/sessions/s1".to_owned(), json!({"at": whole(1)}))]);
    assert!(play.held("users/u1").is_none(), "there is no parent");
    play.open_database();
    play.click("TreeItem", "users");
    play.keys("right");
    let users = play.node("TreeItem", "users");
    assert_eq!(users.expanded, Some(true));
    play.assert_says("No documents");

    play.go_to("users/u1");
    play.assert_says("No document at this path");
    play.click("Button", "Collection sessions");
    assert_eq!(play.ids(), ["s1"]);
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn paging_and_counting() {
    covers!(E: "FS-170", "QA-052");
    covers!(C: "FS-009", "FS-010", "FS-044", "FS-140");
    let mut play = Play::start(&orders());
    play.open_database();
    play.forget_sent();
    play.go_to("orders");
    play.assert_says("50 documents loaded, more may exist");
    assert_eq!(play.calls(), ["runQuery"], "nothing is counted");
    let first = play.ids();
    assert_eq!(first, names(0..first.len()));

    play.click("Button", "Load more");
    play.assert_says("100 documents loaded, more may exist");
    assert_eq!(play.calls(), ["runQuery", "runQuery"]);

    play.click("Button", "Previous");
    play.assert_says("50 documents loaded, more may exist");
    assert_eq!(play.ids(), first);
    assert!(!play.has("Button", "Previous"), "it is the first page");
    assert_eq!(play.calls().len(), 2, "no request is sent");

    // The meter by path, before the count and after it.
    let of_orders = |play: &mut Play| {
        play.click("Button", "Menu");
        play.click("MenuItem", "Usage history");
        play.click("RadioButton", "Paths");
        play.assert_says("Emulator requests, not billed");
        play.within("Row", "orders")
    };
    let pages = of_orders(&mut play);
    assert!(pages.contains(r#"GridCell "100""#), "{pages}");
    play.click("Tab", "orders");
    play.forget_sent();

    play.click("Button", "Actions for orders");
    play.click("MenuItem", "Count the documents");
    assert_eq!(play.calls(), ["runAggregationQuery"]);
    let totals = play.within("Group", "Totals");
    for part in ["Count 120", "Of the whole collection", "As of 20"] {
        assert!(totals.contains(part), "{totals}");
    }
    // The estimate of the count makes the sum one.
    let counted = of_orders(&mut play);
    assert!(counted.contains(r#"GridCell "about 101""#), "{counted}");
    // Its tip names the two parts of it.
    let parts = "100 reads counted, and ~1 read estimated for counts";
    assert!(counted.contains(parts), "{counted}");
    assert!(!pages.contains("estimated for counts"), "{pages}");
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn a_page_that_comes_back_shows_what_the_user_changed() {
    covers!(E: "FS-205");
    covers!(C: "FS-044");
    let mut play = Play::start(&orders());
    let size = json!({"key": "behavior.firestore_page_size", "value": 10});
    play.command("settings.set", &size);
    play.settle();
    play.open_database();
    play.go_to("orders");
    play.click("Button", "Load more");
    assert_eq!(play.ids(), names(0..20));

    play.act("n015", "Delete the document…");
    play.click("Button", "Delete the document");
    assert!(play.held("orders/n015").is_none());
    // One among the second page, and one between the last of the first page and it.
    for id in ["n017-new", "n009-new"] {
        play.select("n002", Modifiers::none());
        play.keys("secondary-n");
        play.fill("Document ID", id);
        play.click("Button", "Create");
        assert!(play.held(&format!("orders/{id}")).is_some(), "{id}");
    }
    play.act("n016", "Open in a new tab");
    play.click("Button", "Edit");
    let tree = play.stage.tree();
    let row = tree.get("Group", "total");
    let mut values = tree.all("TextInput").filter(|it| it.name == "Value");
    let value = values.find(|it| tree.is_inside(it, row)).unwrap().clone();
    play.press_on(&value);
    play.keys("secondary-a");
    play.types("7777");
    play.keys("secondary-s");
    play.click("Button", "Save");
    assert_eq!(play.held("orders/n016").unwrap()["total"], whole(7_777));
    play.click("Tab", "orders");

    let shown = |play: &mut Play| (play.ids(), play.column(Some("total")));
    let before = shown(&mut play);
    let mut there = names(0..20);
    there.insert(18, "n017-new".to_owned());
    there.insert(10, "n009-new".to_owned());
    let plain = |id: &String| id.split([' ', ',']).next().unwrap().to_owned();
    assert_eq!(before.0.iter().map(plain).collect::<Vec<_>>(), there);
    assert!(before.0[16].contains("Deleted"), "{:?}", before.0);
    assert!(before.1.iter().any(|total| total.contains("7777")));
    play.forget_sent();
    play.click("Button", "Previous");
    assert_eq!(play.ids(), names(0..10));
    play.click("Button", "Load more");
    let sent = play.sent();
    assert_eq!(play.calls(), ["runQuery"]);
    let time = &sent[0].body["readTime"];
    assert!(time.is_string(), "the page is of the time of the first");
    assert_eq!(shown(&mut play), before);
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn a_query_the_builder_refuses() {
    covers!(E: "FS-170", "QA-052");
    let mut play = Play::start(&orders());
    play.open_database();
    play.go_to("orders");
    play.click("Button", "Query");
    play.forget_sent();
    condition(&mut play, "status", "not-in");
    for at in 0..11 {
        play.click("Button", "Add a value");
        play.types(&format!("state {at}"));
    }
    let run = play.node("Button", "Run");
    assert!(run.disabled);
    for part in ["not-in", "10"] {
        assert!(run.description.contains(part), "{}", run.description);
    }
    play.press_on(&run);
    play.keys("secondary-enter");
    assert!(play.sent().is_empty(), "{:?}", play.sent());
    play.click("Button", "Remove 11");
    assert!(!play.node("Button", "Run").disabled, "10 values are enough");
    // The same key runs what is not refused.
    play.keys("secondary-enter");
    assert_eq!(play.calls(), ["runQuery"]);
    play.forget_sent();
    play.click("Button", "Add group");
    play.types("total");
    play.keys("escape");
    play.fill("Value", "1");
    play.click_first("Button", "Add condition");
    play.types("total");
    play.keys("escape");
    play.fill("Value", "2");
    let run = play.node("Button", "Run");
    let refused = "not-in cannot be used in a query with an OR group.";
    assert!(run.disabled && run.description.contains(refused), "{run:?}");
    play.press_on(&run);
    play.keys("secondary-enter");
    assert!(play.sent().is_empty(), "{:?}", play.sent());
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn builder_and_json_agree() {
    covers!(E: "FS-170", "QA-052");
    let task = |state: &str, rank: i64, size: i64| {
        json!({"state": text(state), "rank": whole(rank), "size": whole(size),
            "note": text("not asked for")})
    };
    let mut play = Play::start(&[
        ("tasks/a".to_owned(), task("new", 2, 1)),
        ("tasks/b".to_owned(), task("done", 3, 1)),
        ("tasks/c".to_owned(), task("held", 1, 5)),
        ("tasks/d".to_owned(), task("new", 1, 7)),
        ("tasks/e".to_owned(), task("held", 2, 9)),
    ]);
    play.open_database();
    play.go_to("tasks");
    play.click("Button", "Query");
    play.click("Button", "Add group");
    play.types("state");
    play.keys("escape");
    play.fill("Value", "new");
    play.click_first("Button", "Add condition");
    play.types("state");
    play.keys("escape");
    play.fill("Value", "held");
    for (field, way) in [("rank", "Ascending"), ("size", "Descending")] {
        play.click("Button", "Add order");
        play.types(field);
        play.keys("escape");
        play.click_last("RadioButton", way);
    }
    for field in ["state", "rank"] {
        play.click("Button", "Add field");
        play.types(field);
        play.keys("escape");
    }
    play.fill("Limit", "4");
    play.click_last("RadioButton", "JSON");
    let json = play.node("MultilineTextInput", "Query as JSON");
    assert!(json.value.contains(r#""op": "OR""#), "{}", json.value);
    let changed = json.value.replace(r#""limit": 4"#, r#""limit": 2"#);
    assert_ne!(changed, json.value);
    play.press_on(&json);
    play.keys("secondary-a");
    // The clipboard is the test stage's own.
    play.stage.set_clipboard(&changed);
    play.keys("secondary-v");
    play.click("RadioButton", "Builder");
    assert_eq!(play.last("TextInput", "Limit").value, "2");

    play.click("Button", "Run");
    assert_eq!(play.ids(), ["d", "c"]);
    let grid = play.within("Grid", "Documents of tasks");
    for field in ["state", "rank"] {
        assert!(grid.contains(&format!("ColumnHeader {field:?}")), "{grid}");
    }
    for field in ["size", "note"] {
        assert!(!grid.contains(&format!("ColumnHeader {field:?}")), "{grid}");
    }
    play.assert_says("Partial documents");
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn types_survive_an_edit() {
    covers!(E: "FS-170", "QA-052");
    covers!(C: "FS-084", "FS-087");
    let large = json!({"integerValue": "9007199254740993"});
    let before = json!({"count": whole(42), "ratio": {"doubleValue": 42.0}, "large": large});
    let mut play = Play::start(&[("measures/m1".to_owned(), before)]);
    play.open_database();
    play.go_to("measures/m1");
    play.click("Button", "Edit");
    play.fill("Name of ratio", "share");
    play.forget_sent();
    play.keys("secondary-s");
    assert!(play.has("Dialog", "Save m1?"));
    play.click("Button", "Save");
    assert!(!play.has("Dialog", "Save m1?"));

    let after = play.held("measures/m1").unwrap();
    let after = after.as_object().unwrap();
    assert_eq!(after.len(), 3, "{after:?}");
    assert_eq!(after["share"]["doubleValue"].as_f64(), Some(42.0));
    assert_eq!(after["count"], whole(42));
    assert_eq!(after["large"], large);
    let sent = play.sent();
    let commits: Vec<_> = sent.iter().filter(|it| it.call == "commit").collect();
    assert_eq!(commits.len(), 1, "{sent:?}");
    let writes = commits[0].body["writes"].as_array().unwrap();
    assert_eq!(writes.len(), 1);
    let mut mask: Vec<_> = writes[0]["updateMask"]["fieldPaths"]
        .as_array()
        .unwrap()
        .iter()
        .map(|path| path.as_str().unwrap())
        .collect();
    mask.sort_unstable();
    assert_eq!(mask, ["ratio", "share"]);
    let shown = play.within("Row", "share");
    assert!(
        shown.contains("Double") && shown.contains("42.0"),
        "{shown}"
    );
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn conflict_on_save() {
    covers!(E: "FS-170", "QA-052");
    covers!(C: "FS-088");
    let mut play = Play::start(&[(
        "orders/o1".to_owned(),
        json!({"status": text("open"), "total": whole(10)}),
    )]);
    play.open_database();
    play.go_to("orders/o1");
    play.click("Button", "Edit");
    play.others_set("orders/o1", "status", &text("paid"));
    let tree = play.stage.tree();
    let row = tree.get("Group", "total");
    let value = tree
        .all("TextInput")
        .find(|it| it.name == "Value" && tree.is_inside(it, row))
        .unwrap()
        .clone();
    play.press_on(&value);
    play.keys("secondary-a");
    play.types("25");
    play.forget_sent();
    play.keys("secondary-s");
    play.click("Button", "Save");
    assert!(play.has("Dialog", "o1 changed while you edited it"));
    assert_eq!(play.calls(), ["commit", "batchGet"]);
    play.assert_says("Yours: 25, Integer");
    let theirs = play.node("ListItem", "Changed: status");
    assert_eq!(
        theirs.description,
        "Before: open, String. Now: paid, String"
    );
    let others = json!({"status": text("paid"), "total": whole(10)});
    assert_eq!(play.held("orders/o1"), Some(others));

    play.click("Button", "Apply my changes to it");
    assert!(play.has("Dialog", "Save o1?"));
    play.click("Button", "Save");
    assert_eq!(play.calls(), ["commit", "batchGet", "commit"]);
    let both = json!({"status": text("paid"), "total": whole(25)});
    assert_eq!(play.held("orders/o1"), Some(both));
    assert!(play.within("Row", "status").contains("paid"));
    assert!(play.within("Row", "total").contains("25"));
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn delete_and_undo() {
    covers!(E: "FS-170", "FS-302", "QA-052");
    covers!(C: "FS-091");
    let mut play = Play::start(&[(
        "orders/o2".to_owned(),
        json!({"status": text("open"), "total": whole(10)}),
    )]);
    let before = play.held("orders/o2");
    play.open_database();
    play.go_to("orders");
    play.forget_sent();
    play.act("o2", "Delete the document…");
    assert!(play.has("AlertDialog", "Delete o2?"));
    // What lies below it is asked for first, and one ID is enough to know.
    let sent = play.sent();
    assert_eq!(play.calls(), ["listCollectionIds"]);
    assert_eq!(sent[0].body["pageSize"], 1, "{sent:?}");
    assert!(!play.says("It has collections below it"));
    play.click("Button", "Delete the document");
    assert!(play.held("orders/o2").is_none());
    play.click("Button", "Undo");
    assert_eq!(play.held("orders/o2"), before);
    assert_eq!(play.listed("orders"), ["o2"]);
    play.click("Button", "Activity");
    let log = play.within("Grid", "Activity");
    for change in ["Delete 1 document", "Undo a change of 1 document"] {
        assert!(log.contains(&format!("Row {change:?}")), "{log}");
    }
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn local_filter_is_labeled() {
    covers!(E: "FS-170", "QA-052");
    let mut play = Play::start(&orders());
    play.open_database();
    play.go_to("orders");
    play.assert_says("50 documents loaded, more may exist");
    play.forget_sent();
    play.click("Button", "Filter loaded rows");
    condition(&mut play, "status", "==");
    play.fill("Value", "paid");
    play.assert_says("Loaded rows only");
    play.assert_says("17 of 50 loaded rows");
    assert!(play.sent().is_empty(), "{:?}", play.sent());
    play.click("Button", "Run on server");
    let sent = play.sent();
    assert_eq!(play.calls(), ["runQuery"]);
    let filter = &sent[0].body["structuredQuery"]["where"]["fieldFilter"];
    assert_eq!(filter["field"]["fieldPath"], "status");
    assert_eq!(
        (&filter["op"], &filter["value"]),
        (&json!("EQUAL"), &text("paid"))
    );
    play.assert_says("40 documents, all loaded");
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn saved_query_with_a_parameter() {
    covers!(E: "FS-170", "QA-052");
    let order = |of: &str, id: &str, paid: &str| {
        let fields = json!({"paid": {"timestampValue": paid}});
        (format!("shops/{of}/orders/{id}"), fields)
    };
    let query = json!({
        "firecraft": "query", "formatVersion": 1, "parent": "shops/{shop}",
        "structuredQuery": {
            "from": [{"collectionId": "orders"}],
            "where": {"fieldFilter": {
                "field": {"fieldPath": "paid"}, "op": "GREATER_THAN_OR_EQUAL",
                "value": {"$parameter": "since"},
            }},
        },
        "parameters": [{"name": "since", "type": "timestampValue"}],
    });
    let mut play = Play::start_with(
        &[
            order("north", "n1", "2026-01-10T09:00:00Z"),
            order("north", "n2", "2026-03-10T09:00:00Z"),
            order("south", "s1", "2026-03-11T09:00:00Z"),
        ],
        &[json!({"name": "Paid since", "scope": "all", "query": query})],
    );
    play.open_database();
    play.forget_sent();
    play.keys("secondary-k");
    play.types("*paid since");
    play.keys("enter");
    // It is opened first, which asks where, and sends nothing (UX-316).
    assert!(play.has("Dialog", "Which collection?"));
    play.assert_says("{shop}");
    play.types("north");
    play.keys("enter");
    assert!(play.sent().is_empty(), "{:?}", play.sent());

    play.click("Button", "Run");
    assert!(play.has("Dialog", "What the query asks for"));
    for asked in ["{shop}", "$since"] {
        play.assert_says(asked);
    }
    play.fill("Value", "2026-03-01T00:00:00Z");
    play.click_last("Button", "Run");
    assert_eq!(play.calls(), ["runQuery"]);
    assert_eq!(play.ids(), ["n2"]);

    // The history has the query as it was saved, and beside it what was answered.
    let runs = play.command("firestore.history.list", &json!({}));
    assert_eq!(runs["entries"].as_array().unwrap().len(), 1, "{runs}");
    let entry = &runs["entries"][0]["entry"];
    let run = play.command("firestore.history.get", &json!({"entry": entry}));
    let answers = &run["answers"];
    assert_eq!(answers["wildcards"], json!({"shop": "north"}));
    let since = answers["values"]["since"].as_str().unwrap();
    assert!(since.contains("2026-03-01T00:00:00"), "{since}");
    play.click("RadioButton", "History");
    play.click("Button", "Run paid >= $since");
    let asks = play.within("Dialog", "What the query asks for");
    assert!(asks.contains(r#""north""#), "{asks}");
    assert!(asks.contains("2026-03-01T00:00:00"), "{asks}");
    assert_eq!(play.calls(), ["runQuery"]);
    play.end();
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn several_documents_in_one_commit() {
    covers!(E: "FS-170", "FS-302", "QA-052");
    covers!(C: "FS-216");
    let order = |total| json!({"status": text("open"), "total": whole(total)});
    let mut play = Play::start(&[
        ("orders/o3".to_owned(), order(3)),
        ("orders/o4".to_owned(), order(4)),
        ("orders/o5".to_owned(), order(5)),
    ]);
    play.open_database();
    play.go_to("orders");
    let all = |play: &mut Play| {
        play.select("o3", Modifiers::none());
        play.select("o4", Modifiers::control());
        play.select("o5", Modifiers::control());
        play.assert_says("3 selected");
    };
    all(&mut play);
    play.others_set("orders/o4", "status", &text("paid"));
    play.act("o4", "Delete 3 documents…");
    play.click("Button", "Delete 3 documents");
    assert_eq!(play.listed("orders"), ["o3", "o4", "o5"]);
    assert!(play.has("Dialog", "Nothing was deleted"));
    play.assert_says("1 of the documents changed after it was read");
    let changed = play.within("Dialog", "Nothing was deleted");
    assert!(changed.contains("orders/o4"), "{changed}");
    assert!(!changed.contains("orders/o3") && !changed.contains("orders/o5"));

    play.click("Button", "Close");
    play.click("Button", "Refresh");
    let before = ["o3", "o4", "o5"].map(|id| play.held(&format!("orders/{id}")));
    all(&mut play);
    play.act("o4", "Delete 3 documents…");
    play.click("Button", "Delete 3 documents");
    assert_eq!(play.listed("orders"), Vec::<String>::new());
    play.forget_sent();
    play.click("Button", "Undo");
    let after = ["o3", "o4", "o5"].map(|id| play.held(&format!("orders/{id}")));
    assert_eq!(after, before);
    let sent = play.sent();
    let commits: Vec<_> = sent.iter().filter(|it| it.call == "commit").collect();
    assert_eq!(commits.len(), 1, "{sent:?}");
    assert_eq!(commits[0].body["writes"].as_array().unwrap().len(), 3);
    play.end();
}
