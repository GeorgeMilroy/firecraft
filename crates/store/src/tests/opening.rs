//! Opening a store: the first batch, the device key, the refusals and the clean-up at start.

use firecraft_model::FactValue;
use firecraft_ports::{KeyId, KeyProtector, KeyUnavailable};
use firecraft_testkit::covers;

use super::{FAMILIES, Notes, NotesV1, OLD_FAMILIES, Rig, Tags, note, note_key, run};
use crate::errors::{
    FAMILY_REFUSED, FORMAT_NEWER, FORMAT_UNREADABLE, KEY_NOT_FOUND, KEY_UNAVAILABLE, KEY_WRONG,
    META_DAMAGED, TWO_META_GENERATIONS,
};
use crate::family::Family;
use crate::layout::{OwnRecord, Pointer, RECORDS, generation_prefix};
use crate::store::{FamilyStatus, Fencing, Found, RecordKey, Refusal};

/// A rig with a store holding two notes and a tag.
fn filled() -> Rig {
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    run(store.put::<Notes>(note_key(2), note(2))).unwrap();
    run(store.put::<Tags>(RecordKey::Natural(b"t".to_vec()), "tag".into())).unwrap();
    rig
}

#[test]
fn a_new_store_writes_format_and_one_step_of_count_first() {
    covers!("LOC-064", "LOC-062");
    let rig = Rig::new();
    rig.kv.cut_after(1);
    // The first batch commits; the next would not, so this shows what the first holds.
    let store = rig.open().unwrap();
    assert_eq!(rig.keys.created(), 1);
    assert_eq!(rig.keys_text(), ["_meta/g1/count", "_meta/g1/format"]);
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Format),
        Some(vec![0, 0, 0, 1])
    );
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Count),
        Some(4096_u64.to_be_bytes().to_vec())
    );
    assert_eq!(store.meta_generation(), 1);
    assert_eq!(store.meta_count(), 4096);
}

#[test]
fn a_store_created_meanwhile_by_another_instance_is_opened_not_overwritten() {
    covers!("LOC-064", "LOC-012");
    // The key exists and the store looks empty, but another instance creates the store and
    // raises its count before this one's first batch lands.
    let rig = Rig::new().on_device(7);
    let raised = 1_u64 << 20;
    let format = rig.seal_own(1, &OwnRecord::Format, &1_u32.to_be_bytes());
    let count = rig.seal_own(1, &OwnRecord::Count, &raised.to_be_bytes());
    rig.kv
        .interject(RECORDS, b"_meta/g1/format".to_vec(), format);
    rig.kv.interject(RECORDS, b"_meta/g1/count".to_vec(), count);
    let store = rig.open().unwrap();
    // The first batch required that no format record exist, so it wrote nothing; the store
    // was then opened as it stood, and its count never went back to one step.
    let stored = rig.own_plaintext(1, &OwnRecord::Count).unwrap();
    assert!(u64::from_be_bytes(stored.try_into().unwrap()) >= raised);
    assert!(store.meta_count() >= raised);
}

#[test]
fn a_family_s_first_batch_writes_its_first_current_record() {
    covers!("LOC-064", "LOC-012");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let before = rig.kv.committed();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    // The record and its pointer commit together.
    assert_eq!(rig.kv.committed(), before + 1);
    assert_eq!(
        rig.pointer(1, &OwnRecord::Current("test_notes".into())),
        Some(Pointer {
            generation: 1,
            schema_version: 2,
            count: 4096
        })
    );
    // A first batch of more records than one step reserves the multiple it needs.
    let changes = (0..5000)
        .map(|n| {
            crate::store::Change::Put(
                RecordKey::Natural(n.to_string().into_bytes()),
                n.to_string(),
            )
        })
        .collect();
    run(store.write::<Tags>(changes)).unwrap();
    assert_eq!(
        rig.pointer(1, &OwnRecord::Current("test_tags".into())),
        Some(Pointer {
            generation: 1,
            schema_version: 1,
            count: 8192
        })
    );
}

#[test]
fn an_existing_key_is_used_when_no_store_exists() {
    covers!("LOC-062");
    let rig = Rig::new().on_device(9);
    rig.open().unwrap();
    assert_eq!(rig.keys.created(), 0);
}

#[test]
fn no_key_is_created_over_existing_records() {
    covers!("LOC-062", "LOC-016");
    let rig = filled();
    let before = rig.entries();
    run(rig.keys.erase()).unwrap();
    let error = rig.open().unwrap_err();
    assert_eq!(error.code(), KEY_NOT_FOUND);
    assert_eq!(rig.keys.created(), 1, "only the first open created a key");
    assert_eq!(rig.entries(), before);
    // A store that holds any record at all exists, even without its own records.
    let rig = Rig::new();
    rig.kv.tamper(RECORDS, b"stray".to_vec(), b"x".to_vec());
    assert_eq!(rig.open().unwrap_err().code(), KEY_NOT_FOUND);
    assert_eq!(rig.keys.created(), 0);
}

#[test]
fn an_unavailable_key_is_reported_with_its_cause_and_changes_nothing() {
    covers!("LOC-016");
    let rig = filled();
    let before = rig.entries();
    for (cause, text) in [
        (KeyUnavailable::Denied, "denied"),
        (KeyUnavailable::Locked, "locked"),
        (KeyUnavailable::Failed, "failed"),
    ] {
        rig.keys.set_unavailable(Some(cause));
        let error = rig.open().unwrap_err();
        assert_eq!(error.code(), KEY_UNAVAILABLE);
        assert_eq!(
            error.fact("cause").and_then(|value| value.as_text()),
            Some(text)
        );
        assert_eq!(rig.entries(), before);
    }
    // Retrying once the keychain answers works.
    rig.keys.set_unavailable(None);
    assert!(rig.open().is_ok());
    assert_eq!(rig.keys.created(), 1);
}

#[test]
fn a_store_from_another_device_is_reported_and_left_alone() {
    covers!("LOC-016", "LOC-023");
    let rig = filled();
    let before = rig.entries();
    let copied = rig.on_device(99);
    assert_eq!(copied.open().unwrap_err().code(), KEY_WRONG);
    assert_eq!(copied.keys.created(), 0);
    assert_eq!(rig.entries(), before);
}

#[test]
fn a_newer_store_format_is_refused_untouched() {
    covers!("LOC-023");
    let rig = filled();
    rig.plant_own(1, &OwnRecord::Format, &2_u32.to_be_bytes());
    let before = rig.entries();
    let error = rig.open().unwrap_err();
    assert_eq!(error.code(), FORMAT_NEWER);
    assert_eq!(error.fact("found"), Some(FactValue::Unsigned(2)));
    assert_eq!(rig.entries(), before);
}

#[test]
fn a_store_without_readable_own_records_is_refused_untouched() {
    covers!("LOC-023");
    // No key that begins with `_meta/g`.
    let rig = filled();
    for (key, _) in rig.entries() {
        if key.starts_with(b"_meta/") {
            rig.kv.tamper_remove(RECORDS, &key);
        }
    }
    let before = rig.entries();
    assert_eq!(rig.open().unwrap_err().code(), FORMAT_UNREADABLE);
    assert_eq!(rig.entries(), before);
    // No format record.
    let rig = filled();
    rig.kv.tamper_remove(RECORDS, b"_meta/g1/format");
    assert_eq!(rig.open().unwrap_err().code(), FORMAT_UNREADABLE);
    // A format record of an envelope this build does not know.
    let rig = filled();
    let mut format = rig.value("_meta/g1/format").unwrap();
    format[0] = 2;
    rig.kv.tamper(RECORDS, b"_meta/g1/format".to_vec(), format);
    assert_eq!(rig.open().unwrap_err().code(), FORMAT_UNREADABLE);
    // A key under `_meta/g` with no generation the layout writes.
    let rig = filled();
    rig.kv
        .tamper(RECORDS, b"_meta/g01/format".to_vec(), vec![1]);
    assert_eq!(rig.open().unwrap_err().code(), FORMAT_UNREADABLE);
    // An own record that format 1 does not define.
    let rig = filled();
    rig.plant_own(1, &OwnRecord::Format, &1_u32.to_be_bytes());
    rig.kv.tamper(RECORDS, b"_meta/g1/other".to_vec(), vec![1]);
    assert_eq!(rig.open().unwrap_err().code(), META_DAMAGED);
}

#[test]
fn keys_of_two_meta_generations_are_refused_untouched() {
    covers!("LOC-023", "LOC-061");
    let rig = filled();
    run(rig.keys.prepare(KeyId::Meta { generation: 2 })).unwrap();
    rig.plant_own(2, &OwnRecord::Format, &1_u32.to_be_bytes());
    let before = rig.entries();
    assert_eq!(rig.open().unwrap_err().code(), TWO_META_GENERATIONS);
    assert_eq!(rig.entries(), before);
}

#[test]
fn a_family_with_a_newer_schema_is_refused_and_the_others_used() {
    covers!("LOC-023", "LOC-066");
    // A newer build wrote the notes at version 2; this build knows version 1 only.
    let rig = filled();
    // A stale generation of the refused family stays, untouched.
    run(rig.keys.prepare(KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 7,
    }))
    .unwrap();
    rig.plant(
        KeyId::Family {
            family: Notes::SPEC.key_family(),
            generation: 7,
        },
        "test_notes",
        &format!("{}{}", generation_prefix("test_notes", 7), "00".repeat(32)),
        2,
        b"{}",
    );
    let before = rig.entries();
    let mut store = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(Refusal::NewerSchema { found: 2 })
    );
    let error = run(store.get::<NotesV1>(&note_key(1))).err().unwrap();
    assert_eq!(error.code(), FAMILY_REFUSED);
    assert_eq!(
        error.fact("reason").and_then(|value| value.as_text()),
        Some("newer_schema")
    );
    assert!(run(store.put::<NotesV1>(note_key(3), super::NoteV1 { title: "x".into() })).is_err());
    assert!(run(store.migrate::<NotesV1>()).is_err());
    assert_eq!(
        rig.entries(),
        before,
        "nothing of the refused family changed"
    );
    // The other families are used as usual.
    assert!(matches!(
        run(store.get::<Tags>(&RecordKey::Natural(b"t".to_vec()))).unwrap(),
        Found::Present(tag) if tag == "tag"
    ));
    run(store.put::<Tags>(RecordKey::Natural(b"u".to_vec()), "more".into())).unwrap();
}

#[test]
fn a_family_the_build_does_not_know_is_never_cleared() {
    covers!("LOC-023", "LOC-066");
    let rig = filled();
    // A stale generation of the unknown family must stay.
    rig.plant(
        KeyId::Family {
            family: Notes::SPEC.key_family(),
            generation: 1,
        },
        "test_notes",
        &format!("{}{}", generation_prefix("test_notes", 9), "11".repeat(32)),
        2,
        b"{}",
    );
    let notes_before: Vec<_> = rig
        .entries()
        .into_iter()
        .filter(|(key, _)| key.starts_with(b"test_notes/") || key.ends_with(b"/test_notes"))
        .collect();
    let without_notes = [Tags::SPEC, super::Events::SPEC];
    let mut store = rig.open_with(&without_notes, Fencing::Exclusive).unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(Refusal::UnknownFamily)
    );
    run(store.put::<Tags>(RecordKey::Natural(b"v".to_vec()), "v".into())).unwrap();
    // Replacing the meta key carries the unknown family's pointer along.
    run(store.replace_meta_key()).unwrap();
    let notes_after: Vec<_> = rig
        .entries()
        .into_iter()
        .filter(|(key, _)| key.starts_with(b"test_notes/"))
        .collect();
    assert_eq!(
        notes_after,
        notes_before
            .into_iter()
            .filter(|(key, _)| key.starts_with(b"test_notes/"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        rig.pointer(2, &OwnRecord::Current("test_notes".into()))
            .map(|pointer| pointer.generation),
        Some(1)
    );
    // The full build still reads them.
    drop(store);
    let store = rig.open().unwrap();
    assert!(matches!(
        run(store.get::<Notes>(&note_key(1))).unwrap(),
        Found::Present(found) if found == note(1)
    ));
}

#[test]
fn a_record_of_an_unknown_envelope_refuses_its_family() {
    covers!("LOC-023", "LOC-060");
    let rig = filled();
    let (key, mut value) = rig
        .entries()
        .into_iter()
        .find(|(key, _)| key.starts_with(b"test_notes/"))
        .unwrap();
    value[0] = 2;
    rig.kv.tamper(RECORDS, key, value);
    let before = rig.entries();
    let store = rig.open().unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(Refusal::UnknownEnvelope)
    );
    assert!(matches!(
        store.status("test_tags"),
        FamilyStatus::Ready { .. }
    ));
    assert_eq!(rig.entries(), before);
}

#[test]
fn an_unreadable_pointer_refuses_its_family_and_blocks_a_meta_replacement() {
    covers!("LOC-066", "LOC-015", "LOC-061");
    let rig = filled();
    let key = b"_meta/g1/current/test_notes".to_vec();
    let mut value = rig.value("_meta/g1/current/test_notes").unwrap();
    let last = value.len() - 1;
    value[last] ^= 1;
    rig.kv.tamper(RECORDS, key, value);
    // A stale generation of the family is not deleted on the strength of a pointer that
    // could not be read.
    rig.plant(
        KeyId::Family {
            family: Notes::SPEC.key_family(),
            generation: 1,
        },
        "test_notes",
        &format!("{}{}", generation_prefix("test_notes", 3), "22".repeat(32)),
        2,
        b"{}",
    );
    let before = rig.entries();
    let mut store = rig.open().unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(Refusal::UnreadablePointer)
    );
    assert_eq!(rig.entries(), before);
    assert_eq!(
        run(store.replace_meta_key()).unwrap_err().code(),
        crate::errors::META_REPLACEMENT_BLOCKED
    );
    assert_eq!(rig.entries(), before);
}

#[test]
fn records_of_generations_no_pointer_names_are_deleted_at_start() {
    covers!("LOC-066", "LOC-067");
    let rig = filled();
    let stale = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 5,
    };
    run(rig.keys.prepare(stale)).unwrap();
    let stale_key = format!("{}{}", generation_prefix("test_notes", 5), "33".repeat(32));
    rig.plant(stale, "test_notes", &stale_key, 2, b"{}");
    // A key prepared by a process that ended before its first record: no record holds it.
    let orphan = KeyId::Family {
        family: Tags::SPEC.key_family(),
        generation: 2,
    };
    run(rig.keys.prepare(orphan)).unwrap();
    run(rig.keys.prepare(KeyId::Meta { generation: 4 })).unwrap();
    let store = rig.open().unwrap();
    assert!(rig.value(&stale_key).is_none());
    assert!(!rig.keys.prepared().contains(&stale));
    assert!(!rig.keys.prepared().contains(&orphan));
    assert!(!rig.keys.prepared().contains(&KeyId::Meta { generation: 4 }));
    // The live keys stay.
    for live in [
        KeyId::Meta { generation: 1 },
        KeyId::Family {
            family: Notes::SPEC.key_family(),
            generation: 1,
        },
        KeyId::Family {
            family: Tags::SPEC.key_family(),
            generation: 1,
        },
    ] {
        assert!(rig.keys.prepared().contains(&live), "{live:?}");
    }
    assert!(matches!(
        run(store.get::<Notes>(&note_key(2))).unwrap(),
        Found::Present(found) if found == note(2)
    ));
}

#[test]
fn records_without_a_current_record_are_refused_not_deleted() {
    covers!("LOC-066", "LOC-023");
    let rig = filled();
    rig.kv
        .tamper_remove(RECORDS, b"_meta/g1/current/test_notes");
    let before = rig.entries();
    let store = rig.open().unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(Refusal::MissingPointer)
    );
    assert_eq!(rig.entries(), before);
}

#[test]
fn every_reserved_seal_counts_as_used_when_the_store_is_opened() {
    covers!("LOC-012");
    let rig = filled();
    // One open after the other, each sealing one note.
    let counts: Vec<u64> = (10..13)
        .map(|n| {
            let mut store = rig.open().unwrap();
            run(store.put::<Notes>(note_key(n), note(n))).unwrap();
            store.current("test_notes").unwrap().count
        })
        .collect();
    assert_eq!(counts, [8192, 12288, 16384]);
    assert_eq!(
        rig.pointer(1, &OwnRecord::Current("test_notes".into()))
            .unwrap()
            .count,
        16384
    );
}

#[test]
fn a_store_on_desktop_keeps_no_epoch() {
    covers!("ARC-045");
    let rig = filled();
    rig.open().unwrap();
    assert!(rig.value("_meta/g1/epoch").is_none());
}

#[test]
fn taking_the_store_over_fences_the_tab_that_lost_it() {
    covers!("ARC-045", "ARC-024");
    let rig = filled();
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Epoch),
        Some(1_u64.to_be_bytes().to_vec())
    );
    run(first.put::<Notes>(note_key(5), note(5))).unwrap();
    let mut second = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Epoch),
        Some(2_u64.to_be_bytes().to_vec())
    );
    let before = rig.entries();
    let error = run(first.put::<Notes>(note_key(6), note(6))).unwrap_err();
    assert_eq!(error.code(), crate::errors::STORE_LOST);
    assert!(run(first.delete::<Notes>(note_key(5))).is_err());
    assert_eq!(
        rig.entries(),
        before,
        "the tab that lost the store changed nothing"
    );
    run(second.put::<Notes>(note_key(6), note(6))).unwrap();
    // A meta replacement keeps the epoch and the fence.
    run(second.replace_meta_key()).unwrap();
    assert_eq!(
        rig.own_plaintext(2, &OwnRecord::Epoch),
        Some(2_u64.to_be_bytes().to_vec())
    );
    run(second.put::<Notes>(note_key(7), note(7))).unwrap();
    assert!(run(first.put::<Notes>(note_key(8), note(8))).is_err());
    // The first tab takes it back by opening again.
    let mut again = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(again.put::<Notes>(note_key(8), note(8))).unwrap();
    assert_eq!(
        run(second.put::<Notes>(note_key(9), note(9)))
            .unwrap_err()
            .code(),
        crate::errors::STORE_LOST
    );
}

#[test]
fn a_takeover_that_meets_another_change_starts_again() {
    covers!("ARC-045", "LOC-012");
    let rig = filled();
    rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    // While another tab takes over, the holder's last write lands and raises the meta count
    // far beyond what the taker read.
    let raised = 1_u64 << 20;
    let count = rig.seal_own(1, &OwnRecord::Count, &raised.to_be_bytes());
    rig.kv.interject(RECORDS, b"_meta/g1/count".to_vec(), count);
    let taker = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    // The takeover found other bytes and started again, so it never wrote a lower count.
    let stored = rig.own_plaintext(1, &OwnRecord::Count).unwrap();
    assert!(u64::from_be_bytes(stored.try_into().unwrap()) > raised);
    assert!(taker.meta_count() > raised);
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Epoch),
        Some(2_u64.to_be_bytes().to_vec())
    );
}
