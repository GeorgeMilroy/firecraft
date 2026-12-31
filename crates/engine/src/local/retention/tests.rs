//! Retention as the engine runs it (LOC-032): at the store's opening and every day on the fake
//! clock, after a change of the settings of saved data (LOC-044), with what it would delete said
//! beforehand; and the data commands for the families of M2 and the copy kept before a migration
//! (LOC-042, LOC-073, JOB-139).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: times of a few days"
)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use firecraft_model::{Category, Error, UtcTime};
use firecraft_ports::fakes::{
    FakeClock, FakeKvStore, FakeLogSink, FakeRandom, FakeSpawner, block_on,
};
use firecraft_ports::{KvStore, Logger};
use firecraft_store::activity::{
    self, Activity, ActivityEntry, Effect, SnapshotsRemoved, UndoSnapshot, UndoSnapshots,
};
use firecraft_store::errors::{FAMILY_REFUSED, PREMIGRATION_NOT_REMOVED};
use firecraft_store::layout::RECORDS;
use firecraft_store::queries::{HistoryEntry, KnownName, QueryHistory, SavedQueries, SavedQuery};
use firecraft_store::records::{Environment, RecordId};
use firecraft_store::usage::UsageDay;
use firecraft_store::workspace::Service;
use firecraft_store::{FAMILIES, Family, Fencing, Found, RecordKey, Store};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::EVERY;
use crate::commands;
use crate::settings::{SettingChange, SettingsFamily, SettingsRecord};
use crate::store_tests::{
    Source, about, new_source, put_newer_settings, put_settings, spoil_settings,
};
use crate::{
    CONFIRMATION_REQUIRED, Caller, CredentialHome, Engine, Given, Options, Place, Ports,
    RetentionReport, StatedChange, StoreNeed, StorePorts,
};

const DAY: i64 = 86_400_000;

/// 2026-12-21T00:00:00Z.
const NOW: i64 = 1_797_811_200_000;

struct Rig {
    spawner: FakeSpawner,
    clock: FakeClock,
    engine: Engine,
}

fn rig_on(source: &Source, fencing: Fencing) -> Rig {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(NOW));
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock.clone())),
    };
    let store = StorePorts {
        source: Arc::new(source.clone()),
        random: Arc::new(FakeRandom::with_seed(7)),
        clock: Arc::new(clock.clone()),
        fencing,
        credentials: CredentialHome::Vault,
    };
    Rig {
        engine: Engine::with_store(
            commands::registry(about()).unwrap(),
            ports,
            Some(store),
            None,
        ),
        spawner,
        clock,
    }
}

impl Rig {
    /// As the interface runs it: with the texts and what the user was shown.
    fn confirming(&self, id: &str, params: &Value, given: Given) -> Result<Value, Error> {
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .invoke_confirming(id, params, given);
        self.spawner.run_until_stalled();
        let outcome = block_on(invocation.outcome()).expect("the invocation ends");
        self.spawner.run_until_stalled();
        outcome
    }

    fn run(&self, id: &str, params: &Value, confirm: Option<&str>) -> Result<Value, Error> {
        let options = Options {
            confirm: confirm.map(str::to_owned),
        };
        let mut invocation = self.engine.by(Caller::Cli).invoke_with(id, params, options);
        self.spawner.run_until_stalled();
        let outcome = block_on(invocation.outcome()).expect("the invocation ends");
        // Whatever the command set going, a retention pass among it, runs to where it waits.
        self.spawner.run_until_stalled();
        outcome
    }

    /// Opens the store, which runs the first pass, and lets that pass end.
    fn summary(&self) -> Value {
        self.run("data.summary", &json!({}), None).unwrap()
    }

    fn records(&self, family: &str) -> u64 {
        let summary = self.summary();
        summary["families"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["family"] == family)
            .map_or(0, |row| row["records"].as_u64().unwrap())
    }

    /// Lets the clock run for `duration`, and every pass that comes due run to its end.
    fn wait(&self, duration: Duration) {
        self.clock.advance(duration);
        self.spawner.run_until_stalled();
    }
}

fn wait<T>(future: impl Future<Output = T>) -> T {
    block_on(future).expect("the store's fakes answer at once")
}

/// The store in `source`, opened a second time with every family, to write what a test needs
/// before the engine opens it.
fn store_on(source: &Source) -> Store {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(13)),
        clock: Arc::new(FakeClock::new(UtcTime::from_millis_since_epoch(NOW))),
    };
    wait(Store::open(ports, &FAMILIES, Fencing::Exclusive)).unwrap()
}

fn id(n: u64) -> RecordId {
    RecordId::new(&FakeRandom::with_seed(n)).unwrap()
}

fn history(time: i64) -> HistoryEntry {
    HistoryEntry {
        connection_id: id(1),
        database_id: String::from("(default)"),
        time,
        query: String::from("{}"),
        parameters: BTreeMap::new(),
        wildcards: BTreeMap::new(),
    }
}

fn entry(time: i64) -> ActivityEntry {
    ActivityEntry {
        time,
        connection_id: id(1),
        connection_name: String::from("Demo"),
        environment: Environment::Development,
        project_id: String::from("demo-project"),
        project_number: None,
        emulator: None,
        database_id: Some(String::from("(default)")),
        principal: None,
        instance: String::from("1"),
        command: String::from("firestore.documents.update"),
        effect: Effect::Write,
        parameters: String::from("{}"),
        targets: Vec::new(),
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

fn snapshot() -> UndoSnapshot {
    UndoSnapshot {
        entry: 0,
        connection_id: id(1),
        database_id: Some(String::from("(default)")),
        path: String::from("items/a"),
        before: Some(String::from(r#"{"mapValue":{}}"#)),
    }
}

/// Query history run `days_ago`, written before the engine opens the store.
fn seed_history(source: &Source, days_ago: &[i64]) {
    let mut store = store_on(source);
    for days in days_ago {
        wait(store.append::<QueryHistory>(history(NOW - days * DAY))).unwrap();
    }
}

fn listed<F: Family>(source: &Source) -> usize {
    let store = store_on(source);
    wait(store.list::<F>()).unwrap().records.len()
}

fn removed(report: &Value, family: &str) -> u64 {
    report["removed"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|removal| removal["family"] == family)
        .map(|removal| removal["records"].as_u64().unwrap())
        .sum()
}

/// The engine runs a pass when it opens the store and one every day after it, on a task of its
/// own, and keeps what the last one removed (LOC-032, LOC-033).
#[test]
fn retention_runs_when_the_store_opens_and_then_every_day() {
    covers!("LOC-032");
    let source = new_source();
    seed_history(&source, &[40, 10]);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(
        rig.engine.last_retention(),
        None,
        "nothing runs before the store opens"
    );
    rig.summary();
    assert_eq!(rig.records("query_history"), 1);
    let report = serde_json::to_value(rig.engine.last_retention().unwrap()).unwrap();
    assert_eq!(removed(&report, "query_history"), 1);
    assert_eq!(report["removed"][0]["reason"], "age");
    assert_eq!(report["failed"], Value::Null);
    assert!(rig.engine.take_changes().retention);
    let summary = rig.summary();
    assert_eq!(summary["retention"], report);
    assert_eq!(summary["below_root"], false);

    // Twenty days later the daily pass has run: the entry of ten days ago is now thirty days
    // old and more.
    for _ in 0..20 {
        rig.wait(EVERY);
    }
    assert_eq!(listed::<QueryHistory>(&source), 1);
    rig.wait(EVERY);
    assert_eq!(listed::<QueryHistory>(&source), 0);
    let report = serde_json::to_value(rig.engine.last_retention().unwrap()).unwrap();
    assert_eq!(removed(&report, "query_history"), 1);
}

/// On the web the engine counts as below the root of the origin until the program says
/// otherwise, and a pass there leaves the query history for the app at the root (SEC-079,
/// LOC-032).
#[test]
fn on_the_web_retention_waits_for_the_root_until_the_program_says_it_is_there() {
    covers!("LOC-032");
    let source = new_source();
    seed_history(&source, &[40]);
    let rig = rig_on(&source, Fencing::Epoch);
    rig.summary();
    assert_eq!(rig.records("query_history"), 1);
    assert_eq!(rig.summary()["below_root"], true);
    rig.engine.set_place(Place::Root);
    rig.wait(EVERY);
    assert_eq!(listed::<QueryHistory>(&source), 0);
    assert_eq!(rig.summary()["below_root"], false);
}

/// A change that shortens a retention says beforehand what it will delete, without deleting
/// it, and the deletion follows at once once it is made (LOC-044).
#[test]
fn a_shorter_retention_says_what_it_deletes_and_then_deletes_it() {
    covers!("LOC-044");
    let source = new_source();
    seed_history(&source, &[10, 2]);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 2);
    let preview = wait(
        rig.engine
            .retention_preview("retention.query_history_days", &json!(5)),
    )
    .unwrap();
    assert_eq!(preview.removed.len(), 1);
    assert_eq!(preview.removed[0].family, "query_history");
    assert_eq!(preview.removed[0].records, 1);
    assert_eq!(
        listed::<QueryHistory>(&source),
        2,
        "a preview deletes nothing"
    );
    // A value the setting refuses is refused by the preview as well.
    let refused = wait(
        rig.engine
            .retention_preview("retention.query_history_days", &json!(0)),
    )
    .unwrap_err();
    assert_eq!(refused.code(), crate::settings::INVALID_VALUE);

    rig.run(
        "settings.set",
        &json!({"key": "retention.query_history_days", "value": 5}),
        Some("retention.query_history_days"),
    )
    .unwrap();
    assert_eq!(listed::<QueryHistory>(&source), 1);
    let report = rig.engine.last_retention().unwrap();
    assert_eq!(report.removed, preview.removed);
}

/// The runs beyond the newest that a lowered number keeps are told, and go, as beyond that number
/// and not as too old (LOC-032, LOC-044).
#[test]
fn runs_beyond_the_newest_kept_are_told_apart_from_old_ones() {
    covers!("LOC-032", "LOC-044");
    let source = new_source();
    seed_history(&source, &[1; 12]);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 12);
    let key = "retention.query_history_items";
    let preview = wait(rig.engine.retention_preview(key, &json!(10))).unwrap();
    assert_eq!(preview.removed.len(), 1);
    assert_eq!(preview.removed[0].reason, "items");
    assert_eq!(preview.removed[0].records, 2);
    let set = json!({"key": key, "value": 10});
    rig.run("settings.set", &set, Some(key)).unwrap();
    assert_eq!(
        rig.engine.last_retention().unwrap().removed,
        preview.removed
    );
}

/// An imported file that turns capture off and lowers the size limit lists both for
/// confirmation, and nothing is deleted before they are confirmed (LOC-044, SEC-065); once
/// confirmed, what the new settings delete goes at once.
#[test]
fn an_import_that_turns_capture_off_and_lowers_the_size_limit_deletes_nothing_unconfirmed() {
    covers!("LOC-044", "SEC-065");
    let source = new_source();
    seed_history(&source, &[10]);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 1);
    let file = json!({
        "firecraft": "settings",
        "formatVersion": 2,
        "settings": {
            "undo.capture": false,
            "store.size_limit_mib": 64,
            "retention.query_history_days": 5,
        },
    })
    .to_string();
    let params = |apply: bool, confirmed: &[&str]| {
        json!({
            "contents": file,
            "sections": ["settings"],
            "apply": apply,
            "confirmed": confirmed,
        })
    };
    let review = rig
        .run("settings.import", &params(false, &[]), None)
        .unwrap();
    let mut weakening: Vec<&str> = review["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["weakens"] == true)
        .map(|change| change["key"].as_str().unwrap())
        .collect();
    weakening.sort_unstable();
    assert_eq!(
        weakening,
        [
            "retention.query_history_days",
            "store.size_limit_mib",
            "undo.capture"
        ]
    );
    let refused = rig
        .run(
            "settings.import",
            &params(true, &["undo.capture", "retention.query_history_days"]),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.code(), commands::settings::IMPORT_UNCONFIRMED);
    assert_eq!(
        listed::<QueryHistory>(&source),
        1,
        "nothing is deleted unconfirmed"
    );
    assert_eq!(
        rig.run("settings.get", &json!({"key": "undo.capture"}), None)
            .unwrap()["settings"][0]["value"],
        true
    );

    rig.run(
        "settings.import",
        &params(
            true,
            &[
                "undo.capture",
                "store.size_limit_mib",
                "retention.query_history_days",
            ],
        ),
        None,
    )
    .unwrap();
    assert_eq!(listed::<QueryHistory>(&source), 0);
}

/// An import that would make `undo.capture_mib` more than half of `store.size_limit_mib` is
/// refused with the setting named and applies neither (LOC-044).
#[test]
fn an_import_that_breaks_the_capture_rule_is_refused_and_applies_neither() {
    covers!("LOC-044");
    let rig = rig_on(&new_source(), Fencing::Exclusive);
    let file = json!({
        "firecraft": "settings",
        "formatVersion": 2,
        "settings": { "undo.capture_mib": 100, "store.size_limit_mib": 128 },
    })
    .to_string();
    let refused = rig
        .run(
            "settings.import",
            &json!({"contents": file, "sections": ["settings"], "apply": false}),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.code(), crate::settings::INVALID_VALUE);
    for (key, value) in [("undo.capture_mib", 32), ("store.size_limit_mib", 1024)] {
        assert_eq!(
            rig.run("settings.get", &json!({ "key": key }), None)
                .unwrap()["settings"][0]["value"],
            value
        );
    }
    let refused = rig
        .run(
            "settings.set",
            &json!({"key": "store.size_limit_mib", "value": 63}),
            None,
        )
        .unwrap_err();
    assert_eq!(refused.code(), crate::settings::INVALID_VALUE);
}

fn begin(source: &Source, days_ago: i64, snapshots: usize) -> (u64, Vec<u64>) {
    let mut store = store_on(source);
    wait(activity::begin(
        &mut store,
        entry(NOW - days_ago * DAY),
        (0..snapshots).map(|_| snapshot()).collect(),
    ))
    .unwrap()
}

/// Clearing the activity log clears its snapshots in the same batch; clearing the snapshots
/// leaves the entries, each that named one marked "deleted" (LOC-042, JOB-123, JOB-139).
#[test]
fn clearing_the_log_clears_its_snapshots_and_clearing_snapshots_marks_the_entries() {
    covers!("LOC-042", "JOB-139");
    let source = new_source();
    begin(&source, 1, 2);
    begin(&source, 1, 0);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("undo_snapshots"), 2);
    let asked = rig
        .run("data.clear", &json!({"family": "undo_snapshots"}), None)
        .unwrap_err();
    assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
    assert_eq!(listed::<UndoSnapshots>(&source), 2);
    let cleared = rig
        .run(
            "data.clear",
            &json!({"family": "undo_snapshots"}),
            Some("undo_snapshots"),
        )
        .unwrap();
    assert_eq!(cleared["family"], "undo_snapshots");
    assert_eq!(listed::<UndoSnapshots>(&source), 0);
    let entries = wait(activity::entries(&store_on(&source))).unwrap();
    assert_eq!(entries.len(), 2, "the entries stay");
    assert_eq!(
        entries[0].1.snapshots_removed,
        Some(SnapshotsRemoved::Deleted)
    );
    assert_eq!(
        entries[0].1.snapshots.len(),
        2,
        "every other member as stored"
    );
    assert_eq!(entries[1].1.snapshots_removed, None, "it named none");

    begin(&source, 1, 1);
    rig.run(
        "data.clear",
        &json!({"family": "activity"}),
        Some("activity"),
    )
    .unwrap();
    assert_eq!(listed::<Activity>(&source), 0);
    assert_eq!(listed::<UndoSnapshots>(&source), 0);
}

/// The summary lists every family of M2 with its count and retention (LOC-002, LOC-042), and
/// each is cleared alone.
#[test]
fn the_summary_lists_the_families_of_m2_and_each_is_cleared_alone() {
    covers!("LOC-042");
    let source = new_source();
    seed_history(&source, &[1]);
    {
        let mut store = store_on(&source);
        let query = SavedQuery {
            id: id(5),
            name: String::from("Open orders"),
            folder: String::new(),
            scope: firecraft_store::queries::QueryScope::All,
            target: firecraft_store::queries::QueryTarget::Pattern(String::from("orders")),
            query: String::from("{}"),
        };
        wait(firecraft_store::queries::save_query(&mut store, query)).unwrap();
    }
    let rig = rig_on(&source, Fencing::Exclusive);
    let summary = rig.summary();
    let families: Vec<(&str, &str)> = summary["families"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["family"].as_str().unwrap(),
                row["retention"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        families,
        [
            ("settings", "until_changed"),
            ("connections", "until_removed"),
            ("credentials", "until_signed_out_or_unused"),
            ("workspace_session", "until_changed"),
            ("saved_queries", "until_deleted"),
            ("query_history", "query_history_days_and_items"),
            ("known_names", "known_names_days"),
            ("activity", "activity_days_and_mib"),
            ("undo_snapshots", "with_activity_entry"),
            ("usage_history", "usage_history_days"),
            ("saved_views", "until_deleted"),
        ]
    );
    assert_eq!(rig.records("saved_queries"), 1);
    rig.run(
        "data.clear",
        &json!({"family": "query_history"}),
        Some("query_history"),
    )
    .unwrap();
    assert_eq!(rig.records("query_history"), 0);
    assert_eq!(rig.records("saved_queries"), 1, "the others stay");
}

/// The names seen, the usage history and the saved views are each cleared by their own name, with
/// what the app holds of them, and take nothing of one another (LOC-042).
#[test]
fn names_usage_and_views_are_each_cleared_alone() {
    covers!("LOC-042");
    let source = new_source();
    {
        let mut store = store_on(&source);
        let name = KnownName {
            connection_id: id(1),
            database_id: String::from("(default)"),
            path: String::from("orders"),
            last_seen: NOW,
        };
        wait(firecraft_store::queries::see_names(&mut store, vec![name])).unwrap();
        let day = UsageDay {
            connection_id: id(1),
            service: Service::Firestore,
            resource: String::from("(default)"),
            day: String::from("2026-12-20"),
            counts: Vec::new(),
        };
        wait(firecraft_store::usage::save_days(&mut store, vec![day])).unwrap();
    }
    let rig = rig_on(&source, Fencing::Exclusive);
    rig.run(
        "data_views.save",
        &json!({
            "service": "firestore", "pattern": "orders", "name": "Mine",
            "view": {"view_kind": "table", "columns": "[]", "sort": "[]", "preview": "{}"},
        }),
        None,
    )
    .unwrap();
    let families = ["known_names", "usage_history", "saved_views"];
    assert_eq!(families.map(|family| rig.records(family)), [1, 1, 1]);
    for (family, left) in families.into_iter().zip([[0, 1, 1], [0, 0, 1], [0, 0, 0]]) {
        rig.run("data.clear", &json!({"family": family}), Some(family))
            .unwrap();
        assert_eq!(families.map(|family| rig.records(family)), left, "{family}");
    }
}

/// The copy kept before a migration is shown, and deleted after a confirmation that says a
/// migration that has not settled can no longer fall back to it; clearing a family deletes it
/// too, and says so beforehand (LOC-073).
#[test]
fn the_copy_kept_before_a_migration_is_shown_and_deleted_as_its_row_says() {
    covers!("LOC-073");
    let source = new_source();
    seed_history(&source, &[1]);
    let rig = rig_on(&source, Fencing::Exclusive);
    // Made once the store is open: opening removes a copy no migration needs (LOC-022).
    rig.summary();
    wait(source.kv.make_backup(None)).unwrap();
    let summary = rig.summary();
    assert_eq!(summary["copy"]["kept_for"], json!([]));
    // The size of what the copy holds (LOC-073).
    let entries = source.kv.entries(RECORDS);
    let size: usize = entries
        .iter()
        .map(|(key, value)| key.len() + value.len())
        .sum();
    assert_eq!(summary["copy"]["bytes"], json!(size));
    // A pass that deletes nothing leaves it.
    assert!(wait(source.kv.has_backup()).unwrap());

    let asked = rig
        .run("data.clear", &json!({"family": "premigration_copy"}), None)
        .unwrap_err();
    assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
    assert!(asked.fact("migration_fallback_lost").is_some());
    let asked = rig
        .run("data.clear", &json!({"family": "saved_queries"}), None)
        .unwrap_err();
    assert!(asked.fact("deletes_premigration_copy").is_some());

    let deleted = rig
        .run(
            "data.clear",
            &json!({"family": "premigration_copy"}),
            Some("premigration_copy"),
        )
        .unwrap();
    assert_eq!(deleted["removed"], 1);
    assert!(!wait(source.kv.has_backup()).unwrap());
    assert_eq!(rig.summary()["copy"], Value::Null);
    assert_eq!(listed::<QueryHistory>(&source), 1, "the data stays");

    // Clearing a family deletes a copy too; one that cannot be removed stops the clearing.
    wait(source.kv.make_backup(None)).unwrap();
    source.kv.faults().fail_next(
        FakeKvStore::REMOVE_BACKUP,
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("test.refused"),
        ),
    );
    let failed = rig
        .run(
            "data.clear",
            &json!({"family": "query_history"}),
            Some("query_history"),
        )
        .unwrap_err();
    assert_eq!(failed.code(), PREMIGRATION_NOT_REMOVED);
    assert_eq!(listed::<QueryHistory>(&source), 1, "nothing is deleted");
    rig.run(
        "data.clear",
        &json!({"family": "query_history"}),
        Some("query_history"),
    )
    .unwrap();
    assert_eq!(listed::<QueryHistory>(&source), 0);
    assert!(!wait(source.kv.has_backup()).unwrap());
    let _ = SavedQueries::SPEC;
}

/// Stores settings that keep the query history for a year, with an entry of 40 days ago, which
/// the default of 30 days would delete.
fn a_year_of_history(source: &Source) {
    {
        let rig = rig_on(source, Fencing::Exclusive);
        rig.summary();
        rig.run(
            "settings.set",
            &json!({"key": "retention.query_history_days", "value": 365}),
            Some("retention.query_history_days"),
        )
        .unwrap();
    }
    seed_history(source, &[40]);
}

/// While the settings cannot be read the defaults are shown, but no pass deletes by them, at the
/// start or on a later day, and the state says why. An export leaves the settings out instead of
/// giving the defaults as the user's. Once the user clears them, which says what goes, the
/// defaults apply (LOC-015, LOC-032, LOC-044).
#[test]
fn settings_that_cannot_be_read_delete_nothing_until_the_user_clears_them() {
    covers!("LOC-015", "LOC-032", "LOC-044");
    let source = new_source();
    a_year_of_history(&source);
    spoil_settings(&source);
    let rig = rig_on(&source, Fencing::Exclusive);
    let summary = rig.summary();
    assert_eq!(rig.records("query_history"), 1);
    assert!(summary["retention"].is_null() || summary["retention"]["removed"] == json!([]));
    let report = rig.engine.last_retention().unwrap();
    assert_eq!(report.failed, Some("retention.settings_unreadable"));
    assert!(report.is_empty());
    rig.wait(EVERY);
    assert_eq!(rig.records("query_history"), 1, "nor on the next day");

    let set = json!({"key": "retention.query_history_days", "value": 5});
    let refused = rig
        .run("settings.set", &set, Some("retention.query_history_days"))
        .unwrap_err();
    assert_eq!(refused.code(), firecraft_store::errors::RECORD_UNREADABLE);
    let refused = wait(
        rig.engine
            .retention_preview("retention.query_history_days", &json!(5)),
    )
    .unwrap_err();
    assert_eq!(refused.code(), crate::SETTINGS_UNREADABLE);

    assert_settings_left_out(&rig);

    let clear = json!({"family": "settings"});
    let asked = rig.run("data.clear", &clear, None).unwrap_err();
    assert_eq!(asked.fact("deletes_query_history"), Some(1_u64.into()));
    assert_eq!(listed::<QueryHistory>(&source), 1);
    rig.run("data.clear", &clear, Some("settings")).unwrap();
    assert_eq!(listed::<QueryHistory>(&source), 0, "as the clearing said");
    assert_eq!(rig.engine.last_retention().unwrap().failed, None);
}

/// Settings a later version wrote hold what the user chose there: nothing is deleted by this
/// build's defaults (LOC-015, LOC-022).
#[test]
fn settings_of_a_newer_version_delete_nothing() {
    covers!("LOC-015", "LOC-032");
    let source = new_source();
    seed_history(&source, &[40]);
    put_newer_settings(
        &source,
        &[(
            "retention.query_history_days",
            json!({"unit": "years", "count": 2}),
        )],
    );
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 1);
    assert_eq!(
        rig.engine.last_retention().unwrap().failed,
        Some("retention.settings_unreadable")
    );
    // The connections can still be exported, and the file says that the settings are not in it.
    assert_settings_left_out(&rig);
}

/// The export of `rig` leaves the settings out and says so (LOC-015).
fn assert_settings_left_out(rig: &Rig) {
    let exported = rig.run("settings.export", &json!({}), None).unwrap();
    assert_eq!(exported["settings_left_out"], true);
    let file: Value = serde_json::from_str(exported["contents"].as_str().unwrap()).unwrap();
    assert_eq!(file.get("settings"), None);
    assert!(file["connections"].is_array());
}

/// A stored period that does not fit its setting, such as one of another version's wider range,
/// is not taken for the default: nothing is deleted, the value stays when another setting is
/// changed, and it goes only when the user sets that setting, which is confirmed and says what
/// it deletes (LOC-015, LOC-044).
#[test]
fn a_stored_period_that_does_not_fit_deletes_nothing_and_is_kept() {
    covers!("LOC-015", "LOC-032", "LOC-044");
    let source = new_source();
    {
        let mut store = store_on(&source);
        let values = BTreeMap::from([(String::from("retention.query_history_days"), json!(4000))]);
        wait(
            store.put::<SettingsFamily>(RecordKey::Natural(Vec::new()), SettingsRecord { values }),
        )
        .unwrap();
    }
    seed_history(&source, &[40]);
    let stored = || {
        let store = store_on(&source);
        let found = wait(store.get::<SettingsFamily>(&RecordKey::Natural(Vec::new()))).unwrap();
        let Found::Present(record) = found else {
            panic!("the settings are stored");
        };
        record.values["retention.query_history_days"].clone()
    };
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 1);
    assert_eq!(
        rig.engine.last_retention().unwrap().failed,
        Some("retention.settings_unreadable")
    );
    let theme = json!({"key": "appearance.theme", "value": "dark"});
    rig.run("settings.set", &theme, None).unwrap();
    assert_eq!(stored(), json!(4000));
    assert_settings_left_out(&rig);
    assert_eq!(rig.records("query_history"), 1);

    // The default itself is a change of what is stored, and deletes.
    let set = json!({"key": "retention.query_history_days", "value": 30});
    let asked = rig.run("settings.set", &set, None).unwrap_err();
    assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
    assert_eq!(asked.fact("deletes_query_history"), Some(1_u64.into()));
    rig.run("settings.set", &set, Some("retention.query_history_days"))
        .unwrap();
    assert_eq!(stored(), json!(30));
    assert_eq!(listed::<QueryHistory>(&source), 0);
}

/// The store is given up between two batches to whoever has waited longest: a request made while
/// a pass is due is answered after at most one batch (LOC-032).
#[test]
fn a_request_that_waits_is_answered_after_at_most_one_batch() {
    covers!("LOC-032");
    let source = new_source();
    {
        let mut store = store_on(&source);
        for n in 0..720_i64 {
            let mut run = history(NOW - 29 * DAY);
            run.database_id = format!("db-{}", n / 90);
            wait(store.append::<QueryHistory>(run)).unwrap();
        }
    }
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 720);
    let held = wait(rig.engine.local().hold(StoreNeed::Open)).unwrap();
    // The daily pass comes due and waits for the store; then a request waits behind it.
    rig.wait(Duration::from_secs(2 * 24 * 60 * 60));
    let mut asked = rig
        .engine
        .by(Caller::Cli)
        .invoke("data.summary", &json!({}));
    rig.spawner.run_until_stalled();
    drop(held);
    rig.spawner.run_until_stalled();
    let summary = block_on(asked.outcome()).unwrap().unwrap();
    let left = summary["families"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["family"] == "query_history")
        .unwrap()["records"]
        .as_u64()
        .unwrap();
    assert!(
        (464..720).contains(&left),
        "answered after one batch: {left} records left"
    );
    assert_eq!(rig.records("query_history"), 0, "the pass then goes on");
}

/// A pass that removes nothing leaves the report of the one that did, and records its own time
/// apart (LOC-033, LOC-073).
#[test]
fn a_pass_that_removes_nothing_does_not_hide_what_the_one_before_removed() {
    covers!("LOC-033", "LOC-073");
    let source = new_source();
    seed_history(&source, &[40]);
    let rig = rig_on(&source, Fencing::Exclusive);
    // One command, as a run of the CLI gives: the pass at the opening removes the entry, the
    // one after the change nothing.
    let set = json!({"key": "undo.capture_items", "value": 501});
    rig.run("settings.set", &set, None).unwrap();
    assert_eq!(listed::<QueryHistory>(&source), 0);
    let first = rig.engine.last_retention().unwrap();
    let report = serde_json::to_value(&first).unwrap();
    assert_eq!(removed(&report, "query_history"), 1, "{report}");
    rig.wait(EVERY);
    let later = rig.engine.last_retention().unwrap();
    assert_eq!(later.removed, first.removed);
    assert_eq!(later.at, first.at);
    assert_eq!(later.last_pass, first.last_pass + DAY);
    // Erasing everything leaves nothing to tell.
    rig.run("data.erase_all", &json!({}), Some("erase"))
        .unwrap();
    assert_eq!(rig.engine.last_retention(), None);
}

/// A shorter retention, which deletes at once, changes and deletes nothing in the CLI without
/// its confirmation (SEC-131, LOC-044).
#[test]
fn a_shorter_retention_is_refused_in_the_cli_without_its_confirmation() {
    covers!("SEC-131", "LOC-044");
    let source = new_source();
    seed_history(&source, &[10]);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 1);
    let set = json!({"key": "retention.query_history_days", "value": 1});
    let asked = rig.run("settings.set", &set, None).unwrap_err();
    assert_eq!(asked.code(), CONFIRMATION_REQUIRED);
    assert_eq!(listed::<QueryHistory>(&source), 1);
}

/// The confirmation of a change of saved data names every family the pass deletes from, the undo
/// snapshots that go with their entries among them, and the pass deletes that and no more; an
/// import says the same (LOC-044, SEC-065).
#[test]
fn a_confirmation_names_everything_the_pass_removes_undo_snapshots_included() {
    covers!("LOC-044", "SEC-065", "SEC-131");
    let source = new_source();
    begin(&source, 10, 3);
    seed_history(&source, &[10, 1]);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("undo_snapshots"), 3);
    let contents = json!({
        "firecraft": "settings",
        "formatVersion": 2,
        "settings": {"retention.activity_days": 5},
    })
    .to_string();
    let import = json!({"contents": contents, "sections": ["settings"], "apply": false});
    let review = rig.run("settings.import", &import, None).unwrap();
    assert_eq!(removed(&review["deletes"], "undo_snapshots"), 3);
    assert_eq!(removed(&review["deletes"], "activity"), 1);
    let applied = json!({"contents": contents, "sections": ["settings"], "apply": true});
    let refused = rig.run("settings.import", &applied, None).unwrap_err();
    assert_eq!(
        refused.code(),
        crate::commands::settings::IMPORT_UNCONFIRMED
    );
    assert_eq!(refused.fact("deletes_undo_snapshots"), Some(3_u64.into()));

    let set = json!({"key": "retention.activity_days", "value": 5});
    let asked = rig.run("settings.set", &set, None).unwrap_err();
    assert_eq!(asked.fact("deletes_activity"), Some(1_u64.into()));
    assert_eq!(asked.fact("deletes_undo_snapshots"), Some(3_u64.into()));
    assert_eq!(asked.fact("deletes_query_history"), None);
    rig.run("settings.set", &set, Some("retention.activity_days"))
        .unwrap();
    assert_eq!(rig.records("activity"), 0);
    assert_eq!(rig.records("undo_snapshots"), 0);
    assert_eq!(rig.records("query_history"), 2);
    let report = serde_json::to_value(rig.engine.last_retention().unwrap()).unwrap();
    assert_eq!(removed(&report, "undo_snapshots"), 3);
}

/// What the user confirmed is what the question said. When more would go by the time they answer,
/// clearing the settings and importing them are refused, say what goes now, and delete nothing
/// (LOC-044, SEC-131).
#[test]
fn a_confirmation_of_a_smaller_deletion_deletes_nothing() {
    covers!("LOC-044", "SEC-131", "SEC-065");
    let source = new_source();
    seed_history(&source, &[40, 25]);
    let days = "retention.query_history_days";
    put_settings(&source, &[(days, json!(365))]);
    let rig = rig_on(&source, Fencing::Exclusive);
    assert_eq!(rig.records("query_history"), 2);
    let clear = json!({"family": "settings"});
    let asked = rig.run("data.clear", &clear, None).unwrap_err();
    assert_eq!(asked.fact("deletes_query_history"), Some(1_u64.into()));
    let answer = |question: &Error| {
        let shown = vec![StatedChange::cleared(question)];
        Given::of(vec![String::from("settings")], shown)
    };
    let contents = json!({
        "firecraft": "settings", "formatVersion": 2, "settings": {days: 30},
    })
    .to_string();
    let import = |apply: bool| {
        let confirmed = if apply { vec![days] } else { Vec::new() };
        json!({
            "contents": contents, "sections": ["settings"], "apply": apply, "confirmed": confirmed,
        })
    };
    let shown = |records: u64| {
        let change = SettingChange {
            key: days,
            from: json!(365),
            to: json!(30),
            weakens: true,
        };
        let report = RetentionReport {
            removed: vec![super::RemovedRecords {
                family: "query_history",
                reason: "age",
                records,
            }],
            ..RetentionReport::default()
        };
        let stated = vec![
            StatedChange::setting(&change),
            StatedChange::deleted(&report),
        ];
        Given::of(Vec::new(), stated)
    };
    let review = rig.run("settings.import", &import(false), None).unwrap();
    assert_eq!(removed(&review["deletes"], "query_history"), 1);

    // A week later the second entry is past the default as well.
    rig.wait(Duration::from_secs(7 * 24 * 60 * 60));
    let refused = rig
        .confirming("settings.import", &import(true), shown(1))
        .unwrap_err();
    assert_eq!(refused.fact("outdated"), Some(true.into()));
    assert_eq!(refused.fact("deletes_query_history"), Some(2_u64.into()));
    let again = rig
        .confirming("data.clear", &clear, answer(&asked))
        .unwrap_err();
    assert_eq!(again.code(), CONFIRMATION_REQUIRED);
    assert_eq!(again.fact("outdated"), Some(true.into()));
    assert_eq!(again.fact("deletes_query_history"), Some(2_u64.into()));
    assert_eq!(rig.records("query_history"), 2, "nothing went");

    rig.confirming("data.clear", &clear, answer(&again))
        .unwrap();
    assert_eq!(rig.records("query_history"), 0, "as the question said");
}

/// What is stored of `families`, their pointers included.
fn stored(source: &Source, families: &[&str]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut entries = source.kv.entries(RECORDS);
    entries.retain(|(key, _)| {
        let key = String::from_utf8_lossy(key);
        families
            .iter()
            .any(|id| key.starts_with(&format!("{id}/")) || key.ends_with(&format!("/{id}")))
    });
    entries
}

/// While a kind of saved data is refused, every setting of saved data can be changed and the
/// settings can be cleared: the question names what is left out, and nothing of it changes.
/// Clearing it, or what changes with it, is refused before anything is asked.
#[test]
fn a_refused_family_blocks_no_setting_and_is_refused_before_a_question() {
    covers!("LOC-023", "LOC-032", "LOC-042", "LOC-044");
    let pair: &[&str] = &["activity", "undo_snapshots"];
    // The entry of the log names snapshots, so it stays with them also where they alone are refused.
    for (refused, skipped, left, clears) in [
        (
            "query_history",
            &["query_history"][..],
            &["query_history"][..],
            "firestore.history.clear",
        ),
        (
            "usage_history",
            &["usage_history"],
            &["usage_history"],
            "usage.history.clear",
        ),
        ("activity", pair, pair, "activity.clear"),
        (
            "undo_snapshots",
            &["undo_snapshots"],
            pair,
            "activity.clear",
        ),
    ] {
        let source = new_source();
        begin(&source, 10, 2);
        seed_history(&source, &[10]);
        {
            let mut store = store_on(&source);
            let day = UsageDay {
                connection_id: id(1),
                service: Service::Firestore,
                resource: String::new(),
                day: String::from("2026-12-11"),
                counts: Vec::new(),
            };
            let key = day.record_key().unwrap();
            wait(store.put::<firecraft_store::usage::UsageHistory>(key, day)).unwrap();
        }
        let pointer = format!("_meta/g1/current/{refused}").into_bytes();
        source.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
        let rig = rig_on(&source, Fencing::Exclusive);
        rig.summary();
        let before = stored(&source, left);
        assert!(before.len() > left.len(), "{refused}");
        let fact = format!("leaves_{refused}");
        for (key, value) in [
            ("undo.capture", json!(false)),
            ("undo.capture_items", json!(10)),
            ("retention.activity_days", json!(5)),
            ("retention.query_history_days", json!(5)),
            ("retention.usage_history_days", json!(5)),
        ] {
            let set = json!({"key": key, "value": value});
            let asked = rig.run("settings.set", &set, None).unwrap_err();
            assert_eq!(asked.code(), CONFIRMATION_REQUIRED, "{refused}: {key}");
            assert_eq!(asked.fact(&fact), Some(true.into()), "{refused}: {key}");
            rig.run("settings.set", &set, Some(key)).unwrap();
            assert_eq!(stored(&source, left), before, "{refused}: {key}");
        }
        // What is read was cleaned meanwhile.
        for family in ["query_history", "usage_history", "activity"] {
            assert_eq!(
                stored(&source, &[family])
                    .iter()
                    .any(|(key, _)| { key.starts_with(format!("{family}/").as_bytes()) }),
                left.contains(&family),
                "{refused}: {family}"
            );
        }
        let report = rig.engine.last_retention().unwrap();
        assert_eq!((report.skipped, report.failed), (skipped.to_vec(), None));

        for family in left {
            let params = json!({ "family": family });
            let error = rig.run("data.clear", &params, None).unwrap_err();
            assert_eq!(error.code(), FAMILY_REFUSED, "{refused}: {family}");
        }
        let error = rig.run(clears, &json!({}), None).unwrap_err();
        assert_eq!(error.code(), FAMILY_REFUSED, "{clears}");

        let settings = json!({"family": "settings"});
        let asked = rig.run("data.clear", &settings, None).unwrap_err();
        assert_eq!(asked.code(), CONFIRMATION_REQUIRED, "{refused}");
        assert_eq!(asked.fact(&fact), Some(true.into()), "{refused}");
        rig.run("data.clear", &settings, Some("settings")).unwrap();
        assert_eq!(stored(&source, left), before, "{refused}");
    }
}
