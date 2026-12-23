//! The activity log's own commands: what a change left in it, listed, shown, exported and cleared
//! (JOB-120 to JOB-123).

use firecraft_store::Found;
use firecraft_store::activity::Activity;

use super::look_up::RECORDS;
use super::writes::*;
use super::*;

/// A project after each of the six commands.
fn worked() -> Project {
    let project = project();
    for index in 0..6 {
        let (id, params, confirm) = each(&project).swap_remove(index);
        project.change(id, &params, confirm).ok();
        // Each finds the two documents as they were.
        project.documents(|documents| {
            documents.put(DB, "users/alice", alice());
            documents.put(DB, "users/bob", bob());
            documents.remove(DB, "users/new");
        });
        project
            .rig
            .clock
            .advance(std::time::Duration::from_secs(60));
    }
    project
}

fn numbers(output: &Value) -> Vec<u64> {
    output["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["entry"].as_u64().unwrap())
        .collect()
}

#[test]
fn the_log_is_listed_newest_first_by_page_and_by_filter() {
    covers!("JOB-120");
    let project = worked();
    let list = |params: Value| project.rig.ok("activity.list", &params);
    let first = list(json!({"limit": 4}));
    let rest = list(json!({"limit": 4, "before": first["next"]}));
    assert_eq!(first["total"], 6);
    let mut all = numbers(&first);
    all.extend(numbers(&rest));
    assert_eq!(all.len(), 6);
    assert!(all.is_sorted_by(|newer, older| newer > older));
    assert_eq!(rest["next"], Value::Null);
    assert_eq!(numbers(&list(json!({"search": "USERS/BOB"}))).len(), 2);
    assert_eq!(numbers(&list(json!({"service": "firestore"}))).len(), 6);
    assert!(numbers(&list(json!({"service": "auth"}))).is_empty());
    assert!(numbers(&list(json!({"outcome": "failed"}))).is_empty());
    assert_eq!(numbers(&list(json!({"connection": project.id}))).len(), 6);
    let newest = first["entries"][0]["time"].clone();
    assert_eq!(numbers(&list(json!({"since": newest}))), all[..1]);
    assert_eq!(numbers(&list(json!({"until": newest}))), all[1..]);
    let refused = project
        .rig
        .run("activity.list", &json!({"since": "yesterday"}));
    assert_eq!(code(refused), "activity.time_invalid");
}

/// `more` entries like the first one of the log after those there are.
pub(super) fn grown(project: &Project, more: usize) {
    project.with_store(async |store| {
        let numbers = store.sequences::<Activity>().await.unwrap();
        let found = store.numbered::<Activity>(&numbers[..1]).await.unwrap();
        let [(_, Found::Present(entry))] = &found[..] else {
            panic!("the entry is not there");
        };
        for _ in 0..more {
            store.append::<Activity>(entry.clone()).await.unwrap();
        }
    });
}

#[test]
fn how_many_there_are_is_said_to_be_a_limit_until_the_whole_log_was_read() {
    covers!("JOB-120", "LOC-015");
    let project = project();
    let params = project.edit("users/bob", &json!({"nick": "Robbie"}), &["nick"]);
    project.change(UPDATE, &params, None).ok();
    let kept = project.source.kv.entries(RECORDS);
    grown(&project, 600);
    // The oldest entry cannot be read.
    let grown = project.source.kv.entries(RECORDS);
    let newer: Vec<_> = grown.into_iter().filter(|it| !kept.contains(it)).collect();
    project.damages_new_entries(&newer);
    let list = |params: Value| project.rig.ok("activity.list", &params);
    let first = list(json!({"limit": 2}));
    assert_eq!(first["read_to_end"], false);
    assert_eq!(
        (&first["total"], &first["unreadable"]),
        (&json!(601), &json!(0))
    );
    let oldest = first["next"].as_u64().unwrap().saturating_sub(597);
    let last = list(json!({"limit": 2, "before": oldest}));
    assert_eq!(last["read_to_end"], true);
    assert_eq!(
        (&last["total"], &last["unreadable"]),
        (&json!(600), &json!(1))
    );
}

#[test]
fn a_page_of_a_long_log_reads_no_further_back_than_it_must() {
    covers!("JOB-120");
    let project = project();
    let params = project.edit("users/bob", &json!({"nick": "Robbie"}), &["nick"]);
    let first = project.change(UPDATE, &params, None).ok()["entry"].clone();
    let undo = json!({"entry": first});
    project
        .change("activity.undo", &undo, Some("users/bob"))
        .ok();
    // Many more changes, which undo nothing.
    grown(&project, 600);
    let list = |params: Value| project.rig.ok("activity.list", &params);
    let page = list(json!({"limit": 2}));
    assert_eq!((numbers(&page).len(), &page["total"]), (2, &json!(602)));
    let page = list(json!({"limit": 2, "search": "bob"}));
    assert_eq!(numbers(&page).len(), 2);
    assert_eq!(page["total"], Value::Null, "it read what it did not need");
    assert!(page["next"].is_u64());
    // To the end, page by page: each entry once, and how many there are.
    let mut all = Vec::new();
    let mut before = Value::Null;
    let last = loop {
        let page = list(json!({"limit": 200, "search": "bob", "before": before}));
        all.extend(numbers(&page));
        before = page["next"].clone();
        if before.is_null() {
            break page;
        }
    };
    assert_eq!((all.len(), &last["total"]), (602, &json!(602)));
    assert!(all.is_sorted_by(|newer, older| newer > older));
    // What a later change undid is known however far back it is.
    let oldest = last["entries"].as_array().unwrap().last().unwrap();
    assert_eq!(oldest["entry"], first);
    assert_eq!(oldest["not_undoable"], "already_undone");
    assert_eq!(list(json!({"search": "nobody"}))["total"], 0);
}

#[test]
fn an_entry_is_shown_with_what_was_there_before() {
    covers!("JOB-120");
    let project = worked();
    let entry = &project.log()[1];
    let shown = project
        .rig
        .ok("activity.get", &json!({"entry": entry["entry"]}));
    assert_eq!(shown["change"]["command"], SELECTED);
    assert_eq!(shown["change"]["project"], "demo-project");
    let before = shown["before"].as_array().unwrap();
    assert_eq!(before.len(), 2);
    let alice: Value = serde_json::from_str(before[0]["document"].as_str().unwrap()).unwrap();
    assert_eq!(alice["data"]["age"], 40);
    let missing = project.rig.run("activity.get", &json!({"entry": 999}));
    assert_eq!(code(missing), "activity.entry_not_found");
}

#[test]
fn the_export_holds_values_and_earlier_versions_only_when_asked() {
    covers!("JOB-122");
    let project = worked();
    let params = project.edit("users/bob", &json!({"nick": "Robbie"}), &["nick"]);
    project.change(UPDATE, &params, None).ok();
    let export = |params: Value| {
        let output = project.rig.ok("activity.export", &params);
        output["contents"].as_str().unwrap().to_owned()
    };
    let plain = export(json!({}));
    let lines: Vec<Value> = plain
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 8, "the header and an entry a line");
    assert_eq!(lines[0]["formatVersion"], 1);
    assert_eq!(lines[1]["command"], CREATE, "the oldest first");
    assert_eq!(lines[7]["parameters"]["fieldPaths"], json!(["nick"]));
    for value in ["Robbie", "Bobby", "Colombo"] {
        assert!(!plain.contains(value), "{value}");
    }
    let values = export(json!({"values": true}));
    assert!(values.contains("Robbie") && !values.contains("Bobby"));
    let images = export(json!({"before_images": true}));
    assert!(images.contains("Bobby") && !images.contains("Robbie"));
}

#[test]
fn the_log_is_cleared_with_its_confirmation() {
    covers!("JOB-123");
    let project = worked();
    let clear = |confirm: Option<&str>| {
        let options = crate::Options {
            confirm: confirm.map(str::to_owned),
        };
        project
            .rig
            .stream("activity.clear", &json!({}), options)
            .outcome
    };
    assert_eq!(code(clear(None)), "command.confirmation_required");
    assert_eq!(code(clear(Some("yes"))), "command.confirmation_required");
    assert_eq!(project.log().len(), 6);
    clear(Some("activity")).unwrap();
    assert!(project.log().is_empty());
}
