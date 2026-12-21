//! Migrations and rewrites through a new generation (LOC-021, LOC-066), with the pre-migration
//! copy (LOC-022), from a stored fixture written at version 1 of the test-only family.

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeKvStore;
use firecraft_ports::{KeyId, KvStore};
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
    plant_fixture(&rig);
    rig
}

/// The fixture as an M2 build leaves it once it has opened it without migrating the notes, as
/// a build that knows version 1 of them only does: of format 2 (LOC-072), with no copy left.
pub(super) fn upgraded(rig: Rig) -> Rig {
    drop(rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap());
    rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
    rig
}

/// Stores the fixture's entries in `rig`'s store, which must be on device 1.
pub(super) fn plant_fixture(rig: &Rig) {
    let entries: Vec<(String, String)> = serde_json::from_str(FIXTURE).unwrap();
    for (key, value) in entries {
        rig.kv.tamper(RECORDS, hex(&key), hex(&value));
    }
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

#[test]
fn a_build_that_refuses_the_family_keeps_the_copy_of_an_unfinished_migration() {
    covers!("LOC-022", "LOC-023");
    for known in [&OLD_FAMILIES[..], &[Tags::SPEC][..]] {
        // A store written by the version 1 build, whose migration by the version 2 build
        // stops after `next` and the first records.
        let rig = Rig::new();
        let mut old = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
        let changes = (0..70)
            .map(|n| {
                crate::store::Change::Put(
                    note_key(n),
                    NoteV1 {
                        title: n.to_string(),
                    },
                )
            })
            .collect();
        run(old.write::<NotesV1>(changes)).unwrap();
        drop(old);
        let mut new = rig.open().unwrap();
        rig.kv.cut_after(2);
        assert!(run(new.migrate::<Notes>()).is_err());
        drop(new);
        rig.kv.restore();
        let copy = rig.kv.backup_entries(RECORDS);
        assert!(copy.is_some());
        // The version 1 build refuses the family for its newer `next`; a build without the
        // family refuses it as unknown. Neither can tell the migration is unfinished.
        let store = rig.open_with(known, Fencing::Exclusive).unwrap();
        assert!(matches!(
            store.status("test_notes"),
            FamilyStatus::Refused(_)
        ));
        assert_eq!(rig.kv.backup_entries(RECORDS), copy);
    }
}

#[test]
fn a_tab_that_lost_the_store_leaves_the_copy() {
    covers!("LOC-022", "ARC-045");
    let rig = fixture();
    let mut store = rig.open_with(&super::FAMILIES, Fencing::Epoch).unwrap();
    run(store.migrate::<Notes>()).unwrap();
    drop(store);
    let copy = rig.kv.backup_entries(RECORDS);
    assert!(copy.is_some());
    // Another tab takes the store over while this one decides about the copy.
    rig.kv.interject_at(
        FakeKvStore::HAS_BACKUP,
        RECORDS,
        b"_meta/g1/epoch".to_vec(),
        rig.seal_own(1, &OwnRecord::Epoch, &9_u64.to_be_bytes()),
    );
    rig.open_with(&super::FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), copy);
    // The tab that holds the store removes it.
    rig.open_with(&super::FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
}

#[test]
fn the_copy_is_kept_while_a_rewrite_is_unfinished() {
    covers!("LOC-022", "LOC-021");
    let rig = fixture();
    let original = rig.entries();
    let mut store = rig.open().unwrap();
    run(store.migrate::<Notes>()).unwrap();
    // Before the migrated store is opened again, a rewrite of another family stops after
    // writing its `next`.
    rig.kv.cut_after(1);
    assert!(run(store.rewrite::<Tags>()).is_err());
    rig.kv.restore();
    drop(store);
    let mut store = rig.open().unwrap();
    assert_eq!(
        store.status("test_tags"),
        FamilyStatus::Ready {
            generation: 1,
            interrupted: true
        }
    );
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original));
    run(store.migrate::<Tags>()).unwrap();
    drop(store);
    rig.open().unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
}

#[test]
fn a_restarted_migration_drops_what_the_earlier_attempt_wrote() {
    covers!("LOC-012", "LOC-021", "LOC-015");
    let rig = Rig::new();
    let mut old = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
    let changes = (0..70)
        .map(|n| {
            crate::store::Change::Put(
                note_key(n),
                NoteV1 {
                    title: n.to_string(),
                },
            )
        })
        .collect();
    run(old.write::<NotesV1>(changes)).unwrap();
    drop(old);
    // The first attempt copies the first records, then the process ends.
    let mut store = rig.open().unwrap();
    rig.kv.cut_after(2);
    assert!(run(store.migrate::<Notes>()).is_err());
    rig.kv.restore();
    drop(store);
    // One of the records it copied then fails authentication, and the user deletes it.
    let (key, mut value) = rig
        .entries()
        .into_iter()
        .find(|(key, _)| key.starts_with(b"test_notes/g1/"))
        .unwrap();
    value[20] ^= 1;
    rig.kv.tamper(RECORDS, key, value);
    let mut store = rig.open().unwrap();
    assert_eq!(
        run(store.migrate::<Notes>()).unwrap_err().code(),
        MIGRATION_STOPPED
    );
    let unreadable = run(store.unreadable::<Notes>()).unwrap();
    assert_eq!(unreadable.len(), 1);
    run(store.delete_unreadable::<Notes>(&unreadable[0])).unwrap();
    run(store.migrate::<Notes>()).unwrap();
    // The deleted record does not come back from the earlier attempt's copy.
    assert_eq!(notes(&store).len(), 69);
    assert_eq!(
        rig.keys_text()
            .iter()
            .filter(|key| key.starts_with("test_notes/g2/"))
            .count(),
        69
    );
}

#[test]
fn a_write_waits_for_an_interrupted_rewrite_to_finish() {
    covers!("LOC-021");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    for n in 0..100 {
        run(store.put::<Notes>(note_key(n), super::note(n))).unwrap();
    }
    rig.kv.cut_after(2);
    assert!(run(store.rewrite::<Notes>()).is_err());
    rig.kv.restore();
    drop(store);
    let mut store = rig.open().unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Ready {
            generation: 1,
            interrupted: true
        }
    );
    // The records of the generation `next` names are kept at start (LOC-066).
    let g2 = |rig: &Rig| {
        rig.keys_text()
            .iter()
            .filter(|key| key.starts_with("test_notes/g2/"))
            .count()
    };
    assert_eq!(g2(&rig), 64);
    run(store.put::<Notes>(note_key(100), super::note(100))).unwrap();
    // The rewrite was finished first, and the record written into the new generation.
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Ready {
            generation: 2,
            interrupted: false
        }
    );
    assert_eq!(g2(&rig), 101);
    assert!(
        !rig.keys_text()
            .iter()
            .any(|key| key.starts_with("test_notes/g1/"))
    );
}

#[test]
fn the_generation_a_next_record_names_is_kept_at_start() {
    covers!("LOC-066", "LOC-067");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    for n in 0..100 {
        run(store.put::<Notes>(note_key(n), super::note(n))).unwrap();
    }
    rig.kv.cut_after(2);
    assert!(run(store.rewrite::<Notes>()).is_err());
    rig.kv.restore();
    drop(store);
    let before = rig.entries();
    let store = rig.open().unwrap();
    assert_eq!(
        store.next("test_notes").map(|next| next.generation),
        Some(2)
    );
    assert_eq!(rig.entries(), before);
    assert!(rig.keys.prepared().contains(&KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 2,
    }));
}

#[test]
fn the_old_key_is_dropped_only_after_its_records_are_gone() {
    covers!("LOC-067");
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    let changes = (0..100)
        .map(|n| crate::store::Change::Put(note_key(n), super::note(n)))
        .collect();
    run(store.write::<Notes>(changes)).unwrap();
    // `next`, two batches of records and the switch commit; the deletion of the old
    // generation does not.
    rig.kv.cut_after(4);
    assert!(run(store.rewrite::<Notes>()).is_err());
    rig.kv.restore();
    drop(store);
    let g1 = KeyId::Family {
        family: Notes::SPEC.key_family(),
        generation: 1,
    };
    assert_eq!(
        rig.pointer(1, &OwnRecord::Current("test_notes".into()))
            .map(|pointer| pointer.generation),
        Some(2)
    );
    assert!(
        rig.keys_text()
            .iter()
            .any(|key| key.starts_with("test_notes/g1/"))
    );
    assert!(rig.keys.prepared().contains(&g1));
    // The next start deletes the records, then the key.
    rig.open().unwrap();
    assert!(
        !rig.keys_text()
            .iter()
            .any(|key| key.starts_with("test_notes/g1/"))
    );
    assert!(!rig.keys.prepared().contains(&g1));
}

#[test]
fn a_build_that_refuses_a_migrated_family_keeps_the_copy() {
    covers!("LOC-022", "LOC-023");
    let rig = fixture();
    let mut store = rig.open().unwrap();
    run(store.migrate::<Notes>()).unwrap();
    drop(store);
    let copy = rig.kv.backup_entries(RECORDS);
    assert!(copy.is_some());
    // The version 1 build opens the migrated store before the version 2 build did: it refuses
    // the family, so the migrated store has not yet been opened successfully.
    let store = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::Refused(crate::store::Refusal::NewerSchema { found: 2 })
    );
    assert!(store.next("test_notes").is_none());
    assert_eq!(rig.kv.backup_entries(RECORDS), copy);
}

/// A copy left by a migration that finished (its removal at the next start failed or never ran)
/// is stale: the next migration removes it and keeps the state just before itself (LOC-022).
#[test]
fn a_stale_copy_is_replaced_by_the_state_just_before_the_migration() {
    covers!("LOC-022");
    // Of format 2, so that the first write below is no change of format, which would make the
    // copy itself (LOC-072).
    let rig = upgraded(fixture());
    // A copy of an earlier state, whose migration finished: no family has a `next` record.
    run(rig.kv.make_backup(None)).unwrap();
    let stale = rig.kv.backup_entries(RECORDS);
    let mut store = rig.open().unwrap();
    assert_eq!(
        rig.kv.backup_entries(RECORDS),
        stale,
        "kept while notes need migrating"
    );
    // Writes since that copy.
    run(store.put::<Tags>(RecordKey::Natural(b"u".to_vec()), String::from("later"))).unwrap();
    let before = rig.entries();
    assert_ne!(Some(before.clone()), stale);
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(before));
}

/// A stale copy that cannot be removed stops the migration before anything of it is written.
#[test]
fn a_stale_copy_that_cannot_be_removed_stops_the_migration() {
    covers!("LOC-022");
    let rig = upgraded(fixture());
    run(rig.kv.make_backup(None)).unwrap();
    let stale = rig.kv.backup_entries(RECORDS);
    let mut store = rig.open().unwrap();
    run(store.put::<Tags>(RecordKey::Natural(b"u".to_vec()), String::from("later"))).unwrap();
    let before = rig.entries();
    rig.kv.faults().fail_next(
        FakeKvStore::REMOVE_BACKUP,
        Error::new(Category::Internal, error_code!("test.locked")),
    );
    let error = run(store.migrate::<Notes>()).unwrap_err();
    assert_eq!(error.code().as_str(), "test.locked");
    assert_eq!(rig.entries(), before, "nothing of the migration is written");
    assert_eq!(rig.kv.backup_entries(RECORDS), stale);
    assert_eq!(
        store.status("test_notes"),
        FamilyStatus::NeedsMigration { from: 1, to: 2 }
    );
}

/// The copy of a migration that never finished (a family has a `next` record) is the one worth
/// keeping: resuming the migration keeps it, even after writes to other families.
#[test]
fn the_copy_of_an_unfinished_migration_is_kept_when_it_resumes() {
    covers!("LOC-022");
    let rig = fixture();
    let original = rig.entries();
    let mut store = rig.open().unwrap();
    rig.kv.cut_after(2);
    assert!(run(store.migrate::<Notes>()).is_err());
    rig.kv.restore();
    let mut store = rig.open().unwrap();
    run(store.put::<Tags>(RecordKey::Natural(b"u".to_vec()), String::from("later"))).unwrap();
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original));
}

/// A copy this instance made for a migration that finished is kept for the next one in the same
/// run: the migrated store has not been opened since (LOC-022).
#[test]
fn a_copy_made_in_this_run_is_kept_for_the_next_migration() {
    covers!("LOC-022");
    let rig = fixture();
    let original = rig.entries();
    let mut store = rig.open().unwrap();
    run(store.migrate::<Notes>()).unwrap();
    assert_eq!(store.next("test_notes"), None, "the migration finished");
    run(store.put::<Tags>(RecordKey::Natural(b"u".to_vec()), String::from("later"))).unwrap();
    run(store.drop_stale_backup()).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original));
}
