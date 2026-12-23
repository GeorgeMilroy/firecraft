//! `activity.look_up` through the engine: what became of a change without an answer is told by its
//! entry and by reading its documents, and by nothing else (JOB-132, JOB-260, FS-302); and what
//! `activity.get` says that a change left.

use firecraft_ports::fakes::FakeKvStore;
use firecraft_ports::kv::{KvEntry, Table};
use firecraft_store::activity::{Activity, Outcome, SnapshotsRemoved};
use firecraft_store::records::Environment;
use firecraft_store::{Change, RecordKey};
use firecraft_testkit::documents::Mood;

use super::queries::Streamed;
use super::undo::UNDO;
use super::writes::*;
use super::*;

/// Where the store keeps its records.
pub(super) const RECORDS: Table = Table::new("records");
const LOOK_UP: &str = "activity.look_up";
const ALICE: &str = "users/alice";
const BOB: &str = "users/bob";

impl Project {
    /// Sends a change whose answer is lost, and that cannot be read either: it was applied or not.
    /// Its entry, as the error names it.
    fn lost(&self, applied: bool, id: &str, params: &Value, confirm: Option<&str>) -> u64 {
        let refuses = |documents: &mut Documents| documents.mood = Mood::Refuses;
        self.fate([
            if applied { Fate::Lost } else { Fate::Dropped },
            Fate::After(Box::new(refuses)),
        ]);
        let done = self.change(id, params, confirm);
        is(&done, "firestore.write_outcome_unknown");
        self.documents(|documents| documents.mood = Mood::Answers);
        let entry = &self.log()[0];
        assert_eq!(entry["outcome"], "unknown");
        let number = entry["entry"].as_u64().unwrap();
        // The change names its own entry, so that nothing has to look for it.
        assert_eq!(done.error().fact("entry"), Some(number.into()));
        number
    }

    fn look_up(&self, entry: u64) -> Streamed {
        self.rig.firestore.forget_sent();
        self.change(LOOK_UP, &json!({ "entry": entry }), None)
    }

    /// Looks the entry up: the state of each document, and the entry's outcome then.
    fn states(&self, entry: u64) -> (Vec<String>, String) {
        let done = self.look_up(entry);
        let output = done.ok();
        assert!(self.commits().is_empty(), "nothing is sent again");
        let documents = output["documents"].as_array().unwrap();
        let states = documents.iter();
        let states = states.map(|one| one["state"].as_str().unwrap().to_owned());
        let outcome = output["change"]["outcome"].as_str().unwrap().to_owned();
        assert_eq!(self.of(entry)["outcome"], outcome.as_str());
        (states.collect(), outcome)
    }

    fn of(&self, entry: u64) -> Value {
        let mut log = self.log().into_iter();
        log.find(|one| one["entry"] == entry).unwrap()
    }

    /// Makes the entries of the log that are not among `before` ones that cannot be read.
    pub(super) fn damages_new_entries(&self, before: &[KvEntry]) {
        let kv = &self.source.kv;
        let known = |key: &[u8]| before.iter().any(|it| it.0 == key);
        let new = kv.entries(RECORDS).into_iter();
        let new = new.filter(|it| it.0.starts_with(b"activity/") && !known(&it.0));
        let new: Vec<KvEntry> = new.collect();
        assert!(!new.is_empty());
        for (key, mut value) in new {
            if let Some(last) = value.last_mut() {
                *last ^= 1;
            }
            kv.tamper(RECORDS, key, value);
        }
    }

    /// Somebody else sets fields of a document.
    fn others(&self, path: &str, fields: &Value) {
        let mut now = self.fields(path).unwrap();
        for (name, value) in fields.as_object().unwrap() {
            now[name] = value.clone();
        }
        self.documents(|documents| documents.change(DB, path, now));
    }

    fn renaming(&self) -> Value {
        json!({
            "documents": self.named(&[ALICE, BOB]),
            "change": {"rename": {"field": "name", "to": "title"}},
        })
    }

    /// What the change of `entry` left, as `activity.get` tells it: path and data.
    fn told(&self, entry: u64) -> Vec<(String, Value)> {
        let shown = self.rig.ok("activity.get", &json!({ "entry": entry }));
        let after = shown["after"].as_array().unwrap();
        let after = after.iter().map(|one| {
            let document = one["document"].as_str();
            let document = document.map_or(Value::Null, |text| {
                serde_json::from_str::<Value>(text).unwrap()["data"].clone()
            });
            (one["path"].as_str().unwrap().to_owned(), document)
        });
        after.collect()
    }
}

/// `states` as they are told.
fn all(states: &[&str]) -> Vec<String> {
    states.iter().map(|state| (*state).to_owned()).collect()
}

#[test]
fn a_change_that_was_made_is_told_by_the_fields_it_wrote() {
    covers!("JOB-132", "JOB-260", "FS-302");
    let project = project();
    let entry = project.lost(true, MANY, &project.renaming(), Some("2"));
    assert_eq!(project.of(entry)["can_look_up"], true);
    // What others wrote beside it says nothing about it.
    project.others(BOB, &json!({"other": string("theirs")}));
    let done = project.look_up(entry);
    let output = done.ok();
    assert_eq!(output["settled"], true);
    assert_eq!(output["documents"][1]["now"]["data"]["other"], "theirs");
    let read = project.rig.firestore.data_sent();
    assert_eq!(read.len(), 1, "every document is read once");
    assert!(read[0].place.ends_with(":batchGet"));
    let told = project.of(entry);
    assert_eq!(told["outcome"], "succeeded");
    assert_eq!(
        told["counts"],
        json!({"changed": 2, "failed": 0, "skipped": 0})
    );
    assert_eq!(told["undoable"], true);
    // What is known is not read again.
    assert_eq!(told["can_look_up"], false);
    assert_eq!(project.states(entry), (all(&[]), "succeeded".to_owned()));
    assert_eq!(project.requests(), 0);

    // The undo takes back that change alone.
    project.undo(entry, Some("2")).ok();
    let bob = project.fields(BOB).unwrap();
    assert_eq!(
        (&bob["name"], &bob["other"]),
        (&string("Bob"), &string("theirs"))
    );
}

#[test]
fn a_change_that_was_not_made_is_told_too_and_can_be_looked_up_again() {
    covers!("JOB-132", "JOB-260", "FS-302");
    let project = project();
    let entry = project.lost(false, MANY, &project.renaming(), Some("2"));
    project.others(BOB, &json!({"other": string("theirs")}));
    let before = (all(&["as_before", "as_before"]), "failed".to_owned());
    assert_eq!(project.states(entry), before);
    let told = project.of(entry);
    assert_eq!(told["code"], "firestore.write_not_applied");
    assert_eq!(
        told["counts"],
        json!({"changed": 0, "failed": 2, "skipped": 0})
    );
    // It may land after all, and is found then.
    assert_eq!(told["can_look_up"], true);
    assert_eq!(project.states(entry), before);
    for path in [ALICE, BOB] {
        project.documents(|documents| {
            let mut now = documents.fields(DB, path).cloned().unwrap();
            let name = now.as_object_mut().unwrap().remove("name").unwrap();
            now["title"] = name;
            documents.change(DB, path, now);
        });
    }
    let left = (all(&["as_left", "as_left"]), "succeeded".to_owned());
    assert_eq!(project.states(entry), left);
}

#[test]
fn what_the_documents_do_not_tell_leaves_the_entry_as_it_is() {
    covers!("JOB-132", "JOB-260");
    for applied in [true, false] {
        let project = project();
        let entry = project.lost(applied, MANY, &project.renaming(), Some("2"));
        // The field itself was written over in one of them.
        project.others(BOB, &json!({"title": string("another")}));
        let known = if applied { "as_left" } else { "as_before" };
        let was = project.of(entry);
        let states = project.states(entry);
        assert_eq!(states, (all(&[known, "changed"]), "unknown".to_owned()));
        assert_eq!(project.of(entry), was);
        assert_eq!(was["undoable"], true);
    }
}

#[test]
fn a_long_change_is_told_though_its_parameters_were_cut() {
    covers!("JOB-132", "JOB-120");
    for (change, texts) in [
        (json!({"rename": {"field": "n", "to": "m"}}), "400"),
        (json!({"remove": {"field": "n"}}), "400"),
        (json!({"add": {"field": "m", "value": 1.5}}), "400"),
    ] {
        let (project, paths) = large_reads(1_000, 400);
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let params = json!({"documents": project.named(&paths), "change": change});
        let entry = project.lost(true, MANY, &params, Some(texts));
        let shown = project.rig.ok("activity.get", &json!({ "entry": entry }));
        let parameters = shown["parameters"].as_str().unwrap();
        assert!(serde_json::from_str::<Value>(parameters).is_err(), "cut");
        let (states, outcome) = project.states(entry);
        assert_eq!(states, vec!["as_left"; 400], "{change}");
        assert_eq!(outcome, "succeeded");
        // Only what was added is told by the parameters alone.
        let told = project.told(entry).len();
        assert_eq!(told, if change.get("add").is_some() { 0 } else { 400 });
    }
}

#[test]
fn every_kind_of_change_is_told() {
    covers!("JOB-132", "JOB-260");
    for index in 0..6 {
        for applied in [true, false] {
            let project = project();
            let (id, params, confirm) = each(&project).swap_remove(index);
            let entry = project.lost(applied, id, &params, confirm);
            let (states, outcome) = project.states(entry);
            let expected = if applied {
                ("as_left", "succeeded")
            } else {
                ("as_before", "failed")
            };
            assert!(!states.is_empty(), "{id}");
            assert!(states.iter().all(|state| state == expected.0), "{id}");
            assert_eq!(outcome, expected.1, "{id}");
        }
    }
}

#[test]
fn an_undo_without_an_answer_is_told_as_any_change() {
    covers!("JOB-132");
    let project = project();
    let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
    let first = project.change(UPDATE, &params, None).ok()["entry"]
        .as_u64()
        .unwrap();
    let undo = project.lost(true, UNDO, &json!({ "entry": first }), Some(ALICE));
    assert_eq!(project.of(first)["undoable"], true);
    let states = project.states(undo);
    assert_eq!(states, (all(&["as_left"]), "succeeded".to_owned()));
    assert_eq!(project.of(first)["not_undoable"], "already_undone");
}

#[test]
fn a_change_that_an_undo_may_have_put_back_is_not_said_to_be_never_made() {
    covers!("JOB-132", "JOB-260");
    let project = project();
    let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
    let first = project.lost(true, UPDATE, &params, None);
    project.lost(true, UNDO, &json!({ "entry": first }), Some(ALICE));
    let states = project.states(first);
    assert_eq!(states, (all(&["as_before"]), "unknown".to_owned()));
}

#[test]
fn an_undo_that_was_not_applied_when_checked_may_have_landed_since() {
    covers!("JOB-132", "JOB-260");
    let project = project();
    let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
    let first = project.lost(true, UPDATE, &params, None);
    let undo = project.lost(false, UNDO, &json!({ "entry": first }), Some(ALICE));
    let states = project.states(undo);
    assert_eq!(states, (all(&["as_before"]), "failed".to_owned()));
    // It lands after all: the document is as before the change that it undid.
    let mut now = project.fields(ALICE).unwrap();
    now["age"] = json!({"integerValue": "40"});
    project.documents(|documents| documents.change(DB, ALICE, now));
    let done = project.look_up(first);
    let output = done.ok();
    assert_eq!(output["documents"][0]["state"], "as_before");
    assert_eq!(output["open"], "undone");
    assert_eq!(
        (&output["made"], &output["settled"]),
        (&Value::Null, &json!(false))
    );
    assert_eq!(project.of(first)["outcome"], "unknown");
    // The undo is found, and the change was made then.
    assert_eq!(project.states(undo).1, "succeeded");
    let output = project.look_up(first).ok().clone();
    assert_eq!(output["change"]["not_undoable"], "already_undone");
    assert_eq!(output["documents"], json!([]));
}

#[test]
fn what_a_later_change_can_have_put_back_is_not_said_to_be_never_made() {
    covers!("JOB-260");
    // What was changed, what a later change of the log writes, and whether that is the same.
    for (fields, mask, later, by, same) in [
        (json!({"age": 41}), "age", json!({"age": 40}), "age", true),
        (json!({"age": 41}), "age", json!({"tag": 1}), "tag", false),
        (
            json!({"address": {"city": "Galle"}}),
            "address.city",
            json!({"address": {"city": "Colombo", "zip": "00100"}}),
            "address",
            true,
        ),
        (
            json!({"address": {"city": "Galle"}}),
            "address.city",
            json!({"address": {"zip": "2"}}),
            "address.zip",
            false,
        ),
    ] {
        let project = project();
        let params = project.edit(ALICE, &fields, &[mask]);
        let entry = project.lost(same, UPDATE, &params, None);
        let params = project.edit(ALICE, &later, &[by]);
        project.change(UPDATE, &params, None).ok();
        // One of another document says nothing.
        let params = project.edit(BOB, &json!({"nick": "B"}), &["nick"]);
        project.change(UPDATE, &params, None).ok();
        let output = project.look_up(entry).ok().clone();
        assert_eq!(output["documents"][0]["state"], "as_before", "{by}");
        let open = if same {
            json!("written_since")
        } else {
            Value::Null
        };
        assert_eq!(output["open"], open, "{by}");
        let made = if same { Value::Null } else { json!(false) };
        assert_eq!(output["made"], made, "{by}");
        let outcome = if same { "unknown" } else { "failed" };
        assert_eq!(project.of(entry)["outcome"], outcome, "{by}");
    }
}

#[test]
fn a_change_on_an_emulator_puts_nothing_back_in_the_project_whose_id_it_has() {
    covers!("JOB-260", "JOB-140");
    for emulated in [false, true] {
        let project = project();
        let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
        let entry = project.lost(true, UPDATE, &params, None);
        let params = project.edit(ALICE, &json!({"age": 40}), &["age"]);
        let after = project.change(UPDATE, &params, None).ok()["entry"].clone();
        if emulated {
            let after = after.as_u64().unwrap();
            project.rewrite(after, |entry| entry.environment = Environment::Local);
        }
        let output = project.look_up(entry).ok().clone();
        let open = if emulated {
            Value::Null
        } else {
            json!("written_since")
        };
        assert_eq!(output["open"], open, "{emulated}");
        assert_eq!(output["settled"], emulated);
    }
}

#[test]
fn a_later_entry_that_does_not_tell_what_it_wrote_leaves_the_outcome_open() {
    covers!("JOB-260", "LOC-015");
    let lost = || {
        let project = project();
        let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
        let entry = project.lost(false, UPDATE, &params, None);
        (project, entry)
    };
    let open = |project: &Project, entry: u64| {
        let output = project.look_up(entry).ok().clone();
        assert_eq!(project.of(entry)["outcome"], output["change"]["outcome"]);
        output["open"].clone()
    };
    // Nothing was kept of the later one: it can have written every field.
    let (project, entry) = lost();
    project.capture(false);
    let params = project.edit(ALICE, &json!({"tag": 1}), &["tag"]);
    project.change(UPDATE, &params, None).ok();
    assert_eq!(open(&project, entry), "written_since");

    // One that failed for good wrote nothing.
    let (project, entry) = lost();
    let params = project.edit(ALICE, &json!({"age": 42}), &["age"]);
    let later = project.change(UPDATE, &params, None).ok()["entry"].clone();
    project.rewrite(later.as_u64().unwrap(), |later| {
        later.outcome = Some(Outcome::Cancelled);
    });
    project.documents(|documents| documents.change(DB, ALICE, alice()));
    assert_eq!(open(&project, entry), Value::Null);

    // One that cannot be read may be any.
    let (project, entry) = lost();
    let before = project.source.kv.entries(RECORDS);
    let params = project.edit(BOB, &json!({"nick": "B"}), &["nick"]);
    project.change(UPDATE, &params, None).ok();
    project.damages_new_entries(&before);
    assert_eq!(open(&project, entry), "later_unreadable");
}

#[test]
fn what_was_read_is_told_though_the_log_cannot_take_it() {
    covers!("JOB-260", "JOB-120");
    let lost = |applied: bool| {
        let project = project();
        let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
        let entry = project.lost(applied, UPDATE, &params, None);
        (project, entry)
    };
    for applied in [true, false] {
        let state = if applied { "as_left" } else { "as_before" };
        // The outcome cannot be written.
        let (project, entry) = lost(applied);
        let output = project
            .interrupted(LOOK_UP, &json!({ "entry": entry }), |project| {
                project.source.kv.faults().fail_next(
                    FakeKvStore::WRITE,
                    Error::new(
                        Category::Internal,
                        firecraft_model::error_code!("test.write_failed"),
                    ),
                );
            })
            .unwrap();
        assert_eq!(output["documents"][0]["state"], state);
        assert_eq!(output["made"], applied);
        assert_eq!(output["settled"], false);
        assert_eq!(output["open"], "not_stored");
        assert_eq!(output["code"], "test.write_failed");
        assert_eq!(output["change"]["outcome"], "unknown");
        assert_eq!(project.of(entry)["outcome"], "unknown");
        assert_eq!(project.look_up(entry).ok()["settled"], true);

        // The entry was removed while the documents were read: it is not written again.
        let (project, entry) = lost(applied);
        let output = project
            .interrupted(LOOK_UP, &json!({ "entry": entry }), |project| {
                project.with_store(async |store| {
                    let gone = Change::Delete(RecordKey::Sequence(entry));
                    store.write::<Activity>(vec![gone]).await.unwrap();
                });
            })
            .unwrap();
        assert_eq!(output["documents"][0]["state"], state);
        assert_eq!(output["made"], applied);
        assert_eq!(output["open"], "entry_gone");
        assert_eq!(output["change"], Value::Null);
        assert!(project.log().is_empty());
    }
}

#[test]
fn a_look_up_and_an_undo_read_only_what_comes_after_their_entry() {
    covers!("JOB-260");
    let project = project();
    let before = project.source.kv.entries(RECORDS);
    let params = project.edit(BOB, &json!({"nick": "B"}), &["nick"]);
    project.change(UPDATE, &params, None).ok();
    // An earlier entry that cannot be read says nothing of a later one.
    project.damages_new_entries(&before);
    let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
    let entry = project.lost(false, UPDATE, &params, None);
    let output = project.look_up(entry).ok().clone();
    assert_eq!(
        (&output["open"], &output["settled"]),
        (&Value::Null, &json!(true))
    );

    // However long the log is before the entry.
    let project = self::project();
    let params = project.edit(BOB, &json!({"nick": "B"}), &["nick"]);
    project.change(UPDATE, &params, None).ok();
    super::activity::grown(&project, 600);
    let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
    let entry = project.lost(true, UPDATE, &params, None);
    let given = || project.source.kv.given();
    let before = given();
    assert_eq!(project.look_up(entry).ok()["settled"], true);
    let read = given().saturating_sub(before);
    assert!(read < 100, "{read} records were read to look it up");
    // An undo that is sent measures the whole store, as each change does before it keeps earlier
    // versions (LOC-033). One that is refused by its entry gets no further than that.
    project.rewrite(entry, |entry| {
        entry.snapshots_removed = Some(SnapshotsRemoved::Expired);
    });
    let before = given();
    is(&project.undo(entry, Some(ALICE)), "activity.not_undoable");
    let read = given().saturating_sub(before);
    assert!(read < 100, "{read} records were read to judge its undo");
}

#[test]
fn an_entry_that_holds_nothing_to_compare_with_is_not_read_for() {
    covers!("JOB-132", "JOB-120");
    let project = project();
    project.capture(false);
    let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
    let entry = project.lost(true, UPDATE, &params, None);
    assert_eq!(project.of(entry)["can_look_up"], false);
    assert_eq!(project.states(entry), (all(&[]), "unknown".to_owned()));
    assert_eq!(project.requests(), 0);
    assert!(project.told(entry).is_empty());
}

#[test]
fn without_the_earlier_versions_only_what_the_change_left_is_told() {
    covers!("JOB-132", "JOB-260");
    for applied in [true, false] {
        let project = project();
        let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
        let entry = project.lost(applied, UPDATE, &params, None);
        project.rewrite(entry, |entry| {
            entry.snapshots_removed = Some(SnapshotsRemoved::Expired);
        });
        let expected = if applied {
            ("as_left", "succeeded")
        } else {
            ("not_told", "unknown")
        };
        let states = project.states(entry);
        assert_eq!(states, (all(&[expected.0]), expected.1.to_owned()));
    }
}

#[test]
fn nothing_is_read_for_an_entry_that_means_something_else_now() {
    covers!("JOB-140", "JOB-139", "JOB-132");
    let refuses = |project: &Project, entry: u64, code: &str| {
        let done = project.look_up(entry);
        is(&done, code);
        assert_eq!(project.requests(), 0, "{code}");
        assert_eq!(project.of(entry)["outcome"], "unknown", "{code}");
    };
    let lost = |project: &Project| {
        let age = project.log().len().saturating_add(41);
        let params = project.edit(ALICE, &json!({ "age": age }), &["age"]);
        project.lost(true, UPDATE, &params, None)
    };
    let project = project();
    let entry = lost(&project);
    is(&project.look_up(999), "activity.entry_not_found");
    let elsewhere = json!({"entry": entry, "database": "other"});
    let mut params = project.params(&elsewhere);
    params["database"] = json!("other");
    let done = project.rig.run(LOOK_UP, &params);
    assert_eq!(
        done.unwrap_err().code().as_str(),
        "activity.entry_not_found"
    );
    project.rewrite(entry, |entry| entry.project_id = "demo-other".to_owned());
    refuses(&project, entry, "activity.undo_target_changed");

    let project = self::project();
    let (entry, other) = (lost(&project), lost(&project));
    project.rewrite(entry, |entry| entry.snapshots = vec![other]);
    refuses(&project, entry, "activity.undo_snapshot_mismatch");

    // The change may still be running.
    let project = self::project();
    let entry = lost(&project);
    project.rewrite(entry, |entry| entry.outcome = None);
    refuses(&project, entry, "activity.undo_too_early");
    project
        .rig
        .clock
        .advance(crate::firestore::undo::SETTLES_AFTER);
    let states = project.states(entry);
    assert_eq!(states, (all(&["as_left"]), "succeeded".to_owned()));
}

#[test]
fn a_look_up_settles_only_the_entry_it_judged() {
    covers!("JOB-260");
    let project = project();
    let params = project.edit(ALICE, &json!({"age": 41}), &["age"]);
    let entry = project.lost(true, UPDATE, &params, None);
    // Another window settled it while the document was read.
    let output = project
        .interrupted(LOOK_UP, &json!({ "entry": entry }), |project| {
            project.rewrite(entry, |entry| entry.outcome = Some(Outcome::Cancelled));
        })
        .unwrap();
    assert_eq!(output["settled"], false);
    assert_eq!(output["change"]["outcome"], "cancelled");

    // What cannot be read leaves it as it is.
    let entry = project.lost(
        true,
        UPDATE,
        &project.edit(ALICE, &json!({"age": 42}), &["age"]),
        None,
    );
    project.documents(|documents| documents.mood = Mood::Refuses);
    project.look_up(entry).error();
    assert_eq!(project.of(entry)["outcome"], "unknown");
}

#[test]
fn a_look_up_of_many_documents_asks_before_it_reads_them() {
    covers!("PRD-015");
    let (project, _) = large_reads(1, 0);
    let entry = project.lost(
        true,
        MANY,
        &{
            let mut params = project.renaming();
            for one in params["documents"].as_array_mut().unwrap() {
                let path = one["path"].as_str().unwrap().to_owned();
                one["loaded"] = loaded(&project, &path);
            }
            params
        },
        Some("2"),
    );
    asks(&project.look_up(entry));
    assert_eq!(project.requests(), 0);
    let done = project.change(LOOK_UP, &json!({ "entry": entry }), Some("2"));
    assert_eq!(done.ok()["change"]["outcome"], "succeeded");
}

/// The document at `path`, as a caller that has it whole gives it.
fn loaded(project: &Project, path: &str) -> Value {
    let got = project.params(&json!({ "path": path }));
    project.rig.ok("firestore.documents.get", &got)["document"].clone()
}

#[test]
fn an_entry_tells_what_its_change_left_and_guesses_nothing() {
    covers!("JOB-120");
    let project = project();
    let done = |params: &Value, confirm: Option<&str>| {
        let done = project.change(MANY, params, confirm);
        done.ok()["entry"].as_u64().unwrap()
    };
    // One value for each document, all alike.
    let added = json!({
        "documents": project.named(&[ALICE, BOB]),
        "change": {"add": {"field": "score", "value": {"$double": 3}}},
    });
    let entry = done(&added, None);
    let told = project.told(entry);
    assert_eq!(told.len(), 2);
    for (_, data) in &told {
        assert_eq!(data["score"], json!({"$double": 3}), "{data}");
    }
    assert_eq!(told[1].1["nick"], "Bobby", "beside what was there");

    // A field that one loses and a field that another loses are no field with a new name.
    let mut each = json!({"documents": project.named(&[ALICE, BOB])});
    each["documents"][0]["change"] = json!({"remove": {"field": "age"}});
    each["documents"][1]["change"] = json!({"remove": {"field": "nick"}});
    let told = project.told(done(&each, Some("2")));
    assert_eq!(told[0].1.get("age"), None);
    assert_eq!(told[0].1.get("nick"), None);
    assert_eq!(told[0].1["name"], "Alice zebra-value");
    assert_eq!(told[1].1.get("nick"), None);
    assert_eq!(told[1].1.get("age"), None);

    // One gains what another loses.
    let mut mixed = json!({"documents": project.named(&[ALICE, BOB])});
    mixed["documents"][0]["change"] = json!({"add": {"field": "tag", "value": "new"}});
    mixed["documents"][1]["change"] = json!({"remove": {"field": "score"}});
    let told = project.told(done(&mixed, Some("2")));
    assert_eq!(told[0].1["tag"], "new");
    assert_eq!(told[0].1["score"], json!({"$double": 3}));
    assert_eq!(told[1].1.get("score"), None);
    assert_eq!(told[1].1.get("tag"), None);

    let told = project.told(done(&project.renaming(), Some("2")));
    assert_eq!(told[1].1, json!({"title": "Bob"}));

    let deleted = json!({"documents": project.named(&[BOB])});
    project
        .change("firestore.documents.delete_selected", &deleted, Some(BOB))
        .ok();
    let entry = project.log()[0]["entry"].as_u64().unwrap();
    assert_eq!(project.told(entry), [(BOB.to_owned(), Value::Null)]);
}

#[test]
fn an_undo_follows_the_tag_that_its_connection_has_today() {
    covers!("SEC-052", "JOB-138");
    let project = project();
    let params = json!({
        "documents": project.named(&[ALICE, BOB]),
        "change": {"add": {"field": "tag", "value": 1}},
    });
    let entry = project.change(MANY, &params, None).ok()["entry"]
        .as_u64()
        .unwrap();
    assert_eq!(project.of(entry)["environment"], "development");
    let asked = |project: &Project| texts(project.undo(entry, None).error());
    assert_eq!(asked(&project), ["2"]);
    // The change was made on Development; its undo would be made on Production.
    project.production();
    assert_eq!(project.of(entry)["environment"], "development");
    assert_eq!(asked(&project), ["demo-project"]);
    let sent = project.commits().len();
    asks(&project.undo(entry, Some("2")));
    assert_eq!(project.commits().len(), sent);
    project.undo(entry, Some("demo-project")).ok();
}
