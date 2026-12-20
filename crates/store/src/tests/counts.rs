//! Seal counts (LOC-012), the replacement of a family key and of the meta key at the bound
//! (LOC-012, LOC-061).

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::KeyId;
use firecraft_ports::fakes::FakeKvStore;
use firecraft_testkit::covers;

use super::{Notes, Rig, note, note_key, run};
use crate::family::Family;
use crate::layout::{COUNT_BOUND, OwnRecord, Pointer};
use crate::store::{Change, Found, RecordKey};

const NOTES_G1: KeyId = KeyId::Family {
    family: Notes::SPEC.key_family(),
    generation: 1,
};

fn stored_count(rig: &Rig, meta: u32) -> u64 {
    u64::from_be_bytes(
        rig.own_plaintext(meta, &OwnRecord::Count)
            .unwrap()
            .try_into()
            .unwrap(),
    )
}

#[test]
fn a_count_is_raised_by_whole_steps_in_the_batch_of_its_first_seal() {
    covers!("LOC-012");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let mut n = 0_u32;
    let mut write = |store: &mut crate::Store, count: u32| {
        let changes = (0..count)
            .map(|_| {
                n += 1;
                Change::Put(note_key(n), note(n))
            })
            .collect();
        run(store.write::<Notes>(changes)).unwrap();
    };
    write(&mut store, 4095);
    assert_eq!(store.current("test_notes").unwrap().count, 4096);
    write(&mut store, 1);
    assert_eq!(store.current("test_notes").unwrap().count, 4096);
    assert_eq!(rig.keys.seals_under(NOTES_G1), 4096);
    // The 4,097th seal raises the count, in the batch that stores it.
    let before = rig.kv.committed();
    write(&mut store, 1);
    assert_eq!(rig.kv.committed(), before + 1);
    assert_eq!(store.current("test_notes").unwrap().count, 8192);
    assert_eq!(
        rig.pointer(1, &OwnRecord::Current("test_notes".into()))
            .unwrap()
            .count,
        8192
    );
    // Several steps at once when the seals at hand need them.
    write(&mut store, 9000);
    assert_eq!(store.current("test_notes").unwrap().count, 16384);
    assert!(!rig.keys.nonce_reused());
}

#[test]
fn a_seal_whose_batch_did_not_commit_is_still_counted() {
    covers!("LOC-012");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let changes = |from: u32| {
        (from..from + 4096)
            .map(|n| Change::Put(note_key(n), note(n)))
            .collect()
    };
    rig.kv.faults().fail_next(
        FakeKvStore::WRITE,
        Error::new(Category::Internal, error_code!("test.disk_full")),
    );
    assert!(run(store.write::<Notes>(changes(0))).is_err());
    assert_eq!(rig.keys.seals_under(NOTES_G1), 4096);
    // The next batch is reserved above the seals the failed one made.
    run(store.write::<Notes>(changes(0))).unwrap();
    assert_eq!(rig.keys.seals_under(NOTES_G1), 8192);
    assert_eq!(store.current("test_notes").unwrap().count, 8192);
}

#[test]
fn the_meta_count_covers_every_own_record_sealed() {
    covers!("LOC-012", "LOC-064");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let meta = KeyId::Meta { generation: 1 };
    // Each family's first write seals its pointer under the meta key.
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    run(store.put::<super::Tags>(RecordKey::Natural(b"x".to_vec()), "x".into())).unwrap();
    assert!(rig.keys.seals_under(meta) as u64 <= stored_count(&rig, 1));
    // Opened again, every reserved meta seal counts as made: the next own record raises it.
    drop(store);
    let mut store = rig.open().unwrap();
    let reserved = store.meta_count();
    assert_eq!(reserved, stored_count(&rig, 1));
    for n in 2..5 {
        run(store.put::<Notes>(note_key(n), note(n))).unwrap();
    }
    assert_eq!(stored_count(&rig, 1), reserved + 4096);
    assert!(rig.keys.seals_under(meta) as u64 <= stored_count(&rig, 1));
}

#[test]
fn a_family_is_rewritten_before_its_count_reaches_the_bound() {
    covers!("LOC-012", "LOC-066", "LOC-067");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    for n in 0..3 {
        run(store.put::<Notes>(note_key(n), note(n))).unwrap();
    }
    drop(store);
    // The generation's key has all but one step of its seals behind it.
    let worn = Pointer {
        generation: 1,
        schema_version: 2,
        count: COUNT_BOUND - 4096,
    };
    rig.plant_own(1, &OwnRecord::Current("test_notes".into()), &worn.encode());
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(3), note(3))).unwrap();
    let current = store.current("test_notes").unwrap();
    assert_eq!(current.generation, 2);
    assert!(current.count < COUNT_BOUND);
    for n in 0..4 {
        assert!(matches!(
            run(store.get::<Notes>(&note_key(n))).unwrap(),
            Found::Present(found) if found == note(n)
        ));
    }
    assert!(
        !rig.keys_text()
            .iter()
            .any(|key| key.starts_with("test_notes/g1/"))
    );
    assert!(!rig.keys.prepared().contains(&NOTES_G1));
}

#[test]
fn the_meta_key_is_replaced_before_its_count_reaches_the_bound() {
    covers!("LOC-061", "LOC-012");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    drop(store);
    rig.plant_own(1, &OwnRecord::Count, &(COUNT_BOUND - 4096).to_be_bytes());
    let mut store = rig.open().unwrap();
    run(store.put::<super::Tags>(RecordKey::Natural(b"x".to_vec()), "x".into())).unwrap();
    assert_eq!(store.meta_generation(), 2);
    let keys = rig.keys_text();
    assert!(!keys.iter().any(|key| key.starts_with("_meta/g1/")));
    assert!(keys.contains(&"_meta/g2/format".to_owned()));
    assert!(keys.contains(&"_meta/g2/current/test_notes".to_owned()));
    assert!(keys.contains(&"_meta/g2/current/test_tags".to_owned()));
    assert_eq!(stored_count(&rig, 2), 4096);
    assert!(!rig.keys.prepared().contains(&KeyId::Meta { generation: 1 }));
    drop(store);
    let store = rig.open().unwrap();
    assert!(matches!(
        run(store.get::<Notes>(&note_key(1))).unwrap(),
        Found::Present(found) if found == note(1)
    ));
}

#[test]
fn an_interrupted_meta_replacement_leaves_the_old_generation_intact() {
    covers!("LOC-061");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let before = rig.entries();
    rig.kv.cut_after(0);
    assert!(run(store.replace_meta_key()).is_err());
    assert_eq!(rig.entries(), before);
    rig.kv.restore();
    drop(store);
    let mut store = rig.open().unwrap();
    assert_eq!(store.meta_generation(), 1);
    // The key prepared for the generation that never came is dropped at start.
    assert!(!rig.keys.prepared().contains(&KeyId::Meta { generation: 2 }));
    run(store.replace_meta_key()).unwrap();
    assert_eq!(store.meta_generation(), 2);
    assert!(matches!(
        run(store.get::<Notes>(&note_key(1))).unwrap(),
        Found::Present(_)
    ));
}

#[test]
fn the_count_record_covers_its_own_seal_at_a_step_boundary() {
    covers!("LOC-012");
    let rig = Rig::new();
    rig.open().unwrap();
    // One seal short of a step: the next own record ends exactly on the boundary, and the
    // count record that raises the count is one seal more.
    rig.plant_own(1, &OwnRecord::Count, &4095_u64.to_be_bytes());
    let mut store = rig.open().unwrap();
    let meta = KeyId::Meta { generation: 1 };
    let before = rig.keys.seals_under(meta) as u64;
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let made = rig.keys.seals_under(meta) as u64 - before;
    assert_eq!(made, 2, "the pointer and the count");
    assert!(stored_count(&rig, 1) >= 4095 + made);
}

#[test]
fn a_rewrite_restarted_in_new_processes_keeps_its_count_above_its_seals() {
    covers!("LOC-012", "LOC-021");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let changes = (0..200)
        .map(|n| Change::Put(note_key(n), note(n)))
        .collect();
    run(store.write::<Notes>(changes)).unwrap();
    drop(store);
    // Each process ends at another point of the rewrite.
    for cut in 1..4 {
        let mut store = rig.open().unwrap();
        rig.kv.cut_after(cut);
        assert!(run(store.rewrite::<Notes>()).is_err());
        drop(store);
        rig.kv.restore();
    }
    let mut store = rig.open().unwrap();
    run(store.migrate::<Notes>()).unwrap();
    let current = store.current("test_notes").unwrap();
    let key = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: current.generation,
    };
    assert_eq!(current.generation, 2);
    assert!(current.count >= rig.keys.seals_under(key) as u64);
    assert!(!rig.keys.nonce_reused());
}

#[test]
fn a_meta_replacement_during_a_rewrite_carries_its_next_record() {
    covers!("LOC-061", "LOC-012");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let changes = (0..100)
        .map(|n| Change::Put(note_key(n), note(n)))
        .collect();
    run(store.write::<Notes>(changes)).unwrap();
    // `next` and the first records of the new generation are written, then the process ends.
    rig.kv.cut_after(2);
    assert!(run(store.rewrite::<Notes>()).is_err());
    rig.kv.restore();
    drop(store);
    let mut store = rig.open().unwrap();
    let next = store.next("test_notes").unwrap();
    run(store.replace_meta_key()).unwrap();
    assert_eq!(
        rig.pointer(2, &OwnRecord::Next("test_notes".into())),
        Some(next)
    );
    drop(store);
    let mut store = rig.open().unwrap();
    assert_eq!(store.next("test_notes"), Some(next));
    // The rewrite then continues from the count reserved in `next`.
    run(store.migrate::<Notes>()).unwrap();
    let current = store.current("test_notes").unwrap();
    assert!(current.count >= next.count);
    assert!(
        current.count
            >= rig.keys.seals_under(KeyId::Family {
                family: Notes::SPEC.key_family(),
                generation: 2,
            }) as u64
    );
}

#[test]
fn the_meta_key_is_replaced_while_a_takeover_still_fits_below_the_bound() {
    covers!("LOC-061", "ARC-045");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    drop(store);
    // Two steps below the bound: a raise would leave one step, too little for the two seals
    // of a takeover above every seal counted, so the key is replaced first.
    rig.plant_own(
        1,
        &OwnRecord::Count,
        &(COUNT_BOUND - 2 * 4096).to_be_bytes(),
    );
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(2), note(2))).unwrap();
    assert_eq!(store.meta_generation(), 2);
    // Three steps below, the raise leaves room and the key stays.
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    drop(store);
    rig.plant_own(
        1,
        &OwnRecord::Count,
        &(COUNT_BOUND - 3 * 4096).to_be_bytes(),
    );
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(2), note(2))).unwrap();
    assert_eq!(store.meta_generation(), 1);
    assert_eq!(stored_count(&rig, 1), COUNT_BOUND - 2 * 4096);
}
