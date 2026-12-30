//! A connection's resources through the engine, on the fakes of the ports: resources added by
//! hand and removed (CON-042, CON-104), the read-only marks and the safety policy's rule for them
//! (SEC-110), the record and the settings file after each command (LOC-070, LOC-071), and the
//! project number read once and kept (CON-040).
//!
//! That an import gives every `resourceSet` entry the mark "from a file" is proven by the tests of
//! the settings file (`transfer::tests`, the property
//! `the_members_of_version_2_read_back_and_a_resource_set_entry_as_from_a_file`, and
//! `transfers::a_connection_with_its_skip_or_automatic_counts_on_is_confirmed_item_by_item`);
//! here an entry from a file is shown to reach nothing until the user confirms it by name.

use firecraft_model::{Category, Error};
use firecraft_ports::fakes::block_on;
use firecraft_store::records::{Connections, RecordId, Resource, ResourceKind};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{Rig, WITH_VAULT, asserted_scopes, code, id_of, rig};
use crate::CONFIRMATION_REQUIRED;

const HOST: &str = "demo-db.europe-west1.firebasedatabase.app";
const ADDRESS: &str = "https://demo-db.europe-west1.firebasedatabase.app";
const BUCKET: &str = "demo-project.firebasestorage.app";

fn fact(error: &Error, name: &str) -> Option<String> {
    error.fact(name).map(|value| value.to_string())
}

impl Rig {
    fn add_resource(
        &self,
        id: &str,
        kind: &str,
        name: &str,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        self.run_as(
            crate::Caller::Interface,
            "connections.resources.add",
            &json!({ "connection": id, "kind": kind, "name": name }),
            confirm,
        )
    }

    fn remove_resource(
        &self,
        id: &str,
        kind: &str,
        name: &str,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        self.run_as(
            crate::Caller::Interface,
            "connections.resources.remove",
            &json!({ "connection": id, "kind": kind, "name": name }),
            confirm,
        )
    }

    fn mark(
        &self,
        id: &str,
        kind: &str,
        name: &str,
        read_only: bool,
        confirm: Option<&str>,
    ) -> Result<Value, Error> {
        self.run_as(
            crate::Caller::Interface,
            "connections.read_only_marks.set",
            &json!({ "connection": id, "kind": kind, "name": name, "read_only": read_only }),
            confirm,
        )
    }

    fn write_to(&self, id: &str, kind: &str, name: &str) -> Result<Value, Error> {
        self.run_as(
            crate::Caller::Cli,
            "testkit.probes.write",
            &json!({ "connection": id, "resource": { "kind": kind, "name": name } }),
            None,
        )
    }

    /// The connection `id` as the settings file holds it after an export.
    fn exported_connection(&self, id: &str) -> Value {
        let exported = self.run("settings.export", &json!({})).unwrap();
        let file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
        file["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|connection| connection["id"] == id)
            .cloned()
            .unwrap()
    }

    fn view(&self, id: &str) -> Value {
        self.list()
            .into_iter()
            .find(|connection| connection["id"] == id)
            .unwrap()
    }
}

/// The settings file holds what the record holds: its resources added by hand, its resource set
/// and its marks, in the file's own form (LOC-071).
fn assert_exported_as_kept(rig: &Rig, id: &str) {
    let view = rig.view(id);
    let file = rig.exported_connection(id);
    let file_kind = |kind: &str| {
        match kind {
            "firestore_database" => "firestoreDatabase",
            "database_instance" => "databaseInstance",
            other => other,
        }
        .to_owned()
    };
    let resources = view["resources"].as_array().unwrap();
    let wanted = |mark: &str| -> Vec<Value> {
        resources
            .iter()
            .filter(|resource| resource[mark] == true)
            .map(|resource| {
                json!({
                    "kind": file_kind(resource["kind"].as_str().unwrap()),
                    "name": resource["name"],
                })
            })
            .collect()
    };
    let sorted = |value: &Value| -> Vec<Value> {
        let mut list = value.as_array().cloned().unwrap_or_default();
        list.sort_by_key(ToString::to_string);
        list
    };
    let mut added = wanted("added_by_hand");
    added.sort_by_key(ToString::to_string);
    let mut marked = wanted("read_only");
    marked.sort_by_key(ToString::to_string);
    assert_eq!(sorted(&file["addedResources"]), added, "{file}");
    assert_eq!(sorted(&file["readOnlyResources"]), marked, "{file}");
    let mut set: Vec<Value> = view["resource_set"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            json!({
                "kind": file_kind(entry["kind"].as_str().unwrap()),
                "name": entry["name"],
                "mark": if entry["mark"] == "from_file" { json!("fromFile") } else { entry["mark"].clone() },
            })
        })
        .collect();
    set.sort_by_key(ToString::to_string);
    assert_eq!(sorted(&file["resourceSet"]), set, "{file}");
}

/// A database is added without a confirmation; an instance and a bucket only with their host or
/// name, after the statement that they may belong to another project; each is saved, listed with
/// the mark "added by hand", in the settings file, and removable (CON-042, CON-104, SEC-124).
#[test]
fn resources_added_by_hand_are_confirmed_saved_listed_and_removed() {
    covers!("CON-042", "CON-104", "LOC-070", "LOC-071");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));

    let added = rig
        .add_resource(&id, "firestore_database", "orders-eu", None)
        .unwrap();
    assert_eq!(added["changed"], true);
    assert_eq!(
        added["connection"]["resources"],
        json!([{ "kind": "firestore_database", "name": "orders-eu", "added_by_hand": true, "read_only": false }])
    );
    assert_eq!(
        added["connection"]["resource_set"],
        json!([]),
        "a database is no entry"
    );
    let again = rig
        .add_resource(&id, "firestore_database", "orders-eu", None)
        .unwrap_err();
    assert_eq!(again.code(), crate::connections::resources::ALREADY_ADDED);
    assert_eq!(again.category(), Category::Conflict);

    // An instance: its host, said to be perhaps another project's, confirms it.
    for given in [None, Some("demo-db"), Some(ADDRESS)] {
        let refused = rig
            .add_resource(&id, "database_instance", ADDRESS, given)
            .unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED, "{given:?}");
        assert_eq!(
            fact(&refused, "confirm_with").as_deref(),
            Some("[instance_host]")
        );
        assert_eq!(
            fact(&refused, "may_belong_to_another_project").as_deref(),
            Some("true")
        );
        assert!(
            !format!("{refused:?}").contains("demo-db"),
            "no host in the error"
        );
    }
    let added = rig
        .add_resource(&id, "database_instance", ADDRESS, Some(HOST))
        .unwrap();
    assert_eq!(
        added["connection"]["resource_set"],
        json!([{ "kind": "database_instance", "name": HOST, "mark": "confirmed" }])
    );
    // The bucket, by its name.
    let refused = rig.add_resource(&id, "bucket", BUCKET, None).unwrap_err();
    assert_eq!(
        fact(&refused, "confirm_with").as_deref(),
        Some("[bucket_name]")
    );
    let added = rig
        .add_resource(&id, "bucket", BUCKET, Some(BUCKET))
        .unwrap();
    let resources = &added["connection"]["resources"];
    assert_eq!(resources.as_array().unwrap().len(), 3, "{resources}");
    assert!(
        resources
            .as_array()
            .unwrap()
            .iter()
            .any(
                |resource| resource["kind"] == "database_instance" && resource["name"] == "demo-db"
            ),
        "an instance is listed by its name: {resources}"
    );
    let again = rig
        .add_resource(&id, "bucket", BUCKET, Some(BUCKET))
        .unwrap_err();
    assert_eq!(again.code(), crate::connections::resources::ALREADY_ADDED);
    assert_exported_as_kept(&rig, &id);

    // Saved: the next run lists them.
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.view(&id)["resources"], *resources);

    // Removed: from the resources, and an instance from the resource set too. Nothing marked asks
    // for no confirmation.
    let removed = rig
        .remove_resource(&id, "database_instance", "demo-db", None)
        .unwrap();
    assert_eq!(
        removed["connection"]["resource_set"],
        json!([{ "kind": "bucket", "name": BUCKET, "mark": "confirmed" }])
    );
    let removed = rig
        .remove_resource(&id, "firestore_database", "orders-eu", None)
        .unwrap();
    assert_eq!(
        removed["connection"]["resources"].as_array().unwrap().len(),
        1
    );
    let missing = rig
        .remove_resource(&id, "firestore_database", "orders-eu", None)
        .unwrap_err();
    assert_eq!(missing.code(), crate::connections::resources::NOT_ADDED);
    assert_eq!(missing.category(), Category::NotFound);
    assert_exported_as_kept(&rig, &id);
}

/// Every refusal of an addition: an instance that is not one, a bad database ID or bucket name,
/// an unknown connection; and the callers that may not add at all (ARC-039).
#[test]
fn what_cannot_be_a_resource_is_refused_and_nothing_is_saved() {
    covers!("CON-042", "ARC-039");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    let before = rig.view(&id);
    for address in [
        "http://demo-db.firebaseio.com",
        "https://firestore.googleapis.com",
        "https://demo-db.firebaseio.com/path",
        "https://demo-db.example.com",
    ] {
        let refused = rig
            .add_resource(&id, "database_instance", address, Some(address))
            .unwrap_err();
        assert_eq!(
            refused.code(),
            crate::connections::resources::NOT_AN_INSTANCE,
            "{address}"
        );
    }
    let refused = rig
        .add_resource(&id, "firestore_database", "Orders", None)
        .unwrap_err();
    assert_eq!(refused.code().as_str(), "firestore.database_id_invalid");
    assert!(fact(&refused, "rule").is_some());
    let refused = rig
        .add_resource(&id, "bucket", "a b", Some("a b"))
        .unwrap_err();
    assert_eq!(refused.code(), crate::connections::resources::NAME_INVALID);
    let refused = rig
        .add_resource(
            "55555555-0000-4000-8000-000000000005",
            "firestore_database",
            "orders",
            None,
        )
        .unwrap_err();
    assert_eq!(refused.code(), crate::connections::view::UNKNOWN);
    for caller in [
        crate::Caller::Script,
        crate::Caller::Automation,
        crate::Caller::Assistant,
    ] {
        let resource = json!({ "connection": id, "kind": "firestore_database", "name": "orders" });
        let mut mark = resource.clone();
        mark["read_only"] = json!(true);
        for (command, params) in [
            ("connections.resources.add", &resource),
            ("connections.resources.remove", &resource),
            ("connections.read_only_marks.set", &mark),
        ] {
            let refused = rig.run_as(caller, command, params, None).unwrap_err();
            assert_eq!(refused.code(), crate::safety::INTERACTIVE_ONLY, "{command}");
        }
    }
    assert_eq!(rig.view(&id), before, "nothing was saved");
}

/// A write that names a marked resource is refused by the safety policy before its body runs, as
/// a read-only connection refuses it; one that names another resource, or none, is not. An
/// instance is marked and matched by its name (SEC-110, SEC-050).
#[test]
fn a_marked_resource_refuses_writes_and_its_mark_is_removed_only_with_its_name() {
    covers!("SEC-110", "SEC-050", "ARC-033");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    let set = rig
        .mark(&id, "firestore_database", "orders", true, None)
        .unwrap();
    assert_eq!(set["changed"], true);
    assert_eq!(
        set["connection"]["resources"],
        json!([{ "kind": "firestore_database", "name": "orders", "added_by_hand": false, "read_only": true }])
    );
    rig.mark(&id, "database_instance", "demo-db", true, None)
        .unwrap();
    // Setting a mark that is there changes nothing.
    let again = rig
        .mark(&id, "firestore_database", "orders", true, None)
        .unwrap();
    assert_eq!(again["changed"], false);

    for (kind, name) in [
        ("firestore_database", "orders"),
        ("database_instance", "demo-db"),
    ] {
        let refused = rig.write_to(&id, kind, name).unwrap_err();
        assert_eq!(refused.code(), crate::safety::READ_ONLY, "{kind}");
        assert_eq!(refused.category(), Category::Permission);
        assert_eq!(
            fact(&refused, "rule").as_deref(),
            Some("read_only_resource")
        );
        assert_eq!(fact(&refused, "effect").as_deref(), Some("write"));
        assert_eq!(fact(&refused, "resource_kind").as_deref(), Some(kind));
        assert!(
            !format!("{refused:?}").contains(name),
            "no name in the error"
        );
    }
    // Another resource, another kind of the same name, or no resource: not this rule's.
    assert_eq!(
        rig.write_to(&id, "firestore_database", "(default)")
            .unwrap()["runs"],
        1
    );
    assert_eq!(rig.write_to(&id, "bucket", "orders").unwrap()["runs"], 2);
    assert_eq!(rig.write_probe(&id).unwrap()["runs"], 3);
    assert_exported_as_kept(&rig, &id);

    // Removing the mark asks for the resource's name, never the connection's.
    for given in [None, Some("demo-project"), Some("Orders")] {
        let refused = rig
            .mark(&id, "firestore_database", "orders", false, given)
            .unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED, "{given:?}");
        assert_eq!(
            fact(&refused, "confirm_with").as_deref(),
            Some("[resource_name]")
        );
        assert_eq!(
            fact(&refused, "resource_kind").as_deref(),
            Some("firestore_database")
        );
    }
    assert!(rig.write_to(&id, "firestore_database", "orders").is_err());
    let removed = rig
        .mark(&id, "firestore_database", "orders", false, Some("orders"))
        .unwrap();
    assert_eq!(removed["changed"], true);
    assert_eq!(
        rig.write_to(&id, "firestore_database", "orders").unwrap()["runs"],
        4
    );
    // Removing a mark that is not there asks nothing and changes nothing.
    let none = rig
        .mark(&id, "firestore_database", "orders", false, None)
        .unwrap();
    assert_eq!(none["changed"], false);
    // A name that cannot be one is refused, for marking as for removing.
    let refused = rig
        .mark(&id, "database_instance", HOST, true, None)
        .unwrap_err();
    assert_eq!(refused.code(), crate::connections::resources::NAME_INVALID);
    assert_exported_as_kept(&rig, &id);
}

/// A write that arrives before the marks are read, as each command of a CLI run does, is judged
/// once they are read and before it runs: a marked resource refuses it as read-only, not as an
/// unknown connection (SEC-050's timing, for SEC-110).
#[test]
fn a_write_before_the_marks_are_read_is_judged_once_they_are() {
    covers!("SEC-110", "SEC-050");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    rig.mark(&id, "bucket", BUCKET, true, None).unwrap();
    let rig = rig.restarted(&WITH_VAULT);
    let refused = rig.write_to(&id, "bucket", BUCKET).unwrap_err();
    assert_eq!(refused.code(), crate::safety::READ_ONLY);
    assert_eq!(
        fact(&refused, "rule").as_deref(),
        Some("read_only_resource")
    );
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(rig.write_to(&id, "bucket", "other").unwrap()["runs"], 1);
}

/// `rig` started again with the read-only marks `marks` in the stored connection `id`, as an earlier
/// version may have saved them.
fn with_old_marks(rig: Rig, id: &str, marks: &[(ResourceKind, &str)]) -> Rig {
    let record_id = RecordId::parse(id).unwrap();
    let marks = marks.iter().map(|(kind, name)| Resource {
        kind: *kind,
        name: (*name).to_owned(),
    });
    rig.with_store(async |store| {
        let found = store.list::<Connections>().await.unwrap().records;
        let mut record = found.into_iter().next().unwrap().record;
        record.read_only_resources = marks.collect();
        store
            .put::<Connections>(record_id.record_key(), record)
            .await
            .unwrap();
    });
    rig.restarted(&WITH_VAULT)
}

/// A read-only mark on a bucket whose name an earlier version took, and none can have today, still
/// refuses its writes. It is shown and asked for with its name cleaned, stays when a file that
/// cannot name it replaces the connection, and goes only when the user takes it away (SEC-110,
/// SEC-128).
#[test]
fn a_mark_with_a_name_of_an_earlier_version_still_protects_its_bucket() {
    covers!("SEC-110", "SEC-128", "SEC-065");
    let marks = format!("shop{}", "\u{301}".repeat(9));
    let cleaned = format!("shop{}□", "\u{301}".repeat(8));
    for (name, shown) in [
        ("shop\u{200d}", "shop□"),
        ("shop\u{fe0f}", "shop□"),
        ("shop\u{3164}", "shop□"),
        (&marks, &cleaned),
    ] {
        let rig = rig();
        let id = id_of(&rig.add_token(&json!({})));
        // None is marked so today.
        let refused = rig.mark(&id, "bucket", name, true, None).unwrap_err();
        assert_eq!(refused.code(), crate::connections::resources::NAME_INVALID);
        let rig = with_old_marks(rig, &id, &[(ResourceKind::Bucket, name)]);
        let mark = json!([{
            "kind": "bucket", "name": shown, "added_by_hand": false, "read_only": true,
        }]);
        assert_eq!(rig.view(&id)["resources"], mark);
        let is_refused = |rig: &Rig| {
            let refused = rig.write_to(&id, "bucket", name).unwrap_err();
            assert_eq!(refused.code(), crate::safety::READ_ONLY);
        };
        is_refused(&rig);

        // No file can name it, so that a replace by one does not take it away.
        let mut connection = rig.exported_connection(&id);
        assert!(!connection.to_string().contains("shop"), "{connection}");
        connection["name"] = json!("Renamed");
        let file = json!({
            "firecraft": "settings", "formatVersion": 2, "connections": [connection],
        });
        let replace = json!({
            "contents": file.to_string(), "sections": ["connections"], "apply": true,
            "connections": [{ "id": id, "choice": "replace" }],
        });
        rig.run("settings.import", &replace).unwrap();
        assert_eq!(rig.view(&id)["name"], "Renamed");
        assert_eq!(rig.view(&id)["resources"], mark);
        is_refused(&rig);

        let asked = rig.mark(&id, "bucket", shown, false, None).unwrap_err();
        assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
        let removed = rig.mark(&id, "bucket", shown, false, Some(shown)).unwrap();
        assert_eq!(removed["connection"]["resources"], json!([]));
        assert!(rig.write_to(&id, "bucket", name).is_ok());
    }
}

/// A resource can have for its name what an old mark is shown as. A mark set on it is its own; one
/// is taken away by that name first, and the old one by the next removal (SEC-110).
#[test]
fn an_old_mark_and_a_resource_named_as_it_is_shown_are_two() {
    covers!("SEC-110");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    let old = "shop\u{200d}";
    let rig = with_old_marks(rig, &id, &[(ResourceKind::Bucket, old)]);
    let is_refused = |name: &str| match rig.write_to(&id, "bucket", name) {
        Ok(_) => false,
        Err(refused) => {
            assert_eq!(refused.code(), crate::safety::READ_ONLY);
            true
        }
    };
    let both = || (is_refused("shop□"), is_refused(old));
    assert_eq!(both(), (false, true));

    let set = rig.mark(&id, "bucket", "shop□", true, None).unwrap();
    assert_eq!(set["changed"], true);
    assert_eq!(both(), (true, true));
    let again = rig.mark(&id, "bucket", "shop□", true, None).unwrap();
    assert_eq!(again["changed"], false);

    for after in [(false, true), (false, false)] {
        let asked = rig.mark(&id, "bucket", "shop□", false, None).unwrap_err();
        assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
        let gone = rig.mark(&id, "bucket", "shop□", false, Some("shop□"));
        assert_eq!(gone.unwrap()["changed"], true);
        assert_eq!(both(), after);
    }
    let none = rig.mark(&id, "bucket", "shop□", false, None).unwrap();
    assert_eq!(none["changed"], false);
}

/// The name an old mark is shown with finds it among those of its own kind alone (SEC-110).
#[test]
fn an_old_mark_is_not_taken_for_one_of_another_kind() {
    covers!("SEC-110");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    let old = "shop\u{200d}";
    let marks = [
        (ResourceKind::FirestoreDatabase, old),
        (ResourceKind::Bucket, old),
    ];
    let rig = with_old_marks(rig, &id, &marks);
    let kinds = |rig: &Rig| -> Vec<String> {
        let view = rig.view(&id);
        let held = view["resources"].as_array().unwrap().iter();
        held.map(|one| one["kind"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(kinds(&rig).len(), 2);
    let gone = rig.mark(&id, "bucket", "shop□", false, Some("shop□"));
    assert_eq!(gone.unwrap()["changed"], true);
    assert_eq!(kinds(&rig), ["firestore_database"]);
    let none = rig.mark(&id, "bucket", "shop□", false, None).unwrap();
    assert_eq!(none["changed"], false);
    assert_eq!(kinds(&rig), ["firestore_database"]);
}

/// An export counts the marks that no file can name, over every connection it holds, and a copy of
/// a saved connection takes those of it over (SEC-110, LOC-045).
#[test]
fn an_export_counts_the_marks_it_leaves_out_and_a_copy_takes_them_over() {
    covers!("SEC-110", "LOC-045");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    let old = ["shop\u{200d}", "shop\u{fe0f}"];
    let marks = [
        (ResourceKind::Bucket, old[0]),
        (ResourceKind::Bucket, old[1]),
        (ResourceKind::Bucket, BUCKET),
    ];
    let rig = with_old_marks(rig, &id, &marks);
    let exported = rig.run("settings.export", &json!({})).unwrap();
    assert_eq!(exported["marks_left_out"], 2);
    let without = json!({"sections": ["settings"]});
    let without = rig.run("settings.export", &without).unwrap();
    assert_eq!(without["marks_left_out"], 0, "no connection was asked for");

    let copy = json!({
        "contents": exported["contents"], "sections": ["connections"], "apply": true,
        "connections": [{ "id": id, "choice": "copy", "name": "Copy" }],
    });
    rig.run("settings.import", &copy).unwrap();
    let copy = rig.list().into_iter().find(|one| one["name"] == "Copy");
    let copy = copy.unwrap()["id"].as_str().unwrap().to_owned();
    assert_ne!(copy, id);
    for name in [old[0], old[1], BUCKET] {
        for connection in [&id, &copy] {
            let refused = rig.write_to(connection, "bucket", name).unwrap_err();
            assert_eq!(refused.code(), crate::safety::READ_ONLY, "{name:?}");
        }
    }
    let exported = rig.run("settings.export", &json!({})).unwrap();
    assert_eq!(exported["marks_left_out"], 4, "of both connections");
}

/// Removing a resource that carries a mark asks for its name, and takes the mark with it; the
/// resource's writes are then no longer refused by it (CON-042, SEC-110).
#[test]
fn removing_a_marked_resource_asks_for_its_name_and_takes_its_mark() {
    covers!("CON-042", "SEC-110");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    rig.add_resource(&id, "bucket", BUCKET, Some(BUCKET))
        .unwrap();
    rig.mark(&id, "bucket", BUCKET, true, None).unwrap();
    for given in [None, Some(id.as_str()), Some("demo-project")] {
        let refused = rig
            .remove_resource(&id, "bucket", BUCKET, given)
            .unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED, "{given:?}");
        assert_eq!(
            fact(&refused, "confirm_with").as_deref(),
            Some("[resource_name]")
        );
    }
    assert_eq!(rig.view(&id)["resources"].as_array().unwrap().len(), 1);
    let removed = rig
        .remove_resource(&id, "bucket", BUCKET, Some(BUCKET))
        .unwrap();
    assert_eq!(removed["connection"]["resources"], json!([]));
    assert_eq!(removed["connection"]["resource_set"], json!([]));
    assert_eq!(rig.write_to(&id, "bucket", BUCKET).unwrap()["runs"], 1);
    assert_exported_as_kept(&rig, &id);
}

/// An entry of the resource set that came from a file reaches nothing until the user confirms
/// it by name: adding it by hand confirms it, and its mark changes (LOC-070, SEC-065, SEC-027).
#[test]
fn an_entry_from_a_file_is_confirmed_by_adding_it_by_name() {
    covers!("LOC-070", "SEC-027");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({})));
    // The entry as an import leaves it.
    {
        let local = rig.engine.local();
        let record_id = RecordId::parse(&id).unwrap();
        block_on(async {
            let mut slot = local.hold(crate::spec::StoreNeed::Open).await.unwrap();
            local.read_connections(&mut slot).await.unwrap();
            let (store, keeper, book) = slot.connections().unwrap();
            let held = book.entries.get_mut(&record_id).unwrap();
            held.record
                .resource_set
                .push(firecraft_store::records::ResourceSetEntry {
                    kind: firecraft_store::records::ResourceSetKind::Bucket,
                    name: BUCKET.to_owned(),
                    mark: firecraft_store::records::ResourceMark::FromFile,
                });
            keeper
                .save_connections(store, vec![(record_id.clone(), held.record.clone())])
                .await
                .unwrap();
            let scope = crate::connections::resources::scope_of(&held.record);
            let url = format!("https://storage.googleapis.com/storage/v1/b/{BUCKET}/o");
            let request = firecraft_ports::HttpRequest::new(
                firecraft_ports::DestinationClass::RealProject,
                firecraft_ports::Method::Get,
                firecraft_ports::Url::parse(&url).unwrap(),
            )
            .unwrap()
            .with_header("authorization", "Bearer synthetic-token")
            .unwrap()
            .with_scope(std::sync::Arc::new(scope));
            assert!(
                firecraft_ports::http::admit(&firecraft_ports::EgressPolicy::fixed(), &request)
                    .is_err(),
                "from a file, it reaches nothing"
            );
        })
        .unwrap();
    }
    assert_eq!(
        rig.view(&id)["resource_set"],
        json!([{ "kind": "bucket", "name": BUCKET, "mark": "from_file" }])
    );
    let confirmed = rig
        .add_resource(&id, "bucket", BUCKET, Some(BUCKET))
        .unwrap();
    assert_eq!(
        confirmed["connection"]["resource_set"],
        json!([{ "kind": "bucket", "name": BUCKET, "mark": "confirmed" }])
    );
    assert_exported_as_kept(&rig, &id);
}

/// The project number is read once, when first asked for, from `projects.get` with the read-only
/// scope, and kept in the record; a second call asks nothing; a refused read changes nothing;
/// an emulator connection never asks (CON-040, LOC-070).
#[test]
fn the_project_number_is_read_once_with_the_read_only_scope_and_kept() {
    covers!("LOC-070");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let record_id = RecordId::parse(&id).unwrap();
    assert_eq!(
        rig.view(&id)["project_number"],
        Value::Null,
        "not when added"
    );

    // A refused read is returned and changes nothing.
    rig.google.set(|state| state.deny_probes = true);
    let refused = run_number(&rig, &record_id).unwrap_err();
    assert_eq!(refused.category(), Category::Permission);
    assert_eq!(rig.view(&id)["project_number"], Value::Null);
    rig.google.set(|state| state.deny_probes = false);

    let before = rig.google.received().len();
    let number = run_number(&rig, &record_id).unwrap();
    assert_eq!(number.as_ref().map(|n| n.as_str()), Some("123456789012"));
    let asked: Vec<_> = rig.google.received().into_iter().skip(before).collect();
    let gets: Vec<_> = asked
        .iter()
        .filter(|received| received.host == "firebase.googleapis.com")
        .collect();
    assert_eq!(gets.len(), 1);
    assert_eq!(gets[0].path, "/v1beta1/projects/demo-project");
    for token_request in asked
        .iter()
        .filter(|received| received.host == "oauth2.googleapis.com")
    {
        assert_eq!(
            asserted_scopes(token_request),
            std::collections::BTreeSet::from([String::from(
                "https://www.googleapis.com/auth/firebase.readonly"
            )])
        );
    }
    assert_eq!(rig.view(&id)["project_number"], "123456789012");

    // Kept: asked for again, and in the next run, it is read from the record.
    let before = rig.google.received().len();
    run_number(&rig, &record_id).unwrap();
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(
        run_number(&rig, &record_id)
            .unwrap()
            .map(|n| n.as_str().to_owned()),
        Some(String::from("123456789012"))
    );
    assert_eq!(rig.google.received().len(), before, "nothing asked");
    assert_eq!(
        rig.exported_connection(&id)["projectNumber"],
        "123456789012"
    );

    // An emulator connection never asks.
    let emulator = rig
        .run(
            "connections.add_emulator",
            &json!({ "project_id": "demo-local", "firestore": "127.0.0.1:8080" }),
        )
        .unwrap();
    let emulator_id = RecordId::parse(emulator["connection"]["id"].as_str().unwrap()).unwrap();
    let before = rig.google.received().len();
    assert!(run_number(&rig, &emulator_id).unwrap().is_none());
    assert_eq!(rig.google.received().len(), before);
}

/// A settings file gives a connection no project number: a replace keeps the number this device
/// read while the project is the same and shows no difference for it, and a copy made from the
/// file has none until its own `projects.get` (CON-040, SEC-027, LOC-071).
#[test]
fn a_settings_file_gives_a_connection_no_project_number() {
    covers!("SEC-027", "LOC-071");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    let record_id = RecordId::parse(&id).unwrap();
    run_number(&rig, &record_id).unwrap();
    assert_eq!(rig.view(&id)["project_number"], "123456789012");

    let exported = rig.run("settings.export", &json!({})).unwrap();
    let mut file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    let index = file["connections"]
        .as_array()
        .unwrap()
        .iter()
        .position(|connection| connection["id"] == id.as_str())
        .unwrap();
    assert_eq!(file["connections"][index]["projectNumber"], "123456789012");
    file["connections"][index]["projectNumber"] = json!("999999999999");
    let contents = file.to_string();
    let import = |apply: bool, connections: Value| {
        rig.run(
            "settings.import",
            &json!({
                "contents": contents,
                "sections": ["connections"],
                "apply": apply,
                "connections": connections,
            }),
        )
        .unwrap()
    };

    let replace = json!([{ "id": id, "choice": "replace" }]);
    let preview = import(false, replace.clone());
    let shown = preview["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == id.as_str())
        .unwrap();
    assert_eq!(
        shown["differences"],
        json!([]),
        "the number is no difference"
    );
    assert_eq!(import(true, replace)["replaced"], 1);
    assert_eq!(rig.view(&id)["project_number"], "123456789012");
    assert_eq!(
        rig.exported_connection(&id)["projectNumber"],
        "123456789012"
    );

    let copied = import(
        true,
        json!([{ "id": id, "choice": "copy", "name": "Demo key (copy)" }]),
    );
    assert_eq!(copied["copied"], 1);
    let copy = rig
        .list()
        .into_iter()
        .find(|connection| connection["id"] != id.as_str())
        .unwrap();
    assert_eq!(copy["project_number"], Value::Null);
}

/// The project number belongs to the project: a replace by a connection to another project keeps
/// none, so that the credential of the new one never reaches the old project by its number
/// (SEC-027, CON-040).
#[test]
fn a_replace_by_another_project_drops_the_project_number() {
    covers!("SEC-027", "LOC-041");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({})));
    run_number(&rig, &RecordId::parse(&id).unwrap()).unwrap();
    assert_eq!(rig.view(&id)["project_number"], "123456789012");
    let exported = rig.run("settings.export", &json!({})).unwrap();
    let mut file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    for connection in file["connections"].as_array_mut().unwrap() {
        if connection["id"] == id.as_str() {
            connection["projectId"] = json!("demo-other");
        }
    }
    let import = |confirmed: Value| {
        rig.run(
            "settings.import",
            &json!({
                "contents": file.to_string(),
                "sections": ["connections"],
                "apply": true,
                "connections": [{ "id": id, "choice": "replace" }],
                "confirmed": confirmed,
            }),
        )
    };
    assert!(import(json!([])).is_err(), "it drops the credential");
    let done = import(json!([format!("connection:{id}:credential")])).unwrap();
    assert_eq!(done["replaced"], 1);
    let view = rig.view(&id);
    assert_eq!(view["project_id"], "demo-other");
    assert_eq!(view["project_number"], Value::Null);
}

fn run_number(
    rig: &Rig,
    id: &RecordId,
) -> Result<Option<firecraft_store::records::ProjectNumber>, Error> {
    let local = rig.engine.local();
    let mut future = std::pin::pin!(crate::connections::resources::project_number(local, id));
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    for _ in 0..1000 {
        if let std::task::Poll::Ready(result) = future.as_mut().poll(&mut context) {
            return result;
        }
        rig.spawner.run_until_stalled();
    }
    panic!("the number was never read");
}

#[test]
fn an_unknown_connection_has_no_number() {
    covers!("LOC-070");
    let rig = rig();
    let unknown = RecordId::parse("66666666-0000-4000-8000-000000000006").unwrap();
    assert_eq!(
        code(run_number(&rig, &unknown).map(|_| Value::Null)),
        "connections.unknown"
    );
}
