//! Opening a store: the first batch, the device key, the refusals and the clean-up at start.

use std::time::Duration;

use firecraft_model::{Category, Error, FactValue, error_code};
use firecraft_ports::fakes::{FakeKeyProtector, FakeKvStore, FakeRandom};
use firecraft_ports::keys::{KEY_ALREADY_EXISTS, key_already_exists};
use firecraft_ports::{KeyId, KeyProtector, KeyUnavailable};
use firecraft_testkit::covers;

use super::{FAMILIES, Notes, NotesV1, OLD_FAMILIES, Rig, Tags, note, note_key, run};
use crate::errors::{
    FAMILY_REFUSED, FORMAT_NEWER, FORMAT_UNREADABLE, KEY_NOT_CREATED, KEY_NOT_FOUND,
    KEY_UNAVAILABLE, KEY_WRONG, META_DAMAGED, META_REPLACEMENT_BLOCKED, STORE_LOST,
    TAKEOVER_FAILED, TWO_META_GENERATIONS,
};
use crate::family::Family;
use crate::layout::{COUNT_BOUND, OwnRecord, Pointer, RECORDS, generation_prefix};
use crate::store::{
    Change, FamilyStatus, Fencing, Found, RecordKey, Refusal, TAKEOVER_ATTEMPTS,
    TAKEOVER_FIRST_WAIT,
};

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
    covers!("LOC-064", "LOC-062", "LOC-072");
    let rig = Rig::new();
    rig.kv.cut_after(1);
    // The first batch commits; the next would not, so this shows what the first holds.
    let store = rig.open().unwrap();
    assert_eq!(rig.keys.created(), 1);
    assert_eq!(rig.keys_text(), ["_meta/g1/count", "_meta/g1/format"]);
    // Store format 2: an M1 build refuses it as newer (LOC-023, LOC-072).
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Format),
        Some(vec![0, 0, 0, 2])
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
    assert_eq!(
        error.fact("cause").and_then(|value| value.as_text()),
        Some("not_found")
    );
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
        (KeyUnavailable::TimedOut, "timed_out"),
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
    covers!("LOC-023", "LOC-072");
    // This build writes format 2 and refuses 3, as an M1 build refuses 2.
    let rig = filled();
    rig.plant_own(1, &OwnRecord::Format, &3_u32.to_be_bytes());
    let before = rig.entries();
    let error = rig.open().unwrap_err();
    assert_eq!(error.code(), FORMAT_NEWER);
    assert_eq!(error.fact("found"), Some(FactValue::Unsigned(3)));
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

#[test]
fn a_takeover_never_lowers_a_count_the_holder_raised_after_it_was_read() {
    covers!("ARC-045", "LOC-012", "LOC-061");
    let rig = Rig::new();
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(first.put::<Notes>(note_key(1), note(1))).unwrap();
    drop(first);
    // Three steps below the bound: the holder's takeover takes one and its first own record may
    // take another, which brings the count to where the meta key must be replaced.
    rig.plant_own(
        1,
        &OwnRecord::Count,
        &(COUNT_BOUND - 3 * 4096).to_be_bytes(),
    );
    let mut holder = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(holder.put::<Notes>(note_key(2), note(2))).unwrap();
    // After the taker read the store and before its first batch, the holder raises the notes
    // count; the meta count it reserved covers that pointer, so the count record is unchanged.
    let changes = (3..4100)
        .map(|n| Change::Put(note_key(n), note(n)))
        .collect();
    rig.hold_back(|| run(holder.write::<Notes>(changes)).unwrap());
    let raised = holder.current("test_notes").unwrap().count;
    let taker = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let stored = rig
        .stored_count(
            taker.meta_generation(),
            &OwnRecord::Current("test_notes".into()),
        )
        .unwrap();
    assert!(stored >= raised, "count lowered from {raised} to {stored}");
    assert!(taker.current("test_notes").unwrap().count >= raised);
    assert_eq!(
        run(holder.put::<Notes>(note_key(1), note(9)))
            .unwrap_err()
            .code(),
        STORE_LOST
    );
}

#[test]
fn a_takeover_reads_the_store_again_before_it_seals() {
    covers!("ARC-045", "LOC-012");
    let rig = Rig::new();
    let mut holder = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(holder.put::<Notes>(note_key(1), note(1))).unwrap();
    drop(holder);
    // The holder raises the notes count, not the meta count, between the taker's reading and
    // its takeover.
    let raised = Pointer {
        generation: 1,
        schema_version: 2,
        count: 8192,
    };
    let bytes = rig.seal_own(
        1,
        &OwnRecord::Current("test_notes".into()),
        &raised.encode(),
    );
    rig.kv
        .interject(RECORDS, b"_meta/g1/current/test_notes".to_vec(), bytes);
    let mut taker = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(taker.current("test_notes"), Some(raised));
    run(taker.put::<Notes>(note_key(2), note(2))).unwrap();
    assert!(taker.current("test_notes").unwrap().count > raised.count);
}

#[test]
fn one_web_start_that_writes_uses_one_step_of_the_meta_count() {
    covers!("LOC-012", "ARC-045");
    let rig = Rig::new();
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(first.put::<Notes>(note_key(1), note(1))).unwrap();
    drop(first);
    let before = rig.stored_count(1, &OwnRecord::Count).unwrap();
    let mut second = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    // A write that needs a new pointer record: the takeover's step covers it too.
    let changes = (2..4100)
        .map(|n| Change::Put(note_key(n), note(n)))
        .collect();
    run(second.write::<Notes>(changes)).unwrap();
    let after = rig.stored_count(1, &OwnRecord::Count).unwrap();
    assert_eq!(after - before, 4096);
}

#[test]
fn a_tab_that_finds_no_room_for_a_takeover_takes_the_store_by_replacing_the_meta_key() {
    covers!("ARC-045", "LOC-061", "LOC-012");
    let rig = filled();
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    // The count stands where no takeover fits below the bound, as a tab that took the store
    // over and ended before it replaced the meta key leaves it.
    rig.plant_own(1, &OwnRecord::Count, &(COUNT_BOUND - 4096).to_be_bytes());
    let notes = rig.pointer(1, &OwnRecord::Current("test_notes".into()));
    let mut second = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(second.meta_generation(), 2);
    assert!(
        !rig.keys_text()
            .iter()
            .any(|key| key.starts_with("_meta/g1/"))
    );
    assert_eq!(
        rig.own_plaintext(2, &OwnRecord::Epoch),
        Some(2_u64.to_be_bytes().to_vec())
    );
    assert_eq!(
        rig.pointer(2, &OwnRecord::Current("test_notes".into())),
        notes
    );
    assert_eq!(rig.stored_count(2, &OwnRecord::Count), Some(4096));
    assert_eq!(
        run(first.put::<Notes>(note_key(5), note(5)))
            .unwrap_err()
            .code(),
        STORE_LOST
    );
    run(second.put::<Notes>(note_key(5), note(5))).unwrap();
    // The replacement applies only while the count record holds the bytes read at open: here
    // another writer changes it, and a pointer with it, just before, so opening starts again
    // and keeps the raised pointer.
    drop(second);
    rig.plant_own(2, &OwnRecord::Count, &(COUNT_BOUND - 4096).to_be_bytes());
    let raised = Pointer {
        count: 1 << 20,
        ..rig
            .pointer(2, &OwnRecord::Current("test_notes".into()))
            .unwrap()
    };
    rig.kv.interject(
        RECORDS,
        b"_meta/g2/count".to_vec(),
        rig.seal_own(2, &OwnRecord::Count, &(COUNT_BOUND - 4096).to_be_bytes()),
    );
    rig.kv.interject(
        RECORDS,
        b"_meta/g2/current/test_notes".to_vec(),
        rig.seal_own(
            2,
            &OwnRecord::Current("test_notes".into()),
            &raised.encode(),
        ),
    );
    let third = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(third.meta_generation(), 3);
    assert_eq!(
        rig.pointer(3, &OwnRecord::Current("test_notes".into())),
        Some(raised)
    );
}

#[test]
fn a_store_whose_meta_key_cannot_be_replaced_is_still_read() {
    covers!("LOC-023", "LOC-061", "ARC-045");
    for fencing in [Fencing::Epoch, Fencing::Exclusive] {
        // Takeover fits, and the holder cannot make room afterwards; or no takeover fits.
        for steps in [2, 1] {
            let rig = filled();
            rig.open_with(&FAMILIES, fencing).unwrap();
            let mut tags = rig.value("_meta/g1/current/test_tags").unwrap();
            let last = tags.len() - 1;
            tags[last] ^= 1;
            rig.kv
                .tamper(RECORDS, b"_meta/g1/current/test_tags".to_vec(), tags);
            rig.plant_own(
                1,
                &OwnRecord::Count,
                &(COUNT_BOUND - steps * 4096).to_be_bytes(),
            );
            // A record of the notes that fails authentication.
            let (key, mut value) = rig
                .entries()
                .into_iter()
                .find(|(key, _)| key.starts_with(b"test_notes/"))
                .unwrap();
            value[20] ^= 1;
            rig.kv.tamper(RECORDS, key, value);
            let mut store = rig.open_with(&FAMILIES, fencing).unwrap();
            let before = rig.entries();
            assert_eq!(
                store.write_refusal().map(|error| error.code()),
                Some(META_REPLACEMENT_BLOCKED),
                "{fencing:?}, {steps} steps"
            );
            let unreadable = run(store.unreadable::<Notes>()).unwrap();
            assert_eq!(unreadable.len(), 1);
            if fencing == Fencing::Epoch && steps == 1 {
                // A tab that could not take the store over changes nothing, even what needs no
                // own record.
                assert_eq!(
                    run(store.delete_unreadable::<Notes>(&unreadable[0]))
                        .unwrap_err()
                        .code(),
                    META_REPLACEMENT_BLOCKED
                );
                assert_eq!(rig.entries(), before);
            }
            assert_eq!(
                store.status("test_tags"),
                FamilyStatus::Refused(Refusal::UnreadablePointer)
            );
            // The other families are read as usual.
            let readable = [1, 2]
                .into_iter()
                .filter(|n| {
                    matches!(
                        run(store.get::<Notes>(&note_key(*n))).unwrap(),
                        Found::Present(found) if found == note(*n)
                    )
                })
                .count();
            assert_eq!(readable, 1);
            assert_eq!(
                run(store.put::<Notes>(note_key(3), note(3)))
                    .unwrap_err()
                    .code(),
                META_REPLACEMENT_BLOCKED
            );
            assert_eq!(rig.entries(), before);
        }
    }
    // Without the refusal, a store says nothing.
    let rig = filled();
    assert!(rig.open().unwrap().write_refusal().is_none());
}

#[test]
fn an_inconsistent_pointer_refuses_its_family_with_a_reason_of_its_own() {
    covers!("LOC-021", "LOC-023", "LOC-066");
    // `next` must name the generation one after the one `current` names.
    for generation in [1, 3] {
        let rig = filled();
        let next = Pointer {
            generation,
            schema_version: 2,
            count: 4096,
        };
        rig.plant_own(1, &OwnRecord::Next("test_notes".into()), &next.encode());
        let before = rig.entries();
        let mut store = rig.open().unwrap();
        assert_eq!(
            store.status("test_notes"),
            FamilyStatus::Refused(Refusal::InconsistentPointer)
        );
        let error = run(store.migrate::<Notes>()).unwrap_err();
        assert_eq!(error.code(), FAMILY_REFUSED);
        assert_eq!(
            error.fact("reason").and_then(|value| value.as_text()),
            Some("inconsistent_pointer")
        );
        assert!(run(store.rewrite::<Notes>()).is_err());
        assert!(run(store.put::<Notes>(note_key(3), note(3))).is_err());
        assert_eq!(rig.entries(), before, "generation {generation}");
        // Both pointers can be read, so a replacement of the meta key carries them as they are.
        run(store.replace_meta_key()).unwrap();
        assert_eq!(
            rig.pointer(2, &OwnRecord::Next("test_notes".into())),
            Some(next)
        );
    }
}

#[test]
fn a_newer_format_is_named_before_the_other_own_records_are_judged() {
    covers!("LOC-023");
    // A newer format with keys of two meta generations.
    let rig = filled();
    rig.plant_own(1, &OwnRecord::Format, &3_u32.to_be_bytes());
    run(rig.keys.prepare(KeyId::Meta { generation: 2 })).unwrap();
    rig.plant_own(2, &OwnRecord::Format, &3_u32.to_be_bytes());
    let before = rig.entries();
    assert_eq!(rig.open().unwrap_err().code(), FORMAT_NEWER);
    assert_eq!(rig.entries(), before);
    // A newer format with an own-record key this format does not write.
    let rig = filled();
    rig.plant_own(1, &OwnRecord::Format, &3_u32.to_be_bytes());
    rig.kv.tamper(RECORDS, b"_meta/gx".to_vec(), vec![1]);
    let before = rig.entries();
    assert_eq!(rig.open().unwrap_err().code(), FORMAT_NEWER);
    assert_eq!(rig.entries(), before);
}

#[test]
fn keys_of_a_family_whose_pointer_cannot_be_read_are_kept() {
    covers!("LOC-067", "LOC-062", "LOC-066");
    let rig = filled();
    let notes_g1 = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 1,
    };
    let original = rig.value("_meta/g1/current/test_notes").unwrap();
    let mut unreadable = original.clone();
    let last = unreadable.len() - 1;
    unreadable[last] ^= 1;
    rig.kv
        .tamper(RECORDS, b"_meta/g1/current/test_notes".to_vec(), unreadable);
    let store = rig.open().unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(Refusal::UnreadablePointer)
    );
    assert!(rig.keys.prepared().contains(&notes_g1));
    drop(store);
    rig.kv
        .tamper_remove(RECORDS, b"_meta/g1/current/test_notes");
    let store = rig.open().unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(Refusal::MissingPointer)
    );
    assert!(rig.keys.prepared().contains(&notes_g1));
    drop(store);
    // Once the pointer is back, the records open with the key that sealed them.
    rig.kv
        .tamper(RECORDS, b"_meta/g1/current/test_notes".to_vec(), original);
    let store = rig.open().unwrap();
    assert!(matches!(
        run(store.get::<Notes>(&note_key(1))).unwrap(),
        Found::Present(found) if found == note(1)
    ));
}

#[test]
fn a_device_key_that_is_not_kept_is_reported_and_nothing_is_written() {
    covers!("LOC-062");
    let rig = Rig::new();
    rig.keys.lose_next_created();
    let error = rig.open().unwrap_err();
    assert_eq!(error.code(), KEY_NOT_CREATED);
    assert!(rig.entries().is_empty());
    // Trying again makes the key and the store.
    rig.open().unwrap();
    assert_eq!(rig.keys.created(), 1);
}

#[test]
fn a_device_key_that_another_tab_made_meanwhile_is_used() {
    covers!("LOC-062");
    let rig = Rig::new();
    rig.keys.made_before_next_create(7);
    let mut store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    drop(store);
    assert_eq!(rig.keys.created(), 0, "no second key was made");
    let store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert!(matches!(
        run(store.get::<Notes>(&note_key(1))).unwrap(),
        Found::Present(found) if found == note(1)
    ));
}

#[test]
fn a_keychain_that_stops_answering_after_the_key_was_made_is_named() {
    covers!("LOC-016", "LOC-062");
    // The key made here, and one that another instance made first.
    for made_elsewhere in [false, true] {
        let rig = Rig::new();
        if made_elsewhere {
            rig.keys.made_before_next_create(7);
        }
        rig.keys
            .unavailable_after_next_create(KeyUnavailable::TimedOut);
        let error = rig.open().unwrap_err();
        assert_eq!(error.code(), KEY_UNAVAILABLE);
        assert_eq!(
            error.fact("cause").and_then(|value| value.as_text()),
            Some("timed_out")
        );
        assert!(rig.entries().is_empty());
        // Once it answers, the key that is there is used.
        rig.keys.set_unavailable(None);
        rig.open().unwrap();
        assert_eq!(rig.keys.created(), usize::from(!made_elsewhere));
    }
}

#[test]
fn a_device_key_said_to_exist_that_is_not_there_ends_the_opening() {
    covers!("LOC-062");
    let rig = Rig::new();
    rig.keys
        .faults()
        .fail_next(FakeKeyProtector::CREATE, key_already_exists());
    let error = rig.open().unwrap_err();
    assert_eq!(error.code(), KEY_ALREADY_EXISTS);
    assert!(rig.entries().is_empty());
    // Any other failure of the making ends it too.
    let rig = Rig::new();
    rig.keys.faults().fail_next(
        FakeKeyProtector::CREATE,
        Error::new(Category::Internal, error_code!("test.create")),
    );
    assert_eq!(rig.open().unwrap_err().code().as_str(), "test.create");
    assert!(rig.entries().is_empty());
}

#[test]
fn a_tab_that_lost_the_store_cannot_replace_the_meta_key() {
    covers!("ARC-045", "LOC-061");
    let rig = filled();
    let mut first = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let _second = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let before = rig.entries();
    assert_eq!(
        run(first.replace_meta_key()).unwrap_err().code(),
        STORE_LOST
    );
    assert_eq!(rig.entries(), before);
}

/// Has another tab change the store before each of this one's next `times` takeovers.
fn contend(rig: &Rig, times: u32) {
    for _ in 0..times {
        rig.kv.faults().fail_next(
            FakeKvStore::WRITE,
            firecraft_ports::kv::precondition_failed(),
        );
    }
}

/// The longest wait before attempt `attempt + 1`: the first span, doubled each time.
fn span(attempt: u32) -> Duration {
    TAKEOVER_FIRST_WAIT * 2_u32.pow(attempt - 1)
}

#[test]
fn opening_gives_up_after_a_bounded_number_of_takeovers() {
    covers!("ARC-045");
    let rig = filled();
    rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    let before = rig.entries();
    contend(&rig, TAKEOVER_ATTEMPTS);
    let (opened, waits) = rig.open_timed(&FAMILIES, Fencing::Epoch);
    assert_eq!(opened.unwrap_err().code(), TAKEOVER_FAILED);
    assert_eq!(rig.entries(), before);
    // A wait before each new attempt, none after the last.
    assert_eq!(waits.len(), usize::try_from(TAKEOVER_ATTEMPTS - 1).unwrap());
    // Fewer than that, and the store is taken.
    contend(&rig, TAKEOVER_ATTEMPTS - 1);
    rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
}

#[test]
fn a_takeover_that_starts_again_first_waits_a_time_drawn_for_this_tab() {
    covers!("ARC-045");
    let rig = filled();
    rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    // No other tab: no wait at all.
    let (opened, waits) = rig.open_timed(&FAMILIES, Fencing::Epoch);
    opened.unwrap();
    assert!(waits.is_empty());
    // Each wait is below its span, which doubles; all of them together stay below 1.5 s.
    let mut drawn = Vec::new();
    for seed in 1..=40_u64 {
        let tab = Rig {
            random: FakeRandom::with_seed(seed),
            ..rig.clone()
        };
        contend(&tab, TAKEOVER_ATTEMPTS);
        let (opened, waits) = tab.open_timed(&FAMILIES, Fencing::Epoch);
        assert_eq!(opened.unwrap_err().code(), TAKEOVER_FAILED);
        for (index, wait) in waits.iter().enumerate() {
            let attempt = u32::try_from(index).unwrap() + 1;
            assert!(
                *wait < span(attempt),
                "seed {seed}, wait {attempt}: {wait:?}"
            );
        }
        assert!(waits.iter().sum::<Duration>() < Duration::from_millis(1_500));
        drawn.push(waits);
    }
    // Two tabs draw their own: no two of forty sequences are the same.
    for (index, waits) in drawn.iter().enumerate() {
        assert!(!drawn[index + 1..].contains(waits), "seed {}", index + 1);
    }
    // They spread over the span: some first waits fall in its lower half, some in its upper.
    let first = TAKEOVER_FIRST_WAIT / 2;
    assert!(drawn.iter().any(|waits| waits[0] < first));
    assert!(drawn.iter().any(|waits| waits[0] >= first));
}

/// A store that lost the record of its seal count, or holds one that is no number, is refused as
/// damaged: going on could seal two records under one nonce (LOC-012).
#[test]
fn a_store_without_a_readable_seal_count_is_refused_untouched() {
    covers!("LOC-012", "LOC-064");
    let missing = filled();
    missing
        .kv
        .tamper_remove(RECORDS, OwnRecord::Count.key(1).as_bytes());
    let no_number = filled();
    no_number.plant_own(1, &OwnRecord::Count, b"many");
    for rig in [missing, no_number] {
        let before = rig.entries();
        assert_eq!(rig.open().unwrap_err().code(), META_DAMAGED);
        assert_eq!(rig.entries(), before);
    }
}

/// The refusal of a family whose `current` record is gone names that reason.
#[test]
fn a_family_without_its_current_record_says_so_when_it_is_used() {
    covers!("LOC-066");
    let rig = filled();
    rig.kv.tamper_remove(
        RECORDS,
        OwnRecord::Current("test_notes".into()).key(1).as_bytes(),
    );
    let mut store = rig.open().unwrap();
    let error = run(store.put::<Notes>(note_key(3), note(3))).unwrap_err();
    assert_eq!(error.code(), FAMILY_REFUSED);
    assert_eq!(
        error.fact("reason").and_then(|fact| fact.as_text()),
        Some("missing_pointer")
    );
}
