//! `activity.undo` through the engine: every change is put back, a later change of somebody else
//! is not lost, and an entry that no longer means what it did is refused (JOB-130 to JOB-140).

use firecraft_store::activity::{
    Activity, ActivityEntry, SnapshotsRemoved, UndoSnapshot, UndoSnapshots,
};
use firecraft_store::{RecordKey, Store};

use super::queries::Streamed;
use super::writes::*;
use super::*;

const UNDO: &str = "activity.undo";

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

    fn with_store<T>(&self, work: impl AsyncFnOnce(&mut Store) -> T) -> T {
        block_on(async {
            let local = self.rig.engine.local();
            let mut slot = local.hold(StoreNeed::Open).await.unwrap();
            work(slot.store().unwrap()).await
        })
        .unwrap()
    }

    /// Changes the stored entry `number`.
    fn rewrite(&self, number: u64, change: impl FnOnce(&mut ActivityEntry)) {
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

    let anyway = json!({"entry": entry, "restore_anyway": ["users/alice"]});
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
    let other = json!({"entry": entry, "restore_anyway": ["users/bob"]});
    assert!(
        project
            .change(UNDO, &other, Some("users/alice"))
            .outcome
            .is_err()
    );
    assert_eq!(project.fields("users/bob"), Some(bob()));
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
    let refused = project.rig.run(UNDO, &params);
    assert_eq!(code(refused), "activity.entry_not_found");
    let second = project.rig.real();
    params["database"] = json!(DB);
    params["connection"] = json!(second);
    let refused = project.rig.run(UNDO, &params);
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

#[test]
fn a_snapshot_is_used_for_its_own_entry_alone() {
    covers!("JOB-139");
    // Marked as removed: by its age or the size of the store, or by the user or a setting.
    for (mark, reason) in [
        (SnapshotsRemoved::Expired, "expired"),
        (SnapshotsRemoved::Deleted, "deleted"),
    ] {
        let project = project();
        let entry = project.edited();
        project.rewrite(entry, |entry| entry.snapshots_removed = Some(mark));
        let error = project.refuses(entry, "activity.not_undoable");
        assert_eq!(
            error.fact("reason").and_then(|why| why.as_text()),
            Some(reason)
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

    // Every snapshot cleared, then a new change: the old one still is not undone.
    let project = self::project();
    let old = project.edited();
    let options = crate::Options {
        confirm: Some(String::from("undo_snapshots")),
    };
    project
        .rig
        .stream("data.clear", &json!({"family": "undo_snapshots"}), options)
        .ok();
    project.edited_again();
    project.refuses(old, "activity.not_undoable");
}

impl Project {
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
