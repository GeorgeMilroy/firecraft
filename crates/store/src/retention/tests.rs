//! Retention (LOC-032) and the size limit (LOC-033) with the fake clock: what a pass deletes,
//! what it never deletes, what it leaves below the root of the origin (SEC-079), the copy kept
//! before a migration (LOC-073), and the numbers given after it (LOC-072).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: times and sizes of a few days and mebibytes"
)]

use firecraft_model::UtcTime;
use firecraft_ports::KvStore;
use firecraft_ports::fakes::{FakeKvStore, FakeRandom};
use firecraft_testkit::covers;

use super::{BATCH, Pass, Place, Policy, Reason, Removal, Report, preview};
use crate::activity::{
    self, Activity, ActivityEntry, Effect, SnapshotsRemoved, UndoSnapshot, UndoSnapshots,
};
use crate::errors::PREMIGRATION_NOT_REMOVED;
use crate::family::{FAMILIES, FamilySpec};
use crate::queries::{self, HistoryEntry, KnownName, KnownNames, QueryHistory, SavedQueries};
use crate::records::{Environment, RecordId};
use crate::store::{FamilyStatus, Fencing, Found, RecordKey, Store};
use crate::tests::{Rig, run};
use crate::usage::{self, UsageDay, UsageHistory};
use crate::workspace::Service;

const DAY: i64 = 86_400_000;

/// 2026-12-21T00:00:00Z.
const NOW: i64 = 1_797_811_200_000;

fn now() -> UtcTime {
    UtcTime::from_millis_since_epoch(NOW)
}

fn id(n: u64) -> RecordId {
    RecordId::new(&FakeRandom::with_seed(n)).unwrap()
}

fn open(rig: &Rig) -> Store {
    rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap()
}

fn history(connection: u64, database: &str, time: i64) -> HistoryEntry {
    HistoryEntry {
        connection_id: id(connection),
        database_id: database.to_owned(),
        time,
        query: format!(r#"{{"n":{time}}}"#),
        parameters: std::collections::BTreeMap::new(),
        wildcards: std::collections::BTreeMap::new(),
    }
}

fn name(path: &str, last_seen: i64) -> KnownName {
    KnownName {
        connection_id: id(1),
        database_id: String::from("(default)"),
        path: path.to_owned(),
        last_seen,
    }
}

fn day(text: &str) -> UsageDay {
    UsageDay {
        connection_id: id(1),
        service: Service::Firestore,
        resource: String::new(),
        day: text.to_owned(),
        counts: Vec::new(),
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
        target_count: 0,
        snapshots: Vec::new(),
        intended: Vec::new(),
        hash_rule: None,
        outcome: None,
        counts: None,
        snapshots_removed: None,
        undoes: None,
    }
}

fn snapshot(bytes: usize) -> UndoSnapshot {
    UndoSnapshot {
        entry: 0,
        connection_id: id(1),
        database_id: None,
        path: String::from("items/a"),
        before: Some("x".repeat(bytes)),
    }
}

fn begin(store: &mut Store, time: i64, snapshots: usize, bytes: usize) -> (u64, Vec<u64>) {
    run(activity::begin(
        store,
        entry(time),
        (0..snapshots).map(|_| snapshot(bytes)).collect(),
    ))
    .unwrap()
}

fn numbers<F: crate::family::Family>(store: &Store) -> Vec<u64> {
    run(store.list::<F>())
        .unwrap()
        .records
        .into_iter()
        .filter_map(|listed| listed.sequence)
        .collect()
}

/// How many readable records `F` holds.
fn count<F: crate::family::Family>(store: &Store) -> usize {
    run(store.list::<F>()).unwrap().records.len()
}

fn pass(store: &mut Store, policy: Policy, place: Place) -> Report {
    run(Pass::new(policy, place).run(store, now())).unwrap()
}

fn removed(report: &Report, family: &str, reason: Reason) -> u64 {
    report
        .removed
        .iter()
        .filter(|removal| removal.family == family && removal.reason == reason)
        .map(|removal| removal.records)
        .sum()
}

#[test]
fn query_history_goes_after_its_days_and_beyond_its_items_per_connection_and_database() {
    covers!("LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    // Exactly 30 days old is kept; a millisecond more is not.
    run(queries::record_run(
        &mut store,
        history(1, "a", NOW - 30 * DAY - 1),
    ))
    .unwrap();
    run(queries::record_run(
        &mut store,
        history(1, "a", NOW - 30 * DAY),
    ))
    .unwrap();
    // Twelve of one database and three of another, with ten kept of each.
    for n in 0..12 {
        run(queries::record_run(
            &mut store,
            history(1, "b", NOW - DAY + n),
        ))
        .unwrap();
    }
    for n in 0..3 {
        run(queries::record_run(
            &mut store,
            history(2, "b", NOW - DAY + n),
        ))
        .unwrap();
    }
    let policy = Policy {
        query_history_items: 10,
        ..Policy::default()
    };
    let report = pass(&mut store, policy, Place::Root);
    assert_eq!(removed(&report, "query_history", Reason::Age), 1);
    assert_eq!(removed(&report, "query_history", Reason::Items), 2);
    let kept = numbers::<QueryHistory>(&store);
    // The first (too old) and the two oldest of the twelve go.
    assert_eq!(kept.len(), 17 - 3);
    assert!(!kept.contains(&1) && !kept.contains(&3) && !kept.contains(&4));
    assert!(kept.contains(&2) && kept.contains(&5));
    // A second pass finds nothing more.
    assert!(pass(&mut store, policy, Place::Root).is_empty());
}

#[test]
fn known_names_and_usage_days_go_once_older_than_their_days() {
    covers!("LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(
        &mut store,
        vec![name("old", NOW - 31 * DAY), name("kept", NOW - 30 * DAY)],
    ))
    .unwrap();
    // NOW is 2026-12-21T00:00Z: 30 days before is 2026-11-21, kept whole; the day before goes.
    run(usage::save_days(
        &mut store,
        vec![day("2026-11-20"), day("2026-11-21"), day("2026-12-21")],
    ))
    .unwrap();
    let report = pass(&mut store, Policy::default(), Place::Root);
    assert_eq!(removed(&report, "known_names", Reason::Age), 1);
    assert_eq!(removed(&report, "usage_history", Reason::Age), 1);
    let names: Vec<String> = run(store.list::<KnownNames>())
        .unwrap()
        .records
        .into_iter()
        .map(|listed| listed.record.path)
        .collect();
    assert_eq!(names, ["kept"]);
    let mut days: Vec<String> = run(store.list::<UsageHistory>())
        .unwrap()
        .records
        .into_iter()
        .map(|listed| listed.record.day)
        .collect();
    days.sort();
    assert_eq!(days, ["2026-11-21", "2026-12-21"]);
}

#[test]
fn a_usage_day_is_over_only_once_it_is_over_in_the_earliest_time_zone_when_the_system_s_is_not_known()
 {
    covers!("LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(usage::save_days(&mut store, vec![day("2026-11-20")])).unwrap();
    // At 2026-12-21T06:00Z the day 30 days back is 2026-11-21 in UTC, but 2026-11-20 at
    // UTC−12, where 2026-11-20 is not yet more than 30 days ago.
    let early = UtcTime::from_millis_since_epoch(NOW + DAY / 4);
    let unknown = Policy {
        offset_minutes: None,
        ..Policy::default()
    };
    let report = run(Pass::new(unknown, Place::Root).run(&mut store, early)).unwrap();
    assert!(report.is_empty());
    let report = run(Pass::new(Policy::default(), Place::Root).run(&mut store, early)).unwrap();
    assert_eq!(removed(&report, "usage_history", Reason::Age), 1);
}

#[test]
fn an_old_entry_goes_with_its_snapshots_in_one_batch() {
    covers!("LOC-032", "JOB-123", "ARC-024");
    let rig = Rig::new();
    let mut store = open(&rig);
    let (old, old_snapshots) = begin(&mut store, NOW - 31 * DAY, 2, 10);
    let (kept, kept_snapshots) = begin(&mut store, NOW - 29 * DAY, 1, 10);
    let before = rig.kv.committed();
    let report = pass(&mut store, Policy::default(), Place::Root);
    assert_eq!(rig.kv.committed(), before + 1);
    assert_eq!(removed(&report, "activity", Reason::Age), 1);
    assert_eq!(removed(&report, "undo_snapshots", Reason::Age), 2);
    assert_eq!(numbers::<Activity>(&store), [kept]);
    assert_eq!(numbers::<UndoSnapshots>(&store), kept_snapshots);
    assert!(!numbers::<Activity>(&store).contains(&old));
    assert!(old_snapshots.iter().all(|n| !kept_snapshots.contains(n)));
}

#[test]
fn the_oldest_entries_beyond_the_activity_size_go_counted_with_their_snapshots() {
    covers!("LOC-032", "JOB-123");
    let rig = Rig::new();
    let mut store = open(&rig);
    // Ten entries of about 0.22 MiB each with their snapshot: 1 MiB keeps the newest four.
    for n in 0..10 {
        begin(&mut store, NOW - DAY + n, 1, 220 * 1024);
    }
    let policy = Policy {
        activity_mib: 1,
        ..Policy::default()
    };
    let report = pass(&mut store, policy, Place::Root);
    assert_eq!(removed(&report, "activity", Reason::ActivitySize), 6);
    assert_eq!(removed(&report, "undo_snapshots", Reason::ActivitySize), 6);
    assert_eq!(numbers::<Activity>(&store), [7, 8, 9, 10]);
    assert_eq!(numbers::<UndoSnapshots>(&store), [7, 8, 9, 10]);
}

#[test]
fn the_size_limit_removes_the_oldest_snapshots_first_marks_their_entries_and_never_another_family()
{
    covers!("LOC-033", "JOB-139");
    let rig = Rig::new();
    let mut store = open(&rig);
    // Saved data of other families, which the size limit never deletes.
    run(queries::save_query(
        &mut store,
        queries::SavedQuery {
            id: id(9),
            name: String::from("q"),
            folder: String::new(),
            scope: queries::QueryScope::All,
            target: queries::QueryTarget::CollectionGroup(String::from("c")),
            query: "y".repeat(5 * 1024 * 1024),
        },
    ))
    .unwrap();
    run(queries::record_run(&mut store, history(1, "a", NOW))).unwrap();
    for n in 0..20 {
        begin(&mut store, NOW - DAY + n, 1, 100 * 1024);
    }
    let size = run(store.stored_bytes()).unwrap();
    // A limit whose 90% the store has reached.
    let limit_mib = u32::try_from(size * 10 / 9 / (1024 * 1024)).unwrap();
    let policy = Policy {
        size_limit_mib: limit_mib,
        ..Policy::default()
    };
    let low = u64::from(limit_mib) * 1024 * 1024 * 8 / 10;
    let report = pass(&mut store, policy, Place::Root);
    let snapshots_gone = removed(&report, "undo_snapshots", Reason::SizeLimit);
    assert!(snapshots_gone > 0);
    assert_eq!(report.marked, snapshots_gone);
    assert!(run(store.stored_bytes()).unwrap() < low || report.still_full);
    // The oldest entries' snapshots went first, each entry marked expired, and kept.
    let entries = run(activity::entries(&store)).unwrap();
    assert_eq!(entries.len(), 20);
    let gone = usize::try_from(snapshots_gone).unwrap();
    for (index, (_, entry)) in entries.iter().enumerate() {
        let expected = (index < gone).then_some(SnapshotsRemoved::Expired);
        assert_eq!(entry.snapshots_removed, expected, "entry {index}");
    }
    assert_eq!(run(store.list::<SavedQueries>()).unwrap().records.len(), 1);
    assert_eq!(run(store.list::<QueryHistory>()).unwrap().records.len(), 1);
}

#[test]
fn the_size_limit_removes_the_oldest_entries_once_no_snapshot_is_left() {
    covers!("LOC-033");
    let rig = Rig::new();
    let mut store = open(&rig);
    for n in 0..10 {
        // Entries without snapshots, padded by their parameters.
        let mut big = entry(NOW - DAY + n);
        big.parameters = "z".repeat(300 * 1024);
        run(activity::begin(&mut store, big, Vec::new())).unwrap();
    }
    let size = run(store.stored_bytes()).unwrap();
    let limit_mib = u32::try_from(size * 10 / 9 / (1024 * 1024)).unwrap();
    let report = pass(
        &mut store,
        Policy {
            size_limit_mib: limit_mib,
            ..Policy::default()
        },
        Place::Root,
    );
    let gone = removed(&report, "activity", Reason::SizeLimit);
    assert!(gone > 0);
    let kept = numbers::<Activity>(&store);
    // The oldest went.
    assert_eq!(kept.first(), Some(&(gone + 1)));
    assert!(run(store.stored_bytes()).unwrap() < u64::from(limit_mib) * 1024 * 1024 * 8 / 10);
}

#[test]
fn below_the_root_the_history_waits_and_only_entries_without_snapshots_go() {
    covers!("LOC-032", "LOC-033");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::record_run(
        &mut store,
        history(1, "a", NOW - 40 * DAY),
    ))
    .unwrap();
    run(queries::see_names(
        &mut store,
        vec![name("old", NOW - 40 * DAY)],
    ))
    .unwrap();
    let (with, with_snapshots) = begin(&mut store, NOW - 40 * DAY, 1, 10);
    let (without, _) = begin(&mut store, NOW - 40 * DAY, 0, 10);
    let report = pass(&mut store, Policy::default(), Place::BelowRoot);
    // Known names hold no remote data: as anywhere.
    assert_eq!(removed(&report, "known_names", Reason::Age), 1);
    assert_eq!(removed(&report, "query_history", Reason::Age), 0);
    assert_eq!(removed(&report, "activity", Reason::Age), 1);
    assert_eq!(numbers::<QueryHistory>(&store).len(), 1);
    assert_eq!(numbers::<Activity>(&store), [with]);
    assert_eq!(numbers::<UndoSnapshots>(&store), with_snapshots);
    assert!(!numbers::<Activity>(&store).contains(&without));
    // The size limit below the root deletes no snapshot and no entry that keeps one.
    let report = pass(
        &mut store,
        Policy {
            size_limit_mib: 0,
            ..Policy::default()
        },
        Place::BelowRoot,
    );
    assert!(report.is_empty());
    assert!(report.still_full);
    assert_eq!(numbers::<UndoSnapshots>(&store), with_snapshots);
}

#[test]
fn below_the_root_the_activity_size_counts_entries_alone() {
    covers!("LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    // Two entries without snapshots of about 0.4 MiB, and one with 2 MiB of snapshots, which
    // counts alone below the root and waits.
    begin(&mut store, NOW - DAY, 4, 512 * 1024);
    for n in 0..2 {
        let mut big = entry(NOW - DAY + n);
        big.parameters = "z".repeat(400 * 1024);
        run(activity::begin(&mut store, big, Vec::new())).unwrap();
    }
    let policy = Policy {
        activity_mib: 1,
        ..Policy::default()
    };
    assert!(pass(&mut store, policy, Place::BelowRoot).is_empty());
    // At the root, the entry with its snapshots is counted with them, and goes.
    let report = pass(&mut store, policy, Place::Root);
    assert_eq!(removed(&report, "activity", Reason::ActivitySize), 1);
    assert_eq!(removed(&report, "undo_snapshots", Reason::ActivitySize), 4);
}

#[test]
fn below_the_root_no_pass_is_made_while_the_copy_exists() {
    covers!("LOC-073");
    let rig = Rig::fenced();
    let mut store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(queries::see_names(
        &mut store,
        vec![name("old", NOW - 40 * DAY)],
    ))
    .unwrap();
    begin(&mut store, NOW - 40 * DAY, 0, 10);
    // A condition that holds in every store: a key the store never writes is absent.
    let always = firecraft_ports::Precondition {
        table: crate::layout::RECORDS,
        key: b"not a store key".to_vec(),
        expected: None,
    };
    run(rig.kv.make_backup(Some(always))).unwrap();
    let report = pass(&mut store, Policy::default(), Place::BelowRoot);
    assert!(report.waits_for_root);
    assert!(report.is_empty());
    assert_eq!(count::<KnownNames>(&store), 1);
    assert_eq!(numbers::<Activity>(&store).len(), 1);
    assert!(run(rig.kv.has_backup()).unwrap());
    let preview = run(preview(&store, now(), &Policy::default(), Place::BelowRoot)).unwrap();
    assert!(preview.waits_for_root && preview.is_empty());
}

#[test]
fn a_pass_that_deletes_removes_the_copy_and_one_that_deletes_nothing_leaves_it() {
    covers!("LOC-073", "LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(&mut store, vec![name("kept", NOW)])).unwrap();
    run(rig.kv.make_backup(None)).unwrap();
    let report = pass(&mut store, Policy::default(), Place::Root);
    assert!(report.is_empty() && !report.copy_removed);
    assert!(run(rig.kv.has_backup()).unwrap());
    run(queries::see_names(
        &mut store,
        vec![name("old", NOW - 40 * DAY)],
    ))
    .unwrap();
    let report = pass(&mut store, Policy::default(), Place::Root);
    assert!(report.copy_removed);
    assert!(!run(rig.kv.has_backup()).unwrap());
}

#[test]
fn a_copy_that_cannot_be_removed_stops_the_deletion_with_nothing_deleted() {
    covers!("LOC-073");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(
        &mut store,
        vec![name("old", NOW - 40 * DAY)],
    ))
    .unwrap();
    run(rig.kv.make_backup(None)).unwrap();
    rig.kv.faults().fail_next(
        FakeKvStore::REMOVE_BACKUP,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.remove_failed"),
        ),
    );
    let error = run(Pass::new(Policy::default(), Place::Root).run(&mut store, now())).unwrap_err();
    assert_eq!(error.code(), PREMIGRATION_NOT_REMOVED);
    assert_eq!(count::<KnownNames>(&store), 1);
    assert!(run(rig.kv.has_backup()).unwrap());
    // The next pass makes it.
    pass(&mut store, Policy::default(), Place::Root);
    assert_eq!(count::<KnownNames>(&store), 0);
    assert!(!run(rig.kv.has_backup()).unwrap());
}

#[test]
fn a_preview_says_what_a_pass_will_delete_and_deletes_nothing() {
    covers!("LOC-044", "LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    begin(&mut store, NOW - 10 * DAY, 2, 10);
    begin(&mut store, NOW - 2 * DAY, 0, 10);
    let shorter = Policy {
        activity_days: 5,
        ..Policy::default()
    };
    let before = rig.entries();
    let said = run(preview(&store, now(), &shorter, Place::Root)).unwrap();
    assert_eq!(rig.entries(), before);
    assert_eq!(
        said.removed,
        [
            Removal {
                family: "activity",
                reason: Reason::Age,
                records: 1
            },
            Removal {
                family: "undo_snapshots",
                reason: Reason::Age,
                records: 2
            }
        ]
    );
    let made = pass(&mut store, shorter, Place::Root);
    assert_eq!(made.removed, said.removed);
}

#[test]
fn an_unreadable_record_is_never_deleted_by_a_pass() {
    covers!("LOC-015", "LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    begin(&mut store, NOW - 40 * DAY, 0, 10);
    // The record's bytes are changed outside FireCraft: it fails authentication.
    let key = rig
        .keys_text()
        .into_iter()
        .find(|key| key.starts_with("activity/g1/"))
        .unwrap();
    let mut value = rig.value(&key).unwrap();
    let last = value.len() - 1;
    value[last] ^= 1;
    rig.kv
        .tamper(crate::layout::RECORDS, key.clone().into_bytes(), value);
    let report = pass(&mut store, Policy::default(), Place::Root);
    assert!(report.is_empty());
    assert!(rig.value(&key).is_some());
}

/// Every record of a family read in order deleted by retention, by the size limit and by
/// clearing, then one added: it takes the number after the highest ever given (LOC-072).
#[test]
fn after_retention_the_size_limit_or_clearing_a_new_entry_takes_the_number_after_the_highest() {
    covers!("LOC-072", "LOC-032", "LOC-033", "LOC-042");
    for way in ["retention", "size_limit", "clear"] {
        let rig = Rig::new();
        let mut store = open(&rig);
        for n in 0..3 {
            let mut big = entry(NOW - 40 * DAY + n);
            big.parameters = "z".repeat(100 * 1024);
            run(activity::begin(&mut store, big, Vec::new())).unwrap();
        }
        match way {
            "retention" => {
                pass(&mut store, Policy::default(), Place::Root);
            }
            "size_limit" => {
                let policy = Policy {
                    activity_days: 365,
                    size_limit_mib: 0,
                    ..Policy::default()
                };
                pass(&mut store, policy, Place::Root);
            }
            _ => {
                run(store.clear_with::<Activity, UndoSnapshots>(Vec::new(), true)).unwrap();
            }
        }
        assert!(numbers::<Activity>(&store).is_empty(), "{way}");
        assert_eq!(begin(&mut store, NOW, 0, 0).0, 4, "{way}");
        drop(store);
        let mut store = open(&rig);
        assert_eq!(begin(&mut store, NOW, 0, 0).0, 5, "{way}");
    }
}

#[test]
fn a_mark_keeps_every_other_member_of_the_entry_as_stored() {
    covers!("JOB-139", "LOC-033");
    let rig = Rig::new();
    let mut store = open(&rig);
    let (number, _) = begin(&mut store, NOW - DAY, 1, 5 * 1024 * 1024);
    run(activity::complete(
        &mut store,
        number,
        activity::Outcome::Succeeded,
        activity::Counts::default(),
    ))
    .unwrap();
    let stored = match run(store.get::<Activity>(&RecordKey::Sequence(number))).unwrap() {
        Found::Present(entry) => entry,
        _ => panic!("the entry is stored"),
    };
    // About 5 MiB with a limit of 5 MiB: at 90%, and below 80% once the snapshot is gone.
    let report = pass(
        &mut store,
        Policy {
            size_limit_mib: 5,
            ..Policy::default()
        },
        Place::Root,
    );
    assert_eq!(removed(&report, "undo_snapshots", Reason::SizeLimit), 1);
    assert_eq!(removed(&report, "activity", Reason::SizeLimit), 0);
    assert_eq!(report.marked, 1);
    let marked = match run(store.get::<Activity>(&RecordKey::Sequence(number))).unwrap() {
        Found::Present(entry) => entry,
        _ => panic!("the entry is kept"),
    };
    let mut expected = stored;
    expected.snapshots_removed = Some(SnapshotsRemoved::Expired);
    assert_eq!(marked, expected);
}

/// Whatever a pass deletes was said beforehand: aged records go first, the size limit is judged
/// on what they leave, and so the least is deleted (LOC-033, LOC-044). Each of the families that
/// can hold the aged bytes is tried, since each is counted on its own.
#[test]
fn the_size_limit_is_judged_on_what_the_aged_records_leave_as_the_preview_says() {
    covers!("LOC-033", "LOC-044", "LOC-032");
    for family in ["query_history", "known_names", "usage_history"] {
        let rig = Rig::new();
        let mut store = open(&rig);
        let long = "x".repeat(120_000);
        match family {
            "query_history" => {
                let mut old = history(1, "(default)", NOW - 40 * DAY);
                old.query = long;
                run(store.append::<QueryHistory>(old)).unwrap();
            }
            "known_names" => {
                let names = (0..120)
                    .map(|n| name(&format!("{n}/{}", "x".repeat(1_000)), NOW - 40 * DAY))
                    .collect();
                run(queries::see_names(&mut store, names)).unwrap();
            }
            _ => {
                let mut old = day("2026-10-01");
                old.counts = vec![usage::UsageCount {
                    source: usage::Source::Interactive,
                    path: Some(long),
                    group: false,
                    emulator: false,
                    reads: 1,
                    writes: 0,
                    deletes: 0,
                    bytes: 0,
                    apart: usage::Apart::default(),
                }];
                run(usage::save_days(&mut store, vec![old])).unwrap();
            }
        }
        for _ in 0..6 {
            begin(&mut store, NOW - DAY, 1, 145_000);
        }
        // At 90% of 1 MiB with the aged record, and between 80% and 90% without it.
        let policy = Policy {
            size_limit_mib: 1,
            ..Policy::default()
        };
        let bytes = run(store.stored_bytes()).unwrap();
        assert!(
            bytes >= 943_718 && (838_860..943_718).contains(&(bytes - 120_000)),
            "{family}: {bytes}"
        );
        let said = run(preview(&store, now(), &policy, Place::Root)).unwrap();
        let made = pass(&mut store, policy, Place::Root);
        assert_eq!(made, said, "{family}");
        assert_eq!(removed(&made, "undo_snapshots", Reason::SizeLimit), 0);
        assert_eq!(count::<UndoSnapshots>(&store), 6, "{family}");
        assert!(removed(&made, family, Reason::Age) > 0);
    }
}

/// A pass at the size limit goes on until the store is below 80%, over as many batches as that
/// takes, although the first of them brings it below 90% (LOC-033); and the preview names the
/// same records.
#[test]
fn a_pass_at_the_size_limit_goes_on_below_ninety_percent_until_it_is_below_eighty() {
    covers!("LOC-033", "LOC-044");
    let rig = Rig::new();
    let mut store = open(&rig);
    for n in 0..400 {
        begin(&mut store, NOW - DAY + n, 1, 800);
    }
    let sizes = run(store.sizes::<UndoSnapshots>()).unwrap();
    let first: u64 = sizes.iter().take(BATCH).map(|size| size.bytes).sum();
    let (low, high) = (838_860_u64, 943_718_u64);
    // Padded so that one batch ends about 40 KB above 80%.
    let size = run(store.stored_bytes()).unwrap();
    let padding = usize::try_from(low + 40_000 + first - size).unwrap();
    run(queries::record_run(
        &mut store,
        HistoryEntry {
            query: "y".repeat(padding),
            ..history(1, "a", NOW)
        },
    ))
    .unwrap();
    let policy = Policy {
        size_limit_mib: 1,
        ..Policy::default()
    };
    assert!(run(store.stored_bytes()).unwrap() >= high);
    let said = run(preview(&store, now(), &policy, Place::Root)).unwrap();
    let mut making = Pass::new(policy, Place::Root);
    assert!(run(making.step(&mut store, now())).unwrap());
    let after_one = run(store.stored_bytes()).unwrap();
    assert!((low..high).contains(&after_one), "{after_one}");
    let made = run(making.run(&mut store, now())).unwrap();
    let left = run(store.stored_bytes()).unwrap();
    assert!(left < low, "{left}");
    assert!(removed(&made, "undo_snapshots", Reason::SizeLimit) > count_of(BATCH));
    assert_eq!(made, said);
}

fn count_of(n: usize) -> u64 {
    u64::try_from(n).unwrap()
}

/// A pass follows the settings as they are at each batch: a size limit raised between two of
/// them is judged anew (LOC-032, LOC-033).
#[test]
fn a_pass_follows_the_policy_given_between_two_batches() {
    covers!("LOC-032", "LOC-033");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(
        &mut store,
        vec![name("old", NOW - 40 * DAY)],
    ))
    .unwrap();
    run(queries::record_run(
        &mut store,
        history(1, "a", NOW - 40 * DAY),
    ))
    .unwrap();
    let small = Policy {
        size_limit_mib: 0,
        ..Policy::default()
    };
    begin(&mut store, NOW, 1, 10);
    let mut making = Pass::new(small, Place::Root);
    assert!(run(making.step(&mut store, now())).unwrap());
    making.follow(Policy {
        known_names_days: 365,
        ..Policy::default()
    });
    let report = run(making.run(&mut store, now())).unwrap();
    assert_eq!(removed(&report, "query_history", Reason::Age), 1);
    assert_eq!(count::<KnownNames>(&store), 1);
    assert_eq!(count::<UndoSnapshots>(&store), 1);
}

/// The newest runs are those made last, whatever the device's clock said when they were made
/// (LOC-032).
#[test]
fn a_run_made_after_the_clock_was_set_back_is_kept_before_older_runs() {
    covers!("LOC-032");
    let rig = Rig::new();
    let mut store = open(&rig);
    // Ten runs while the clock was a year ahead, then one after it was corrected.
    for n in 0..10 {
        run(queries::record_run(
            &mut store,
            history(1, "(default)", NOW + 365 * DAY + n),
        ))
        .unwrap();
    }
    let newest = run(queries::record_run(
        &mut store,
        history(1, "(default)", NOW),
    ))
    .unwrap();
    let policy = Policy {
        query_history_items: 10,
        ..Policy::default()
    };
    let report = pass(&mut store, policy, Place::Root);
    assert_eq!(removed(&report, "query_history", Reason::Items), 1);
    let kept = numbers::<QueryHistory>(&store);
    assert!(kept.contains(&newest) && !kept.contains(&1), "{kept:?}");
}

/// Clearing a family deletes the copy kept before a migration, as the confirmation said, also
/// when the family holds nothing any more: the copy may still hold what was deleted from it
/// (LOC-073).
#[test]
fn clearing_a_family_that_is_empty_now_still_deletes_the_copy() {
    covers!("LOC-073", "LOC-042");
    let rig = Rig::new();
    let mut store = open(&rig);
    run(queries::see_names(&mut store, vec![name("gone", NOW)])).unwrap();
    run(rig.kv.make_backup(None)).unwrap();
    let key = name("gone", NOW).record_key().unwrap();
    run(store.write::<KnownNames>(vec![crate::store::Change::Delete(key)])).unwrap();
    assert!(run(rig.kv.has_backup()).unwrap());
    // A copy that cannot be deleted fails the clearing, as for a family that holds records.
    rig.kv.faults().fail_next(
        FakeKvStore::REMOVE_BACKUP,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.remove_failed"),
        ),
    );
    assert_eq!(
        run(store.clear::<KnownNames>()).unwrap_err().code(),
        PREMIGRATION_NOT_REMOVED
    );
    assert_eq!(run(store.clear::<KnownNames>()).unwrap(), 0);
    assert!(!run(rig.kv.has_backup()).unwrap());
    // The activity log with its snapshots, and the snapshots alone.
    run(rig.kv.make_backup(None)).unwrap();
    run(store.clear_with::<Activity, UndoSnapshots>(Vec::new(), true)).unwrap();
    assert!(!run(rig.kv.has_backup()).unwrap());
    run(rig.kv.make_backup(None)).unwrap();
    run(activity::delete_every_snapshot(&mut store)).unwrap();
    assert!(!run(rig.kv.has_backup()).unwrap());
}

/// A store with something past its period in every family that a pass cleans.
fn aged(rig: &Rig) {
    let mut store = open(rig);
    let old = NOW - 40 * DAY;
    run(queries::record_run(&mut store, history(1, "a", old))).unwrap();
    run(store.put::<KnownNames>(name("a", old).record_key().unwrap(), name("a", old))).unwrap();
    let usage = day("2026-10-01");
    run(store.put::<UsageHistory>(usage.record_key().unwrap(), usage)).unwrap();
    begin(&mut store, old, 1, 10);
}

/// Every stored entry of `families`, their pointers included.
fn stored(rig: &Rig, families: &[&str]) -> Vec<(String, Vec<u8>)> {
    let of = |key: &String| {
        families
            .iter()
            .any(|id| key.starts_with(&format!("{id}/")) || key.ends_with(&format!("/{id}")))
    };
    let keys = rig.keys_text().into_iter().filter(of);
    keys.map(|key| (key.clone(), rig.value(&key).unwrap()))
        .collect()
}

const PAIR: &[&str] = &["activity", "undo_snapshots"];

/// Each family that a pass cleans, those it leaves out where that one cannot be used, and those of
/// which nothing goes then: the one entry of [`aged`] names a snapshot, so it stays with it.
const LEFT_OUT: [(&str, &[&str], &[&str]); 5] = [
    ("query_history", &["query_history"], &["query_history"]),
    ("known_names", &["known_names"], &["known_names"]),
    ("usage_history", &["usage_history"], &["usage_history"]),
    ("activity", PAIR, PAIR),
    ("undo_snapshots", &["undo_snapshots"], PAIR),
];

/// A pass over `store`, and what says beforehand what it would delete, names `skipped`, leaves `left`
/// as it is stored and cleans the others.
fn leaves_out(rig: &Rig, mut store: Store, skipped: &[&'static str], left: &[&'static str]) {
    let before = stored(rig, left);
    assert!(before.len() > left.len(), "{left:?}: {before:?}");
    // The size limit, which is far exceeded, reaches nothing of it either.
    let policy = Policy {
        size_limit_mib: 0,
        ..Policy::default()
    };
    let said = run(preview(&store, now(), &policy, Place::Root)).unwrap();
    let made = pass(&mut store, policy, Place::Root);
    assert_eq!(made, said, "{left:?}");
    assert_eq!(made.skipped, skipped);
    let gone: Vec<&str> = made.removed.iter().map(|removal| removal.family).collect();
    for (family, ..) in LEFT_OUT {
        assert_eq!(
            gone.contains(&family),
            !left.contains(&family),
            "{left:?}: {family}"
        );
    }
    assert_eq!(stored(rig, left), before);
}

/// A family that is refused is left as it is, and does not keep the others from being cleaned.
#[test]
fn a_refused_family_is_left_untouched_and_the_others_are_cleaned() {
    covers!("LOC-023", "LOC-032", "LOC-033", "LOC-044");
    for (refused, skipped, left) in LEFT_OUT {
        let rig = Rig::new();
        aged(&rig);
        let pointer = format!("_meta/g1/current/{refused}").into_bytes();
        rig.kv
            .tamper(crate::layout::RECORDS, pointer, vec![1, 2, 3]);
        leaves_out(&rig, open(&rig), skipped, left);
    }
    // Both of the pair at once, as a newer version may leave them.
    let rig = Rig::new();
    aged(&rig);
    for refused in PAIR {
        let pointer = format!("_meta/g1/current/{refused}").into_bytes();
        rig.kv
            .tamper(crate::layout::RECORDS, pointer, vec![1, 2, 3]);
    }
    leaves_out(&rig, open(&rig), PAIR, PAIR);
    // What can be used is all cleaned, and nothing is said to be left out.
    let rig = Rig::new();
    aged(&rig);
    let made = pass(&mut open(&rig), Policy::default(), Place::Root);
    assert_eq!((made.removed.len(), made.skipped.len()), (5, 0));
}

/// So is one that waits for its migration, here to a later version of its own. No family has one
/// yet, so the store is opened as a build that knows it would open it.
#[test]
fn a_family_that_waits_for_its_migration_is_left_untouched_and_the_others_are_cleaned() {
    covers!("LOC-021", "LOC-032", "LOC-033", "LOC-044");
    for (waits, skipped, left) in LEFT_OUT {
        let rig = Rig::new();
        aged(&rig);
        let later = FAMILIES.map(|spec| {
            if spec.id() == waits {
                FamilySpec::new(spec.id(), spec.schema_version() + 1, spec.lookup())
            } else {
                spec
            }
        });
        let store = rig.open_with(&later, Fencing::Exclusive).unwrap();
        let status = store.status(waits);
        assert!(
            matches!(status, FamilyStatus::NeedsMigration { .. }),
            "{waits}: {status:?}"
        );
        leaves_out(&rig, store, skipped, left);
    }
}

/// The pointer of the undo snapshots, replaced by `value`; what it was.
fn point(rig: &Rig, value: Vec<u8>) -> Vec<u8> {
    let key = "_meta/g1/current/undo_snapshots";
    let was = rig.value(key).unwrap();
    rig.kv
        .tamper(crate::layout::RECORDS, key.as_bytes().to_vec(), value);
    was
}

/// While the undo snapshots alone are refused, the log is still kept within its period and its size,
/// and not within the store's: the entries that name no snapshot go, one that names some stays with
/// them, and no number is given twice. Once they are read again, both are cleaned as usual.
#[test]
fn while_the_snapshots_alone_are_refused_the_log_is_cleaned_of_the_entries_that_name_none() {
    covers!("LOC-023", "LOC-032", "LOC-033", "LOC-072");
    let whole = Policy::default();
    let small_log = Policy {
        activity_mib: 1,
        ..whole
    };
    let small_store = Policy {
        size_limit_mib: 1,
        ..whole
    };
    // The entries' age in days, the policy, why they go, and how many.
    for (age, policy, reason, goes) in [
        (60, whole, Reason::Age, 12..=12),
        (1, small_log, Reason::ActivitySize, 1..=11),
        (1, small_store, Reason::SizeLimit, 0..=0),
        (1, whole, Reason::Age, 0..=0),
    ] {
        let rig = Rig::new();
        let mut store = open(&rig);
        let old = NOW - age * DAY;
        let (first, kept) = begin(&mut store, old, 2, 10);
        // One whose snapshots went earlier still names them.
        let (marked, gone) = begin(&mut store, old, 1, 10);
        let held = run(activity::entries(&store)).unwrap();
        let of = held.into_iter().filter(|(number, _)| *number == marked);
        let of: Vec<_> = of.collect();
        let (marks, deletes) = activity::removal(&of, &gone, SnapshotsRemoved::Expired);
        run(store.write_pair_deletion::<Activity, UndoSnapshots>(marks, deletes)).unwrap();
        for _ in 0..12 {
            let large = ActivityEntry {
                parameters: "x".repeat(100_000),
                ..entry(old)
            };
            run(activity::begin(&mut store, large, Vec::new())).unwrap();
        }
        let all = numbers::<Activity>(&store);
        drop(store);
        let pointer = point(&rig, vec![1, 2, 3]);
        let mut store = open(&rig);
        let before = stored(&rig, &["undo_snapshots"]);

        let said = run(preview(&store, now(), &policy, Place::Root)).unwrap();
        let made = pass(&mut store, policy, Place::Root);
        assert_eq!(made, said, "{reason:?}");
        assert_eq!(made.skipped, ["undo_snapshots"]);
        assert_eq!(made.still_full, policy == small_store, "{reason:?}");
        let count = removed(&made, "activity", reason);
        assert!(goes.contains(&count), "{reason:?}: {count}");
        assert_eq!(made.removed.len(), usize::from(count > 0), "{reason:?}");
        // The oldest of those that name none.
        let mut stay = vec![first, marked];
        stay.extend(all.iter().skip(2 + usize::try_from(count).unwrap()));
        assert_eq!(numbers::<Activity>(&store), stay, "{reason:?}");
        assert_eq!(stored(&rig, &["undo_snapshots"]), before, "{reason:?}");
        let (next, _) = begin(&mut store, NOW, 0, 0);
        assert_eq!(next, all.last().unwrap() + 1, "{reason:?}");
        drop(store);

        point(&rig, pointer);
        let mut store = open(&rig);
        assert_eq!(numbers::<UndoSnapshots>(&store), kept, "{reason:?}");
        let short = Policy {
            activity_days: 0,
            ..whole
        };
        let made = pass(&mut store, short, Place::Root);
        assert!(made.skipped.is_empty());
        assert_eq!(removed(&made, "undo_snapshots", Reason::Age), 2);
        assert_eq!(numbers::<Activity>(&store), [next], "{reason:?}");
        assert!(numbers::<UndoSnapshots>(&store).is_empty());
    }
}

/// Refused snapshots that fill the store take no entry of the log with them: only its own period and
/// size do, the oldest first. The other kinds are cleaned as usual, and the store is said to be full.
#[test]
fn refused_snapshots_that_fill_the_store_do_not_cost_the_log_its_entries() {
    covers!("LOC-023", "LOC-032", "LOC-033");
    let full = Policy {
        size_limit_mib: 1,
        ..Policy::default()
    };
    let small_log = Policy {
        activity_mib: 1,
        ..full
    };
    for (policy, by_size) in [(full, false), (small_log, true)] {
        let rig = Rig::new();
        let mut store = open(&rig);
        let old = NOW - 60 * DAY;
        run(store.put::<KnownNames>(name("a", old).record_key().unwrap(), name("a", old))).unwrap();
        let (first, _) = begin(&mut store, old, 1, 1_100_000);
        for _ in 0..3 {
            begin(&mut store, old, 0, 0);
        }
        let mut recent = Vec::new();
        for _ in 0..12 {
            let large = ActivityEntry {
                parameters: "x".repeat(100_000),
                ..entry(NOW - DAY)
            };
            recent.push(
                run(activity::begin(&mut store, large, Vec::new()))
                    .unwrap()
                    .0,
            );
        }
        drop(store);
        point(&rig, vec![1, 2, 3]);
        let mut store = open(&rig);
        let before = stored(&rig, &["undo_snapshots"]);
        let said = run(preview(&store, now(), &policy, Place::Root)).unwrap();
        let made = pass(&mut store, policy, Place::Root);
        assert_eq!(made, said);
        assert!(made.still_full);
        assert_eq!(removed(&made, "known_names", Reason::Age), 1);
        assert_eq!(removed(&made, "activity", Reason::Age), 3);
        assert_eq!(removed(&made, "activity", Reason::SizeLimit), 0);
        let oldest = removed(&made, "activity", Reason::ActivitySize);
        assert_eq!((1..=11).contains(&oldest), by_size, "{oldest}");
        let mut stay = vec![first];
        stay.extend(recent.iter().skip(usize::try_from(oldest).unwrap()));
        assert_eq!(numbers::<Activity>(&store), stay);
        assert_eq!(stored(&rig, &["undo_snapshots"]), before);
    }
}

/// A kind of data that this build does not know is counted by its records, and not by a pointer
/// that a newer build left when it cleared it.
#[test]
fn unknown_kinds_of_data_are_counted_while_they_hold_a_record() {
    covers!("LOC-023", "LOC-042");
    let rig = Rig::new();
    aged(&rig);
    assert_eq!(run(open(&rig).unknown_families()).unwrap(), 0);
    let records = crate::layout::RECORDS;
    rig.kv
        .tamper(records, b"_meta/g1/current/later".to_vec(), vec![1; 40]);
    assert_eq!(run(open(&rig).unknown_families()).unwrap(), 0);
    rig.kv.tamper(records, b"later/g1/00".to_vec(), vec![1; 40]);
    assert_eq!(run(open(&rig).unknown_families()).unwrap(), 1);
}
