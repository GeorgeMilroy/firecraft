//! `activity.undo` through the engine: every change is put back, a later change of somebody else
//! is not lost, and an entry that no longer means what it did is refused (JOB-130 to JOB-140).

use firecraft_store::activity::{Activity, ActivityEntry, UndoSnapshot, UndoSnapshots};
use firecraft_store::retention::{Pass, Place, Policy};
use firecraft_store::{RecordKey, Store};

use super::queries::Streamed;
use super::writes::*;
use super::*;

pub(super) const UNDO: &str = "activity.undo";

impl Project {
    /// The number of the newest entry.
    pub(super) fn newest(&self) -> u64 {
        self.log()[0]["entry"].as_u64().unwrap()
    }

    pub(super) fn undo(&self, entry: u64, confirm: Option<&str>) -> Streamed {
        self.change(UNDO, &json!({ "entry": entry }), confirm)
    }

    /// Everything the database holds.
    fn all(&self) -> Vec<Option<Value>> {
        ["users/alice", "users/bob", "users/new"]
            .iter()
            .map(|path| self.fields(path))
            .collect()
    }

    pub(super) fn with_store<T>(&self, work: impl AsyncFnOnce(&mut Store) -> T) -> T {
        block_on(async {
            let local = self.rig.engine.local();
            let mut slot = local.hold(StoreNeed::Open).await.unwrap();
            work(slot.store().unwrap()).await
        })
        .unwrap()
    }

    /// Changes the stored entry `number`.
    pub(super) fn rewrite(&self, number: u64, change: impl FnOnce(&mut ActivityEntry)) {
        self.with_store(async |store| {
            let entries = firecraft_store::activity::entries(store).await.unwrap();
            let (_, mut entry) = entries.into_iter().find(|(of, _)| *of == number).unwrap();
            change(&mut entry);
            store
                .put::<Activity>(RecordKey::Sequence(number), entry)
                .await
                .unwrap();
        });
    }

    /// An edit of Alice's age, and its entry.
    fn edited(&self) -> u64 {
        let params = self.edit("users/alice", &json!({"age": 41}), &["age"]);
        let done = self.change(UPDATE, &params, None);
        done.ok()["entry"].as_u64().unwrap()
    }

    /// The undo of `entry` is refused with `code`, and nothing is read or sent for it.
    fn refuses(&self, entry: u64, code: &str) -> Error {
        self.rig.firestore.forget_sent();
        let done = self.undo(entry, Some("users/alice"));
        is(&done, code);
        assert_eq!(self.requests(), 0, "{code}");
        done.error().clone()
    }
}

/// The confirmation of an undo of `count` documents on a connection that is not Production.
fn confirmation(count: u64) -> String {
    if count == 1 {
        String::new()
    } else {
        count.to_string()
    }
}

#[test]
fn every_change_can_be_undone_and_the_undo_undone() {
    covers!(C: "JOB-133", "FS-216", "FS-218");
    for index in 0..6 {
        let project = project();
        let before = project.all();
        let (id, params, confirm) = each(&project).swap_remove(index);
        project.change(id, &params, confirm).ok();
        let after = project.all();
        assert_ne!(before, after, "{id}");
        let mut entry = project.newest();
        // The undo, the redo, and the undo of that.
        for expected in [&before, &after, &before] {
            let asked = project.undo(entry, None);
            let done = match &asked.outcome {
                Ok(_) => asked,
                Err(error) => {
                    assert_eq!(
                        error.code(),
                        crate::CONFIRMATION_REQUIRED,
                        "{id}: {error:?}"
                    );
                    let count = confirmation(listed_items(error));
                    let path = project.log()[0]["targets"][0].as_str().unwrap().to_owned();
                    let text = if count.is_empty() { path } else { count };
                    project.undo(entry, Some(&text))
                }
            };
            assert_eq!(done.ok()["nothing_to_undo"], false, "{id}");
            assert_eq!(&project.all(), expected, "{id}");
            let log = project.log();
            assert_eq!(log[0]["undoes"], entry, "{id}");
            assert_eq!(log[0]["outcome"], "succeeded", "{id}");
            let undone = log.iter().find(|one| one["entry"] == entry).unwrap();
            assert_eq!(undone["not_undoable"], "already_undone", "{id}");
            let again = project.undo(entry, None);
            is(&again, "activity.not_undoable");
            entry = project.newest();
        }
    }
}

fn listed_items(error: &Error) -> u64 {
    match error.fact("items") {
        Some(firecraft_model::FactValue::Unsigned(items)) => items,
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_undo_of_an_edit_leaves_what_others_wrote_beside_it() {
    covers!(C: "JOB-133");
    let project = project();
    let params = project.edit(
        "users/alice",
        &json!({"age": 41, "home": {"street": "First"}}),
        &["age", "home.street"],
    );
    project.change(UPDATE, &params, None).ok();
    let mut others = project.fields("users/alice").unwrap();
    others["name"] = string("Alicia");
    project.documents(|documents| documents.change(DB, "users/alice", others));
    project.undo(project.newest(), Some("users/alice")).ok();
    let mut expected = alice();
    expected["name"] = string("Alicia");
    // The map that the edit made is gone with the field it was made for.
    assert_eq!(project.fields("users/alice"), Some(expected));
}

#[test]
fn a_document_that_changed_since_is_shown_and_restored_only_when_asked() {
    covers!(C: "JOB-132", "SEC-056");
    let project = project();
    let entry = project.edited();
    let mut others = project.fields("users/alice").unwrap();
    others["age"] = json!({"integerValue": "50"});
    project.documents(|documents| documents.change(DB, "users/alice", others.clone()));
    let commits = project.commits().len();
    let done = project.undo(entry, Some("users/alice"));
    is(&done, "activity.undo_conflict");
    let versions = &done.partials[0]["versions"][0];
    assert_eq!(
        (
            &versions["before"]["data"]["age"],
            &versions["now"]["data"]["age"]
        ),
        (&json!(40), &json!(50))
    );
    assert_eq!(project.commits().len(), commits, "nothing was sent");
    assert_eq!(project.fields("users/alice"), Some(others));

    let shown = versions["now"]["updateTime"].clone();
    assert_eq!(versions["not_restorable"], Value::Null);
    assert_eq!(versions["decision"], "none");
    assert_eq!(versions["state"], "changed");
    let anyway = decided(entry, "users/alice", &shown);
    asks(&project.change(UNDO, &anyway, None));
    project.change(UNDO, &anyway, Some("users/alice")).ok();
    assert_eq!(project.fields("users/alice"), Some(alice()));
    // What it wrote over can be had back.
    project.undo(project.newest(), Some("users/alice")).ok();
    assert_eq!(
        project.fields("users/alice").unwrap()["age"],
        json!({"integerValue": "50"})
    );
    // Only documents of the entry can be named.
    let other = decided(entry, "users/bob", &shown);
    assert!(
        project
            .change(UNDO, &other, Some("users/alice"))
            .outcome
            .is_err()
    );
    assert_eq!(project.fields("users/bob"), Some(bob()));
}

/// The parameters of the undo of `entry` that restores `path` though it is as it was `shown`.
fn decided(entry: u64, path: &str, shown: &Value) -> Value {
    json!({"entry": entry, "restore_anyway": [{"path": path, "update_time": shown}]})
}

/// Alice with the age `age`.
pub(super) fn aged(age: u32) -> Value {
    let mut fields = alice();
    fields["age"] = json!({"integerValue": age.to_string()});
    fields
}

#[test]
fn a_decision_holds_for_the_version_that_was_shown_and_no_other() {
    covers!(C: "JOB-132", "SEC-056");
    let someone = |project: &Project, fields: Option<Value>| {
        project.documents(|documents| match fields {
            Some(fields) => documents.change(DB, "users/alice", fields),
            None => documents.remove(DB, "users/alice"),
        });
    };
    let ask = |project: &Project, entry: u64| {
        let done = project.undo(entry, Some("users/alice"));
        is(&done, "activity.undo_conflict");
        done.partials[0]["versions"][0]["now"]["updateTime"].clone()
    };
    // It changed again before the second call: 60, or gone, or back though it was shown gone.
    for (shown, later) in [
        (Some(aged(50)), Some(aged(60))),
        (Some(aged(50)), None),
        (None, Some(aged(60))),
    ] {
        for raced in [false, true] {
            let project = project();
            let entry = project.edited();
            someone(&project, shown.clone());
            let decision = decided(entry, "users/alice", &ask(&project, entry));
            let commits = project.commits().len();
            // Before the undo reads it, or between that and its commit.
            if raced {
                let later = later.clone();
                project.fate([Fate::After(Box::new(move |documents| match later {
                    Some(fields) => documents.change(DB, "users/alice", fields),
                    None => documents.remove(DB, "users/alice"),
                }))]);
            } else {
                someone(&project, later.clone());
            }
            let done = project.change(UNDO, &decision, Some("users/alice"));
            is(&done, "activity.undo_conflict");
            assert_eq!(project.fields("users/alice"), later, "nothing is lost");
            let now = &done.partials[0]["versions"][0]["now"];
            assert_eq!(now.is_null(), later.is_none(), "the new version is shown");
            assert_eq!(done.partials[0]["versions"][0]["decision"], "stale");
            assert_eq!(
                done.error().fact("stale"),
                Some(firecraft_model::FactValue::Unsigned(1))
            );
            assert_eq!(
                project.commits().len(),
                commits.saturating_add(usize::from(raced))
            );
            // The decision on what is shown now is one.
            let decision = decided(entry, "users/alice", &now["updateTime"]);
            project.change(UNDO, &decision, Some("users/alice")).ok();
            assert_eq!(project.fields("users/alice"), Some(alice()));
        }
    }
    // What is sent names that version, or that there is none.
    for shown in [Some(aged(50)), None] {
        let project = project();
        let entry = project.edited();
        someone(&project, shown.clone());
        let time = ask(&project, entry);
        project
            .change(
                UNDO,
                &decided(entry, "users/alice", &time),
                Some("users/alice"),
            )
            .ok();
        let expected = match shown {
            Some(_) => json!({"updateTime": time}),
            None => json!({"exists": false}),
        };
        let commits = project.commits();
        let write = &commits.last().unwrap()["writes"][0];
        assert_eq!(write["currentDocument"], expected);
    }
}

#[test]
fn a_decision_that_does_not_say_what_was_shown_is_refused() {
    covers!(C: "JOB-132", "SEC-056");
    let project = project();
    let entry = project.edited();
    project.documents(|documents| documents.change(DB, "users/alice", aged(50)));
    project.rig.firestore.forget_sent();
    for one in [
        json!("users/alice"),
        json!({"path": "users/alice"}),
        json!({"path": "users/alice", "update_time": "yesterday"}),
        json!({"path": "users/alice", "update_time": ""}),
        json!({"path": "users/alice", "update_time": 1}),
        json!({"path": "users/alice", "update_time": null, "anyway": true}),
    ] {
        let params = json!({"entry": entry, "restore_anyway": [one]});
        let done = project.change(UNDO, &params, Some("users/alice"));
        assert_eq!(done.error().category(), Category::InvalidInput, "{one}");
        assert_ne!(done.error().code(), crate::CONFIRMATION_REQUIRED, "{one}");
    }
    assert_eq!(project.requests(), 0);
    assert_eq!(project.fields("users/alice"), Some(aged(50)));
    let schema = serde_json::to_value(schemars::schema_for!(
        crate::commands::activity::RestoreAnyway
    ))
    .unwrap();
    assert_eq!(schema["required"], json!(["path", "update_time"]));
    assert_eq!(
        schema["properties"]["update_time"]["type"],
        json!(["string", "null"])
    );
}

#[test]
fn a_restore_never_takes_what_the_change_did_not_write() {
    covers!(C: "JOB-133");
    let project = project();
    let params = project.edit(
        "users/alice",
        &json!({"address": {"city": "Kandy"}}),
        &["address.city"],
    );
    project.change(UPDATE, &params, None).ok();
    let entry = project.newest();
    // Another client makes the map a text, adds a field and renames one.
    let mut others = project.fields("users/alice").unwrap();
    others["address"] = string("1 First Street, Galle");
    others["email"] = string("alice@example.com");
    others["name"] = string("Alicia");
    project.documents(|documents| documents.change(DB, "users/alice", others.clone()));
    let commits = project.commits().len();
    let mut shown = Value::Null;
    // Asked for or not, it is refused with its reason, and nothing is sent.
    for decision in [false, true] {
        let params = if decision {
            decided(entry, "users/alice", &shown)
        } else {
            json!({ "entry": entry })
        };
        let done = project.change(UNDO, &params, Some("users/alice"));
        is(&done, "activity.undo_conflict");
        let version = &done.partials[0]["versions"][0];
        assert_eq!(version["not_restorable"], "parent_not_a_map");
        assert_eq!(
            done.error().fact("not_restorable"),
            Some(firecraft_model::FactValue::Unsigned(1))
        );
        shown = version["now"]["updateTime"].clone();
    }
    assert_eq!(project.commits().len(), commits);
    assert_eq!(project.fields("users/alice"), Some(others.clone()));

    // Once it is a map again, or gone, the one field is restored and the rest stays.
    for address in [
        Some(json!({"mapValue": {"fields": {"city": string("Matara"), "x": string("y")}}})),
        None,
    ] {
        let mut expected = others.clone();
        match address {
            Some(address) => {
                expected["address"] = address;
                project.documents(|held| held.change(DB, "users/alice", expected.clone()));
                expected["address"]["mapValue"]["fields"]["city"] = string("Colombo");
            }
            None => {
                expected.as_object_mut().unwrap().remove("address");
                project.documents(|held| held.change(DB, "users/alice", expected.clone()));
                expected["address"] = json!({"mapValue": {"fields": {"city": string("Colombo")}}});
            }
        }
        let time = json!(project.time("users/alice"));
        let decision = decided(entry, "users/alice", &time);
        project.change(UNDO, &decision, Some("users/alice")).ok();
        assert_eq!(project.fields("users/alice"), Some(expected));
        // That undo is undone, so that the entry can be undone once more.
        project.undo(project.newest(), Some("users/alice")).ok();
    }
}

#[test]
fn an_undo_that_cannot_be_undone_says_so_when_it_asks() {
    covers!("SEC-055");
    let project = project();
    let entry = project.edited();
    project.capture(false);
    for confirm in [&[][..], &["users/alice"], &["not_undoable"]] {
        let done = project.confirming(UNDO, &json!({ "entry": entry }), confirm);
        asks(&done);
        assert_eq!(why(done.error()), Some("capture_off"));
        assert_eq!(texts(done.error()), ["users/alice", "not_undoable"]);
    }
    let whole = ["users/alice", "not_undoable"];
    let done = project.confirming(UNDO, &json!({ "entry": entry }), &whole);
    assert_eq!(done.ok()["change"]["undoable"], false);
    assert_eq!(project.fields("users/alice"), Some(alice()));
}

#[test]
fn an_entry_of_a_rule_this_build_does_not_know_is_not_undone() {
    covers!("JOB-262");
    let project = project();
    let entry = project.edited();
    project.rewrite(entry, |entry| entry.hash_rule = Some(99));
    project.refuses(entry, "activity.undo_rule_unknown");
    assert_eq!(project.log()[0]["not_undoable"], "rule_unknown");
}

#[test]
fn a_document_changed_between_the_undos_read_and_its_commit_is_not_written_over() {
    covers!(C: "JOB-132", "SEC-056");
    let project = project();
    let entry = project.edited();
    project.fate([Fate::After(Box::new(|documents| {
        documents.change(DB, "users/alice", bob());
    }))]);
    let done = project.undo(entry, Some("users/alice"));
    is(&done, "activity.undo_conflict");
    assert_eq!(
        done.partials[0]["versions"][0]["now"]["data"]["nick"],
        "Bobby"
    );
    assert_eq!(project.fields("users/alice"), Some(bob()));
    // The failed undo did not undo: the entry can still be.
    let log = project.log();
    let of = log.iter().find(|one| one["entry"] == entry).unwrap();
    assert_eq!(of["undoable"], true);
}

/// When another client changes a document that an undo puts back.
#[derive(Clone, Copy, Debug)]
enum When {
    /// Before the undo reads it.
    Read,
    /// After that, so that the commit is refused.
    Refused,
    /// After that, and an attempt of the commit went unanswered.
    Settled,
}

#[test]
fn a_conflict_is_shown_alike_whenever_the_undo_finds_it() {
    covers!(C: "JOB-132", "SEC-056");
    let city = |address: Value| {
        let mut fields = alice();
        fields["address"] = address;
        fields
    };
    let galle = json!({"mapValue": {"fields": {"city": string("Galle")}}});
    for (fields, not_restorable) in [
        (Some(city(galle)), Value::Null),
        (Some(city(string("Galle"))), json!("parent_not_a_map")),
        (None, Value::Null),
    ] {
        let shown = [When::Read, When::Refused, When::Settled].map(|when| {
            let project = project();
            let params = project.edit(
                "users/alice",
                &json!({"address": {"city": "Kandy"}}),
                &["address.city"],
            );
            project.change(UPDATE, &params, None).ok();
            let entry = project.newest();
            let fields = fields.clone();
            let happens = move |documents: &mut Documents| match fields {
                Some(fields) => documents.change(DB, "users/alice", fields),
                None => documents.remove(DB, "users/alice"),
            };
            match when {
                When::Read => project.documents(happens),
                When::Refused => project.fate([Fate::After(Box::new(happens))]),
                When::Settled => {
                    project.fate([Fate::Dropped, Fate::After(Box::new(happens))]);
                }
            }
            let done = project.undo(entry, Some("users/alice"));
            is(&done, "activity.undo_conflict");
            assert_eq!(
                done.error().fact("settled").is_some(),
                matches!(when, When::Settled)
            );
            let mut versions = done.partials[0]["versions"].clone();
            // What would be restored, and not what the undo read.
            assert_eq!(
                versions[0]["before"]["data"]["address"]["city"], "Colombo",
                "{when:?}"
            );
            assert_eq!(versions[0]["not_restorable"], not_restorable, "{when:?}");
            if let Some(now) = versions[0]["now"].as_object_mut() {
                now.remove("updateTime").unwrap();
            }
            (versions, done.error().fact("not_restorable"))
        });
        assert_eq!(shown[0], shown[1]);
        assert_eq!(shown[0], shown[2]);
    }
}

#[test]
fn a_raced_undo_names_the_documents_that_changed_and_no_other() {
    covers!(C: "JOB-132");
    let project = project();
    let params = json!({
        "documents": project.named(&["users/alice", "users/bob"]),
        "change": {"add": {"field": "tag", "value": 1}},
    });
    project.change(MANY, &params, None).ok();
    let mut others = alice();
    others["tag"] = json!({"integerValue": "2"});
    project.fate([
        Fate::Dropped,
        Fate::After(Box::new(|documents| {
            documents.change(DB, "users/alice", others);
        })),
    ]);
    let done = project.undo(project.newest(), Some("2"));
    is(&done, "activity.undo_conflict");
    let versions = done.partials[0]["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0]["path"], "users/alice");
}

/// Overwrites Alice with other values of `age` and `address.city` and without `a.b`, and gives the
/// entry.
fn overwritten(project: &Project) -> u64 {
    let params = json!({
        "path": "users/alice", "update_time": project.time("users/alice"),
        "fields": {
            "name": "Alice zebra-value", "age": 41,
            "address": {"city": "Kandy", "zip": "00100"},
        },
    });
    project.change(UPDATE, &params, Some("users/alice")).ok();
    let commits = project.commits();
    let write = &commits.last().unwrap()["writes"][0];
    assert_eq!(write.get("updateMask"), None, "the document is overwritten");
    project.newest()
}

/// `fields` with what another client adds beside the fields an overwrite changed.
fn added_to(mut fields: Value) -> Value {
    fields["email"] = string("alice@example.com");
    fields["address"]["mapValue"]["fields"]["street"] = string("First");
    fields
}

#[test]
fn an_undo_of_an_overwrite_restores_the_fields_that_differed_and_no_other() {
    covers!(C: "JOB-133", "JOB-132");
    // What others added is no conflict, and stays through the undo and the redo.
    let project = self::project();
    let entry = overwritten(&project);
    let after = added_to(project.fields("users/alice").unwrap());
    project.documents(|documents| documents.change(DB, "users/alice", after.clone()));
    project.undo(entry, Some("users/alice")).ok();
    assert_eq!(project.fields("users/alice"), Some(added_to(alice())));
    project.undo(project.newest(), Some("users/alice")).ok();
    assert_eq!(project.fields("users/alice"), Some(after));

    // A field of the overwrite that others changed is one, and is all that is restored with it.
    let project = self::project();
    let entry = overwritten(&project);
    let mut others = added_to(project.fields("users/alice").unwrap());
    others["age"] = json!({"integerValue": "50"});
    project.documents(|documents| documents.change(DB, "users/alice", others));
    let done = project.undo(entry, Some("users/alice"));
    is(&done, "activity.undo_conflict");
    let shown = &done.partials[0]["versions"][0]["now"]["updateTime"];
    let decision = decided(entry, "users/alice", shown);
    project.change(UNDO, &decision, Some("users/alice")).ok();
    assert_eq!(project.fields("users/alice"), Some(added_to(alice())));

    // One that only removed a field is undone without a question: nothing is replaced.
    let project = self::project();
    let params = json!({
        "path": "users/bob", "update_time": project.time("users/bob"), "fields": {"name": "Bob"},
    });
    project.change(UPDATE, &params, Some("users/bob")).ok();
    project.undo(project.newest(), None).ok();
    assert_eq!(project.fields("users/bob"), Some(bob()));
}

#[test]
fn an_entry_that_names_no_fields_is_undone_only_on_what_it_left() {
    covers!(C: "JOB-133", "SEC-056");
    for others in [false, true] {
        let project = project();
        let entry = overwritten(&project);
        // As if the entry said what the document became and not what differed.
        let left = project.with_store(async |store| {
            let entries = firecraft_store::activity::entries(store).await.unwrap();
            let kept = entries.into_iter().find(|(of, _)| *of == entry).unwrap().1;
            assert!(kept.intended[0].mask.is_some());
            let mut fields = firecraft_model::firestore::Map::new();
            let value = |text: &str| firecraft_model::firestore::Value::String(text.to_owned());
            fields.insert("name", value("Alice zebra-value"));
            fields.insert("age", firecraft_model::firestore::Value::Integer(41));
            let mut address = firecraft_model::firestore::Map::new();
            address.insert("city", value("Kandy"));
            address.insert("zip", value("00100"));
            fields.insert("address", firecraft_model::firestore::Value::Map(address));
            crate::firestore::writes::hash(
                firecraft_model::typed_json::HashRule::CURRENT,
                &firecraft_model::firestore::DocumentPath::from_text("users/alice").unwrap(),
                &fields,
                None,
                &firecraft_model::firestore::DatabaseName::parse(&format!(
                    "projects/demo-project/databases/{DB}"
                ))
                .unwrap(),
            )
        });
        project.rewrite(entry, |entry| {
            entry.intended[0].mask = None;
            entry.intended[0].sha256 = Some(left);
        });
        if !others {
            project.undo(entry, Some("users/alice")).ok();
            assert_eq!(project.fields("users/alice"), Some(alice()));
            continue;
        }
        let fields = added_to(project.fields("users/alice").unwrap());
        project.documents(|documents| documents.change(DB, "users/alice", fields.clone()));
        let commits = project.commits().len();
        let time = json!(project.time("users/alice"));
        for params in [
            json!({ "entry": entry }),
            decided(entry, "users/alice", &time),
        ] {
            let done = project.change(UNDO, &params, Some("users/alice"));
            is(&done, "activity.undo_conflict");
            let version = &done.partials[0]["versions"][0];
            assert_eq!(version["not_restorable"], "fields_not_recorded");
        }
        assert_eq!(project.commits().len(), commits);
        assert_eq!(project.fields("users/alice"), Some(fields));
    }
}

#[test]
fn what_is_already_as_it_was_needs_no_undo() {
    covers!(C: "JOB-132");
    let project = project();
    let entry = project.edited();
    project.documents(|documents| documents.change(DB, "users/alice", alice()));
    let commits = project.commits().len();
    let done = project.undo(entry, Some("users/alice"));
    assert_eq!(done.ok()["nothing_to_undo"], true);
    assert_eq!(project.commits().len(), commits);
}

#[test]
fn a_document_whose_changed_fields_are_as_before_has_nothing_left_to_undo() {
    covers!(C: "JOB-132", "SEC-056");
    // The one field of the edit is back, and another client added one.
    let back = added_to(alice());
    let project = self::project();
    let entry = project.edited();
    project.documents(|documents| documents.change(DB, "users/alice", back.clone()));
    let commits = project.commits().len();
    let time = json!(project.time("users/alice"));
    for params in [
        json!({ "entry": entry }),
        decided(entry, "users/alice", &time),
    ] {
        let done = project.change(UNDO, &params, Some("users/alice"));
        assert_eq!(done.ok()["nothing_to_undo"], true);
    }
    assert_eq!(project.commits().len(), commits);
    assert_eq!(project.fields("users/alice"), Some(back.clone()));

    // The same while the undo runs: its commit is refused, and there is nothing to decide.
    let project = self::project();
    let entry = project.edited();
    let changed = back.clone();
    project.fate([Fate::After(Box::new(|documents| {
        documents.change(DB, "users/alice", changed);
    }))]);
    let done = project.undo(entry, Some("users/alice"));
    is(&done, "activity.undo_conflict");
    assert_eq!(done.partials[0]["versions"][0]["state"], "as_before");
    let again = project.undo(entry, Some("users/alice"));
    assert_eq!(again.ok()["nothing_to_undo"], true);
    assert_eq!(project.fields("users/alice"), Some(back));
}

#[test]
fn a_field_added_and_gone_again_leaves_nothing_to_undo_whenever_it_is_found() {
    covers!(C: "JOB-132");
    let mut empty = alice();
    empty["m"] = json!({"mapValue": {"fields": {}}});
    let mut text = alice();
    text["m"] = string("x");
    // The map the edit made holds nothing of it any more, or is no map: there is nothing to put
    // back in it.
    for now in [empty, text] {
        for when in [When::Read, When::Refused, When::Settled] {
            let project = project();
            let params = project.edit("users/alice", &json!({"m": {"x": 1}}), &["m.x"]);
            project.change(UPDATE, &params, None).ok();
            let entry = project.newest();
            let fields = now.clone();
            let happens = move |documents: &mut Documents| {
                documents.change(DB, "users/alice", fields);
            };
            match when {
                When::Read => project.documents(happens),
                When::Refused => project.fate([Fate::After(Box::new(happens))]),
                When::Settled => {
                    project.fate([Fate::Dropped, Fate::After(Box::new(happens))]);
                }
            }
            let done = project.undo(entry, Some("users/alice"));
            if matches!(when, When::Read) {
                assert_eq!(done.ok()["nothing_to_undo"], true);
            } else {
                // Refused or never answered, it is no success of the undo.
                is(&done, "activity.undo_conflict");
                let version = &done.partials[0]["versions"][0];
                assert_eq!(version["state"], "as_before", "{when:?}");
                assert_eq!(version["not_restorable"], Value::Null, "{when:?}");
                let again = project.undo(entry, Some("users/alice"));
                assert_eq!(again.ok()["nothing_to_undo"], true, "{when:?}");
            }
            assert_eq!(project.fields("users/alice"), Some(now.clone()));
        }
    }
}

#[test]
fn only_the_documents_with_something_left_to_undo_are_asked_about_and_written() {
    covers!(C: "JOB-132", "SEC-056");
    for when in [When::Read, When::Refused, When::Settled] {
        let project = project();
        let params = json!({
            "documents": project.named(&["users/alice", "users/bob"]),
            "change": {"add": {"field": "tag", "value": 1}},
        });
        project.change(MANY, &params, None).ok();
        let entry = project.newest();
        // The field is gone from one, beside which something was added, and changed in the other.
        let gone = added_to(alice());
        let mut other = bob();
        other["tag"] = json!({"integerValue": "2"});
        let (alice_now, bob_now) = (gone.clone(), other);
        let happens = move |documents: &mut Documents| {
            documents.change(DB, "users/alice", alice_now);
            documents.change(DB, "users/bob", bob_now);
        };
        match when {
            When::Read => project.documents(happens),
            When::Refused => project.fate([Fate::After(Box::new(happens))]),
            When::Settled => project.fate([Fate::Dropped, Fate::After(Box::new(happens))]),
        }
        let done = project.undo(entry, Some("2"));
        is(&done, "activity.undo_conflict");
        let versions = done.partials[0]["versions"].as_array().unwrap();
        assert_eq!(versions.len(), 1, "{when:?}");
        assert_eq!(versions[0]["path"], "users/bob");
        assert_eq!(versions[0]["state"], "changed");

        let decision = decided(entry, "users/bob", &versions[0]["now"]["updateTime"]);
        project.change(UNDO, &decision, Some("users/bob")).ok();
        let commits = project.commits();
        let writes = commits.last().unwrap()["writes"].as_array().unwrap();
        assert_eq!(writes.len(), 1, "{when:?}");
        assert_eq!(project.fields("users/alice"), Some(gone));
        assert_eq!(project.fields("users/bob"), Some(bob()));
    }
}

#[test]
fn what_names_no_fields_is_compared_with_the_whole_document() {
    covers!(C: "JOB-132", "JOB-133");
    let state = |project: &Project, entry: u64, path: &str| {
        let commits = project.commits().len();
        let done = project.undo(entry, Some(path));
        is(&done, "activity.undo_conflict");
        assert_eq!(project.commits().len(), commits);
        done.partials[0]["versions"][0]["state"].clone()
    };
    // A creation, to whose document something was added.
    let project = self::project();
    let (id, params, confirm) = each(&project).swap_remove(0);
    project.change(id, &params, confirm).ok();
    let path = "users/new";
    let entry = project.newest();
    let mut fields = project.fields(path).unwrap();
    fields["email"] = string("alice@example.com");
    project.documents(|documents| documents.change(DB, path, fields));
    assert_eq!(state(&project, entry, path), "changed");

    // A deletion, whose document is there again with something beside what it had.
    let project = self::project();
    let params = json!({
        "path": "users/alice", "update_time": project.time("users/alice"),
    });
    project.change(DELETE, &params, Some("users/alice")).ok();
    let entry = project.newest();
    project.documents(|documents| documents.change(DB, "users/alice", added_to(alice())));
    assert_eq!(state(&project, entry, "users/alice"), "changed");
    project.documents(|documents| documents.change(DB, "users/alice", alice()));
    let done = project.undo(entry, Some("users/alice"));
    assert_eq!(done.ok()["nothing_to_undo"], true);

    // An overwrite whose entry does not say what differed, or names what was in no map.
    for mask in [None, Some(Vec::new()), Some(vec![String::from("name.x")])] {
        let project = self::project();
        let entry = overwritten(&project);
        project.rewrite(entry, |entry| entry.intended[0].mask = mask);
        project.documents(|documents| {
            documents.change(DB, "users/alice", added_to(alice()));
        });
        assert_eq!(state(&project, entry, "users/alice"), "changed");
    }
}

#[test]
fn a_change_is_not_called_unapplied_by_its_own_fields_alone() {
    covers!(C: "JOB-260");
    // The edit never arrives, and another client changes the document beside its field.
    let project = project();
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let others = added_to(alice());
    let changed = others.clone();
    project.fate([
        Fate::Dropped,
        Fate::After(Box::new(|documents| {
            documents.change(DB, "users/alice", changed);
        })),
    ]);
    let done = project.change(UPDATE, &params, None);
    is(&done, "firestore.document_changed");
    assert!(done.error().fact("settled").is_some());
    assert_eq!(done.partials[0]["versions"].as_array().unwrap().len(), 1);
    assert_eq!(project.fields("users/alice"), Some(others));
}

#[test]
fn an_undo_whose_answer_was_lost_is_settled_by_reading() {
    covers!(C: "JOB-260", "JOB-132");
    let project = project();
    let entry = project.edited();
    project.fate([Fate::Lost]);
    let done = project.undo(entry, Some("users/alice"));
    assert_eq!(done.ok()["change"]["settled"], true);
    assert_eq!(project.fields("users/alice"), Some(alice()));
}

#[test]
fn an_entry_without_an_outcome_is_undone_once_its_change_cannot_run_any_more() {
    covers!(C: "JOB-132");
    for applied in [true, false] {
        let project = project();
        project.source.kv.cut_after(1);
        let fates = (0..50).map(|_| {
            if applied {
                Fate::Lost
            } else {
                Fate::Fails(503)
            }
        });
        project.fate(fates.take(if applied { 0 } else { 50 }));
        let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
        let ended = project.change(UPDATE, &params, None);
        assert_eq!(ended.outcome.is_ok(), applied);
        project.source.kv.restore();
        let mut state = project.rig.firestore.state.lock().unwrap();
        state.commits.clear();
        drop(state);
        let entry = project.newest();
        let time = project.rig.clock_ms();
        project.rewrite(entry, |entry| entry.time = time);
        let error = project.refuses(entry, "activity.undo_too_early");
        assert_eq!(
            error.fact("wait_seconds"),
            Some(firecraft_model::FactValue::Unsigned(160))
        );
        project
            .rig
            .clock
            .advance(std::time::Duration::from_secs(160));
        let done = project.undo(entry, Some("users/alice"));
        assert_eq!(done.ok()["nothing_to_undo"], !applied);
        assert_eq!(project.fields("users/alice"), Some(alice()));
    }
}

impl Rig {
    fn clock_ms(&self) -> i64 {
        firecraft_ports::Clock::now_utc(&self.clock).millis_since_epoch()
    }
}

#[test]
fn undoing_an_edit_on_production_asks_for_its_document() {
    covers!("JOB-138", "SEC-052");
    let project = project();
    let entry = project.edited();
    project.production();
    let done = project.undo(entry, None);
    asks(&done);
    assert_eq!(listed(done.error(), "confirm_with"), ["item_path"]);
    asks(&project.undo(entry, Some("users/bob")));
    let done = project.undo(entry, Some("users/alice"));
    assert_eq!(done.ok()["change"]["confirmed"], json!(["item"]));
    // Bringing back what was deleted takes nothing away, and asks nothing.
    let params = json!({"path": "users/bob", "update_time": project.time("users/bob")});
    project.change(DELETE, &params, Some("users/bob")).ok();
    project.undo(project.newest(), None).ok();
    assert_eq!(project.fields("users/bob"), Some(bob()));
}

#[test]
fn an_undo_by_another_principal_is_asked_for() {
    covers!("JOB-140");
    let project = project();
    let params = json!({"path": "users/bob", "update_time": project.time("users/bob")});
    project.change(DELETE, &params, Some("users/bob")).ok();
    let entry = project.newest();
    project.rewrite(entry, |entry| {
        entry.principal = Some(String::from("someone@example.com"));
    });
    let done = project.undo(entry, None);
    asks(&done);
    assert!(listed(done.error(), "covers").contains(&String::from("other_principal")));
    project.undo(entry, Some("users/bob")).ok();
}

#[test]
fn an_undo_runs_only_where_its_change_ran() {
    covers!("JOB-140");
    // The project, or its number, is another under the same connection.
    let project = project();
    let entry = project.edited();
    project.rewrite(entry, |entry| entry.project_id = String::from("demo-other"));
    let error = project.refuses(entry, "activity.undo_target_changed");
    assert_eq!(
        error.fact("changed").and_then(|what| what.as_text()),
        Some("project")
    );

    // Another connection or another database than the entry's.
    let project = self::project();
    let entry = project.edited();
    let mut params = project.params(&json!({"entry": entry}));
    params["database"] = json!("other");
    let refused = project.rig.run_with(&project.rig.writer(), UNDO, &params);
    assert_eq!(code(refused), "activity.entry_not_found");
    let second = project.rig.real();
    params["database"] = json!(DB);
    params["connection"] = json!(second);
    let refused = project.rig.run_with(&project.rig.writer(), UNDO, &params);
    assert_eq!(code(refused), "activity.entry_not_found");

    // The database is gone from the last complete listing.
    let listing = json!({"databases": [{"name": "projects/demo-project/databases/other"}]});
    project
        .rig
        .firestore
        .answer(&place("GET", GOOGLE, LISTING), 200, &listing.to_string());
    project.rig.ok(
        "firestore.databases.list",
        &json!({"connection": project.id}),
    );
    let error = project.refuses(entry, "activity.undo_target_changed");
    assert_eq!(
        error.fact("changed").and_then(|what| what.as_text()),
        Some("database")
    );

    // The connection was removed.
    let project = self::project();
    let entry = project.edited();
    let name = project.rig.ok("connections.list", &json!({}))["connections"][0]["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let options = crate::Options {
        confirm: Some(name),
    };
    project
        .rig
        .stream(
            "connections.remove",
            &json!({"connection": project.id}),
            options,
        )
        .ok();
    project.refuses(entry, "activity.undo_target_changed");
}

impl Project {
    /// The settings file of the connections as they are.
    pub(super) fn exported(&self) -> Value {
        let exported = self.rig.ok("settings.export", &json!({}));
        serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap()
    }

    /// Imports the connections of `file`, `choice` for the one of this project, each change that is
    /// asked for confirmed.
    pub(super) fn import(&self, file: &Value, choice: &str) {
        let mut params = json!({
            "contents": file.to_string(), "sections": ["connections"],
        });
        params["confirmed"] = ["environment", "credential", "hosts"]
            .iter()
            .map(|what| format!("connection:{}:{what}", self.id))
            .collect();
        params["apply"] = json!(true);
        params["connections"] = json!([{"id": self.id, "choice": choice}]);
        self.rig.ok("settings.import", &params);
        self.rig.firestore.forget_sent();
    }
}

fn changed(error: &Error) -> Option<&'static str> {
    error.fact("changed").and_then(|what| what.as_text())
}

#[test]
fn an_import_that_moves_the_connection_ends_the_undo_of_its_changes() {
    covers!("JOB-140");
    // Another project under the same ID.
    let project = project();
    let entry = project.edited();
    let old = project.exported();
    let mut moved = old.clone();
    moved["connections"][0]["projectId"] = json!("demo-other");
    project.import(&moved, "replace");
    let error = project.refuses(entry, "activity.undo_target_changed");
    assert_eq!(changed(&error), Some("project"));

    // The same project on an emulator, and the reverse.
    let project = self::project();
    let entry = project.edited();
    let mut moved = old.clone();
    let connection = &mut moved["connections"][0];
    connection["id"] = json!(project.id);
    connection["method"] = json!("emulator");
    connection["environment"] = json!("local");
    connection["principal"] = Value::Null;
    connection["emulators"] = json!([{"service": "firestore", "address": EMULATOR}]);
    project.import(&moved, "replace");
    let error = project.refuses(entry, "activity.undo_target_changed");
    assert_eq!(changed(&error), Some("emulator"));
    let project = self::project();
    let entry = project.edited();
    project.rewrite(entry, |entry| entry.environment = Environment::Local);
    let error = project.refuses(entry, "activity.undo_target_changed");
    assert_eq!(changed(&error), Some("emulator"));

    // Removed with its snapshots, and added again under its old ID from the old file.
    let project = self::project();
    let entry = project.edited();
    let old = project.exported();
    let name = old["connections"][0]["name"].as_str().unwrap();
    let options = crate::Options {
        confirm: Some(name.to_owned()),
    };
    let params = json!({"connection": project.id});
    project
        .rig
        .stream("connections.remove", &params, options)
        .ok();
    project.import(&old, "add");
    let error = project.refuses(entry, "activity.not_undoable");
    assert_eq!(
        error.fact("reason").and_then(|why| why.as_text()),
        Some("deleted")
    );
}

/// Two emulators can serve the same project ID: what was sent to one is neither undone nor looked up
/// at the other, also by what is asked anew in another run.
#[test]
fn what_was_sent_to_an_emulator_is_undone_and_looked_up_at_its_address_alone() {
    covers!("JOB-140", "LOC-041");
    let project = project();
    let old = project.exported();
    let on = |address: &str| {
        let mut moved = old.clone();
        let connection = &mut moved["connections"][0];
        connection["method"] = json!("emulator");
        connection["environment"] = json!("local");
        connection["principal"] = Value::Null;
        connection["emulators"] = json!([{"service": "firestore", "address": address}]);
        project.import(&moved, "replace");
    };
    let refused = |entry: u64| {
        let error = project.refuses(entry, "activity.undo_target_changed");
        assert_eq!(changed(&error), Some("emulator_address"));
        let looked = project.change("activity.look_up", &json!({"entry": entry}), None);
        is(&looked, "activity.undo_target_changed");
        assert_eq!(project.requests(), 0, "nothing is read for it");
    };
    on("http://127.0.0.1:8080");
    let entry = project.edited();
    project.rewrite(entry, |entry| {
        entry.outcome = Some(firecraft_store::activity::Outcome::Unknown);
        // Later than what was sent could still be applied.
        entry.time = entry.time.saturating_sub(1_000_000);
    });
    let shown = &project.log()[0]["emulator"];
    assert_eq!(
        (&shown["host"], &shown["port"]),
        (&json!("127.0.0.1"), &json!(8080))
    );
    let exported = project.rig.ok("activity.export", &json!({}));
    let exported = exported["contents"].as_str().unwrap();
    assert!(
        exported.contains(r#""emulator":"http://127.0.0.1:8080""#),
        "{exported}"
    );

    on("http://127.0.0.1:8081");
    refused(entry);
    on("https://127.0.0.1:8080");
    refused(entry);
    // An entry from before the address was kept says none, so its documents' versions hold it.
    project.rewrite(entry, |entry| entry.emulator = None);
    assert!(project.log()[0]["emulator"].is_null());
    project.undo(entry, Some("users/alice")).ok();
    assert_eq!(project.fields("users/alice"), Some(alice()));
    // The real project is named by none.
    let project = self::project();
    project.edited();
    assert!(project.log()[0]["emulator"].is_null());
}

#[test]
fn a_snapshot_is_used_for_its_own_entry_alone() {
    covers!("JOB-139");
    // Every snapshot removed, by the size of the store (LOC-033), by clearing them, or by clearing
    // them as capture is turned off (JOB-136), and a new one taken in their place.
    let clear = |project: &Project| {
        let options = crate::Options {
            confirm: Some(String::from("undo_snapshots")),
        };
        let params = json!({"family": "undo_snapshots"});
        project.rig.stream("data.clear", &params, options).ok();
    };
    for (way, reason) in [(0, "expired"), (1, "deleted"), (2, "deleted")] {
        let project = project();
        if way == 0 {
            // Nearly the whole mebibyte that the store may hold.
            let mut large = alice();
            large["big"] = string(&"x".repeat(1_000_000));
            project.documents(|documents| documents.put(DB, "users/alice", large));
        }
        let entry = project.edited();
        match way {
            0 => project.with_store(async |store| {
                let policy = Policy {
                    size_limit_mib: 1,
                    ..Policy::default()
                };
                let now = UtcTime::from_millis_since_epoch(1_766_102_400_000);
                Pass::new(policy, Place::Root)
                    .run(store, now)
                    .await
                    .unwrap();
            }),
            1 => clear(&project),
            _ => {
                project.capture(false);
                clear(&project);
                project.capture(true);
            }
        }
        let later = project.edited_again();
        project.with_store(async |store| {
            let kept = store.list::<UndoSnapshots>().await.unwrap().records;
            assert_eq!(kept.len(), 1, "the new one alone");
            assert_eq!(kept[0].record.entry, later);
        });
        let error = project.refuses(entry, "activity.not_undoable");
        assert_eq!(
            error.fact("reason").and_then(|why| why.as_text()),
            Some(reason),
            "{way}"
        );
    }

    // Removed without a mark, and the snapshot of a later change in its place.
    let project = project();
    let old = project.edited();
    let later = project.edited_again();
    let snapshot = |number: u64| {
        project.with_store(async |store| {
            let entries = firecraft_store::activity::entries(store).await.unwrap();
            let (_, entry) = entries.into_iter().find(|(of, _)| *of == number).unwrap();
            entry.snapshots[0]
        })
    };
    let taken = snapshot(later);
    project.rewrite(old, |entry| entry.snapshots = vec![taken]);
    project.refuses(old, "activity.undo_snapshot_mismatch");
    project.with_store(async |store| {
        store
            .delete::<UndoSnapshots>(RecordKey::Sequence(taken))
            .await
            .unwrap();
    });
    project.refuses(later, "activity.undo_snapshot_mismatch");

    // Each value it holds beside the document names its entry's.
    let changes: [fn(&mut UndoSnapshot); 5] = [
        |snapshot| snapshot.entry = snapshot.entry.saturating_add(1),
        |snapshot| {
            let other = "99999999-9999-4999-8999-999999999999";
            snapshot.connection_id = RecordId::parse(other).unwrap();
        },
        |snapshot| snapshot.database_id = Some(String::from("other")),
        |snapshot| snapshot.path = String::from("users/bob"),
        |snapshot| snapshot.before = Some(String::from("{}")),
    ];
    for change in changes {
        let project = self::project();
        let entry = project.edited();
        project.with_store(async |store| {
            let listed = store.list::<UndoSnapshots>().await.unwrap();
            let one = listed.records.into_iter().next().unwrap();
            let mut record = one.record;
            change(&mut record);
            let key = RecordKey::Sequence(one.sequence.unwrap());
            store.put::<UndoSnapshots>(key, record).await.unwrap();
        });
        project.refuses(entry, "activity.undo_snapshot_mismatch");
    }
}

impl Project {
    /// Turns the capture on or off, confirmed with the setting's key.
    pub(super) fn capture(&self, on: bool) {
        let options = crate::Options {
            confirm: Some(String::from("undo.capture")),
        };
        let params = json!({"key": "undo.capture", "value": on});
        self.rig.stream("settings.set", &params, options).ok();
    }

    fn edited_again(&self) -> u64 {
        let params = self.edit("users/alice", &json!({"age": 42}), &["age"]);
        self.change(UPDATE, &params, None).ok();
        self.newest()
    }
}

#[test]
fn an_undo_that_cannot_be_logged_is_not_made() {
    covers!("SEC-055");
    let project = project();
    let entry = project.edited();
    let commits = project.commits().len();
    project.source.kv.cut_after(0);
    let done = project.undo(entry, Some("users/alice"));
    is(&done, "activity.log_unavailable");
    assert_eq!(project.commits().len(), commits);
    project.source.kv.restore();
    project.undo(entry, Some("users/alice")).ok();
}

#[test]
fn an_undo_raced_by_a_change_beside_it_says_that_it_can_be_made_again() {
    covers!(C: "JOB-132", "SEC-056");
    let named = |fields: Value| {
        let mut fields = fields;
        fields["name"] = string("Alicia");
        fields
    };
    for (now, state) in [(named(aged(41)), "as_left"), (named(aged(50)), "changed")] {
        for settled in [false, true] {
            let project = project();
            let entry = project.edited();
            if settled {
                project.fate([Fate::Dropped]);
            }
            let changed = now.clone();
            project.fate([Fate::After(Box::new(|documents| {
                documents.change(DB, "users/alice", changed);
            }))]);
            let done = project.undo(entry, Some("users/alice"));
            is(&done, "activity.undo_conflict");
            assert_eq!(done.partials[0]["versions"][0]["state"], state);
            assert_eq!(project.fields("users/alice"), Some(now.clone()));
            // The same call again, with no decision.
            let again = project.undo(entry, Some("users/alice"));
            if state == "as_left" {
                again.ok();
                assert_eq!(project.fields("users/alice"), Some(named(alice())));
            } else {
                is(&again, "activity.undo_conflict");
                assert_eq!(again.partials[0]["versions"][0]["state"], state);
            }
        }
    }
    // A change that is no undo leaves nothing to be tried again.
    let project = project();
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    project.documents(|documents| documents.change(DB, "users/alice", bob()));
    let done = project.change(UPDATE, &params, None);
    assert_eq!(done.partials[0]["versions"][0]["state"], Value::Null);
}

#[test]
fn an_overwrite_of_too_many_fields_is_undone_only_on_what_it_left() {
    covers!(C: "JOB-133", "SEC-056");
    let long = "n".repeat(1_000);
    let held = |value: &str| {
        let fields: serde_json::Map<String, Value> = (0..300)
            .map(|n| (format!("{long}{n}"), json!({ "integerValue": value })))
            .collect();
        json!({"m": {"mapValue": {"fields": fields}}})
    };
    let project = project();
    project.documents(|documents| documents.put(DB, "users/large", held("1")));
    let fields: serde_json::Map<String, Value> =
        (0..300).map(|n| (format!("{long}{n}"), json!(2))).collect();
    let params = json!({
        "path": "users/large", "update_time": project.time("users/large"),
        "fields": {"m": fields},
    });
    project.change(UPDATE, &params, Some("users/large")).ok();
    let mut entry = project.newest();
    // The undo, the redo and the undo of that, each on what the one before left.
    for value in ["1", "2", "1", "2"] {
        project.undo(entry, Some("users/large")).ok();
        assert_eq!(project.fields("users/large"), Some(held(value)));
        entry = project.newest();
    }
    let mut others = held("2");
    others["m"]["mapValue"]["fields"]["other"] = string("x");
    project.documents(|documents| documents.change(DB, "users/large", others.clone()));
    let time = json!(project.time("users/large"));
    let done = project.change(
        UNDO,
        &decided(entry, "users/large", &time),
        Some("users/large"),
    );
    is(&done, "activity.undo_conflict");
    let version = &done.partials[0]["versions"][0];
    assert_eq!(version["not_restorable"], "fields_not_recorded");
    assert_eq!(version["decision"], "current");
    assert_eq!(project.fields("users/large"), Some(others));
}
