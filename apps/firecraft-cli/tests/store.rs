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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use end_to_end::{Google, Machine, ServiceKey, assert_nowhere, fact, files_under, routed_machine};
use firecraft_model::SecretBytes;
use firecraft_platform_native::paths::Os;
use firecraft_platform_native::store_setup::{FileKeychain, TEST_DATA_VARIABLE, TEST_KEY_FILE};
use firecraft_platform_native::{
    DesktopKeyProtector, FileInstanceLock, OsRandom, RedbStore, SystemClock, store_directory_for,
};
use firecraft_ports::keys::NONCE_LEN;
use firecraft_ports::{
    InstanceLock, KeyId, KeyProtector, KvStore, Logger, Random, RingBufferSink, WriteBatch,
};
use firecraft_store::layout::{
    META_FAMILY, META_SCHEMA, OwnRecord, RECORDS, associated_data, envelope,
};
use firecraft_store::records::{
    ConnectionRecord, Connections, CredentialRecord, Credentials, Environment, Method, RecordId,
    Secret, ServiceAccountKeyRecord,
};
use firecraft_store::{
    Family, FamilySpec, FamilyStatus, Fencing, Found, Lookup, M1_FAMILIES, RecordKey, SETTINGS,
    Store,
};
use firecraft_testkit::covers;
use firecraft_testkit::kv::block_on;
use firecraft_testkit::standins::gcloud::{FakeGcloud, recorded};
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

/// Every file and folder under `dir`, a file with its content.
fn listing(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path.clone());
                found.insert(path, None);
            } else {
                let content = std::fs::read(&path).unwrap();
                found.insert(path, Some(content));
            }
        }
    }
    found
}

/// A whole run of the CLI leaves nothing in the user's folders but what it keeps in the folder that
/// spec 004 gives the store: a user's profile, with the temporary folder and the folder the CLI is
/// started in, is listed before and after a session of commands that save, read, export, test, look
/// for `gcloud` and emulators, fail, are refused, erase and crash. No file or folder appears
/// elsewhere, none stays in the temporary folder, and the user's own files keep their content
/// (LOC-005).
///
/// A test build does not find the store's folder by itself: the test gives it the documented one
/// of this system inside the profile. The file beside the store stands in for the keychain's
/// item. The listing cannot see a write to a fixed path outside the profile or to a folder that is
/// asked of the system instead of a variable, a file that is made and deleted between two
/// listings, nor what the system itself writes about a program (KC-357).
#[test]
fn a_whole_run_leaves_nothing_else_in_the_folders_of_the_user() {
    covers!("LOC-005");
    let google = Google::start();
    let mut machine = routed_machine("cli-writes-where", &google);
    let profile = machine.root().join("profile");
    let folders = [
        ("HOME", profile.clone()),
        ("USERPROFILE", profile.clone()),
        ("APPDATA", profile.join("AppData").join("Roaming")),
        ("LOCALAPPDATA", profile.join("AppData").join("Local")),
        ("XDG_CONFIG_HOME", profile.join(".config")),
        ("XDG_CACHE_HOME", profile.join(".cache")),
        ("XDG_DATA_HOME", profile.join(".local").join("share")),
        ("XDG_STATE_HOME", profile.join(".local").join("state")),
        ("TEMP", profile.join("temporary")),
        ("TMP", profile.join("temporary")),
        ("TMPDIR", profile.join("temporary")),
    ];
    let work = profile.join("work");
    for folder in folders.iter().map(|(_, folder)| folder).chain([&work]) {
        std::fs::create_dir_all(folder).unwrap();
        // A file of the user's in each, which must stay as it is.
        std::fs::write(folder.join("notes.txt"), "the user's own").unwrap();
    }
    let store = store_directory_for(Os::current(), |name| {
        let folder = folders.iter().find(|(variable, _)| *variable == name);
        folder.map(|(_, folder)| folder.clone().into_os_string())
    })
    .unwrap();
    assert!(store.starts_with(&profile), "{store:?}");
    let ours = store.parent().unwrap();
    for (name, folder) in &folders {
        machine.set(name, folder.to_str().unwrap());
    }
    machine.set(TEST_DATA_VARIABLE, ours.to_str().unwrap());
    machine.start_in(&work);
    let bin = machine.root().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gcloud = FakeGcloud::install(&bin, &recorded::PRINT_ACCESS_TOKEN).unwrap();
    machine.search_path(&bin);

    let before = listing(machine.root());
    let nothing_else = |machine: &Machine, after_what: &str| {
        let after = listing(machine.root());
        for (path, content) in &before {
            assert_eq!(after.get(path), Some(content), "{after_what}: {path:?}");
        }
        let elsewhere: Vec<&PathBuf> = after
            .keys()
            .filter(|path| !before.contains_key(*path))
            // The store's folder, all in it, and the folders that lead to it.
            .filter(|path| !path.starts_with(&store) && !store.starts_with(path))
            // The device key of a test build, which a release build keeps in the keychain.
            .filter(|path| **path != ours.join(TEST_KEY_FILE))
            // The test's own egress record, which the test build writes where the test said.
            .filter(|path| **path != machine.record_path())
            .collect();
        assert_eq!(elsewhere, Vec::<&PathBuf>::new(), "{after_what}");
    };

    // What opens no store writes nothing at all.
    assert_eq!(machine.cli(&["--version"]).status.code(), Some(0));
    assert_eq!(machine.cli(&["commands", "list"]).status.code(), Some(0));
    assert_eq!(machine.cli(&["--colour"]).status.code(), Some(2));
    assert_eq!(listing(machine.root()), before, "without a store");

    let key = ServiceKey::new("deploy");
    session(&machine, &[&key]);
    assert!(store.is_dir(), "the session saved in the documented folder");
    nothing_else(&machine, "a session");

    // Looking for `gcloud` and for emulators, whose files are in the temporary folder.
    machine.ok("connections.add_gcloud", &json!({}));
    assert!(gcloud.starts().unwrap().is_empty(), "nothing started");
    machine.ok("connections.discover_emulators", &json!({}));
    nothing_else(&machine, "looking for programs");

    // A command that fails, one that is not confirmed and one that does not exist.
    machine.fails("connections.test", &json!({ "connection": "none" }));
    machine.fails("data.erase_all", &json!({}));
    machine.fails("no.such_command", &json!({}));
    nothing_else(&machine, "refused commands");

    machine.confirmed("data.erase_all", &json!({}), "erase");
    nothing_else(&machine, "erasing");

    // A crash, whose note goes to standard error alone.
    #[cfg(feature = "crash-test")]
    {
        machine.set("FIRECRAFT_CLI_CRASH_TEST", "1");
        assert_eq!(machine.cli(&["run", "app.info"]).status.code(), Some(70));
        nothing_else(&machine, "a crash");
    }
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
    let mut families = M1_FAMILIES.to_vec();
    families.push(extra);
    with_families(data, &families, work)
}

/// Opens the store of `data` in this process with the desktop adapters, as the CLI does, and
/// `families`.
fn with_families<T>(
    data: &Path,
    families: &[FamilySpec],
    work: impl AsyncFnOnce(&mut Store) -> T,
) -> T {
    block_on(async {
        let kv = Arc::new(RedbStore::open(data.join("store"), logger()).await.unwrap());
        let keys = DesktopKeyProtector::new(
            FileKeychain::new(data.join(TEST_KEY_FILE)),
            Arc::new(OsRandom),
        );
        let mut store = Store::open(
            firecraft_store::Ports {
                kv: kv.clone(),
                keys: Arc::new(keys),
                random: Arc::new(OsRandom),
                clock: Arc::new(SystemClock::new()),
            },
            families,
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

/// `connections/v1` and `credentials/v1`, as an M1 build declares them.
struct ConnectionsV1;

impl Family for ConnectionsV1 {
    const SPEC: FamilySpec = FamilySpec::new("connections", 1, Lookup::NaturalKey);
    type Record = Value;
}

/// Written as the store writes a credential: a secret is written only into a sealed record.
struct CredentialsV1;

impl Family for CredentialsV1 {
    const SPEC: FamilySpec = FamilySpec::new("credentials", 1, Lookup::NaturalKey);
    type Record = CredentialRecord;

    fn encode(record: &CredentialRecord) -> Result<Vec<u8>, firecraft_model::Error> {
        Credentials::encode(record)
    }
}

const KEY_CONNECTION: &str = "22222222-0000-4000-8000-000000000001";
const SECOND_KEY_CONNECTION: &str = "22222222-0000-4000-8000-000000000002";
const SHARED_KEY: &str = "11111111-0000-4000-8000-000000000001";
const ORPHAN_KEY: &str = "11111111-0000-4000-8000-000000000002";

fn record_id(text: &str) -> RecordId {
    RecordId::parse(text).unwrap()
}

/// The plaintext of `connections/v1` of a service account key connection `id` that uses the key
/// `key`: the record of version 2 without the members version 2 adds.
fn connection_v1(id: &str, key: &str) -> Value {
    let mut record = ConnectionRecord::new(
        record_id(id),
        format!("Key {id}"),
        String::from("demo-project"),
        Method::ServiceAccountKey,
        Environment::Development,
        Some(String::from("deploy@demo-project.iam.gserviceaccount.com")),
        Some(record_id(key)),
    );
    record.added = Some(1_766_102_400_000);
    let mut value = serde_json::to_value(&record).unwrap();
    for member in [
        "projectNumber",
        "addedResources",
        "resourceSet",
        "readOnlyResources",
        "skipSingleConfirmation",
        "automaticCounts",
    ] {
        value.as_object_mut().unwrap().remove(member);
    }
    value
}

/// A service account key as `credentials/v1` holds it: no ID, as M1 wrote it.
fn key_v1() -> CredentialRecord {
    CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord {
        id: None,
        client_email: String::from("deploy@demo-project.iam.gserviceaccount.com"),
        project_id: String::from("demo-project"),
        key_id: None,
        sealed_key: Secret::new(SecretBytes::new(b"synthetic-sealed-key".to_vec())),
    })
}

/// Writes 1 into `_meta/g1/format`, sealed as the store seals it with the device key of `data`:
/// what the store of an M1 build holds.
fn set_format_1(data: &Path) {
    block_on(async {
        let kv = RedbStore::open(data.join("store"), logger()).await.unwrap();
        let keys = DesktopKeyProtector::new(
            FileKeychain::new(data.join(TEST_KEY_FILE)),
            Arc::new(OsRandom),
        );
        let key = OwnRecord::Format.key(1);
        let mut nonce = [0_u8; NONCE_LEN];
        OsRandom.fill(&mut nonce).unwrap();
        let sealed = keys
            .seal(
                KeyId::Meta { generation: 1 },
                nonce,
                &1_u32.to_be_bytes(),
                &associated_data(META_FAMILY, &key, META_SCHEMA),
            )
            .await
            .unwrap();
        kv.write(WriteBatch::new().put(RECORDS, key.into_bytes(), envelope(&nonce, &sealed)))
            .await
            .unwrap();
        kv.close();
    });
}

/// LOC-070, LOC-072, LOC-022: a store of format 1 whose connections and credentials are at
/// version 1, as an M1 build left it, is opened by this build's CLI, which holds the instance
/// lock: it makes the copy, writes format 2 and migrates both families, and the CLI lists the
/// connections; a key named by a connection takes that connection's ID, a key no connection
/// names is migrated without one; the copy is removed at the next open.
#[test]
fn an_m1_store_is_brought_to_format_2_and_migrated_by_the_cli() {
    covers!(E: "LOC-070", "LOC-022");
    let machine = Machine::new("cli-m1-store");
    let data = machine.data();
    machine.ok(
        "settings.set",
        &json!({"key": "appearance.theme", "value": "dark"}),
    );
    // An M1 build writes two connections sharing a key, and a key no connection names.
    with_families(
        &data,
        &[SETTINGS, ConnectionsV1::SPEC, CredentialsV1::SPEC],
        async |store| {
            for (id, key) in [
                (KEY_CONNECTION, SHARED_KEY),
                (SECOND_KEY_CONNECTION, SHARED_KEY),
            ] {
                store
                    .put::<ConnectionsV1>(record_id(id).record_key(), connection_v1(id, key))
                    .await
                    .unwrap();
            }
            for key in [SHARED_KEY, ORPHAN_KEY] {
                store
                    .put::<CredentialsV1>(record_id(key).record_key(), key_v1())
                    .await
                    .unwrap();
            }
        },
    );
    set_format_1(&data);
    let copy = data.join("store").join("premigration");
    assert!(!copy.exists());

    let listed = machine.connections();
    let mut ids: Vec<&str> = listed
        .iter()
        .map(|connection| connection["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, [KEY_CONNECTION, SECOND_KEY_CONNECTION]);
    assert!(copy.is_dir(), "the copy is made before format 2 is written");

    let (format, shared, orphan, connection) = with_families(&data, &M1_FAMILIES, async |store| {
        assert!(matches!(
            store.status("connections"),
            FamilyStatus::Ready { generation: 2, .. }
        ));
        assert!(matches!(
            store.status("credentials"),
            FamilyStatus::Ready { generation: 2, .. }
        ));
        let key = async |id: &str| match store
            .get::<Credentials>(&record_id(id).record_key())
            .await
            .unwrap()
        {
            Found::Present(CredentialRecord::ServiceAccountKey(key)) => key.id,
            _ => panic!("the key is not there"),
        };
        let shared = key(SHARED_KEY).await;
        let orphan = key(ORPHAN_KEY).await;
        let connection = match store
            .get::<Connections>(&record_id(KEY_CONNECTION).record_key())
            .await
            .unwrap()
        {
            Found::Present(connection) => connection,
            _ => panic!("the connection is not there"),
        };
        (store.format(), shared, orphan, connection)
    });
    assert_eq!(format, 2);
    assert_eq!(shared, Some(record_id(SHARED_KEY)));
    assert_eq!(orphan, None);
    assert_eq!(connection.credential, Some(record_id(SHARED_KEY)));
    assert_eq!(connection.project_number, None);
    assert!(connection.resource_set.is_empty());
    assert!(!connection.skip_single_confirmation && !connection.automatic_counts);
    assert!(!copy.exists(), "removed once the migrated store opened");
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
