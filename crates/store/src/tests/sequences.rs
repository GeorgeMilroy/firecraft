//! Sequence numbers that are never given twice (LOC-072, LOC-063): the record
//! `_meta/g<m>/highest/<family id>` of store format 2, through every way the store deletes, moves
//! and rewrites records, with the test-only family read in order.

use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{Events, FAMILIES, Rig, Tags, run};
use crate::errors::{META_DAMAGED, META_REPLACEMENT_BLOCKED, SAME_FAMILY, WRONG_RECORD_KEY};
use crate::layout::{OwnRecord, RECORDS};
use crate::store::{Change, FamilyStatus, Fencing, Found, RecordKey, Refusal, Store};

/// Adds one event at the number the store gives, and returns it.
fn add(store: &mut Store) -> u64 {
    run(store.append::<Events>(String::from("event"))).unwrap()
}

fn stored_highest(rig: &Rig, meta: u32) -> Option<u64> {
    rig.own_plaintext(meta, &OwnRecord::Highest("test_events".into()))
        .map(|plain| u64::from_be_bytes(plain.try_into().unwrap()))
}

/// The ways the store deletes every record of a family read in order. Retention (LOC-032) and
/// the deletion of the oldest entries above the size limit (LOC-033) are not built yet: the
/// package that brings each adds it here as one more way, so that the test covers it.
fn delete_every_record(way: &str, store: &mut Store) {
    match way {
        "delete" => {
            let listed = run(store.list::<Events>()).unwrap();
            let deletes = listed
                .records
                .iter()
                .map(|listed| Change::Delete(RecordKey::Sequence(listed.sequence.unwrap())))
                .collect();
            run(store.write::<Events>(deletes)).unwrap();
        }
        "clear" => {
            run(store.clear::<Events>()).unwrap();
        }
        other => panic!("no way {other}"),
    }
    assert!(run(store.list::<Events>()).unwrap().records.is_empty());
}

#[test]
fn a_number_is_never_given_again_after_every_record_was_deleted() {
    // LOC-072 asks for this test with every way of deleting, retention and the size limit
    // included: it names that row once those ways are added to `delete_every_record`.
    covers!("LOC-063", "LOC-042");
    for way in ["delete", "clear"] {
        let rig = Rig::new();
        let mut store = rig.open().unwrap();
        for _ in 0..3 {
            add(&mut store);
        }
        delete_every_record(way, &mut store);
        // In this run, and in the next one, the next record takes the number after the highest
        // ever given.
        assert_eq!(add(&mut store), 4, "{way}");
        delete_every_record(way, &mut store);
        drop(store);
        let mut store = rig.open().unwrap();
        assert_eq!(store.highest("test_events"), Some(4), "{way}");
        assert_eq!(add(&mut store), 5, "{way}");
        assert_eq!(stored_highest(&rig, 1), Some(5), "{way}");
    }
}

#[test]
fn the_highest_number_is_absent_until_the_first_record_and_written_with_each_record() {
    covers!("LOC-072", "LOC-064", "ARC-024");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    assert_eq!(store.highest("test_events"), None);
    assert_eq!(stored_highest(&rig, 1), None);
    // The record, its pointer and the highest number commit in one batch.
    let before = rig.kv.committed();
    assert_eq!(add(&mut store), 1);
    assert_eq!(rig.kv.committed(), before + 1);
    assert_eq!(stored_highest(&rig, 1), Some(1));
    for number in 2..=5 {
        assert_eq!(add(&mut store), number);
    }
    assert_eq!(stored_highest(&rig, 1), Some(5));
    // A batch that cannot commit leaves the number as it was, and gives it to the next record.
    rig.kv.cut_after(0);
    assert!(run(store.append::<Events>(String::from("six"))).is_err());
    rig.kv.restore();
    assert_eq!(stored_highest(&rig, 1), Some(5));
    assert_eq!(add(&mut store), 6);
    run(store.delete::<Events>(RecordKey::Sequence(6))).unwrap();
    // Writing a record that exists again gives no number.
    let before = rig.value("_meta/g1/highest/test_events");
    run(store.put::<Events>(RecordKey::Sequence(2), String::from("two"))).unwrap();
    assert_eq!(rig.value("_meta/g1/highest/test_events"), before);
    // A family found by natural key has no such record.
    assert!(
        !rig.keys_text()
            .iter()
            .any(|key| key.starts_with("_meta/g1/highest/test_notes"))
    );
}

/// The number is chosen in the call that writes the record, so two records never share one:
/// appended one after the other through one store, or through two stores that hold the instance
/// lock in turn, as the app and the CLI do (LOC-072).
#[test]
fn two_appends_never_share_a_number() {
    covers!("LOC-072", "LOC-063");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let first = run(store.append::<Events>(String::from("first"))).unwrap();
    let second = run(store.append::<Events>(String::from("second"))).unwrap();
    assert_ne!(first, second);
    drop(store);
    let mut app = rig.open().unwrap();
    let third = run(app.append::<Events>(String::from("third"))).unwrap();
    drop(app);
    let mut cli = rig.open().unwrap();
    let fourth = run(cli.append::<Events>(String::from("fourth"))).unwrap();
    let listed: Vec<(Option<u64>, String)> = run(cli.list::<Events>())
        .unwrap()
        .records
        .into_iter()
        .map(|listed| (listed.sequence, listed.record))
        .collect();
    assert_eq!(
        listed,
        [
            (Some(first), String::from("first")),
            (Some(second), String::from("second")),
            (Some(third), String::from("third")),
            (Some(fourth), String::from("fourth")),
        ]
    );
    assert_eq!([first, second, third, fourth], [1, 2, 3, 4]);
    // No caller can write a new record at a number of its own choosing, which another caller
    // could choose too.
    assert!(run(cli.put::<Events>(RecordKey::Sequence(5), String::from("chosen"))).is_err());
    assert_eq!(run(cli.list::<Events>()).unwrap().records.len(), 4);
}

#[test]
fn a_rewrite_and_a_replacement_of_the_meta_key_keep_the_highest_number() {
    covers!("LOC-072", "LOC-061", "LOC-021");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    for _ in 0..3 {
        add(&mut store);
    }
    run(store.delete::<Events>(RecordKey::Sequence(3))).unwrap();
    run(store.rewrite::<Events>()).unwrap();
    assert!(matches!(
        store.status("test_events"),
        FamilyStatus::Ready { generation: 2, .. }
    ));
    assert_eq!(store.highest("test_events"), Some(3));
    run(store.replace_meta_key()).unwrap();
    assert_eq!(stored_highest(&rig, 2), Some(3));
    assert_eq!(stored_highest(&rig, 1), None);
    drop(store);
    let mut store = rig.open().unwrap();
    assert_eq!(add(&mut store), 4);
    // Every record kept its number across the rewrite (LOC-063).
    let numbers: Vec<u64> = run(store.list::<Events>())
        .unwrap()
        .records
        .iter()
        .filter_map(|listed| listed.sequence)
        .collect();
    assert_eq!(numbers, [1, 2, 4]);
}

#[test]
fn an_unreadable_highest_number_refuses_its_family_and_keeps_the_meta_key() {
    covers!("LOC-072", "LOC-023", "LOC-061");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    add(&mut store);
    drop(store);
    let mut stored = rig.value("_meta/g1/highest/test_events").unwrap();
    stored[20] ^= 1;
    rig.kv
        .tamper(RECORDS, b"_meta/g1/highest/test_events".to_vec(), stored);
    let mut store = rig.open().unwrap();
    assert_eq!(
        store.status("test_events"),
        FamilyStatus::Refused(Refusal::UnreadablePointer)
    );
    assert!(run(store.append::<Events>(String::from("event"))).is_err());
    // Replacing the meta key would delete it, and the number with it.
    assert_eq!(
        run(store.replace_meta_key()).unwrap_err().code(),
        META_REPLACEMENT_BLOCKED
    );
}

#[test]
fn a_store_of_format_1_holds_no_highest_number() {
    covers!("LOC-072", "LOC-023");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    add(&mut store);
    drop(store);
    rig.plant_own(1, &OwnRecord::Format, &1_u32.to_be_bytes());
    let before = rig.entries();
    assert_eq!(rig.open().unwrap_err().code(), META_DAMAGED);
    assert_eq!(rig.entries(), before);
}

/// One step of the property below.
#[derive(Clone, Copy, Debug)]
enum Step {
    Add,
    DeleteOldest,
    DeleteNewest,
    Clear,
    Reopen,
    Rewrite,
    ReplaceMeta,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => Just(Step::Add),
        2 => Just(Step::DeleteOldest),
        2 => Just(Step::DeleteNewest),
        1 => Just(Step::Clear),
        1 => Just(Step::Reopen),
        1 => Just(Step::Rewrite),
        1 => Just(Step::ReplaceMeta),
    ]
}

proptest! {
    #![proptest_config(config(64))]

    /// Whatever the store does between them, each record added takes a number above every
    /// number given before (LOC-072).
    #[test]
    fn every_number_given_is_above_every_number_given_before(
        steps in prop::collection::vec(step(), 1..40),
        fenced in any::<bool>(),
    ) {
        covers!(P: "LOC-072", "LOC-063");
        let (rig, fencing) = if fenced {
            (Rig::fenced(), Fencing::Epoch)
        } else {
            (Rig::new(), Fencing::Exclusive)
        };
        let mut store = rig.open_with(&FAMILIES, fencing).unwrap();
        let mut given = 0_u64;
        for step in steps {
            let numbers: Vec<u64> = run(store.list::<Events>())
                .unwrap()
                .records
                .iter()
                .filter_map(|listed| listed.sequence)
                .collect();
            match step {
                Step::Add => {
                    let number = add(&mut store);
                    prop_assert!(number > given, "{number} after {given}");
                    given = number;
                }
                Step::DeleteOldest | Step::DeleteNewest => {
                    let chosen = match step {
                        Step::DeleteOldest => numbers.first(),
                        _ => numbers.last(),
                    };
                    if let Some(number) = chosen {
                        run(store.delete::<Events>(RecordKey::Sequence(*number))).unwrap();
                    }
                }
                Step::Clear => {
                    run(store.clear::<Events>()).unwrap();
                }
                Step::Reopen => {
                    drop(store);
                    store = rig.open_with(&FAMILIES, fencing).unwrap();
                }
                Step::Rewrite => run(store.rewrite::<Events>()).unwrap(),
                Step::ReplaceMeta => run(store.replace_meta_key()).unwrap(),
            }
            prop_assert_eq!(store.highest("test_events"), (given > 0).then_some(given));
        }
        prop_assert!(!rig.keys.nonce_reused());
    }
}

/// Sizes and numbers are asked of a family read in order; another family has no numbers.
#[test]
fn a_family_found_by_its_key_has_no_sequence_numbers() {
    covers!("LOC-063");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    assert_eq!(run(store.sequences::<Events>()).unwrap(), Vec::<u64>::new());
    add(&mut store);
    assert_eq!(run(store.sequences::<Events>()).unwrap(), [1]);
    assert_eq!(
        run(store.sequences::<Tags>()).unwrap_err().code(),
        WRONG_RECORD_KEY
    );
}

#[test]
fn the_records_from_one_number_to_another_are_read_in_order() {
    covers!("LOC-063");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    for _ in 0..12 {
        add(&mut store);
    }
    run(store.delete::<Events>(RecordKey::Sequence(5))).unwrap();
    let numbers = run(store.sequences::<Events>()).unwrap();
    let read = |numbers: &[u64]| -> Vec<u64> {
        let found = run(store.numbered::<Events>(numbers)).unwrap();
        assert!(found.iter().all(|(_, it)| matches!(it, Found::Present(_))));
        found.into_iter().map(|(number, _)| number).collect()
    };
    assert_eq!(read(&numbers), numbers);
    assert_eq!(read(&[4, 6, 7]), [4, 6, 7]);
    assert_eq!(read(&[12]), [12]);
    let after = |number| run(store.sequences_after::<Events>(number)).unwrap();
    assert_eq!(after(0), numbers);
    assert_eq!(after(9), [10, 11, 12]);
    assert_eq!(after(4), [6, 7, 8, 9, 10, 11, 12]);
    assert_eq!(after(12), Vec::<u64>::new());
    assert_eq!(read(&[]), Vec::<u64>::new());
    assert_eq!(
        run(store.numbered::<Tags>(&[1])).err().unwrap().code(),
        WRONG_RECORD_KEY
    );
}

/// Clearing two families together needs two families, and either clears the first or changes it.
#[test]
fn a_clear_of_two_families_refuses_one_family_twice_and_changes_to_a_cleared_one() {
    covers!("LOC-042", "ARC-024");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    add(&mut store);
    let tag = || RecordKey::Natural(b"t".to_vec());
    run(store.put::<Tags>(tag(), String::from("tag"))).unwrap();
    let before = rig.entries();
    assert_eq!(
        run(store.clear_with::<Events, Events>(Vec::new(), true))
            .unwrap_err()
            .code(),
        SAME_FAMILY
    );
    assert_eq!(
        run(store.clear_with::<Tags, Events>(vec![Change::Delete(tag())], true))
            .unwrap_err()
            .code(),
        WRONG_RECORD_KEY
    );
    assert_eq!(rig.entries(), before);
    assert_eq!(
        run(store.clear_with::<Tags, Events>(Vec::new(), true)).unwrap(),
        (1, 1)
    );
    assert_eq!(run(store.sequences::<Events>()).unwrap(), Vec::<u64>::new());
}
