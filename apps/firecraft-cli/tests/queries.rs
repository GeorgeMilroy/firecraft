//! End-to-end tests of the Firestore query commands through the built CLI binary (QA-051,
//! PRD-020): a query paged to its end with the cursor of each page, the large read refused and
//! confirmed with `--confirm` (PRD-015, SEC-059), an aggregation and one query on several
//! targets.
//!
//! These run only on a build with the test-only `testkit` feature: its store is in the folder
//! that `FIRECRAFT_TEST_DATA_DIR` names. The Firestore emulator is a stand-in on loopback that
//! answers a query in the form of KC-467 from 25 synthetic documents `users/u00`…`users/u24`,
//! each with the field `n`, ordered by `n`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use firecraft_model::firestore::Timestamp;
use firecraft_platform_native::store_setup::TEST_DATA_VARIABLE;
use firecraft_ports::routing::ROUTING_VARIABLE;
use firecraft_testkit::standins::server::{Answer, Handler, ReceivedRequest, Server};
use firecraft_testkit::{TempDir, covers};
use serde_json::{Value, json};

const ROOT: &str = "/v1/projects/demo-project/databases/(default)/documents";
const DOCUMENTS: i64 = 25;

/// Now, as Firestore writes a read time: the next page is read at the first page's time only
/// while that time is younger than 55 minutes (FS-011).
fn now() -> String {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros();
    Timestamp::from_micros(i64::try_from(micros).unwrap())
        .unwrap()
        .format_rfc3339()
}

/// One message of the answer to a query of `collection`.
fn message(collection: &str, n: i64, read_time: &str) -> String {
    format!(
        r#"{{"document":{{"name":"projects/demo-project/databases/(default)/documents/{collection}/u{n:02}","fields":{{"n":{{"integerValue":"{n}"}}}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},"readTime":"{read_time}"}}"#
    )
}

/// The messages of the collection `odd`: of its three documents, the second holds a type of value
/// that FireCraft does not know.
fn odd() -> Vec<Value> {
    let read_time = now();
    (0..3)
        .map(|n| {
            let mut message: Value = serde_json::from_str(&message("odd", n, &read_time)).unwrap();
            if n == 1 {
                message["document"]["fields"]["held-field"] = json!({"laterValue": "held-value"});
            }
            message
        })
        .collect()
}

/// The answer to a query body: the documents after its cursor, as many as its limit.
fn query_answer(body: &[u8]) -> String {
    let body: Value = serde_json::from_slice(body).unwrap();
    let query = &body["structuredQuery"];
    let first = query["startAt"]["values"][0]["integerValue"]
        .as_str()
        .map_or(0, |after| after.parse::<i64>().unwrap().saturating_add(1));
    let collection = query["from"][0]["collectionId"].as_str().unwrap();
    if collection == "odd" {
        return Value::Array(odd()).to_string();
    }
    let limit = query["limit"].as_i64().unwrap_or(DOCUMENTS);
    let read_time = body["readTime"].as_str().map_or_else(now, str::to_owned);
    let messages: Vec<String> = (first..DOCUMENTS.min(first.saturating_add(limit)))
        .map(|n| message(collection, n, &read_time))
        .collect();
    if messages.is_empty() {
        format!(r#"[{{"readTime":"{read_time}"}}]"#)
    } else {
        format!("[{}]", messages.join(","))
    }
}

/// The stand-in Firestore emulator.
fn firestore() -> Server {
    Server::start(Arc::new(|request: &ReceivedRequest, body: &[u8]| {
        let path = request.path();
        if path == "/" {
            Answer::json(200, "Ok", "KC-177")
        } else if path == format!("{ROOT}:runQuery") {
            Answer::json(200, &query_answer(body), "KC-467")
        } else if path == format!("{ROOT}/odd") {
            let listed: Vec<Value> = odd()
                .iter()
                .map(|message| message["document"].clone())
                .collect();
            Answer::json(200, &json!({ "documents": listed }).to_string(), "KC-465")
        } else if path == format!("{ROOT}:runAggregationQuery") {
            Answer::json(
                200,
                &format!(
                    r#"[{{"result":{{"aggregateFields":{{"all":{{"integerValue":"{DOCUMENTS}"}},"total":{{"integerValue":"300"}}}}}},"readTime":"{}"}}]"#,
                    now()
                ),
                "KC-470",
            )
        } else {
            Answer::json(404, "{}", "KC-177")
        }
    }) as Arc<Handler>)
    .unwrap()
}

#[expect(
    clippy::disallowed_methods,
    reason = "the test starts the CLI it tests"
)]
fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_firecraft-cli"))
        .args(args)
        .env(TEST_DATA_VARIABLE, home)
        .env_remove(ROUTING_VARIABLE)
        .env("LOCALAPPDATA", home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("TEMP", home)
        .env("TMP", home)
        .env("TMPDIR", home)
        .env_remove("FIRECRAFT_CLI_CRASH_TEST")
        .output()
        .expect("the CLI runs")
}

/// Runs `id` with `params` and `extra` arguments.
fn run_with(home: &Path, id: &str, params: &Value, extra: &[&str]) -> Output {
    let file = home.join(format!("params-{id}.json"));
    std::fs::write(&file, params.to_string()).unwrap();
    let path = file.to_string_lossy().into_owned();
    let mut args = vec!["run", id, "--params-file", &path];
    args.extend_from_slice(extra);
    let output = cli(home, &args);
    std::fs::remove_file(&file).unwrap();
    output
}

/// The lines of a streamed command's standard output: its partial results, then its result.
fn lines(output: &Output) -> (Vec<Value>, Value) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut lines: Vec<Value> = String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let result = lines.pop().unwrap();
    (lines, result)
}

/// An emulator connection to the stand-in.
fn connection(home: &Path, emulator: &Server) -> String {
    let output = run_with(
        home,
        "connections.add_emulator",
        &json!({
            "project_id": "demo-project",
            "firestore": format!("127.0.0.1:{}", emulator.address().port()),
        }),
        &[],
    );
    assert_eq!(output.status.code(), Some(0));
    let added: Value = serde_json::from_slice(&output.stdout).unwrap();
    added["connection"]["id"].as_str().unwrap().to_owned()
}

fn users() -> Value {
    json!({"firecraft": "query", "formatVersion": 1, "parent": "",
    "structuredQuery": {
        "from": [{"collectionId": "users"}],
        "orderBy": [{"field": {"fieldPath": "n"}, "direction": "ASCENDING"}],
    }})
}

/// A query is paged to its end from the CLI: each run prints a JSON line per document as it
/// arrives and the page's result last, whose cursor and read time the next run is given.
#[test]
fn a_query_is_paged_to_its_end_from_the_cli() {
    covers!(E: "QA-051", "PRD-020");
    let home = TempDir::new("firecraft-cli-queries").unwrap();
    let emulator = firestore();
    let id = connection(home.path(), &emulator);
    let mut params = json!({"connection": id, "query": users(), "page_size": 10});
    let mut seen = Vec::new();
    let mut pages = 0_u32;
    loop {
        let (documents, page) = lines(&run_with(
            home.path(),
            "firestore.documents.query",
            &params,
            &[],
        ));
        pages = pages.saturating_add(1);
        assert_eq!(page["received"], documents.len());
        assert_eq!(page["spans_two_times"], false);
        seen.extend(
            documents
                .iter()
                .map(|line| line["document"]["data"]["n"].as_i64().unwrap()),
        );
        if page["more_may_follow"] == false {
            break;
        }
        assert!(pages < 5, "{page}");
        params["loaded"] = page["loaded"].clone();
        params["after"] = page["next"].clone();
        params["read_time"] = page["first_read_time"].clone();
    }
    assert_eq!(pages, 3);
    assert_eq!(seen, (0..DOCUMENTS).collect::<Vec<_>>());
}

/// PRD-015 and SEC-059: a page that would take the total above `safety.large_read_items` stops
/// before it is read, with exit code 1, `command.confirmation_required` whose `confirm` is the
/// threshold, and no item printed; `--confirm` with the threshold, or with any number above it,
/// reads up to that number, and the result says that more may exist.
#[test]
fn a_large_read_stops_until_confirmed_with_a_number_not_less_than_the_threshold() {
    covers!(E: "QA-051", "PRD-015", "SEC-059");
    let home = TempDir::new("firecraft-cli-large-read").unwrap();
    let emulator = firestore();
    let id = connection(home.path(), &emulator);
    let set = run_with(
        home.path(),
        "settings.set",
        &json!({"key": "safety.large_read_items", "value": 15}),
        &[],
    );
    assert_eq!(set.status.code(), Some(0));
    let params = json!({"connection": id, "query": users(), "page_size": 20});
    let refused = run_with(home.path(), "firestore.documents.query", &params, &[]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    let error: Value = serde_json::from_slice(&refused.stderr).unwrap();
    assert_eq!(error["error"]["code"], "command.confirmation_required");
    let facts = error["error"]["facts"].as_array().unwrap();
    assert!(
        facts.contains(&json!({"name": "confirm", "value": [15]}))
            && facts.contains(&json!({"name": "confirm_with", "value": [""]})),
        "{facts:?}"
    );
    assert_eq!(
        emulator
            .received()
            .iter()
            .filter(|request| request.path().ends_with(":runQuery"))
            .count(),
        0
    );
    for text in ["14", "018", "18.0"] {
        let wrong = run_with(
            home.path(),
            "firestore.documents.query",
            &params,
            &["--confirm", text],
        );
        assert_eq!(wrong.status.code(), Some(1), "{text}");
        assert!(wrong.stdout.is_empty());
    }

    let (documents, page) = lines(&run_with(
        home.path(),
        "firestore.documents.query",
        &params,
        &["--confirm", "15"],
    ));
    assert_eq!(documents.len(), 15);
    assert_eq!(page["loaded"], 15);
    assert_eq!(page["more_may_follow"], true);
    assert_eq!(page["confirmed_items_reached"], true);

    // Of several numbers the largest counts.
    let (documents, page) = lines(&run_with(
        home.path(),
        "firestore.documents.query",
        &params,
        &["--confirm", "18", "--confirm", "15"],
    ));
    assert_eq!(documents.len(), 18);
    assert_eq!(page["confirmed_items_reached"], true);

    // A listing is judged the same way.
    let listing = json!({"connection": id, "collection": "users", "page_size": 500});
    let refused = run_with(home.path(), "firestore.documents.list", &listing, &[]);
    assert_eq!(refused.status.code(), Some(1));
    let error: Value = serde_json::from_slice(&refused.stderr).unwrap();
    assert_eq!(error["error"]["code"], "command.confirmation_required");
    assert!(
        error["error"]["facts"]
            .as_array()
            .unwrap()
            .contains(&json!({"name": "items", "value": 500}))
    );
}

/// An aggregation and one query on two targets run from the CLI: the aggregation's labelled
/// results, and each target's documents marked with its index.
#[test]
fn an_aggregation_and_a_query_on_several_targets_run_from_the_cli() {
    covers!(E: "QA-051", "PRD-020");
    let home = TempDir::new("firecraft-cli-many").unwrap();
    let emulator = firestore();
    let id = connection(home.path(), &emulator);
    let mut counted = users();
    counted["aggregations"] = json!([
        {"alias": "all", "count": {}},
        {"alias": "total", "sum": {"field": {"fieldPath": "n"}}},
    ]);
    let (none, aggregated) = lines(&run_with(
        home.path(),
        "firestore.documents.aggregate",
        &json!({"connection": id, "query": counted}),
        &[],
    ));
    assert!(none.is_empty());
    assert_eq!(aggregated["results"][0]["value"], DOCUMENTS);
    assert_eq!(aggregated["results"][1]["function"], "sum");
    assert_eq!(aggregated["results"][1]["value"], 300);

    let (documents, many) = lines(&run_with(
        home.path(),
        "firestore.queries.run_many",
        &json!({
            "query": users(),
            "page_size": 10,
            "targets": [{"connection": id}, {"connection": id, "collection": "people"}],
        }),
        &[],
    ));
    assert_eq!(many["read"], 2);
    assert_eq!(many["documents"], 20);
    let targets: Vec<u64> = documents
        .iter()
        .map(|line| line["target"].as_u64().unwrap())
        .collect();
    assert_eq!(targets, [[0; 10], [1; 10]].concat());
}

/// A listing, a query, a run on several targets and a run of a saved query each print the
/// documents that can be read, count the one that cannot in the result and on standard error, and
/// succeed. Nothing of that document is printed anywhere.
#[test]
fn documents_that_cannot_be_read_are_counted_in_the_result_and_on_standard_error() {
    covers!(E: "SEC-061");
    let home = TempDir::new("firecraft-cli-unread").unwrap();
    let emulator = firestore();
    let id = connection(home.path(), &emulator);
    let mut query = users();
    query["structuredQuery"]["from"][0]["collectionId"] = json!("odd");
    let ran = |command: &str, params: &Value| {
        let output = run_with(home.path(), command, params, &[]);
        assert_eq!(output.status.code(), Some(0), "{command}");
        let said: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(
            said,
            json!({"warning": {
                "code": "firestore.documents_unread",
                "facts": [{"name": "unread", "value": 1}],
            }}),
            "{command}"
        );
        for stream in [&output.stdout, &output.stderr] {
            let text = String::from_utf8_lossy(stream);
            for held in ["held-field", "held-value", "laterValue", "u01"] {
                assert!(!text.contains(held), "{command}: {held}");
            }
        }
        output
    };

    let listed: Value = serde_json::from_slice(
        &ran(
            "firestore.documents.list",
            &json!({"connection": id, "collection": "odd", "page_size": 10}),
        )
        .stdout,
    )
    .unwrap();
    assert_eq!(listed["unread"], 1);
    assert_eq!(listed["entries"].as_array().unwrap().len(), 2);

    let (parts, page) = lines(&ran(
        "firestore.documents.query",
        &json!({"connection": id, "query": query, "page_size": 10}),
    ));
    assert_eq!(parts[0]["document"]["path"], "odd/u00");
    assert_eq!(parts[1], json!({"unread": 1}));
    assert_eq!(parts[2]["document"]["path"], "odd/u02");
    assert_eq!((&page["received"], &page["unread"]), (&json!(3), &json!(1)));

    let (_, many) = lines(&ran(
        "firestore.queries.run_many",
        &json!({"query": query, "page_size": 10, "targets": [{"connection": id}]}),
    ));
    assert_eq!(
        (&many["documents"], &many["unread"]),
        (&json!(2), &json!(1))
    );

    let saved = run_with(
        home.path(),
        "firestore.queries.save",
        &json!({"query": query, "name": "Odd", "scope": "all"}),
        &[],
    );
    let saved: Value = serde_json::from_slice(&saved.stdout).unwrap();
    let (parts, run) = lines(&ran(
        "firestore.queries.run",
        &json!({"id": saved["id"], "connection": id}),
    ));
    assert_eq!(parts.len(), 3);
    assert_eq!(run["page"]["unread"], 1);

    // A result that holds every document says nothing.
    let whole = run_with(
        home.path(),
        "firestore.documents.query",
        &json!({"connection": id, "query": users(), "page_size": 30}),
        &[],
    );
    assert_eq!(lines(&whole).1["unread"], 0);
    assert!(whole.stderr.is_empty());
}
