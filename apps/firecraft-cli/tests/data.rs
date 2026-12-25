//! End-to-end tests of the settings and local-data commands through the built CLI binary
//! (LOC-040, LOC-042, LOC-045, LOC-016, SEC-092, ARC-033, ARC-045, LOC-017).
//!
//! These tests run only on a build with the test-only `testkit` feature (see `Cargo.toml`): such
//! a build keeps the store in the folder that `FIRECRAFT_TEST_DATA_DIR` names and its device key
//! in a file there, never in the user's data folder or the system keychain. Each test makes its
//! own temporary folder for that, and points the variables that locate the user's folders at it
//! as well.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;

use firecraft_platform_native::store_setup::{FileKeychain, TEST_DATA_VARIABLE, TEST_KEY_FILE};
use firecraft_platform_native::{
    DesktopKeyProtector, FileInstanceLock, OsRandom, RedbStore, SystemClock,
};
use firecraft_ports::{Clock, InstanceLock, KeyRange, KvStore, Logger, RingBufferSink};
use firecraft_store::activity::{self, SnapshotsRemoved, UndoSnapshots};
use firecraft_store::{
    CONNECTIONS, FAMILIES, Family, FamilySpec, Fencing, M1_FAMILIES, RecordKey, Store,
};
use firecraft_testkit::kv::block_on;
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

/// A data folder of the test's own.
fn folder() -> TempDir {
    TempDir::new("firecraft-cli-data").unwrap()
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test starts the CLI it tests"
)]
fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(args)
        .env(TEST_DATA_VARIABLE, home)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env_remove("FIRECRAFT_CLI_CRASH_TEST")
        .output()
        .expect("the CLI runs")
}

/// Runs `id` with `params`, and `--confirm` when given; the parameters go through a file, as a
/// settings file's contents would.
fn run(home: &Path, id: &str, params: &Value, confirm: Option<&str>) -> Output {
    let file = home.join(format!("params-{id}.json"));
    std::fs::write(&file, params.to_string()).unwrap();
    let file = file.to_string_lossy().into_owned();
    let mut args = vec!["run", id, "--params-file", &file];
    if let Some(confirm) = confirm {
        args.extend(["--confirm", confirm]);
    }
    let output = cli(home, &args);
    std::fs::remove_file(&file).unwrap();
    output
}

fn ok(output: &Output) -> Value {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn failed(output: &Output) -> Value {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].clone()
}

fn fact<'a>(error: &'a Value, name: &str) -> Option<&'a Value> {
    error["facts"]
        .as_array()?
        .iter()
        .find(|fact| fact["name"] == name)
        .map(|fact| &fact["value"])
}

fn set(home: &Path, key: &str, value: Value) {
    ok(&run(
        home,
        "settings.set",
        &json!({"key": key, "value": value}),
        None,
    ));
}

fn get(home: &Path) -> Value {
    ok(&run(home, "settings.get", &json!({}), None))
}

/// Every file under `dir`, relative to it.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path.strip_prefix(dir).unwrap().to_path_buf());
            }
        }
    }
    found.sort();
    found
}

fn logger() -> Logger {
    Logger::new(
        Arc::new(RingBufferSink::default()),
        Arc::new(SystemClock::new()),
    )
}

/// A connection record as JSON: the connection packages own the record type.
struct AnyConnection;

impl Family for AnyConnection {
    const SPEC: FamilySpec = CONNECTIONS;
    type Record = Value;
}

/// Opens the store of `home` in this process, as the CLI does, to put records that no command
/// writes yet, or to look at what is stored.
fn with_store<T>(home: &Path, work: impl AsyncFnOnce(&mut Store, &RedbStore) -> T) -> T {
    block_on(async {
        let kv = RedbStore::open(home.join("store"), logger()).await.unwrap();
        let kv = Arc::new(kv);
        let keys = DesktopKeyProtector::new(
            FileKeychain::new(home.join(TEST_KEY_FILE)),
            Arc::new(OsRandom),
        );
        let mut store = Store::open(
            firecraft_store::Ports {
                kv: kv.clone(),
                keys: Arc::new(keys),
                random: Arc::new(OsRandom),
                clock: Arc::new(firecraft_platform_native::SystemClock::new()),
            },
            &M1_FAMILIES,
            Fencing::Exclusive,
        )
        .await
        .unwrap();
        let result = work(&mut store, &kv).await;
        drop(store);
        kv.close();
        result
    })
}

/// How many entries the store of `home` holds, read without its key.
fn stored_entries(home: &Path) -> usize {
    block_on(async {
        let kv = RedbStore::open(home.join("store"), logger()).await.unwrap();
        let entries = kv
            .scan(
                firecraft_store::layout::RECORDS,
                KeyRange::all(),
                usize::MAX,
            )
            .await
            .unwrap()
            .len();
        kv.close();
        entries
    })
}

/// What needs no store opens none: the data folder stays empty (LOC-017).
#[test]
fn commands_that_need_no_store_open_nothing() {
    covers!(E: "LOC-017");
    let home = folder();
    ok(&cli(home.path(), &["run", "app.info"]));
    ok(&cli(home.path(), &["commands", "list", "--json"]));
    assert_eq!(cli(home.path(), &["--version"]).status.code(), Some(0));
    assert_eq!(cli(home.path(), &["launch"]).status.code(), Some(2));
    assert_eq!(
        cli(home.path(), &["run", "settings.get", "--params", "{"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(files_under(home.path()), Vec::<PathBuf>::new());
    // The first command that needs the store makes it, in the test's folder only.
    get(home.path());
    let made = files_under(home.path());
    assert!(made.contains(&PathBuf::from(TEST_KEY_FILE)), "{made:?}");
    assert!(
        made.iter()
            .all(|file| file == Path::new(TEST_KEY_FILE) || file.starts_with("store"))
    );
}

/// Settings exported from one store and imported into an empty one are the same settings
/// (LOC-040, LOC-045).
#[test]
fn settings_exported_and_imported_into_an_empty_store_are_the_same() {
    covers!(E: "LOC-040", "LOC-045");
    let first = folder();
    set(first.path(), "appearance.theme", json!("dark"));
    set(first.path(), "behavior.emulator_hub_port", json!(9400));
    let exported = ok(&run(first.path(), "settings.export", &json!({}), None));
    let contents = exported["contents"].as_str().unwrap();
    let file: Value = serde_json::from_str(contents).unwrap();
    assert_eq!(file["firecraft"], "settings");
    assert_eq!(file["formatVersion"], 2);

    let second = folder();
    let preview = ok(&run(
        second.path(),
        "settings.import",
        &json!({"contents": contents, "sections": ["settings"]}),
        None,
    ));
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["changes"].as_array().unwrap().len(), 2);
    assert_eq!(get(second.path())["settings"][0]["value"], "system");
    ok(&run(
        second.path(),
        "settings.import",
        &json!({"contents": contents, "sections": ["settings"], "apply": true}),
        None,
    ));
    assert_eq!(get(second.path()), get(first.path()));

    // A newer file is refused with its version and changes nothing.
    let newer = failed(&run(
        second.path(),
        "settings.import",
        &json!({"contents": r#"{"firecraft":"settings","formatVersion":3}"#,
                "sections": ["settings"], "apply": true}),
        None,
    ));
    assert_eq!(newer["code"], "settings.file.newer");
    assert_eq!(fact(&newer, "found"), Some(&json!(3)));
}

/// A settings file that cannot be imported is refused through the CLI with the category
/// `invalid_input` and the code that says why, and the saved settings are as they were: a file
/// that is not JSON, a file of another kind, and a file whose setting has a value of the wrong
/// type (QA-032, LOC-040, SEC-061).
#[test]
fn a_refused_settings_import_changes_nothing() {
    covers!(E: "QA-032", "LOC-040");
    let home = folder();
    set(home.path(), "appearance.theme", json!("dark"));
    let before = get(home.path());
    let exported = ok(&run(home.path(), "settings.export", &json!({}), None));
    for (contents, code) in [
        ("{\"firecraft\": \"settings\", ", "settings.file.not_json"),
        (
            r#"{"firecraft":"other","formatVersion":1}"#,
            "settings.file.other_kind",
        ),
        (
            r#"{"firecraft":"settings","formatVersion":1,"settings":{"appearance.theme":7}}"#,
            "settings.invalid_value",
        ),
    ] {
        let refused = failed(&run(
            home.path(),
            "settings.import",
            &json!({"contents": contents, "sections": ["settings"], "apply": true}),
            None,
        ));
        assert_eq!(refused["category"], "invalid_input", "{refused}");
        assert_eq!(refused["code"], code, "{refused}");
        assert_eq!(get(home.path()), before, "{code}");
    }
    let again = ok(&run(home.path(), "settings.export", &json!({}), None));
    assert_eq!(again["contents"], exported["contents"]);
}

/// Clearing one family leaves the others; without the family's name as confirmation nothing is
/// cleared (LOC-042, SEC-124).
#[test]
fn clearing_one_family_leaves_the_others() {
    covers!(E: "LOC-042");
    let home = folder();
    set(home.path(), "appearance.theme", json!("dark"));
    with_store(home.path(), async |store, _| {
        store
            .put::<AnyConnection>(
                RecordKey::Natural(b"00000000-0000-4000-8000-000000000001".to_vec()),
                json!({"name": "demo-project"}),
            )
            .await
            .unwrap();
    });
    let refused = failed(&run(
        home.path(),
        "data.clear",
        &json!({"family": "connections"}),
        None,
    ));
    assert_eq!(refused["code"], "command.confirmation_required");
    assert_eq!(fact(&refused, "confirm"), Some(&json!(["connections"])));
    let wrong = failed(&run(
        home.path(),
        "data.clear",
        &json!({"family": "connections"}),
        Some("settings"),
    ));
    assert_eq!(wrong["code"], "command.confirmation_required");
    let summary = ok(&run(home.path(), "data.summary", &json!({}), None));
    assert_eq!(summary["families"][1]["records"], 1);

    let cleared = ok(&run(
        home.path(),
        "data.clear",
        &json!({"family": "connections"}),
        Some("connections"),
    ));
    assert_eq!(cleared["removed"], 1);
    let summary = ok(&run(home.path(), "data.summary", &json!({}), None));
    assert_eq!(summary["families"][1]["records"], 0);
    assert_eq!(summary["families"][0]["records"], 1);
    assert_eq!(get(home.path())["settings"][0]["value"], "dark");
    let left = with_store(home.path(), async |store, _| {
        store.list::<AnyConnection>().await.unwrap().records.len()
    });
    assert_eq!(left, 0);
}

/// Opens the store of `home` with every family of this build, to write records of M2 that no
/// command writes yet.
fn with_every_family<T>(home: &Path, work: impl AsyncFnOnce(&mut Store) -> T) -> T {
    block_on(async {
        let kv = Arc::new(RedbStore::open(home.join("store"), logger()).await.unwrap());
        let keys = DesktopKeyProtector::new(
            FileKeychain::new(home.join(TEST_KEY_FILE)),
            Arc::new(OsRandom),
        );
        let mut store = Store::open(
            firecraft_store::Ports {
                kv: kv.clone(),
                keys: Arc::new(keys),
                random: Arc::new(OsRandom),
                clock: Arc::new(SystemClock::new()),
            },
            &FAMILIES,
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

/// Clearing the undo snapshots needs the family's name as confirmation, says that nothing they
/// name can be undone, and marks the entries that named them "deleted" in the same batch
/// (LOC-042, JOB-139).
#[test]
fn clearing_the_undo_snapshots_marks_their_entries_after_the_confirmation() {
    covers!(E: "LOC-042", "JOB-139");
    let home = folder();
    set(home.path(), "appearance.theme", json!("dark"));
    let entry = json!({
        // The program goes by the clock of the system, and deletes an entry that is too old.
        "time": SystemClock::new().now_utc().millis_since_epoch(),
        "connectionId": "00000000-0000-4000-8000-000000000001",
        "connectionName": "Demo",
        "environment": "development",
        "projectId": "demo-project",
        "projectNumber": null,
        "databaseId": "(default)",
        "principal": null,
        "instance": "1",
        "command": "firestore.documents.update",
        "effect": "write",
        "parameters": "{}",
        "targets": [],
        "targetCount": 1,
        "snapshots": [],
        "intended": [],
        "hashRule": null,
        "outcome": null,
        "counts": null,
        "snapshotsRemoved": null,
    });
    let snapshot = json!({
        "entry": 0,
        "connectionId": "00000000-0000-4000-8000-000000000001",
        "databaseId": "(default)",
        "path": "items/a",
        "before": null,
    });
    with_every_family(home.path(), async |store| {
        let entry = serde_json::from_value(entry).unwrap();
        let snapshots = vec![
            serde_json::from_value(snapshot.clone()).unwrap(),
            serde_json::from_value(snapshot).unwrap(),
        ];
        activity::begin(store, entry, snapshots).await.unwrap();
    });
    let refused = failed(&run(
        home.path(),
        "data.clear",
        &json!({"family": "undo_snapshots"}),
        None,
    ));
    assert_eq!(refused["code"], "command.confirmation_required");
    assert_eq!(fact(&refused, "confirm"), Some(&json!(["undo_snapshots"])));
    assert_eq!(fact(&refused, "undo_lost"), Some(&json!(true)));
    let left = with_every_family(home.path(), async |store| {
        store.list::<UndoSnapshots>().await.unwrap().records.len()
    });
    assert_eq!(left, 2, "nothing is cleared unconfirmed");

    let cleared = ok(&run(
        home.path(),
        "data.clear",
        &json!({"family": "undo_snapshots"}),
        Some("undo_snapshots"),
    ));
    assert_eq!(cleared["family"], "undo_snapshots");
    let (snapshots, entries) = with_every_family(home.path(), async |store| {
        (
            store.list::<UndoSnapshots>().await.unwrap().records.len(),
            activity::entries(store).await.unwrap(),
        )
    });
    assert_eq!(snapshots, 0);
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].1.snapshots_removed,
        Some(SnapshotsRemoved::Deleted)
    );
    assert_eq!(get(home.path())["settings"][0]["value"], "dark");
}

/// Erasing everything leaves no record, no key, no database file and no log file, and only with
/// the word `erase` as confirmation; the next command starts a new store (SEC-092, LOC-042,
/// SEC-043).
#[test]
fn erasing_everything_leaves_no_record_and_no_key() {
    covers!(E: "SEC-092", "LOC-042", "SEC-043");
    let home = folder();
    set(home.path(), "appearance.theme", json!("dark"));
    let key = home.path().join(TEST_KEY_FILE);
    assert!(key.exists());
    let before = stored_entries(home.path());
    let refused = failed(&run(home.path(), "data.erase_all", &json!({}), Some("yes")));
    assert_eq!(refused["code"], "command.confirmation_required");
    assert_eq!(fact(&refused, "confirm"), Some(&json!(["erase"])));
    assert!(key.exists());
    assert_eq!(stored_entries(home.path()), before);

    let erased = ok(&run(
        home.path(),
        "data.erase_all",
        &json!({}),
        Some("erase"),
    ));
    assert_eq!(erased["removed"], json!(before));
    assert!(!key.exists(), "the device key is gone");
    let store = home.path().join("store");
    assert!(
        !store.join("firecraft.redb").exists(),
        "the database file is gone"
    );
    assert!(!store.join("premigration").exists());
    // What is left is the instance lock alone, which stays (SEC-092); no log file either.
    let left = files_under(home.path());
    assert!(
        left.iter().all(|file| file
            .file_name()
            .is_some_and(|name| name == "firecraft.lock")),
        "{left:?}"
    );
    // The next start is a first start, with a new store.
    assert_eq!(get(home.path())["settings"][0]["value"], "system");
    assert!(store.join("firecraft.redb").exists());
    assert!(key.exists(), "with a new key");
}

/// A store whose key is gone is reported with the cause, left untouched, and can be erased
/// (LOC-016, SEC-092).
#[test]
fn a_store_whose_key_is_gone_is_reported_and_erased_on_request() {
    covers!(E: "LOC-016");
    let home = folder();
    set(home.path(), "appearance.theme", json!("dark"));
    std::fs::remove_file(home.path().join(TEST_KEY_FILE)).unwrap();
    let before = stored_entries(home.path());
    let error = failed(&run(home.path(), "settings.get", &json!({}), None));
    assert_eq!(error["code"], "store.unavailable");
    assert_eq!(fact(&error, "state"), Some(&json!("key_unreadable")));
    assert_eq!(fact(&error, "cause"), Some(&json!("store.key.not_found")));
    assert_eq!(stored_entries(home.path()), before, "nothing was changed");
    assert!(!home.path().join(TEST_KEY_FILE).exists(), "no key was made");
    ok(&run(
        home.path(),
        "data.erase_all",
        &json!({}),
        Some("erase"),
    ));
    assert_eq!(get(home.path())["settings"][0]["value"], "system");
}

/// While another instance holds the store, a command that needs it fails at once and says so
/// (ARC-045): the conflict of QA-032 that a user meets in M1.
#[test]
fn a_command_fails_at_once_while_another_instance_holds_the_store() {
    covers!(E: "ARC-045", "QA-032");
    let home = folder();
    get(home.path());
    let lock = FileInstanceLock::new(home.path().join("store"), logger());
    let guard = block_on(lock.try_acquire())
        .unwrap()
        .expect("the lock is free");
    let error = failed(&run(home.path(), "settings.get", &json!({}), None));
    assert_eq!(error["code"], "store.unavailable");
    assert_eq!(fact(&error, "state"), Some(&json!("held_elsewhere")));
    drop(guard);
    get(home.path());
}

/// The test-only write command is refused by the safety policy before its body runs (ARC-033,
/// QA-057): the connection it names is not a saved one, so whether it is read-only cannot be
/// told. The policy reads the saved connections to learn that, as every command that needs the
/// store does, so the run leaves the store it opened and nothing else.
#[test]
fn the_safety_policy_refuses_the_test_write_command_in_the_binary() {
    covers!(E: "ARC-033");
    let home = folder();
    let error = failed(&run(
        home.path(),
        "testkit.probes.write",
        &json!({"connection": "demo"}),
        None,
    ));
    assert_eq!(error["code"], "safety.unknown_connection");
    assert_eq!(fact(&error, "rule"), Some(&json!("read_only")));
    let read = failed(&run(
        home.path(),
        "testkit.probes.write",
        &json!({"connection": "demo"}),
        None,
    ));
    assert_eq!(
        read["code"], "safety.unknown_connection",
        "the same from an existing store"
    );
    let summary = ok(&run(home.path(), "data.summary", &json!({}), None));
    for family in summary["families"].as_array().unwrap() {
        assert_eq!(family["records"], 0, "{family}");
    }
}

/// A passphrase exists in the browser alone until SEC-004: here every command that takes one is
/// refused as unsupported, before the store or its key is made, and the refusal repeats nothing
/// of what was given (ARC-022, SEC-129, SEC-040).
#[test]
fn the_passphrase_commands_are_unsupported_and_open_nothing() {
    covers!("ARC-022", "SEC-129", "SEC-040");
    const PASS: &str = "synthetic passphrase";
    let home = folder();
    assert_eq!(
        ok(&run(home.path(), "vault.status", &json!({}), None))["state"],
        "unsupported"
    );
    for (id, params) in [
        ("vault.unlock", json!({ "passphrase": PASS })),
        ("vault.passphrase.set", json!({ "passphrase": PASS })),
        (
            "vault.passphrase.change",
            json!({ "current_passphrase": PASS, "new_passphrase": PASS }),
        ),
        (
            "vault.passphrase.remove",
            json!({ "current_passphrase": PASS }),
        ),
        (
            "connections.save_credential",
            json!({
                "connection": "3c1d2e4f-0000-4000-8000-000000000001",
                "key": "{}",
                "passphrase": PASS,
            }),
        ),
    ] {
        let output = run(home.path(), id, &params, Some("remove"));
        let error = failed(&output);
        assert_eq!(error["code"], "vault.unsupported", "{id}: {error}");
        assert!(!String::from_utf8_lossy(&output.stderr).contains(PASS));
    }
    assert!(
        !home.path().join(TEST_KEY_FILE).exists(),
        "no device key was made"
    );
    let stores: Vec<PathBuf> = files_under(home.path())
        .into_iter()
        .filter(|file| {
            file.extension()
                .is_some_and(|extension| extension == "redb")
        })
        .collect();
    assert!(stores.is_empty(), "no store was made: {stores:?}");
}
