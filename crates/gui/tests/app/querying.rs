//! The query builder over the documents of a collection: writing, running, stopping, and what it
//! says while a query is not one yet.

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::{Node, Setup, Stage};
use serde_json::json;

use crate::firestore::{DEFAULT, browse, cells, collection, ids, menu_of, says, stocked, tabs};
use crate::pictures::{first, pictures};
use crate::rig::{Rig, window};
use crate::shell::{is_sound, is_walked, windows};

/// Unfolds the builder in the tab of `users`.
pub fn building(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Query");
    stage
}

/// Types `text` where the focus is.
pub fn types(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    stage.enter(text);
    rig.settle(stage);
}

/// The last `role` named `name`: that of the part that was added last.
pub fn last(stage: &mut Stage<AppView>, role: &str, name: &str) -> Node {
    let tree = stage.tree();
    tree.all(role)
        .filter(|node| node.name == name)
        .last()
        .unwrap_or_else(|| panic!("no {role} {name}"))
        .clone()
}

pub fn choose(rig: &Rig, stage: &mut Stage<AppView>, name: &str, option: &str) {
    let select = last(stage, "ComboBox", name);
    stage.click(&select);
    rig.click(stage, "ListBoxOption", option);
}

/// Adds the condition `field` `operator` `value`, whose type follows the loaded documents.
pub fn condition(rig: &Rig, stage: &mut Stage<AppView>, field: &str, operator: &str, value: &str) {
    rig.click(stage, "Button", "Add condition");
    types(rig, stage, field);
    choose(rig, stage, "Operator", operator);
    if !value.is_empty() {
        let field = last(stage, "TextInput", "Value");
        stage.click(&field);
        types(rig, stage, value);
    }
}

pub fn run(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Run");
}

pub fn queries(rig: &Rig) -> usize {
    let sent = rig.network.sent();
    sent.iter().filter(|it| it.ends_with(":runQuery")).count()
}

#[test]
fn pictures_of_the_builder() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add condition");
    types(&rig, &mut stage, "ag");
    pictures(&rig, &mut stage, "query-completion", true);
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "enter");
    choose(&rig, &mut stage, "Operator", ">");
    rig.press(&mut stage, "tab");
    rig.press(&mut stage, "tab");
    types(&rig, &mut stage, "30");
    rig.click(&mut stage, "Button", "Add group");
    types(&rig, &mut stage, "active");
    choose(&rig, &mut stage, "Type", "Boolean");
    let add = stage.tree();
    let add = add.all("Button").find(|it| it.name == "Add condition");
    let add = add.unwrap().clone();
    stage.click(&add);
    rig.settle(&mut stage);
    types(&rig, &mut stage, "tags");
    choose(&rig, &mut stage, "Operator", "array-contains-any");
    rig.click(&mut stage, "Button", "Add a value");
    types(&rig, &mut stage, "early");
    rig.click(&mut stage, "Button", "Run");
    pictures(&rig, &mut stage, "query-builder", false);
    rig.click(&mut stage, "Button", "Query");
    pictures(&rig, &mut stage, "query-results", true);
    rig.click(&mut stage, "Button", "Query");
    rig.click(&mut stage, "RadioButton", "Builder");
    rig.press(&mut stage, "right");
    pictures(&rig, &mut stage, "query-json", false);
}

#[test]
fn pictures_of_a_query_that_is_not_one_yet() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "age", ">", "x");
    condition(&rig, &mut stage, "a..b", "in", "");
    rig.click(&mut stage, "TextInput", "Limit");
    types(&rig, &mut stage, "0");
    pictures(&rig, &mut stage, "query-refused", true);
}

#[test]
fn a_condition_an_order_and_a_limit_are_written_and_run() {
    covers!(UI: "FS-040", "FS-041", "FS-043");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "age", ">", "");
    choose(&rig, &mut stage, "Type", "Integer");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "30");
    rig.click(&mut stage, "Button", "Add order");
    types(&rig, &mut stage, "age");
    rig.click(&mut stage, "RadioButton", "Descending");
    rig.click(&mut stage, "TextInput", "Limit");
    types(&rig, &mut stage, "3");
    assert!(says(&mut stage, "Documents without the field age"));
    assert!(says(&mut stage, "Changed since the last run"));
    rig.network.forget_sent();
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["dana", "fumiko", "berto"]);
    assert_eq!(rig.network.sent().len(), 1, "{:?}", rig.network.sent());
    assert!(!says(&mut stage, "Changed since the last run"));
    // Folded, it still says what the documents were asked for.
    rig.click(&mut stage, "Button", "Query");
    assert!(says(
        &mut stage,
        "Query: 1 condition · ordered by age · at most 3"
    ));
}

#[test]
fn every_operator_is_offered_and_one_without_a_value_has_no_editor() {
    covers!(UI: "FS-040");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add condition");
    types(&rig, &mut stage, "age");
    rig.click(&mut stage, "ComboBox", "Operator");
    let tree = stage.tree();
    let offered: Vec<_> = tree
        .all("ListBoxOption")
        .map(|it| it.name.as_str())
        .collect();
    assert_eq!(
        offered,
        [
            "==",
            "!=",
            "<",
            "<=",
            ">",
            ">=",
            "between",
            "starts with",
            "array-contains",
            "array-contains-any",
            "in",
            "not-in",
            "is null",
            "is not null",
            "is NaN",
            "is not NaN"
        ]
    );
    // The list scrolls to it.
    for _ in 0..12 {
        rig.press(&mut stage, "down");
    }
    rig.press(&mut stage, "enter");
    assert!(stage.tree().find("TextInput", "Value").is_none());
    assert!(stage.tree().find("ComboBox", "Type").is_none());
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["ghost"]);
}

#[test]
fn groups_are_built_five_deep_with_the_keyboard_alone() {
    covers!(UI: "FS-042", "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    /// Goes on with Tab, or back, to the control named `name`.
    fn to(rig: &Rig, stage: &mut Stage<AppView>, key: &str, name: &str) {
        for _ in 0..80 {
            rig.press(stage, key);
            if stage.tree().focused().is_some_and(|it| it.name == name) {
                return;
            }
        }
        panic!("{name} is not reached");
    }
    to(&rig, &mut stage, "tab", "Add group");
    for depth in 0..5 {
        rig.press(&mut stage, "enter");
        // The focus is in the field of the condition that came with the group.
        assert_eq!(stage.tree().focused().unwrap().name, "Field", "{depth}");
        types(&rig, &mut stage, "age");
        rig.press(&mut stage, "escape");
        to(&rig, &mut stage, "tab", "Add group");
    }
    let tree = stage.tree();
    let groups = tree
        .all("Group")
        .filter(|it| it.name == "Group of conditions");
    assert_eq!(groups.count(), 5);
    let conditions = tree
        .all("Group")
        .filter(|it| it.name.starts_with("Condition "));
    assert_eq!(conditions.count(), 5);
    // One is taken out again, and the focus stays in the builder.
    to(&rig, &mut stage, "shift-tab", "Remove the condition");
    rig.press(&mut stage, "enter");
    let tree = stage.tree();
    assert_eq!(
        tree.all("Group")
            .filter(|it| it.name.starts_with("Condition "))
            .count(),
        4
    );
    assert!(tree.focused().is_some());
}

#[test]
fn a_condition_moves_through_its_menu() {
    covers!(UI: "FS-042");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "age", ">", "1");
    condition(&rig, &mut stage, "name", "==", "x");
    let fields = |stage: &mut Stage<AppView>| -> Vec<String> {
        let tree = stage.tree();
        let fields = tree.all("TextInput").filter(|it| it.name == "Field");
        fields.map(|it| it.value.clone()).collect()
    };
    assert_eq!(fields(&mut stage), ["age", "name"]);
    let menu = last(&mut stage, "Button", "Move the condition");
    stage.click(&menu);
    rig.click(&mut stage, "MenuItem", "Move up");
    assert_eq!(fields(&mut stage), ["name", "age"]);
    let menu = last(&mut stage, "Button", "Move the condition");
    stage.click(&menu);
    rig.click(&mut stage, "MenuItem", "Put in a group");
    assert!(stage.tree().find("Group", "Group of conditions").is_some());
    rig.click(&mut stage, "Button", "Move the group");
    rig.click(&mut stage, "MenuItem", "Dissolve the group");
    assert!(stage.tree().find("Group", "Group of conditions").is_none());
    assert_eq!(fields(&mut stage), ["name", "age"]);
}

#[test]
fn each_part_that_is_refused_says_why_and_nothing_is_sent() {
    covers!(UI: "FS-048");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.network.forget_sent();
    condition(&rig, &mut stage, "age", ">", "");
    choose(&rig, &mut stage, "Type", "Integer");
    assert!(says(&mut stage, "Enter a value."));
    let button = stage.node("Button", "Run");
    assert!(button.disabled && button.description.contains("Enter a value"));
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "x");
    assert!(last(&mut stage, "TextInput", "Value").invalid);
    rig.press(&mut stage, "backspace");
    types(&rig, &mut stage, "1");
    // Two conditions that Firestore does not take together.
    condition(&rig, &mut stage, "name", "!=", "a");
    condition(&rig, &mut stage, "name", "!=", "b");
    let button = stage.node("Button", "Run");
    assert!(button.disabled && !button.description.is_empty());
    let field = last(&mut stage, "TextInput", "Field");
    stage.click(&field);
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "a..b");
    assert!(last(&mut stage, "TextInput", "Field").invalid);
    let disabled = stage.node("Button", "Run");
    stage.click(&disabled);
    rig.settle(&mut stage);
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn writing_a_query_asks_nothing_of_the_network() {
    covers!(UI: "FS-054");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Add condition");
    types(&rig, &mut stage, "ci");
    // The fields of the loaded documents, those in maps too.
    rig.click(&mut stage, "ListBoxOption", "address.city");
    assert_eq!(last(&mut stage, "TextInput", "Field").value, "address.city");
    types(&rig, &mut stage, "x");
    rig.press(&mut stage, "backspace");
    rig.click(&mut stage, "Button", "Add order");
    rig.press(&mut stage, "down");
    let tree = stage.tree();
    assert!(tree.all("ListBoxOption").count() > 1);
    rig.press(&mut stage, "escape");
    types(&rig, &mut stage, "age");
    rig.click(&mut stage, "CheckBox", "Every collection named users");
    let node = stage.node("Button", "Run");
    stage.hover(&node);
    as_json(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Query");
    rig.click(&mut stage, "Button", "Query");
    rig.click(&mut stage, "RadioButton", "Builder");
    rig.click(&mut stage, "Button", "Clear");
    for _ in 0..3 {
        rig.settle(&mut stage);
    }
    assert_eq!(rig.network.sent(), Vec::<String>::new());
}

#[test]
fn a_field_that_is_chosen_gives_the_value_its_type() {
    covers!(UI: "FS-054");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add condition");
    types(&rig, &mut stage, "jo");
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "enter");
    assert_eq!(last(&mut stage, "TextInput", "Field").value, "joined");
    assert_eq!(stage.node("ComboBox", "Type").value, "Timestamp");
}

#[test]
fn a_list_is_entered_value_by_value() {
    covers!(UI: "FS-041");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "in", "");
    assert!(says(&mut stage, "Add at least one value"));
    for name in ["Ada Example", "Emil Example"] {
        rig.click(&mut stage, "Button", "Add a value");
        types(&rig, &mut stage, name);
    }
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["ada", "emil"]);
}

#[test]
fn chosen_fields_make_partial_documents_that_say_so() {
    covers!(UI: "FS-045");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    types(&rig, &mut stage, "name");
    run(&rig, &mut stage);
    assert!(
        cells(&mut stage)
            .iter()
            .any(|cell| cell.contains("Ada Example"))
    );
    assert!(!cells(&mut stage).iter().any(|cell| cell.contains("Lisbon")));
    for view in ["Tree", "JSON", "Table"] {
        // The JSON of the query is a radio button of that name too, below this one.
        let all = stage.tree();
        let way = all.all("RadioButton").find(|it| it.name == view);
        let way = way.unwrap().clone();
        stage.click(&way);
        rig.settle(&mut stage);
        assert!(says(&mut stage, "Partial documents"), "{view}");
    }
    rig.click(&mut stage, "Button", "Details");
    let row = stage.tree().starting("GridCell", "ada");
    stage.click(&row);
    rig.settle(&mut stage);
    assert!(says(&mut stage, "ada (partial)"));
}

#[test]
fn a_collection_group_is_queried_from_the_menu_and_names_whole_paths() {
    covers!(UI: "FS-046");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "TreeItem", "orders");
    rig.click(
        &mut stage,
        "MenuItem",
        "Query the collection group with this ID",
    );
    assert_eq!(tabs(&mut stage).last().unwrap(), "orders");
    let paths = ids(&mut stage);
    assert_eq!(paths[0], "orders/0000");

    // Below one document, chosen in the builder.
    assert_eq!(
        stage
            .node("CheckBox", "Every collection named orders")
            .toggled
            .as_deref(),
        Some("True")
    );
    rig.click(&mut stage, "TextInput", "Below the document");
    types(&rig, &mut stage, "users/ada");
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["users/ada/orders/o-1"]);
    // Opening one leads to that document.
    let row = stage.tree().starting("GridCell", "users/ada/orders/o-1");
    stage.click(&row);
    rig.press(&mut stage, "enter");
    assert!(says(&mut stage, "12.5"));
}

#[test]
fn a_running_query_is_stopped_and_one_that_breaks_off_keeps_what_came() {
    covers!(UI: "FS-052", "UX-161");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "!=", "x");
    let before = ids(&mut stage);
    assert!(before.len() > 2);
    rig.network.gate.hold();
    run(&rig, &mut stage);
    // The old documents stay until the first new one comes.
    assert_eq!(ids(&mut stage)[..3], before[..3]);
    let tree = stage.tree();
    let stop = tree
        .all("Button")
        .find(|it| it.name == "Stop")
        .unwrap()
        .clone();
    Rig::comes(&mut stage, "Stop");
    stage.click(&stop);
    rig.settle(&mut stage);
    assert!(stage.tree().find("Button", "Run").is_some());
    assert_eq!(ids(&mut stage)[..3], before[..3]);
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(ids(&mut stage)[..3], before[..3]);

    rig.network
        .firestore(|firestore| firestore.mood = Mood::Breaks(2));
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage).len(), 2);
    assert!(says(&mut stage, "What arrived is shown"));
    pictures(&rig, &mut stage, "query-incomplete", true);
}

#[test]
fn a_late_answer_reaches_no_other_tab() {
    covers!(UI: "FS-052");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    rig.network.gate.hold();
    run(&rig, &mut stage);
    rig.click(&mut stage, "TreeItem", "teams");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(ids(&mut stage), ["blue"]);
    assert_eq!(
        queries(&rig),
        rig.network
            .sent()
            .iter()
            .filter(|it| it.ends_with(":runQuery"))
            .count()
    );
}

#[test]
fn a_query_that_finds_nothing_says_so() {
    covers!(UI: "FS-052");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "nobody");
    run(&rig, &mut stage);
    assert!(says(&mut stage, "No document matches the query."));
    // The builder is still there to change it.
    assert!(stage.tree().find("Button", "Run").is_some());
}

/// The segment of the builder, not the one of the documents.
pub fn as_json(rig: &Rig, stage: &mut Stage<AppView>) {
    let json = last(stage, "RadioButton", "JSON");
    stage.click(&json);
    rig.settle(stage);
}

#[test]
fn the_builder_and_the_json_show_each_others_changes() {
    covers!(UI: "FS-050");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    as_json(&rig, &mut stage);
    let json = stage.node("MultilineTextInput", "Query as JSON");
    assert!(json.value.contains("\"Ada Example\""), "{}", json.value);

    // Changed there, and run from there.
    let changed = json.value.replace("Ada Example", "Emil Example");
    stage.click(&json);
    rig.press(&mut stage, "secondary-a");
    stage.set_clipboard(&changed);
    rig.press(&mut stage, "secondary-v");
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["emil"]);
    rig.click(&mut stage, "RadioButton", "Builder");
    assert_eq!(last(&mut stage, "TextInput", "Value").value, "Emil Example");

    // What cannot be read is said with its place, and the builder waits for it.
    as_json(&rig, &mut stage);
    let json = stage.node("MultilineTextInput", "Query as JSON");
    stage.click(&json);
    rig.press(&mut stage, "secondary-a");
    types(&rig, &mut stage, "{");
    rig.press(&mut stage, "enter");
    types(&rig, &mut stage, "nonsense");
    let json = stage.node("MultilineTextInput", "Query as JSON");
    assert!(
        json.invalid && json.description.starts_with("Line 2"),
        "{json:?}"
    );
    assert!(stage.node("Button", "Run").disabled);
    assert!(stage.node("RadioButton", "Builder").disabled);
    pictures(&rig, &mut stage, "query-json-wrong", true);
}

/// Another query that is put into the text is shown from its beginning, wherever the one before it
/// was scrolled to.
#[test]
fn a_query_that_takes_the_place_of_a_scrolled_one_is_shown_from_its_beginning() {
    covers!(UI: "FS-210");
    let query = |of: &str| {
        let fields: Vec<_> = (0..90)
            .map(|number| json!({"fieldPath": format!("{of}{number}")}))
            .collect();
        let from = json!([{"collectionId": "users"}]);
        json!({"structuredQuery": {"from": from, "select": {"fields": fields}}}).to_string()
    };
    let rig = stocked();
    let mut stage = building(&rig);
    let put = |stage: &mut Stage<AppView>, text: &str| {
        stage.set_clipboard(text);
        rig.click(stage, "Button", "Actions for the query");
        rig.click(stage, "MenuItem", "Paste a query");
        let json = stage
            .tree()
            .find("MultilineTextInput", "Query as JSON")
            .cloned();
        json.map(|json| (json.bounds.expect("it is drawn")[1], json.value))
    };
    put(&mut stage, &query("a"));
    as_json(&rig, &mut stage);
    let json = stage.node("MultilineTextInput", "Query as JSON");
    let [left, first, ..] = json.bounds.expect("it is drawn");
    stage.click_at((left + 20.0, first + 12.0));
    rig.press(&mut stage, "ctrl-end");
    let json = stage.node("MultilineTextInput", "Query as JSON");
    let top = json.bounds.expect("it is drawn")[1];
    assert!(top < first - 500.0, "{top} {first}");
    let (top, text) = put(&mut stage, &query("b")).expect("it is still written as JSON");
    assert!(text.contains("\"b89\""), "{text:.200}");
    assert!((top - first).abs() < 1.0, "{top} {first}");
}

/// A query as it stands in the body of a request.
const AGE: &str = r#"{"structuredQuery": {
    "from": [{"collectionId": "users"}],
    "where": {"fieldFilter": {"field": {"fieldPath": "age"}, "op": "GREATER_THAN",
        "value": {"integerValue": "30"}}},
    "limit": 5}}"#;

#[test]
fn a_query_is_pasted_and_one_that_cannot_be_read_says_why() {
    covers!(UI: "FS-210");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.network.forget_sent();
    let paste = |stage: &mut Stage<AppView>, text: &str| {
        stage.set_clipboard(text);
        rig.click(stage, "Button", "Actions for the query");
        rig.click(stage, "MenuItem", "Paste a query");
    };
    paste(&mut stage, AGE);
    assert_eq!(last(&mut stage, "TextInput", "Field").value, "age");
    assert_eq!(last(&mut stage, "TextInput", "Value").value, "30");
    assert_eq!(stage.node("TextInput", "Limit").value, "5");
    paste(&mut stage, "not a query");
    assert!(says(&mut stage, "What was pasted is not a query"));
    // What was there is there still.
    assert_eq!(last(&mut stage, "TextInput", "Value").value, "30");
    rig.click(&mut stage, "Button", "Dismiss");
    assert!(!says(&mut stage, "What was pasted is not a query"));
    // One of another collection runs in a tab of its own.
    paste(
        &mut stage,
        r#"{"from": [{"collectionId": "teams"}], "limit": 1}"#,
    );
    assert!(says(&mut stage, "not what this tab shows"));
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    rig.click(&mut stage, "Button", "Run in its own tab");
    assert_eq!(ids(&mut stage), ["blue"]);

    rig.click(&mut stage, "Button", "Actions for the query");
    rig.click(&mut stage, "MenuItem", "Copy the query as JSON");
    assert!(
        stage
            .clipboard()
            .unwrap()
            .contains("\"collectionId\": \"teams\"")
    );
}

/// Leads through the states of the builder and checks each in every one of `setups`.
fn each_state(setups: &[Setup], mut check: impl FnMut(&str, Setup, &mut Stage<AppView>)) {
    let rig = stocked();
    let mut stage = building(&rig);
    let mut everywhere = |state: &str, stage: &mut Stage<AppView>| {
        for setup in setups {
            rig.adapt(stage, *setup);
            check(state, *setup, stage);
        }
        rig.adapt(stage, first());
    };
    everywhere("empty", &mut stage);
    // It is in view as long as nothing below it was scrolled to.
    rig.click(&mut stage, "CheckBox", "Every collection named users");
    let every = stage.node("CheckBox", "Every collection named users");
    assert_eq!(every.toggled.as_deref(), Some("True"));
    condition(&rig, &mut stage, "age", ">", "x");
    condition(&rig, &mut stage, "tags", "array-contains-any", "");
    rig.click(&mut stage, "Button", "Add a value");
    types(&rig, &mut stage, "early");
    rig.click(&mut stage, "Button", "Add group");
    types(&rig, &mut stage, "address");
    choose(&rig, &mut stage, "Type", "Map");
    rig.click(&mut stage, "Button", "Add a field");
    types(&rig, &mut stage, "city");
    for name in ["Add order", "Add order", "Add field"] {
        rig.click(&mut stage, "Button", name);
        types(&rig, &mut stage, "age");
        rig.press(&mut stage, "escape");
    }
    everywhere("every part", &mut stage);
    rig.click(&mut stage, "Button", "Clear");
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    run(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Query");
    everywhere("folded", &mut stage);
    rig.click(&mut stage, "Button", "Query");
    as_json(&rig, &mut stage);
    everywhere("JSON", &mut stage);
}

#[test]
fn every_state_of_the_builder_speaks_and_its_targets_are_large_enough() {
    covers!(UI: "UX-044", "UX-120", "UX-126");
    each_state(&windows(&[Pointer::Fine, Pointer::Coarse]), is_sound);
}

#[test]
fn the_keyboard_walks_the_builder() {
    covers!(UI: "UX-121");
    each_state(&windows(&[Pointer::Fine]), |state, setup, stage| {
        is_walked(state, setup.width, stage);
    });
}

#[test]
fn totals_are_written_calculated_and_shown_over_the_documents() {
    covers!(UI: "FS-047");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "age", ">", "");
    choose(&rig, &mut stage, "Type", "Integer");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "30");
    let before = ids(&mut stage);
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Add total");
    rig.click(&mut stage, "Button", "Add total");
    choose(&rig, &mut stage, "Calculate", "Average of");
    assert!(stage.node("Button", "Calculate").disabled);
    let field = last(&mut stage, "TextInput", "Field to calculate");
    stage.click(&field);
    types(&rig, &mut stage, "age");
    rig.click(&mut stage, "Button", "Add total");
    choose(&rig, &mut stage, "Calculate", "Sum of");
    let field = last(&mut stage, "TextInput", "Field to calculate");
    stage.click(&field);
    types(&rig, &mut stage, "stats.orders");
    // Nothing is sent before it is asked for.
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
    rig.click(&mut stage, "Button", "Calculate");
    let sent = rig.network.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].ends_with(":runAggregationQuery"));
    assert!(says(&mut stage, "Average of age"));
    assert!(says(&mut stage, "Of the query: 1 condition"));
    assert!(says(&mut stage, "Only documents that hold"));
    assert_eq!(ids(&mut stage)[..3], before[..3]);
    is_sound("totals", first(), &mut stage);
    pictures(&rig, &mut stage, "query-totals", true);
    rig.click(&mut stage, "Button", "Hide the totals");
    assert!(!says(&mut stage, "Of the query: 1 condition"));

    rig.network
        .firestore(|firestore| firestore.mood = Mood::Invalid);
    rig.click(&mut stage, "Button", "Calculate");
    assert!(says(&mut stage, "The totals were not calculated."));
    pictures(&rig, &mut stage, "query-totals-refused", true);
    assert_eq!(ids(&mut stage)[..2], before[..2]);
}

#[test]
fn a_refused_query_shows_the_index_it_may_need_and_copies_the_list() {
    covers!(UI: "FS-051");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    rig.click(&mut stage, "Button", "Add order");
    types(&rig, &mut stage, "age");
    rig.click(&mut stage, "RadioButton", "Descending");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Invalid);
    run(&rig, &mut stage);
    assert!(says(&mut stage, "The request was refused."));
    let section = stage.node("Group", "Index this query may need");
    assert!(!section.name.is_empty());
    assert!(says(&mut stage, "FireCraft derived this list"));
    pictures(&rig, &mut stage, "query-index", true);
    rig.click(&mut stage, "Button", "Copy the list");
    let copied = stage.clipboard();
    assert_eq!(
        copied.as_deref(),
        Some("Collection users\nname: ascending\nage: descending\n__name__: descending")
    );
}

#[test]
fn the_loaded_rows_are_filtered_without_a_request_and_then_on_the_server() {
    covers!(UI: "FS-053");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.network.forget_sent();
    rig.click(&mut stage, "Button", "Filter loaded rows");
    // The search has the focus.
    types(&rig, &mut stage, "berto");
    assert_eq!(ids(&mut stage), ["berto"]);
    assert!(says(&mut stage, "1 of 7 loaded rows"));
    assert!(says(&mut stage, "Loaded rows only."));
    assert!(says(&mut stage, "server's result may differ"));
    assert!(stage.node("Button", "Run on server").disabled);
    // The other views show the same.
    rig.click(&mut stage, "RadioButton", "Tree");
    let cells_there = cells(&mut stage);
    assert!(cells_there.iter().any(|cell| cell.contains("berto")));
    assert!(!cells_there.iter().any(|cell| cell.contains("chidi")));
    rig.click(&mut stage, "RadioButton", "Table");
    rig.click(&mut stage, "Button", "Clear the filter");
    condition(&rig, &mut stage, "age", ">", "");
    choose(&rig, &mut stage, "Type", "Integer");
    let value = last(&mut stage, "TextInput", "Value");
    stage.click(&value);
    types(&rig, &mut stage, "40");
    let filtered = ids(&mut stage);
    assert_eq!(filtered, ["berto", "dana", "fumiko"]);
    is_sound("filter", first(), &mut stage);
    pictures(&rig, &mut stage, "query-filter", true);
    // Folded, it still says that not every row is there.
    rig.click(&mut stage, "Button", "Filter loaded rows");
    assert!(says(&mut stage, "Loaded rows only: 3 of 7"));
    rig.click(&mut stage, "Button", "Edit the filter");
    assert!(rig.network.sent().is_empty(), "{:?}", rig.network.sent());
    rig.click(&mut stage, "Button", "Run on server");
    assert_eq!(queries(&rig), 1);
    assert_eq!(rig.network.sent().len(), 1);
    assert_eq!(ids(&mut stage).len(), filtered.len());
    assert!(says(&mut stage, "Query: 1 condition"));
}

#[test]
fn a_filter_that_nothing_passes_says_so() {
    covers!(UI: "FS-053");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    types(&rig, &mut stage, "nobody at all");
    assert!(says(
        &mut stage,
        "None of the loaded rows passes the filter."
    ));
    rig.click(&mut stage, "Button", "Clear the filter");
    assert_eq!(ids(&mut stage).len(), 7);
}

#[test]
fn a_start_and_an_end_are_shown_and_go_with_the_order_they_are_of() {
    covers!(UI: "FS-207", "UX-046");
    let rig = stocked();
    let mut stage = building(&rig);
    stage.set_clipboard(
        r#"{"from": [{"collectionId": "users"}], "orderBy": [{"field": {"fieldPath": "age"}}],
        "startAt": {"values": [{"integerValue": "33"}], "before": true},
        "endAt": {"values": [{"integerValue": "47"}], "before": true}}"#,
    );
    rig.click(&mut stage, "Button", "Actions for the query");
    rig.click(&mut stage, "MenuItem", "Paste a query");
    let held = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let values = tree.all("TextInput").filter(|it| it.name == "Value");
        values.map(|it| it.value.clone()).collect::<Vec<_>>()
    };
    assert_eq!(held(&mut stage), ["33", "47"]);
    assert!(stage.node("RadioButton", "Ends before").toggled.as_deref() == Some("True"));
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["emil", "ada", "berto"]);
    pictures(&rig, &mut stage, "query-range", true);
    rig.click(&mut stage, "Button", "Remove the end");
    assert_eq!(held(&mut stage), ["33"]);
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["emil", "ada", "berto", "fumiko", "dana"]);
    // A change of the order takes the value away, and the view says so.
    rig.click(&mut stage, "RadioButton", "Descending");
    assert!(held(&mut stage).is_empty());
    assert!(says(
        &mut stage,
        "values of the start or the end were removed"
    ));
}

#[test]
fn a_start_is_entered_and_taken_from_a_document() {
    covers!(UI: "FS-207");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add order");
    types(&rig, &mut stage, "age");
    rig.click(&mut stage, "Button", "Add a start");
    types(&rig, &mut stage, "41");
    rig.click(&mut stage, "RadioButton", "Starts after");
    rig.click(&mut stage, "Button", "Add an end");
    types(&rig, &mut stage, "50");
    rig.network.forget_sent();
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["fumiko"]);
    rig.click(&mut stage, "Button", "Remove the end");
    rig.click(&mut stage, "Button", "Remove the start");
    run(&rig, &mut stage);
    assert_eq!(queries(&rig), 2);
    menu_of(&rig, &mut stage, "GridCell", "berto");
    rig.click(&mut stage, "MenuItem", "Start after this document");
    assert_eq!(queries(&rig), 2, "it is written, and not run");
    pictures(&rig, &mut stage, "query-start-after", false);
    rig.adapt(&mut stage, first());
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["fumiko", "dana"]);
}

#[test]
fn a_text_is_found_by_its_start_and_a_number_between_two() {
    covers!(UI: "FS-206");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "starts with", "D");
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["dana"]);
    rig.click(&mut stage, "Button", "Clear");
    condition(&rig, &mut stage, "age", "between", "");
    for kind in ["Integer", "Integer"] {
        let tree = stage.tree();
        let types = tree.all("ComboBox").filter(|it| it.name == "Type");
        let text = types.into_iter().find(|it| !it.value.contains(kind));
        if let Some(select) = text.cloned() {
            stage.click(&select);
            rig.click(&mut stage, "ListBoxOption", kind);
        }
    }
    let tree = stage.tree();
    let values: Vec<_> = tree
        .all("TextInput")
        .filter(|it| it.name == "Value")
        .cloned()
        .collect();
    assert_eq!(values.len(), 2);
    for (field, text) in values.iter().zip(["36", "47"]) {
        stage.click(field);
        types(&rig, &mut stage, text);
    }
    pictures(&rig, &mut stage, "query-between", false);
    rig.adapt(&mut stage, first());
    run(&rig, &mut stage);
    assert_eq!(ids(&mut stage), ["ada", "berto", "fumiko"]);
    // The JSON shows the two conditions that are sent.
    as_json(&rig, &mut stage);
    let text = stage.node("MultilineTextInput", "Query as JSON").value;
    assert!(text.contains("GREATER_THAN_OR_EQUAL") && text.contains("LESS_THAN_OR_EQUAL"));
}

#[test]
fn a_filter_says_that_a_field_was_not_asked_for() {
    covers!(UI: "FS-053");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    types(&rig, &mut stage, "name");
    run(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Query");
    rig.click(&mut stage, "Button", "Filter loaded rows");
    condition(&rig, &mut stage, "age", "==", "x");
    assert!(says(&mut stage, "The query did not ask for age"));
}

#[test]
fn the_emulator_says_what_it_does_not_check_and_what_it_does_not_serve() {
    covers!(UI: "FS-174", "FS-305");
    let unchecked = "The emulator does not check which indexes a query needs";
    let advice = "Add an order on a field before it, then run the query again.";
    let rig = stocked();
    let mut stage = building(&rig);
    assert!(!says(&mut stage, unchecked), "a real database does");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::NoKeyScans);
    rig.click(&mut stage, "Button", "Run");
    assert!(says(&mut stage, "Google answered:") && !says(&mut stage, advice));

    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "On this machine");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "TreeItem", "drafts");
    rig.click(&mut stage, "Button", "Query");
    assert!(says(&mut stage, unchecked));
    rig.adapt(&mut stage, window(360.0, 760.0));
    assert!(says(&mut stage, unchecked), "in a narrow window too");
    rig.adapt(&mut stage, first());
    rig.network
        .emulated(|firestore| firestore.mood = Mood::NoKeyScans);
    rig.click(&mut stage, "Button", "Run");
    assert!(says(&mut stage, "The emulator answered:") && says(&mut stage, advice));
    pictures(&rig, &mut stage, "query-emulator", true);
}

#[test]
fn a_tab_says_that_it_shows_a_query_after_a_restart_too() {
    covers!(UI: "FS-300");
    let rig = stocked();
    let mut stage = building(&rig);
    let kind = |stage: &mut Stage<AppView>| stage.node("Tab", "users").description;
    assert!(kind(&mut stage).contains("Collection"));
    condition(&rig, &mut stage, "age", ">", "30");
    assert!(
        kind(&mut stage).contains("Collection"),
        "it shows what was read"
    );
    rig.click(&mut stage, "Button", "Run");
    let said = kind(&mut stage);
    assert!(said.contains("Query result"), "{said}");
    rig.clock.advance(std::time::Duration::from_secs(10));
    rig.settle(&mut stage);
    drop(stage);
    let mut stage = rig.mount_again(first());
    assert_eq!(kind(&mut stage), said);
}
