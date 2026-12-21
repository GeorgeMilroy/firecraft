//! The store on disk, end to end through the built CLI binary: everything saved is under the
//! store directory (PRD-007); no secret is there in clear (SEC-001); a store written at an
//! earlier version of a family is migrated, with the copy kept until the migrated store has
//! opened (LOC-021, LOC-022); and one instance writes at a time (LOC-031).
//!
//! Every request goes to the test kit's stand-ins on loopback, and the store is in the test's own
//! folder (see `end_to_end`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use end_to_end::{Google, Machine, ServiceKey, assert_nowhere, fact, files_under, routed_machine};
use firecraft_platform_native::store_setup::{FileKeychain, TEST_KEY_FILE};
use firecraft_platform_native::{
    DesktopKeyProtector, FileInstanceLock, OsRandom, RedbStore, SystemClock,
};
use firecraft_ports::{InstanceLock, Logger, RingBufferSink};
use firecraft_store::{
    Family, FamilySpec, FamilyStatus, Fencing, Lookup, M1_FAMILIES, RecordKey, Store,
};
use firecraft_testkit::covers;
use firecraft_testkit::kv::block_on;
use serde_json::{Value, json};

const PASTED: &str = "synthetic-pasted-token";
const CLIENT_SECRET: &str = "synthetic-client-secret-0123456789";
const CLIENT_ID: &str = "1234567890-synthetic.apps.googleusercontent.com";

fn logger() -> Logger {
    Logger::new(
        Arc::new(RingBufferSink::default()),
        Arc::new(SystemClock::new()),
    )
}

/// A session of commands that saves a little of everything: two keys, a pasted token, an OAuth
/// client with its secret, and settings; then reads, exports and tests.
fn session(machine: &Machine, keys: &[&ServiceKey]) {
    for (index, key) in keys.iter().enumerate() {
        machine.ok(
            "connections.add_service_account",
            &json!({ "key": key.file(), "name": format!("Key {index}"), "environment": "development" }),
        );
    }
    machine.ok(
        "connections.add_access_token",
        &json!({
            "token": PASTED,
            "project_id": "demo-project",
            "name": "Pasted",
            "environment": "staging",
        }),
    );
    machine.ok(
        "connections.google_client.set",
        &json!({ "name": "Demo client", "client_id": CLIENT_ID, "secret": CLIENT_SECRET }),
    );
    machine.ok(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    );
    machine.ok("settings.get", &json!({}));
    machine.ok("settings.export", &json!({}));
    machine.ok("data.summary", &json!({}));
    // A pasted token is not kept from one run to the next, so its connection is not tested.
    for connection in machine
        .connections()
        .into_iter()
        .filter(|connection| connection["method"] != "pasted_token")
    {
        machine.ok(
            "connections.test",
            &json!({ "connection": connection["id"] }),
        );
    }
}

/// Everything a session saves is under the store directory: with every folder of the user
/// (home, application data, configuration, cache and the temporary folder) pointed into the
/// test's own folder, no file is written outside the store directory, not even a log, which the
/// CLI does not write (PRD-007, SEC-092).
#[test]
fn everything_saved_is_under_the_store_directory() {
    covers!(E: "PRD-007");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    let machine = routed_machine("cli-saved-where", &google);
    session(&machine, &[&key]);
    // The export is handed back, not written anywhere.
    let exported = machine.ok("settings.export", &json!({}));
    assert!(exported["contents"].is_string());

    let outside: Vec<PathBuf> = files_under(machine.root())
        .into_iter()
        .filter(|file| !file.starts_with(machine.data()))
        // The test's own egress record, which the test build writes where the test said.
        .filter(|file| file.file_name().is_none_or(|name| name != "egress.jsonl"))
        .collect();
    assert_eq!(outside, Vec::<PathBuf>::new());
    assert!(!files_under(&machine.data()).is_empty());

    // All of it can be erased from within the app.
    machine.confirmed("data.erase_all", &json!({}), "erase");
    let left: Vec<PathBuf> = files_under(&machine.data())
        .into_iter()
        .filter(|file| file.file_name().is_none_or(|name| name != "firecraft.lock"))
        .collect();
    assert_eq!(left, Vec::<PathBuf>::new());
}

/// No secret is under the store directory in clear or in base64 after two keys, a pasted token,
/// an OAuth client's secret and settings were saved and used (SEC-001).
#[test]
fn no_secret_is_in_clear_under_the_store_directory() {
    covers!(E: "SEC-001");
    let google = Google::start();
    let first = ServiceKey::new("deploy");
    let second = ServiceKey::new("reader");
    let machine = routed_machine("cli-no-secret", &google);
    session(&machine, &[&first, &second]);
    let clients = machine.ok("connections.google_client.list", &json!({}));
    assert_eq!(clients["clients"].as_array().unwrap().len(), 1, "{clients}");
    assert!(!clients.to_string().contains(CLIENT_SECRET));

    let mut secrets = first.forms();
    secrets.extend(second.forms());
    secrets.push((String::from("pasted token"), PASTED.as_bytes().to_vec()));
    secrets.push((
        String::from("client secret"),
        CLIENT_SECRET.as_bytes().to_vec(),
    ));
    assert_nowhere(&machine.data(), &secrets);
    // Nor in what the CLI printed for the export.
    let exported = machine.ok("settings.export", &json!({}));
    for (name, secret) in &secrets {
        let text = String::from_utf8_lossy(secret);
        assert!(
            !exported.to_string().contains(text.as_ref()),
            "{name} in the export"
        );
    }
}

/// Version 1 of a family that only this test declares: a note with a title.
struct NotesV1;

impl Family for NotesV1 {
    const SPEC: FamilySpec = FamilySpec::new("test_notes", 1, Lookup::NaturalKey);
    type Record = Value;
}

/// Version 2 of the same family: a note with a title and whether it is pinned, which a note of
/// version 1 is not.
struct Notes;

impl Family for Notes {
    const SPEC: FamilySpec = FamilySpec::new("test_notes", 2, Lookup::NaturalKey);
    type Record = Value;

    fn decode(schema_version: u32, plaintext: &[u8]) -> Option<Value> {
        let mut note: Value = serde_json::from_slice(plaintext).ok()?;
        match schema_version {
            1 => {
                note.as_object_mut()?
                    .insert("pinned".to_owned(), json!(false));
                Some(note)
            }
            2 => Some(note),
            _ => None,
        }
    }
}

/// Opens the store of `data` in this process with the desktop adapters, as the CLI does, and the
/// M1 families together with `extra`.
fn with_store<T>(data: &Path, extra: FamilySpec, work: impl AsyncFnOnce(&mut Store) -> T) -> T {
    block_on(async {
        let kv = Arc::new(RedbStore::open(data.join("store"), logger()).await.unwrap());
        let keys = DesktopKeyProtector::new(
            FileKeychain::new(data.join(TEST_KEY_FILE)),
            Arc::new(OsRandom),
        );
        let mut families = M1_FAMILIES.to_vec();
        families.push(extra);
        let mut store = Store::open(
            firecraft_store::Ports {
                kv: kv.clone(),
                keys: Arc::new(keys),
                random: Arc::new(OsRandom),
                clock: Arc::new(SystemClock::new()),
            },
            &families,
            Fencing::Exclusive,
        )
        .await
        .unwrap();
        let result = work(&mut store).await;
        drop(store);
        kv.close();
        result
    })
}

fn note_key(n: u32) -> RecordKey {
    RecordKey::Natural(format!("note-{n}").into_bytes())
}

/// A store written by an earlier build, at version 1 of a family, is migrated to version 2 on the
/// desktop store's own files; the copy `premigration/` is written before the migration and kept
/// until the migrated store has opened once in a build that knows the family; a CLI run between,
/// which refuses the family it does not know, uses the store and keeps the copy (LOC-021,
/// LOC-022, LOC-023).
///
/// Nothing FireCraft has released stores anything yet (M0 stored nothing), so the earlier store
/// is written here by a build that knows version 1 only, as LOC-021 says the path is proven until
/// a family has a second released version.
#[test]
fn an_earlier_store_is_migrated_and_its_copy_kept_until_it_opens() {
    covers!(E: "LOC-021", "LOC-022");
    let machine = Machine::new("cli-migration");
    let data = machine.data();
    // The CLI makes the store; an earlier build writes three notes at version 1.
    machine.ok(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    );
    with_store(&data, NotesV1::SPEC, async |store| {
        for n in 1..=3 {
            store
                .put::<NotesV1>(note_key(n), json!({ "title": format!("Note {n}") }))
                .await
                .unwrap();
        }
    });
    let copy = data.join("store").join("premigration");
    assert!(!copy.exists());
    // A CLI run, which does not know the family, leaves it and opens no copy.
    assert_eq!(
        machine.ok("settings.get", &json!({}))["settings"][0]["value"],
        "dark"
    );
    assert!(!copy.exists());

    // This build migrates it; the copy is written first and stays.
    let migrated = with_store(&data, Notes::SPEC, async |store| {
        assert_eq!(
            store.status("test_notes"),
            FamilyStatus::NeedsMigration { from: 1, to: 2 }
        );
        store.migrate::<Notes>().await.unwrap();
        assert!(copy.is_dir(), "the copy is written before the migration");
        let mut notes: Vec<Value> = store
            .list::<Notes>()
            .await
            .unwrap()
            .records
            .into_iter()
            .map(|listed| listed.record)
            .collect();
        notes.sort_by_key(|note| note["title"].as_str().unwrap().to_owned());
        notes
    });
    assert_eq!(
        migrated,
        (1..=3)
            .map(|n| json!({ "title": format!("Note {n}"), "pinned": false }))
            .collect::<Vec<_>>()
    );
    assert!(copy.is_dir(), "kept until the migrated store opens");
    assert!(!data.join("store").join("premigration.partial").exists());

    // A CLI run, which does not know the family and so refuses it (LOC-023), cannot tell
    // whether its migration is finished: it uses the store and keeps the copy.
    assert_eq!(
        machine.ok("settings.get", &json!({}))["settings"][0]["value"],
        "dark"
    );
    assert!(copy.is_dir(), "kept by a build that refuses the family");
    // The next open by a build that knows it finds nothing left to migrate, and the copy goes.
    let count = with_store(&data, Notes::SPEC, async |store| {
        assert!(matches!(
            store.status("test_notes"),
            FamilyStatus::Ready { generation: 2, .. }
        ));
        store.list::<Notes>().await.unwrap().records.len()
    });
    assert!(!copy.exists(), "removed once the migrated store opened");
    assert_eq!(count, 3);
}

/// One writing instance: while another holds the store, a CLI command that would write fails at
/// once, says that the store is held elsewhere, and changes nothing; once it is released the same
/// command runs (LOC-031, ARC-045). It is the conflict a user meets in M1 (QA-032).
#[test]
fn a_second_writer_fails_at_once_with_the_cause() {
    covers!(E: "LOC-031", "QA-032");
    let machine = Machine::new("cli-one-writer");
    machine.ok(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    );
    let lock = FileInstanceLock::new(machine.data().join("store"), logger());
    let guard = block_on(lock.try_acquire())
        .unwrap()
        .expect("the lock is free");
    let started = Instant::now();
    let refused = machine.fails(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "light"}),
    );
    // At once: well under any wait for the lock.
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(refused["code"], "store.unavailable", "{refused}");
    assert_eq!(fact(&refused, "state"), Some(&json!("held_elsewhere")));
    let summary = machine.fails("data.summary", &json!({}));
    assert_eq!(fact(&summary, "state"), Some(&json!("held_elsewhere")));
    drop(guard);
    assert_eq!(
        machine.ok("settings.get", &json!({}))["settings"][0]["value"],
        "dark"
    );
    machine.ok(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "light"}),
    );
    assert_eq!(
        machine.ok("settings.get", &json!({}))["settings"][0]["value"],
        "light"
    );
}
