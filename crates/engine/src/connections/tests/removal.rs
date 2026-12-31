//! What goes with a connection that is removed (CON-136, JOB-139, LOC-073, SEC-079), and the
//! confirmations of changes that weaken a protection (SEC-131).

use std::collections::BTreeMap;

use firecraft_model::{Error, FactValue};
use firecraft_ports::KvStore;
use firecraft_ports::fakes::block_on;
use firecraft_store::activity::{
    self, Activity, ActivityEntry, Effect, SnapshotsRemoved, UndoSnapshot, UndoSnapshots,
};
use firecraft_store::layout::RECORDS;
use firecraft_store::queries::{self, HistoryEntry, KnownName, KnownNames, QueryHistory};
use firecraft_store::records::{Environment, RecordId};
use firecraft_store::retention::Place;
use firecraft_store::usage::UsageHistory;
use firecraft_store::workspace::{SavedViews, Session};
use firecraft_store::{Family, Store};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{Rig, WITH_VAULT, id_of, rig};
use crate::commands::connections::{Remove, RemoveParams};
use crate::connections::removal::NOT_AT_ROOT;
use crate::spec::StoreNeed;
use crate::{CONFIRMATION_REQUIRED, Caller};

const NOW: i64 = 1_766_102_400_000;

pub(super) fn entry(connection: &RecordId) -> ActivityEntry {
    ActivityEntry {
        time: NOW,
        connection_id: connection.clone(),
        connection_name: String::from("demo"),
        environment: Environment::Staging,
        project_id: String::from("demo-project"),
        project_number: None,
        emulator: None,
        database_id: Some(String::from("(default)")),
        principal: None,
        instance: "0".repeat(32),
        command: String::from("firestore.documents.update"),
        effect: Effect::Write,
        parameters: String::from("{}"),
        targets: vec![String::from("users/alice")],
        target_count: 1,
        snapshots: Vec::new(),
        intended: Vec::new(),
        hash_rule: None,
        outcome: None,
        counts: None,
        snapshots_removed: None,
        undoes: None,
    }
}

fn snapshot(connection: &RecordId) -> UndoSnapshot {
    UndoSnapshot {
        entry: 0,
        connection_id: connection.clone(),
        database_id: Some(String::from("(default)")),
        path: String::from("users/alice"),
        before: None,
    }
}

async fn count<F: Family>(store: &Store) -> usize {
    store.list::<F>().await.unwrap().records.len()
}

impl Rig {
    /// Runs `work` with the open store.
    pub(super) fn with_store<T>(&self, work: impl AsyncFnOnce(&mut Store) -> T) -> T {
        block_on(async {
            let mut slot = self.engine.local().hold(StoreNeed::Open).await.unwrap();
            work(slot.store().unwrap()).await
        })
        .unwrap()
    }

    /// Leaves a copy as a migration that stopped would leave it (LOC-022).
    pub(super) fn make_copy(&self) {
        block_on(self.source.kv.make_backup(None)).unwrap().unwrap();
    }

    pub(super) fn has_copy(&self) -> bool {
        block_on(self.source.kv.has_backup()).unwrap().unwrap()
    }

    /// Saves one record of each kind for `connection`: a query run, two names, a day of usage, a
    /// tab, a view with filter values, an entry with a snapshot and an entry without one.
    fn fill(&self, connection: &str) {
        let id = RecordId::parse(connection).unwrap();
        self.with_store(async |store| {
            queries::record_run(
                store,
                HistoryEntry {
                    connection_id: id.clone(),
                    database_id: String::from("(default)"),
                    time: NOW,
                    query: String::from("{}"),
                    parameters: BTreeMap::new(),
                    wildcards: BTreeMap::new(),
                },
            )
            .await
            .unwrap();
            let name = |path: &str| KnownName {
                connection_id: id.clone(),
                database_id: String::from("(default)"),
                path: path.to_owned(),
                last_seen: NOW,
            };
            queries::see_names(store, vec![name(""), name("users")])
                .await
                .unwrap();
            activity::begin(store, entry(&id), vec![snapshot(&id)])
                .await
                .unwrap();
            activity::begin(store, entry(&id), Vec::new())
                .await
                .unwrap();
        });
        self.read(connection, false, "users", 3);
        self.wait(std::time::Duration::from_secs(60));
        self.run(
            "data_views.save",
            &json!({
                "service": "firestore", "pattern": "users", "name": format!("view of {connection}"),
                "view": { "view_kind": "table", "columns": "[]", "sort": "[]", "filter": "[]", "preview": "{}" },
                "filter_values": { "connection": connection, "database": "(default)", "values": "[1]" },
            }),
        )
        .unwrap();
    }

    fn save_tabs(&self, connections: &[&str]) {
        let tabs: Vec<Value> = connections
            .iter()
            .map(|connection| {
                json!({
                    "connection": connection, "service": "firestore",
                    "tab_type": "firestore.collection", "path": "users",
                })
            })
            .collect();
        self.run(
            "workspace_session.save",
            &json!({ "session": { "panes": { "pane": { "tabs": tabs } }, "focused": { "pane": 0, "tab": 1 } } }),
        )
        .unwrap();
    }
}

fn facts(error: &Error, name: &str) -> Vec<FactValue> {
    error
        .facts()
        .iter()
        .filter(|fact| fact.name.as_str() == name)
        .map(|fact| fact.value.clone())
        .collect()
}

/// A connection that has each kind of record is removed with all of them in one batch; its
/// entries stay, marked, or go as asked; another connection keeps its own (CON-136, JOB-139).
#[test]
fn removing_a_connection_removes_what_was_saved_for_it() {
    covers!("CON-136", "JOB-139", "LOC-073");
    for delete_activity in [false, true] {
        let rig = rig();
        let gone = rig.token();
        let stays = rig.emulator();
        rig.fill(&gone);
        rig.fill(&stays);
        rig.save_tabs(&[&gone, &stays]);
        rig.make_copy();
        // Counted, and not written yet.
        rig.read(&gone, false, "users", 5);
        let name = rig
            .list()
            .into_iter()
            .find(|connection| connection["id"] == gone)
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        let params = if delete_activity {
            json!({ "connection": gone, "deleteActivity": true })
        } else {
            json!({ "connection": gone })
        };
        let refused = rig.run("connections.remove", &params).unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
        assert_eq!(refused.fact("undo_lost"), Some(1_u64.into()));
        assert_eq!(refused.fact("deletes_premigration_copy"), Some(true.into()));
        assert_eq!(
            refused.fact("deletes_activity"),
            Some(delete_activity.into())
        );
        assert!(rig.has_copy());
        rig.confirmed("connections.remove", &params, &name).unwrap();
        assert!(!rig.has_copy());
        rig.wait(std::time::Duration::from_secs(60));

        let gone_id = RecordId::parse(&gone).unwrap();
        rig.with_store(async |store| {
            assert_eq!(count::<QueryHistory>(store).await, 1);
            assert_eq!(count::<KnownNames>(store).await, 2);
            assert_eq!(count::<UsageHistory>(store).await, 1);
            assert_eq!(count::<UndoSnapshots>(store).await, 1);
            assert_eq!(count::<SavedViews>(store).await, 2);
            assert_eq!(count::<Session>(store).await, 1);
            let views = store.list::<SavedViews>().await.unwrap().records;
            assert_eq!(
                views
                    .iter()
                    .filter(|view| view.record.filter_values.is_some())
                    .count(),
                1
            );
            let entries = activity::entries(store).await.unwrap();
            assert_eq!(entries.len(), if delete_activity { 2 } else { 4 });
            assert_eq!(count::<Activity>(store).await, entries.len());
            for (_, entry) in entries {
                let marked = entry.connection_id == gone_id && !entry.snapshots.is_empty();
                assert_eq!(
                    entry.snapshots_removed,
                    marked.then_some(SnapshotsRemoved::Deleted)
                );
            }
        });
        let session = rig.run("workspace_session.get", &json!({})).unwrap();
        let tabs = &session["session"]["panes"]["pane"]["tabs"];
        assert_eq!(tabs.as_array().unwrap().len(), 1);
        assert_eq!(tabs[0]["connection"], stays);
        let history = rig
            .run("usage.history.get", &json!({ "period": "today" }))
            .unwrap();
        assert!(!history.to_string().contains(&gone), "{history}");
    }
}

/// A tab that shows one query on several targets names a connection for each. Those of the one that
/// is removed go, wherever it stands among them, and the others stay (CON-136).
#[test]
fn removing_a_connection_removes_its_targets_from_the_tabs_of_others() {
    covers!("CON-136");
    let rig = rig();
    let gone = id_of(&rig.add_token(&json!({ "name": "Shop" })));
    let stays = rig.emulator();
    let target = |connection: &str| json!({"connection": connection, "database": "(default)", "collection": "orders"});
    let tab = |first: &str, targets: &str| {
        json!({
            "connection": first, "service": "firestore",
            "tab_type": "firestore.query_result", "path": "orders",
            "view": {"view_kind": "targets", "columns": targets, "sort": "[]", "preview": ""},
        })
    };
    let both = |first: &str, second: &str| json!([target(first), target(second)]).to_string();
    let damaged = format!("[{{\"connection\":\"{gone}\"");
    let tabs = [
        tab(&stays, &both(&stays, &gone)),
        tab(&gone, &both(&gone, &stays)),
        tab(&stays, &damaged),
    ];
    let split = json!({"split": {
        "direction": "horizontal", "ratio": 5000,
        "first": {"pane": {"tabs": tabs}},
        "second": {"pane": {"tabs": [tab(&stays, &both(&gone, &stays))]}},
    }});
    rig.run(
        "workspace_session.save",
        &json!({"session": {"panes": split, "focused": null}}),
    )
    .unwrap();
    rig.confirmed("connections.remove", &json!({"connection": gone}), "Shop")
        .unwrap();
    let session = rig.run("workspace_session.get", &json!({})).unwrap();
    assert!(!session.to_string().contains(&gone), "{session}");
    let panes = &session["session"]["panes"]["split"];
    let first = panes["first"]["pane"]["tabs"].as_array().unwrap();
    let columns = |tab: &Value| -> Value {
        serde_json::from_str(tab["view"]["columns"].as_str().unwrap()).unwrap()
    };
    assert_eq!(first.len(), 2);
    assert_eq!(columns(&first[0]), json!([target(&stays)]));
    assert_eq!(columns(&first[1]), json!([]));
    let second = &panes["second"]["pane"]["tabs"][0];
    assert_eq!(columns(second), json!([target(&stays)]));
}

/// The short form of the removal, for typed calls, asks the same confirmation and keeps the
/// activity entries (CON-136).
#[test]
fn the_short_form_of_a_removal_keeps_the_activity_entries() {
    covers!("CON-136", "SEC-124");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({ "name": "Shop" })));
    rig.fill(&id);
    let remove = |given: Vec<String>| {
        let mut invocation = rig.engine.by(Caller::Interface).call_confirming::<Remove>(
            RemoveParams {
                connection: id.clone(),
            },
            given,
        );
        rig.spawner.run_until_stalled();
        block_on(invocation.outcome()).unwrap()
    };
    let refused = remove(Vec::new()).unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(refused.fact("deletes_activity"), Some(false.into()));
    remove(vec![String::from("Shop")]).unwrap();
    rig.with_store(async |store| {
        assert_eq!(count::<Activity>(store).await, 2);
        assert_eq!(count::<UndoSnapshots>(store).await, 0);
    });
}

/// Nothing is left either when a connection goes with its credential (CON-136, CON-109), and a
/// name seen by a request that ends after the removal is not written.
#[test]
fn a_connection_removed_with_its_credential_leaves_nothing() {
    covers!("CON-136");
    for added in ["key", "token"] {
        let rig = rig();
        let id = if added == "key" {
            id_of(&rig.add_key(&json!({ "name": "With key" })))
        } else {
            id_of(&rig.add_token(&json!({ "name": "With key" })))
        };
        rig.fill(&id);
        let refused = rig
            .run(
                "connections.remove_credential",
                &json!({ "connection": id }),
            )
            .unwrap_err();
        assert_eq!(refused.fact("undo_lost"), Some(1_u64.into()));
        rig.confirmed(
            "connections.remove_credential",
            &json!({ "connection": id }),
            "With key",
        )
        .unwrap();
        rig.engine.local().background.remember_names(
            super::local_data::reached(&id, "demo-project"),
            vec![KnownName {
                connection_id: RecordId::parse(&id).unwrap(),
                database_id: String::from("(default)"),
                path: String::from("late"),
                last_seen: NOW,
            }],
        );
        rig.read(&id, false, "late", 1);
        rig.wait(std::time::Duration::from_secs(60));
        rig.with_store(async |store| {
            assert_eq!(count::<QueryHistory>(store).await, 0, "{added}");
            assert_eq!(count::<KnownNames>(store).await, 0, "{added}");
            assert_eq!(count::<UsageHistory>(store).await, 0, "{added}");
            assert_eq!(count::<UndoSnapshots>(store).await, 0, "{added}");
        });
    }
}

/// Below the root of the origin a connection is not removed while the store holds a record the
/// app does not save there, or a copy that may hold one; the activity log refuses nothing
/// (SEC-079).
#[test]
fn below_the_root_a_removal_is_refused_while_records_wait_for_the_root() {
    covers!("CON-136");
    let rig = rig();
    let id = rig.token();
    let name = rig.list()[0]["name"].as_str().unwrap().to_owned();
    let params = json!({ "connection": id });
    rig.with_store(async |store| {
        let connection = RecordId::parse(&id).unwrap();
        queries::record_run(
            store,
            HistoryEntry {
                connection_id: connection.clone(),
                database_id: String::from("(default)"),
                time: NOW,
                query: String::from("{}"),
                parameters: BTreeMap::new(),
                wildcards: BTreeMap::new(),
            },
        )
        .await
        .unwrap();
        activity::begin(store, entry(&connection), Vec::new())
            .await
            .unwrap();
    });
    rig.engine.set_place(Place::BelowRoot);
    for command in ["connections.remove", "connections.remove_credential"] {
        for confirm in [None, Some(name.as_str())] {
            let refused = rig
                .run_as(Caller::Interface, command, &params, confirm)
                .unwrap_err();
            assert_eq!(refused.code(), NOT_AT_ROOT, "{command}");
            assert_eq!(refused.category(), firecraft_model::Category::Unsupported);
        }
    }
    assert_eq!(rig.list().len(), 1);
    rig.confirmed(
        "data.clear",
        &json!({ "family": "query_history" }),
        "query_history",
    )
    .unwrap();
    rig.make_copy();
    let refused = rig
        .confirmed("connections.remove", &params, &name)
        .unwrap_err();
    assert_eq!(refused.code(), NOT_AT_ROOT);
    block_on(rig.source.kv.remove_backup(None))
        .unwrap()
        .unwrap();
    rig.confirmed("connections.remove", &params, &name).unwrap();
}

/// While this version does not read a kind of data that can hold something of a connection, the
/// connection is not removed: that is said before anything is asked, with the kind, whichever way it
/// would go and whatever is given as the confirmation, and nothing of it is changed (CON-136).
#[test]
fn a_connection_is_not_removed_while_what_was_saved_for_it_is_refused() {
    covers!("CON-136", "LOC-023");
    for refused in [
        "workspace_session",
        "query_history",
        "known_names",
        "activity",
        "undo_snapshots",
        "usage_history",
        "saved_views",
    ] {
        let rig = rig();
        let id = id_of(&rig.add_key(&json!({ "name": "Shop" })));
        rig.fill(&id);
        rig.save_tabs(&[&id, &id]);
        let pointer = format!("_meta/g1/current/{refused}").into_bytes();
        rig.source.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
        let rig = rig.restarted(&WITH_VAULT);
        assert_eq!(rig.list().len(), 1);
        let before = rig.source.kv.entries(RECORDS);
        for command in ["connections.remove", "connections.remove_credential"] {
            for confirm in [None, Some("Shop")] {
                let params = json!({ "connection": id });
                let error = rig
                    .run_as(Caller::Interface, command, &params, confirm)
                    .unwrap_err();
                assert_eq!(error.code().as_str(), "store.family.refused", "{refused}");
                let family = error.fact("family").and_then(|family| family.as_text());
                assert_eq!(family, Some(refused), "{command}");
            }
        }
        assert_eq!(rig.list().len(), 1, "{refused}");
        assert!(rig.source.kv.entries(RECORDS) == before, "{refused}");
    }
}

/// What is refused and holds nothing of a connection keeps none from being removed.
#[test]
fn a_connection_is_removed_while_the_settings_are_refused() {
    covers!("CON-136", "LOC-023");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({ "name": "Shop" })));
    rig.fill(&id);
    let pointer = b"_meta/g1/current/settings".to_vec();
    rig.source.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    let rig = rig.restarted(&WITH_VAULT);
    let params = json!({ "connection": id });
    rig.confirmed("connections.remove", &params, "Shop")
        .unwrap();
    assert!(rig.list().is_empty());
    rig.with_store(async |store| {
        assert_eq!(count::<QueryHistory>(store).await, 0);
        assert_eq!(count::<UndoSnapshots>(store).await, 0);
    });
}

/// A setting that weakens a protection is saved only when its key confirms it; a reset of
/// several needs each, and lists those missing in the order of their keys (SEC-131).
#[test]
fn a_weakening_change_of_a_setting_is_confirmed_with_its_key() {
    covers!("SEC-131", "LOC-044");
    let rig = rig();
    let value = |key: &str| {
        rig.run("settings.get", &json!({ "key": key })).unwrap()["settings"][0]["value"].clone()
    };
    let shorter = json!({ "key": "retention.activity_days", "value": 1 });
    let refused = rig.run("settings.set", &shorter).unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(
        refused.fact("confirm").unwrap().to_string(),
        "[retention.activity_days]"
    );
    assert!(
        rig.confirmed("settings.set", &shorter, "retention.activity")
            .is_err()
    );
    assert_eq!(value("retention.activity_days"), 30);
    rig.confirmed("settings.set", &shorter, "retention.activity_days")
        .unwrap();
    assert_eq!(value("retention.activity_days"), 1);
    // The same value again, a raised limit and a setting of appearance change no protection.
    for (key, to) in [
        ("retention.activity_days", json!(1)),
        ("undo.capture_items", json!(10_000)),
        ("appearance.theme", json!("dark")),
    ] {
        let set = rig.run("settings.set", &json!({ "key": key, "value": to }));
        assert!(set.is_ok(), "{key}: {set:?}");
    }
    // A value that does not fit is refused as such, before any confirmation.
    let invalid = rig
        .run(
            "settings.set",
            &json!({ "key": "retention.activity_days", "value": 0 }),
        )
        .unwrap_err();
    assert_eq!(invalid.code(), crate::settings::INVALID_VALUE);

    let missing = |given: &[&str]| {
        let given: Vec<String> = given.iter().map(|text| (*text).to_owned()).collect();
        let mut invocation =
            rig.engine
                .by(Caller::Interface)
                .invoke_confirming("settings.reset", &json!({}), given);
        rig.spawner.run_until_stalled();
        block_on(invocation.outcome()).unwrap()
    };
    let refused = missing(&[]).unwrap_err();
    let texts = |name| {
        let value = refused.fact(name).unwrap();
        let items = value.as_list().unwrap().iter();
        items
            .map(|item| item.as_text().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        texts("confirm"),
        ["retention.activity_days", "undo.capture_items"]
    );
    assert_eq!(texts("confirm_with"), ["", ""]);
    let refused = missing(&["undo.capture_items"]).unwrap_err();
    // One missing is told in the same form as several (SEC-059).
    for (name, items) in [
        ("confirm", "[retention.activity_days]"),
        ("confirm_with", "[]"),
    ] {
        let told = facts(&refused, name);
        assert_eq!(told.len(), 1, "{name}");
        assert_eq!(told[0].as_list().unwrap().len(), 1, "{name}");
        assert_eq!(told[0].to_string(), items);
    }
    assert_eq!(value("appearance.theme"), "dark", "nothing was reset");
    missing(&["undo.capture_items", "retention.activity_days"]).unwrap();
    assert_eq!(value("retention.activity_days"), 30);
    assert_eq!(value("appearance.theme"), "system");
}

/// A change of a connection's tag or read-only state is confirmed with its name; any other
/// change needs none (SEC-131, SEC-065).
#[test]
fn a_change_of_a_connections_tag_or_read_only_state_is_confirmed() {
    covers!("SEC-131");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({ "name": "Shop", "environment": "production" })));
    let tag = json!({ "connection": id, "environment": "development", "read_only": true });
    let before = rig.list();
    let refused = rig.run("connections.update", &tag).unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(
        refused.fact("confirm_with").unwrap().to_string(),
        "[connection_name]"
    );
    assert!(!format!("{refused:?}").contains("Shop"));
    assert_eq!(rig.list(), before);
    rig.run(
        "connections.update",
        &json!({ "connection": id, "notes": "x", "environment": "production" }),
    )
    .unwrap();
    rig.confirmed("connections.update", &tag, "Shop").unwrap();
    assert_eq!(rig.list()[0]["environment"], "development");
}
