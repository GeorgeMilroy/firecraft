//! The engine's Firestore commands and its session meter against the pinned Firestore
//! emulator, through the desktop HTTP adapter (FS-005, FS-006, FS-008, FS-173, FS-140, FS-144).
//!
//! The data is written first by the client's `commit` through [`Seeder`], an `HttpClient` made
//! here that does what the engine's transport does for an emulator: it attaches the admin token
//! and runs `check_emulator_request` before anything is sent. Then the engine of the desktop app
//! adds the emulator as a connection and reads it with its commands only, and the meter's
//! figures are compared with what was seeded.

use std::time::Duration;

use firecraft_clients::firestore::{
    CommitOutcome, Destination, FirestoreDatabase, Precondition, Write, commit,
};
use firecraft_clients::{
    EmulatorAddress, EmulatorHost, EmulatorService, ProjectId, Retrier, RetryAttempts, RetryWait,
    Target, attach_admin, check_emulator_request,
};
use firecraft_model::Error;
use firecraft_model::firestore::{DocumentPath, Map, Value as FirestoreValue};
use firecraft_platform_native::{NativeHttpClient, OsRandom, SystemClock};
use firecraft_ports::{BoxFuture, Clock, EgressPolicy, HttpClient, HttpRequest, HttpResponse};
use firecraft_testkit::emulators::{EmulatorSuite, Service};
use serde_json::{Value, json};

use super::discovery::desktop_engine;

fn never_cancelled() -> bool {
    false
}

fn no_progress(_: &RetryWait) {}

/// The engine's transport for an emulator, as far as seeding needs it.
struct Seeder {
    adapter: NativeHttpClient,
}

impl HttpClient for Seeder {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            let request = attach_admin(request, Target::Service(EmulatorService::Firestore))?;
            check_emulator_request(&request)?;
            self.adapter.send(request).await
        })
    }
}

/// Writes `paths` to the suite's default database, each an empty document but `users/*`, which
/// hold their number.
async fn seed(suite: &EmulatorSuite, paths: &[String]) {
    let seeder = Seeder {
        adapter: NativeHttpClient::new(EgressPolicy::fixed()).unwrap(),
    };
    let clock = SystemClock::new();
    let retrier = Retrier {
        http: &seeder,
        clock: &clock,
        random: &OsRandom,
        attempts: RetryAttempts::DEFAULT,
        cancellation: &never_cancelled,
        progress: &no_progress,
    };
    let database = FirestoreDatabase::new(
        &ProjectId::parse(suite.project_id()).unwrap(),
        "(default)",
        Destination::Emulator(EmulatorAddress::http(
            EmulatorHost::LOOPBACK_V4,
            suite.endpoint(Service::Firestore).port(),
        )),
    )
    .unwrap();
    let writes: Vec<Write> = paths
        .iter()
        .enumerate()
        .map(|(number, path)| {
            let mut fields = Map::new();
            if path.starts_with("users/") {
                fields.insert(
                    "number",
                    FirestoreValue::Integer(i64::try_from(number).unwrap()),
                );
            }
            Write::Update {
                path: DocumentPath::from_text(path).unwrap(),
                fields,
                mask: None,
                precondition: Precondition::Missing,
            }
        })
        .collect();
    let start_by = clock.monotonic().saturating_add(Duration::from_secs(60));
    match commit(&retrier, &database, &writes, start_by).await {
        CommitOutcome::Applied(committed) => assert_eq!(committed.update_times.len(), writes.len()),
        other => panic!("not applied: {other:?}"),
    }
}

async fn command(engine: &firecraft_engine::Engine, id: &str, params: &Value) -> Value {
    engine
        .by(firecraft_engine::Caller::Cli)
        .invoke(id, params)
        .outcome()
        .await
        .unwrap_or_else(|error| panic!("{id}: {error:?}"))
}

fn paths(page: &Value) -> Vec<String> {
    page["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| match (&entry["found"], &entry["missing"]) {
            (Value::Object(found), _) => found["path"].as_str().unwrap().to_owned(),
            (_, Value::String(missing)) => format!("missing {missing}"),
            _ => panic!("{entry}"),
        })
        .collect()
}

/// Seeded: 101 collections under `parent/p`, twelve documents in `users` and a document under
/// `users/ghost`, which has none of its own. The engine lists the collections a hundred at a
/// time, the documents ten at a time and then with the paths without a document, reads one
/// document and one missing, and its meter holds what each answer counted, the emulator's apart.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_engine_reads_the_emulator_and_counts_what_it_read() {
    firecraft_testkit::covers!(C: "FS-005", "FS-008", "FS-140", "FS-173");
    let suite = EmulatorSuite::start().unwrap();
    let mut seeded: Vec<String> = (0..101)
        .map(|number| format!("parent/p/c{number:03}/d"))
        .collect();
    let users: Vec<String> = (0..12)
        .map(|number| format!("users/u{number:02}"))
        .collect();
    seeded.extend(users.iter().cloned());
    seeded.push("users/ghost/sub/x".to_owned());
    seed(&suite, &seeded).await;

    let engine = desktop_engine(&suite);
    let added = command(
        &engine,
        "connections.add_emulator",
        &json!({
            "project_id": suite.project_id(),
            "firestore": format!("127.0.0.1:{}", suite.endpoint(Service::Firestore).port()),
        }),
    )
    .await;
    let id = added["connection"]["id"].as_str().unwrap().to_owned();

    // The emulator lists no database; `(default)` is offered (FS-173).
    let databases = command(
        &engine,
        "firestore.databases.list",
        &json!({"connection": id}),
    )
    .await;
    assert_eq!(databases["listing"], "not_served_by_emulator");
    assert_eq!(databases["databases"][0]["id"], "(default)");

    // Collections: a page of a hundred, then the last one (FS-005).
    let first = command(
        &engine,
        "firestore.collections.list",
        &json!({"connection": id, "parent": "parent/p"}),
    )
    .await;
    assert_eq!(first["collections"].as_array().unwrap().len(), 100);
    assert_eq!(first["more_exist"], true);
    let second = command(
        &engine,
        "firestore.collections.list",
        &json!({
            "connection": id,
            "parent": "parent/p",
            "page_token": first["next_page_token"],
        }),
    )
    .await;
    assert_eq!(second["collections"], json!(["parent/p/c100"]));
    assert_eq!(second["more_exist"], false);
    let root = command(
        &engine,
        "firestore.collections.list",
        &json!({"connection": id}),
    )
    .await;
    assert_eq!(root["collections"], json!(["parent", "users"]));

    // Documents: ten, then two; `users/ghost` is not a document (FS-006).
    let page = command(
        &engine,
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users", "page_size": 10}),
    )
    .await;
    assert_eq!(paths(&page), users[..10]);
    assert_eq!(page["more_exist"], true);
    assert_eq!(page["entries"][3]["found"]["data"]["number"], 104);
    let rest = command(
        &engine,
        "firestore.documents.list",
        &json!({
            "connection": id,
            "collection": "users",
            "page_size": 10,
            "page_token": page["next_page_token"],
        }),
    )
    .await;
    assert_eq!(paths(&rest), users[10..]);
    assert_eq!(rest["more_exist"], false);

    // With the paths without a document (FS-008).
    let with_missing = command(
        &engine,
        "firestore.documents.list",
        &json!({"connection": id, "collection": "users", "page_size": 20, "show_missing": true}),
    )
    .await;
    let mut expected = users.clone();
    expected.insert(0, "missing users/ghost".to_owned());
    let mut listed = paths(&with_missing);
    listed.sort_by_key(|path| path.trim_start_matches("missing ").to_owned());
    expected.sort_by_key(|path| path.trim_start_matches("missing ").to_owned());
    assert_eq!(listed, expected);

    // One document found, one missing.
    let found = command(
        &engine,
        "firestore.documents.get",
        &json!({"connection": id, "path": "users/u05"}),
    )
    .await;
    assert_eq!(found["missing"], false);
    assert_eq!(found["document"]["data"]["number"], 106);
    let missing = command(
        &engine,
        "firestore.documents.get",
        &json!({"connection": id, "path": "users/ghost"}),
    )
    .await;
    assert_eq!(missing["missing"], true);
    assert_eq!(missing["document"], Value::Null);

    // Three listings of collections, twelve and twelve documents and one: exact; the path
    // without a document and the missing document: estimated (FS-140, FS-142, FS-144).
    let meter = command(&engine, "usage.session.get", &json!({})).await;
    let connection = &meter["connections"][0];
    assert_eq!(connection["connection"], id.as_str());
    assert_eq!(connection["emulator"], true);
    assert_eq!(connection["figures"]["exact"]["reads"], 3 + 12 + 12 + 1);
    assert_eq!(connection["figures"]["estimated"]["reads"], 2);
    assert_eq!(connection["figures"]["exact"]["writes"], 0);
    assert_eq!(connection["figures"]["exact"]["failed"], 0);
    let taken = engine.take_usage();
    assert!(!taken.is_empty());
    suite.stop().unwrap();
}

async fn confirmed(
    engine: &firecraft_engine::Engine,
    id: &str,
    params: &Value,
    confirm: &str,
) -> Result<Value, Error> {
    let options = firecraft_engine::Options {
        confirm: Some(confirm.to_owned()),
    };
    engine
        .by(firecraft_engine::Caller::Cli)
        .invoke_with(id, params, options)
        .outcome()
        .await
}

/// Every command that changes documents, on the real emulator: a create, an edit of one field, an
/// edit in a version that is no longer there, a copy, a change of several, a deletion and a
/// deletion of several, and the undo of each.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_engine_changes_documents_of_the_emulator_and_undoes_it() {
    firecraft_testkit::covers!(C: "FS-080", "FS-087", "FS-088", "FS-090", "FS-091", "FS-216", "FS-218", "JOB-133");
    let suite = EmulatorSuite::start().unwrap();
    let engine = desktop_engine(&suite);
    let added = command(
        &engine,
        "connections.add_emulator",
        &json!({
            "project_id": suite.project_id(),
            "firestore": format!("127.0.0.1:{}", suite.endpoint(Service::Firestore).port()),
        }),
    )
    .await;
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    let with = |more: Value| {
        let mut params = json!({"connection": id, "database": "(default)"});
        for (name, value) in more.as_object().unwrap() {
            params[name] = value.clone();
        }
        params
    };
    let data = async |path: &str| {
        let got = command(
            &engine,
            "firestore.documents.get",
            &with(json!({"path": path})),
        )
        .await;
        got["document"]["data"].clone()
    };
    let undo = async |change: &Value, confirm: &str| {
        let params = with(json!({"entry": change["entry"]}));
        confirmed(&engine, "activity.undo", &params, confirm)
            .await
            .unwrap()
    };

    let created = command(
        &engine,
        "firestore.documents.create",
        &with(json!({
            "collection": "users", "id": "alice", "fields": {"n": 1, "a": {"b": 1, "c": 1}},
        })),
    )
    .await;
    let first = created["documents"][0]["update_time"].clone();
    let edited = command(
        &engine,
        "firestore.documents.update",
        &with(json!({
            "path": "users/alice", "update_time": first, "fields": {"a": {"b": 2}},
            "updateMask": ["a.b"],
        })),
    )
    .await;
    assert_eq!(
        data("users/alice").await,
        json!({"n": 1, "a": {"b": 2, "c": 1}})
    );
    // The version of the first edit is no longer there.
    let stale = with(json!({
        "path": "users/alice", "update_time": first, "fields": {"n": 2}, "updateMask": ["n"],
    }));
    let refused = confirmed(&engine, "firestore.documents.update", &stale, "users/alice").await;
    assert_eq!(
        refused.unwrap_err().code().as_str(),
        "firestore.document_changed"
    );
    undo(&edited, "users/alice").await;
    assert_eq!(
        data("users/alice").await,
        json!({"n": 1, "a": {"b": 1, "c": 1}})
    );

    let copied = command(
        &engine,
        "firestore.documents.duplicate",
        &with(json!({"path": "users/alice", "id": "copy"})),
    )
    .await;
    assert_eq!(data("users/copy").await, data("users/alice").await);
    let named = async || {
        let mut named = Vec::new();
        for path in ["users/alice", "users/copy"] {
            let got = command(
                &engine,
                "firestore.documents.get",
                &with(json!({"path": path})),
            )
            .await;
            named.push(json!({"path": path, "update_time": got["document"]["updateTime"]}));
        }
        Value::from(named)
    };
    let many = command(
        &engine,
        "firestore.documents.update_many",
        &with(json!({
            "documents": named().await, "change": {"add": {"field": "tag", "value": "x"}},
        })),
    )
    .await;
    assert_eq!(data("users/copy").await["tag"], "x");
    undo(&many, "2").await;
    assert_eq!(data("users/copy").await["tag"], Value::Null);
    let params = with(json!({"documents": named().await}));
    let deleted = confirmed(&engine, "firestore.documents.delete_selected", &params, "2")
        .await
        .unwrap();
    assert_eq!(data("users/alice").await, Value::Null);
    undo(&deleted, "2").await;
    assert_eq!(data("users/alice").await["n"], 1);
    undo(&copied["change"], "users/copy").await;
    assert_eq!(data("users/copy").await, Value::Null);
}

/// Everything below `users/ada`, asked for as **Expand all** in the tree asks for it: the
/// collections of a document, the pages of each, and so on for every document that came. Gives the
/// path and the update time of each document, and how many requests it took.
async fn expand(engine: &firecraft_engine::Engine, id: &str) -> (Vec<Value>, u64) {
    let mut found = Vec::new();
    let mut sent = 0;
    let mut parents = vec!["users/ada".to_owned()];
    while let Some(parent) = parents.pop() {
        let listed = json!({"connection": id, "parent": parent});
        let listed = command(engine, "firestore.collections.list", &listed).await;
        assert_eq!(listed["more_exist"], false);
        sent += 1;
        for collection in listed["collections"].as_array().unwrap() {
            let mut token = Value::Null;
            loop {
                let mut params =
                    json!({"connection": id, "collection": collection, "page_size": 10});
                if !token.is_null() {
                    params["page_token"] = token;
                }
                let page = command(engine, "firestore.documents.list", &params).await;
                sent += 1;
                for entry in page["entries"].as_array().unwrap() {
                    let document = &entry["found"];
                    parents.push(document["path"].as_str().unwrap().to_owned());
                    found.push(json!({
                        "path": document["path"], "update_time": document["updateTime"],
                    }));
                }
                if page["more_exist"] == false {
                    break;
                }
                token = page["next_page_token"].clone();
            }
        }
    }
    (found, sent)
}

/// What the tree does below a document (UX-208, UX-218): twelve orders, a line of one of them and a
/// note are found by as many requests as there are pages. Documents of three of the collections
/// are then deleted in one commit: refused as a whole while one of them is stale, and undone as a
/// whole.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn documents_under_different_parents_are_found_and_deleted_in_one_commit() {
    firecraft_testkit::covers!(C: "FS-005", "FS-140", "FS-216", "JOB-261");
    let suite = EmulatorSuite::start().unwrap();
    let orders = (1..=12).map(|number| format!("users/ada/orders/o-{number:02}"));
    let mut seeded: Vec<String> = orders.collect();
    seeded.extend(
        [
            "users/ada",
            "users/ada/notes/n-1",
            "users/ada/orders/o-01/lines/l-1",
            "users/bo",
        ]
        .map(str::to_owned),
    );
    seed(&suite, &seeded).await;
    let engine = desktop_engine(&suite);
    let added = command(
        &engine,
        "connections.add_emulator",
        &json!({
            "project_id": suite.project_id(),
            "firestore": format!("127.0.0.1:{}", suite.endpoint(Service::Firestore).port()),
        }),
    )
    .await;
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    let below = async || {
        let (found, sent) = expand(&engine, &id).await;
        let path = |it: &Value| it["path"].as_str().unwrap().to_owned();
        let mut paths: Vec<String> = found.iter().map(path).collect();
        paths.sort();
        (found, paths, sent)
    };
    let mut expected: Vec<String> = seeded.clone();
    expected.retain(|path| path.starts_with("users/ada/"));
    expected.sort();
    let (found, paths, sent) = below().await;
    assert_eq!(paths, expected);
    // The collections of 15 documents, one page of the notes and the lines, and two of the orders.
    assert_eq!(sent, 15 + 1 + 1 + 2);

    let chosen = [
        "users/ada/notes/n-1",
        "users/ada/orders/o-12",
        "users/ada/orders/o-01/lines/l-1",
    ];
    let named = |found: &[Value]| {
        let is_chosen = |it: &&Value| chosen.iter().any(|path| it["path"] == *path);
        found.iter().filter(is_chosen).cloned().collect::<Vec<_>>()
    };
    let delete = async |documents: Vec<Value>| {
        let params = json!({"connection": id, "database": "(default)", "documents": documents});
        confirmed(&engine, "firestore.documents.delete_selected", &params, "3").await
    };
    let mut stale = named(&found);
    assert_eq!(stale.len(), 3);
    stale[1]["update_time"] = json!("2020-01-01T00:00:00Z");
    assert!(delete(stale).await.is_err());
    assert_eq!(below().await.1, expected, "all of them stay");

    let deleted = delete(named(&found)).await.unwrap();
    let mut left = expected.clone();
    left.retain(|path| !chosen.contains(&path.as_str()));
    assert_eq!(below().await.1, left);
    let undo = json!({"connection": id, "database": "(default)", "entry": deleted["entry"]});
    confirmed(&engine, "activity.undo", &undo, "3")
        .await
        .unwrap();
    assert_eq!(below().await.1, expected);
    suite.stop().unwrap();
}
