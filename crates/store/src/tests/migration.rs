//! Migrations and rewrites through a new generation (LOC-021, LOC-066), with the pre-migration
//! copy (LOC-022), from a stored fixture written at version 1 of the test-only family.

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::KeyId;
use firecraft_ports::fakes::FakeKvStore;
use firecraft_testkit::covers;

use super::{Note, NoteV1, Notes, NotesV1, OLD_FAMILIES, Rig, Tags, note_key, run};
use crate::errors::{FAMILY_NEEDS_MIGRATION, MIGRATION_STOPPED};
use crate::family::Family;
use crate::layout::{OwnRecord, Pointer, RECORDS};
use crate::store::{FamilyStatus, Fencing, Found, RecordKey, Store};

/// A store written by a build that knew version 1 of the notes only: three notes and a tag,
/// sealed by the fake protector of device key 1 (see `print_the_version_1_fixture`).
const FIXTURE: &str = include_str!("../../tests/fixtures/notes-v1.json");

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The fixture, on the device that wrote it.
fn fixture() -> Rig {
    let rig = Rig::new().on_device(1);
    let entries: Vec<(String, String)> = serde_json::from_str(FIXTURE).unwrap();
    for (key, value) in entries {
        rig.kv.tamper(RECORDS, hex(&key), hex(&value));
    }
    rig
}

fn migrated_notes() -> Vec<Note> {
    (1..=3)
        .map(|n| Note {
            title: format!("Note {n}"),
            pinned: false,
        })
        .collect()
}

fn notes(store: &Store) -> Vec<Note> {
    let mut titles: Vec<Note> = run(store.list::<Notes>())
        .unwrap()
        .records
        .into_iter()
        .map(|listed| listed.record)
        .collect();
    titles.sort_by(|a, b| a.title.cmp(&b.title));
    titles
}

#[test]
#[ignore = "prints the stored fixture of LOC-021; run by hand only to write the fixture of a newly released version"]
fn print_the_version_1_fixture() {
    covers!("LOC-021");
    let rig = Rig::new().on_device(1);
    let mut store = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
    for n in 1..=3 {
        let note = NoteV1 {
            title: format!("Note {n}"),
        };
        run(store.put::<NotesV1>(note_key(n), note)).unwrap();
    }
    run(store.put::<Tags>(RecordKey::Natural(b"t".to_vec()), "tag".into())).unwrap();
    let entries: Vec<(String, String)> = rig
        .entries()
        .iter()
        .map(|(key, value)| (to_hex(key), to_hex(value)))
        .collect();
    println!("{}", serde_json::to_string_pretty(&entries).unwrap());
}

#[test]
fn the_version_1_fixture_migrates_to_version_2() {
    covers!("LOC-021", "LOC-066");
    let rig = fixture();
    let mut store = rig.open().unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::NeedsMigration { from: 1, to: 2 }
    );
    // Not used until migrated.
    assert_eq!(
        run(store.get::<Notes>(&note_key(1))).err().unwrap().code(),
        FAMILY_NEEDS_MIGRATION
    );
    assert!(run(store.put::<Notes>(note_key(4), migrated_notes()[0].clone())).is_err());
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Ready {
            generation: 2,
            interrupted: false
        }
    );
    assert_eq!(notes(&store), migrated_notes());
    assert_eq!(
        rig.pointer(1, &OwnRecord::Current("test_notes".into())),
        Some(Pointer {
            generation: 2,
            schema_version: 2,
            count: 4096
        })
    );
    assert!(rig.value("_meta/g1/next/test_notes").is_none());
    let keys = rig.keys_text();
    assert!(!keys.iter().any(|key| key.starts_with("test_notes/g1/")));
    assert_eq!(
        keys.iter()
            .filter(|key| key.starts_with("test_notes/g2/"))
            .count(),
        3
    );
    // Every record keeps its suffix across generations (LOC-063).
    let fixture_suffixes: Vec<String> = serde_json::from_str::<Vec<(String, String)>>(FIXTURE)
        .unwrap()
        .into_iter()
        .filter_map(|(key, _)| {
            String::from_utf8(hex(&key))
                .unwrap()
                .strip_prefix("test_notes/g1/")
                .map(str::to_owned)
        })
        .collect();
    for suffix in fixture_suffixes {
        assert!(keys.contains(&format!("test_notes/g2/{suffix}")));
    }
    // The other family is not touched, and migrating again does nothing.
    assert!(matches!(
        run(store.get::<Tags>(&RecordKey::Natural(b"t".to_vec()))).unwrap(),
        Found::Present(tag) if tag == "tag"
    ));
    let before = rig.entries();
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(rig.entries(), before);
}

/// How many batches a migration of the fixture commits, uninterrupted.
fn migration_batches() -> usize {
    let rig = fixture();
    let mut store = rig.open().unwrap();
    let before = rig.kv.committed();
    run(store.migrate::<Notes>()).unwrap();
    rig.kv.committed() - before
}

#[test]
fn an_interrupted_migration_leaves_the_old_generation_live_and_starts_again() {
    covers!("LOC-021", "LOC-012", "ARC-024");
    let batches = migration_batches();
    assert!(
        batches >= 4,
        "next, the records, the switch and the deletion"
    );
    for cut in 0..batches {
        let rig = fixture();
        let mut store = rig.open().unwrap();
        rig.kv.cut_after(cut);
        assert!(run(store.migrate::<Notes>()).is_err(), "cut after {cut}");
        drop(store);
        rig.kv.restore();
        // The store opens, and either the old generation is live and intact, or the new one
        // is switched in.
        let mut store = rig.open().unwrap();
        match store.status("test_notes") {
            FamilyStatus::NeedsMigration { from: 1, to: 2 } => {
                let next = store.next("test_notes");
                assert!(
                    next.is_none_or(|next| next.generation == 2),
                    "cut after {cut}"
                );
                // Started again under the same generation number, with its count continued
                // from the value reserved in `next`.
                run(store.migrate::<Notes>()).unwrap();
                let current = store.current("test_notes").unwrap();
                assert_eq!(current.generation, 2, "cut after {cut}");
                if let Some(next) = next {
                    assert!(current.count > next.count, "cut after {cut}");
                }
            }
            FamilyStatus::Ready { generation: 2, .. } => {}
            other => panic!("cut after {cut}: {other:?}"),
        }
        assert_eq!(notes(&store), migrated_notes(), "cut after {cut}");
        assert!(
            !rig.keys_text()
                .iter()
                .any(|key| key.starts_with("test_notes/g1/"))
        );
    }
}

#[test]
fn a_migration_stops_at_an_unreadable_record_and_continues_once_it_is_deleted() {
    covers!("LOC-021", "LOC-015");
    let rig = fixture();
    let (key, mut value) = rig
        .entries()
        .into_iter()
        .find(|(key, _)| key.starts_with(b"test_notes/g1/"))
        .unwrap();
    value[20] ^= 1;
    rig.kv.tamper(RECORDS, key.clone(), value.clone());
    let mut store = rig.open().unwrap();
    assert_eq!(
        run(store.migrate::<Notes>()).unwrap_err().code(),
        MIGRATION_STOPPED
    );
    // The old generation stays live, with the record set aside in it.
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::NeedsMigration { from: 1, to: 2 }
    );
    assert_eq!(rig.value(std::str::from_utf8(&key).unwrap()), Some(value));
    let unreadable = run(store.unreadable::<Notes>()).unwrap();
    assert_eq!(unreadable.len(), 1);
    run(store.delete_unreadable::<Notes>(&unreadable[0])).unwrap();
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(notes(&store).len(), 2);
}

#[test]
fn a_copy_of_the_store_is_kept_until_the_migrated_store_has_opened() {
    covers!("LOC-022");
    let rig = fixture();
    let original = rig.entries();
    let mut store = rig.open().unwrap();
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original.clone()));
    drop(store);
    rig.open().unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None);

    // An interrupted migration keeps the copy at the next start.
    let rig = fixture();
    let mut store = rig.open().unwrap();
    rig.kv.cut_after(2);
    assert!(run(store.migrate::<Notes>()).is_err());
    rig.kv.restore();
    let mut store = rig.open().unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original.clone()));
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original));

    // Without a copy, the migration does not start.
    let rig = fixture();
    let before = rig.entries();
    let mut store = rig.open().unwrap();
    rig.kv.faults().fail_next(
        FakeKvStore::MAKE_BACKUP,
        Error::new(Category::Internal, error_code!("test.disk_full")),
    );
    assert!(run(store.migrate::<Notes>()).is_err());
    assert_eq!(rig.entries(), before);
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
}

#[test]
fn a_rewrite_moves_every_record_under_a_new_key() {
    covers!("LOC-012", "LOC-066", "LOC-067");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    for n in 0..100 {
        run(store.put::<Notes>(note_key(n), super::note(n))).unwrap();
    }
    run(store.rewrite::<Notes>()).unwrap();
    let current = store.current("test_notes").unwrap();
    assert_eq!((current.generation, current.schema_version), (2, 2));
    let g1 = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 1,
    };
    let g2 = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 2,
    };
    assert_eq!(rig.keys.seals_under(g2), 100);
    assert!(!rig.keys.prepared().contains(&g1));
    assert!(rig.keys.prepared().contains(&g2));
    for n in 0..100 {
        assert!(matches!(
            run(store.get::<Notes>(&note_key(n))).unwrap(),
            Found::Present(found) if found == super::note(n)
        ));
    }
    // No pre-migration copy for a rewrite: nothing changes schema.
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
}
