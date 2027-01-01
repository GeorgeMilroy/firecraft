//! Reading and writing records: store keys, associated data, records set aside.

use std::sync::Arc;

use firecraft_model::Level;
use firecraft_ports::{KeyFamily, KeyId, KeyProtector, Logger, RingBufferSink};
use firecraft_testkit::covers;

use super::{
    Events, FAMILIES, NoteV1, Notes, NotesV1, OLD_FAMILIES, Rig, Tags, note, note_key, run,
};
use crate::errors::{MIGRATION_STOPPED, RECORD_READABLE, RECORD_UNREADABLE, WRONG_RECORD_KEY};
use crate::family::Family;
use crate::layout::{RECORDS, hashed_key, ordered_key};
use crate::records::{ConnectionRecord, Connections, CredentialRecord, Credentials};
use crate::store::{Change, Fencing, Found, RecordKey, Store};

fn present<R>(found: Found<R>) -> Option<R> {
    match found {
        Found::Present(record) => Some(record),
        _ => None,
    }
}

#[test]
fn records_are_written_read_replaced_and_deleted() {
    covers!("LOC-010", "LOC-063");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    assert!(matches!(
        run(store.get::<Notes>(&note_key(1))).unwrap(),
        Found::Missing
    ));
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    run(store.put::<Notes>(note_key(2), note(2))).unwrap();
    assert_eq!(
        present(run(store.get::<Notes>(&note_key(1))).unwrap()),
        Some(note(1))
    );
    run(store.put::<Notes>(note_key(1), note(3))).unwrap();
    assert_eq!(
        present(run(store.get::<Notes>(&note_key(1))).unwrap()),
        Some(note(3))
    );
    run(store.delete::<Notes>(note_key(2))).unwrap();
    assert!(matches!(
        run(store.get::<Notes>(&note_key(2))).unwrap(),
        Found::Missing
    ));
    let listing = run(store.list::<Notes>()).unwrap();
    assert_eq!(listing.records.len(), 1);
    assert!(listing.unreadable.is_empty());
    // Every value in the store is a sealed record: nothing is in plaintext.
    for (_, value) in rig.entries() {
        assert_eq!(value[0], 1);
        assert!(!value.windows(4).any(|window| window == b"Note"));
    }
    // Opened again, the same records are there.
    drop(store);
    let store = rig.open().unwrap();
    assert_eq!(
        present(run(store.get::<Notes>(&note_key(1))).unwrap()),
        Some(note(3))
    );
}

#[test]
fn store_keys_are_the_keyed_hash_and_reveal_no_natural_key() {
    covers!("LOC-063", "LOC-013");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let natural = b"demo-project".to_vec();
    run(store.put::<Notes>(RecordKey::Natural(natural.clone()), note(1))).unwrap();
    run(store.put::<Tags>(RecordKey::Natural(natural.clone()), "x".into())).unwrap();
    let notes_hash = run(rig.keys.keyed_hash(KeyFamily::new("test_notes"), &natural)).unwrap();
    let tags_hash = run(rig.keys.keyed_hash(KeyFamily::new("test_tags"), &natural)).unwrap();
    let keys = rig.keys_text();
    assert!(keys.contains(&hashed_key("test_notes", 1, &notes_hash)));
    assert!(keys.contains(&hashed_key("test_tags", 1, &tags_hash)));
    // The same natural key in two families gives unrelated suffixes.
    assert_ne!(notes_hash, tags_hash);
    for (key, value) in rig.entries() {
        assert!(!key.windows(4).any(|window| window == b"demo"));
        assert!(!value.windows(4).any(|window| window == b"demo"));
    }
}

#[test]
fn a_family_read_in_order_takes_one_more_than_the_highest_sequence() {
    covers!("LOC-063", "LOC-072");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    for (text, number) in [("a", 1), ("b", 2), ("c", 3)] {
        assert_eq!(run(store.append::<Events>(text.into())).unwrap(), number);
    }
    assert_eq!(
        rig.keys_text()
            .into_iter()
            .filter(|key| key.starts_with("test_events/"))
            .collect::<Vec<_>>(),
        [1, 2, 3].map(|sequence| ordered_key("test_events", 1, sequence))
    );
    let listing = run(store.list::<Events>()).unwrap();
    let listed: Vec<(Option<u64>, String)> = listing
        .records
        .into_iter()
        .map(|listed| (listed.sequence, listed.record))
        .collect();
    assert_eq!(
        listed,
        [
            (Some(1), "a".into()),
            (Some(2), "b".into()),
            (Some(3), "c".into())
        ]
    );
    // The number of a deleted record is never given again (LOC-072).
    run(store.delete::<Events>(RecordKey::Sequence(3))).unwrap();
    assert_eq!(
        run(store.put::<Events>(RecordKey::Sequence(3), "again".into()))
            .unwrap_err()
            .code(),
        WRONG_RECORD_KEY
    );
    // A number the caller chose is not taken either: the store gives it (LOC-072).
    assert_eq!(
        run(store.put::<Events>(RecordKey::Sequence(4), "chosen".into()))
            .unwrap_err()
            .code(),
        WRONG_RECORD_KEY
    );
    // A record that exists keeps its number when it is written again.
    run(store.put::<Events>(RecordKey::Sequence(2), "b2".into())).unwrap();
    assert_eq!(run(store.append::<Events>("d".into())).unwrap(), 4);
    // The key must fit how the family is found.
    for (wrong, code) in [
        (RecordKey::Sequence(0), WRONG_RECORD_KEY),
        (RecordKey::Natural(b"x".to_vec()), WRONG_RECORD_KEY),
    ] {
        assert_eq!(
            run(store.put::<Events>(wrong, "x".into()))
                .unwrap_err()
                .code(),
            code
        );
    }
    assert_eq!(
        run(store.put::<Notes>(RecordKey::Sequence(1), note(1)))
            .unwrap_err()
            .code(),
        WRONG_RECORD_KEY
    );
    assert_eq!(
        run(store.append::<Notes>(note(1))).unwrap_err().code(),
        WRONG_RECORD_KEY
    );
}

/// The two stored keys of notes 1 and 2.
fn two_notes(rig: &Rig) -> (Vec<u8>, Vec<u8>) {
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    run(store.put::<Notes>(note_key(2), note(2))).unwrap();
    let keys: Vec<Vec<u8>> = rig
        .entries()
        .into_iter()
        .map(|(key, _)| key)
        .filter(|key| key.starts_with(b"test_notes/"))
        .collect();
    (keys[0].clone(), keys[1].clone())
}

#[test]
fn swapped_records_fail_authentication_and_are_set_aside() {
    covers!("LOC-011", "LOC-015");
    let rig = Rig::new();
    let (a, b) = two_notes(&rig);
    let value_a = rig.value(std::str::from_utf8(&a).unwrap()).unwrap();
    let value_b = rig.value(std::str::from_utf8(&b).unwrap()).unwrap();
    rig.kv.tamper(RECORDS, a.clone(), value_b);
    rig.kv.tamper(RECORDS, b.clone(), value_a);
    let before = rig.entries();
    let mut store = rig.open().unwrap();
    for key in [1, 2] {
        assert!(matches!(
            run(store.get::<Notes>(&note_key(key))).unwrap(),
            Found::Unreadable(_)
        ));
    }
    let listing = run(store.list::<Notes>()).unwrap();
    assert!(listing.records.is_empty());
    assert_eq!(listing.unreadable.len(), 2);
    // Neither replaced nor deleted by an ordinary change.
    for result in [
        run(store.put::<Notes>(note_key(1), note(9))),
        run(store.delete::<Notes>(note_key(2))),
    ] {
        assert_eq!(result.unwrap_err().code(), RECORD_UNREADABLE);
    }
    assert_eq!(rig.entries(), before);
    // Other records of the family are written as usual.
    run(store.put::<Notes>(note_key(3), note(3))).unwrap();
    // The user deletes them.
    for unreadable in &listing.unreadable {
        assert_eq!(unreadable.family(), "test_notes");
        run(store.delete_unreadable::<Notes>(unreadable)).unwrap();
    }
    assert!(rig.value(std::str::from_utf8(&a).unwrap()).is_none());
    assert!(run(store.list::<Notes>()).unwrap().unreadable.is_empty());
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
}

#[test]
fn a_readable_record_is_not_deleted_as_unreadable() {
    covers!("LOC-015");
    let rig = Rig::new();
    let (a, _) = two_notes(&rig);
    let value = rig.value(std::str::from_utf8(&a).unwrap()).unwrap();
    let mut altered = value.clone();
    altered[20] ^= 0x01;
    rig.kv.tamper(RECORDS, a.clone(), altered);
    let mut store = rig.open().unwrap();
    let unreadable = run(store.list::<Notes>()).unwrap().unreadable;
    assert_eq!(unreadable.len(), 1);
    // Restored before the user acts: it is readable again, and stays.
    rig.kv.tamper(RECORDS, a.clone(), value);
    assert_eq!(
        run(store.delete_unreadable::<Notes>(&unreadable[0]))
            .unwrap_err()
            .code(),
        RECORD_READABLE
    );
    assert!(rig.value(std::str::from_utf8(&a).unwrap()).is_some());
}

#[test]
fn a_record_moved_to_another_family_or_schema_version_does_not_open() {
    covers!("LOC-011");
    let rig = Rig::new();
    let (a, _) = two_notes(&rig);
    let value = rig.value(std::str::from_utf8(&a).unwrap()).unwrap();
    let suffix = &a[b"test_notes/g1/".len()..];
    // The tags family is started first, so its pointer exists and its records are read.
    run(rig
        .open()
        .unwrap()
        .put::<Tags>(RecordKey::Natural(b"other".to_vec()), "x".into()))
    .unwrap();
    // Under the same key but read as another family.
    let mut tags_key = b"test_tags/g1/".to_vec();
    tags_key.extend_from_slice(suffix);
    rig.kv.tamper(RECORDS, tags_key.clone(), value.clone());
    let store = rig.open().unwrap();
    assert_eq!(run(store.list::<Tags>()).unwrap().unreadable.len(), 1);
    // Under the same key and family, with another schema version named by the pointer: the
    // version is in the associated data, so it fails even though the key opens it.
    let data = crate::layout::associated_data("test_notes", std::str::from_utf8(&a).unwrap(), 1);
    let crate::layout::Envelope::V1 { nonce, sealed } = crate::layout::parse_envelope(&value)
    else {
        panic!("a version 1 record");
    };
    let key = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 1,
    };
    assert!(run(rig.keys.open(key, nonce, sealed, &data)).is_err());
}

#[test]
fn a_plaintext_that_is_not_valid_for_its_schema_version_is_set_aside() {
    covers!("LOC-068", "LOC-015");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let key = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 1,
    };
    let natural = b"note-2";
    let hash = run(rig.keys.keyed_hash(Notes::SPEC.key_family(), natural)).unwrap();
    let store_key = hashed_key("test_notes", 1, &hash);
    for plaintext in [
        &br#"{"title":"x","pinned":true,"extra":1}"#[..],
        br#"{"title":"x"}"#,
        b"not json",
        b"\xff\xfe",
    ] {
        rig.plant(key, "test_notes", &store_key, 2, plaintext);
        assert!(matches!(
            run(store.get::<Notes>(&RecordKey::Natural(natural.to_vec()))).unwrap(),
            Found::Unreadable(_)
        ));
    }
    // Valid JSON in any order and spacing is read.
    rig.plant(
        key,
        "test_notes",
        &store_key,
        2,
        br#" { "pinned" : false , "title" : "y" } "#,
    );
    assert_eq!(
        present(run(store.get::<Notes>(&RecordKey::Natural(natural.to_vec()))).unwrap()),
        Some(super::Note {
            title: "y".into(),
            pinned: false
        })
    );
}

/// What a test looks for where nothing of a stored record may be.
const MARKER: &str = "zq_marker_value_51d0";

/// Whether the error of serde_json for `plaintext`, read as a `T`, quotes the marker.
fn is_quoted<T: serde::de::DeserializeOwned>(plaintext: &str) -> bool {
    serde_json::from_str::<T>(plaintext)
        .err()
        .is_some_and(|error| error.to_string().contains(MARKER))
}

/// Plants each of `plaintexts` as the record `note-2` of `F`, and looks for the marker in all that
/// the store says of it: the record set aside, the listing, and the refusal to write `other` over
/// it.
fn expect_set_aside_without_its_text<F: Family>(
    rig: &Rig,
    store: &mut Store,
    plaintexts: &[String],
    other: &F::Record,
) where
    F::Record: Clone,
{
    let spec = F::SPEC;
    let generation = 1;
    let key = KeyId::Family {
        family: spec.key_family(),
        generation,
    };
    let hash = run(rig.keys.keyed_hash(spec.key_family(), b"note-2")).unwrap();
    let store_key = hashed_key(spec.id(), generation, &hash);
    for plaintext in plaintexts {
        assert!(is_quoted::<F::Record>(plaintext), "{plaintext}");
        let version = spec.schema_version();
        rig.plant(key, spec.id(), &store_key, version, plaintext.as_bytes());
        let Found::Unreadable(record) = run(store.get::<F>(&note_key(2))).unwrap() else {
            panic!("{plaintext} is not set aside");
        };
        let listed = run(store.list::<F>()).unwrap().unreadable;
        assert_eq!(listed.len(), 1);
        let error = run(store.put::<F>(note_key(2), other.clone())).unwrap_err();
        assert_eq!(error.code(), RECORD_UNREADABLE);
        let shown = format!("{} {record:?} {listed:?} {error} {error:?}", record.key());
        assert!(!shown.contains(MARKER), "{shown}");
    }
}

/// The error of serde_json quotes what it could not read: a text in place of another type, and the
/// name of an unknown member. Nothing of it is in what the store says of such a record, in an
/// error, in the log or as a record set aside (ARC-081).
#[test]
fn what_a_json_error_quotes_of_a_stored_record_is_passed_on_nowhere() {
    covers!("ARC-081", "SEC-040");
    // A family that reads its versions itself.
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let text = format!(r#""{MARKER}""#);
    let plaintexts = [
        format!(r#"{{"title":"x","pinned":{text}}}"#),
        format!(r#"{{"title":"x","pinned":true,{text}:1}}"#),
        text.clone(),
    ];
    expect_set_aside_without_its_text::<Notes>(&rig, &mut store, &plaintexts, &note(2));

    // A family that is read as the families of the product are by default.
    let rig = Rig::new();
    let mut store = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
    let title = String::from("x");
    let old = NoteV1 { title };
    run(store.put::<NotesV1>(note_key(1), old.clone())).unwrap();
    let plaintexts = [text.clone(), format!(r#"{{"title":"x",{text}:1}}"#)];
    expect_set_aside_without_its_text::<NotesV1>(&rig, &mut store, &plaintexts, &old);
    drop(store);

    // A migration stops at the last of those records and says no more, in the log either.
    let sink = Arc::new(RingBufferSink::default());
    let logger =
        Logger::new(sink.clone(), Arc::new(rig.clock.clone())).with_max_level(Level::Debug);
    let opening = Store::open_logged(rig.ports(), &FAMILIES, Fencing::Exclusive, &logger);
    let mut store = run(opening).unwrap();
    let error = run(store.migrate::<Notes>()).unwrap_err();
    assert_eq!(error.code(), MIGRATION_STOPPED);
    let logged: Vec<String> = sink.entries().iter().map(ToString::to_string).collect();
    assert!(!logged.is_empty());
    let shown = format!("{error} {error:?} {logged:?}");
    assert!(!shown.contains(MARKER), "{shown}");
    // It was that record alone: with a valid one in its place the migration goes on.
    let key = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 1,
    };
    let hash = run(rig.keys.keyed_hash(Notes::SPEC.key_family(), b"note-2")).unwrap();
    let store_key = hashed_key("test_notes", 1, &hash);
    rig.plant(key, "test_notes", &store_key, 1, br#"{"title":"x"}"#);
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(run(store.list::<Notes>()).unwrap().records.len(), 2);

    // The families of the product that read their versions themselves.
    for plaintext in [text.clone(), format!("{{{text}:1}}")] {
        assert!(is_quoted::<ConnectionRecord>(&plaintext), "{plaintext}");
        assert!(is_quoted::<CredentialRecord>(&plaintext), "{plaintext}");
        for version in [1, 2] {
            assert!(Connections::decode(version, plaintext.as_bytes()).is_none());
            assert!(Credentials::decode(version, plaintext.as_bytes()).is_none());
        }
    }
}

#[test]
fn a_family_must_be_declared_when_the_store_is_opened() {
    covers!("LOC-001");
    let rig = Rig::new();
    let mut store = rig
        .open_with(&[Tags::SPEC], crate::store::Fencing::Exclusive)
        .unwrap();
    assert_eq!(
        run(store.put::<Notes>(note_key(1), note(1)))
            .unwrap_err()
            .code(),
        crate::errors::FAMILY_UNKNOWN
    );
    // Two declarations of one family are refused.
    assert!(
        rig.open_with(&[Tags::SPEC, Tags::SPEC], crate::store::Fencing::Exclusive)
            .is_err()
    );
}

#[test]
fn errors_and_debug_forms_show_no_natural_key_or_plaintext() {
    covers!("SEC-040");
    let natural = RecordKey::Natural(b"demo-project".to_vec());
    assert_eq!(format!("{natural:?}"), "Natural(<12 bytes>)");
    let rig = Rig::new();
    let (a, _) = two_notes(&rig);
    let mut value = rig.value(std::str::from_utf8(&a).unwrap()).unwrap();
    value[20] ^= 1;
    rig.kv.tamper(RECORDS, a, value);
    let mut store = rig.open().unwrap();
    // The altered record is whichever of the two sorts first by its hashed key, so one of the
    // two writes is refused.
    let error = [1, 2]
        .into_iter()
        .find_map(|n| run(store.put::<Notes>(note_key(n), note(n))).err())
        .unwrap();
    assert_eq!(error.code(), RECORD_UNREADABLE);
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("note-"));
    assert!(!shown.contains("Note "));
    let unreadable = run(store.list::<Notes>()).unwrap().unreadable;
    let shown = format!("{:?}", unreadable);
    assert!(!shown.contains("note-"));
}

#[test]
fn a_batch_changes_several_records_together() {
    covers!("LOC-030", "LOC-012");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let before = rig.kv.committed();
    run(store.write::<Notes>(vec![
        Change::Put(note_key(2), note(2)),
        Change::Put(note_key(3), note(3)),
        Change::Delete(note_key(1)),
    ]))
    .unwrap();
    assert_eq!(rig.kv.committed(), before + 1);
    let listing = run(store.list::<Notes>()).unwrap();
    assert_eq!(listing.records.len(), 2);
}

#[test]
fn a_missing_key_is_never_made_again_while_its_records_exist() {
    covers!("LOC-062", "LOC-067");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let key = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 1,
    };
    // The browser lost the key while its records exist.
    run(rig.keys.forget(key, None)).unwrap();
    let before = rig.entries();
    assert!(run(store.put::<Notes>(note_key(2), note(2))).is_err());
    assert!(run(store.put::<Notes>(note_key(1), note(3))).is_err());
    assert!(!rig.keys.prepared().contains(&key));
    assert_eq!(rig.entries(), before);
}

#[test]
fn an_adapter_that_returns_a_seal_of_the_wrong_length_is_refused() {
    covers!("LOC-060");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    rig.keys.set_short_seals(true);
    let before = rig.entries();
    assert_eq!(
        run(store.put::<Notes>(note_key(1), note(1)))
            .unwrap_err()
            .code(),
        crate::errors::ADAPTER_CONTRACT
    );
    assert_eq!(rig.entries(), before);
}

/// A record is replaced on the strength of a reading only while that reading still holds: the
/// refresh token of a renewal never overwrites what was stored meanwhile (CON-135).
#[test]
fn a_record_is_replaced_only_while_it_is_the_one_read() {
    covers!("CON-135", "ARC-024");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let read = |store: &crate::store::Store, n| run(store.get_witnessed::<Notes>(&note_key(n)));
    // Nothing of the family, then nothing at the key, gives no witness.
    assert!(read(&store, 1).unwrap().is_none());
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    assert!(read(&store, 2).unwrap().is_none());

    let (found, witness) = read(&store, 1).unwrap().unwrap();
    assert_eq!(found, note(1));
    assert_eq!(
        format!("{witness:?}"),
        r#"Witness { family: "test_notes", .. }"#
    );
    run(store.put_if_unchanged::<Notes>(note_key(1), &witness, note(2))).unwrap();
    // The same witness again, a witness for another key and one for another family.
    let before = rig.entries();
    for result in [
        run(store.put_if_unchanged::<Notes>(note_key(1), &witness, note(3))),
        run(store.put_if_unchanged::<Notes>(note_key(2), &witness, note(3))),
        run(store.put_if_unchanged::<Tags>(note_key(1), &witness, String::from("tag"))),
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.code(), crate::errors::RECORD_CHANGED);
        assert_eq!(error.category(), firecraft_model::Category::Conflict);
    }
    assert_eq!(
        present(run(store.get::<Notes>(&note_key(1))).unwrap()),
        Some(note(2))
    );
    assert_eq!(rig.entries().len(), before.len());

    // A record that cannot be read is no reading to go by (LOC-015).
    let key = rig
        .keys_text()
        .into_iter()
        .find(|key| key.starts_with("test_notes/"))
        .unwrap();
    rig.kv.tamper(RECORDS, key.into_bytes(), vec![1; 64]);
    assert!(read(&store, 1).unwrap().is_none());
}

/// A store fenced by its epoch has its one precondition taken already, so the conditional write
/// is refused rather than made without its condition.
#[test]
fn a_conditional_write_is_refused_where_the_epoch_is_the_condition() {
    covers!("ARC-024", "ARC-045");
    let rig = Rig::new();
    let mut store = rig
        .open_with(&super::FAMILIES, crate::store::Fencing::Epoch)
        .unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let (_, witness) = run(store.get_witnessed::<Notes>(&note_key(1)))
        .unwrap()
        .unwrap();
    let before = rig.entries();
    let error = run(store.put_if_unchanged::<Notes>(note_key(1), &witness, note(2))).unwrap_err();
    assert_eq!(error.code(), crate::errors::CONDITION_UNFENCED);
    assert_eq!(rig.entries(), before);
}

/// Only a record of the family named is deleted as unreadable, and one that is gone already is
/// no failure.
#[test]
fn an_unreadable_record_is_deleted_through_its_own_family_only() {
    covers!("LOC-015");
    let rig = Rig::new();
    let (key, _) = two_notes(&rig);
    rig.kv.tamper(RECORDS, key.clone(), vec![1; 64]);
    let mut store = rig.open().unwrap();
    run(store.put::<Tags>(note_key(1), String::from("tag"))).unwrap();
    let [unreadable] = run(store.list::<Notes>())
        .unwrap()
        .unreadable
        .try_into()
        .unwrap();
    assert_eq!(unreadable.key().as_bytes(), key);
    let before = rig.entries();
    assert_eq!(
        run(store.delete_unreadable::<Tags>(&unreadable))
            .unwrap_err()
            .code(),
        crate::errors::WRONG_RECORD_KEY
    );
    assert_eq!(rig.entries(), before);
    run(store.delete_unreadable::<Notes>(&unreadable)).unwrap();
    assert_eq!(rig.entries().len(), before.len() - 1);
    run(store.delete_unreadable::<Notes>(&unreadable)).unwrap();
}

/// The debug form of an open store, which a failed assertion prints, holds counts and the
/// families' own names.
#[test]
fn the_debug_form_of_a_store_shows_its_counts_and_none_of_its_keys() {
    covers!("SEC-040");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    let shown = format!("{store:?} {:?}", RecordKey::Sequence(7));
    assert!(
        shown.starts_with("Store { format: 2, meta: 1, meta_reserved: "),
        "{shown}"
    );
    assert!(shown.contains("\"test_notes\""));
    assert!(shown.ends_with("Sequence(7)"));
    assert!(
        !shown.contains("note-") && !shown.contains("Note "),
        "{shown}"
    );
}
