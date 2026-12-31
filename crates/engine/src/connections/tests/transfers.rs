//! Connections through the settings file, on the fakes of the ports: an export of a connection
//! of every method holds none of their secrets, an import adds, copies or replaces each
//! connection only as the user chose, the changes that need it are confirmed one by one, and an
//! import that cannot be saved whole keeps nothing (LOC-040, LOC-041, LOC-045, SEC-065).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use firecraft_model::{Category, Error, SecretBytes, UtcTime, text};
use firecraft_ports::fakes::{
    FakeClock, FakeKvStore, FakeLogSink, FakeRandom, FakeSpawner, block_on,
};
use firecraft_ports::{
    BoxFuture, InstanceGuard, KeyProtector, KeyRange, KvEntry, KvStore, Logger, Precondition,
    Table, WriteBatch, WriteOp,
};
use firecraft_store::layout::RECORDS;
use firecraft_store::records::{
    ConnectionRecord, Connections, CredentialRecord, Credentials, EmulatorHost,
    EmulatorService as StoredService, Environment, GcloudLocationRecord, GoogleSignInRecord,
    Method, OAuthClientRecord, RecordId, Secret,
};
use firecraft_store::{Fencing, M1_FAMILIES};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{ACCOUNT, Google, PASTED, WITH_VAULT, id_of, key_file, rig_with};
use crate::commands::settings::{IMPORT_CHOICE_REFUSED, IMPORT_CHOICE_UNKNOWN, IMPORT_UNCONFIRMED};
use crate::connections::transfer::{self, FileConnection, FileQuotaProject, FileTag};
use crate::store_tests::{Source, about, new_source};
use crate::{Caller, CredentialHome, Engine, Options, Ports, StorePorts, StoreSource, commands};

const GCLOUD_ID: &str = "3c1d2e4f-0000-4000-8000-000000000001";
const LOCATION_ID: &str = "3c1d2e4f-0000-4000-8000-000000000002";
const GOOGLE_ID: &str = "3c1d2e4f-0000-4000-8000-000000000003";
const SIGN_IN_ID: &str = "3c1d2e4f-0000-4000-8000-000000000004";
const CLIENT_ID: &str = "3c1d2e4f-0000-4000-8000-000000000005";
const EMULATOR_ID: &str = "3c1d2e4f-0000-4000-8000-000000000006";
const LOCATION: &str = "/opt/example-sdk/bin/gcloud";
const REFRESH: &str = "synthetic-refresh-token";
const CLIENT_SECRET: &str = "synthetic-client-secret";

fn id(text: &str) -> RecordId {
    RecordId::parse(text).unwrap()
}

/// Saves, as an earlier run would have, a `gcloud` connection with its confirmed location, a
/// Google sign-in connection with its sign-in and client, and an emulator connection.
fn seed(source: &Source) {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(3)),
        clock: Arc::new(FakeClock::default()),
    };
    let mut gcloud = ConnectionRecord::new(
        id(GCLOUD_ID),
        String::from("Demo gcloud"),
        String::from("demo-project"),
        Method::Gcloud,
        Environment::Staging,
        Some(String::from("user@example.com")),
        Some(id(LOCATION_ID)),
    );
    gcloud.position = 10;
    gcloud.added = Some(1_700_000_000_001);
    gcloud.last_used = Some(1_700_000_000_002);
    let mut google = ConnectionRecord::new(
        id(GOOGLE_ID),
        String::from("Demo sign-in"),
        String::from("demo-project"),
        Method::GoogleSignIn,
        Environment::Production,
        Some(String::from("someone@example.com")),
        Some(id(SIGN_IN_ID)),
    );
    google.position = 11;
    google.group = Some(String::from("Team"));
    let mut emulator = ConnectionRecord::new(
        id(EMULATOR_ID),
        String::from("Demo emulators"),
        String::from("demo-project"),
        Method::Emulator,
        Environment::Local,
        None,
        None,
    );
    emulator.position = 12;
    emulator.emulators = vec![EmulatorHost {
        service: StoredService::Firestore,
        host: String::from("127.0.0.1"),
        port: 8080,
        https: false,
    }];
    let credentials = vec![
        (
            id(LOCATION_ID),
            CredentialRecord::GcloudLocation(GcloudLocationRecord {
                id: id(LOCATION_ID),
                location: String::from(LOCATION),
                real_path: String::from(LOCATION),
                owner: None,
                mode: 0o755,
                size: 1,
                modified: None,
            }),
        ),
        (
            id(SIGN_IN_ID),
            CredentialRecord::GoogleSignIn(GoogleSignInRecord {
                id: id(SIGN_IN_ID),
                client: id(CLIENT_ID),
                client_id: String::from("demo-client.apps.example.test"),
                sub: String::from("1"),
                email: String::from("someone@example.com"),
                scopes: Vec::new(),
                refresh_token: Secret::new(SecretBytes::new(REFRESH.as_bytes().to_vec())),
            }),
        ),
        (
            id(CLIENT_ID),
            CredentialRecord::OAuthClient(OAuthClientRecord {
                id: id(CLIENT_ID),
                name: String::from("Demo client"),
                client_id: String::from("demo-client.apps.example.test"),
                client_secret: Secret::new(SecretBytes::new(CLIENT_SECRET.as_bytes().to_vec())),
            }),
        ),
    ];
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        for record in [gcloud, google, emulator] {
            store
                .put::<Connections>(record.id.record_key(), record)
                .await
                .unwrap();
        }
        for (key, credential) in credentials {
            store
                .put::<Credentials>(key.record_key(), credential)
                .await
                .unwrap();
        }
    })
    .unwrap();
}

/// Saves `records` in `source`'s store, as an earlier run would have.
fn put_connections(source: &Source, records: Vec<ConnectionRecord>) {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(5)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(async {
        let mut store = firecraft_store::Store::open(ports, &M1_FAMILIES, Fencing::Exclusive)
            .await
            .unwrap();
        for record in records {
            store
                .put::<Connections>(record.id.record_key(), record)
                .await
                .unwrap();
        }
    })
    .unwrap();
}

/// A store with a connection of every method, each with its credential, and the engine on it:
/// the key and the pasted token are added through their commands.
fn every_method() -> (super::Rig, String, String) {
    let source = new_source();
    seed(&source);
    let rig = rig_with(
        &source,
        &Google::knowing(&["demo-project", "demo-other"]),
        &WITH_VAULT,
    );
    let key = id_of(&rig.add_key(&json!({ "name": "Demo key" })));
    let token = id_of(&rig.add_token(&json!({ "name": "Demo token", "label": "my token" })));
    (rig, key, token)
}

fn exported(rig: &super::Rig) -> String {
    let exported = rig.run("settings.export", &json!({})).unwrap();
    exported["contents"].as_str().unwrap().to_owned()
}

fn import(rig: &super::Rig, contents: &str, extra: &Value) -> Result<Value, Error> {
    let mut params = json!({ "contents": contents, "sections": ["settings", "connections"] });
    super::merge(&mut params, extra);
    rig.run("settings.import", &params)
}

fn choices(pairs: &[(&str, &str)]) -> Value {
    Value::Array(
        pairs
            .iter()
            .map(|(id, choice)| json!({ "id": id, "choice": choice }))
            .collect(),
    )
}

fn listed<'a>(list: &'a [Value], id: &str) -> &'a Value {
    list.iter().find(|view| view["id"] == id).unwrap()
}

/// An export holds every saved connection in the user's order with what the user chose, and
/// none of the secrets of their credentials, no credential ID, no location of `gcloud`, no date
/// and no place in a list of this device (LOC-045, SEC-065, CON-027, CON-125, CON-129).
#[test]
fn an_export_holds_every_connection_and_nothing_of_their_credentials() {
    covers!("LOC-045", "SEC-065", "CON-027", "CON-125", "CON-129");
    let (rig, key, token) = every_method();
    let exported = rig.run("settings.export", &json!({})).unwrap();
    assert_eq!(exported["connections"], 5);
    let contents = exported["contents"].as_str().unwrap();
    let file: Value = serde_json::from_str(contents).unwrap();
    let names: Vec<&str> = file["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|connection| connection["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Demo gcloud",
            "Demo sign-in",
            "Demo emulators",
            "Demo key",
            "Demo token"
        ],
        "the user's order"
    );
    let methods: Vec<&str> = file["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|connection| connection["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "gcloud",
            "googleSignIn",
            "emulator",
            "serviceAccountKey",
            "pastedToken"
        ]
    );
    let credential_ids: Vec<String> = rig
        .list()
        .iter()
        .filter_map(|view| view["credential"].as_str().map(str::to_owned))
        .collect();
    assert!(credential_ids.len() >= 3, "{credential_ids:?}");
    let mut secrets = vec![
        PASTED.to_owned(),
        REFRESH.to_owned(),
        CLIENT_SECRET.to_owned(),
        LOCATION.to_owned(),
        String::from("example-sdk"),
        LOCATION_ID.to_owned(),
        SIGN_IN_ID.to_owned(),
        CLIENT_ID.to_owned(),
        String::from("demo-client.apps.example.test"),
        String::from("PRIVATE KEY"),
        String::from("1700000000001"),
        String::from("1700000000002"),
    ];
    secrets.extend(credential_ids);
    let pem = key_file(ACCOUNT, 11);
    let pem: Value = serde_json::from_str(&pem).unwrap();
    let body = pem["private_key"].as_str().unwrap();
    secrets.push(body.lines().nth(1).unwrap().to_owned());
    for secret in &secrets {
        assert!(
            !contents.contains(secret.as_str()),
            "{secret} is in the file"
        );
    }
    for member in [
        "credential",
        "added",
        "lastUsed",
        "position",
        "location",
        "token",
    ] {
        assert!(!contents.contains(&format!("\"{member}\"")), "{member}");
    }
    assert!(contents.contains(&key) && contents.contains(&token));
}

/// Imported into an empty store with `add`, each connection is saved with its ID, after the
/// saved ones in the file's order, and needs its credential as one whose credential cannot be
/// read does; none can send a request. A connection given no choice is left out and counted
/// (LOC-041, LOC-045).
#[test]
fn added_connections_need_their_credentials_and_one_without_a_choice_is_left_out() {
    covers!("LOC-041", "LOC-045", "SEC-065");
    let (from, key, token) = every_method();
    let contents = exported(&from);
    // A connection already saved here, with an ID of its own: this engine draws the same IDs
    // as the one that exported.
    let source = new_source();
    let existing = "3c1d2e4f-0000-4000-8000-0000000000aa";
    put_connections(
        &source,
        vec![ConnectionRecord::new(
            id(existing),
            String::from("Already here"),
            String::from("demo-project"),
            Method::PastedToken,
            Environment::Development,
            None,
            None,
        )],
    );
    let rig = rig_with(&source, &Google::knowing(&["demo-project"]), &WITH_VAULT);

    let preview = import(&rig, &contents, &json!({})).unwrap();
    assert_eq!(preview["applied"], false);
    let shown = preview["connections"].as_array().unwrap();
    assert_eq!(shown.len(), 5);
    for connection in shown {
        assert_eq!(
            connection["offered"],
            json!(["add", "skip"]),
            "{connection}"
        );
        assert!(connection["chosen"].is_null());
        assert!(connection["saved_name"].is_null());
    }
    assert_eq!(preview["left_out"], 5, "no default");
    assert_eq!(rig.list().len(), 1, "a preview saves nothing");

    let applied = import(
        &rig,
        &contents,
        &json!({
            "apply": true,
            "connections": choices(&[
                (GCLOUD_ID, "add"),
                (GOOGLE_ID, "add"),
                (EMULATOR_ID, "add"),
                (&key, "add"),
                (&token, "skip"),
            ]),
        }),
    )
    .unwrap();
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["added"], 4);
    assert_eq!(applied["left_out"], 1);
    assert_eq!(
        rig.stored("credentials"),
        0,
        "no credential comes with a connection"
    );
    let list = rig.list();
    let order: Vec<&str> = list
        .iter()
        .map(|view| view["id"].as_str().unwrap())
        .collect();
    assert_eq!(order, [existing, GCLOUD_ID, GOOGLE_ID, EMULATOR_ID, &key]);
    for id in [GCLOUD_ID, GOOGLE_ID, key.as_str()] {
        let view = listed(&list, id);
        assert_eq!(
            view["state"],
            json!({ "state": "credential_needed", "reason": "missing" }),
            "{view}"
        );
        assert!(view["credential"].is_null());
        assert_eq!(
            rig.run("connections.test", &json!({ "connection": id }))
                .unwrap_err()
                .code(),
            crate::connections::view::NOT_READY
        );
    }
    assert_eq!(listed(&list, GOOGLE_ID)["group"], "Team");
    assert_eq!(listed(&list, GOOGLE_ID)["environment"], "production");
    assert_eq!(
        listed(&list, GCLOUD_ID)["principal"]["shown"],
        "user@example.com"
    );
    // An emulator connection needs no credential.
    assert_eq!(listed(&list, EMULATOR_ID)["state"]["state"], "ready");

    // The key connection takes its key once that is confirmed: that the file names the account of
    // the key proves nothing (CON-101).
    let params = json!({ "connection": key, "key": key_file(ACCOUNT, 11) });
    let name = listed(&list, &key)["name"].as_str().unwrap().to_owned();
    let refused = rig.run("connections.set_credential", &params).unwrap_err();
    assert_eq!(refused.code(), crate::CONFIRMATION_REQUIRED);
    let supplied = rig
        .confirmed("connections.set_credential", &params, &name)
        .unwrap();
    assert_eq!(supplied["connection"]["state"]["state"], "ready");
    let tested = rig
        .run("connections.test", &json!({ "connection": key }))
        .unwrap();
    assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
}

/// A pasted-token connection is added asking for its token, as after a restart (CON-027).
#[test]
fn an_added_pasted_token_connection_asks_for_its_token() {
    covers!("LOC-041", "CON-027");
    let (from, _, token) = every_method();
    let contents = exported(&from);
    let rig = rig_with(
        &new_source(),
        &Google::knowing(&["demo-project"]),
        &WITH_VAULT,
    );
    import(
        &rig,
        &contents,
        &json!({ "apply": true, "connections": choices(&[(&token, "add")]) }),
    )
    .unwrap();
    let list = rig.list();
    let view = listed(&list, &token);
    assert_eq!(
        view["state"],
        json!({ "state": "credential_needed", "reason": "paste_token" })
    );
    assert_eq!(view["principal_label"], "my token");
}

/// A choice the connection does not take is refused before anything is saved: `add` for an ID
/// that is saved, `replace` or `copy` for one that is not, a choice for an ID the file does not
/// hold, or two for one (LOC-045, SEC-065).
#[test]
fn a_choice_a_connection_does_not_take_is_refused() {
    covers!("LOC-045", "SEC-065");
    let (rig, key, _) = every_method();
    let contents = exported(&rig);
    let before = rig.source.kv.entries(RECORDS);
    for (choices, code) in [
        (choices(&[(&key, "add")]), IMPORT_CHOICE_REFUSED),
        (
            choices(&[("3c1d2e4f-0000-4000-8000-0000000000ff", "add")]),
            IMPORT_CHOICE_UNKNOWN,
        ),
        (
            choices(&[(&key, "skip"), (&key, "copy")]),
            IMPORT_CHOICE_UNKNOWN,
        ),
        (
            json!([{ "id": key, "choice": "copy", "name": " " }]),
            IMPORT_CHOICE_REFUSED,
        ),
        (
            json!([{ "id": key, "choice": "skip", "name": "A" }]),
            IMPORT_CHOICE_REFUSED,
        ),
    ] {
        let refused = import(
            &rig,
            &contents,
            &json!({ "apply": true, "connections": choices }),
        )
        .unwrap_err();
        assert_eq!(refused.code(), code, "{choices}");
        assert_eq!(refused.category(), Category::InvalidInput);
    }
    let empty = rig_with(&new_source(), &Google::knowing(&[]), &WITH_VAULT);
    for choice in ["replace", "copy"] {
        let refused = import(
            &empty,
            &contents,
            &json!({ "apply": true, "connections": choices(&[(&key, choice)]) }),
        )
        .unwrap_err();
        assert_eq!(refused.code(), IMPORT_CHOICE_REFUSED, "{choice}");
        assert_eq!(
            refused.fact("item"),
            Some(firecraft_model::FactValue::Unsigned(4))
        );
    }
    assert_eq!(rig.source.kv.entries(RECORDS), before);
    assert!(empty.list().is_empty());
}

/// `copy` saves the file's connection with a new ID, the name given, after the saved ones and
/// with no credential; the saved one is left as it was (LOC-045).
#[test]
fn a_copy_gets_a_new_id_and_no_credential() {
    covers!("LOC-045", "LOC-041");
    let (rig, key, _) = every_method();
    let contents = exported(&rig);
    let copied = import(
        &rig,
        &contents,
        &json!({
            "apply": true,
            "connections": [{ "id": key, "choice": "copy", "name": "Demo key (copy)" }],
        }),
    )
    .unwrap();
    assert_eq!(copied["copied"], 1);
    assert_eq!(copied["left_out"], 4);
    let list = rig.list();
    assert_eq!(list.len(), 6);
    let copy = list.last().unwrap();
    assert_ne!(copy["id"], key.as_str());
    assert_eq!(copy["name"], "Demo key (copy)");
    assert_eq!(copy["state"]["state"], "credential_needed");
    assert_eq!(listed(&list, &key)["state"]["state"], "ready");
}

/// An export leaves out an account that an import would refuse, one with a letter outside ASCII.
/// The same file read again keeps the link to the credential and the account; a file that names
/// another one still drops it (SEC-065).
#[test]
fn a_connection_keeps_its_credential_when_its_own_export_leaves_its_account_out() {
    covers!("SEC-065", "LOC-045");
    let (rig, key, _) = every_method();
    let account = "zo\u{eb}@example.com";
    let id = RecordId::parse(&key).unwrap();
    rig.with_store(async |store| {
        let found = store.list::<Connections>().await.unwrap().records;
        let held = found.into_iter().find(|held| held.record.id == id);
        let mut record = held.unwrap().record;
        record.principal = Some(account.to_owned());
        store
            .put::<Connections>(id.record_key(), record)
            .await
            .unwrap();
    });
    let rig = rig.restarted(&WITH_VAULT);
    let mut file: Value = serde_json::from_str(&exported(&rig)).unwrap();
    let all = file["connections"].as_array_mut().unwrap();
    let one = all
        .iter_mut()
        .find(|one| one["id"] == key.as_str())
        .unwrap();
    assert!(one["principal"].is_null(), "{one}");
    one["name"] = json!("Renamed");
    let replace = json!({ "apply": true, "connections": choices(&[(&key, "replace")]) });
    import(&rig, &file.to_string(), &replace).unwrap();
    let list = rig.list();
    let now = listed(&list, &key);
    assert_eq!(now["name"], "Renamed");
    assert_eq!(now["state"]["state"], "ready", "the same credential");
    assert_eq!(now["principal"]["shown"], account);

    let all = file["connections"].as_array_mut().unwrap();
    let one = all
        .iter_mut()
        .find(|one| one["id"] == key.as_str())
        .unwrap();
    one["principal"] = json!("other@example.com");
    let refused = import(&rig, &file.to_string(), &replace).unwrap_err();
    assert_eq!(refused.code(), IMPORT_UNCONFIRMED);
}

/// `replace` gives the saved connection the file's values. With the same method, project and
/// principal it keeps its credential; a change of the tag or the read-only state is applied only
/// when confirmed by its own key; a change of the project drops the credential link, which is
/// confirmed too, and the credential record itself stays (SEC-065, LOC-045, LOC-041).
#[test]
fn a_replace_applies_only_what_was_confirmed_and_drops_a_credential_only_when_confirmed() {
    covers!("SEC-065", "LOC-045", "LOC-041");
    let (rig, key, _) = every_method();
    let mut file: Value = serde_json::from_str(&exported(&rig)).unwrap();
    let index = file["connections"]
        .as_array()
        .unwrap()
        .iter()
        .position(|connection| connection["id"] == key.as_str())
        .unwrap();
    file["connections"][index]["name"] = json!("Renamed");
    file["connections"][index]["environment"] = json!("production");
    file["connections"][index]["readOnly"] = json!(true);
    let contents = file.to_string();
    let replace = json!({ "apply": true, "connections": choices(&[(&key, "replace")]) });

    let preview = import(
        &rig,
        &contents,
        &json!({ "connections": choices(&[(&key, "replace")]) }),
    )
    .unwrap();
    let shown = listed(preview["connections"].as_array().unwrap(), &key);
    assert_eq!(shown["offered"], json!(["skip", "replace", "copy"]));
    assert_eq!(shown["saved_name"]["shown"], "Demo key");
    let members: Vec<&str> = shown["differences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|difference| difference["member"].as_str().unwrap())
        .collect();
    assert_eq!(members, ["name", "environment", "read_only"]);
    assert!(shown["drops_credential"].is_null());

    let refused = import(&rig, &contents, &replace).unwrap_err();
    assert_eq!(refused.code(), IMPORT_UNCONFIRMED);
    assert_eq!(
        refused.fact("unconfirmed"),
        Some(firecraft_model::FactValue::Unsigned(2))
    );
    let mut half = replace.clone();
    half["confirmed"] = json!([format!("connection:{key}:environment")]);
    assert_eq!(
        import(&rig, &contents, &half).unwrap_err().code(),
        IMPORT_UNCONFIRMED
    );
    assert_eq!(
        listed(&rig.list(), &key)["name"],
        "Demo key",
        "nothing applied"
    );

    let mut confirmed = replace.clone();
    confirmed["confirmed"] = json!([
        format!("connection:{key}:environment"),
        format!("connection:{key}:read_only"),
    ]);
    let applied = import(&rig, &contents, &confirmed).unwrap();
    assert_eq!(applied["replaced"], 1);
    let list = rig.list();
    let now = listed(&list, &key);
    assert_eq!(now["name"], "Renamed");
    assert_eq!(now["environment"], "production");
    assert_eq!(now["read_only"], true);
    assert_eq!(now["state"]["state"], "ready", "the same credential");
    assert_eq!(
        rig.write_probe(&key).unwrap_err().code().as_str(),
        "safety.read_only"
    );

    // Another project: the link to the key is dropped once confirmed, and the key is kept.
    file["connections"][index]["projectId"] = json!("demo-other");
    let contents = file.to_string();
    let credentials = rig.stored("credentials");
    let refused = import(&rig, &contents, &replace).unwrap_err();
    assert_eq!(refused.code(), IMPORT_UNCONFIRMED);
    let mut dropping = replace.clone();
    dropping["confirmed"] = json!([format!("connection:{key}:credential")]);
    let applied = import(&rig, &contents, &dropping).unwrap();
    assert_eq!(applied["replaced"], 1);
    let list = rig.list();
    let now = listed(&list, &key);
    assert_eq!(now["project_id"], "demo-other");
    assert_eq!(
        now["state"],
        json!({ "state": "credential_needed", "reason": "missing" })
    );
    assert_eq!(
        rig.stored("credentials"),
        credentials,
        "the key itself stays"
    );
}

/// A replace that leads a connection to another project deletes its known names. While they are
/// refused it is not offered, which is said before anything is chosen; given all the same, it is
/// refused in the preview as in the import, with the kind and with nothing changed. So is one by an
/// emulator in place of the real project, or the other way round. A replace that stays where it was,
/// and a copy, need no names (LOC-041).
#[test]
fn a_connection_is_not_led_elsewhere_while_its_known_names_are_refused() {
    covers!("LOC-041", "LOC-023");
    let (rig, key, _) = every_method();
    let pointer = b"_meta/g1/current/known_names".to_vec();
    rig.source.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    let rig = rig.restarted(&WITH_VAULT);
    let mut file: Value = serde_json::from_str(&exported(&rig)).unwrap();
    let connections = file["connections"].as_array_mut().unwrap();
    let of_key = connections.iter_mut().find(|one| one["id"] == key.as_str());
    of_key.unwrap()["projectId"] = json!("demo-other");
    let contents = file.to_string();

    let preview = import(&rig, &contents, &json!({})).unwrap();
    for shown in preview["connections"].as_array().unwrap() {
        let elsewhere = shown["id"] == key.as_str();
        let (offered, not_used) = if elsewhere {
            (json!(["skip", "copy"]), json!("known_names"))
        } else {
            (json!(["skip", "replace", "copy"]), Value::Null)
        };
        assert_eq!(shown["offered"], offered, "{shown}");
        assert_eq!(shown["names_not_used"], not_used, "{shown}");
    }

    let before = rig.source.kv.entries(RECORDS);
    let replaces = choices(&[(&key, "replace")]);
    let confirmed = json!([format!("connection:{key}:credential")]);
    for extra in [
        json!({ "connections": replaces }),
        json!({ "connections": replaces, "apply": true }),
        json!({ "connections": replaces, "apply": true, "confirmed": confirmed }),
    ] {
        let refused = import(&rig, &contents, &extra).unwrap_err();
        assert_eq!(refused.code().as_str(), "store.family.refused");
        let family = refused.fact("family").and_then(|name| name.as_text());
        assert_eq!(family, Some("known_names"));
    }
    assert!(rig.source.kv.entries(RECORDS) == before);

    let others = choices(&[(&key, "copy"), (GCLOUD_ID, "replace")]);
    let applied = import(
        &rig,
        &contents,
        &json!({ "connections": others, "apply": true }),
    )
    .unwrap();
    assert_eq!(
        (&applied["copied"], &applied["replaced"]),
        (&json!(1), &json!(1))
    );

    // The same project, and the emulators in place of it, and the other way round.
    let file: Value = serde_json::from_str(&exported(&rig)).unwrap();
    let of = |method: &str| {
        let mut all = file["connections"].as_array().unwrap().iter();
        all.find(|one| one["method"] == method).unwrap().clone()
    };
    for (saved, by) in [("gcloud", "emulator"), ("emulator", "gcloud")] {
        let mut one = of(by);
        one["id"] = of(saved)["id"].clone();
        one["projectId"] = of(saved)["projectId"].clone();
        let mut led = file.clone();
        led["connections"] = json!([one]);
        let preview = import(&rig, &led.to_string(), &json!({})).unwrap();
        let shown = &preview["connections"][0];
        assert_eq!(shown["offered"], json!(["skip", "copy"]), "{shown}");
        assert_eq!(shown["names_not_used"], "known_names", "{shown}");
        let id = one["id"].as_str().unwrap();
        let replaces = json!({ "connections": choices(&[(id, "replace")]), "apply": true });
        let refused = import(&rig, &led.to_string(), &replaces).unwrap_err();
        assert_eq!(refused.code().as_str(), "store.family.refused", "{by}");
    }
}

/// A change of an emulator connection's hosts is listed on its own and applied only once
/// confirmed (SEC-065, SEC-054).
#[test]
fn a_change_of_the_hosts_is_confirmed_on_its_own() {
    covers!("SEC-065", "SEC-054");
    let (rig, _, _) = every_method();
    let mut file: Value = serde_json::from_str(&exported(&rig)).unwrap();
    let index = file["connections"]
        .as_array()
        .unwrap()
        .iter()
        .position(|connection| connection["id"] == EMULATOR_ID)
        .unwrap();
    file["connections"][index]["emulators"][0]["address"] = json!("http://127.0.0.1:8081");
    let contents = file.to_string();
    let replace = json!({ "apply": true, "connections": choices(&[(EMULATOR_ID, "replace")]) });
    assert_eq!(
        import(&rig, &contents, &replace).unwrap_err().code(),
        IMPORT_UNCONFIRMED
    );
    let mut confirmed = replace;
    confirmed["confirmed"] = json!([format!("connection:{EMULATOR_ID}:hosts")]);
    import(&rig, &contents, &confirmed).unwrap();
    let list = rig.list();
    let emulators = &listed(&list, EMULATOR_ID)["emulators"];
    assert!(emulators.to_string().contains("8081"), "{emulators}");
}

// ----- a store whose write fails at the second connection --------------------------------------

/// The store's key-value adapter, which refuses the write that would hold a second connection
/// record once it is armed: a write per connection fails at the second, and a write of them all
/// at once fails whole.
#[derive(Clone)]
struct SecondConnectionFails {
    inner: FakeKvStore,
    armed: Arc<AtomicBool>,
    written: Arc<AtomicUsize>,
    /// How many writes reached the store once armed.
    batches: Arc<AtomicUsize>,
}

impl KvStore for SecondConnectionFails {
    fn get(&self, table: Table, key: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        self.inner.get(table, key)
    }

    fn scan(
        &self,
        table: Table,
        range: KeyRange,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>> {
        self.inner.scan(table, range, limit)
    }

    fn write(&self, batch: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        if self.armed.load(Ordering::SeqCst) {
            self.batches.fetch_add(1, Ordering::SeqCst);
            let connections = batch
                .ops()
                .iter()
                .filter(|op| {
                    matches!(op, WriteOp::Put { key, .. } if key.starts_with(b"connections/g"))
                })
                .count();
            let total = self.written.fetch_add(connections, Ordering::SeqCst) + connections;
            if total >= 2 {
                return Box::pin(async {
                    Err(Error::new(
                        Category::Network,
                        firecraft_model::error_code!("test.kv.second_connection"),
                    ))
                });
            }
        }
        self.inner.write(batch)
    }

    fn make_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.inner.make_backup(require)
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        self.inner.has_backup()
    }

    fn remove_backup(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.inner.remove_backup(require)
    }

    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.inner.destroy()
    }
}

/// The source of a store whose adapter is [`SecondConnectionFails`].
struct Failing {
    source: Source,
    kv: SecondConnectionFails,
}

impl StoreSource for Failing {
    fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.source.lock()
    }

    fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
        let kv: Arc<dyn KvStore> = Arc::new(self.kv.clone());
        Box::pin(async move { Ok(kv) })
    }

    fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
        self.source.key_protector()
    }
}

/// An import whose second connection cannot be saved keeps none of it: no connection and no
/// setting of the file (LOC-045).
#[test]
fn an_import_that_cannot_save_its_second_connection_keeps_nothing() {
    covers!("LOC-045");
    let (from, key, token) = every_method();
    from.run(
        "settings.set",
        &json!({ "key": "appearance.theme", "value": "dark" }),
    )
    .unwrap();
    let contents = exported(&from);

    let source = new_source();
    let kv = SecondConnectionFails {
        inner: source.kv.clone(),
        armed: Arc::new(AtomicBool::new(false)),
        written: Arc::new(AtomicUsize::new(0)),
        batches: Arc::new(AtomicUsize::new(0)),
    };
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let engine = Engine::with_store(
        commands::registry(about()).unwrap(),
        Ports {
            spawner: Arc::new(spawner.clone()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
        },
        Some(StorePorts {
            source: Arc::new(Failing {
                source: source.clone(),
                kv: kv.clone(),
            }),
            random: Arc::new(FakeRandom::with_seed(7)),
            clock: Arc::new(FakeClock::default()),
            fencing: Fencing::Exclusive,
            credentials: CredentialHome::Vault,
        }),
        None,
    );
    let run = |id: &str, params: &Value| {
        let mut invocation =
            engine
                .by(Caller::Interface)
                .invoke_with(id, params, Options::default());
        spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    };
    // The store is opened and its first records written before the adapter is armed.
    run("connections.list", &json!({})).unwrap();
    let before = source.kv.entries(RECORDS);
    kv.armed.store(true, Ordering::SeqCst);

    let failed = run(
        "settings.import",
        &json!({
            "contents": contents,
            "sections": ["settings", "connections"],
            "apply": true,
            "connections": choices(&[(&key, "add"), (&token, "add"), (EMULATOR_ID, "add")]),
        }),
    )
    .unwrap_err();
    assert_eq!(failed.code().as_str(), "test.kv.second_connection");
    assert_eq!(
        source.kv.entries(RECORDS),
        before,
        "nothing of the import is kept"
    );
    let listed = run("connections.list", &json!({})).unwrap();
    assert_eq!(listed["connections"], json!([]));
    let theme = run("settings.get", &json!({ "key": "appearance.theme" })).unwrap();
    assert_eq!(theme["settings"][0]["value"], "system");
}

// ----- a connection this platform cannot use ---------------------------------------------------

const HERE_ID: &str = "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e14";
const ELSEWHERE_ID: &str = "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e15";

/// A settings file with the dark theme and two emulator connections: one on this computer, one
/// at `elsewhere`, an address on another computer of the user's network.
fn two_emulators(elsewhere: &str) -> String {
    let connection = |id: &str, name: &str, address: &str| {
        json!({
            "id": id, "name": name, "projectId": "demo-project", "method": "emulator",
            "environment": "local", "quotaProject": { "kind": "connectionProject" },
            "emulators": [{ "service": "firestore", "address": address }],
            "defaultDatabase": "(default)", "requestConcurrency": 8,
        })
    };
    json!({
        "firecraft": "settings",
        "formatVersion": 1,
        "connections": [
            connection(HERE_ID, "Here", "http://127.0.0.1:8080"),
            connection(ELSEWHERE_ID, "Elsewhere", elsewhere),
        ],
        "settings": { "appearance.theme": "dark" },
    })
    .to_string()
}

/// The engine as the web app builds it: the browser's platform, whose egress policy takes no
/// emulator host but this computer's (CON-035), over `kv`, whose writes are counted once armed.
fn on_the_web(source: &Source, kv: &SecondConnectionFails) -> (Engine, FakeSpawner) {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let engine = Engine::with_network(
        commands::registry(about()).unwrap(),
        Ports {
            spawner: Arc::new(spawner.clone()),
            clock: Arc::new(clock.clone()),
            logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
        },
        Some(StorePorts {
            source: Arc::new(Failing {
                source: source.clone(),
                kv: kv.clone(),
            }),
            random: Arc::new(FakeRandom::with_seed(7)),
            clock: Arc::new(FakeClock::default()),
            fencing: Fencing::Exclusive,
            credentials: CredentialHome::Vault,
        }),
        Some(super::NetworkPorts {
            http: Arc::new(Google::knowing(&["demo-project"])),
            signer: Arc::new(firecraft_ports::fakes::FakeSigner::new()),
            policy: firecraft_ports::EgressPolicy::fixed(),
            google: None,
            gcloud: None,
            emulators: crate::connections::emulators::EmulatorReach::without_locators(
                firecraft_ports::PlatformKind::Web,
            ),
        }),
        None,
    );
    (engine, spawner)
}

/// On the web, an emulator connection on another computer does not refuse the file (LOC-040): it
/// is shown with why this platform cannot use it, takes `skip` alone and is left out, while the
/// usable connection is added and the settings are applied, in one change of the store. A choice
/// to add, replace or copy it is refused. An address no platform takes still refuses the file.
#[test]
fn on_the_web_a_connection_to_another_computer_is_left_out_and_the_rest_imported() {
    covers!("LOC-045", "SEC-054", "CON-035");
    let source = new_source();
    let kv = SecondConnectionFails {
        inner: source.kv.clone(),
        armed: Arc::new(AtomicBool::new(false)),
        written: Arc::new(AtomicUsize::new(0)),
        batches: Arc::new(AtomicUsize::new(0)),
    };
    let (engine, spawner) = on_the_web(&source, &kv);
    let run = |id: &str, params: &Value| {
        let mut invocation =
            engine
                .by(Caller::Interface)
                .invoke_with(id, params, Options::default());
        spawner.run_until_stalled();
        block_on(invocation.outcome()).expect("the invocation ends")
    };
    run("connections.list", &json!({})).unwrap();
    let contents = two_emulators("http://192.168.1.20:8080");
    let sections = json!(["settings", "connections"]);

    let preview = run(
        "settings.import",
        &json!({ "contents": contents, "sections": sections }),
    )
    .unwrap();
    let shown = preview["connections"].as_array().unwrap();
    assert_eq!(shown[0]["offered"], json!(["add", "skip"]));
    assert!(shown[0]["unusable"].is_null());
    assert_eq!(shown[1]["name"]["shown"], "Elsewhere");
    assert_eq!(shown[1]["offered"], json!(["skip"]));
    assert_eq!(
        shown[1]["unusable"],
        "clients.emulator_address_remote_desktop_only"
    );

    for choice in ["add", "replace", "copy"] {
        let refused = run(
            "settings.import",
            &json!({
                "contents": contents, "sections": sections, "apply": true,
                "connections": choices(&[(HERE_ID, "add"), (ELSEWHERE_ID, choice)]),
            }),
        )
        .unwrap_err();
        assert_eq!(refused.code(), IMPORT_CHOICE_REFUSED, "{choice}");
        assert_eq!(refused.fact("item"), Some(2_usize.into()), "{choice}");
    }

    kv.armed.store(true, Ordering::SeqCst);
    let applied = run(
        "settings.import",
        &json!({
            "contents": contents, "sections": sections, "apply": true,
            "connections": choices(&[(HERE_ID, "add")]),
        }),
    )
    .unwrap();
    assert_eq!(applied["added"], 1, "{applied}");
    assert_eq!(applied["left_out"], 1, "{applied}");
    assert_eq!(
        kv.batches.load(Ordering::SeqCst),
        1,
        "one change of the store"
    );
    let listed = run("connections.list", &json!({})).unwrap();
    let ids: Vec<&Value> = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|view| &view["id"])
        .collect();
    assert_eq!(ids, [HERE_ID]);
    let theme = run("settings.get", &json!({ "key": "appearance.theme" })).unwrap();
    assert_eq!(theme["settings"][0]["value"], "dark");

    // An address that no platform takes still refuses the whole file, located.
    let refused = run(
        "settings.import",
        &json!({ "contents": two_emulators("http://192.168.1.20:99999"), "sections": sections }),
    )
    .unwrap_err();
    assert_eq!(refused.code(), crate::settings::FILE_INVALID_SECTION);
    assert_eq!(refused.fact("item"), Some(2_usize.into()));
    assert_eq!(
        refused
            .fact("member")
            .and_then(|member| member.as_text().map(str::to_owned)),
        Some(String::from("emulators"))
    );
}

// ----- the members of version 2 ---------------------------------------------------------------

const VERSION_2_ID: &str = "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e21";

/// A file of version 2 whose one connection, new to the store, holds every member version 2
/// adds, with the skip of SEC-113 and the automatic counts on and a resource-set entry that the
/// file marks as found by discovery.
fn with_version_2_members(rig: &super::Rig, key: &str) -> Value {
    let mut file: Value = serde_json::from_str(&exported(rig)).unwrap();
    let mut connection = file["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == key)
        .unwrap()
        .clone();
    connection["id"] = json!(VERSION_2_ID);
    connection["environment"] = json!("development");
    connection["projectNumber"] = json!("123456789012");
    connection["addedResources"] = json!([{ "kind": "bucket", "name": "demo-added" }]);
    connection["resourceSet"] = json!([
        { "kind": "bucket", "name": "demo-bucket", "mark": "discovered" },
        { "kind": "databaseInstance", "name": "demo-instance.example.test", "mark": "confirmed" },
    ]);
    connection["readOnlyResources"] = json!([{ "kind": "firestoreDatabase", "name": "(default)" }]);
    connection["skipSingleConfirmation"] = json!(true);
    connection["automaticCounts"] = json!(true);
    file["connections"] = json!([connection]);
    file
}

/// LOC-071, SEC-065: an import shows, item by item, a connection it adds or changes whose skip of
/// SEC-113 or automatic counts are on, and applies it only once each is confirmed; every
/// resource-set entry is saved as from a file, whatever its mark in the file; and the members of
/// version 2 are written back by an export. A replace that changes nothing needs no confirmation.
#[test]
fn a_connection_with_its_skip_or_automatic_counts_on_is_confirmed_item_by_item() {
    covers!("LOC-071", "SEC-065", "LOC-070");
    let (rig, key, _) = every_method();
    let file = with_version_2_members(&rig, &key);
    assert_eq!(file["formatVersion"], 2);
    let contents = file.to_string();
    let add = choices(&[(VERSION_2_ID, "add")]);
    let skip_key = format!("connection:{VERSION_2_ID}:skip_single_confirmation");
    let counts_key = format!("connection:{VERSION_2_ID}:automatic_counts");

    let preview = import(&rig, &contents, &json!({ "connections": add })).unwrap();
    let shown = listed(preview["connections"].as_array().unwrap(), VERSION_2_ID);
    assert_eq!(shown["weakening"], json!([skip_key, counts_key]));

    for confirmed in [json!([]), json!([skip_key]), json!([counts_key])] {
        let refused = import(
            &rig,
            &contents,
            &json!({ "apply": true, "connections": add, "confirmed": confirmed }),
        )
        .unwrap_err();
        assert_eq!(refused.code(), IMPORT_UNCONFIRMED, "{confirmed}");
    }
    assert_eq!(rig.list().len(), 5, "nothing is added unconfirmed");
    let added = import(
        &rig,
        &contents,
        &json!({ "apply": true, "connections": add, "confirmed": [skip_key, counts_key] }),
    )
    .unwrap();
    assert_eq!(added["added"], 1);

    let again: Value = serde_json::from_str(&exported(&rig)).unwrap();
    let saved = again["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == VERSION_2_ID)
        .unwrap();
    // The file's number is checked and never taken: only `projects.get` gives one (CON-040).
    assert_eq!(saved["projectNumber"], Value::Null);
    assert_eq!(
        saved["addedResources"],
        file["connections"][0]["addedResources"]
    );
    assert_eq!(
        saved["readOnlyResources"],
        file["connections"][0]["readOnlyResources"]
    );
    assert_eq!(
        saved["resourceSet"],
        json!([
            { "kind": "bucket", "name": "demo-bucket", "mark": "fromFile" },
            { "kind": "databaseInstance", "name": "demo-instance.example.test", "mark": "fromFile" },
        ])
    );
    assert_eq!(saved["skipSingleConfirmation"], true);
    assert_eq!(saved["automaticCounts"], true);

    // The same file again changes nothing, so a replace needs no confirmation; the marks the
    // file gives differ from the saved ones, which is no difference.
    let replace = choices(&[(VERSION_2_ID, "replace")]);
    let unchanged = import(
        &rig,
        &contents,
        &json!({ "apply": true, "connections": replace }),
    )
    .unwrap();
    assert_eq!(unchanged["replaced"], 1);
    let shown = listed(unchanged["connections"].as_array().unwrap(), VERSION_2_ID);
    assert_eq!(shown["differences"], json!([]));

    // A replace that changes it, with both still on, is confirmed again.
    let mut renamed = file.clone();
    renamed["connections"][0]["name"] = json!("Renamed");
    let refused = import(
        &rig,
        &renamed.to_string(),
        &json!({ "apply": true, "connections": replace }),
    )
    .unwrap_err();
    assert_eq!(
        refused.fact("unconfirmed"),
        Some(firecraft_model::FactValue::Unsigned(2))
    );
    // With both turned off, nothing needs confirming.
    renamed["connections"][0]["skipSingleConfirmation"] = json!(false);
    renamed["connections"][0]["automaticCounts"] = json!(false);
    let applied = import(
        &rig,
        &renamed.to_string(),
        &json!({ "apply": true, "connections": replace }),
    )
    .unwrap();
    assert_eq!(applied["replaced"], 1);
}

/// LOC-071: a file of version 1 is read with the defaults of the members version 2 adds, and a
/// file of version 1 that names one of them is refused, located by its place in the file.
#[test]
fn a_file_of_version_1_reads_with_the_defaults_and_holds_no_member_of_version_2() {
    covers!("LOC-071", "LOC-045");
    let (rig, key, _) = every_method();
    let mut file = with_version_2_members(&rig, &key);
    file["formatVersion"] = json!(1);
    let refused = import(&rig, &file.to_string(), &json!({})).unwrap_err();
    assert_eq!(refused.code(), crate::settings::FILE_INVALID_SECTION);
    assert_eq!(
        refused.fact("item"),
        Some(firecraft_model::FactValue::Unsigned(1))
    );
    assert_eq!(
        refused
            .fact("problem")
            .and_then(|problem| problem.as_text().map(str::to_owned)),
        Some(String::from("shape"))
    );

    let connection = file["connections"][0].as_object_mut().unwrap();
    for member in crate::connections::transfer::VERSION_2_MEMBERS {
        connection.remove(member);
    }
    let added = import(
        &rig,
        &file.to_string(),
        &json!({ "apply": true, "connections": choices(&[(VERSION_2_ID, "add")]) }),
    )
    .unwrap();
    assert_eq!(added["added"], 1);
    let again: Value = serde_json::from_str(&exported(&rig)).unwrap();
    let saved = again["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == VERSION_2_ID)
        .unwrap();
    for member in crate::connections::transfer::VERSION_2_MEMBERS {
        assert!(saved.get(member).is_none(), "{member} takes its default");
    }
}

/// A connection with every member that holds something, as a file of this version gives it.
fn every_member(method: &str, extra: &Value) -> FileConnection {
    let mut form = json!({
        "id": EMULATOR_ID, "name": "Hidden name", "projectId": "demo-hidden", "method": method,
        "readOnly": true, "quotaProject": { "kind": "connectionProject" },
        "defaultDatabase": "(default)", "requestConcurrency": 6,
        "addedResources": [
            { "kind": "firestoreDatabase", "name": "hidden-a" },
            { "kind": "databaseInstance", "name": "hidden-b" },
            { "kind": "bucket", "name": "hidden-c" },
        ],
        "resourceSet": [{ "kind": "bucket", "name": "hidden-d", "mark": "confirmed" }],
    });
    super::merge(&mut form, extra);
    serde_json::from_value(form).unwrap()
}

/// What an emulator connection reaches and whose quota a real one uses are the same after a file
/// is read and written again, for every service and every choice of quota project (CON-031,
/// CON-023).
#[test]
fn every_service_and_quota_project_is_the_same_after_a_file() {
    covers!("LOC-045");
    let emulators = json!([
        { "service": "firestore", "address": "http://127.0.0.1:8080" },
        { "service": "authentication", "address": "http://127.0.0.1:9099" },
        { "service": "realtimeDatabase", "address": "https://[::1]:9000" },
        { "service": "cloudStorage", "address": "http://localhost:9199" },
    ]);
    let own = json!({ "kind": "connectionProject" });
    let other = json!({ "kind": "project", "projectId": "demo-billed" });
    let none = json!({ "kind": "none" });
    for (method, extra) in [
        ("emulator", json!({ "emulators": emulators })),
        ("googleSignIn", json!({ "quotaProject": own })),
        ("googleSignIn", json!({ "quotaProject": other })),
        ("googleSignIn", json!({ "quotaProject": none })),
    ] {
        let given = every_member(method, &extra);
        let written = FileConnection::of(&given.record(1).unwrap());
        assert_eq!(written.emulators, given.emulators);
        assert_eq!(written.quota_project, given.quota_project);
        assert_eq!(written.added_resources, given.added_resources);
    }
    let refused = every_member("gcloud", &json!({ "quotaProject": none }))
        .record(3)
        .unwrap_err();
    assert_eq!(refused.fact("item"), Some(3_u64.into()));
    assert_eq!(refused.fact("member"), Some(text!("quotaProject").into()));
}

/// A difference between a saved connection and the file's is read back as the types of the file,
/// and as nothing where the member is of another type (SEC-065).
#[test]
fn a_difference_is_read_as_the_file_s_own_types() {
    covers!("SEC-065");
    let record = |quota: Value| {
        every_member("googleSignIn", &json!({ "quotaProject": quota }))
            .record(1)
            .unwrap()
    };
    let saved = record(json!({ "kind": "connectionProject" }));
    let file = record(json!({ "kind": "project", "projectId": "demo-billed" }));
    let found = transfer::differences(&saved, &file);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].saved_as::<FileQuotaProject>(),
        Some(FileQuotaProject::ConnectionProject)
    );
    assert_eq!(
        found[0].file_as::<FileQuotaProject>(),
        Some(FileQuotaProject::Project {
            project_id: "demo-billed".to_owned()
        })
    );
    assert_eq!(found[0].file_as::<FileTag>(), None);
}

/// The `Debug` form of a file's connection says of which kind each part is and hides every name,
/// project, address and resource (SEC-041).
#[test]
fn the_debug_form_of_a_file_s_connection_hides_its_identifiers() {
    covers!("SEC-041");
    let shown = format!(
        "{:?}",
        every_member(
            "emulator",
            &json!({
                "emulators": [{ "service": "firestore", "address": "http://hidden-host:8080" }],
                "quotaProject": { "kind": "project", "projectId": "demo-hidden" },
                "group": "Hidden group", "notes": "hidden notes",
                "principal": "hidden@example.com",
            }),
        )
    );
    assert!(!shown.to_lowercase().contains("hidden"), "{shown}");
    for part in [
        "FileEmulator { service: Firestore, address: \"<address>\" }",
        "quota_project: Project(<identifier>)",
        "FileResource { kind: Bucket, name: \"<identifier>\" }",
        "FileResourceSetEntry { kind: Bucket, name: \"<identifier>\", mark: Confirmed }",
    ] {
        assert!(shown.contains(part), "{part} in {shown}");
    }
}
