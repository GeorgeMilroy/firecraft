//! The engine's query commands against the pinned Firestore emulator, through the desktop HTTP
//! adapter (FS-009, FS-044, FS-045, FS-046, FS-047, FS-140, KC-501).
//!
//! The data is written first by the client's `commit`, through an `HttpClient` that does what the
//! engine's transport does for an emulator: it attaches the admin token and runs
//! `check_emulator_request` before anything is sent. Then the engine of the desktop app adds the
//! emulator as a connection and reads it with its query commands only, and the meter's figures
//! are compared with what the answers held.

use std::time::Duration;

use firecraft_clients::firestore::{
    CommitOutcome, Destination, FirestoreDatabase, Precondition, Write, commit,
};
use firecraft_clients::{
    EmulatorAddress, EmulatorHost, EmulatorService, ProjectId, Retrier, RetryAttempts, RetryWait,
    Target, attach_admin, check_emulator_request,
};
use firecraft_engine::{Engine, Event};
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

/// Writes each of `documents`, a path and its fields, to the suite's default database.
async fn seed(suite: &EmulatorSuite, documents: Vec<(String, Map)>) {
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
    let writes: Vec<Write> = documents
        .into_iter()
        .map(|(path, fields)| Write::Update {
            path: DocumentPath::from_text(&path).unwrap(),
            fields,
            mask: None,
            precondition: Precondition::Missing,
        })
        .collect();
    let start_by = clock.monotonic().saturating_add(Duration::from_secs(60));
    match commit(&retrier, &database, &writes, start_by).await {
        CommitOutcome::Applied(committed) => assert_eq!(committed.update_times.len(), writes.len()),
        other => panic!("not applied: {other:?}"),
    }
}

/// An item: its number `n` and a text `tag` that orders the other way.
fn item(n: i64) -> Map {
    let mut fields = Map::new();
    fields.insert("n", FirestoreValue::Integer(n));
    fields.insert("tag", FirestoreValue::String(format!("t{:03}", 999 - n)));
    fields
}

/// Runs `id` to its end: its partial results and its result.
async fn stream(engine: &Engine, id: &str, params: &Value) -> (Vec<Value>, Value) {
    let mut invocation = engine
        .by(firecraft_engine::Caller::Interface)
        .invoke(id, params);
    let mut partials = Vec::new();
    while let Some(event) = invocation.next().await {
        match event {
            Event::PartialResult(part) => partials.push(part),
            Event::Finished(result) => return (partials, result),
            Event::Failed(error) => panic!("{id}: {error:?}"),
            Event::Cancelled => panic!("{id}: cancelled"),
            Event::Started | Event::Progress(_) => {}
        }
    }
    panic!("{id} ended without its result");
}

fn query(structured: &Value) -> Value {
    json!({"firecraft": "query", "formatVersion": 1, "parent": "", "structuredQuery": structured})
}

fn numbers(partials: &[Value]) -> Vec<i64> {
    partials
        .iter()
        .map(|partial| partial["document"]["data"]["n"].as_i64().unwrap())
        .collect()
}

/// Seeded: a hundred items and two documents of a `logs` group under two parents. The engine
/// pages the items by fifty to an empty last page, reads the group below one parent and across
/// the database, reads a projection ordered by a field it does not show, and aggregates the
/// items with three functions; its meter holds every document returned and the empty page.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_engine_runs_queries_on_the_emulator_and_counts_what_they_read() {
    firecraft_testkit::covers!(C: "FS-009", "FS-044", "FS-045", "FS-046", "FS-047", "FS-140");
    let suite = EmulatorSuite::start().unwrap();
    let mut documents: Vec<(String, Map)> = (0..100)
        .map(|n| (format!("items/i{n:03}"), item(n)))
        .collect();
    documents.push(("items/i000/logs/l0".to_owned(), item(1000)));
    documents.push(("other/x/logs/l1".to_owned(), item(1001)));
    seed(&suite, documents).await;

    let engine = desktop_engine(&suite);
    let (_, added) = stream(
        &engine,
        "connections.add_emulator",
        &json!({
            "project_id": suite.project_id(),
            "firestore": format!("127.0.0.1:{}", suite.endpoint(Service::Firestore).port()),
        }),
    )
    .await;
    let id = added["connection"]["id"].as_str().unwrap().to_owned();

    // Fifty, fifty, then an empty page: a page as long as its size may have more after it
    // (FS-009, FS-044, KC-501).
    let by_number = query(&json!({
        "from": [{"collectionId": "items"}],
        "orderBy": [{"field": {"fieldPath": "n"}, "direction": "ASCENDING"}],
    }));
    let mut params = json!({"connection": id, "query": by_number, "page_size": 50});
    let mut seen = Vec::new();
    let mut received = Vec::new();
    loop {
        let (partials, page) = stream(&engine, "firestore.documents.query", &params).await;
        seen.extend(numbers(&partials));
        received.push(page["received"].as_u64().unwrap());
        // The engine's clock here is fixed days after the emulator's time, so each later page is
        // read at the current time and says so (FS-011); the engine's own tests show the window.
        assert_eq!(
            page["spans_two_times"],
            params.get("after").is_some(),
            "{page}"
        );
        if page["more_may_follow"] == false {
            break;
        }
        assert!(received.len() < 4, "{received:?}");
        params["loaded"] = page["loaded"].clone();
        params["after"] = page["next"].clone();
        params["read_time"] = page["first_read_time"].clone();
    }
    assert_eq!(received, [50, 50, 0]);
    assert_eq!(seen, (0..100).collect::<Vec<_>>());

    // The group below one document, then across the database (FS-046).
    let logs = query(&json!({"from": [{"collectionId": "ignored"}]}));
    let (below, _) = stream(
        &engine,
        "firestore.documents.query",
        &json!({"connection": id, "query": logs,
                "place": {"collection_group": "logs", "parent": "items/i000"}}),
    )
    .await;
    assert_eq!(numbers(&below), [1000]);
    let (across, _) = stream(
        &engine,
        "firestore.documents.query",
        &json!({"connection": id, "query": logs, "place": {"collection_group": "logs"}}),
    )
    .await;
    let mut all = numbers(&across);
    all.sort_unstable();
    assert_eq!(all, [1000, 1001]);

    // A projection ordered by a field it leaves out: the field is read for the order and the
    // cursor, and not shown (FS-045).
    let projected = query(&json!({
        "select": {"fields": [{"fieldPath": "n"}]},
        "from": [{"collectionId": "items"}],
        "orderBy": [{"field": {"fieldPath": "tag"}, "direction": "ASCENDING"}],
    }));
    let (shown, page) = stream(
        &engine,
        "firestore.documents.query",
        &json!({"connection": id, "query": projected, "page_size": 10}),
    )
    .await;
    assert_eq!(page["projected"], true);
    assert_eq!(numbers(&shown), (90..100).rev().collect::<Vec<_>>());
    for partial in &shown {
        assert_eq!(partial["partial"], true);
        assert!(
            partial["document"]["data"].get("tag").is_none(),
            "{partial}"
        );
    }

    // Three functions in one request (FS-047).
    let mut aggregated = by_number.clone();
    aggregated["aggregations"] = json!([
        {"alias": "all", "count": {}},
        {"alias": "total", "sum": {"field": {"fieldPath": "n"}}},
        {"alias": "mean", "avg": {"field": {"fieldPath": "n"}}},
    ]);
    let (_, results) = stream(
        &engine,
        "firestore.documents.aggregate",
        &json!({"connection": id, "query": aggregated}),
    )
    .await;
    assert_eq!(
        results["results"],
        json!([
            {"alias": "all", "function": "count", "field": null, "value": 100},
            {"alias": "total", "function": "sum", "field": "n", "value": 4950},
            {"alias": "mean", "function": "avg", "field": "n", "value": 49.5},
        ])
    );

    // A hundred documents and the empty page, one and two of the group, ten of the projection;
    // the aggregation as an estimate (FS-140, FS-142).
    let (_, meter) = stream(&engine, "usage.session.get", &json!({})).await;
    let connection = &meter["connections"][0];
    assert_eq!(connection["connection"], id.as_str());
    assert_eq!(connection["emulator"], true);
    assert_eq!(
        connection["figures"]["exact"]["reads"],
        100 + 1 + 1 + 2 + 10
    );
    assert!(
        connection["figures"]["estimated"]["reads"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert_eq!(connection["figures"]["exact"]["failed"], 0);
    suite.stop().unwrap();
}
