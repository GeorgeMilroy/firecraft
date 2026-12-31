//! The record families of M2 (spec 004, section 2): their records read back, their natural keys
//! are framed apart, a plaintext not valid for version 1 is set aside, the activity log's
//! numbered records of two families are written together, and a saved fixture of every family at
//! version 1 reads (LOC-020, LOC-021, LOC-063, LOC-068, LOC-072).

use std::collections::BTreeMap;

use firecraft_ports::fakes::FakeRandom;
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text, json_value};
use serde_json::json;

use super::{Rig, run};
use crate::activity::{
    self, Activity, ActivityEntry, Counts, Effect, Intended, Outcome, SnapshotsRemoved,
    UndoSnapshot, UndoSnapshots,
};
use crate::errors::{FAMILY_REFUSED, SAME_FAMILY, WRONG_RECORD_KEY};
use crate::family::{FAMILIES, Family};
use crate::layout::{RECORDS, natural_key};
use crate::queries::{
    self, DatabaseRef, HistoryEntry, KnownName, KnownNames, QueryHistory, QueryScope, QueryTarget,
    SavedQueries, SavedQuery,
};
use crate::records::{Environment, ProjectNumber, RecordId};
use crate::store::{Fencing, Found, RecordKey, Store};
use crate::usage::{self, Apart, Source, UsageCount, UsageDay, UsageHistory};
use crate::workspace::{
    self, Direction, FilterValues, FocusedTab, PaneNode, SavedView, SavedViews, Service, Session,
    SessionTab, ViewState, WorkspaceSession,
};

/// The fixture of every family of M2 at version 1, as this build wrote it.
const FIXTURE: &str = include_str!("../../tests/fixtures/m2-families-v1.json");

fn id(n: u64) -> RecordId {
    RecordId::new(&FakeRandom::with_seed(n)).unwrap()
}

fn present<R>(found: Found<R>) -> R {
    match found {
        Found::Present(record) => record,
        _ => panic!("the record is not there"),
    }
}

fn open(rig: &Rig) -> Store {
    rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap()
}

fn view() -> ViewState {
    ViewState {
        view_kind: String::from("table"),
        columns: String::from(r#"[{"field":"name","width":120,"visible":true,"pinned":false}]"#),
        sort: String::from(r#"[{"field":"name","direction":"ascending"}]"#),
        filter: Some(String::from(r#"{"field":"status","op":"=="}"#)),
        preview: String::from(r#""none""#),
    }
}

fn session() -> WorkspaceSession {
    let tab = |n: u64, pinned| SessionTab {
        connection_id: id(1),
        database_id: Some(String::from("(default)")),
        service: Service::Firestore,
        tab_type: String::from("collection"),
        path: format!("users/u{n}/orders"),
        page_size: Some(50),
        query: Some(n),
        view: Some(view()),
        saved_view: None,
        title: None,
        pinned,
    };
    WorkspaceSession {
        panes: PaneNode::Split {
            direction: Direction::Horizontal,
            ratio: 5_000,
            first: Box::new(PaneNode::Pane {
                tabs: vec![tab(1, true), tab(2, false)],
            }),
            second: Box::new(PaneNode::Pane {
                tabs: vec![tab(3, false)],
            }),
        },
        focused: Some(FocusedTab { pane: 1, tab: 0 }),
    }
}

fn saved_query() -> SavedQuery {
    SavedQuery {
        id: id(2),
        name: String::from("Open orders"),
        folder: String::from("Reports/Daily"),
        scope: QueryScope::Databases(vec![DatabaseRef {
            connection_id: id(1),
            project_id: String::from("demo-sample"),
            database_id: String::from("(default)"),
        }]),
        target: QueryTarget::Pattern(String::from("users/{uid}/orders")),
        query: String::from(
            r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{}}"#,
        ),
    }
}

fn history_entry(time: i64) -> HistoryEntry {
    HistoryEntry {
        connection_id: id(1),
        database_id: String::from("(default)"),
        time,
        query: String::from(
            r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{}}"#,
        ),
        parameters: BTreeMap::from([(
            String::from("status"),
            String::from(r#"{"stringValue":"open"}"#),
        )]),
        wildcards: BTreeMap::from([(String::from("uid"), String::from("u1"))]),
    }
}

fn known_name(path: &str) -> KnownName {
    KnownName {
        connection_id: id(1),
        database_id: String::from("(default)"),
        path: path.to_owned(),
        last_seen: 1_766_102_400_000,
    }
}

fn entry() -> ActivityEntry {
    ActivityEntry {
        time: 1_766_102_400_000,
        connection_id: id(1),
        connection_name: String::from("Demo"),
        environment: Environment::Development,
        project_id: String::from("demo-project"),
        project_number: ProjectNumber::parse("123456789"),
        emulator: None,
        database_id: Some(String::from("(default)")),
        principal: Some(String::from("someone@example.com")),
        instance: String::from("0123456789abcdef0123456789abcdef"),
        command: String::from("firestore.documents.update"),
        effect: Effect::Write,
        parameters: String::from(r#"{"path":"users/u1","fields":["status"]}"#),
        targets: vec![String::from("users/u1")],
        target_count: 1,
        snapshots: Vec::new(),
        intended: vec![Intended {
            path: String::from("users/u1"),
            sha256: Some("0".repeat(64)),
            mask: None,
        }],
        hash_rule: Some(1),
        outcome: None,
        counts: None,
        snapshots_removed: None,
        undoes: None,
    }
}

fn snapshot(path: &str) -> UndoSnapshot {
    UndoSnapshot {
        entry: 0,
        connection_id: id(1),
        database_id: Some(String::from("(default)")),
        path: path.to_owned(),
        before: Some(format!(
            r#"{{"name":"{path}","fields":{{"status":{{"stringValue":"open"}}}},"updateTime":"2026-12-19T10:15:30.120000Z"}}"#
        )),
    }
}

fn usage_day() -> UsageDay {
    UsageDay {
        connection_id: id(1),
        service: Service::Firestore,
        resource: String::from("(default)"),
        day: String::from("2026-12-19"),
        counts: vec![
            UsageCount {
                source: Source::Interactive,
                path: Some(String::from("users")),
                group: false,
                emulator: false,
                reads: 20,
                writes: 1,
                deletes: 0,
                bytes: 4096,
                apart: Apart::default(),
            },
            UsageCount {
                source: Source::Interactive,
                path: None,
                group: false,
                emulator: false,
                reads: 3,
                writes: 0,
                deletes: 0,
                bytes: 100,
                apart: Apart::default(),
            },
        ],
    }
}

fn saved_view() -> SavedView {
    SavedView {
        service: Service::Firestore,
        pattern: String::from("users/{uid}/orders"),
        name: String::from("Open"),
        default: true,
        view: view(),
        filter_values: Some(FilterValues {
            connection_id: id(1),
            database_id: String::from("(default)"),
            values: String::from(r#"["open"]"#),
        }),
    }
}

/// Writes one record or more of every family of M2 on device 1.
fn write_fixture() -> Rig {
    let rig = Rig::new().on_device(1);
    write_m2_families(&mut open(&rig));
    rig
}

/// One record or more of every family of M2.
pub fn write_m2_families(store: &mut Store) {
    run(workspace::save_session(store, session())).unwrap();
    run(queries::save_query(store, saved_query())).unwrap();
    run(queries::record_run(store, history_entry(1_766_102_400_000))).unwrap();
    run(queries::see_names(
        store,
        vec![known_name(""), known_name("users")],
    ))
    .unwrap();
    run(activity::begin(
        store,
        entry(),
        vec![snapshot("users/u1"), snapshot("users/u2")],
    ))
    .unwrap();
    run(usage::save_days(store, vec![usage_day()])).unwrap();
    run(workspace::save_view(store, saved_view())).unwrap();
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn entries_json(rig: &Rig) -> String {
    let entries: Vec<(String, String)> = rig
        .entries()
        .iter()
        .map(|(key, value)| (to_hex(key), to_hex(value)))
        .collect();
    serde_json::to_string_pretty(&entries).unwrap()
}

#[test]
#[ignore = "prints the fixture of the families of M2 at version 1; run by hand only"]
fn print_the_m2_fixture() {
    println!("{}", entries_json(&write_fixture()));
}

/// The saved fixture is what version 1 of each family writes, byte for byte, so that a later
/// version has a store of version 1 to migrate from (LOC-021), and every record reads back.
#[test]
fn the_fixture_of_every_m2_family_at_version_1_reads() {
    covers!("LOC-021", "LOC-068", "LOC-020");
    let expected: Vec<(String, String)> = serde_json::from_str(FIXTURE).unwrap();
    let written: Vec<(String, String)> =
        serde_json::from_str(&entries_json(&write_fixture())).unwrap();
    assert_eq!(written, expected, "version 1 of a family changed");

    let rig = Rig::new().on_device(1);
    for (key, value) in &expected {
        rig.kv.tamper(RECORDS, hex(key), hex(value));
    }
    let store = open(&rig);
    for spec in crate::family::M2_FAMILIES {
        assert_eq!(
            store.current(spec.id()).unwrap().schema_version,
            1,
            "{}",
            spec.id()
        );
    }
    assert_eq!(
        present(run(workspace::load_session(&store)).unwrap()),
        session()
    );
    assert_eq!(
        present(run(store.get::<SavedQueries>(&id(2).record_key())).unwrap()),
        saved_query()
    );
    assert_eq!(
        run(queries::history_entry(&store, 1)).unwrap(),
        Some(history_entry(1_766_102_400_000))
    );
    let names = run(queries::names_under(&store, &id(1), "(default)", "", 20)).unwrap();
    assert_eq!(names, vec![known_name(""), known_name("users")]);
    let entries = run(activity::entries(&store)).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].1.snapshots, vec![1, 2]);
    let snapshots = run(store.list::<UndoSnapshots>()).unwrap().records;
    assert_eq!(snapshots.len(), 2);
    assert!(snapshots.iter().all(|listed| listed.record.entry == 1));
    assert_eq!(
        run(usage::usage_day(&store, &usage_day())).unwrap(),
        Some(usage_day())
    );
    assert_eq!(
        run(workspace::views_of(
            &store,
            Service::Firestore,
            "users/{uid}/orders"
        ))
        .unwrap(),
        vec![saved_view()]
    );
}

/// An entry that was written before the emulator's address was kept reads as one that names none, and
/// one of the real project is written as it was before (JOB-140).
#[test]
fn an_activity_entry_names_the_emulator_it_was_sent_to_or_none() {
    covers!("JOB-140", "LOC-068");
    let plain = serde_json::to_string(&entry()).unwrap();
    assert!(!plain.contains("emulator"), "{plain}");
    assert!(serde_json::from_str::<ActivityEntry>(&plain).unwrap() == entry());
    let sent = ActivityEntry {
        environment: Environment::Local,
        emulator: Some(crate::records::EmulatorHost {
            service: crate::records::EmulatorService::Firestore,
            host: String::from("127.0.0.1"),
            port: 8080,
            https: false,
        }),
        ..entry()
    };
    let rig = Rig::new().on_device(1);
    let mut store = open(&rig);
    let (number, _) = run(activity::begin(&mut store, sent.clone(), Vec::new())).unwrap();
    let kept = run(store.get::<Activity>(&RecordKey::Sequence(number))).unwrap();
    assert!(present(kept) == sent);
    assert!(!format!("{sent:?}").contains("127.0.0.1"));
}

/// Each record holds paths, names, queries or values of the user's project: a debug form of one,
/// which a log or a failed test may print, tells its kind, its numbers and its connection only.
#[test]
fn no_debug_form_of_an_m2_record_shows_a_path_a_name_or_a_value() {
    covers!("SEC-040", "SEC-041", "SEC-091");
    let id = format!("{:?}", id(1));
    assert_eq!(
        format!("{:?}", history_entry(5)),
        format!("HistoryEntry {{ connection_id: {id}, time: 5, .. }}")
    );
    assert_eq!(
        format!("{:?}", known_name("users")),
        format!("KnownName {{ connection_id: {id}, last_seen: 1766102400000, .. }}")
    );
    let mut deleted = usage_day().counts;
    deleted.truncate(1);
    assert_eq!(
        format!("{deleted:?}"),
        "[UsageCount { source: Interactive, other_paths: false, group: false, emulator: false, \
         reads: 20, writes: 1, deletes: 0, bytes: 4096, apart: Apart { estimated_reads: 0, \
         at_least: false, failed: 0, unknown: 0 } }]"
    );
    assert_eq!(
        format!("{:?}", usage_day()),
        format!(
            "UsageDay {{ connection_id: {id}, service: Firestore, day: \"2026-12-19\", \
             counts: 2, .. }}"
        )
    );
    assert_eq!(
        format!("{:?}", saved_view()),
        "SavedView { service: Firestore, default: true, .. }"
    );
    let failed = ActivityEntry {
        outcome: Some(Outcome::Failed {
            category: String::from("conflict"),
            code: String::from("google.failed_precondition"),
        }),
        ..entry()
    };
    let shown = format!("{failed:?}");
    assert!(
        shown.contains("target_count: 1, snapshots: 0, outcome: Some(Failed(conflict, google.failed_precondition))"),
        "{shown}"
    );
    assert_eq!(
        format!(
            "{:?}",
            [Outcome::Succeeded, Outcome::Cancelled, Outcome::Unknown]
        ),
        "[Succeeded, Cancelled, Unknown]"
    );
    let shown = format!(
        "{shown} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        entry().intended,
        snapshot("users/u1"),
        saved_query(),
        history_entry(5),
        known_name("users"),
        usage_day().counts,
        view(),
        saved_view().filter_values,
        session(),
    );
    assert!(shown.contains("Intended { path: \"<path>\", absent: false, masked: false }"));
    assert!(shown.contains("existed: true"));
    assert!(shown.contains("SessionTab { connection_id: "));
    for hidden in [
        "users",
        "orders",
        "status",
        "open",
        "Open",
        "Reports",
        "Demo",
        "demo-",
        "someone@",
        "(default)",
        "structuredQuery",
        "123456789",
        "stringValue",
    ] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
}

/// A plaintext with a member version 1 does not have is not a record of version 1: it is set
/// aside, as a record that fails authentication is (LOC-068, LOC-015).
#[test]
fn a_record_of_any_m2_family_with_an_unknown_member_is_refused() {
    covers!("LOC-068", "LOC-015");
    fn refuses<F: Family>(record: &F::Record) {
        let mut value = serde_json::to_value(record).unwrap();
        assert!(
            F::decode(1, &serde_json::to_vec(&value).unwrap()).is_some(),
            "{}",
            F::SPEC.id()
        );
        value
            .as_object_mut()
            .unwrap()
            .insert(String::from("unknownMember"), json!(1));
        assert!(
            F::decode(1, &serde_json::to_vec(&value).unwrap()).is_none(),
            "{}",
            F::SPEC.id()
        );
        // Nor is it a record of another version.
        assert!(
            F::decode(2, &F::encode(record).unwrap()).is_none(),
            "{}",
            F::SPEC.id()
        );
    }
    refuses::<Session>(&session());
    refuses::<SavedQueries>(&saved_query());
    refuses::<QueryHistory>(&history_entry(1));
    refuses::<KnownNames>(&known_name("users"));
    refuses::<Activity>(&entry());
    refuses::<UndoSnapshots>(&snapshot("users/u1"));
    refuses::<UsageHistory>(&usage_day());
    refuses::<SavedViews>(&saved_view());
    // A member missing is refused too, and an ID that is not a UUID version 4.
    let mut name = serde_json::to_value(known_name("users")).unwrap();
    name.as_object_mut().unwrap().remove("lastSeen");
    assert!(KnownNames::decode(1, &serde_json::to_vec(&name).unwrap()).is_none());
    let mut name = serde_json::to_value(known_name("users")).unwrap();
    name["connectionId"] = json!("not-an-id");
    assert!(KnownNames::decode(1, &serde_json::to_vec(&name).unwrap()).is_none());
}

/// Each family looked up by a natural key holds the key's parts in the members spec 004 names,
/// and its key is formed from them (LOC-068, LOC-063).
#[test]
fn a_natural_key_is_formed_from_the_members_that_hold_it() {
    covers!("LOC-068", "LOC-063");
    let name = known_name("users");
    assert_eq!(
        name.record_key().unwrap(),
        RecordKey::Natural(
            natural_key(&[
                name.connection_id.as_str().as_bytes(),
                b"(default)",
                b"users"
            ])
            .unwrap()
        )
    );
    let mut parts = Vec::new();
    for part in [&b"abc"[..], b"", b"z"] {
        parts.extend_from_slice(&u32::try_from(part.len()).unwrap().to_be_bytes());
        parts.extend_from_slice(part);
    }
    assert_eq!(natural_key(&[b"abc", b"", b"z"]).unwrap(), parts);
    let day = usage_day();
    assert_eq!(
        day.record_key().unwrap(),
        RecordKey::Natural(
            natural_key(&[
                day.connection_id.as_str().as_bytes(),
                b"firestore",
                b"(default)",
                b"2026-12-19"
            ])
            .unwrap()
        )
    );
    let view = saved_view();
    assert_eq!(
        view.record_key().unwrap(),
        RecordKey::Natural(natural_key(&[b"firestore", b"users/{uid}/orders", b"Open"]).unwrap())
    );
}

/// An entry and its snapshots are written in one batch, with numbers the store gives inside the
/// call: the entry names its snapshots' numbers, and each snapshot its entry's (JOB-120, JOB-130,
/// JOB-139, LOC-072).
#[test]
fn an_entry_and_its_snapshots_are_written_in_one_batch_naming_each_other() {
    covers!("LOC-072", "ARC-024");
    let rig = Rig::new();
    let mut store = open(&rig);
    // Numbers taken before in both families, so that each family's numbers are its own.
    run(activity::begin(&mut store, entry(), vec![snapshot("a")])).unwrap();
    let before = rig.kv.committed();
    let (number, numbers) = run(activity::begin(
        &mut store,
        entry(),
        vec![snapshot("b"), snapshot("c"), snapshot("d")],
    ))
    .unwrap();
    assert_eq!(rig.kv.committed(), before + 1);
    assert_eq!((number, numbers.clone()), (2, vec![2, 3, 4]));
    let stored = present(run(store.get::<Activity>(&RecordKey::Sequence(2))).unwrap());
    assert_eq!(stored.snapshots, numbers);
    for number in numbers {
        let snapshot =
            present(run(store.get::<UndoSnapshots>(&RecordKey::Sequence(number))).unwrap());
        assert_eq!(snapshot.entry, 2);
    }
    assert_eq!(store.highest("activity"), Some(2));
    assert_eq!(store.highest("undo_snapshots"), Some(4));
    // An entry without snapshots takes a number of its own family alone.
    let (number, numbers) = run(activity::begin(&mut store, entry(), Vec::new())).unwrap();
    assert_eq!((number, numbers), (3, Vec::new()));
    assert_eq!(store.highest("undo_snapshots"), Some(4));
    // Only two families read in order, and two of them.
    let refused =
        run(store.append_linked::<Activity, Activity>(entry(), vec![entry()], |_, _, _, _| {}))
            .unwrap_err();
    assert_eq!(refused.code(), SAME_FAMILY);
    let refused = run(store.append_linked::<Activity, KnownNames>(
        entry(),
        vec![known_name("x")],
        |_, _, _, _| {},
    ))
    .unwrap_err();
    assert_eq!(refused.code(), WRONG_RECORD_KEY);
}

/// An entry that keeps no snapshot is written while the snapshots are refused, and leaves them as
/// they are stored; one that keeps some is not written then, and none is while the log is refused
/// (SEC-055, LOC-023).
#[test]
fn an_entry_without_snapshots_needs_the_log_alone() {
    covers!("LOC-023", "SEC-055");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(activity::begin(&mut store, entry(), vec![snapshot("a")])).unwrap();
    drop(store);
    let pointer = "_meta/g1/current/undo_snapshots";
    let readable = rig.value(pointer).unwrap();
    rig.kv
        .tamper(RECORDS, pointer.as_bytes().to_vec(), vec![1, 2, 3]);
    let kept = || {
        let mut entries = rig.entries();
        entries.retain(|(key, _)| String::from_utf8_lossy(key).contains("undo_snapshots"));
        entries
    };
    let before = kept();
    assert!(before.len() > 1);

    let mut store = open(&rig);
    let (number, numbers) = run(activity::begin(&mut store, entry(), Vec::new())).unwrap();
    assert_eq!((number, numbers), (2, Vec::new()));
    let refused = run(activity::begin(&mut store, entry(), vec![snapshot("b")])).unwrap_err();
    assert_eq!(refused.code(), FAMILY_REFUSED);
    let entries = || run(activity::entries(&store)).unwrap().len();
    assert_eq!(entries(), 2);
    assert_eq!(kept(), before);
    drop(store);

    // A version that reads them again finds the snapshot, and both entries.
    rig.kv
        .tamper(RECORDS, pointer.as_bytes().to_vec(), readable);
    let store = open(&rig);
    assert_eq!(run(activity::entries(&store)).unwrap().len(), 2);
    let found = run(store.get::<UndoSnapshots>(&RecordKey::Sequence(1))).unwrap();
    assert_eq!(present(found).entry, 1);
    drop(store);

    let log = b"_meta/g1/current/activity".to_vec();
    rig.kv.tamper(RECORDS, log, vec![1, 2, 3]);
    let mut store = open(&rig);
    let refused = run(activity::begin(&mut store, entry(), Vec::new())).unwrap_err();
    assert_eq!(refused.code(), FAMILY_REFUSED);
}

/// A failed batch gives no number away: the next call is given the same ones (LOC-072).
#[test]
fn a_batch_that_fails_writes_neither_family() {
    covers!("LOC-072", "ARC-024");
    let rig = Rig::new();
    let mut store = open(&rig);
    rig.kv.faults().fail_next(
        firecraft_ports::fakes::FakeKvStore::WRITE,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.write_failed"),
        ),
    );
    assert!(run(activity::begin(&mut store, entry(), vec![snapshot("a")])).is_err());
    assert!(run(store.list::<Activity>()).unwrap().records.is_empty());
    assert!(
        run(store.list::<UndoSnapshots>())
            .unwrap()
            .records
            .is_empty()
    );
    assert_eq!(
        run(activity::begin(&mut store, entry(), vec![snapshot("a")])).unwrap(),
        (1, vec![1])
    );
}

/// An entry is completed with its outcome, and its snapshots deleted with the entries that named
/// them marked, each in one batch (JOB-120, JOB-139).
#[test]
fn an_entry_is_completed_and_marked_when_its_snapshots_are_deleted() {
    covers!("LOC-042", "ARC-024");
    let rig = Rig::new();
    let mut store = open(&rig);
    let (number, _) = run(activity::begin(
        &mut store,
        entry(),
        vec![snapshot("a"), snapshot("b")],
    ))
    .unwrap();
    let (other, _) = run(activity::begin(&mut store, entry(), Vec::new())).unwrap();
    let outcome = Outcome::Failed {
        category: String::from("conflict"),
        code: String::from("firestore.precondition_failed"),
    };
    let counts = Counts {
        changed: 1,
        failed: 1,
        skipped: 0,
    };
    assert!(
        run(activity::complete(
            &mut store,
            number,
            outcome.clone(),
            counts
        ))
        .unwrap()
    );
    // An entry that is gone is not written again.
    assert!(
        !run(activity::complete(
            &mut store,
            99,
            Outcome::Succeeded,
            counts
        ))
        .unwrap()
    );
    let before = rig.kv.committed();
    assert_eq!(run(activity::delete_every_snapshot(&mut store)).unwrap(), 2);
    assert_eq!(rig.kv.committed(), before + 1);
    assert!(
        run(store.list::<UndoSnapshots>())
            .unwrap()
            .records
            .is_empty()
    );
    let marked = present(run(store.get::<Activity>(&RecordKey::Sequence(number))).unwrap());
    assert_eq!(marked.snapshots_removed, Some(SnapshotsRemoved::Deleted));
    // Every other member is kept as stored (SEC-079).
    assert_eq!(marked.outcome, Some(outcome));
    assert_eq!(marked.counts, Some(counts));
    assert_eq!(marked.snapshots, vec![1, 2]);
    // An entry that named no snapshot is not marked.
    let unmarked = present(run(store.get::<Activity>(&RecordKey::Sequence(other))).unwrap());
    assert_eq!(unmarked.snapshots_removed, None);
}

/// Clearing the activity log clears its snapshots in the same batch, and clearing the snapshots
/// marks the entries (LOC-042, JOB-123, JOB-139).
#[test]
fn clearing_the_log_takes_its_snapshots_and_clearing_the_snapshots_marks_the_entries() {
    covers!("LOC-042", "ARC-024");
    let rig = Rig::new();
    let mut store = open(&rig);
    let (number, _) = run(activity::begin(&mut store, entry(), vec![snapshot("a")])).unwrap();
    let marks = activity::removal(
        &run(activity::entries(&store)).unwrap(),
        &run(store.sequences::<UndoSnapshots>()).unwrap(),
        SnapshotsRemoved::Deleted,
    )
    .0;
    let before = rig.kv.committed();
    assert_eq!(
        run(store.clear_with::<Activity, UndoSnapshots>(marks, false)).unwrap(),
        (0, 1)
    );
    assert_eq!(rig.kv.committed(), before + 1);
    let marked = present(run(store.get::<Activity>(&RecordKey::Sequence(number))).unwrap());
    assert_eq!(marked.snapshots_removed, Some(SnapshotsRemoved::Deleted));
    run(activity::begin(&mut store, entry(), vec![snapshot("b")])).unwrap();
    assert_eq!(
        run(store.clear_with::<Activity, UndoSnapshots>(Vec::new(), true)).unwrap(),
        (2, 1)
    );
    assert!(run(store.list::<Activity>()).unwrap().records.is_empty());
    assert!(
        run(store.list::<UndoSnapshots>())
            .unwrap()
            .records
            .is_empty()
    );
    // Numbers go on from the highest ever given (LOC-072).
    assert_eq!(
        run(activity::begin(&mut store, entry(), vec![snapshot("c")])).unwrap(),
        (3, vec![3])
    );
}

/// A run equal to the newest of its connection and database updates that entry's time instead
/// of adding one (FS-055).
#[test]
fn the_same_run_again_updates_the_newest_entry() {
    covers!("LOC-063");
    let rig = Rig::new();
    let mut store = open(&rig);
    assert_eq!(
        run(queries::record_run(&mut store, history_entry(1))).unwrap(),
        1
    );
    assert_eq!(
        run(queries::record_run(&mut store, history_entry(2))).unwrap(),
        1
    );
    assert_eq!(
        run(queries::history_entry(&store, 1))
            .unwrap()
            .unwrap()
            .time,
        2
    );
    let mut other = history_entry(3);
    other.wildcards.clear();
    assert_eq!(run(queries::record_run(&mut store, other)).unwrap(), 2);
    assert_eq!(
        run(queries::record_run(&mut store, history_entry(4))).unwrap(),
        3
    );
}

/// A saved query keeps its folder, and an entry of its scope the project it was saved for; both
/// are left out of a record that has none, which reads back as it was written.
#[test]
fn a_saved_query_keeps_its_folder_and_the_projects_of_its_scope() {
    covers!("FS-056", "FS-212");
    let mut bare = saved_query();
    bare.folder.clear();
    bare.scope = QueryScope::Databases(vec![DatabaseRef {
        connection_id: id(1),
        project_id: String::new(),
        database_id: String::from("(default)"),
    }]);
    let written = serde_json::to_value(&bare).unwrap();
    assert!(written.get("folder").is_none());
    assert!(written["scope"]["databases"][0].get("projectId").is_none());
    assert_eq!(round_trip::<SavedQueries>(&bare), bare);
    let mut full = saved_query();
    full.folder = String::from("Reports/Daily");
    full.scope = QueryScope::Databases(vec![DatabaseRef {
        connection_id: id(1),
        project_id: String::from("demo-project"),
        database_id: String::from("(default)"),
    }]);
    let written = serde_json::to_value(&full).unwrap();
    assert_eq!(written["folder"], "Reports/Daily");
    assert_eq!(
        written["scope"]["databases"][0]["projectId"],
        "demo-project"
    );
    assert_eq!(round_trip::<SavedQueries>(&full), full);
}

/// A saved query is replaced and deleted by its ID, and a saved view by its service, pattern and
/// name.
#[test]
fn saved_queries_and_views_are_replaced_by_their_keys() {
    covers!("LOC-063", "LOC-068");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::save_query(&mut store, saved_query())).unwrap();
    let mut renamed = saved_query();
    renamed.name = String::from("Renamed");
    run(queries::save_query(&mut store, renamed.clone())).unwrap();
    let listed = run(store.list::<SavedQueries>()).unwrap().records;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].record, renamed);
    run(queries::delete_query(&mut store, &renamed.id)).unwrap();
    assert!(
        run(store.list::<SavedQueries>())
            .unwrap()
            .records
            .is_empty()
    );

    run(workspace::save_view(&mut store, saved_view())).unwrap();
    let mut layout = saved_view();
    layout.name = String::new();
    layout.filter_values = None;
    run(workspace::save_view(&mut store, layout.clone())).unwrap();
    let mut replaced = saved_view();
    replaced.default = false;
    run(workspace::save_view(&mut store, replaced.clone())).unwrap();
    assert_eq!(
        run(workspace::views_of(
            &store,
            Service::Firestore,
            "users/{uid}/orders"
        ))
        .unwrap(),
        vec![layout, replaced]
    );
}

fn record_id() -> impl Strategy<Value = RecordId> {
    any::<u64>().prop_map(id)
}

fn text() -> impl Strategy<Value = String> {
    hostile_text(12)
}

fn known_names() -> impl Strategy<Value = KnownName> {
    (record_id(), text(), text(), any::<i64>()).prop_map(
        |(connection_id, database_id, path, last_seen)| KnownName {
            connection_id,
            database_id,
            path,
            last_seen,
        },
    )
}

fn entries() -> impl Strategy<Value = ActivityEntry> {
    (
        (
            any::<i64>(),
            record_id(),
            text(),
            text(),
            prop::option::of(text()),
        ),
        (
            text(),
            text(),
            prop::collection::vec(text(), 0..3),
            any::<u64>(),
        ),
        (
            prop::collection::vec(any::<u64>(), 0..4),
            prop::collection::vec((text(), prop::option::of("[0-9a-f]{64}")), 0..3),
            prop::option::of(any::<u32>()),
            prop::option::of(prop::sample::select(vec![
                Outcome::Succeeded,
                Outcome::Cancelled,
                Outcome::Unknown,
                Outcome::Failed {
                    category: String::from("conflict"),
                    code: String::from("x.y"),
                },
            ])),
            prop::option::of((any::<u64>(), any::<u64>(), any::<u64>())),
            prop::option::of(prop::sample::select(vec![
                SnapshotsRemoved::Expired,
                SnapshotsRemoved::Deleted,
            ])),
        ),
    )
        .prop_map(
            |(
                (time, connection_id, name, project, database),
                (instance, parameters, targets, target_count),
                (snapshots, intended, hash_rule, outcome, counts, removed),
            )| ActivityEntry {
                time,
                connection_id,
                connection_name: name,
                environment: Environment::Production,
                project_id: project,
                project_number: None,
                emulator: None,
                database_id: database,
                principal: None,
                instance,
                command: String::from("firestore.documents.delete"),
                effect: Effect::Destructive,
                parameters,
                targets,
                target_count,
                snapshots,
                intended: intended
                    .into_iter()
                    .map(|(path, sha256)| Intended {
                        path,
                        sha256,
                        mask: None,
                    })
                    .collect(),
                hash_rule,
                outcome,
                counts: counts.map(|(changed, failed, skipped)| Counts {
                    changed,
                    failed,
                    skipped,
                }),
                snapshots_removed: removed,
                undoes: None,
            },
        )
}

fn round_trip<F: Family>(record: &F::Record) -> F::Record {
    F::decode(1, &F::encode(record).unwrap()).expect("the record reads back")
}

proptest! {
    #![proptest_config(config(64))]

    /// Any record of the families of M2 reads back equal (LOC-068).
    #[test]
    fn any_record_of_an_m2_family_reads_back_equal(
        name in known_names(),
        entry in entries(),
        path in text(),
        before in prop::option::of(json_value(3).prop_map(|value| value.to_string())),
        query in json_value(3),
        parameters in prop::collection::btree_map(text(), text(), 0..3),
        wildcards in prop::collection::btree_map(text(), text(), 0..3),
        ratio in 0_u16..=10_000,
        counts in prop::collection::vec((prop::option::of(text()), any::<u64>()), 0..3),
    ) {
        covers!(P: "LOC-068");
        prop_assert_eq!(round_trip::<KnownNames>(&name), name.clone());
        prop_assert_eq!(round_trip::<Activity>(&entry), entry);
        let snapshot = UndoSnapshot {
            entry: 7,
            connection_id: name.connection_id.clone(),
            database_id: None,
            path: path.clone(),
            before,
        };
        prop_assert_eq!(round_trip::<UndoSnapshots>(&snapshot), snapshot);
        let run = HistoryEntry {
            connection_id: name.connection_id.clone(),
            database_id: path.clone(),
            time: name.last_seen,
            query: query.to_string(),
            parameters,
            wildcards,
        };
        prop_assert_eq!(round_trip::<QueryHistory>(&run), run);
        let saved = SavedQuery {
            id: name.connection_id.clone(),
            name: path.clone(),
            folder: path.clone(),
            scope: QueryScope::Connection(name.connection_id.clone()),
            target: QueryTarget::CollectionGroup(path.clone()),
            query: query.to_string(),
        };
        prop_assert_eq!(round_trip::<SavedQueries>(&saved), saved);
        let day = UsageDay {
            connection_id: name.connection_id.clone(),
            service: Service::Database,
            resource: path.clone(),
            day: String::from("2026-01-31"),
            counts: counts
                .into_iter()
                .map(|(path, reads)| UsageCount {
                    source: Source::Job,
                    group: path.is_some() && reads % 2 == 1,
                    emulator: reads % 3 == 0,
                    path,
                    reads,
                    writes: reads / 2,
                    deletes: 0,
                    bytes: reads,
                    apart: Apart {
                        estimated_reads: reads / 3,
                        at_least: reads % 5 == 0,
                        failed: reads % 7,
                        unknown: reads % 2,
                    },
                })
                .collect(),
        };
        prop_assert_eq!(round_trip::<UsageHistory>(&day), day);
        let mut view = saved_view();
        view.pattern = path.clone();
        view.view.columns = query.to_string();
        prop_assert_eq!(round_trip::<SavedViews>(&view), view);
        let mut session = session();
        if let PaneNode::Split { ratio: kept, .. } = &mut session.panes {
            *kept = ratio;
        }
        prop_assert_eq!(round_trip::<Session>(&session), session);
    }

    /// Distinct parts give distinct natural keys, however the parts' bytes are split (spec 004,
    /// section 2; LOC-063).
    #[test]
    fn distinct_parts_give_distinct_natural_keys(
        a in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..6), 1..5),
        b in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..6), 1..5),
    ) {
        covers!(P: "LOC-063");
        let key = |parts: &[Vec<u8>]| {
            natural_key(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap()
        };
        prop_assert_eq!(a == b, key(&a) == key(&b));
    }

    /// Two known names, usage days or saved views with distinct key members have distinct keys.
    #[test]
    fn distinct_key_members_give_distinct_record_keys(a in known_names(), b in known_names()) {
        covers!(P: "LOC-063");
        let same = a.connection_id == b.connection_id
            && a.database_id == b.database_id
            && a.path == b.path;
        prop_assert_eq!(same, a.record_key().unwrap() == b.record_key().unwrap());
        let view = |name: &KnownName| SavedView {
            pattern: name.database_id.clone(),
            name: name.path.clone(),
            ..saved_view()
        };
        prop_assert_eq!(
            a.database_id == b.database_id && a.path == b.path,
            view(&a).record_key().unwrap() == view(&b).record_key().unwrap()
        );
    }
}

/// Every family of M2 can be listed in a store that holds records of each, and the store
/// written by one instance is read by the next (LOC-020).
#[test]
fn each_m2_family_is_written_and_read_by_the_next_instance() {
    covers!("LOC-020", "LOC-063");
    let rig = write_fixture();
    let store = open(&rig);
    for spec in crate::family::M2_FAMILIES {
        let current = store.current(spec.id()).unwrap();
        assert_eq!(current.generation, 1, "{}", spec.id());
    }
}

/// A day saved before estimates and failed writes were kept is read, and one without them is
/// saved as it was then.
#[test]
fn a_day_without_what_is_counted_apart_is_read_and_saved_as_before() {
    covers!("LOC-068", "PRD-051");
    let mut day = usage_day();
    let old = serde_json::json!({
        "source": "interactive", "path": "users", "group": false, "emulator": false,
        "reads": 20, "writes": 1, "deletes": 0, "bytes": 4096
    });
    day.counts.truncate(1);
    assert_eq!(serde_json::to_value(&day.counts[0]).unwrap(), old);
    assert_eq!(
        serde_json::from_value::<UsageCount>(old).unwrap(),
        day.counts[0]
    );
}
