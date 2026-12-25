//! Clearing one family as the store's own operation (LOC-042, LOC-012, LOC-023, ARC-045).

use firecraft_ports::KeyId;
use firecraft_testkit::covers;

use super::{Events, FAMILIES, Notes, NotesV1, OLD_FAMILIES, Rig, Tags, note, note_key, run};
use crate::errors::{FAMILY_REFUSED, FAMILY_UNKNOWN, STORE_LOST};
use crate::family::Family;
use crate::layout::{OwnRecord, generation_prefix};
use crate::store::{Fencing, Found, RecordKey};

/// A store holding three notes and a fourth record of the notes that cannot be read, and a tag.
fn filled(fencing: Fencing) -> Rig {
    let rig = Rig::new();
    let mut store = rig.open_with(&FAMILIES, fencing).unwrap();
    for n in 1..=3 {
        run(store.put::<Notes>(note_key(n), note(n))).unwrap();
    }
    run(store.put::<Tags>(RecordKey::Natural(b"t".to_vec()), "tag".into())).unwrap();
    // A record that fails authentication, in the live generation (LOC-015).
    let live = store.current("test_notes").unwrap().generation;
    let key = format!(
        "{}{}",
        generation_prefix("test_notes", live),
        "ab".repeat(32)
    );
    rig.kv
        .tamper(crate::layout::RECORDS, key.into_bytes(), vec![1; 40]);
    rig
}

fn notes_keys(rig: &Rig) -> Vec<String> {
    rig.keys_text()
        .into_iter()
        .filter(|key| key.starts_with("test_notes/"))
        .collect()
}

#[test]
fn clearing_a_family_deletes_its_records_and_keeps_its_counts() {
    covers!("LOC-012");
    let rig = filled(Fencing::Exclusive);
    let mut store = rig.open().unwrap();
    let pointer = store.current("test_notes").unwrap();
    let others: Vec<String> = rig
        .keys_text()
        .into_iter()
        .filter(|key| !key.starts_with("test_notes/"))
        .collect();
    assert_eq!(run(store.clear::<Notes>()).unwrap(), 4);
    assert!(notes_keys(&rig).is_empty());
    // Every other key stays, the pointer of the notes among them, with its count.
    assert_eq!(rig.keys_text(), others);
    assert_eq!(
        rig.pointer(1, &OwnRecord::Current("test_notes".into())),
        Some(pointer)
    );
    assert!(matches!(
        run(store.get::<Notes>(&note_key(1))).unwrap(),
        Found::Missing
    ));
    assert!(matches!(
        run(store.get::<Tags>(&RecordKey::Natural(b"t".to_vec()))).unwrap(),
        Found::Present(tag) if tag == "tag"
    ));
    // A later record goes on under the same key and count: no seal count starts again.
    let key = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: pointer.generation,
    };
    let sealed = rig.keys.seals_under(key);
    run(store.put::<Notes>(note_key(9), note(9))).unwrap();
    assert_eq!(rig.keys.seals_under(key), sealed + 1);
    let after = store.current("test_notes").unwrap();
    assert_eq!(after.generation, pointer.generation);
    assert!(after.count >= pointer.count);
    // Opened again, the store finds the one record.
    drop(store);
    let store = rig.open().unwrap();
    assert_eq!(run(store.list::<Notes>()).unwrap().records.len(), 1);
    // A family with nothing stored clears nothing.
    let mut store = store;
    assert_eq!(run(store.clear::<Events>()).unwrap(), 0);
}

#[test]
fn a_family_the_build_does_not_know_or_refuses_is_never_cleared() {
    covers!("LOC-023");
    let rig = filled(Fencing::Exclusive);
    let before = rig.entries();
    // Not a family the store was opened with.
    let mut store = rig.open_with(&[Tags::SPEC], Fencing::Exclusive).unwrap();
    assert_eq!(
        run(store.clear::<Notes>()).unwrap_err().code(),
        FAMILY_UNKNOWN
    );
    assert_eq!(rig.entries(), before);
    drop(store);
    // Known, but written at a newer schema version than this build's: refused.
    let mut store = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(
        run(store.clear::<NotesV1>()).unwrap_err().code(),
        FAMILY_REFUSED
    );
    assert_eq!(rig.entries(), before);
}

#[test]
fn a_tab_that_lost_the_store_clears_nothing() {
    covers!("ARC-045");
    let rig = filled(Fencing::Epoch);
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let mut second = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let before = rig.entries();
    assert!(!first.is_lost(), "nothing was refused yet");
    assert_eq!(run(first.clear::<Notes>()).unwrap_err().code(), STORE_LOST);
    assert!(first.is_lost() && !second.is_lost());
    assert_eq!(rig.entries(), before);
    // The tab that holds the store clears the family, in one fenced batch.
    let committed = rig.kv.committed();
    assert_eq!(run(second.clear::<Notes>()).unwrap(), 4);
    assert_eq!(rig.kv.committed(), committed + 1);
    assert!(notes_keys(&rig).is_empty());
}
