//! The property tests of the layout and the store (Verify code P).

use firecraft_ports::{KeyFamily, KeyId, KeyProtector};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use super::{Note, NoteV1, Notes, NotesV1, OLD_FAMILIES, Rig, note_key, run};
use crate::family::Family;
use crate::layout::{
    Envelope, OwnRecord, StoreKey, associated_data, envelope, hashed_key, ordered_key,
    parse_envelope, parse_key,
};
use crate::store::{Change, FamilyStatus, Fencing, Store};

fn family_id() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,8}"
}

/// Where a record is placed: everything its key and associated data bind.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Placement {
    family: &'static str,
    generation: u32,
    schema_version: u32,
    suffix: [u8; 32],
}

fn placement() -> impl Strategy<Value = Placement> {
    (
        prop::sample::select(vec!["a", "ab", "settings", "connections", "credentials"]),
        1_u32..4,
        1_u32..4,
        prop::array::uniform32(0_u8..3),
    )
        .prop_map(|(family, generation, schema_version, suffix)| Placement {
            family,
            generation,
            schema_version,
            suffix,
        })
}

impl Placement {
    fn key(&self) -> KeyId {
        KeyId::Family {
            family: KeyFamily::new(self.family),
            generation: self.generation,
        }
    }

    fn store_key(&self) -> String {
        hashed_key(self.family, self.generation, &self.suffix)
    }

    fn data(&self) -> Vec<u8> {
        associated_data(self.family, &self.store_key(), self.schema_version)
    }
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn associated_data_tells_every_input_apart(
        a in (family_id(), hostile_text(12), any::<u32>()),
        b in (family_id(), hostile_text(12), any::<u32>()),
    ) {
        covers!(P: "LOC-060", "LOC-011", "QA-061");
        let same_data = associated_data(&a.0, &a.1, a.2) == associated_data(&b.0, &b.1, b.2);
        prop_assert_eq!(same_data, a == b);
    }

    #[test]
    fn a_record_is_read_as_version_1_only_with_its_first_byte_and_full_length(
        record in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        covers!(P: "LOC-060");
        let is_v1 = matches!(parse_envelope(&record), Envelope::V1 { .. });
        prop_assert_eq!(is_v1, record.first() == Some(&1) && record.len() >= 29);
        if let Envelope::V1 { nonce, sealed } = parse_envelope(&record) {
            prop_assert_eq!(envelope(&nonce, sealed), record);
        }
    }

    #[test]
    fn store_keys_parse_back_and_sort_in_numeric_order(
        family in family_id(),
        generation in 1_u32..,
        hash in prop::array::uniform32(any::<u8>()),
        a in 1_u64..,
        b in 1_u64..,
    ) {
        covers!(P: "LOC-063", "QA-061");
        let key = hashed_key(&family, generation, &hash);
        let parsed = parse_key(key.as_bytes());
        let is_family = matches!(
            parsed,
            StoreKey::Family { family: found, generation: g, suffix }
                if found == family && g == generation && suffix.len() == 64
        );
        prop_assert!(is_family);
        let (key_a, key_b) = (ordered_key(&family, generation, a), ordered_key(&family, generation, b));
        prop_assert_eq!(key_a.cmp(&key_b), a.cmp(&b));
    }

    #[test]
    fn every_key_has_a_label_of_its_own(
        a in (prop::sample::select(vec!["a", "a1", "ab", "settings"]), 1_u32.., any::<bool>()),
        b in (prop::sample::select(vec!["a", "a1", "ab", "settings"]), 1_u32.., any::<bool>()),
    ) {
        covers!(P: "LOC-019");
        let key = |(family, generation, meta): &(&'static str, u32, bool)| {
            if *meta {
                KeyId::Meta { generation: *generation }
            } else {
                KeyId::Family { family: KeyFamily::new(family), generation: *generation }
            }
        };
        let (key_a, key_b) = (key(&a), key(&b));
        prop_assert_eq!(key_a.label() == key_b.label(), key_a == key_b);
    }
}

proptest! {
    #![proptest_config(config(128))]

    #[test]
    fn a_record_moved_or_altered_never_opens(
        from in placement(),
        to in placement(),
        flip in any::<prop::sample::Index>(),
        plaintext in prop::collection::vec(any::<u8>(), 0..40),
    ) {
        covers!(P: "LOC-060", "LOC-011", "QA-061");
        let keys = firecraft_ports::fakes::FakeKeyProtector::with_device_key(3).deriving();
        let nonce = [9_u8; 12];
        let sealed = run(keys.seal(from.key(), nonce, &plaintext, &from.data())).unwrap();
        let stored = envelope(&nonce, &sealed);
        let open = |place: &Placement, stored: &[u8]| match parse_envelope(stored) {
            Envelope::V1 { nonce, sealed } => run(keys.open(place.key(), nonce, sealed, &place.data())).is_ok(),
            _ => false,
        };
        prop_assert!(open(&from, &stored));
        // Moved to another key, family, generation or schema version.
        prop_assert_eq!(open(&to, &stored), to == from);
        // Any byte changed.
        let mut altered = stored.clone();
        let at = flip.index(altered.len());
        altered[at] ^= 0x80;
        prop_assert!(!open(&from, &altered));
    }

    #[test]
    fn a_record_s_plaintext_is_its_json_and_nothing_else(
        title in hostile_text(30),
        pinned in any::<bool>(),
        extra in "[a-z]{1,6}",
    ) {
        covers!(P: "LOC-068");
        let note = Note { title: title.clone(), pinned };
        let plaintext = Notes::encode(&note).unwrap();
        prop_assert!(std::str::from_utf8(&plaintext).is_ok());
        prop_assert_eq!(Notes::decode(2, &plaintext), Some(note));
        prop_assert_eq!(Notes::decode(3, &plaintext), None);
        let mut value: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
        value.as_object_mut().unwrap().insert(extra, serde_json::Value::Null);
        prop_assert_eq!(Notes::decode(2, &serde_json::to_vec(&value).unwrap()), None);
        // Version 1 had no `pinned`, so a version 2 record is not a valid version 1 record.
        prop_assert_eq!(Notes::decode(1, &plaintext), None);
        let old = serde_json::to_vec(&NoteV1 { title: title.clone() }).unwrap();
        prop_assert_eq!(Notes::decode(1, &old), Some(Note { title, pinned: false }));
    }
}

/// One step of the history a count property drives.
#[derive(Clone, Debug)]
enum Step {
    Put(u32),
    Delete(u32),
    Reopen,
    Rewrite,
    ReplaceMeta,
    /// Another instance opens the store and writes: on the web it takes the store from this
    /// one, which then writes nothing more (ARC-045).
    OtherTab,
    /// This instance writes and its batches land only after another instance has read the
    /// store, just before that one's first batch; then the other one opens it.
    Race(u32),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => (1_u32..2500).prop_map(Step::Put),
        1 => (1_u32..50).prop_map(Step::Delete),
        2 => Just(Step::Reopen),
        1 => Just(Step::Rewrite),
        1 => Just(Step::ReplaceMeta),
        1 => Just(Step::OtherTab),
        1 => (1_u32..5000).prop_map(Step::Race),
    ]
}

/// The meta generation the store holds, read from its keys.
fn live_meta(rig: &Rig) -> u32 {
    rig.keys_text()
        .iter()
        .find_map(|key| match parse_key(key.as_bytes()) {
            StoreKey::Own { meta, .. } => Some(meta),
            _ => None,
        })
        .unwrap()
}

/// Every count the store keeps, as stored: (key, count). The notes family's `current` and
/// `next` and the live meta generation's `count`.
fn stored_counts(rig: &Rig) -> Vec<(KeyId, u64)> {
    let meta = live_meta(rig);
    let mut counts = vec![(
        KeyId::Meta { generation: meta },
        rig.stored_count(meta, &OwnRecord::Count).unwrap(),
    )];
    for record in [
        OwnRecord::Current("test_notes".into()),
        OwnRecord::Next("test_notes".into()),
    ] {
        if let Some(pointer) = rig.pointer(meta, &record) {
            counts.push((
                KeyId::Family {
                    family: Notes::SPEC.key_family(),
                    generation: pointer.generation,
                },
                pointer.count,
            ));
        }
    }
    counts
}

/// The counts seen so far, to check that none is ever lowered.
#[derive(Default)]
struct Seen(Vec<(KeyId, u64)>);

impl Seen {
    /// Checks every stored count: it covers every seal made under its key, and it is never
    /// lower than before (LOC-012).
    fn check(&mut self, rig: &Rig, when: &str) -> Result<(), TestCaseError> {
        for (key, count) in stored_counts(rig) {
            let seals = u64::try_from(rig.keys.seals_under(key)).unwrap();
            prop_assert!(
                count >= seals,
                "{when}: {key:?}: count {count} below the {seals} seals made"
            );
            if let Some((_, earlier)) = self.0.iter().find(|(seen, _)| *seen == key) {
                prop_assert!(
                    count >= *earlier,
                    "{when}: {key:?}: count lowered from {earlier} to {count}"
                );
            }
            self.0.retain(|(seen, _)| *seen != key);
            self.0.push((key, count));
        }
        Ok(())
    }
}

fn notes(from: u32, count: u32) -> Vec<Change<Note>> {
    (from..from + count)
        .map(|n| {
            Change::Put(
                note_key(n),
                Note {
                    title: String::new(),
                    pinned: false,
                },
            )
        })
        .collect()
}

proptest! {
    #![proptest_config(config(40))]

    #[test]
    fn counts_never_decrease_and_cover_every_seal(
        epoch in any::<bool>(),
        near in prop::option::of(1_u64..4),
        steps in prop::collection::vec((step(), prop::option::weighted(0.3, 0_usize..6)), 1..10),
    ) {
        covers!(P: "LOC-012", "LOC-061", "ARC-045");
        let fencing = if epoch { Fencing::Epoch } else { Fencing::Exclusive };
        let rig = Rig::new();
        let open = |rig: &Rig| rig.open_with(&super::FAMILIES, fencing).unwrap();
        let mut store = open(&rig);
        run(store.write::<Notes>(notes(0, 1))).unwrap();
        if let Some(left) = near {
            // Both counts a few steps below the bound, so that the rewrite and the replacement
            // of the meta key at the bound happen within a few steps.
            drop(store);
            let count = crate::layout::COUNT_BOUND - left * 4096;
            let notes_current = OwnRecord::Current("test_notes".into());
            let pointer = crate::layout::Pointer { count, ..rig.pointer(1, &notes_current).unwrap() };
            rig.plant_own(1, &notes_current, &pointer.encode());
            rig.plant_own(1, &OwnRecord::Count, &count.to_be_bytes());
            store = open(&rig);
        }
        let mut seen = Seen::default();
        seen.check(&rig, "at the start")?;
        let mut next = 10_u32;
        for (index, (step, cut)) in steps.into_iter().enumerate() {
            if let Some(cut) = cut {
                rig.kv.cut_after(cut);
            }
            match step {
                Step::Put(count) => {
                    let _ = run(store.write::<Notes>(notes(next, count)));
                    next += count;
                }
                Step::Delete(n) => {
                    let _ = run(store.delete::<Notes>(note_key(n)));
                }
                Step::Reopen => {
                    if let Ok(opened) = rig.open_with(&super::FAMILIES, fencing) {
                        store = opened;
                    }
                }
                Step::Rewrite => {
                    let _ = run(store.rewrite::<Notes>());
                }
                Step::ReplaceMeta => {
                    let _ = run(store.replace_meta_key());
                }
                Step::OtherTab => {
                    // Desktop instances never write at the same time (the instance lock).
                    if let Ok(mut other) = rig.open_with(&super::FAMILIES, fencing) {
                        let _ = run(other.write::<Notes>(notes(next, 1)));
                        next += 1;
                        if fencing == Fencing::Epoch {
                            let _ = run(store.write::<Notes>(notes(next, 1)));
                            next += 1;
                        }
                        store = other;
                    }
                }
                Step::Race(count) => {
                    if fencing == Fencing::Epoch {
                        let _ = rig.hold_back(|| run(store.write::<Notes>(notes(next, count))));
                    } else {
                        let _ = run(store.write::<Notes>(notes(next, count)));
                    }
                    next += count;
                    if let Ok(opened) = rig.open_with(&super::FAMILIES, fencing) {
                        store = opened;
                    }
                }
            }
            if cut.is_some() {
                // The process ended; the next one opens the store.
                rig.kv.restore();
                store = open(&rig);
            }
            seen.check(&rig, &format!("after step {index}"))?;
        }
        prop_assert!(!rig.keys.nonce_reused());
    }
}

/// What a property interrupts.
#[derive(Clone, Copy, Debug)]
enum Operation {
    Migrate,
    Rewrite,
    ReplaceMeta,
}

proptest! {
    #![proptest_config(config(64))]

    #[test]
    fn an_interruption_at_any_point_keeps_every_record(
        operation in prop_oneof![Just(Operation::Migrate), Just(Operation::Rewrite), Just(Operation::ReplaceMeta)],
        cut in 0_usize..8,
        second in prop::option::of(0_usize..8),
        records in 1_u32..150,
    ) {
        covers!(P: "LOC-012", "LOC-021", "LOC-061");
        // A store written by the version 1 build.
        let rig = Rig::new();
        let mut old = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
        let changes = (0..records)
            .map(|n| Change::Put(note_key(n), NoteV1 { title: n.to_string() }))
            .collect();
        run(old.write::<NotesV1>(changes)).unwrap();
        drop(old);
        let mut seen = Seen::default();
        seen.check(&rig, "written")?;
        let generation_1 = |rig: &Rig| -> Vec<(Vec<u8>, Vec<u8>)> {
            rig.entries().into_iter().filter(|(key, _)| key.starts_with(b"test_notes/g1/")).collect()
        };
        let written = generation_1(&rig);
        let expected: Vec<String> = {
            let mut titles: Vec<String> = (0..records).map(|n| n.to_string()).collect();
            titles.sort();
            titles
        };
        let titles_v1 = |rig: &Rig| {
            let store = rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap();
            let mut titles: Vec<String> = run(store.list::<NotesV1>()).unwrap().records.into_iter().map(|listed| listed.record.title).collect();
            titles.sort();
            titles
        };
        let titles_v2 = |store: &Store| {
            let mut titles: Vec<String> = run(store.list::<Notes>()).unwrap().records.into_iter().map(|listed| listed.record.title).collect();
            titles.sort();
            titles
        };
        // The interrupted operation runs on a build that knows the family's versions it needs.
        let mut store = match operation {
            Operation::Migrate => rig.open().unwrap(),
            Operation::Rewrite | Operation::ReplaceMeta => rig.open_with(&OLD_FAMILIES, Fencing::Exclusive).unwrap(),
        };
        rig.kv.cut_after(cut);
        let _ = match operation {
            Operation::Migrate => run(store.migrate::<Notes>()),
            Operation::Rewrite => run(store.rewrite::<NotesV1>()),
            Operation::ReplaceMeta => run(store.replace_meta_key()),
        };
        drop(store);
        rig.kv.restore();
        seen.check(&rig, "after the first interruption")?;
        let store = rig.open().unwrap();
        match store.status("test_notes") {
            FamilyStatus::NeedsMigration { .. } => {
                // Still at version 1, and the migration then carries every record. A build
                // that knows only version 1 refuses the family while a version 2 `next`
                // exists (LOC-023), so then the live generation is compared byte for byte.
                if store.next("test_notes").is_some_and(|next| next.schema_version == 2) {
                    prop_assert_eq!(generation_1(&rig), written.clone());
                } else {
                    prop_assert_eq!(titles_v1(&rig), expected.clone());
                }
                drop(store);
                // The attempt that starts again is interrupted too.
                if let Some(second) = second {
                    let mut store = rig.open().unwrap();
                    rig.kv.cut_after(second);
                    let _ = run(store.migrate::<Notes>());
                    drop(store);
                    rig.kv.restore();
                    seen.check(&rig, "after the second interruption")?;
                }
                let mut store = rig.open().unwrap();
                run(store.migrate::<Notes>()).unwrap();
                prop_assert_eq!(titles_v2(&store), expected);
            }
            FamilyStatus::Ready { .. } => prop_assert_eq!(titles_v2(&store), expected),
            other => prop_assert!(false, "unexpected status {other:?}"),
        }
        seen.check(&rig, "at the end")?;
        prop_assert!(!rig.keys.nonce_reused());
    }
}
