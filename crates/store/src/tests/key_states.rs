//! The states of the device's keys as the store reports them: a key the key port says does not
//! exist, met while records are opened, sealed or found, is the outcome of LOC-016 ("cannot be
//! read: not found") and changes nothing (LOC-062); and the sealed form of a signing key, which
//! the store keeps inside a sealed record, never shows its bytes (SEC-005).

use std::marker::PhantomData;

use firecraft_model::{Category, Error};
use firecraft_ports::fakes::FakeKeyProtector;
use firecraft_ports::keys::keychain_unavailable;
use firecraft_ports::{KeyId, KeyProtector, KeyUnavailable, SealedSigningKey};
use firecraft_testkit::covers;

use super::{Notes, Rig, Tags, note, note_key, run};
use crate::errors::{KEY_NOT_FOUND, KEY_UNAVAILABLE};
use crate::family::Family;
use crate::store::{Found, RecordKey};

/// A rig with a store holding two notes and a tag, under meta generation 1.
fn filled() -> Rig {
    let rig = Rig::new();
    let mut store = rig.open().unwrap();
    run(store.put::<Notes>(note_key(1), note(1))).unwrap();
    run(store.put::<Notes>(note_key(2), note(2))).unwrap();
    run(store.put::<Tags>(RecordKey::Natural(b"t".to_vec()), "tag".into())).unwrap();
    assert_eq!(store.meta_generation(), 1);
    rig
}

/// Whether `error` is "the saved data cannot be read" with the cause "not found" (LOC-016).
fn not_found(error: &Error) -> bool {
    error.code() == KEY_NOT_FOUND
        && error.category() == Category::NotFound
        && error.fact("cause").and_then(|value| value.as_text()) == Some("not_found")
}

/// The error of `result`, which must have failed.
fn failure<T>(result: Result<T, Error>) -> Error {
    match result {
        Ok(_) => panic!("the call succeeded"),
        Err(error) => error,
    }
}

const NOTES_G1: KeyId = KeyId::Family {
    family: Notes::SPEC.key_family(),
    generation: 1,
};

#[test]
fn a_missing_meta_key_opens_as_not_found_and_changes_nothing() {
    covers!("LOC-016", "LOC-062");
    let rig = filled();
    run(rig.keys.forget(KeyId::Meta { generation: 1 }, None)).unwrap();
    let before = rig.entries();
    let prepared = rig.keys.prepared();
    let error = rig.open().unwrap_err();
    assert!(not_found(&error), "{error:?}");
    // Nothing written, nothing set aside, and no key made in place of the missing one.
    assert_eq!(rig.entries(), before);
    assert_eq!(rig.keys.prepared(), prepared);
    assert_eq!(rig.keys.created(), 1);
    // The same again on retry: the outcome does not depend on what the first attempt did.
    assert!(not_found(&rig.open().unwrap_err()));
    assert_eq!(rig.entries(), before);
}

#[test]
fn a_missing_family_key_reads_as_not_found_and_changes_nothing() {
    covers!("LOC-016", "LOC-062");
    let rig = filled();
    run(rig.keys.forget(NOTES_G1, None)).unwrap();
    // The store's own records still open; only the family's records need the missing key.
    let mut store = rig.open().unwrap();
    let before = rig.entries();
    let prepared = rig.keys.prepared();
    assert!(not_found(&failure(run(store.get::<Notes>(&note_key(1))))));
    assert!(not_found(&failure(run(store.list::<Notes>()))));
    // A change to a stored record, a new record, a deletion and a rewrite all stop before
    // anything is written: a record is never set aside or replaced for want of its key.
    assert!(not_found(&failure(run(
        store.put::<Notes>(note_key(1), note(9))
    ))));
    assert!(not_found(&failure(run(
        store.put::<Notes>(note_key(3), note(3))
    ))));
    assert!(not_found(&failure(run(store.delete::<Notes>(note_key(2))))));
    assert!(not_found(&failure(run(store.rewrite::<Notes>()))));
    assert_eq!(rig.entries(), before);
    assert_eq!(rig.keys.prepared(), prepared);
    // The other families are read as usual.
    assert!(run(store.get::<Tags>(&RecordKey::Natural(b"t".to_vec()))).is_ok());
}

#[test]
fn a_device_key_gone_while_the_store_is_open_is_not_found() {
    covers!("LOC-016", "LOC-062");
    let rig = filled();
    let store = rig.open().unwrap();
    run(rig.keys.erase()).unwrap();
    let before = rig.entries();
    // Finding a record hashes its natural key first, under the index key that is now gone.
    let error = failure(run(store.get::<Tags>(&RecordKey::Natural(b"t".to_vec()))));
    assert!(not_found(&error), "{error:?}");
    assert_eq!(rig.entries(), before);
    assert_eq!(rig.keys.created(), 1);
}

#[test]
fn a_keychain_that_did_not_answer_in_time_is_named_and_changes_nothing() {
    covers!("LOC-016", "SEC-122");
    let rig = filled();
    let before = rig.entries();
    rig.keys.set_unavailable(Some(KeyUnavailable::TimedOut));
    let error = rig.open().unwrap_err();
    assert_eq!(error.code(), KEY_UNAVAILABLE);
    assert_eq!(error.category(), Category::Permission);
    assert_eq!(
        error.fact("cause").and_then(|value| value.as_text()),
        Some("timed_out")
    );
    assert_eq!(rig.entries(), before);
    assert_eq!(rig.keys.created(), 1);
    // Retrying once the keychain answers works.
    rig.keys.set_unavailable(None);
    assert!(rig.open().is_ok());
}

/// Every cause a keychain gives, with the word the store reports for it (LOC-016).
const CAUSES: [(KeyUnavailable, &str); 4] = [
    (KeyUnavailable::Denied, "denied"),
    (KeyUnavailable::Locked, "locked"),
    (KeyUnavailable::Failed, "failed"),
    (KeyUnavailable::TimedOut, "timed_out"),
];

/// Whether `error` is the store's "the keys cannot be used now" with the cause `word`
/// (LOC-016), and not the adapter's own code passed on.
fn unavailable(error: &Error, word: &str) -> bool {
    error.code() == KEY_UNAVAILABLE
        && error.category() == Category::Permission
        && error.fact("cause").and_then(|value| value.as_text()) == Some(word)
}

#[test]
fn a_keychain_that_fails_while_the_own_records_are_opened_is_named_and_changes_nothing() {
    // The state read as ready, then the keychain failed when the store opened its own records.
    covers!("LOC-016", "SEC-122");
    let rig = filled();
    for (cause, word) in CAUSES {
        let before = rig.entries();
        let prepared = rig.keys.prepared();
        rig.keys
            .faults()
            .fail_next(FakeKeyProtector::OPEN, keychain_unavailable(cause));
        let error = rig.open().unwrap_err();
        assert!(unavailable(&error, word), "{error:?}");
        // Nothing written, set aside or replaced, and no key made.
        assert_eq!(rig.entries(), before);
        assert_eq!(rig.keys.prepared(), prepared);
        assert_eq!(rig.keys.created(), 1);
        // Once the keychain answers, the store opens as it was.
        assert!(rig.open().is_ok());
        assert_eq!(rig.entries(), before);
    }
}

#[test]
fn a_keychain_that_fails_while_the_store_is_open_is_named_and_changes_nothing() {
    // Reading, finding and writing a family's records each need the keychain: a seal, an open
    // or a keyed hash that fails gives the outcome of LOC-016 with the adapter's cause.
    covers!("LOC-016", "SEC-122");
    for (cause, word) in CAUSES {
        let rig = filled();
        let mut store = rig.open().unwrap();
        let before = rig.entries();
        let prepared = rig.keys.prepared();
        rig.keys.set_unavailable(Some(cause));
        let found = |result: Result<(), Error>| {
            let error = failure(result);
            assert!(unavailable(&error, word), "{word}: {error:?}");
        };
        // Opened records: a family record by its sequence, and every record of the family.
        found(run(store.get::<Notes>(&note_key(1))).map(drop));
        found(run(store.list::<Notes>()).map(drop));
        // A record found by its natural key: the keyed hash.
        found(run(store.get::<Tags>(&RecordKey::Natural(b"t".to_vec()))).map(drop));
        // Writes: a change to a stored record, a new record, a deletion and a rewrite.
        found(run(store.put::<Notes>(note_key(1), note(9))).map(drop));
        found(run(store.put::<Notes>(note_key(3), note(3))).map(drop));
        found(run(store.put::<Tags>(RecordKey::Natural(b"u".to_vec()), "new".into())).map(drop));
        found(run(store.delete::<Notes>(note_key(2))).map(drop));
        found(run(store.rewrite::<Notes>()).map(drop));
        assert_eq!(rig.entries(), before, "{word}");
        assert_eq!(rig.keys.prepared(), prepared, "{word}");
        assert_eq!(rig.keys.created(), 1, "{word}");
        // Once the keychain answers again, the records read as they were.
        rig.keys.set_unavailable(None);
        assert!(matches!(
            run(store.get::<Notes>(&note_key(1))),
            Ok(Found::Present(found)) if found == note(1)
        ));
    }
}

#[test]
fn a_seal_the_keychain_refuses_is_named_and_writes_nothing() {
    // Only the seal fails: the record was found and opened, so the failure is the seal's own.
    covers!("LOC-016", "SEC-122");
    for (cause, word) in CAUSES {
        let rig = filled();
        let mut store = rig.open().unwrap();
        let before = rig.entries();
        rig.keys
            .faults()
            .fail_next(FakeKeyProtector::SEAL, keychain_unavailable(cause));
        let error = failure(run(store.put::<Notes>(note_key(1), note(9))));
        assert!(unavailable(&error, word), "{error:?}");
        assert_eq!(rig.entries(), before);
        assert!(matches!(
            run(store.get::<Notes>(&note_key(1))),
            Ok(Found::Present(found)) if found == note(1)
        ));
    }
}

/// Tells at compile time whether a type can be serialized, without needing it to be: a method
/// found on the probe itself when `T: Serialize`, and on a reference to it otherwise.
struct Probe<T>(PhantomData<T>);

trait Serializable {
    fn serializable(&self) -> bool {
        true
    }
}

impl<T: serde::Serialize> Serializable for Probe<T> {}

trait NotSerializable {
    fn serializable(&self) -> bool {
        false
    }
}

impl<T> NotSerializable for &Probe<T> {}

#[test]
fn the_sealed_form_of_a_signing_key_never_shows_its_bytes() {
    // On desktop the sealed form is the key itself, which the store keeps only inside a sealed
    // `credentials` record: it must be neither formatted nor serialized with its bytes.
    covers!("SEC-005", "ARC-023");
    // The probe itself works: a type that can be serialized is seen as such.
    let text = &Probe::<String>(PhantomData);
    assert!(text.serializable());
    let sealed = &Probe::<SealedSigningKey>(PhantomData);
    assert!(!sealed.serializable());
    let key = SealedSigningKey::from_bytes(vec![1, 0x30, 0x82, 0xab, 0xcd]);
    let shown = format!("{key:?}");
    assert_eq!(shown, "SealedSigningKey(<5 bytes>)");
    let alternate = format!("{key:#?}");
    assert!(
        !alternate.contains("171") && !alternate.contains("ab"),
        "{alternate}"
    );
}
