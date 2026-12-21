//! The pre-migration copy under the epoch fence (LOC-022, ARC-045): on a store that, as the
//! browser's adapter does, refuses to make or remove the copy without a condition, every path of
//! the store passes the epoch it holds, and a tab that lost the store neither removes nor remakes
//! the copy of the tab that holds it.

use firecraft_ports::kv::BACKUP_UNFENCED;
use firecraft_ports::{KvStore, Precondition};
use firecraft_testkit::covers;

use super::{FAMILIES, Notes, Rig, Tags, run};
use crate::errors::STORE_LOST;
use crate::layout::RECORDS;
use crate::store::{FamilyStatus, Fencing, RecordKey};

/// The stored fixture of the migration tests, on a store that refuses an unfenced copy.
fn fixture() -> Rig {
    let rig = Rig::fenced().on_device(1);
    super::migration::plant_fixture(&rig);
    rig
}

/// A condition that holds in every store: a key the store never writes is absent.
fn always() -> Option<Precondition> {
    Some(Precondition {
        table: RECORDS,
        key: b"not a store key".to_vec(),
        expected: None,
    })
}

#[test]
fn every_path_of_a_store_fenced_by_its_epoch_passes_the_epoch_to_the_copy() {
    // Making the copy, keeping it while the migrated store has not opened, and removing it at
    // the next open, all on a store that refuses a call without a condition.
    covers!("LOC-022", "ARC-045");
    let rig = fixture();
    let original = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(store.migrate::<Notes>()).unwrap();
    let copy = rig.kv.backup_entries(RECORDS).unwrap();
    // The copy is the state this tab took over: the fixture and its own epoch and count.
    assert!(
        original
            .iter()
            .all(|entry| copy.contains(entry) || entry.0.starts_with(b"_meta/"))
    );
    drop(store);
    rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
    // Without a condition the same store refuses: this is what the paths above did not meet.
    assert_eq!(
        run(rig.kv.make_backup(None)).unwrap_err().code(),
        BACKUP_UNFENCED
    );
}

#[test]
fn a_stale_copy_is_removed_under_the_epoch_before_a_migration() {
    covers!("LOC-022", "ARC-045");
    // Of format 2, so that the first write below is no change of format (LOC-072).
    let rig = fixture();
    drop(rig.open_with(&super::OLD_FAMILIES, Fencing::Epoch).unwrap());
    drop(rig.open_with(&super::OLD_FAMILIES, Fencing::Epoch).unwrap());
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
    run(rig.kv.make_backup(always())).unwrap();
    let mut store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(store.put::<Tags>(RecordKey::Natural(b"u".to_vec()), String::from("later"))).unwrap();
    let before = rig.entries();
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(before));
}

#[test]
fn a_tab_that_lost_the_store_cannot_remove_the_copy_of_the_tab_that_holds_it() {
    // The copy the holder made is not removed by the tab it took the store
    // from, which still believes the copy stale.
    covers!("LOC-022", "ARC-045");
    let rig = fixture();
    run(rig.kv.make_backup(always())).unwrap();
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let mut second = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    // The holder removes the stale copy and makes its own, then migrates.
    run(second.migrate::<Notes>()).unwrap();
    let holders_copy = rig.kv.backup_entries(RECORDS);
    assert!(holders_copy.is_some());
    let before = rig.entries();
    // The first tab still sees the family at version 1 and an old copy beside it.
    assert!(matches!(
        first.status("test_notes"),
        FamilyStatus::NeedsMigration { .. }
    ));
    assert_eq!(
        run(first.migrate::<Notes>()).unwrap_err().code(),
        STORE_LOST
    );
    assert_eq!(rig.kv.backup_entries(RECORDS), holders_copy);
    assert_eq!(rig.entries(), before);
}

#[test]
fn a_tab_that_lost_the_store_cannot_clear_or_remake_the_copy_the_holder_is_making() {
    // The holder's copy is cut short (its next attempt finishes it); the tab
    // it took the store from neither clears that copy nor makes one of its own.
    covers!("LOC-022", "ARC-045");
    let rig = fixture();
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let mut second = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    rig.kv.cut_next_copy();
    assert!(run(second.migrate::<Notes>()).is_err());
    assert!(rig.kv.has_unfinished_copy());
    let unfinished = rig.kv.backup_entries(RECORDS);
    let before = rig.entries();
    assert_eq!(
        run(first.migrate::<Notes>()).unwrap_err().code(),
        STORE_LOST
    );
    assert!(rig.kv.has_unfinished_copy());
    assert_eq!(rig.kv.backup_entries(RECORDS), unfinished);
    assert_eq!(rig.entries(), before);
    // The holder's next attempt replaces its unfinished copy and migrates.
    run(second.migrate::<Notes>()).unwrap();
    assert!(!rig.kv.has_unfinished_copy());
    assert!(run(rig.kv.has_backup()).unwrap());
}

#[test]
fn a_copy_cut_short_is_never_taken_for_a_whole_one() {
    covers!("LOC-022");
    let rig = fixture();
    let original = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    rig.kv.cut_next_copy();
    let before = rig.entries();
    assert!(run(store.migrate::<Notes>()).is_err());
    // Nothing of the migration was written, and the unfinished copy is not reported.
    assert_eq!(rig.entries(), before);
    assert!(!run(rig.kv.has_backup()).unwrap());
    drop(store);
    // Opening again neither removes nor trusts it; the migration replaces it.
    let mut store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert!(rig.kv.has_unfinished_copy());
    let just_before = rig.entries();
    run(store.migrate::<Notes>()).unwrap();
    let copy = rig.kv.backup_entries(RECORDS).unwrap();
    assert_eq!(copy, just_before);
    assert!(
        original
            .iter()
            .filter(|(key, _)| !key.starts_with(b"_meta/"))
            .all(|entry| copy.contains(entry))
    );
}
