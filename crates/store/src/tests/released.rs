//! The released families' first migration (LOC-070, LOC-021, LOC-022, LOC-068) and store format 2
//! (LOC-072), from saved fixtures of M1 stores.
//!
//! The fixtures were written by the M1 code, before the record types changed, by the function
//! `write_m1_fixtures` below in the form it then had (the M1 types themselves, which `records::v1`
//! now keeps member for member). `the_fixtures_are_what_version_1_writes` writes them again with
//! the types of version 1 and finds the same bytes: the nonces come from the seeded fake `Random`
//! and every key from the fake key protector of device key 1, so the bytes are reproducible.

use firecraft_model::SecretBytes;
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{Rig, run};
use crate::errors::{FAMILY_NEEDS_MIGRATION, MIGRATION_STOPPED};
use crate::family::{FAMILIES, Family, FamilySpec, SETTINGS};
use crate::layout::{OwnRecord, RECORDS};
use crate::migrations;
use crate::records::v1::{ConnectionRecordV1, ConnectionsV1, CredentialsV1};
use crate::records::{
    ConnectionRecord, Connections, CredentialRecord, Credentials, EmulatorHost, EmulatorService,
    Environment, GcloudLocationRecord, GoogleSignInRecord, Method, OAuthClientRecord, RecordId,
    Secret, ServiceAccountKeyRecord, UserProject,
};
use crate::store::{Change, FamilyStatus, Fencing, Found, RecordKey, Stopped, Store};

/// A store an M1 build wrote: six connections of every method, two of them sharing a service
/// account key, a key no connection names, a `gcloud` location, a Google sign-in with its client,
/// and the settings record.
const CONNECTIONS_CREDENTIALS: &str =
    include_str!("../../tests/fixtures/connections-credentials-v1.json");

/// A store an M1 build wrote that holds the settings record and no connection.
const SETTINGS_ONLY: &str = include_str!("../../tests/fixtures/settings-only-v1.json");

/// The settings record as the store crate sees it: its JSON text (the engine declares its type).
struct SettingsJson;

impl Family for SettingsJson {
    const SPEC: FamilySpec = SETTINGS;
    type Record = serde_json::Value;
}

/// The families of an M1 build.
const M1: [FamilySpec; 3] = [SETTINGS, ConnectionsV1::SPEC, CredentialsV1::SPEC];

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn id(text: &str) -> RecordId {
    RecordId::parse(text).unwrap()
}

/// The key named by the first two connections.
fn shared_key() -> RecordId {
    id("11111111-0000-4000-8000-000000000001")
}

/// The key no connection names.
fn orphan_key() -> RecordId {
    id("11111111-0000-4000-8000-000000000002")
}

fn entries_json(rig: &Rig) -> String {
    let entries: Vec<(String, String)> = rig
        .entries()
        .iter()
        .map(|(key, value)| (to_hex(key), to_hex(value)))
        .collect();
    serde_json::to_string_pretty(&entries).unwrap()
}

/// A store of `fixture`'s entries on device 1, which wrote it.
fn planted(fixture: &str) -> Rig {
    planted_in(Rig::new(), fixture)
}

/// [`planted`], in the store of `rig`.
fn planted_in(rig: Rig, fixture: &str) -> Rig {
    let rig = rig.on_device(1);
    let entries: Vec<(String, String)> = serde_json::from_str(fixture).unwrap();
    for (key, value) in entries {
        rig.kv.tamper(RECORDS, hex(&key), hex(&value));
    }
    rig
}

fn connection_v1(n: u32, method: Method, credential: Option<RecordId>) -> ConnectionRecordV1 {
    ConnectionRecordV1 {
        id: id(&format!("22222222-0000-4000-8000-00000000000{n}")),
        name: format!("Connection {n}"),
        project_id: String::from("demo-project"),
        method,
        environment: Environment::Development,
        read_only: false,
        principal: Some(String::from("someone@example.com")),
        credential,
        user_project: UserProject::ConnectionProject,
        emulators: Vec::new(),
        principal_label: None,
        group: None,
        position: n,
        colour: None,
        notes: String::new(),
        default_database: String::from("(default)"),
        request_concurrency: 8,
        added: None,
        last_used: None,
    }
}

fn key_v1(seed: &str) -> CredentialRecord {
    CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord {
        id: None,
        client_email: format!("{seed}@demo-project.iam.gserviceaccount.com"),
        project_id: String::from("demo-project"),
        key_id: Some(format!("{seed}-key-id")),
        sealed_key: Secret::new(SecretBytes::new(format!("sealed-{seed}").into_bytes())),
    })
}

fn the_connections_v1() -> Vec<ConnectionRecordV1> {
    let g1 = id("11111111-0000-4000-8000-000000000003");
    let s1 = id("11111111-0000-4000-8000-000000000004");
    let mut deploy = connection_v1(1, Method::ServiceAccountKey, Some(shared_key()));
    deploy.added = Some(1_766_102_400_000);
    deploy.last_used = Some(1_766_102_500_000);
    deploy.group = Some(String::from("Team"));
    deploy.colour = Some(3);
    deploy.notes = String::from("Synthetic notes");
    deploy.user_project = UserProject::Project(String::from("demo-billing"));
    let shared = connection_v1(2, Method::ServiceAccountKey, Some(shared_key()));
    let gcloud = connection_v1(3, Method::Gcloud, Some(g1));
    let mut pasted = connection_v1(4, Method::PastedToken, None);
    pasted.principal = None;
    pasted.principal_label = Some(String::from("Label"));
    pasted.environment = Environment::Staging;
    let mut emulator = connection_v1(5, Method::Emulator, None);
    emulator.environment = Environment::Local;
    emulator.principal = None;
    emulator.emulators = vec![EmulatorHost {
        service: EmulatorService::Firestore,
        host: String::from("127.0.0.1"),
        port: 8080,
        https: false,
    }];
    let mut google = connection_v1(6, Method::GoogleSignIn, Some(s1));
    google.user_project = UserProject::NoHeader;
    google.read_only = true;
    google.environment = Environment::Production;
    vec![deploy, shared, gcloud, pasted, emulator, google]
}

fn the_credentials_v1() -> Vec<(RecordId, CredentialRecord)> {
    let g1 = id("11111111-0000-4000-8000-000000000003");
    let s1 = id("11111111-0000-4000-8000-000000000004");
    let o1 = id("11111111-0000-4000-8000-000000000005");
    vec![
        (shared_key(), key_v1("deploy")),
        // Named by no connection, as an import that dropped a link can leave (SEC-065).
        (orphan_key(), key_v1("orphan")),
        (
            g1.clone(),
            CredentialRecord::GcloudLocation(GcloudLocationRecord {
                id: g1,
                location: String::from("/opt/gcloud/bin/gcloud"),
                real_path: String::from("/opt/gcloud/bin/gcloud"),
                owner: Some(501),
                mode: 0o755,
                size: 1024,
                modified: Some(String::from("1766102400000000000")),
            }),
        ),
        (
            s1.clone(),
            CredentialRecord::GoogleSignIn(GoogleSignInRecord {
                id: s1,
                client: o1.clone(),
                client_id: String::from("123-synthetic.apps.googleusercontent.com"),
                sub: String::from("1234567890"),
                email: String::from("someone@example.com"),
                scopes: vec![String::from(
                    "https://www.googleapis.com/auth/firebase.readonly",
                )],
                refresh_token: Secret::new(SecretBytes::new(b"synthetic-refresh".to_vec())),
            }),
        ),
        (
            o1.clone(),
            CredentialRecord::OAuthClient(OAuthClientRecord {
                id: o1,
                name: String::from("Synthetic client"),
                client_id: String::from("123-synthetic.apps.googleusercontent.com"),
                client_secret: Secret::new(SecretBytes::new(b"synthetic-secret".to_vec())),
            }),
        ),
    ]
}

fn settings_value() -> serde_json::Value {
    serde_json::json!({ "values": { "appearance.theme": "dark" } })
}

/// Writes the two fixtures as an M1 build did, with the families of version 1: the store of
/// connections and credentials, then the store of settings only.
fn write_m1_fixtures() -> (Rig, Rig) {
    let rig = Rig::new().on_device(1);
    let mut store = rig.open_with(&M1, Fencing::Exclusive).unwrap();
    let connections = the_connections_v1()
        .into_iter()
        .map(|record| Change::Put(record.id.record_key(), record))
        .collect();
    run(store.write::<ConnectionsV1>(connections)).unwrap();
    let credentials = the_credentials_v1()
        .into_iter()
        .map(|(id, record)| Change::Put(id.record_key(), record))
        .collect();
    run(store.write::<CredentialsV1>(credentials)).unwrap();
    run(store.put::<SettingsJson>(RecordKey::Natural(Vec::new()), settings_value())).unwrap();
    drop(store);

    let settings_only = Rig::new().on_device(1);
    let mut store = settings_only.open_with(&M1, Fencing::Exclusive).unwrap();
    run(store.put::<SettingsJson>(RecordKey::Natural(Vec::new()), settings_value())).unwrap();
    (rig, settings_only)
}

/// Turns a store this build wrote back into the format 1 that an M1 build wrote: what an M1
/// build creates, a store with no `highest` record and `1` in its format record.
fn as_format_1(rig: &Rig, store: &Store) {
    let meta = store.meta_generation();
    rig.plant_own(meta, &OwnRecord::Format, &1_u32.to_be_bytes());
    for (key, _) in rig.entries() {
        if key.starts_with(format!("_meta/g{meta}/highest/").as_bytes()) {
            rig.kv.tamper_remove(RECORDS, &key);
        }
    }
}

#[test]
#[ignore = "prints the fixtures of the released families as M1 wrote them; run by hand only"]
fn print_the_m1_fixtures() {
    let (both, settings_only) = write_m1_fixtures();
    println!("CONNECTIONS-CREDENTIALS\n{}", entries_json(&both));
    println!("SETTINGS-ONLY\n{}", entries_json(&settings_only));
}

/// The M1 fixtures are what the families of version 1 write, byte for byte, but for the
/// format, which this build writes as 2 into a store it creates and which is set back to 1 here,
/// as an M1 build wrote it.
#[test]
fn the_fixtures_are_what_version_1_writes() {
    covers!("LOC-021", "LOC-070");
    let fixture_of = |text: &str| -> Vec<(String, String)> { serde_json::from_str(text).unwrap() };
    let (both, settings_only) = write_m1_fixtures();
    for (rig, fixture) in [
        (&both, CONNECTIONS_CREDENTIALS),
        (&settings_only, SETTINGS_ONLY),
    ] {
        let written: Vec<(String, String)> = serde_json::from_str(&entries_json(rig)).unwrap();
        let expected = fixture_of(fixture);
        let format_key = to_hex(b"_meta/g1/format");
        assert_eq!(written.len(), expected.len());
        for ((key, value), (fixture_key, fixture_value)) in written.iter().zip(&expected) {
            assert_eq!(key, fixture_key);
            // The format record holds another number under another nonce; it is checked by
            // what it opens to below.
            if *key != format_key {
                assert_eq!(
                    value,
                    fixture_value,
                    "{}",
                    String::from_utf8_lossy(&hex(key))
                );
            }
        }
        let planted = planted(fixture);
        assert_eq!(
            planted.own_plaintext(1, &OwnRecord::Format),
            Some(vec![0, 0, 0, 1]),
            "an M1 build wrote format 1"
        );
    }
}

fn connections(store: &Store) -> Vec<ConnectionRecord> {
    let mut records: Vec<ConnectionRecord> = run(store.list::<Connections>())
        .unwrap()
        .records
        .into_iter()
        .map(|listed| listed.record)
        .collect();
    records.sort_by_key(|record| record.position);
    records
}

fn credentials(store: &Store) -> Vec<CredentialRecord> {
    run(store.list::<Credentials>())
        .unwrap()
        .records
        .into_iter()
        .map(|listed| listed.record)
        .collect()
}

/// Checks that `store` holds the fixture migrated: every connection as it was with the members
/// of version 2 at their defaults, every credential as it was, and each service account key with
/// the ID of the connection that names it, the one no connection names without one.
fn assert_migrated(store: &Store) {
    let expected: Vec<ConnectionRecord> = the_connections_v1()
        .into_iter()
        .map(ConnectionRecord::from)
        .collect();
    let found = connections(store);
    assert_eq!(found, expected);
    for record in &found {
        assert_eq!(record.project_number, None);
        assert!(record.added_resources.is_empty());
        assert!(record.resource_set.is_empty());
        assert!(record.read_only_resources.is_empty());
        assert!(!record.skip_single_confirmation);
        assert!(!record.automatic_counts);
    }
    let found = credentials(store);
    assert_eq!(found.len(), 5);
    for (credential_id, expected) in the_credentials_v1() {
        let Found::Present(record) =
            run(store.get::<Credentials>(&credential_id.record_key())).unwrap()
        else {
            panic!("{credential_id:?} is kept");
        };
        let expected_id = if credential_id == orphan_key() {
            None
        } else {
            Some(&credential_id)
        };
        // Every record holds its natural key (LOC-068), but the key no connection names.
        assert_eq!(record.id(), expected_id, "{credential_id:?}");
        // And nothing else changed: the plaintext is version 1's with `id` added.
        let mut plain: serde_json::Value =
            serde_json::from_slice(&Credentials::encode(&record).unwrap()).unwrap();
        if let Some(key) = plain
            .get_mut("serviceAccountKey")
            .and_then(serde_json::Value::as_object_mut)
        {
            key.remove("id");
        }
        let before: serde_json::Value =
            serde_json::from_slice(&Credentials::encode(&expected).unwrap()).unwrap();
        assert_eq!(plain, before, "{credential_id:?}");
    }
}

#[test]
fn the_m1_fixture_of_connections_and_credentials_migrates_to_version_2() {
    covers!("LOC-070", "LOC-021", "LOC-068", "LOC-072");
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let original = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    // Opening writes nothing while a family waits for its migration, whose first batch brings
    // the store to format 2 (LOC-072).
    assert_eq!(rig.entries(), original);
    assert_eq!(store.format(), 1);
    for id in ["connections", "credentials"] {
        assert_eq!(
            store.status(id),
            FamilyStatus::NeedsMigration { from: 1, to: 2 }
        );
    }
    assert_eq!(
        run(store.list::<Connections>()).err().unwrap().code(),
        FAMILY_NEEDS_MIGRATION
    );
    run(migrations::migrate(&mut store)).unwrap();
    assert_eq!(store.format(), 2);
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Format),
        Some(vec![0, 0, 0, 2])
    );
    for id in ["connections", "credentials"] {
        assert_eq!(
            store.status(id),
            FamilyStatus::Ready {
                generation: 2,
                interrupted: false
            }
        );
    }
    assert_migrated(&store);
    // A store of format 1 holds no family read in order: no `highest` record is written.
    assert!(
        !rig.keys_text()
            .iter()
            .any(|key| key.starts_with("_meta/g1/highest/"))
    );
    // Every record keeps its store key's suffix, which is the keyed hash of its ID (LOC-063).
    let suffixes = |entries: &[(Vec<u8>, Vec<u8>)], prefix: &str| -> Vec<String> {
        entries
            .iter()
            .filter_map(|(key, _)| {
                std::str::from_utf8(key)
                    .unwrap()
                    .strip_prefix(prefix)
                    .map(str::to_owned)
            })
            .collect()
    };
    for family in ["connections", "credentials"] {
        assert_eq!(
            suffixes(&rig.entries(), &format!("{family}/g2/")),
            suffixes(&original, &format!("{family}/g1/"))
        );
    }
    // The copy holds the store as M1 left it, until the migrated store has opened once.
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original));
    drop(store);
    let store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
    assert_migrated(&store);
    // Migrating again changes nothing.
    drop(store);
    let before = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    run(migrations::migrate(&mut store)).unwrap();
    assert_eq!(rig.entries(), before);
}

/// How many batches the migration of the fixture commits, uninterrupted, and after how many the
/// connections are switched to version 2.
fn batches() -> (usize, usize) {
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    let start = rig.kv.committed();
    run(store.migrate::<Connections>()).unwrap();
    let connections = rig.kv.committed() - start;
    run(migrations::migrate(&mut store)).unwrap();
    (rig.kv.committed() - start, connections)
}

/// Checks, after a start that follows a run cut short, that the copy made before the run holds
/// the store as the M1 build left it, of format 1 with connections and credentials at version 1,
/// for as long as the run has not finished; then finishes the run and checks that the copy is
/// still that one, and that it goes once the migrated store has been opened with nothing left
/// to migrate (LOC-021, LOC-022).
fn assert_the_m1_copy_is_kept_until_the_run_is_settled(
    rig: &Rig,
    original: &[(Vec<u8>, Vec<u8>)],
    cut: usize,
) {
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    let unsettled = ["connections", "credentials"].iter().any(|id| {
        store.next(id).is_some() || matches!(store.status(id), FamilyStatus::NeedsMigration { .. })
    });
    if unsettled {
        assert_eq!(
            rig.kv.backup_entries(RECORDS).as_deref(),
            Some(original),
            "cut after {cut}: the copy is the M1 store"
        );
    } else {
        // The run had finished: this start found nothing to migrate.
        assert_eq!(rig.kv.backup_entries(RECORDS), None, "cut after {cut}");
    }
    run(migrations::migrate(&mut store)).unwrap();
    assert_migrated(&store);
    assert_eq!(store.format(), 2);
    if unsettled {
        assert_eq!(
            rig.kv.backup_entries(RECORDS).as_deref(),
            Some(original),
            "cut after {cut}: the run that finished kept the first copy"
        );
    }
    drop(store);
    rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None, "cut after {cut}");
}

#[test]
fn an_interruption_after_any_batch_leaves_a_store_that_finishes_migrating() {
    covers!("LOC-070", "LOC-021", "LOC-022", "LOC-072");
    let (all, _) = batches();
    assert!(
        all >= 8,
        "two families of next, records, switch and deletion"
    );
    for cut in 0..all {
        let rig = planted(CONNECTIONS_CREDENTIALS);
        let original = rig.entries();
        let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
        rig.kv.cut_after(cut);
        assert!(
            run(migrations::migrate(&mut store)).is_err(),
            "cut after {cut}"
        );
        drop(store);
        rig.kv.restore();
        if cut == 0 {
            // Nothing was written: the store is as M1 left it, of format 1 (LOC-072).
            assert_eq!(rig.entries(), original, "cut after {cut}");
        } else {
            // The first batch wrote format 2 with the connections' `next` record.
            assert_eq!(
                rig.own_plaintext(1, &OwnRecord::Format),
                Some(vec![0, 0, 0, 2]),
                "cut after {cut}"
            );
        }
        assert_the_m1_copy_is_kept_until_the_run_is_settled(&rig, &original, cut);
    }
}

/// The same, when the run is stopped by an error instead of a crash: the program goes on, as the
/// app does after a migration that stopped, and writes through the same store before it ends;
/// the next start still finds the copy of the M1 store (LOC-021, LOC-022).
#[test]
fn an_error_after_any_batch_keeps_the_copy_made_before_the_run() {
    covers!("LOC-070", "LOC-021", "LOC-022");
    let (all, _) = batches();
    for cut in 0..all {
        let rig = planted(CONNECTIONS_CREDENTIALS);
        let original = rig.entries();
        let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
        rig.kv.cut_after(cut);
        assert!(
            run(migrations::migrate(&mut store)).is_err(),
            "cut after {cut}"
        );
        rig.kv.restore();
        run(store.put::<SettingsJson>(
            RecordKey::Natural(Vec::new()),
            serde_json::json!({"changed": cut}),
        ))
        .unwrap();
        drop(store);
        assert_the_m1_copy_is_kept_until_the_run_is_settled(&rig, &original, cut);
    }
}

/// An error of a port between the two families, here a failed scan as the credentials' migration
/// starts, keeps the copy: the connections' switch wrote the credentials' `next` record
/// (LOC-021, LOC-022).
#[test]
fn an_error_as_the_credentials_start_keeps_the_copy_of_the_m1_store() {
    covers!("LOC-021", "LOC-022", "LOC-070");
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let original = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    run(store.migrate::<Connections>()).unwrap();
    assert!(store.next("credentials").is_some());
    rig.kv.faults().fail_next(
        firecraft_ports::fakes::FakeKvStore::SCAN,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.io"),
        ),
    );
    assert!(run(migrations::migrate(&mut store)).is_err());
    assert_eq!(
        store
            .stopped("credentials")
            .map(|stopped| (stopped.code.as_str(), stopped.waits_for)),
        Some(("test.io", None)),
        "an error of a port is the credentials' own, not a wait for another family"
    );
    drop(store);
    assert_the_m1_copy_is_kept_until_the_run_is_settled(&rig, &original, 0);
}

/// The order is explicit: the credentials take their IDs from the connections, at version 2. The
/// connections' switch writes the credentials' `next` record, so a store left between the two
/// families' migrations keeps the copy of the M1 store and migrates the credentials at the next
/// start; and a build that migrates the credentials alone first is refused until the connections
/// are.
#[test]
fn the_credentials_are_migrated_after_the_connections_and_an_interruption_between_is_finished() {
    covers!("LOC-070", "LOC-021", "LOC-022");
    let (_, connections_batches) = batches();
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let original = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    // The connections are migrated in full; the next batch, the credentials' first, does not
    // commit.
    rig.kv.cut_after(connections_batches);
    assert!(run(migrations::migrate(&mut store)).is_err());
    drop(store);
    rig.kv.restore();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert!(matches!(
        store.status("connections"),
        FamilyStatus::Ready { generation: 2, .. }
    ));
    assert_eq!(
        store.status("credentials"),
        FamilyStatus::NeedsMigration { from: 1, to: 2 }
    );
    let next = store.next("credentials").unwrap();
    assert_eq!((next.generation, next.schema_version), (2, 2));
    // The copy is kept while the credentials need migrating, and it is the M1 store.
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original.clone()));
    run(migrations::migrate(&mut store)).unwrap();
    assert_migrated(&store);
    // The copy still holds the store just before the oldest migration not settled: the run's
    // first (LOC-022).
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original));

    // The credentials alone, before the connections: refused, and nothing is written.
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let original = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    let error = run(migrations::migrate_credentials(&mut store)).unwrap_err();
    assert_eq!(error.code(), FAMILY_NEEDS_MIGRATION);
    assert_eq!(rig.entries(), original);
}

/// A connection at version 2 that cannot be read makes the credentials wait, with their `next`
/// record kept, so that the copy stays and the next start goes on; once it is deleted, which
/// takes the copy that holds it too, the credentials are migrated (LOC-021, LOC-022, LOC-015,
/// LOC-073).
#[test]
fn the_credentials_wait_for_an_unreadable_connection_with_their_next_record_kept() {
    covers!("LOC-021", "LOC-022", "LOC-015", "LOC-070", "LOC-073");
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let original = rig.entries();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    run(store.migrate::<Connections>()).unwrap();
    let (key, mut value) = rig
        .entries()
        .into_iter()
        .find(|(key, _)| key.starts_with(b"connections/g2/"))
        .unwrap();
    value[20] ^= 1;
    rig.kv.tamper(RECORDS, key, value);
    assert_eq!(
        run(migrations::migrate(&mut store)).unwrap_err().code(),
        MIGRATION_STOPPED
    );
    assert_eq!(
        store.stopped("credentials"),
        Some(Stopped {
            code: MIGRATION_STOPPED,
            category: firecraft_model::Category::Conflict,
            waits_for: Some("connections"),
        })
    );
    assert_eq!(store.stopped("connections"), None);
    assert!(store.next("credentials").is_some());
    drop(store);
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original.clone()));
    assert!(run(migrations::migrate(&mut store)).is_err());
    let unreadable = run(store.unreadable::<Connections>()).unwrap();
    assert_eq!(unreadable.len(), 1);
    run(store.delete_unreadable::<Connections>(&unreadable[0])).unwrap();
    // Deleting a record set aside as unreadable is a deletion of saved data: the copy goes with
    // it (LOC-073).
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
    run(migrations::migrate(&mut store)).unwrap();
    assert_eq!(store.stopped("credentials"), None);
    assert_eq!(connections(&store).len(), 5);
    // The copy made for the migration that went on holds nothing of the record deleted.
    assert_ne!(rig.kv.backup_entries(RECORDS), Some(original));
}

/// A connection that cannot be read stops the connections' migration, and the credentials wait:
/// the unreadable connection may name a key, whose ID would otherwise be lost (LOC-015, LOC-021).
#[test]
fn an_unreadable_connection_stops_both_migrations_until_it_is_deleted() {
    covers!("LOC-070", "LOC-021", "LOC-015");
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let (key, mut value) = rig
        .entries()
        .into_iter()
        .find(|(key, _)| key.starts_with(b"connections/g1/"))
        .unwrap();
    value[20] ^= 1;
    rig.kv.tamper(RECORDS, key, value);
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(
        run(migrations::migrate(&mut store)).unwrap_err().code(),
        MIGRATION_STOPPED
    );
    assert_eq!(
        store.status("credentials"),
        FamilyStatus::NeedsMigration { from: 1, to: 2 }
    );
    // Each family keeps why it is not used, for the interface to show (LOC-021).
    assert_eq!(
        store.stopped("connections"),
        Some(Stopped {
            code: MIGRATION_STOPPED,
            category: firecraft_model::Category::Conflict,
            waits_for: None,
        })
    );
    assert_eq!(
        store.stopped("credentials"),
        Some(Stopped {
            code: FAMILY_NEEDS_MIGRATION,
            category: firecraft_model::Category::Conflict,
            waits_for: Some("connections"),
        })
    );
    assert_eq!(store.stopped("settings"), None);
    let unreadable = run(store.unreadable::<Connections>()).unwrap();
    assert_eq!(unreadable.len(), 1);
    run(store.delete_unreadable::<Connections>(&unreadable[0])).unwrap();
    run(migrations::migrate(&mut store)).unwrap();
    assert_eq!(store.stopped("connections"), None);
    assert_eq!(store.stopped("credentials"), None);
    assert_eq!(connections(&store).len(), 5);
    // Every key named by a readable connection holds its ID.
    for record in credentials(&store) {
        if let CredentialRecord::ServiceAccountKey(key) = &record {
            assert!(key.client_email.starts_with("orphan") || key.id.is_some());
        }
    }
}

/// Opening a store of format 1 whose migration is due writes nothing, not even the deletion of a
/// generation that no pointer names: the clean-up waits for the next start, so that the first
/// batch is the migration's, made once the copy is complete (LOC-072, LOC-022, LOC-066).
#[test]
fn opening_an_m1_store_to_migrate_writes_nothing_before_the_migration() {
    covers!("LOC-072", "LOC-022", "LOC-066");
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let (key, value) = rig
        .entries()
        .into_iter()
        .find(|(key, _)| key.starts_with(b"connections/g1/"))
        .unwrap();
    // A record of a generation no pointer names, as a rewrite that was cut short leaves one.
    let stray = [
        b"connections/g7/".as_slice(),
        &key[b"connections/g1/".len()..],
    ]
    .concat();
    rig.kv.tamper(RECORDS, stray.clone(), value);
    let original = rig.entries();
    let committed = rig.kv.committed();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(rig.kv.committed(), committed, "opening committed a batch");
    assert_eq!(rig.entries(), original);
    assert_eq!(store.format(), 1);
    run(migrations::migrate(&mut store)).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original));
    drop(store);
    rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert!(!rig.entries().iter().any(|(key, _)| *key == stray));
}

/// A replacement of the meta key made while the store is still of format 1 writes format 1
/// again: only a batch made once the copy is complete brings the store to format 2. On the web a
/// tab that finds no room under the meta key takes the store over by replacing it, before
/// anything else (ARC-045); on desktop the replacement can be asked for directly (LOC-072,
/// LOC-061, LOC-022).
#[test]
fn a_replacement_of_the_meta_key_before_the_copy_keeps_format_1() {
    covers!("LOC-072", "LOC-061", "LOC-022");
    let rig = planted_in(Rig::fenced(), CONNECTIONS_CREDENTIALS);
    rig.plant_own(
        1,
        &OwnRecord::Count,
        &(crate::layout::COUNT_BOUND - 4096).to_be_bytes(),
    );
    let mut store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(store.meta_generation(), 2);
    assert_eq!(store.format(), 1);
    assert_eq!(
        rig.own_plaintext(2, &OwnRecord::Format),
        Some(vec![0, 0, 0, 1])
    );
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
    let before = rig.entries();
    run(migrations::migrate(&mut store)).unwrap();
    // The copy is of the store as it stood, still of format 1.
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(before));
    assert_eq!(
        rig.own_plaintext(2, &OwnRecord::Format),
        Some(vec![0, 0, 0, 2])
    );

    let rig = planted(CONNECTIONS_CREDENTIALS);
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    run(store.replace_meta_key()).unwrap();
    assert_eq!(store.format(), 1);
    assert_eq!(
        rig.own_plaintext(2, &OwnRecord::Format),
        Some(vec![0, 0, 0, 1])
    );
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
}

#[test]
fn an_m1_store_that_holds_no_connection_is_of_format_2_once_opened() {
    covers!("LOC-072", "LOC-022");
    let rig = planted(SETTINGS_ONLY);
    let original = rig.entries();
    let store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(store.format(), 2);
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Format),
        Some(vec![0, 0, 0, 2])
    );
    // The copy was made before, and is kept until the store has opened once more.
    assert_eq!(rig.kv.backup_entries(RECORDS), Some(original.clone()));
    assert!(matches!(
        run(store.get::<SettingsJson>(&RecordKey::Natural(Vec::new()))).unwrap(),
        Found::Present(value) if value == settings_value()
    ));
    drop(store);
    let store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(store.format(), 2);
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
    // Only the format changed, with the meta count that covers its seal (LOC-012).
    let changed: Vec<String> = rig
        .entries()
        .into_iter()
        .filter(|entry| !original.contains(entry))
        .map(|(key, _)| String::from_utf8(key).unwrap())
        .collect();
    assert_eq!(changed, ["_meta/g1/count", "_meta/g1/format"]);

    // Interrupted before the format is written, the store stays of format 1 and is brought to
    // format 2 at the next open.
    let rig = planted(SETTINGS_ONLY);
    rig.kv.cut_after(0);
    assert!(rig.open_with(&FAMILIES, Fencing::Exclusive).is_err());
    rig.kv.restore();
    assert_eq!(rig.entries(), original);
    assert_eq!(
        rig.open_with(&FAMILIES, Fencing::Exclusive)
            .unwrap()
            .format(),
        2
    );
}

/// A store this build creates is of format 2, and one of format 1 written through this build's
/// own code is brought to format 2 by the first program that holds it, whatever families it was
/// opened with (LOC-072).
#[test]
fn a_store_this_build_creates_and_any_m1_store_are_of_format_2_once_opened() {
    covers!("LOC-072", "LOC-064");
    let rig = Rig::new();
    let store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    assert_eq!(store.format(), 2);
    assert_eq!(
        rig.own_plaintext(1, &OwnRecord::Format),
        Some(vec![0, 0, 0, 2])
    );
    as_format_1(&rig, &store);
    drop(store);
    for families in [&FAMILIES[..], &[SETTINGS][..], &[][..]] {
        let rig = rig.clone();
        let store = rig.open_with(families, Fencing::Exclusive).unwrap();
        assert_eq!(store.format(), 2);
        as_format_1(&rig, &store);
    }
    // On the web too, under the epoch the tab holds (ARC-045).
    let rig = Rig::fenced();
    let store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    as_format_1(&rig, &store);
    drop(store);
    let store = rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(store.format(), 2);
    assert!(rig.kv.backup_entries(RECORDS).is_some());
    drop(store);
    rig.open_with(&FAMILIES, Fencing::Epoch).unwrap();
    assert_eq!(rig.kv.backup_entries(RECORDS), None);
}

/// A copy that cannot be written leaves the store of format 1 and untouched: the format is not
/// changed without it (LOC-022, LOC-072).
#[test]
fn without_a_copy_the_store_keeps_its_format() {
    covers!("LOC-072", "LOC-022");
    let rig = planted(SETTINGS_ONLY);
    let original = rig.entries();
    rig.kv.faults().fail_next(
        firecraft_ports::fakes::FakeKvStore::MAKE_BACKUP,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.disk_full"),
        ),
    );
    assert_eq!(
        rig.open_with(&FAMILIES, Fencing::Exclusive)
            .unwrap_err()
            .code()
            .as_str(),
        "test.disk_full"
    );
    assert_eq!(rig.entries(), original);
}

/// A key saved from version 2 holds its own ID, which the keeper gives it (LOC-068).
#[test]
fn a_key_saved_now_holds_its_id() {
    covers!("LOC-068", "LOC-070");
    let rig = Rig::new();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    let keeper =
        crate::keeping::Keeper::new(&store, crate::keeping::CredentialHome::Vault).unwrap();
    let connection_id = id("22222222-0000-4000-8000-000000000009");
    let key_id = id("11111111-0000-4000-8000-000000000009");
    let mut connection = ConnectionRecord::new(
        connection_id.clone(),
        String::from("Deploy"),
        String::from("demo-project"),
        Method::ServiceAccountKey,
        Environment::Development,
        None,
        Some(key_id.clone()),
    );
    connection.position = 1;
    run(keeper.save(
        &mut store,
        &connection_id,
        connection,
        Some((key_id.clone(), key_v1("deploy"))),
    ))
    .unwrap();
    let Found::Present(record) = run(store.get::<Credentials>(&key_id.record_key())).unwrap()
    else {
        panic!("the key is kept");
    };
    assert_eq!(record.id(), Some(&key_id));
}

fn connection_v1_strategy() -> impl Strategy<Value = ConnectionRecordV1> {
    (
        1_u32..9,
        prop::sample::select(vec![
            Method::ServiceAccountKey,
            Method::Gcloud,
            Method::PastedToken,
            Method::Emulator,
            Method::GoogleSignIn,
        ]),
        prop::option::of("[a-z]{1,8}"),
        any::<bool>(),
        prop::option::of(1_u8..9),
        "[ -~]{0,16}",
        prop::option::of(0_i64..2_000_000_000_000),
    )
        .prop_map(|(n, method, group, read_only, colour, notes, added)| {
            let mut record = connection_v1(n, method, Some(shared_key()));
            record.group = group;
            record.read_only = read_only;
            record.colour = colour;
            record.notes = notes;
            record.added = added;
            record
        })
}

proptest! {
    #![proptest_config(config(256))]

    /// Version 1 read at version 2 changes nothing it held and gives the members of version 2
    /// their defaults; written at version 2 it reads back the same; and a plaintext of version 2
    /// is never taken for version 1 (LOC-070, LOC-068).
    #[test]
    fn a_connection_of_version_1_reads_at_version_2_with_the_defaults(
        record in connection_v1_strategy(),
    ) {
        covers!(P: "LOC-070", "LOC-068");
        let plaintext = serde_json::to_vec(&record).unwrap();
        let read = Connections::decode(1, &plaintext).unwrap();
        prop_assert_eq!(&read, &ConnectionRecord::from(record.clone()));
        let mut back = serde_json::to_value(&read).unwrap();
        let object = back.as_object_mut().unwrap();
        for member in ["addedResources", "resourceSet", "readOnlyResources"] {
            prop_assert_eq!(object.remove(member), Some(serde_json::json!([])));
        }
        for member in ["skipSingleConfirmation", "automaticCounts"] {
            prop_assert_eq!(object.remove(member), Some(serde_json::json!(false)));
        }
        prop_assert!(!object.contains_key("projectNumber"));
        prop_assert_eq!(back, serde_json::to_value(&record).unwrap());
        let written = Connections::encode(&read).unwrap();
        prop_assert_eq!(Connections::decode(2, &written), Some(read));
        prop_assert_eq!(Connections::decode(1, &written), None);
    }

    /// Wherever the migration of the fixture is cut, and the attempt that starts again cut once
    /// more, the store ends with every connection and credential, each key with its ID, and of
    /// format 2 (LOC-070, LOC-021, LOC-072).
    #[test]
    fn the_migration_of_the_fixture_survives_two_interruptions(
        first in 0_usize..16,
        second in prop::option::of(0_usize..16),
    ) {
        covers!(P: "LOC-070", "LOC-021", "LOC-072");
        let rig = planted(CONNECTIONS_CREDENTIALS);
        for cut in [Some(first), second].into_iter().flatten() {
            let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
            rig.kv.cut_after(cut);
            let _ = run(migrations::migrate(&mut store));
            drop(store);
            rig.kv.restore();
        }
        let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
        run(migrations::migrate(&mut store)).unwrap();
        assert_migrated(&store);
        prop_assert_eq!(store.format(), 2);
        prop_assert!(!rig.keys.nonce_reused());
    }
}

/// A store opened without the credentials family, as the session's is (SEC-076), migrates its
/// connections alone and leaves the family it does not know untouched (LOC-023).
#[test]
fn a_store_without_the_credentials_family_migrates_its_connections_alone() {
    covers!("LOC-070", "LOC-023");
    let rig = planted(CONNECTIONS_CREDENTIALS);
    let credentials_before: Vec<_> = rig
        .entries()
        .into_iter()
        .filter(|(key, _)| key.starts_with(b"credentials/"))
        .collect();
    let session = crate::keeping::families_for(crate::keeping::CredentialHome::Session);
    let mut store = rig.open_with(session, Fencing::Exclusive).unwrap();
    run(migrations::migrate(&mut store)).unwrap();
    assert_eq!(connections(&store).len(), 6);
    assert_eq!(store.format(), 2);
    let credentials_after: Vec<_> = rig
        .entries()
        .into_iter()
        .filter(|(key, _)| key.starts_with(b"credentials/"))
        .collect();
    assert_eq!(credentials_after, credentials_before);
    // A build that knows the family later migrates it, from the connections at version 2.
    drop(store);
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    run(migrations::migrate(&mut store)).unwrap();
    assert_migrated(&store);
}
