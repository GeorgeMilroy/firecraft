//! The commands that change documents through the engine (FS-080 to FS-094, FS-216, FS-218), on a
//! Firestore in memory that applies commits as the emulator was seen to
//! (`firecraft_testkit::documents`).

use firecraft_store::layout::RECORDS;
use firecraft_store::records::ConnectionRecord;

use super::queries::Streamed;
use super::undo::{UNDO, aged};
use super::*;
use crate::commands::connections::{List, ListParams};
use crate::firestore::writes::judge_place;
use crate::store_tests::{Tab, put_newer_settings, put_settings};
use crate::{CONFIRMATION_REQUIRED, Event, Given, LeadsTo, Options};

pub(super) const DB: &str = "(default)";
pub(super) const CREATE: &str = "firestore.documents.create";
pub(super) const UPDATE: &str = "firestore.documents.update";
pub(super) const DUPLICATE: &str = "firestore.documents.duplicate";
pub(super) const DELETE: &str = "firestore.documents.delete";
pub(super) const SELECTED: &str = "firestore.documents.delete_selected";
pub(super) const MANY: &str = "firestore.documents.update_many";
/// The marker every value a test writes or reads holds, which nothing but a result may show.
const SECRET: &str = "zebra-value";

/// A string field as the REST API writes it.
pub(super) fn string(text: &str) -> Value {
    json!({ "stringValue": text })
}

/// A real project's connection whose database holds `users/alice` and `users/bob`.
pub(super) struct Project {
    pub(super) rig: Rig,
    pub(super) source: Source,
    pub(super) id: String,
}

pub(super) fn alice() -> Value {
    json!({
        "name": string("Alice zebra-value"),
        "age": {"integerValue": "40"},
        "a.b": string("dotted"),
        "address": {"mapValue": {"fields": {
            "city": string("Colombo"), "zip": string("00100"),
        }}},
    })
}

pub(super) fn bob() -> Value {
    json!({"name": string("Bob"), "nick": string("Bobby")})
}

pub(super) fn project_on(source: Source) -> Project {
    let rig = rig_with(&source);
    project_of(rig, source)
}

fn project_of(rig: Rig, source: Source) -> Project {
    let id = rig.real();
    let mut documents = Documents::new();
    documents.put(DB, "users/alice", alice());
    documents.put(DB, "users/bob", bob());
    rig.firestore.state.lock().unwrap().documents = Some(documents);
    Project { rig, source, id }
}

pub(super) fn project() -> Project {
    project_on(new_source())
}

impl Project {
    /// `more` with the connection and the database.
    pub(super) fn params(&self, more: &Value) -> Value {
        let mut params = json!({"connection": self.id, "database": DB});
        for (name, value) in more.as_object().unwrap() {
            params[name] = value.clone();
        }
        params
    }

    /// Runs `id` to its end with `confirm`, the clock going on whenever everything waits for it.
    pub(super) fn change(&self, id: &str, more: &Value, confirm: Option<&str>) -> Streamed {
        self.confirming(id, more, &Vec::from_iter(confirm))
    }

    /// As [`Project::change`], with every text of `confirm`.
    pub(super) fn confirming(&self, id: &str, more: &Value, confirm: &[&str]) -> Streamed {
        self.invoked(id, &self.params(more), confirm, |_| false)
    }

    /// As [`Project::change`], cancelled as soon as `cancels` says so.
    fn invoked(
        &self,
        id: &str,
        params: &Value,
        confirm: &[&str],
        cancels: impl Fn(&Rig) -> bool,
    ) -> Streamed {
        let texts: Vec<String> = confirm.iter().map(|text| (*text).to_owned()).collect();
        let mut invocation = self.rig.writer().invoke_confirming(id, params, texts);
        let mut partials = Vec::new();
        for _ in 0..1_000 {
            self.rig.spawner.run_until_stalled();
            if cancels(&self.rig) {
                invocation.cancel();
                self.rig.spawner.run_until_stalled();
            }
            let mut moved = false;
            while let Some(event) = invocation.try_next() {
                moved = true;
                let outcome = match event {
                    Event::PartialResult(value) => {
                        partials.push(value);
                        continue;
                    }
                    Event::Finished(value) => Ok(value),
                    Event::Failed(error) => Err(error),
                    Event::Cancelled => Err(Error::new(Category::Cancelled, crate::CANCELLED)),
                    Event::Started | Event::Progress(_) => continue,
                };
                return Streamed { partials, outcome };
            }
            if !moved && let Some(wait) = self.rig.clock.nearest_sleeper() {
                self.rig.clock.advance(wait);
            }
        }
        panic!("{id} never ended");
    }

    pub(super) fn documents<T>(&self, work: impl FnOnce(&mut Documents) -> T) -> T {
        work(
            self.rig
                .firestore
                .state
                .lock()
                .unwrap()
                .documents
                .as_mut()
                .unwrap(),
        )
    }

    pub(super) fn fields(&self, path: &str) -> Option<Value> {
        self.documents(|documents| documents.fields(DB, path).cloned())
    }

    pub(super) fn time(&self, path: &str) -> String {
        self.documents(|documents| documents.update_time(DB, path).unwrap())
    }

    /// The next commits end as `fates` say, in their order.
    pub(super) fn fate(&self, fates: impl IntoIterator<Item = Fate>) {
        let mut state = self.rig.firestore.state.lock().unwrap();
        state.commits.extend(fates);
    }

    /// Requests to `place` get no answer.
    fn unreachable(&self, place: &str) {
        let mut state = self.rig.firestore.state.lock().unwrap();
        state.replies.insert(place.to_owned(), Reply::Refused);
    }

    /// The bodies of the commits sent since the start.
    pub(super) fn commits(&self) -> Vec<Value> {
        self.rig
            .firestore
            .sent()
            .into_iter()
            .filter(|sent| sent.place.ends_with(":commit"))
            .map(|sent| serde_json::from_str(&sent.body).unwrap())
            .collect()
    }

    /// The whole of what was sent.
    pub(super) fn requests(&self) -> usize {
        self.rig.firestore.data_sent().len()
    }

    /// The entries of the activity log, the newest first.
    pub(super) fn log(&self) -> Vec<Value> {
        let listed = self.rig.ok("activity.list", &json!({}));
        listed["entries"].as_array().unwrap().clone()
    }

    pub(super) fn production(&self) {
        self.update(&json!({"environment": "production"}));
    }

    /// Changes the connection's settings, confirmed with its name.
    pub(super) fn update(&self, settings: &Value) {
        let listed = self.rig.ok("connections.list", &json!({}));
        let name = listed["connections"][0]["name"].as_str().unwrap();
        let mut params = json!({"connection": self.id});
        for (key, value) in settings.as_object().unwrap() {
            params[key] = value.clone();
        }
        let options = Options {
            confirm: Some(name.to_owned()),
        };
        self.rig.stream("connections.update", &params, options).ok();
    }

    /// Runs `id` with `meanwhile` happening while it waits to read its documents again.
    pub(super) fn interrupted(
        &self,
        id: &str,
        more: &Value,
        meanwhile: impl FnOnce(&Self),
    ) -> Result<Value, Error> {
        let read = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
        self.rig.firestore.answer(&read, 503, "{}");
        let mut invocation = self.rig.writer().invoke(id, &self.params(more));
        self.rig.spawner.run_until_stalled();
        meanwhile(self);
        let mut state = self.rig.firestore.state.lock().unwrap();
        state.replies.remove(&read).unwrap();
        drop(state);
        for _ in 0..100 {
            if let Some(wait) = self.rig.clock.nearest_sleeper() {
                self.rig.clock.advance(wait);
            }
            self.rig.spawner.run_until_stalled();
            if let Some(ended) = block_on(invocation.outcome()) {
                return ended;
            }
        }
        panic!("{id} never ended")
    }

    /// The parameters of an edit of `path` in its version now.
    pub(super) fn edit(&self, path: &str, fields: &Value, mask: &[&str]) -> Value {
        json!({
            "path": path, "update_time": self.time(path), "fields": fields, "updateMask": mask,
        })
    }

    /// `paths` as a call names them, in their versions now.
    pub(super) fn named(&self, paths: &[&str]) -> Value {
        paths
            .iter()
            .map(|path| json!({"path": path, "update_time": self.time(path)}))
            .collect()
    }
}

/// The names of the list fact `name`.
pub(super) fn listed(error: &Error, name: &str) -> Vec<String> {
    let value = error.fact(name).unwrap();
    value
        .as_list()
        .unwrap()
        .iter()
        .map(|item| match item {
            firecraft_model::FactItem::Static(text) => text.as_str().to_owned(),
            firecraft_model::FactItem::Unsigned(number) => number.to_string(),
        })
        .collect()
}

pub(super) fn is(done: &Streamed, code: &str) {
    assert_eq!(done.error().code().as_str(), code, "{:?}", done.outcome);
}

pub(super) fn asks(done: &Streamed) {
    assert_eq!(
        done.error().code(),
        CONFIRMATION_REQUIRED,
        "{:?}",
        done.outcome
    );
}

// ----- create ----------------------------------------------------------------------------------

#[test]
fn a_document_is_created_under_a_given_or_a_generated_id_and_logged() {
    covers!("FS-080", "FS-141", "JOB-120", "SEC-055");
    let project = project();
    let done = project.change(
        CREATE,
        &json!({"collection": "users", "id": "carol", "fields": {"name": SECRET, "n": 1}}),
        None,
    );
    let change = done.ok();
    assert_eq!(change["documents"][0]["path"], "users/carol");
    assert_eq!(
        change["documents"][0]["update_time"],
        project.time("users/carol")
    );
    assert_eq!(
        (
            &change["changed"],
            &change["undoable"],
            &change["outcome_logged"]
        ),
        (&json!(1), &json!(true), &json!(true))
    );
    assert_eq!(
        project.fields("users/carol").unwrap(),
        json!({"name": string(SECRET), "n": {"integerValue": "1"}})
    );
    assert_eq!(
        project.commits()[0]["writes"][0]["currentDocument"],
        json!({"exists": false})
    );
    let entry = &project.log()[0];
    assert_eq!(entry["entry"], change["entry"]);
    assert_eq!(entry["command"], CREATE);
    assert_eq!(entry["effect"], "write");
    assert_eq!(entry["outcome"], "succeeded");
    assert_eq!(entry["targets"], json!(["users/carol"]));
    assert_eq!(
        entry["counts"],
        json!({"changed": 1, "failed": 0, "skipped": 0})
    );
    let paths = &project.rig.meter()["connections"][0]["resources"][0]["paths"];
    assert!(paths.to_string().contains("\"writes\":1"), "{paths}");

    // Without an ID one of 20 characters is generated.
    let done = project.change(CREATE, &json!({"collection": "users"}), None);
    let path = done.ok()["documents"][0]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(path.strip_prefix("users/").unwrap().len(), 20);
    assert_eq!(project.fields(&path), Some(json!({})));
}

#[test]
fn a_create_never_writes_over_a_document() {
    covers!(C: "FS-080", "SEC-056");
    let project = project();
    let done = project.change(
        CREATE,
        &json!({"collection": "users", "id": "alice", "fields": {"name": "other"}}),
        None,
    );
    is(&done, "firestore.document_exists");
    assert_eq!(done.error().category(), Category::Conflict);
    assert_eq!(done.partials[0]["versions"][0]["before"], Value::Null);
    assert!(done.partials[0]["versions"][0]["now"].is_object());
    assert_eq!(project.fields("users/alice"), Some(alice()));
    let entry = &project.log()[0];
    assert_eq!(entry["outcome"], "failed");
    assert_eq!(entry["code"], "firestore.document_exists");
    assert_eq!(entry["not_undoable"], "not_applied");
}

#[test]
fn a_document_that_breaks_a_rule_is_refused_with_its_field_and_nothing_is_sent() {
    covers!("FS-093", "FS-080");
    let project = project();
    let done = project.change(
        CREATE,
        &json!({"collection": "users", "id": "x", "fields": {"__no__": SECRET}}),
        None,
    );
    is(&done, "firestore.write_invalid");
    assert!(
        done.partials[0]["violations"][0]["field"]
            .as_str()
            .unwrap()
            .contains("__no__")
    );
    for id in ["", "a/b", ".", ".."] {
        let done = project.change(CREATE, &json!({"collection": "users", "id": id}), None);
        is(&done, "firestore.write_invalid");
    }
    assert_eq!(project.requests(), 0);
    assert!(project.log().is_empty());
}

// ----- update ----------------------------------------------------------------------------------

#[test]
fn an_edit_sends_the_fields_that_changed_and_keeps_every_other() {
    covers!(C: "FS-087", "FS-088", "SEC-056");
    let project = project();
    let time = project.time("users/alice");
    let done = project.change(
        UPDATE,
        &project.edit(
            "users/alice",
            // The age is named and is as it was: it is not sent.
            &json!({"address": {"city": "Kandy"}, "a.b": "new", "age": 40}),
            &["address.city", "`a.b`", "age"],
        ),
        None,
    );
    let change = done.ok();
    let mut after = alice();
    after["address"]["mapValue"]["fields"]["city"] = string("Kandy");
    after["a.b"] = string("new");
    assert_eq!(project.fields("users/alice"), Some(after));
    let commits = project.commits();
    assert_eq!(commits.len(), 1);
    let write = &commits[0]["writes"][0];
    assert_eq!(write["currentDocument"], json!({"updateTime": time}));
    assert_eq!(
        write["updateMask"]["fieldPaths"],
        json!(["address.city", "`a.b`"])
    );
    assert!(!write.to_string().contains("00100"), "only what changed");
    assert_eq!(
        change["documents"][0]["update_time"],
        project.time("users/alice")
    );
    assert_eq!(project.log()[0]["effect"], "write");
}

#[test]
fn an_edit_of_a_document_that_changed_is_refused_with_both_versions() {
    covers!(C: "FS-088", "SEC-056");
    // Seen when the version is read before anything is sent: neither a commit nor an entry.
    let edited = project();
    let params = edited.edit("users/alice", &json!({"age": 41}), &["age"]);
    edited.documents(|documents| documents.change(DB, "users/alice", bob()));
    let done = edited.change(UPDATE, &params, None);
    is(&done, "firestore.document_changed");
    assert_eq!(
        done.partials[0]["versions"][0]["now"]["data"]["nick"],
        "Bobby"
    );
    assert!(edited.commits().is_empty());
    assert!(edited.log().is_empty());

    // Changed after it was read: the service refuses the commit, and both versions come.
    let raced = project();
    raced.fate([Fate::After(Box::new(|documents| {
        documents.change(DB, "users/alice", bob());
    }))]);
    let params = raced.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = raced.change(UPDATE, &params, None);
    is(&done, "firestore.document_changed");
    let versions = &done.partials[0]["versions"][0];
    assert_eq!(versions["before"]["data"]["age"], 40);
    assert_eq!(versions["now"]["data"]["nick"], "Bobby");
    assert_eq!(done.partials[0]["gone_at"], Value::Null);
    assert_eq!(raced.fields("users/alice"), Some(bob()));
    assert_eq!(raced.commits().len(), 1, "a refused edit is not sent again");
    assert_eq!(raced.log()[0]["outcome"], "failed");

    // Deleted after it was read: it is not created again.
    let gone = project();
    gone.fate([Fate::After(Box::new(|documents| {
        documents.remove(DB, "users/alice");
    }))]);
    let params = gone.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = gone.change(UPDATE, &params, None);
    is(&done, "firestore.document_changed");
    assert_eq!(done.partials[0]["versions"][0]["now"], Value::Null);
    assert!(done.partials[0]["gone_at"].is_string());
    assert_eq!(gone.fields("users/alice"), None);
}

#[test]
fn the_version_the_caller_holds_is_the_one_edited_and_no_other() {
    covers!(C: "FS-088");
    let project = project();
    let loaded = project.rig.ok(
        "firestore.documents.get",
        &project.params(&json!({"path": "users/alice"})),
    )["document"]
        .clone();
    project.rig.firestore.forget_sent();
    let mut params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    params["loaded"] = loaded.clone();
    project.change(UPDATE, &params, None).ok();
    assert_eq!(
        project.requests(),
        1,
        "the commit alone: nothing is read again"
    );
    // The version held is not that of the time given.
    params["update_time"] = json!(project.time("users/alice"));
    is(
        &project.change(UPDATE, &params, None),
        "firestore.write_invalid",
    );
    assert_eq!(project.requests(), 1);
}

#[test]
fn an_edit_that_replaces_or_removes_asks_and_one_that_only_sets_does_not() {
    covers!("ARC-032", "SEC-052", "FS-084");
    let project = project();
    let mut whole = project.edit("users/alice", &json!({"name": "New"}), &[]);
    whole.as_object_mut().unwrap().remove("updateMask");
    let removal = project.edit("users/alice", &json!({}), &["age"]);
    let mut pasted = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    pasted["valuesFrom"] = json!("pasted");
    let mut file = pasted.clone();
    file["valuesFrom"] = json!("file");
    // The parameters do not say that a map loses a field: the document read does.
    let narrowed = project.edit(
        "users/alice",
        &json!({"address": {"city": "Galle"}}),
        &["address"],
    );
    for params in [&whole, &removal, &pasted, &file, &narrowed] {
        for confirm in [None, Some("users/bob"), Some("alice")] {
            let done = project.change(UPDATE, params, confirm);
            asks(&done);
            assert_eq!(listed(done.error(), "confirm_with"), ["item_path"]);
        }
    }
    assert!(project.commits().is_empty(), "nothing leaves unconfirmed");
    assert!(project.log().is_empty());
    let done = project.change(UPDATE, &removal, Some("users/alice"));
    assert_eq!(done.ok()["confirmed"], json!(["item"]));
    assert_eq!(project.log()[0]["effect"], "destructive");
    assert_eq!(project.fields("users/alice").unwrap()["age"], Value::Null);

    // The whole document is replaced only without a mask, and still only in the version loaded.
    whole["update_time"] = json!(project.time("users/alice"));
    project.change(UPDATE, &whole, Some("users/alice")).ok();
    assert_eq!(
        project.fields("users/alice"),
        Some(json!({"name": string("New")}))
    );
    let sent = project.commits();
    let write = &sent.last().unwrap()["writes"][0];
    assert_eq!(write["updateMask"], Value::Null);
    assert!(write["currentDocument"]["updateTime"].is_string());
}

#[test]
fn an_edit_that_says_nothing_or_says_it_unclearly_is_refused() {
    covers!("FS-084", "FS-093");
    let project = project();
    for (fields, mask, rule) in [
        (json!({"age": 40}), &["age"][..], "nothing_changed"),
        (json!({}), &[], "mask_empty"),
        (
            json!({"address": {}}),
            &["address", "address.city"],
            "mask_overlaps",
        ),
        (
            json!({"age": 1, "name": "x"}),
            &["age"],
            "field_outside_mask",
        ),
        (json!({"name": {"x": 1}}), &["name.x"], "parent_not_a_map"),
    ] {
        let done = project.change(UPDATE, &project.edit("users/alice", &fields, mask), None);
        is(&done, "firestore.write_invalid");
        assert_eq!(
            done.error().fact("rule").and_then(|rule| rule.as_text()),
            Some(rule)
        );
    }
    assert!(project.commits().is_empty());
}

#[test]
fn a_value_that_is_not_edited_is_never_changed_and_may_go_with_its_field() {
    covers!("FS-094");
    let project = project();
    let vector = json!({"mapValue": {"fields": {
        "__type__": string("__vector__"),
        "value": {"arrayValue": {"values": [{"doubleValue": 1.5}]}},
    }}});
    project.documents(|documents| {
        documents.put(
            DB,
            "users/v",
            json!({"v": vector, "n": {"integerValue": "1"}}),
        );
    });
    let done = project.change(
        UPDATE,
        &project.edit("users/v", &json!({"v": 1}), &["v"]),
        Some("users/v"),
    );
    is(&done, "firestore.write_invalid");
    // Another field of the same document is edited, and the vector stays as it was.
    project
        .change(
            UPDATE,
            &project.edit("users/v", &json!({"n": 2}), &["n"]),
            None,
        )
        .ok();
    assert_eq!(project.fields("users/v").unwrap()["v"], vector);
    // A copy holds it too.
    let done = project.change(DUPLICATE, &json!({"path": "users/v", "id": "w"}), None);
    done.ok();
    assert_eq!(project.fields("users/w").unwrap()["v"], vector);
    project
        .change(
            UPDATE,
            &project.edit("users/v", &json!({}), &["v"]),
            Some("users/v"),
        )
        .ok();
    assert_eq!(project.fields("users/v").unwrap()["v"], Value::Null);
}

// ----- duplicate and delete --------------------------------------------------------------------

#[test]
fn a_copy_has_the_fields_and_says_whether_subcollections_were_left() {
    covers!(C: "FS-090");
    let project = project();
    project.documents(|documents| documents.put(DB, "users/alice/pets/rex", json!({})));
    let done = project.change(
        DUPLICATE,
        &json!({"path": "users/alice", "id": "copy"}),
        None,
    );
    assert_eq!(done.ok()["subcollections_not_copied"], true);
    assert_eq!(project.fields("users/copy"), Some(alice()));
    let done = project.change(DUPLICATE, &json!({"path": "users/bob"}), None);
    assert_eq!(done.ok()["subcollections_not_copied"], false);
    // Never over a document, and not of one that is gone.
    let done = project.change(
        DUPLICATE,
        &json!({"path": "users/bob", "id": "alice"}),
        None,
    );
    is(&done, "firestore.document_exists");
    assert_eq!(project.fields("users/alice"), Some(alice()));
    let done = project.change(DUPLICATE, &json!({"path": "users/nobody"}), None);
    is(&done, "firestore.document_not_found");
}

#[test]
fn a_deletion_names_its_document_and_says_what_stays() {
    covers!(C: "FS-091");
    let project = project();
    project.documents(|documents| documents.put(DB, "users/alice/pets/rex", json!({})));
    let params = json!({"path": "users/alice", "update_time": project.time("users/alice")});
    let done = project.change(DELETE, &params, None);
    asks(&done);
    assert_eq!(
        done.error().fact("subcollections_stay"),
        Some(firecraft_model::FactValue::Flag(true))
    );
    assert_eq!(project.fields("users/alice"), Some(alice()));
    let done = project.change(DELETE, &params, Some("users/alice"));
    assert_eq!(done.ok()["subcollections_stay"], true);
    assert_eq!(
        done.ok()["change"]["documents"][0]["update_time"],
        Value::Null
    );
    // Every version of it that was written until then is gone.
    let gone = &done.ok()["change"]["documents"][0]["gone_at"];
    assert!(gone.as_str().unwrap() > params["update_time"].as_str().unwrap());
    assert_eq!(project.fields("users/alice"), None);
    assert!(project.fields("users/alice/pets/rex").is_some());
    let paths = &project.rig.meter()["connections"][0]["resources"][0]["paths"];
    assert!(paths.to_string().contains("\"deletes\":1"), "{paths}");
    // Again: it is gone, and that is said.
    let done = project.change(DELETE, &params, Some("users/alice"));
    is(&done, "firestore.document_deleted");
}

#[test]
fn a_document_that_changed_is_not_deleted() {
    covers!(C: "FS-091", "SEC-056");
    let project = project();
    project.fate([Fate::After(Box::new(|documents| {
        documents.change(DB, "users/alice", bob());
    }))]);
    let params = json!({"path": "users/alice", "update_time": project.time("users/alice")});
    let done = project.change(DELETE, &params, Some("users/alice"));
    is(&done, "firestore.document_changed");
    assert_eq!(
        done.partials[0]["versions"][0]["now"]["data"]["nick"],
        "Bobby"
    );
    assert_eq!(project.fields("users/alice"), Some(bob()));
}

#[test]
fn selected_documents_are_deleted_together_or_not_at_all() {
    covers!(C: "FS-216", "JOB-261");
    let project = project();
    let params = json!({"documents": project.named(&["users/alice", "users/bob"])});
    let done = project.change(SELECTED, &params, None);
    asks(&done);
    assert_eq!(listed(done.error(), "confirm"), ["2"]);
    // One of them changes on the way: both stay.
    project.fate([Fate::After(Box::new(|documents| {
        documents.change(DB, "users/bob", json!({"name": string("Robert")}));
    }))]);
    let done = project.change(SELECTED, &params, Some("2"));
    is(&done, "firestore.document_changed");
    assert_eq!(done.partials[0]["versions"].as_array().unwrap().len(), 1);
    assert!(project.fields("users/alice").is_some());
    let params = json!({"documents": project.named(&["users/alice", "users/bob"])});
    let done = project.change(SELECTED, &params, Some("2"));
    assert_eq!(done.ok()["changed"], 2);
    assert_eq!(project.fields("users/alice"), None);
    assert_eq!(project.fields("users/bob"), None);
    assert_eq!(
        project.commits().last().unwrap()["writes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_call_names_each_document_once_and_at_most_500() {
    covers!("JOB-261");
    let project = project();
    let twice = json!({"documents": project.named(&["users/bob", "users/bob"])});
    is(
        &project.change(SELECTED, &twice, Some("2")),
        "firestore.write_invalid",
    );
    let time = project.time("users/bob");
    let documents: Vec<Value> = (0..501)
        .map(|n| json!({"path": format!("users/u{n}"), "update_time": time}))
        .collect();
    for id in [SELECTED, MANY] {
        let mut params = json!({"documents": documents});
        if id == MANY {
            params["change"] = json!({"remove": {"field": "nick"}});
        }
        is(
            &project.change(id, &params, Some("501")),
            "command.too_many_items",
        );
        params["documents"] = json!([]);
        is(
            &project.change(id, &params, None),
            "firestore.write_invalid",
        );
    }
    assert_eq!(project.requests(), 0);
}

// ----- several documents -----------------------------------------------------------------------

#[test]
fn a_field_is_added_renamed_or_removed_where_that_applies() {
    covers!(C: "FS-218");
    let project = project();
    let many = |change: Value, confirm: Option<&str>| {
        let params = json!({
            "documents": project.named(&["users/alice", "users/bob"]), "change": change,
        });
        project.change(MANY, &params, confirm)
    };
    // Bob has the field, and keeps his.
    let done = many(json!({"add": {"field": "nick", "value": "Al"}}), None);
    assert_eq!(
        (&done.ok()["changed"], &done.ok()["skipped"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(project.fields("users/bob"), Some(bob()));
    assert_eq!(project.log()[0]["effect"], "write");
    assert_eq!(project.log()[0]["counts"]["skipped"], 1);
    // Both have it, one lacks the other.
    let rename = json!({"rename": {"field": "age", "to": "years"}});
    asks(&many(rename.clone(), None));
    let done = many(rename, Some("users/alice"));
    assert_eq!(done.ok()["changed"], 1);
    let after = project.fields("users/alice").unwrap();
    assert_eq!(
        (&after["age"], &after["years"]),
        (&Value::Null, &json!({"integerValue": "40"}))
    );
    let removal = json!({"remove": {"field": "nick"}});
    let done = many(removal.clone(), None);
    asks(&done);
    assert_eq!(listed(done.error(), "confirm"), ["2"]);
    assert_eq!(many(removal.clone(), Some("2")).ok()["changed"], 2);
    // Nothing left to remove: nothing is sent, nothing is logged.
    let (commits, entries) = (project.commits().len(), project.log().len());
    let done = many(removal, None);
    assert_eq!(
        (&done.ok()["changed"], &done.ok()["entry"]),
        (&json!(0), &Value::Null)
    );
    assert_eq!(
        (project.commits().len(), project.log().len()),
        (commits, entries)
    );
}

/// The documents `paths` in the versions there are, each with `changes` of its own.
fn changing(project: &Project, all: &[(&str, Value)]) -> Vec<Value> {
    let paths: Vec<&str> = all.iter().map(|(path, _)| *path).collect();
    let mut named = project.named(&paths);
    let documents = named.as_array_mut().unwrap();
    for (document, (_, changes)) in documents.iter_mut().zip(all) {
        document["changes"] = changes.clone();
    }
    std::mem::take(documents)
}

#[test]
fn a_document_takes_several_changes_in_one_write_or_none_of_them() {
    covers!(C: "FS-218", "JOB-261");
    let project = project();
    let documents = changing(
        &project,
        &[
            (
                "users/alice",
                json!([
                    {"add": {"field": "tag", "value": 1}},
                    {"add": {"field": "address.street", "value": "Galle Road"}},
                    {"rename": {"field": "age", "to": "years"}},
                    {"remove": {"field": "name"}},
                ]),
            ),
            // It has the name already, so the tag is not added to it either.
            (
                "users/bob",
                json!([
                    {"add": {"field": "tag", "value": 1}},
                    {"add": {"field": "nick", "value": "B"}},
                ]),
            ),
        ],
    );
    let params = json!({"documents": documents});
    let done = project.change(MANY, &params, None);
    asks(&done);
    let before = project.fields("users/alice").unwrap();
    let done = project.change(MANY, &params, Some("users/alice"));
    assert_eq!(
        (&done.ok()["changed"], &done.ok()["skipped"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(project.fields("users/bob"), Some(bob()));
    let after = project.fields("users/alice").unwrap();
    assert_eq!(after["tag"], json!({"integerValue": "1"}));
    assert_eq!(after["years"], before["age"]);
    assert_eq!(
        (&after["age"], &after["name"]),
        (&Value::Null, &Value::Null)
    );
    // What stands beside the new field in its map is as it was.
    let address = |fields: &Value| fields["address"]["mapValue"]["fields"]["city"].clone();
    assert_eq!(address(&after), address(&before));
    // All of it is one write of one commit, whose mask names each field.
    let commit = project.commits().pop().unwrap();
    assert_eq!(commit["writes"].as_array().unwrap().len(), 1);
    let mask = &commit["writes"][0]["updateMask"]["fieldPaths"];
    let mut mask: Vec<&str> = mask
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    mask.sort_unstable();
    assert_eq!(mask, ["address.street", "age", "name", "tag", "years"]);
    project.undo(project.newest(), Some("users/alice")).ok();
    assert_eq!(project.fields("users/alice"), Some(before));
}

#[test]
fn several_changes_that_contradict_each_other_are_refused() {
    covers!(C: "FS-218");
    let project = project();
    let add = |field: &str| json!({"add": {"field": field, "value": 1, "overwrite": true}});
    let mut both = changing(&project, &[("users/alice", json!([add("tag")]))]);
    both[0]["change"] = add("other");
    for (documents, rule) in [
        (
            changing(&project, &[("users/alice", json!([]))]),
            "no_change",
        ),
        (
            changing(
                &project,
                &[("users/alice", json!([add("address"), add("address.zip")]))],
            ),
            "mask_overlaps",
        ),
        (
            changing(
                &project,
                &[(
                    "users/alice",
                    json!([add("age"), {"remove": {"field": "age"}}]),
                )],
            ),
            "mask_overlaps",
        ),
        (both, "change_and_changes"),
    ] {
        let done = project.change(MANY, &json!({"documents": documents}), None);
        is(&done, "firestore.write_invalid");
        let rule_said = done.error().fact("rule").and_then(|rule| rule.as_text());
        assert_eq!(rule_said, Some(rule));
    }
    assert!(project.commits().is_empty());
}

#[test]
fn values_pasted_into_several_documents_destroy_only_where_they_replace_one() {
    covers!(C: "UX-206", "FS-218");
    let project = project();
    project.production();
    let paste = |field: &str, overwrite: bool| {
        let one = |value: i64| {
            json!([
                {"add": {"field": field, "value": value, "overwrite": overwrite}},
                {"add": {"field": "tag", "value": value}},
            ])
        };
        let documents = changing(&project, &[("users/alice", one(1)), ("users/bob", one(2))]);
        json!({"documents": documents, "valuesFrom": "pasted"})
    };
    let over = paste("age", true);
    let done = project.change(MANY, &over, None);
    asks(&done);
    assert_eq!(listed(done.error(), "confirm_with"), ["project_id"]);
    assert!(project.commits().is_empty());
    project.change(MANY, &over, Some("demo-project")).ok();
    assert_eq!(project.log()[0]["effect"], "destructive");
    assert_eq!(project.commits().len(), 1);
    // Where no document has the fields, nothing is lost.
    let mut fresh = paste("fresh", false);
    for one in fresh["documents"].as_array_mut().unwrap() {
        one["changes"].as_array_mut().unwrap().pop();
    }
    project.change(MANY, &fresh, None).ok();
    assert_eq!(project.log()[0]["effect"], "write");
}

#[test]
fn every_document_of_a_change_is_in_the_version_loaded_or_none_changes() {
    covers!(C: "FS-218", "SEC-056");
    let project = project();
    project.fate([Fate::After(Box::new(|documents| {
        documents.change(DB, "users/bob", json!({}));
    }))]);
    let params = json!({
        "documents": project.named(&["users/alice", "users/bob"]),
        "change": {"add": {"field": "tag", "value": 1}},
    });
    let done = project.change(MANY, &params, None);
    is(&done, "firestore.document_changed");
    assert_eq!(project.fields("users/alice"), Some(alice()));
}

// ----- the policy ------------------------------------------------------------------------------

/// Each command with parameters that would succeed, and its confirmation.
pub(super) fn each(project: &Project) -> Vec<(&'static str, Value, Option<&'static str>)> {
    let alice = project.time("users/alice");
    let both = project.named(&["users/alice", "users/bob"]);
    vec![
        (CREATE, json!({"collection": "users", "id": "new"}), None),
        (
            UPDATE,
            project.edit("users/alice", &json!({"age": 41}), &["age"]),
            None,
        ),
        (DUPLICATE, json!({"path": "users/alice", "id": "new"}), None),
        (
            DELETE,
            json!({"path": "users/alice", "update_time": alice}),
            Some("users/alice"),
        ),
        (SELECTED, json!({"documents": both}), Some("2")),
        (
            MANY,
            json!({"documents": both, "change": {"add": {"field": "tag", "value": 1}}}),
            None,
        ),
    ]
}

#[test]
fn nothing_is_changed_through_a_read_only_connection_or_in_a_marked_database() {
    covers!("SEC-055");
    for marked in [false, true] {
        let project = project();
        if marked {
            let marks = json!({
                "connection": project.id, "kind": "firestore_database", "name": DB,
                "read_only": true,
            });
            let writer = project.rig.writer();
            let id = "connections.read_only_marks.set";
            project.rig.run_with(&writer, id, &marks).unwrap();
        } else {
            project.update(&json!({"read_only": true}));
        }
        project.rig.firestore.forget_sent();
        for (id, params, confirm) in each(&project) {
            let done = project.change(id, &params, confirm);
            assert_eq!(done.error().category(), Category::Permission, "{id}");
        }
        assert_eq!(project.requests(), 0);
        assert!(project.log().is_empty());

        // And before this process has read the connections.
        let (id, params, confirm) = each(&project).swap_remove(3);
        let params = project.params(&params);
        let Project { rig, source, .. } = project;
        drop(rig);
        let again = rig_with(&source);
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        let done = again.stream(id, &params, options);
        assert_eq!(
            done.error().category(),
            Category::Permission,
            "{:?}",
            done.outcome
        );
        assert!(again.firestore.data_sent().is_empty());
    }
}

#[test]
fn a_connection_changed_while_a_change_reads_stops_it() {
    covers!("SEC-055");
    let project = project();
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let ended = project.interrupted(UPDATE, &params, |project| {
        project.update(&json!({"read_only": true}));
    });
    assert_eq!(code(ended), "safety.read_only");

    // Its principal is another by now: the confirmation and the entry would name the wrong one.
    let project = self::project();
    let ended = project.interrupted(UPDATE, &params, |project| {
        let local = project.rig.engine.local();
        block_on(async {
            let mut slot = local.hold(StoreNeed::Open).await.unwrap();
            let (_, _, book) = slot.connections().unwrap();
            let id = RecordId::parse(&project.id).unwrap();
            let held = book.entries.get_mut(&id).unwrap();
            held.record.principal = Some(String::from("someone@example.com"));
        });
    });
    assert_eq!(code(ended), "connections.changed_meanwhile");
    // Without a change of the connection the edit is made.
    assert!(project.commits().is_empty());
    assert!(project.log().is_empty());
    project.interrupted(UPDATE, &params, |_| {}).unwrap();
}

/// The record of the connection of `project`.
fn record(project: &Project) -> ConnectionRecord {
    let local = project.rig.engine.local();
    let record = block_on(async {
        let mut slot = local.hold(StoreNeed::Open).await.unwrap();
        let (_, _, book) = slot.connections().unwrap();
        let id = RecordId::parse(&project.id).unwrap();
        book.entries.get(&id).unwrap().record.clone()
    });
    record.unwrap()
}

/// Where the connection of `project` leads now, by its record and as the interface knows it.
fn leads(project: &Project) -> LeadsTo {
    let record = record(project);
    let invoker = project.rig.invoker();
    let mut listing = invoker.call::<List>(ListParams::default());
    project.rig.spawner.run_until_stalled();
    let listed = block_on(listing.outcome()).unwrap().unwrap();
    let mut views = listed.connections.iter();
    let view = views.find(|view| view.id == project.id).unwrap();
    assert!(LeadsTo::of(view) == LeadsTo::of_record(&record));
    LeadsTo::of(view)
}

/// Every command that changes documents, each with parameters that are fine, and the undo of a
/// change that is made for it.
fn every_change(project: &Project) -> Vec<(&'static str, Value, Option<&'static str>)> {
    let edit = project.edit("users/bob", &json!({"age": 42}), &["age"]);
    project.change(UPDATE, &edit, None).ok();
    let entry = json!({"entry": project.newest()});
    let mut all = each(project);
    all.push((UNDO, entry, Some("users/bob")));
    all
}

/// The interface sends one of them, prepared for `place`.
fn sends(
    project: &Project,
    (id, params, confirm): &(&'static str, Value, Option<&'static str>),
    place: Option<&LeadsTo>,
) -> Result<Value, Error> {
    let texts: Vec<String> = confirm.iter().map(|text| (*text).to_owned()).collect();
    let given = Given::from(texts);
    let given = match place {
        Some(place) => given.prepared_for(place.clone()),
        None => given,
    };
    project.rig.firestore.forget_sent();
    let invoker = project.rig.invoker();
    let mut running = invoker.invoke_confirming(id, &project.params(params), given);
    project.rig.spawner.run_until_stalled();
    block_on(running.outcome()).unwrap()
}

/// A command that writes and is not in [`every_change`] fails here, and so does one that the
/// interface can call without saying where it read what it changes.
#[test]
fn the_interface_changes_nothing_without_saying_where_it_was_prepared_for() {
    covers!("LOC-041");
    let project = project();
    let all = every_change(&project);
    let mut named: Vec<&str> = all.iter().map(|(id, ..)| *id).collect();
    named.sort_unstable();
    let specs = project.rig.engine.registry().specs();
    let writes = specs.filter(|spec| spec.meta().effect >= firecraft_model::Effect::Write);
    let writes = writes.map(|spec| spec.id().as_str());
    let writes: Vec<&str> = writes
        .filter(|id| !crate::commands::TEST_ONLY.contains(id))
        .collect();
    assert_eq!(named, writes);

    let logged = project.log().len();
    for one in &all {
        let refused = sends(&project, one, None);
        assert_eq!(code(refused), "safety.place_unstated", "{}", one.0);
        assert_eq!(project.requests(), 0, "{}", one.0);
    }
    assert_eq!(project.log().len(), logged);
    // Said, each of them is made.
    for at in 0..all.len() {
        let project = self::project();
        let one = every_change(&project).swap_remove(at);
        sends(&project, &one, Some(&leads(&project))).unwrap();
        assert_eq!(project.log().len(), logged.saturating_add(1), "{}", one.0);
    }
}

/// What a command declares is not all there is to go by: a change that reaches the one way to the
/// server is judged there again.
#[test]
fn a_change_that_the_gate_let_through_is_refused_where_it_is_sent() {
    covers!("LOC-041");
    let record = record(&project());
    let other = LeadsTo::real("demo-other");
    for (states, there, wanted) in [
        (false, true, Some("safety.place_unstated")),
        (true, false, Some("connections.changed_meanwhile")),
        (true, true, None),
    ] {
        let place = if there {
            LeadsTo::of_record(&record)
        } else {
            other.clone()
        };
        let given = match states {
            true => Given::default().prepared_for(place),
            false => Given::default(),
        };
        let judged = judge_place(Caller::Interface, &given, &record);
        let judged = judged.err().map(|error| error.code().as_str());
        assert_eq!(judged, wanted);
    }
    assert!(judge_place(Caller::Cli, &Given::default(), &record).is_ok());
}

#[test]
fn what_was_read_of_one_project_changes_nothing_in_another() {
    covers!("LOC-041");
    let project = project();
    let was = leads(&project);
    let old = project.exported();
    let on_emulator = |address: &str| {
        let mut moved = old.clone();
        let connection = &mut moved["connections"][0];
        connection["method"] = json!("emulator");
        connection["environment"] = json!("local");
        connection["principal"] = Value::Null;
        connection["emulators"] = json!([{"service": "firestore", "address": address}]);
        moved
    };
    let emulator = on_emulator("http://127.0.0.1:8080");
    let another_emulator = on_emulator("http://127.0.0.1:8081");
    let mut of_another = another_emulator.clone();
    of_another["connections"][0]["projectId"] = json!("demo-other");
    let all = every_change(&project);
    let logged = project.log().len();
    let mut before = was;
    for file in [emulator, another_emulator, of_another] {
        project.import(&file, "replace");
        for one in &all {
            let ended = sends(&project, one, Some(&before));
            assert_eq!(code(ended), "connections.changed_meanwhile", "{}", one.0);
            let requests = project.requests();
            assert_eq!(requests, 0, "{}: nothing is read for it either", one.0);
        }
        let now = leads(&project);
        assert!(now != before);
        before = now;
    }
    assert_eq!(project.log().len(), logged);
    // Neither the project nor the address is in what is written down of it (SEC-041).
    let shown = format!("{:?}", Given::default().prepared_for(before));
    assert!(!shown.contains("demo") && !shown.contains("127"), "{shown}");

    // A read that says where it is to be made is made there or not at all.
    let project = self::project();
    let one = (
        "firestore.documents.get",
        json!({"path": "users/alice"}),
        None,
    );
    let ended = sends(&project, &one, Some(&LeadsTo::real("demo-other")));
    assert_eq!(code(ended), "connections.changed_meanwhile");
    assert_eq!(project.requests(), 0);
    sends(&project, &one, Some(&leads(&project))).unwrap();
    sends(&project, &one, None).unwrap();

    // The one it was prepared for takes it, whatever else of the connection changed.
    let project = self::project();
    let was = leads(&project);
    project.update(&json!({"name": "Renamed"}));
    let one = each(&project).swap_remove(1);
    sends(&project, &one, Some(&was)).unwrap();
}

#[test]
fn production_asks_for_the_item_the_project_or_the_count() {
    covers!("SEC-052");
    let project = project();
    project.production();
    for index in 0..6 {
        let (id, params, _) = each(&project).swap_remove(index);
        let done = project.change(id, &params, None);
        match id {
            DELETE => {
                asks(&done);
                assert_eq!(listed(done.error(), "confirm_with"), ["item_path"]);
            }
            SELECTED => {
                asks(&done);
                assert_eq!(listed(done.error(), "confirm_with"), ["project_id"]);
                // The count alone does not do here.
                asks(&project.change(id, &params, Some("2")));
                assert!(project.fields("users/alice").is_some());
            }
            CREATE => {
                done.ok();
                project.documents(|documents| documents.remove(DB, "users/new"));
            }
            _ => {}
        }
    }
    let params = json!({"documents": project.named(&["users/alice", "users/bob"])});
    let done = project.change(SELECTED, &params, Some("demo-project"));
    assert_eq!(done.ok()["confirmed"], json!(["project_id", "count"]));

    // A write of more than 25 documents asks for their count, and one of 25 does not.
    project.documents(|documents| {
        for n in 0..26 {
            documents.put(DB, &format!("many/d{n:02}"), json!({}));
        }
    });
    let paths: Vec<String> = (0..26).map(|n| format!("many/d{n:02}")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let add = |paths: &[&str], field: &str| {
        json!({
            "documents": project.named(paths), "change": {"add": {"field": field, "value": 1}},
        })
    };
    project.change(MANY, &add(&paths[..25], "a"), None).ok();
    let done = project.change(MANY, &add(&paths, "b"), None);
    asks(&done);
    assert_eq!(listed(done.error(), "confirm"), ["26"]);
    project.change(MANY, &add(&paths, "b"), Some("26")).ok();
}

// ----- answers that do not come ----------------------------------------------------------------

#[test]
fn a_change_whose_answer_was_lost_is_settled_by_reading() {
    covers!(C: "JOB-260", "FS-088");
    for index in 0..6 {
        let project = project();
        let (id, params, confirm) = each(&project).swap_remove(index);
        // The first attempt is applied, and what follows it is refused for its precondition.
        project.fate([Fate::Lost]);
        let done = project.change(id, &params, confirm);
        let output = done.ok();
        let change = output.get("change").unwrap_or(output);
        assert_eq!(change["settled"], true, "{id}");
        assert_eq!(project.log()[0]["outcome"], "succeeded", "{id}");
        assert_eq!(project.commits().len(), 2, "{id}: it was sent again");
        if let Some(time) = change["documents"][0]["update_time"].as_str() {
            let path = change["documents"][0]["path"].as_str().unwrap();
            assert_eq!(time, project.time(path), "{id}");
        }
    }
}

/// A change answered with a redirect is not followed as a reading, whose answer would pass for that
/// of the change: it is settled by looking, whether it was made or not.
#[test]
fn a_change_answered_with_a_redirect_is_settled_by_reading() {
    covers!(C: "JOB-260", "SEC-023");
    for applied in [true, false] {
        let project = project();
        project.fate([Fate::Redirected { applied }]);
        let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
        let done = project.change(UPDATE, &params, None);
        if applied {
            let output = done.ok();
            let change = output.get("change").unwrap_or(output);
            assert_eq!(change["settled"], true);
        } else {
            is(&done, "firestore.write_not_applied");
            assert_eq!(project.fields("users/alice"), Some(alice()));
        }
        let outcome = if applied { "succeeded" } else { "failed" };
        assert_eq!(project.log()[0]["outcome"], outcome);
        assert_eq!(project.commits().len(), 1, "{applied}: sent once");
        let sent = project.rig.firestore.data_sent();
        let followed = sent.iter().any(|sent| sent.place.starts_with("GET"));
        assert!(!followed, "{applied}: {sent:?}");
    }
}

#[test]
fn a_change_that_never_arrived_is_not_called_applied() {
    covers!(C: "JOB-260");
    let project = project();
    project.fate((0..50).map(|_| Fate::Fails(503)));
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = project.change(UPDATE, &params, None);
    is(&done, "firestore.write_not_applied");
    assert_eq!(project.fields("users/alice"), Some(alice()));
    assert_eq!(project.log()[0]["outcome"], "failed");

    // One that reaches it after some that did not is a change like any other.
    let late = self::project();
    late.fate([Fate::Dropped, Fate::Fails(503)]);
    late.change(UPDATE, &params, None).ok();
    assert_eq!(late.log()[0]["outcome"], "succeeded");
}

#[test]
fn what_cannot_be_settled_is_unknown_and_never_failed() {
    covers!(C: "JOB-260", "ARC-053");
    // Nothing can be read any more.
    let blind = project();
    let params = blind.edit("users/alice", &json!({"age": 41}), &["age"]);
    // Applied, then neither its answer nor any other comes.
    blind.fate([
        Fate::Lost,
        Fate::After(Box::new(|documents| {
            documents.mood = firecraft_testkit::documents::Mood::Refuses;
        })),
    ]);
    let done = blind.change(UPDATE, &params, None);
    is(&done, "firestore.write_outcome_unknown");
    assert_eq!(blind.log()[0]["outcome"], "unknown");

    // Somebody else wrote since: whether this change was made cannot be told.
    let other = project();
    other.fate([
        Fate::Lost,
        Fate::After(Box::new(|documents| {
            documents.change(DB, "users/alice", bob());
        })),
    ]);
    let done = other.change(UPDATE, &params, None);
    is(&done, "firestore.document_changed");
    assert_eq!(
        done.partials[0]["versions"][0]["now"]["data"]["nick"],
        "Bobby"
    );
    assert_eq!(other.log()[0]["outcome"], "unknown");
}

#[test]
fn a_cancel_does_not_drop_a_change_that_left() {
    covers!("ARC-037");
    let project = project();
    project.fate([Fate::Silent]);
    let params = project.params(&project.edit("users/alice", &json!({"age": 41}), &["age"]));
    let done = project.invoked(UPDATE, &params, &[], |rig| {
        rig.firestore
            .sent()
            .iter()
            .any(|sent| sent.place.ends_with(":commit"))
    });
    // It ends as what it is, not as cancelled, and nothing more is sent.
    is(&done, "firestore.write_outcome_unknown");
    assert_ne!(done.error().category(), Category::Cancelled);
    assert_eq!(project.commits().len(), 1);
    // The entry was completed, as unknown: one that never was has no counts.
    let entry = &project.log()[0];
    assert_eq!(entry["outcome"], "unknown");
    assert_eq!(
        entry["counts"],
        json!({"changed": 0, "failed": 0, "skipped": 0})
    );

    // Before it leaves, a cancel sends nothing and leaves no entry.
    let early = self::project();
    let params = early.params(&early.edit("users/alice", &json!({"age": 41}), &["age"]));
    let mut invocation = early.rig.writer().invoke(UPDATE, &params);
    invocation.cancel();
    early.rig.spawner.run_until_stalled();
    let ended = block_on(invocation.outcome()).unwrap().unwrap_err();
    assert_eq!(ended.category(), Category::Cancelled);
    assert!(early.commits().is_empty());
    assert!(early.log().is_empty());
}

/// The entry of the one change of `project`, as the tab that holds the store now reads it.
fn entry_left(project: &Project) -> Value {
    let next = rig_with(&project.source);
    let listed = next.ok("activity.list", &json!({}));
    let entries = listed["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    entries[0].clone()
}

/// A tab that loses the store waits for no change it has sent, whatever became of it: it ends at
/// once as unknown, sends nothing more and writes no outcome (ARC-045). The clock stands still
/// throughout, so that no time limit ends it.
#[test]
fn a_change_that_left_is_not_waited_for_once_the_store_is_lost() {
    covers!("ARC-045", "ARC-037");
    let commit = place("POST", GOOGLE, &format!("{ROOT}:commit"));
    // No answer ever; an answer that has begun to arrive; a refusal that is tried again later;
    // and one that the user had cancelled before.
    for case in ["silent", "arriving", "tried again", "cancelled"] {
        let project = project();
        match case {
            "arriving" => project.rig.firestore.stall(&commit, "{"),
            "tried again" => project.fate([Fate::Fails(503), Fate::Silent]),
            _ => project.fate([Fate::Silent]),
        }
        let params = project.params(&project.edit("users/alice", &json!({"age": 41}), &["age"]));
        let mut invocation = project.rig.writer().invoke(UPDATE, &params);
        project.rig.spawner.run_until_stalled();
        if case == "cancelled" {
            invocation.cancel();
            project.rig.spawner.run_until_stalled();
        }
        assert_eq!(project.commits().len(), 1, "{case}");
        assert!(!invocation.is_ended(), "{case}");
        let requests = project.requests();

        let other = project.source.lock.take_over();
        project.rig.spawner.run_until_stalled();
        assert!(invocation.is_ended(), "{case}");
        let error = block_on(invocation.outcome()).unwrap().unwrap_err();
        let code = error.code().as_str();
        assert_eq!(code, "firestore.write_outcome_unknown", "{case}");
        assert_eq!(error.category(), Category::Conflict, "{case}");
        // Nothing is sent again, however much later.
        while let Some(wait) = project.rig.clock.nearest_sleeper() {
            project.rig.clock.advance(wait);
            if project.rig.spawner.run_until_stalled() == 0 {
                break;
            }
        }
        assert_eq!(project.requests(), requests, "{case}");
        drop(other);
        let entry = entry_left(&project);
        assert_eq!(entry["outcome"], "unknown", "{case}");
        assert!(entry["counts"].is_null(), "no outcome was written: {case}");
    }
}

/// Another tab raises the epoch of `source`: the next change that this one saves is refused.
fn epoch_raised(source: &Source) {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(23)),
        clock: Arc::new(FakeClock::default()),
    };
    let families = firecraft_store::keeping::families_for(CredentialHome::Vault);
    let opened = block_on(firecraft_store::Store::open(
        ports,
        families,
        Fencing::Epoch,
    ));
    drop(opened.unwrap().unwrap());
}

/// A tab whose epoch was raised lets its lock go and asks for it anew. A change that it has sent
/// goes on while it asks and where the lock is granted, and ends at once as unknown where it is
/// not, where the request fails, and where the opening gives the lock up (ARC-045). The clock
/// stands still throughout.
#[test]
fn a_change_under_way_ends_only_when_the_lock_does_not_come_back() {
    covers!("ARC-045", "ARC-037");
    for case in ["granted", "not granted", "failed", "given up", "erasing"] {
        let source = new_source();
        let tab = Tab::new(&source);
        tab.unaware.store(true, std::sync::atomic::Ordering::SeqCst);
        let rig = rig_through(Arc::new(tab.clone()), Fencing::Epoch);
        let project = project_of(rig, source.clone());
        project.fate([Fate::Silent]);
        let params = project.params(&project.edit("users/alice", &json!({"age": 41}), &["age"]));
        let mut invocation = project.rig.writer().invoke(UPDATE, &params);
        project.rig.spawner.run_until_stalled();
        assert_eq!(project.commits().len(), 1, "{case}");

        if ["not granted", "erasing"].contains(&case) {
            tab.is_taken();
        }
        epoch_raised(&source);
        let dark = json!({"key": "appearance.theme", "value": "dark"});
        let mut refused = project.rig.writer().invoke("settings.set", &dark);
        project.rig.spawner.run_until_stalled();
        let refused = block_on(refused.outcome()).unwrap().unwrap_err();
        assert_eq!(refused.code(), firecraft_store::errors::STORE_LOST);
        assert!(!invocation.is_ended(), "the lock may come back: {case}");

        let failure = |code| Error::new(Category::Internal, code);
        match case {
            "failed" => source.lock.faults().fail_next(
                firecraft_ports::fakes::FakeInstanceLock::TRY_ACQUIRE,
                failure(firecraft_model::error_code!("fake.lock")),
            ),
            "given up" => source.kv.faults().fail_next(
                firecraft_ports::fakes::FakeKvStore::SCAN,
                failure(firecraft_store::errors::STORE_LOST),
            ),
            _ => {}
        }
        if case == "erasing" {
            let confirm = vec!["erase".to_owned()];
            let writer = project.rig.writer();
            let mut erasing = writer.invoke_confirming("data.erase_all", &json!({}), confirm);
            project.rig.spawner.run_until_stalled();
            let error = block_on(erasing.outcome()).unwrap().unwrap_err();
            assert_eq!(error.code(), crate::STORE_UNAVAILABLE);
        } else {
            let state = block_on(project.rig.engine.open_store()).unwrap();
            assert_eq!(state.is_open(), case == "granted", "{case}: {state:?}");
        }
        project.rig.spawner.run_until_stalled();
        if case == "granted" {
            assert!(!invocation.is_ended(), "it is waited for as before");
            assert_eq!(project.commits().len(), 1);
            continue;
        }
        assert!(invocation.is_ended(), "{case}");
        let error = block_on(invocation.outcome()).unwrap().unwrap_err();
        let code = error.code().as_str();
        assert_eq!(code, "firestore.write_outcome_unknown", "{case}");
        assert_eq!(project.commits().len(), 1, "{case}");
        tab.is_free();
        let entry = entry_left(&project);
        assert_eq!(entry["outcome"], "unknown", "{case}");
        assert!(entry["counts"].is_null(), "no outcome was written: {case}");
    }
}

/// The browser closes the database of a tab whose epoch was raised as well. A change that it has
/// sent goes on under the lock that it keeps and ends when another tab takes that; where the lock
/// was let go before, nobody asks for it again and the change ends at once (LOC-069, ARC-045).
#[test]
fn a_change_under_way_does_not_wait_forever_once_the_browser_closed_the_store() {
    covers!("LOC-069", "ARC-045");
    for let_go_before in [false, true] {
        let source = new_source();
        let tab = Tab::new(&source);
        let unaware = std::sync::atomic::Ordering::SeqCst;
        tab.unaware.store(let_go_before, unaware);
        let rig = rig_through(Arc::new(tab.clone()), Fencing::Epoch);
        let project = project_of(rig, source.clone());
        project.fate([Fate::Silent]);
        let params = project.params(&project.edit("users/alice", &json!({"age": 41}), &["age"]));
        let mut change = project.rig.writer().invoke(UPDATE, &params);
        project.rig.spawner.run_until_stalled();
        assert_eq!(project.commits().len(), 1);
        if let_go_before {
            tab.is_taken();
        }
        epoch_raised(&source);
        let dark = json!({"key": "appearance.theme", "value": "dark"});
        let refused = project.rig.run("settings.set", &dark).unwrap_err();
        assert_eq!(refused.code(), firecraft_store::errors::STORE_LOST);
        if let_go_before {
            // An opening that ends while it asks for the lock leaves the question open.
            let mut opening = Box::pin(project.rig.engine.open_store());
            let mut task = std::task::Context::from_waker(std::task::Waker::noop());
            assert!(opening.as_mut().poll(&mut task).is_pending());
            let refused = firecraft_model::error_code!("test.shutting_down");
            let refused = Error::new(Category::Internal, refused);
            let spawner = &project.rig.spawner;
            spawner.faults().fail_next(FakeSpawner::SPAWN, refused);
            drop(opening);
            spawner.run_until_stalled();
            assert!(!change.is_ended(), "nothing is known of the lock yet");
        }

        tab.shut.store(true, unaware);
        let state = block_on(project.rig.engine.open_store()).unwrap();
        assert_eq!(
            state.error().map(Error::code),
            Some(firecraft_ports::kv::STORE_CLOSED)
        );
        project.rig.spawner.run_until_stalled();
        assert_eq!(change.is_ended(), let_go_before);
        if !let_go_before {
            assert!(source.lock.is_held());
            tab.is_taken();
            project.rig.spawner.run_until_stalled();
        }
        assert!(change.is_ended());
        let error = block_on(change.outcome()).unwrap().unwrap_err();
        assert_eq!(error.code().as_str(), "firestore.write_outcome_unknown");
        assert_eq!(project.commits().len(), 1);
    }
}

/// A command dropped while it asks for the lock anew decides nothing: the reopening goes on by
/// itself, or the next use of the store asks again where no task takes it, and the change under way
/// goes on or ends as that says (ARC-045).
#[test]
fn a_dropped_reopening_still_settles_the_question_of_the_lock() {
    covers!("ARC-045", "ARC-037");
    for (goes_on, comes_back) in [(true, true), (true, false), (false, true), (false, false)] {
        let source = new_source();
        let tab = Tab::new(&source);
        tab.unaware.store(true, std::sync::atomic::Ordering::SeqCst);
        let rig = rig_through(Arc::new(tab.clone()), Fencing::Epoch);
        let project = project_of(rig, source.clone());
        project.fate([Fate::Silent]);
        let params = project.params(&project.edit("users/alice", &json!({"age": 41}), &["age"]));
        let mut change = project.rig.writer().invoke(UPDATE, &params);
        project.rig.spawner.run_until_stalled();
        assert_eq!(project.commits().len(), 1);
        tab.is_taken();
        epoch_raised(&source);
        let dark = json!({"key": "appearance.theme", "value": "dark"});
        let refused = project.rig.run("settings.set", &dark).unwrap_err();
        assert_eq!(refused.code(), firecraft_store::errors::STORE_LOST);

        let mut opening = Box::pin(project.rig.engine.open_store());
        let mut task = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(opening.as_mut().poll(&mut task).is_pending());
        if goes_on {
            drop(opening);
            assert_eq!(project.rig.engine.store_state(), crate::StoreState::Opening);
        } else {
            let spawner = &project.rig.spawner;
            let refused = firecraft_model::error_code!("test.shutting_down");
            let refused = Error::new(Category::Internal, refused);
            spawner.faults().fail_next(FakeSpawner::SPAWN, refused);
            drop(opening);
            assert_eq!(project.rig.engine.store_state(), crate::StoreState::Closed);
            spawner.run_until_stalled();
        }
        assert!(!change.is_ended(), "nothing is known of the lock yet");

        if comes_back {
            tab.is_free();
        }
        if goes_on {
            project.rig.spawner.run_until_stalled();
            assert_eq!(change.is_ended(), !comes_back, "settled by itself");
        }
        let next = project.rig.run("settings.set", &dark);
        project.rig.spawner.run_until_stalled();
        assert_eq!(change.is_ended(), !comes_back);
        if comes_back {
            next.unwrap();
            assert_eq!(project.commits().len(), 1);
            continue;
        }
        let state = next.unwrap_err().fact("state").unwrap();
        assert_eq!(state, firecraft_model::text!("held_elsewhere").into());
        let error = block_on(change.outcome()).unwrap().unwrap_err();
        assert_eq!(error.code().as_str(), "firestore.write_outcome_unknown");
    }
}

/// An answer that is there as the store is lost is told as it is, though no outcome can be written
/// any more; a change that has not left is not sent and says that the store is held elsewhere,
/// unless the user had cancelled it before; and a read goes on (ARC-045).
#[test]
fn the_loss_of_the_store_stops_what_has_not_left_and_no_read() {
    covers!("ARC-045");
    let project = self::project();
    let (lock, kept) = (project.source.lock.clone(), Arc::new(Mutex::new(None)));
    let guard = Arc::clone(&kept);
    project.fate([Fate::After(Box::new(move |_| {
        *guard.lock().unwrap() = Some(lock.take_over());
    }))]);
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = project.change(UPDATE, &params, None);
    assert_eq!(done.outcome.unwrap()["outcome_logged"], false);
    kept.lock().unwrap().take();
    assert!(entry_left(&project)["counts"].is_null());

    let project = self::project();
    let read = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    let params = project.params(&project.edit("users/alice", &json!({"age": 41}), &["age"]));
    project.rig.firestore.hang(&read);
    let mut change = project.rig.writer().invoke(UPDATE, &params);
    let got = project.params(&json!({"path": "users/bob"}));
    let reading = project.rig.writer().invoke("firestore.documents.get", &got);
    project.rig.spawner.run_until_stalled();
    assert!(!change.is_ended() && !reading.is_ended());
    let mut cancelled = project.rig.writer().invoke(UPDATE, &params);
    project.rig.spawner.run_until_stalled();
    cancelled.cancel();
    let _other = project.source.lock.take_over();
    project.rig.spawner.run_until_stalled();
    held_elsewhere(&block_on(change.outcome()).unwrap().unwrap_err());
    let ended = block_on(cancelled.outcome()).unwrap().unwrap_err();
    assert_eq!(ended.code(), crate::CANCELLED);
    assert!(project.commits().is_empty());
    assert!(!reading.is_ended(), "a read is not stopped");
}

/// `error` says that the change was not made because another tab holds the store.
fn held_elsewhere(error: &Error) {
    assert_eq!(error.code().as_str(), "activity.log_unavailable");
    let state = error.fact("state").unwrap();
    assert_eq!(state, firecraft_model::text!("held_elsewhere").into());
}

/// The store is lost after the entry was written and before the change is sent: nothing is sent,
/// nothing is counted as written, and the entry stays without an outcome (ARC-045, SEC-125).
#[test]
fn a_store_lost_between_the_entry_and_the_change_sends_nothing() {
    covers!("ARC-045", "SEC-125");
    let project = project();
    let (lock, kept) = (project.source.lock.clone(), Arc::new(Mutex::new(None)));
    let guard = Arc::clone(&kept);
    project.source.kv.once_written(move || {
        *guard.lock().unwrap() = Some(lock.take_over());
    });
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = project.change(UPDATE, &params, None);
    assert!(kept.lock().unwrap().take().is_some(), "the lock was taken");
    held_elsewhere(done.error());
    assert!(project.commits().is_empty());
    assert_eq!(project.fields("users/alice"), Some(alice()));
    let metered = project.rig.meter()["connections"].to_string();
    assert!(metered.contains("\"writes\":0"), "{metered}");
    assert!(!metered.contains("\"writes\":1"), "{metered}");
    let entry = entry_left(&project);
    assert_eq!(entry["command"], UPDATE);
    assert_eq!(entry["outcome"], "unknown");
    assert!(entry["counts"].is_null());
}

// ----- the log ---------------------------------------------------------------------------------

#[test]
fn a_change_that_cannot_be_logged_is_not_made() {
    covers!("SEC-055");
    for index in 0..6 {
        let project = project();
        let (id, params, confirm) = each(&project).swap_remove(index);
        project.source.kv.cut_after(0);
        let done = project.change(id, &params, confirm);
        is(&done, "activity.log_unavailable");
        assert!(project.commits().is_empty(), "{id}");
        assert_eq!(project.fields("users/alice"), Some(alice()), "{id}");
        project.source.kv.restore();
        assert!(project.log().is_empty(), "{id}");
    }
}

/// A project whose store holds `family` in a form that this version refuses, with the capture `on`
/// or off, and that family's entries.
fn refusing(family: &str, on: bool) -> Project {
    let source = new_source();
    put_settings(&source, &[("undo.capture", json!(on))]);
    let pointer = format!("_meta/g1/current/{family}").into_bytes();
    source.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    project_on(source)
}

fn stored(project: &Project, family: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let entries = project.source.kv.entries(RECORDS).into_iter();
    let of = |key: &[u8]| String::from_utf8_lossy(key).contains(family);
    entries.filter(|(key, _)| of(key)).collect()
}

/// While the undo snapshots are refused a change that keeps none is made and logged, and one that
/// has to keep some is not made.
#[test]
fn a_change_that_keeps_no_snapshot_needs_the_log_alone() {
    covers!("SEC-055", "LOC-023");
    for index in 0..6 {
        let project = refusing("undo_snapshots", false);
        let before = stored(&project, "undo_snapshots");
        let (id, params, confirm) = each(&project).swap_remove(index);
        // Where something is asked, that it cannot be undone is asked with it.
        let texts: Vec<&str> = confirm.into_iter().chain(["not_undoable"]).collect();
        let texts = if confirm.is_some() { &texts[..] } else { &[] };
        let done = project.confirming(id, &params, texts);
        let output = done.ok();
        let change = output.get("change").unwrap_or(output);
        assert_eq!(change["not_undoable"], "capture_off", "{id}");
        assert_eq!(change["outcome_logged"], true, "{id}");
        assert_eq!(project.commits().len(), 1, "{id}");
        let entry = &project.log()[0];
        assert_eq!(entry["not_undoable"], "not_captured", "{id}");
        assert_eq!(entry["outcome"], "succeeded", "{id}");
        assert_eq!(stored(&project, "undo_snapshots"), before, "{id}");

        let project = refusing("undo_snapshots", true);
        let (id, params, confirm) = each(&project).swap_remove(index);
        for confirm in [None, confirm] {
            let done = project.change(id, &params, confirm);
            is(&done, "activity.log_unavailable");
            let family = done.error().fact("family").and_then(|name| name.as_text());
            assert_eq!(family, Some("undo_snapshots"), "{id}");
        }
        assert!(project.commits().is_empty(), "{id}");
        assert!(project.log().is_empty(), "{id}");
        assert_eq!(stored(&project, "undo_snapshots"), before, "{id}");
    }
}

/// Nor is a large read asked for, or made once it was confirmed, for a change that has to keep a
/// snapshot then. Where it is known that none is kept, the read is asked for as always.
#[test]
fn a_large_read_is_not_asked_for_a_change_that_cannot_keep_what_it_replaces() {
    covers!("SEC-055", "PRD-015");
    let ready = |capture: bool, most: u32| {
        let source = new_source();
        let settings = [
            ("safety.large_read_items", json!(1)),
            ("undo.capture", json!(capture)),
            ("undo.capture_items", json!(most)),
        ];
        put_settings(&source, &settings);
        let pointer = b"_meta/g1/current/undo_snapshots".to_vec();
        source.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
        project_on(source)
    };
    // Those of `each` that read two items or more: a copy, a deletion, two deletions, two edits.
    for index in 2..6 {
        let project = ready(true, 10);
        let (id, params, _) = each(&project).swap_remove(index);
        project.rig.firestore.forget_sent();
        for given in [&[][..], &["2"], &["2", "2"]] {
            let done = project.confirming(id, &params, given);
            is(&done, "activity.log_unavailable");
            let family = done.error().fact("family").and_then(|name| name.as_text());
            assert_eq!(family, Some("undo_snapshots"), "{id}");
        }
        assert_eq!(project.requests(), 0, "{id}");

        let project = ready(false, 10);
        let (id, params, _) = each(&project).swap_remove(index);
        asks(&project.change(id, &params, None));
    }
    // More documents than are ever kept.
    let project = ready(true, 1);
    let (id, params, _) = each(&project).swap_remove(5);
    asks(&project.change(id, &params, None));
    let given = ["2", "not_undoable", "2"];
    let done = project.confirming(id, &params, &given);
    assert_eq!(done.ok()["not_undoable"], "capture_items");
}

/// While the log is refused nothing is changed, whatever is kept, and nothing is read for it.
#[test]
fn a_log_that_is_refused_stops_a_change_before_anything_is_read() {
    covers!("SEC-055", "LOC-023");
    for on in [true, false] {
        for index in 0..6 {
            let project = refusing("activity", on);
            let before = stored(&project, "activity");
            let (id, params, confirm) = each(&project).swap_remove(index);
            let done = project.change(id, &params, confirm);
            is(&done, "activity.log_unavailable");
            let cause = done.error().fact("cause").and_then(|cause| cause.as_text());
            assert_eq!(cause, Some("store.family.refused"), "{id}");
            assert_eq!(project.requests(), 0, "{id}");
            assert_eq!(stored(&project, "activity"), before, "{id}");
        }
    }
}

#[test]
fn a_change_whose_outcome_cannot_be_logged_is_said_and_stays_unknown() {
    covers!("SEC-055", "JOB-120");
    let project = project();
    // The entry is written; the process may as well have ended before its completion.
    project.source.kv.cut_after(1);
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = project.change(UPDATE, &params, None);
    assert_eq!(done.ok()["outcome_logged"], false);
    project.source.kv.restore();
    let entry = &project.log()[0];
    assert_eq!(entry["outcome"], "unknown");
    assert_eq!(entry["counts"], Value::Null);
}

#[test]
fn values_are_in_results_alone() {
    covers!("SEC-055", "JOB-120");
    let project = project();
    let mut shown = String::new();
    for (id, params, confirm) in each(&project) {
        let done = project.change(id, &params, confirm);
        shown.push_str(&format!("{:?}", done.outcome.err()));
        let done = project.change(id, &params, None);
        shown.push_str(&format!("{:?}", done.outcome.err()));
    }
    let done = project.change(
        CREATE,
        &json!({"collection": "users", "id": "z", "fields": {"__x__": SECRET}}),
        None,
    );
    shown.push_str(&format!("{:?}", done.outcome));
    shown.push_str(&project.rig.logged());
    for kept_out in [SECRET, "Bobby", "Colombo", "users/", "alice", "__x__"] {
        assert!(!shown.contains(kept_out), "{kept_out} in {shown}");
    }
}

/// What confirms `error`, each text as the user would give it.
pub(super) fn texts(error: &Error) -> Vec<String> {
    let (fixed, met) = (listed(error, "confirm"), listed(error, "confirm_with"));
    fixed
        .into_iter()
        .zip(met)
        .map(|(fixed, met)| match met.as_str() {
            "item_path" => String::from("users/alice"),
            "project_id" => String::from("demo-project"),
            _ => fixed,
        })
        .collect()
}

pub(super) fn why(error: &Error) -> Option<&'static str> {
    error.fact("not_undoable").and_then(|why| why.as_text())
}

/// The first question about `id` says why it cannot be undone; what would confirm it otherwise
/// does not, whatever is given for it; and the whole answer does.
fn asks_whole(project: &Project, id: &str, params: &Value, reason: &str) {
    let commits = project.commits().len();
    let done = project.change(id, params, None);
    asks(&done);
    let wanted = texts(done.error());
    assert_eq!(why(done.error()), Some(reason), "{id}");
    assert!(
        listed(done.error(), "covers").contains(&String::from("not_undoable")),
        "{id}"
    );
    // Without settings that can be read, two items are a large read, with a number of its own.
    let reads = usize::from(done.error().fact("reads").is_some());
    assert_eq!(wanted.len(), reads.saturating_add(2), "{id}");
    assert_eq!(wanted[1], "not_undoable", "{id}");
    for part in [
        &["1", "2", "users/alice", "users/new", "demo-project"][..],
        &["not_undoable"],
        &["2"],
    ] {
        let done = project.confirming(id, params, part);
        asks(&done);
        assert_eq!(why(done.error()), Some(reason), "{id} given {part:?}");
        assert_eq!(
            texts(done.error()),
            wanted,
            "{id}: all of it is asked again"
        );
    }
    assert_eq!(project.commits().len(), commits, "{id}: nothing is sent");
    let whole: Vec<&str> = wanted.iter().map(String::as_str).collect();
    let done = project.confirming(id, params, &whole);
    let output = done.ok();
    let change = output.get("change").unwrap_or(output);
    assert_eq!(change["undoable"], false, "{id}");
    assert_eq!(change["not_undoable"], reason, "{id}");
    let confirmed = change["confirmed"].as_array().unwrap();
    assert!(confirmed.contains(&json!("not_undoable")), "{id}");
}

/// Every command on a project of its own that `make` gives, for each environment. One that asks for
/// nothing else is asked for `reason` only when `alone` says so.
fn each_asks_whole(make: impl Fn() -> Project, reason: &str, alone: bool, only: &[&str]) {
    for production in [false, true] {
        for index in 0..6 {
            let project = make();
            if production {
                project.production();
            }
            let (id, params, confirm) = each(&project).swap_remove(index);
            if !only.is_empty() && !only.contains(&id) {
                continue;
            }
            if alone || confirm.is_some() {
                asks_whole(&project, id, &params, reason);
            } else {
                let done = project.change(id, &params, None);
                let output = done.ok();
                let change = output.get("change").unwrap_or(output);
                assert_eq!(change["not_undoable"], reason, "{id}");
            }
        }
    }
}

#[test]
fn every_question_says_that_the_change_cannot_be_undone_and_its_answer_confirms_that() {
    // JOB-130 is proven end to end; these are its cases, and every command.
    covers!("SEC-055", "SEC-052");
    let with = |settings: &'static [(&'static str, i64)]| {
        move || {
            let source = new_source();
            let settings: Vec<(&str, Value)> = settings
                .iter()
                .map(|(key, value)| (*key, json!(value)))
                .collect();
            put_settings(&source, &settings);
            project_on(source)
        }
    };
    let several = &[SELECTED, MANY][..];
    each_asks_whole(
        with(&[("undo.capture_items", 1)]),
        "capture_items",
        true,
        several,
    );
    let large = || {
        let project = with(&[("undo.capture_mib", 1)])();
        project.documents(|documents| {
            for path in ["users/alice", "users/bob"] {
                documents.put(DB, path, json!({"age": string(&"x".repeat(700_000))}));
            }
        });
        project
    };
    each_asks_whole(large, "capture_size", true, several);
    let unread = || {
        let source = new_source();
        put_newer_settings(&source, &[("undo.capture", json!(true))]);
        project_on(source)
    };
    each_asks_whole(unread, "settings_unreadable", true, &[]);
    let off = || {
        let source = new_source();
        put_settings(&source, &[("undo.capture", json!(false))]);
        project_on(source)
    };
    each_asks_whole(off, "capture_off", false, &[]);
    let below = || {
        let project = project();
        let place = firecraft_store::retention::Place::BelowRoot;
        project.rig.engine.set_place(place);
        project
    };
    each_asks_whole(below, "below_root", false, &[]);
}

#[test]
fn a_full_store_and_an_undo_too_large_are_asked_for() {
    covers!("SEC-055");
    let source = new_source();
    put_settings(&source, &[("store.size_limit_mib", json!(64))]);
    let full = project_on(source);
    full.rig.ok("activity.list", &json!({}));
    let held = block_on(async {
        let local = full.rig.engine.local();
        let mut slot = local.hold(StoreNeed::Open).await.unwrap();
        let store = slot.store().unwrap();
        for _ in 0..4 {
            let snapshot = firecraft_store::activity::UndoSnapshot {
                entry: 0,
                connection_id: RecordId::parse(&full.id).unwrap(),
                database_id: None,
                path: String::from("users/x"),
                before: Some("x".repeat(15 * 1024 * 1024)),
            };
            store
                .append::<firecraft_store::activity::UndoSnapshots>(snapshot)
                .await
                .unwrap();
        }
        store.stored_bytes().await.unwrap()
    })
    .unwrap();
    assert!(held > 58 * 1024 * 1024, "{held}");
    for index in 0..6 {
        let (id, params, _) = each(&full).swap_remove(index);
        let done = full.change(id, &params, None);
        asks(&done);
        assert_eq!(why(done.error()), Some("store_full"), "{id}");
        assert_eq!(texts(done.error())[1], "not_undoable", "{id}");
    }
    assert!(full.commits().is_empty());
    let (id, params, _) = each(&full).swap_remove(4);
    asks_whole(&full, id, &params, "store_full");

    // What the change writes is small, and what its undo would write is not.
    let project = project();
    let paths: Vec<String> = (0..11).map(|n| format!("many/d{n:02}")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    project.documents(|documents| {
        for path in &paths {
            documents.put(DB, path, json!({"big": string(&"x".repeat(1_000_000))}));
        }
    });
    let params = json!({
        "documents": project.named(&paths), "change": {"remove": {"field": "big"}},
    });
    asks_whole(&project, MANY, &params, "undo_size");
}

#[test]
fn a_deletion_whose_document_cannot_be_read_is_asked_for_and_still_names_its_version() {
    covers!(C: "SEC-056");
    let read = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    for index in [3, 4] {
        let project = project();
        let (id, params, confirm) = each(&project).swap_remove(index);
        project.rig.firestore.answer(&read, 403, "{}");
        let time = project.time("users/alice");
        // It changes before it is deleted: then it is not.
        let done = project.change(id, &params, None);
        asks(&done);
        assert!(done.error().fact("cause").is_some(), "{id}: what failed");
        let whole = [confirm.unwrap(), "1", "not_undoable"];
        project.fate([Fate::After(Box::new(|documents| {
            documents.change(DB, "users/alice", bob());
        }))]);
        let done = project.confirming(id, &params, &whole);
        assert_eq!(done.error().category(), Category::Conflict, "{id}");
        assert_eq!(project.fields("users/alice"), Some(bob()), "{id}");
        assert_eq!(
            project.commits()[0]["writes"][0]["currentDocument"],
            json!({"updateTime": time}),
            "{id}"
        );
        let entry = &project.log()[0];
        assert_eq!(entry["outcome"], "failed", "{id}");

        let project = self::project();
        project.rig.firestore.answer(&read, 403, "{}");
        asks_whole(&project, id, &params, "capture_read_failed");
        assert_eq!(project.fields("users/alice"), None, "{id}");
        assert_eq!(project.log()[0]["undoable"], false, "{id}");
    }
    // An edit is made of the document: without it there is none to ask about.
    let project = project();
    let (id, params, _) = each(&project).swap_remove(1);
    project.rig.firestore.answer(&read, 403, "{}");
    let done = project.change(id, &params, None);
    assert_eq!(done.error().category(), Category::Permission);
    assert!(project.commits().is_empty());
}

#[test]
fn a_number_in_an_object_is_read_as_strictly_as_in_its_text() {
    covers!("FS-093", "FS-082");
    let project = project();
    let fields =
        |fields: Value| project.change(CREATE, &json!({"collection": "n", "fields": fields}), None);
    let given = |number: &str| -> Value { serde_json::from_str(number).unwrap() };
    for number in [
        "9223372036854775808",
        "18446744073709551615",
        "18446744073709551616",
        "36893488147419103232",
        "-9223372036854775809",
        "-36893488147419103232",
        &format!("1{}", "0".repeat(300)),
    ] {
        let text = format!(r#"{{"n":{number}}}"#);
        for given in [
            json!(text),
            json!({"n": given(number)}),
            json!({"l": [given(number)]}),
            json!({"m": {"$map": {"$double": given(number)}}}),
        ] {
            let done = fields(given);
            is(&done, "typed_json.invalid");
            assert_eq!(
                done.error().fact("rule").and_then(|rule| rule.as_text()),
                Some("integer_out_of_range"),
                "{number}"
            );
        }
        let edit = json!({
            "documents": project.named(&["users/bob"]),
            "change": {"add": {"field": "n", "value": given(number)}},
        });
        is(&project.change(MANY, &edit, None), "typed_json.invalid");
    }
    assert!(project.commits().is_empty());

    // What is a double as it is written stays one, and the limits of an integer are integers.
    let done = fields(json!({
        "least": given("-9223372036854775808"), "most": given("9223372036854775807"),
        "large": {"$double": given("36893488147419103232")},
        "low": {"$double": given("-9223372036854775809")},
        "power": given("9.5e18"), "half": 0.5,
        "vector": {"$vector": [given("1e300")]},
    }));
    let path = done.ok()["documents"][0]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let held = project.fields(&path).unwrap();
    assert_eq!(
        held["least"],
        json!({"integerValue": "-9223372036854775808"})
    );
    assert_eq!(held["most"], json!({"integerValue": "9223372036854775807"}));
    for (name, number) in [
        ("large", 36_893_488_147_419_103_232.0),
        ("low", -9_223_372_036_854_775_808.0),
        ("power", 9.5e18),
        ("half", 0.5),
    ] {
        assert_eq!(held[name]["doubleValue"].as_f64(), Some(number), "{name}");
    }
    let vector = &held["vector"]["mapValue"]["fields"]["value"]["arrayValue"]["values"];
    assert_eq!(vector[0]["doubleValue"].as_f64(), Some(1e300));

    // Negative zero in an object may have been an integer or a double, and neither is guessed.
    let commits = project.commits().len();
    for number in ["-0", "-0.0", "-0e0"] {
        let number = given(number);
        for value in [
            number.clone(),
            json!([1, number]),
            json!({"a": {"b": number}}),
            json!({"$map": {"$double": number}}),
        ] {
            let done = fields(json!({ "n": value }));
            is(&done, "firestore.write_invalid");
            let fact = |name| done.error().fact(name).and_then(|fact| fact.as_text());
            assert_eq!(fact("rule"), Some("negative_zero"));
            assert_eq!(fact("expected"), Some("$double"));
        }
        let edit = json!({
            "documents": project.named(&["users/bob"]),
            "change": {"add": {"field": "n", "value": number}},
        });
        is(
            &project.change(MANY, &edit, None),
            "firestore.write_invalid",
        );
    }
    assert_eq!(project.commits().len(), commits);
    let zero = given("-0.0");
    let done = fields(json!({
        "number": {"$double": zero}, "text": {"$double": "-0"}, "zero": 0,
        "vector": {"$vector": [zero]},
        "point": {"$geopoint": {"latitude": zero, "longitude": 1}},
    }));
    done.ok();
    // As sent: the service answers one as zero.
    let sent = |project: &Project| project.commits().pop().unwrap()["writes"][0]["update"].take();
    let held = sent(&project)["fields"].take();
    for double in [
        &held["number"]["doubleValue"],
        &held["text"]["doubleValue"],
        &held["vector"]["mapValue"]["fields"]["value"]["arrayValue"]["values"][0]["doubleValue"],
    ] {
        let double = double.as_f64().unwrap_or_else(|| panic!("{held}"));
        assert!(double == 0.0 && double.is_sign_negative(), "{double}");
    }
    assert_eq!(held["zero"], json!({"integerValue": "0"}));
    let done = fields(json!(r#"{"i": -0, "d": -0.0}"#));
    done.ok();
    let held = sent(&project)["fields"].take();
    assert_eq!(held["i"], json!({"integerValue": "0"}));
    assert!(held["d"]["doubleValue"].is_number());

    // A name given twice is seen in a text, and in an object no more.
    let done = fields(json!(r#"{"n": 1, "n": 2}"#));
    assert_eq!(done.error().category(), Category::InvalidInput);
}

#[test]
fn the_parameters_of_a_change_show_no_name_when_they_are_printed() {
    covers!("SEC-041");
    let project = project();
    for (id, params, _) in each(&project) {
        let params = project.params(&params);
        let shown = match id {
            CREATE => printed::<crate::commands::firestore_writes::CreateDocument>(&params),
            UPDATE => printed::<crate::commands::firestore_writes::UpdateDocument>(&params),
            DUPLICATE => printed::<crate::commands::firestore_writes::DuplicateDocument>(&params),
            DELETE => printed::<crate::commands::firestore_writes::DeleteDocument>(&params),
            SELECTED => printed::<crate::commands::firestore_writes::DeleteSelected>(&params),
            _ => printed::<crate::commands::firestore_writes::UpdateMany>(&params),
        };
        for kept_out in [project.id.as_str(), DB, "users", "alice"] {
            assert!(!shown.contains(kept_out), "{id}: {shown}");
        }
    }
}

fn printed<C: crate::Command>(params: &Value) -> String
where
    C::Params: std::fmt::Debug,
{
    format!(
        "{:?}",
        crate::params::from_value::<C::Params>(params).unwrap()
    )
}

#[test]
fn a_change_without_an_undo_keeps_no_value_in_its_entry() {
    covers!("JOB-120", "SEC-055");
    let source = new_source();
    put_settings(&source, &[("undo.capture", json!(false))]);
    let off = project_on(source);
    let params = off.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = off.change(UPDATE, &params, None);
    assert_eq!(
        (&done.ok()["undoable"], &done.ok()["not_undoable"]),
        (&json!(false), &json!("capture_off"))
    );
    let entry = off.log()[0].clone();
    assert_eq!(entry["not_undoable"], "not_captured");
    // The values are not kept either: their count and their names are.
    let got = off
        .rig
        .ok("activity.get", &json!({"entry": entry["entry"]}));
    let parameters: Value = serde_json::from_str(got["parameters"].as_str().unwrap()).unwrap();
    assert_eq!(parameters["fieldCount"], 1);
    assert_eq!(parameters["fieldPaths"], json!(["age"]));
    assert_eq!(parameters["fields"], Value::Null);

    // Above the limit of the capture the user is asked, though adding a field asks nothing else.
    let source = new_source();
    put_settings(&source, &[("undo.capture_items", json!(1))]);
    let small = project_on(source);
    let params = json!({
        "documents": small.named(&["users/alice", "users/bob"]),
        "change": {"add": {"field": "tag", "value": 1}},
    });
    let done = small.change(MANY, &params, None);
    asks(&done);
    assert_eq!(
        done.error()
            .fact("not_undoable")
            .and_then(|why| why.as_text()),
        Some("capture_items")
    );
    assert!(small.commits().is_empty());
    let done = small.confirming(MANY, &params, &["2", "not_undoable"]);
    assert_eq!(done.ok()["undoable"], false);
    assert_eq!(done.ok()["confirmed"], json!(["count", "not_undoable"]));
}

#[test]
fn a_change_left_without_an_answer_long_enough_is_ended() {
    covers!(C: "JOB-260");
    let project = project();
    project.fate([Fate::Silent]);
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = project.change(UPDATE, &params, None);
    assert_eq!(done.ok()["settled"], true);
    assert_eq!(
        project.fields("users/alice").unwrap()["age"],
        json!({"integerValue": "41"})
    );
}

#[test]
fn below_the_root_of_an_origin_a_change_is_logged_without_values_or_an_undo() {
    // SEC-079 is proven in the browser; what the engine keeps is the unit's.
    covers!("JOB-120", "SEC-055");
    let project = project();
    project
        .rig
        .engine
        .set_place(firecraft_store::retention::Place::BelowRoot);
    let params = project.edit("users/alice", &json!({"age": 41}), &["age"]);
    let done = project.change(UPDATE, &params, None);
    assert_eq!(done.ok()["not_undoable"], "below_root");
    let entry = done.ok()["entry"].clone();
    let shown = project.rig.ok("activity.get", &json!({"entry": entry}));
    assert_eq!(shown["change"]["not_undoable"], "below_root");
    assert_eq!(shown["before"], json!([]));
    let parameters: Value = serde_json::from_str(shown["parameters"].as_str().unwrap()).unwrap();
    assert_eq!(parameters["fields"], Value::Null);
    assert_eq!(parameters["fieldPaths"], json!(["age"]));
    let undo = project.change(
        "activity.undo",
        &json!({"entry": entry}),
        Some("users/alice"),
    );
    is(&undo, "activity.not_undoable");
}

#[test]
fn a_change_waits_for_the_store_and_sends_nothing_before() {
    // Whoever works on the whole store holds it, as the setting of a passphrase will.
    covers!("SEC-055");
    let project = project();
    let params = project.params(&project.edit("users/alice", &json!({"age": 41}), &["age"]));
    let held = block_on(project.rig.engine.local().hold(StoreNeed::Open))
        .unwrap()
        .unwrap();
    let mut invocation = project.rig.writer().invoke(UPDATE, &params);
    project.rig.spawner.run_until_stalled();
    assert_eq!(project.requests(), 0);
    assert!(!invocation.is_ended());
    drop(held);
    project.rig.spawner.run_until_stalled();
    block_on(invocation.outcome()).unwrap().unwrap();
    assert_eq!(project.commits().len(), 1);
}

#[test]
fn a_read_that_may_succeed_another_time_ends_a_deletion_and_asks_nothing() {
    covers!("SEC-055");
    let read = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    let off = r#"{"error": {"code": 403, "status": "PERMISSION_DENIED", "details": [{
        "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "SERVICE_DISABLED",
        "domain": "googleapis.com"}]}}"#;
    let broken = |database: &str, path: &str| {
        format!(
            r#"[{{"found": {{"name": "{database}/documents/{path}",
                "fields": {{"age": {{"bogus": 1}}}}}}}}]"#
        )
    };
    let deep = format!(
        r#"[{{"found": {}{}}}]"#,
        "[".repeat(1_000),
        "]".repeat(1_000)
    );
    for index in [3, 4] {
        for (reply, category) in [
            (Some((401, "{}")), Category::Auth),
            (Some((429, "{}")), Category::Quota),
            (Some((500, "{}")), Category::Network),
            (Some((503, "{}")), Category::Network),
            (Some((403, off)), Category::Permission),
            (None, Category::Network),
        ] {
            let project = project();
            let (id, params, confirm) = each(&project).swap_remove(index);
            let whole = [confirm.unwrap(), "1", "2", "not_undoable"];
            for confirm in [&[][..], &whole] {
                match reply {
                    Some((status, body)) => {
                        project.rig.firestore.answer(&read, status, body);
                    }
                    None => project.unreachable(&read),
                }
                let done = project.confirming(id, &params, confirm);
                let error = done.error();
                assert_eq!(error.category(), category, "{id} {reply:?}: {error:?}");
                assert_ne!(error.code(), CONFIRMATION_REQUIRED, "{id} {reply:?}");
            }
            assert!(project.commits().is_empty(), "{id} {reply:?}");
            assert!(project.log().is_empty(), "{id} {reply:?}");
        }
        // An answer that is broken, or is not the service's, says nothing of the document.
        for answer in [
            "<html>Sign in to the network</html>",
            r#"[{"found": {"name": "projects/demo-project/databases/(def"#,
            "[",
            "",
            "[]",
            "{}",
            "[7]",
            r#"[{"found": 7}]"#,
            r#"[{"found": "text"}]"#,
            r#"[{"found": {"token": "synthetic"}}]"#,
            r#"[{"found": {"name": 7}}]"#,
            r#"[{"found": {"name": "users/alice", "fields": 7}}]"#,
            &broken("projects/demo-other/databases/(default)", "users/alice"),
            &broken("projects/demo-project/databases/other-db", "users/alice"),
            &broken("projects/demo-project/databases/(default)", "users/zoe"),
            &deep,
        ] {
            let project = project();
            let (id, params, _) = each(&project).swap_remove(index);
            project.rig.firestore.answer(&read, 200, answer);
            let done = project.change(id, &params, None);
            is(&done, "clients.answer_unexpected");
            assert!(project.commits().is_empty(), "{id} {answer}");
        }
        // A document that was asked for, arrived and cannot be read never will be.
        let project = project();
        let (id, params, _) = each(&project).swap_remove(index);
        let answer = broken("projects/demo-project/databases/(default)", "users/alice");
        project.rig.firestore.answer(&read, 200, &answer);
        asks_whole(&project, id, &params, "capture_read_failed");
    }
}

#[test]
fn a_deletion_of_what_was_not_read_counts_what_it_sends() {
    covers!("JOB-261");
    let project = project();
    let mut documents = Vec::new();
    for n in 0..8 {
        let path = format!("large/d{n}");
        project.documents(|held| {
            held.put(DB, &path, json!({"big": string(&"x".repeat(1_045_000))}));
        });
        let got = project.rig.ok(
            "firestore.documents.get",
            &project.params(&json!({ "path": path })),
        );
        let time = project.time(&path);
        documents.push(json!({"path": path, "update_time": time, "loaded": got["document"]}));
    }
    // What is loaded fits the commit with less than 29,000 bytes to spare.
    let read = place("POST", GOOGLE, &format!("{ROOT}:batchGet"));
    let params = json!({ "documents": documents.clone() });
    asks(&project.change(SELECTED, &params, None));
    let long = "c".repeat(1_400);
    for n in 0..11 {
        let path = format!("{long}/{long}/{long}/d{n:02}");
        documents.push(json!({"path": path, "update_time": "2026-12-19T10:15:30Z"}));
    }
    project.rig.firestore.answer(&read, 403, "{}");
    let params = json!({ "documents": documents });
    is(
        &project.change(SELECTED, &params, None),
        "command.too_many_items",
    );
    assert!(project.commits().is_empty());
}

/// A project whose threshold of a large read is `items`, with `documents` more documents.
pub(super) fn large_reads(items: u64, documents: usize) -> (Project, Vec<String>) {
    let source = new_source();
    put_settings(&source, &[("safety.large_read_items", json!(items))]);
    let project = project_on(source);
    let paths: Vec<String> = (0..documents).map(|n| format!("many/d{n:02}")).collect();
    project.documents(|held| {
        for path in &paths {
            held.put(DB, path, json!({"n": {"integerValue": "1"}}));
        }
    });
    (project, paths)
}

#[test]
fn a_change_that_reads_many_documents_asks_before_it_reads_them() {
    covers!("PRD-015", "SEC-052");
    let remove = json!({"remove": {"field": "n"}});
    for (id, change, production) in [
        (SELECTED, None, false),
        (SELECTED, None, true),
        (MANY, Some(remove), false),
        (
            MANY,
            Some(json!({"add": {"field": "x", "value": 1}})),
            false,
        ),
        (UNDO, None, false),
    ] {
        let (project, paths) = large_reads(3, 4);
        if production {
            project.production();
        }
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let mut params = json!({ "documents": project.named(&paths) });
        if let Some(change) = &change {
            params["change"] = change.clone();
        }
        if id == UNDO {
            params["change"] = json!({"add": {"field": "x", "value": 1}});
            let done = project.change(MANY, &params, Some("4"));
            params = json!({"entry": done.ok()["entry"]});
        }
        let adds = change.is_some_and(|change| change.get("add").is_some());
        let wanted: &[&str] = match (production, adds) {
            (true, _) => &["", "4"],
            (_, true) => &["4"],
            _ => &["4", "4"],
        };
        let commits = project.commits().len();
        project.rig.firestore.forget_sent();
        // Neither the change alone nor fewer items than it needs lets it read.
        for confirm in [&[][..], &["3"], &["demo-project"], &["users/alice", "03"]] {
            let done = project.confirming(id, &params, confirm);
            asks(&done);
            assert_eq!(listed(done.error(), "confirm"), wanted, "{id}");
            assert_eq!(
                done.error().fact("reads"),
                Some(firecraft_model::FactValue::Unsigned(4))
            );
            assert!(listed(done.error(), "covers").contains(&String::from("large_read")));
        }
        assert_eq!(project.requests(), 0, "{id}: nothing is read");
        assert!(commits == 0 || id == UNDO);
        // The number alone lets it read, and confirms nothing else, though the change may need the
        // same number.
        if wanted.len() == 2 {
            let done = project.change(id, &params, Some("4"));
            asks(&done);
            assert_eq!(listed(done.error(), "confirm"), wanted, "{id}");
            assert_eq!(project.requests(), 1, "{id}: they are read once");
        }
        project.rig.firestore.forget_sent();
        let whole: &[&str] = match (production, adds) {
            (true, _) => &["demo-project", "4"],
            (_, true) => &["4"],
            _ => &["4", "4"],
        };
        let done = project.confirming(id, &params, whole);
        let output = done.ok();
        let change = output.get("change").unwrap_or(output);
        assert_eq!(change["changed"], 4, "{id}");
        let confirmed = change["confirmed"].as_array().unwrap();
        assert!(confirmed.contains(&json!("large_read")), "{id}");
        assert_eq!(project.requests(), 2, "{id}: one read and one commit");
    }
}

#[test]
fn a_change_within_the_threshold_or_of_loaded_documents_asks_as_ever() {
    covers!("PRD-015");
    let (project, paths) = large_reads(3, 4);
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let few = json!({ "documents": project.named(&paths[..3]) });
    let mut whole = json!({ "documents": project.named(&paths) });
    let got = project.rig.ok(
        "firestore.documents.get",
        &project.params(&json!({ "path": paths[0] })),
    );
    whole["documents"][0]["loaded"] = got["document"].clone();
    for (params, count) in [(few, "3"), (whole, "4")] {
        let done = project.change(SELECTED, &params, None);
        asks(&done);
        assert_eq!(texts(done.error()), [count]);
        assert_eq!(done.error().fact("reads"), None);
    }
    // A single deletion reads the document and whether it has subcollections: two items.
    let (project, _) = large_reads(1, 0);
    let (_, params, _) = each(&project).swap_remove(3);
    project.rig.firestore.forget_sent();
    let done = project.change(DELETE, &params, Some("users/alice"));
    asks(&done);
    assert_eq!(texts(done.error()), ["users/alice", "2"]);
    assert_eq!(project.requests(), 0);
    project
        .confirming(DELETE, &params, &["users/alice", "2"])
        .ok();
}

#[test]
fn the_answer_to_what_was_shown_confirms_the_read_and_the_change_at_once() {
    covers!("PRD-015", "SEC-131");
    let (project, paths) = large_reads(3, 4);
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let params = project.params(&json!({ "documents": project.named(&paths) }));
    let answered = |question: &Error| {
        let shown = vec![crate::StatedChange::cleared(question)];
        let given = crate::Given::of(vec![String::from("4"); 2], shown);
        let mut invocation = project
            .rig
            .writer()
            .invoke_confirming(SELECTED, &params, given);
        project.rig.spawner.run_until_stalled();
        block_on(invocation.outcome()).unwrap()
    };
    let asked = project.change(
        SELECTED,
        &json!({ "documents": project.named(&paths) }),
        None,
    );
    // What was shown for something else is asked again, whole, and that answer is enough.
    let other = Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED);
    let again = answered(&other).unwrap_err();
    assert_eq!(listed(&again, "confirm"), ["4", "4"]);
    assert!(again.fact("outdated").is_some());
    assert!(project.commits().is_empty());
    answered(asked.error()).unwrap();
    assert_eq!(project.commits().len(), 1);
}

#[test]
fn a_large_read_is_asked_for_with_the_most_the_change_can_turn_out_to_do() {
    covers!("SEC-052", "PRD-015", "ARC-032");
    let (project, paths) = large_reads(3, 4);
    let map = json!({"n": {"mapValue": {"fields": {"kept": string("x")}}}});
    project.documents(|held| {
        for path in &paths {
            held.change(DB, path, map.clone());
        }
    });
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    // By its parameters it is a write; over a map it takes the fields of the map away.
    let params = json!({
        "documents": project.named(&paths),
        "change": {"add": {"field": "n", "value": 1, "overwrite": true}},
    });
    for confirm in [&[][..], &["4"]] {
        let done = project.confirming(MANY, &params, confirm);
        asks(&done);
        assert_eq!(listed(done.error(), "confirm"), ["4", "4"], "{confirm:?}");
        let effect = done.error().fact("effect").and_then(|fact| fact.as_text());
        assert_eq!(effect, Some("destructive"), "{confirm:?}");
        assert_eq!(listed(done.error(), "covers"), ["count", "large_read"]);
    }
    assert!(project.commits().is_empty());
    let done = project.confirming(MANY, &params, &["4", "4"]);
    assert_eq!(done.ok()["confirmed"], json!(["count", "large_read"]));
}

#[test]
fn a_number_given_for_a_read_confirms_no_change_that_the_documents_show() {
    covers!("SEC-052", "PRD-015");
    // Six are named and four read; the two that are loaded lack the field and are left alone.
    let (project, paths) = large_reads(3, 4);
    let mut documents = project.named(&paths.iter().map(String::as_str).collect::<Vec<_>>());
    for path in ["users/alice", "users/bob"] {
        let got = project.rig.ok(
            "firestore.documents.get",
            &project.params(&json!({ "path": path })),
        );
        let mut named = project.named(&[path]);
        named[0]["loaded"] = got["document"].clone();
        documents.as_array_mut().unwrap().push(named[0].take());
    }
    let params = json!({"documents": documents, "change": {"remove": {"field": "n"}}});
    let done = project.change(MANY, &params, None);
    assert_eq!(texts(done.error()), ["6", "4"]);
    // One text alone, or two of which none is their count, do not answer the question about four
    // documents.
    for confirm in [&["6"][..], &["4"], &["6", "6"], &["6", "5"]] {
        let done = project.confirming(MANY, &params, confirm);
        asks(&done);
        assert_eq!(texts(done.error()), ["4", "4"], "{confirm:?}");
    }
    assert!(project.commits().is_empty());
    let done = project.confirming(MANY, &params, &["4", "4"]);
    assert_eq!(done.ok()["changed"], 4);

    // Nor one that only then is found to have no undo.
    let source = new_source();
    put_settings(
        &source,
        &[
            ("safety.large_read_items", json!(1)),
            ("undo.capture_items", json!(1)),
        ],
    );
    let project = project_on(source);
    let params = json!({
        "documents": project.named(&["users/alice", "users/bob"]),
        "change": {"add": {"field": "tag", "value": 1}},
    });
    let done = project.change(MANY, &params, None);
    assert_eq!(texts(done.error()), ["2"]);
    for confirm in [&["2"][..], &["2", "not_undoable"]] {
        let done = project.confirming(MANY, &params, confirm);
        asks(&done);
        assert_eq!(texts(done.error()), ["2", "not_undoable", "2"]);
        assert_eq!(why(done.error()), Some("capture_items"));
    }
    assert!(project.commits().is_empty());
    project
        .confirming(MANY, &params, &["2", "not_undoable", "2"])
        .ok();
}

#[test]
fn the_texts_for_a_read_and_its_change_are_taken_in_any_order() {
    covers!("SEC-052", "PRD-015");
    // Six are named, four of them read and two loaded; `lack` of those read lack the field, so that
    // the question once they are read is about fewer.
    let ready = |lack: usize| {
        let (project, paths) = large_reads(3, 4);
        project.documents(|held| {
            for path in paths.iter().take(lack) {
                held.change(DB, path, json!({"other": {"integerValue": "1"}}));
            }
            for path in ["many/x0", "many/x1"] {
                held.put(DB, path, json!({"n": {"integerValue": "1"}}));
            }
        });
        let mut documents = project.named(&paths.iter().map(String::as_str).collect::<Vec<_>>());
        for path in ["many/x0", "many/x1"] {
            let got = project.rig.ok(
                "firestore.documents.get",
                &project.params(&json!({ "path": path })),
            );
            let mut named = project.named(&[path]);
            named[0]["loaded"] = got["document"].clone();
            documents.as_array_mut().unwrap().push(named[0].take());
        }
        let params = json!({"documents": documents, "change": {"remove": {"field": "n"}}});
        (project, params)
    };
    for (lack, asked, complete, short) in [
        (
            0,
            ["6", "4"],
            &[&["6", "4"][..], &["6", "6"], &["6", "99"], &["3", "6", "4"]][..],
            &[&["6"][..], &["4", "99"], &["6", "3"]][..],
        ),
        (
            1,
            ["5", "4"],
            &[&["5", "4"], &["5", "5"], &["99", "5"], &["6", "5", "4"]],
            &[&["5"], &["6", "4"], &["5", "3"], &["99", "99"]],
        ),
        (
            2,
            ["4", "4"],
            &[
                &["4", "4"],
                &["99", "4"],
                &["6", "4"],
                &["4", "4", "4"],
                &["1", "4", "7"],
            ],
            &[&["4"], &["99"], &["4", "3"], &["7", "99"]],
        ),
        // Fewer change than are read: what answers the count is no answer for the read.
        (
            3,
            ["3", "4"],
            &[&["3", "4"], &["3", "99"], &["3", "3", "4"]],
            &[&["4"], &["4", "4"], &["99", "4"]],
        ),
    ] {
        for (texts_given, passes) in complete
            .iter()
            .map(|one| (*one, true))
            .chain(short.iter().map(|one| (*one, false)))
        {
            for confirm in orders(texts_given) {
                let (project, params) = ready(lack);
                let done = project.confirming(MANY, &params, &confirm);
                if passes {
                    let changed = 6_usize.saturating_sub(lack);
                    assert_eq!(done.ok()["changed"], changed, "{asked:?} {confirm:?}");
                } else {
                    asks(&done);
                    assert_eq!(texts(done.error()), asked, "{confirm:?}");
                    assert!(project.commits().is_empty(), "{asked:?} {confirm:?}");
                }
            }
        }
    }
}

/// Every order of `texts`.
fn orders<'a>(texts: &[&'a str]) -> Vec<Vec<&'a str>> {
    if texts.is_empty() {
        return vec![Vec::new()];
    }
    let mut found = Vec::new();
    for (index, first) in texts.iter().enumerate() {
        let mut rest = texts.to_vec();
        rest.remove(index);
        for mut order in orders(&rest) {
            order.insert(0, first);
            found.push(order);
        }
    }
    found
}

#[test]
fn a_settled_change_gives_a_time_only_for_the_document_it_left() {
    covers!(C: "JOB-260", "SEC-056");
    let fields = json!({
        "name": "Alice zebra-value", "age": 41, "a.b": "dotted",
        "address": {"city": "Colombo", "zip": "00100"},
    });
    for masked in [false, true] {
        for others in [false, true] {
            let project = project();
            let old = project.time("users/alice");
            let mut params = json!({"path": "users/alice", "update_time": old});
            if masked {
                params["fields"] = json!({"age": 41});
                params["updateMask"] = json!(["age"]);
            } else {
                params["fields"] = fields.clone();
            }
            // It is applied and its answer lost, and another client adds a field.
            let mut left = aged(41);
            project.fate([Fate::Lost]);
            if others {
                left["email"] = string("alice@example.com");
                let left = left.clone();
                project.fate([Fate::After(Box::new(|documents| {
                    documents.change(DB, "users/alice", left);
                }))]);
            }
            let done = project.change(UPDATE, &params, Some("users/alice"));
            let change = done.ok();
            assert_eq!(change["settled"], true);
            assert_eq!(project.log()[0]["outcome"], "succeeded");
            let written = &change["documents"][0];
            assert_eq!(written["read_again"], others);
            if !others {
                assert_eq!(written["update_time"], project.time("users/alice"));
                continue;
            }
            assert_eq!(written["update_time"], Value::Null);
            // With what the caller has, the next overwrite is a conflict that shows the field.
            let next = json!({"path": "users/alice", "update_time": old, "fields": {"age": 42}});
            let done = project.change(UPDATE, &next, Some("users/alice"));
            is(&done, "firestore.document_changed");
            let now = &done.partials[0]["versions"][0]["now"]["data"];
            assert_eq!(now["email"], "alice@example.com");
            assert_eq!(project.fields("users/alice"), Some(left));
        }
    }
    // A deleted document has no time, and nothing to be read.
    let project = project();
    let (id, params, confirm) = each(&project).swap_remove(3);
    project.fate([Fate::Lost]);
    let done = project.change(id, &params, confirm);
    let written = &done.ok()["change"]["documents"][0];
    assert_eq!(written["update_time"], Value::Null);
    assert_eq!(written["read_again"], false);
}
