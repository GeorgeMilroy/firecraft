//! The Firestore emulator experiments of `docs/research/firestore-emulator-experiments.md` (E1 to
//! E29) as contract tests: each step sends the experiment's requests to the pinned emulator and
//! asserts what the knowledge register records as seen, so that an emulator that behaves
//! differently fails the test and names the entry to check again (QA-011).
//!
//! Starting a suite takes tens of seconds, so one test starts one suite and runs E2 to E29 as
//! named steps, and E1, which needs a configuration of its own, has a test of its own. A step that
//! finds something wrong does not stop the others: each finding is collected, and the test fails
//! once at the end with all of them, each naming its experiment and its register entry. Every
//! answer is printed, so a failed run shows what the emulator said.
//!
//! Every request goes to `127.0.0.1` on the suite's Firestore port, with `Authorization: Bearer
//! owner`, except those of E2, two of E1 and some of E25, which send no token on purpose.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::{EgressPolicy, Method};
use firecraft_testkit::emulators::{EmulatorSuite, Options, Service};
use serde_json::{Value, json};

use super::{Answer, ask, send};

/// What the steps found that differs from what the register records.
#[derive(Default)]
struct Findings {
    wrong: Vec<String>,
}

impl Findings {
    /// Records `what` under `experiment` and `entry` unless `holds`.
    fn expect(
        &mut self,
        experiment: &str,
        entry: &str,
        holds: bool,
        what: impl FnOnce() -> String,
    ) {
        if !holds {
            self.wrong
                .push(format!("{experiment} ({entry} to check again): {}", what()));
        }
    }

    /// Records a difference between `seen` and `expected`.
    fn equal<T: PartialEq + std::fmt::Debug>(
        &mut self,
        experiment: &str,
        entry: &str,
        label: &str,
        seen: &T,
        expected: &T,
    ) {
        self.expect(experiment, entry, seen == expected, || {
            format!("{label}: expected {expected:?}, seen {seen:?}")
        });
    }

    /// Records an answer that is not the error `status` with the `status` string `code` and a
    /// message containing `message`.
    fn error(
        &mut self,
        experiment: &str,
        entry: &str,
        label: &str,
        reply: &Reply,
        expected: (u16, &str, &str),
    ) {
        let (status, code, message) = expected;
        self.expect(
            experiment,
            entry,
            reply.status == status
                && reply.error_status() == code
                && reply.error_message().contains(message),
            || {
                format!(
                    "{label}: expected {status} {code} with a message containing {message:?}, \
                     seen {} {}",
                    reply.status,
                    shown(&reply.text)
                )
            },
        );
    }

    /// Records an answer that is not the emulator's bare `404 Not Found` of a path it does not
    /// serve.
    fn not_served(&mut self, experiment: &str, entry: &str, label: &str, reply: &Reply) {
        self.equal(
            experiment,
            entry,
            label,
            &(reply.status, reply.text.trim()),
            &(404, "Not Found"),
        );
    }

    /// Fails the test with every finding.
    fn finish(self) {
        assert!(
            self.wrong.is_empty(),
            "{} finding(s) differ from the knowledge register:\n{}",
            self.wrong.len(),
            self.wrong.join("\n")
        );
    }
}

/// One answer: the status, the body as JSON (`Null` when it is not JSON) and as text.
struct Reply {
    status: u16,
    json: Value,
    text: String,
}

impl Reply {
    fn from_answer(answer: &Answer) -> Self {
        Self {
            status: answer.status,
            json: serde_json::from_str(&answer.body).unwrap_or(Value::Null),
            text: answer.body.clone(),
        }
    }

    /// The `error.status` string of an error body.
    fn error_status(&self) -> &str {
        self.json["error"]["status"].as_str().unwrap_or_default()
    }

    /// The `error.message` of an error body.
    fn error_message(&self) -> &str {
        self.json["error"]["message"].as_str().unwrap_or_default()
    }

    /// The elements of a streamed answer (a JSON array over REST, KC-033).
    fn stream(&self) -> Vec<Value> {
        self.json.as_array().cloned().unwrap_or_default()
    }

    /// The documents of a `runQuery` answer, by their last path segment, in order.
    fn ids(&self) -> Vec<String> {
        self.stream()
            .iter()
            .filter_map(|message| message["document"]["name"].as_str())
            .filter_map(|name| name.rsplit('/').next())
            .map(str::to_owned)
            .collect()
    }

    /// The documents of a `runQuery` answer, by their path below the database's `documents`.
    fn paths(&self) -> Vec<String> {
        self.stream()
            .iter()
            .filter_map(|message| message["document"]["name"].as_str())
            .filter_map(|name| name.split_once("/documents/"))
            .map(|(_, path)| path.to_owned())
            .collect()
    }

    /// The documents of a `documents.list` answer, by their path below the database's
    /// `documents`, in order.
    fn listed(&self) -> Vec<String> {
        self.json["documents"]
            .as_array()
            .map(|documents| {
                documents
                    .iter()
                    .filter_map(|document| document["name"].as_str())
                    .filter_map(|name| name.split_once("/documents/"))
                    .map(|(_, path)| path.to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The names of the fields of a document answer.
    fn fields(&self) -> Vec<String> {
        self.json["fields"]
            .as_object()
            .map(|fields| fields.keys().cloned().collect())
            .unwrap_or_default()
    }
}

/// The text of an answer, cut to a length a test log can show.
fn shown(text: &str) -> String {
    const MAX: usize = 1500;
    if text.len() <= MAX {
        return text.to_owned();
    }
    let mut end = MAX;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes)", &text[..end], text.len())
}

/// The suite's Firestore emulator, as the steps address it.
struct Firestore {
    client: NativeHttpClient,
    port: u16,
    origin: String,
    project: String,
}

impl Firestore {
    fn new(suite: &EmulatorSuite) -> Self {
        let endpoint = suite.endpoint(Service::Firestore);
        Self {
            client: NativeHttpClient::new(EgressPolicy::fixed()).unwrap(),
            port: endpoint.port(),
            origin: endpoint.origin(),
            project: suite.project_id().to_owned(),
        }
    }

    /// `projects/{p}/databases/{database}`.
    fn database(&self, database: &str) -> String {
        format!("projects/{}/databases/{database}", self.project)
    }

    /// The full name of the document at `path` in `(default)`.
    fn name(&self, path: &str) -> String {
        format!("{}/documents/{path}", self.database("(default)"))
    }

    /// The URL of a resource name of the REST API.
    fn url(&self, resource: &str) -> String {
        format!("{}/v1/{resource}", self.origin)
    }

    /// The URL of the documents of `database`, followed by `rest` (a path or a `:method`).
    fn documents_of(&self, database: &str, rest: &str) -> String {
        format!("{}/documents{rest}", self.url(&self.database(database)))
    }

    /// The URL of `(default)`'s documents, followed by `rest`.
    fn documents(&self, rest: &str) -> String {
        self.documents_of("(default)", rest)
    }

    /// Sends one request with `Authorization: Bearer owner` and prints what came back.
    async fn call(&self, step: &str, method: Method, url: &str, body: &Value) -> Reply {
        let payload = if body.is_null() {
            String::new()
        } else {
            serde_json::to_string(body).unwrap()
        };
        self.call_text(step, method, url, payload).await
    }

    /// Sends one request whose body is `payload` as written, with `Authorization: Bearer owner`,
    /// and prints what came back.
    async fn call_text(&self, step: &str, method: Method, url: &str, payload: String) -> Reply {
        let (status, bytes) = send(
            &self.client,
            method,
            url,
            "application/json",
            payload.into_bytes(),
        )
        .await;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let path = url.strip_prefix(&self.origin).unwrap_or(url);
        eprintln!("{step}: {method:?} {path} -> {status}\n{}\n", shown(&text));
        Reply { status, json, text }
    }

    async fn get(&self, step: &str, url: &str) -> Reply {
        self.call(step, Method::Get, url, &Value::Null).await
    }

    async fn post(&self, step: &str, url: &str, body: &Value) -> Reply {
        self.call(step, Method::Post, url, body).await
    }

    /// Creates `c/d` in `database` with a `POST` and no `Authorization` header, on a bare
    /// connection, as a client that is not signed in would.
    fn create_without_token(&self, step: &str, database: &str) -> Reply {
        let path = format!(
            "/v1/projects/{}/databases/{database}/documents/c?documentId=d",
            self.project
        );
        self.without_token(step, "POST", &path, Some(r#"{"fields":{}}"#))
    }

    /// Sends `method` to `path` (from `/v1/…`) with no `Authorization` header, on a bare
    /// connection, with `body` as JSON when there is one.
    fn without_token(&self, step: &str, method: &str, path: &str, body: Option<&str>) -> Reply {
        let port = self.port;
        let content = body.map_or_else(String::new, |body| {
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
        });
        let answer = ask(
            port,
            &format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\
                 {content}\r\n{}",
                body.unwrap_or_default()
            ),
        );
        eprintln!(
            "{step}: {method} {path} without a token -> {}\n{}\n",
            answer.status,
            shown(&answer.body)
        );
        Reply::from_answer(&answer)
    }

    /// One `commit` of `writes`.
    async fn commit(&self, step: &str, writes: &[Value]) -> Reply {
        self.post(
            step,
            &self.documents(":commit"),
            &json!({ "writes": writes }),
        )
        .await
    }

    /// Writes the document at `path` with `fields` (REST values) through `commit`, and returns
    /// its update time.
    async fn put(&self, path: &str, fields: &Value) -> String {
        let reply = self
            .commit(
                &format!("write {path}"),
                &[json!({ "update": { "name": self.name(path), "fields": fields } })],
            )
            .await;
        assert_eq!(reply.status, 200, "writing {path}: {}", reply.text);
        reply.json["writeResults"][0]["updateTime"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// Runs a structured query over `(default)`'s root.
    async fn query(&self, step: &str, query: &Value) -> Reply {
        self.post(
            step,
            &self.documents(":runQuery"),
            &json!({ "structuredQuery": query }),
        )
        .await
    }

    /// Runs an aggregation.
    async fn aggregate(&self, step: &str, query: &Value, aggregations: &Value) -> Reply {
        self.post(
            step,
            &self.documents(":runAggregationQuery"),
            &json!({ "structuredAggregationQuery": {
                "structuredQuery": query,
                "aggregations": aggregations,
            } }),
        )
        .await
    }
}

/// An integer value in its REST form.
fn int(value: i64) -> Value {
    json!({ "integerValue": value.to_string() })
}

/// Owned strings, for comparing lists of names.
fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

/// The REST form of a vector (KC-035a).
fn vector(values: &[f64]) -> Value {
    let values: Vec<Value> = values
        .iter()
        .map(|value| json!({ "doubleValue": value }))
        .collect();
    json!({ "mapValue": { "fields": {
        "__type__": { "stringValue": "__vector__" },
        "value": { "arrayValue": { "values": values } },
    } } })
}

/// A time as RFC 3339 in UTC with microseconds, as Firestore writes `readTime`.
fn rfc3339(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap();
    let seconds = i64::try_from(since.as_secs()).unwrap();
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Days to a civil date (H. Hinnant, `civil_from_days`).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:06}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        since.subsec_micros()
    )
}

/// Percent-encodes every byte but the unreserved characters of RFC 3986.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// E1: a `firebase.json` with two `firestore` entries, `(default)` with the harness's closed rules
/// and `named-db` with rules of its own that allow reads and refuse writes. The CLI warns that
/// the emulator does not support several databases and loads no rules file, so the emulator falls
/// back to open rules for every database; `named-db` is served without having been created
/// (KC-321, KC-525, KC-526).
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn a_second_database_in_firebase_json_at_startup() {
    firecraft_testkit::covers!(C: "QA-050");
    let suite = EmulatorSuite::start_with(Options {
        named_database: Some("named-db"),
        ..Options::default()
    })
    .unwrap();
    let firestore = Firestore::new(&suite);
    let mut found = Findings::default();
    let project = firestore.project.clone();
    let (e1, kc321, kc525, kc526) = ("E1", "KC-321", "KC-525", "KC-526");

    // Before any other request: the documents of `named-db`. The emulator serves no path that
    // ends at `documents`, for `(default)` either, so this cannot show whether `named-db` exists;
    // a collection of it can.
    let named = firestore
        .get(
            "E1 named-db documents",
            &firestore.documents_of("named-db", ""),
        )
        .await;
    found.not_served(e1, kc321, "GET named-db/documents", &named);
    let coverage = firestore
        .get(
            "E1 rule coverage",
            &format!(
                "{}/emulator/v1/projects/{project}:ruleCoverage",
                firestore.origin
            ),
        )
        .await;
    found.equal(e1, kc525, "rule coverage status", &coverage.status, &200);
    let files = coverage.json["rules"]["files"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let names: Vec<&str> = files
        .iter()
        .filter_map(|file| file["name"].as_str())
        .collect();
    found.equal(
        e1,
        kc525,
        "rules files the emulator holds",
        &names,
        &vec!["OPEN_RULES"],
    );
    let content = files
        .first()
        .and_then(|file| file["content"].as_str())
        .unwrap_or_default();
    found.expect(
        e1,
        kc525,
        content.contains("allow read, write: if true;"),
        || format!("the rules held are not the open rules: {content:?}"),
    );
    let root = firestore
        .get("E1 (default) documents", &firestore.documents(""))
        .await;
    found.not_served(e1, kc321, "GET (default)/documents", &root);
    let collection = firestore
        .get(
            "E1 a collection of named-db",
            &firestore.documents_of("named-db", "/c"),
        )
        .await;
    found.equal(
        e1,
        kc321,
        "listing a collection of named-db",
        &(collection.status, &collection.json),
        &(200, &json!({})),
    );
    let databases = firestore
        .get(
            "E1 database list",
            &firestore.url(&format!("projects/{project}/databases")),
        )
        .await;
    found.not_served(e1, kc526, "GET databases", &databases);
    // Neither rules file was loaded: the closed rules of `(default)` and the rules of `named-db`,
    // which refuse writes, would each refuse a write without a token.
    for database in ["(default)", "named-db"] {
        let created =
            firestore.create_without_token(&format!("E1 {database} without a token"), database);
        found.equal(
            e1,
            kc525,
            &format!("creating a document in {database} without a token"),
            &created.status,
            &200,
        );
    }
    let output = suite.output();
    for line in [
        "Cloud Firestore Emulator does not support multiple databases yet.",
        "Did not find a Cloud Firestore rules file specified in a firebase.json config file.",
        "The emulator will default to allowing all reads and writes.",
    ] {
        found.expect(e1, kc525, output.contains(line), || {
            format!(
                "the CLI did not print {line:?}; its output:\n{}",
                shown(&output)
            )
        });
    }

    suite.stop().unwrap();
    found.finish();
}

/// E2 to E29 against one suite of the default configuration: one `firestore` entry with the
/// harness's closed rules.
#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_firestore_emulator_answers_as_the_register_records() {
    firecraft_testkit::covers!(C: "QA-050");
    let suite = EmulatorSuite::start().unwrap();
    let firestore = Firestore::new(&suite);
    let mut found = Findings::default();

    e2_rules_of_an_implicit_database(&firestore, &mut found);
    e3_database_ids(&firestore, &mut found).await;
    e4_admin_api(&firestore, &mut found).await;
    e5_reads_at_a_past_time(&firestore, &mut found).await;
    e6_aggregations(&firestore, &mut found).await;
    e7_query_explain(&firestore, &mut found).await;
    e8_preconditions(&firestore, &mut found).await;
    e9_vectors(&firestore, &mut found).await;
    e10_show_missing(&firestore, &mut found).await;
    e11_size_limits(&firestore, &mut found).await;
    e12_skipped_results(&firestore, &mut found).await;
    e13_recursive_listing(&firestore, &mut found).await;
    e14_backslash_in_field_paths(&firestore, &mut found).await;
    e15_order_with_an_inequality(&firestore, &mut found).await;
    e16_the_document_name_in_queries(&firestore, &mut found).await;
    e17_range_filters_and_types(&firestore, &mut found).await;
    e18_page_sizes(&firestore, &mut found).await;
    e19_special_characters_in_ids(&firestore, &mut found).await;
    e20_update_time_in_the_query(&firestore, &mut found).await;
    e21_descending_name_after_a_field(&firestore, &mut found).await;
    e22_read_time_on_paging_methods(&firestore, &mut found).await;
    e23_create_an_existing_document(&firestore, &mut found).await;
    e24_an_edit_as_one_commit_write(&firestore, &mut found).await;
    e25_the_admin_token_against_closed_rules(&firestore, &mut found).await;
    e26_a_negative_zero_on_a_round_trip(&firestore, &mut found).await;
    e27_the_create_time_after_a_create(&firestore, &mut found).await;
    e28_integers_and_doubles_in_equality_filters(&firestore, &mut found).await;
    e29_the_length_of_a_document_name(&firestore, &mut found).await;

    suite.stop().unwrap();
    found.finish();
}

/// The rules the emulator loaded for the project, the harness's closed rules, apply to a database
/// never named before as to `(default)`: both refuse with the line of the one rules file.
fn e2_rules_of_an_implicit_database(firestore: &Firestore, found: &mut Findings) {
    for database in ["fresh-db", "(default)"] {
        let created =
            firestore.create_without_token(&format!("E2 {database} without a token"), database);
        found.error(
            "E2",
            "KC-321",
            &format!("creating a document in {database} without a token"),
            &created,
            (403, "PERMISSION_DENIED", "false for 'create' @ L5"),
        );
    }
}

/// A database ID that production refuses (KC-522) is accepted, and the database is created.
async fn e3_database_ids(firestore: &Firestore, found: &mut Findings) {
    let (e3, kc321) = ("E3", "KC-321");
    let invalid = "Not_A_Valid_ID";
    let root = firestore
        .get("E3 documents", &firestore.documents_of(invalid, ""))
        .await;
    found.not_served(e3, kc321, "GET Not_A_Valid_ID/documents", &root);
    let list = firestore
        .get("E3 a collection", &firestore.documents_of(invalid, "/c"))
        .await;
    found.equal(
        e3,
        kc321,
        "listing a collection",
        &(list.status, &list.json),
        &(200, &json!({})),
    );
    let url = firestore.documents_of(invalid, "/c/d");
    let write = firestore
        .call(
            "E3 write",
            Method::Patch,
            &url,
            &json!({ "fields": { "v": int(1) } }),
        )
        .await;
    found.equal(e3, kc321, "writing c/d", &write.status, &200);
    let read = firestore.get("E3 read back", &url).await;
    found.equal(
        e3,
        kc321,
        "reading c/d back",
        &(read.status, &read.json["fields"]),
        &(200, &json!({ "v": int(1) })),
    );
}

/// The emulator does not serve the Admin API's database list or a database resource.
async fn e4_admin_api(firestore: &Firestore, found: &mut Findings) {
    let list = firestore
        .get(
            "E4 list",
            &firestore.url(&format!("projects/{}/databases", firestore.project)),
        )
        .await;
    found.not_served("E4", "KC-526", "GET databases", &list);
    let get = firestore
        .get("E4 get", &firestore.url(&firestore.database("(default)")))
        .await;
    found.not_served("E4", "KC-526", "GET databases/(default)", &get);
}

/// The emulator keeps past versions and reads them at a `readTime` given in a request body; a
/// `readTime` in the query of `get` is read as 0 and refused (KC-546).
async fn e5_reads_at_a_past_time(firestore: &Firestore, found: &mut Findings) {
    let (e5, kc121, kc546) = ("E5", "KC-121", "KC-546");
    firestore.put("e5/d", &json!({ "v": int(1) })).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let between = rfc3339(SystemTime::now());
    tokio::time::sleep(Duration::from_secs(1)).await;
    firestore.put("e5/d", &json!({ "v": int(2) })).await;
    let old = rfc3339(SystemTime::now() - Duration::from_secs(2 * 3600));
    let ahead = rfc3339(SystemTime::now() + Duration::from_secs(60));

    for (label, time) in [
        ("between the writes", between.clone()),
        ("two hours back", old.clone()),
        ("a minute ahead", ahead.clone()),
        ("between the writes, encoded", encode(&between)),
    ] {
        let reply = firestore
            .get(
                &format!("E5 get {label}"),
                &firestore.documents(&format!("/e5/d?readTime={time}")),
            )
            .await;
        found.error(
            e5,
            kc546,
            &format!("get with readTime {label} in the query"),
            &reply,
            (
                400,
                "INVALID_ARGUMENT",
                "Only timestamps past epoch are supported.",
            ),
        );
    }
    let batch = firestore
        .post(
            "E5 batchGet between the writes",
            &firestore.documents(":batchGet"),
            &json!({ "documents": [firestore.name("e5/d")], "readTime": between }),
        )
        .await;
    found.equal(
        e5,
        kc121,
        "batchGet between the writes",
        &(batch.status, &batch.json[0]["found"]["fields"]["v"]),
        &(200, &int(1)),
    );
    let query = |time: &str| {
        json!({
            "structuredQuery": { "from": [{ "collectionId": "e5" }] },
            "readTime": time,
        })
    };
    let past = firestore
        .post(
            "E5 runQuery between the writes",
            &firestore.documents(":runQuery"),
            &query(&between),
        )
        .await;
    found.equal(
        e5,
        kc121,
        "runQuery between the writes",
        &(past.status, &past.json[0]["document"]["fields"]["v"]),
        &(200, &int(1)),
    );
    let before = firestore
        .post(
            "E5 runQuery two hours back",
            &firestore.documents(":runQuery"),
            &query(&old),
        )
        .await;
    let messages = before.stream();
    found.equal(
        e5,
        kc121,
        "runQuery two hours back: status, documents, messages",
        &(before.status, before.ids().len(), messages.len()),
        &(200, 0, 1),
    );
    found.equal(
        e5,
        kc121,
        "runQuery two hours back: the readTime echoed",
        &messages.first().map(|message| message["readTime"].clone()),
        &Some(json!(old)),
    );
    let future = firestore
        .post(
            "E5 runQuery a minute ahead",
            &firestore.documents(":runQuery"),
            &query(&ahead),
        )
        .await;
    found.error(
        e5,
        kc121,
        "runQuery a minute ahead",
        &future,
        (
            400,
            "INVALID_ARGUMENT",
            "The requested 'read_time' cannot be in the future.",
        ),
    );
}

/// Aggregations run as Google describes them, with the limit of five.
async fn e6_aggregations(firestore: &Firestore, found: &mut Findings) {
    let e6 = "E6";
    firestore.put("e6/a", &json!({ "n": int(1) })).await;
    firestore
        .put("e6/b", &json!({ "n": { "doubleValue": 2.5 } }))
        .await;
    firestore
        .put("e6/c", &json!({ "n": { "stringValue": "x" } }))
        .await;
    firestore.put("e6/d", &json!({ "n": int(3) })).await;
    firestore.put("e6/e", &json!({ "m": int(1) })).await;
    let from = json!({ "from": [{ "collectionId": "e6" }] });
    let field = json!({ "fieldPath": "n" });

    let mixed = firestore
        .aggregate(
            "E6 count, sum and avg over integers, a double and a string",
            &from,
            &json!([
                { "alias": "c", "count": {} },
                { "alias": "s", "sum": { "field": field } },
                { "alias": "a", "avg": { "field": field } },
            ]),
        )
        .await;
    let fields = &mixed.json[0]["result"]["aggregateFields"];
    found.equal(e6, "KC-534", "status", &mixed.status, &200);
    // Combined with aggregations on `n`, the count covers only the documents holding `n`.
    found.equal(
        e6,
        "KC-534",
        "count beside sum and avg",
        &fields["c"],
        &int(4),
    );
    found.equal(
        e6,
        "KC-536",
        "sum of 1, 2.5, 3 and a string",
        &fields["s"],
        &json!({ "doubleValue": 6.5 }),
    );
    let average = fields["a"]["doubleValue"].as_f64().unwrap_or(f64::NAN);
    found.expect(e6, "KC-537", (average - 6.5 / 3.0).abs() < 1e-12, || {
        format!(
            "avg of 1, 2.5, 3 and a string: expected 6.5 / 3, seen {}",
            fields["a"]
        )
    });

    let alone = firestore
        .aggregate(
            "E6 count alone",
            &from,
            &json!([{ "alias": "c", "count": {} }]),
        )
        .await;
    found.equal(
        e6,
        "KC-534",
        "count alone",
        &alone.json[0]["result"]["aggregateFields"]["c"],
        &int(5),
    );

    let integers = firestore
        .aggregate(
            "E6 integers only, without aliases",
            &json!({
                "from": [{ "collectionId": "e6" }],
                "where": { "fieldFilter": {
                    "field": field, "op": "IN",
                    "value": { "arrayValue": { "values": [int(1), int(3)] } },
                } },
            }),
            &json!([
                { "sum": { "field": field } },
                { "avg": { "field": field } },
                { "count": { "upTo": "1" } },
            ]),
        )
        .await;
    let fields = &integers.json[0]["result"]["aggregateFields"];
    found.equal(
        e6,
        "KC-534",
        "the names given without aliases",
        &fields
            .as_object()
            .map(|fields| fields.keys().cloned().collect::<Vec<_>>()),
        &Some(strings(&["field_1", "field_2", "field_3"])),
    );
    found.equal(
        e6,
        "KC-536",
        "sum of the integers 1 and 3",
        &fields["field_1"],
        &int(4),
    );
    found.equal(
        e6,
        "KC-537",
        "avg of the integers 1 and 3",
        &fields["field_2"],
        &json!({ "doubleValue": 2.0 }),
    );
    found.equal(
        e6,
        "KC-535",
        "count up to 1 of two documents",
        &fields["field_3"],
        &int(1),
    );

    let six: Vec<Value> = (0..6)
        .map(|index| json!({ "alias": format!("c{index}"), "count": {} }))
        .collect();
    let six = firestore
        .aggregate("E6 six aggregations", &from, &Value::Array(six))
        .await;
    found.error(
        e6,
        "KC-534",
        "six aggregations",
        &six,
        (
            400,
            "INVALID_ARGUMENT",
            "The maximum number of aggregations allowed in an aggregation query is 5. Received: 6",
        ),
    );
}

/// `explainOptions` is ignored: the query runs and no `explainMetrics` comes back.
async fn e7_query_explain(firestore: &Firestore, found: &mut Findings) {
    firestore.put("e7/a", &json!({ "n": int(1) })).await;
    let reply = firestore
        .post(
            "E7 runQuery with explainOptions",
            &firestore.documents(":runQuery"),
            &json!({
                "structuredQuery": { "from": [{ "collectionId": "e7" }] },
                "explainOptions": { "analyze": true },
            }),
        )
        .await;
    found.equal(
        "E7",
        "KC-528",
        "status and documents",
        &(reply.status, reply.ids()),
        &(200, strings(&["a"])),
    );
    found.expect(
        "E7",
        "KC-528",
        reply
            .stream()
            .iter()
            .all(|message| message.get("explainMetrics").is_none()),
        || String::from("an answer carried explainMetrics"),
    );
}

/// Each failed precondition answers the same status in `patch`, `delete` and `commit`, and the
/// same code per write in `batchWrite`.
async fn e8_preconditions(firestore: &Firestore, found: &mut Findings) {
    let (e8, kc541) = ("E8", "KC-541");
    firestore.put("e8/d", &json!({ "v": int(1) })).await;
    let wrong_time = "2000-01-01T00:00:00Z";
    let exists = (409, "ALREADY_EXISTS", "entity already exists");
    let stale = (
        400,
        "FAILED_PRECONDITION",
        "does not match the required base version",
    );
    let missing = (404, "NOT_FOUND", "no entity to update");
    let fields = json!({ "fields": { "v": int(2) } });

    let reply = firestore
        .call(
            "E8 patch exists=false",
            Method::Patch,
            &firestore.documents("/e8/d?currentDocument.exists=false"),
            &fields,
        )
        .await;
    found.error(e8, kc541, "patch, exists=false, existing", &reply, exists);
    let reply = firestore
        .call(
            "E8 patch wrong updateTime",
            Method::Patch,
            &firestore.documents(&format!("/e8/d?currentDocument.updateTime={wrong_time}")),
            &fields,
        )
        .await;
    found.error(e8, kc541, "patch, wrong updateTime", &reply, stale);
    let reply = firestore
        .call(
            "E8 delete exists=true",
            Method::Delete,
            &firestore.documents("/e8/missing?currentDocument.exists=true"),
            &Value::Null,
        )
        .await;
    found.error(e8, kc541, "delete, exists=true, missing", &reply, missing);

    let writes = [
        json!({ "update": { "name": firestore.name("e8/d"), "fields": { "v": int(3) } },
                "currentDocument": { "exists": false } }),
        json!({ "update": { "name": firestore.name("e8/d"), "fields": { "v": int(3) } },
                "currentDocument": { "updateTime": wrong_time } }),
        json!({ "delete": firestore.name("e8/missing"), "currentDocument": { "exists": true } }),
    ];
    for ((label, expected), write) in [
        ("commit, exists=false, existing", exists),
        ("commit, wrong updateTime", stale),
        ("commit, exists=true, missing", missing),
    ]
    .into_iter()
    .zip(&writes)
    {
        let reply = firestore
            .commit(&format!("E8 {label}"), std::slice::from_ref(write))
            .await;
        found.error(e8, kc541, label, &reply, expected);
    }

    let batch_write = firestore.documents(":batchWrite");
    let twice = firestore
        .post(
            "E8 batchWrite naming one document twice",
            &batch_write,
            &json!({ "writes": writes }),
        )
        .await;
    found.error(
        e8,
        kc541,
        "batchWrite naming one document twice",
        &twice,
        (
            400,
            "INVALID_ARGUMENT",
            "the same document cannot be written more than once in a single request",
        ),
    );
    firestore.put("e8/e", &json!({ "v": int(1) })).await;
    let batch = firestore
        .post(
            "E8 batchWrite",
            &batch_write,
            &json!({ "writes": [
                writes[0],
                { "update": { "name": firestore.name("e8/e"), "fields": { "v": int(3) } },
                  "currentDocument": { "updateTime": wrong_time } },
                writes[2],
                { "update": { "name": firestore.name("e8/f"), "fields": { "v": int(3) } } },
            ] }),
        )
        .await;
    let codes: Vec<Option<i64>> = batch.json["status"]
        .as_array()
        .map(|statuses| {
            statuses
                .iter()
                .map(|status| status["code"].as_i64())
                .collect()
        })
        .unwrap_or_default();
    // ALREADY_EXISTS, FAILED_PRECONDITION, NOT_FOUND, and an empty status for the write that
    // succeeded.
    found.equal(
        e8,
        kc541,
        "batchWrite: status and the code of each write",
        &(batch.status, codes),
        &(200, vec![Some(6), Some(9), Some(5), None]),
    );
    let times: Vec<bool> = batch.json["writeResults"]
        .as_array()
        .map(|results| {
            results
                .iter()
                .map(|result| result.get("updateTime").is_some())
                .collect()
        })
        .unwrap_or_default();
    found.equal(
        e8,
        kc541,
        "batchWrite: which write results carry an updateTime",
        &times,
        &vec![false, false, false, true],
    );
}

/// The map form of a vector is stored as it was sent and is treated as a vector by `findNearest`;
/// a plain array of the same numbers is not.
async fn e9_vectors(firestore: &Firestore, found: &mut Findings) {
    let (e9, kc531) = ("E9", "KC-531");
    firestore
        .put("e9/v", &json!({ "e": vector(&[1.0, 2.0]) }))
        .await;
    firestore
        .put(
            "e9/w",
            &json!({ "e": { "arrayValue": { "values": [
                { "doubleValue": 1.0 }, { "doubleValue": 2.0 }
            ] } } }),
        )
        .await;
    let read = firestore
        .get("E9 read back", &firestore.documents("/e9/v"))
        .await;
    found.equal(
        e9,
        kc531,
        "the vector read back",
        &(read.status, &read.json["fields"]["e"]),
        &(200, &vector(&[1.0, 2.0])),
    );
    let nearest = firestore
        .query(
            "E9 findNearest",
            &json!({
                "from": [{ "collectionId": "e9" }],
                "findNearest": {
                    "vectorField": { "fieldPath": "e" },
                    "queryVector": vector(&[1.0, 2.5]),
                    "distanceMeasure": "EUCLIDEAN",
                    "limit": 5,
                    "distanceResultField": "d",
                },
            }),
        )
        .await;
    found.equal(
        e9,
        kc531,
        "findNearest: status and documents",
        &(nearest.status, nearest.ids()),
        &(200, strings(&["v"])),
    );
    found.equal(
        e9,
        kc531,
        "findNearest: the distance",
        &nearest.json[0]["document"]["fields"]["d"],
        &json!({ "doubleValue": 0.5 }),
    );
}

/// `showMissing` lists a missing parent with its name alone, refuses an order, takes a field
/// mask, and with `recursive` answers as without it.
async fn e10_show_missing(firestore: &Firestore, found: &mut Findings) {
    let (e10, kc532) = ("E10", "KC-532");
    firestore.put("e10/real", &json!({ "x": int(1) })).await;
    firestore
        .put("e10/parent/sub/child", &json!({ "x": int(2) }))
        .await;
    let both = strings(&["e10/parent", "e10/real"]);
    let plain = firestore
        .get(
            "E10 showMissing",
            &firestore.documents("/e10?showMissing=true"),
        )
        .await;
    found.equal(
        e10,
        kc532,
        "showMissing: status and documents",
        &(plain.status, plain.listed()),
        &(200, both.clone()),
    );
    let missing = plain.json["documents"][0]
        .as_object()
        .map(|entry| entry.keys().cloned().collect::<Vec<_>>());
    found.equal(
        e10,
        kc532,
        "showMissing: the fields of a missing entry",
        &missing,
        &Some(strings(&["name"])),
    );
    let ordered = firestore
        .get(
            "E10 showMissing with orderBy",
            &firestore.documents("/e10?showMissing=true&orderBy=x"),
        )
        .await;
    found.error(
        e10,
        kc532,
        "showMissing with orderBy",
        &ordered,
        (
            400,
            "INVALID_ARGUMENT",
            "cannot specify an order when show_missing is true",
        ),
    );
    let masked = firestore
        .get(
            "E10 showMissing with a mask",
            &firestore.documents("/e10?showMissing=true&mask.fieldPaths=x"),
        )
        .await;
    found.equal(
        e10,
        kc532,
        "showMissing with a mask",
        &(masked.status, masked.listed()),
        &(200, both.clone()),
    );
    let recursive = firestore
        .get(
            "E10 showMissing with recursive",
            &firestore.documents("/e10?showMissing=true&recursive=true"),
        )
        .await;
    found.equal(
        e10,
        kc532,
        "showMissing with recursive",
        &(recursive.status, recursive.listed()),
        &(200, both),
    );
}

/// The emulator refuses a string value over the Standard edition's limit and a document over
/// 1 MiB.
async fn e11_size_limits(firestore: &Firestore, found: &mut Findings) {
    let big = "x".repeat(1_153_434);
    let reply = firestore
        .call(
            "E11 a string of 1.1 MiB",
            Method::Patch,
            &firestore.documents("/e11/big?mask.fieldPaths=none"),
            &json!({ "fields": { "s": { "stringValue": big } } }),
        )
        .await;
    found.error(
        "E11",
        "KC-523",
        "a string of 1.1 MiB",
        &reply,
        (
            400,
            "INVALID_ARGUMENT",
            "The value of property \"s\" is longer than 1048487 bytes.",
        ),
    );
    let half = "x".repeat(600_000);
    let reply = firestore
        .call(
            "E11 two strings of 600,000 bytes",
            Method::Patch,
            &firestore.documents("/e11/two?mask.fieldPaths=none"),
            &json!({ "fields": {
                "s": { "stringValue": half },
                "t": { "stringValue": half },
            } }),
        )
        .await;
    found.error(
        "E11",
        "KC-523",
        "a document of two strings of 600,000 bytes",
        &reply,
        (
            400,
            "INVALID_ARGUMENT",
            "maximum entity size is 1048576 bytes",
        ),
    );
}

/// Every message but the last carries `skippedResults`, and each carries the whole offset.
async fn e12_skipped_results(firestore: &Firestore, found: &mut Findings) {
    let writes: Vec<Value> = (1..=5)
        .map(|n| {
            json!({ "update": { "name": firestore.name(&format!("e12/d{n}")),
                                "fields": { "n": int(n) } } })
        })
        .collect();
    let written = firestore.commit("E12 five documents", &writes).await;
    assert_eq!(written.status, 200, "{}", written.text);
    let reply = firestore
        .query(
            "E12 offset 2",
            &json!({ "from": [{ "collectionId": "e12" }], "offset": 2 }),
        )
        .await;
    found.equal(
        "E12",
        "KC-533",
        "status and documents",
        &(reply.status, reply.ids()),
        &(200, strings(&["d3", "d4", "d5"])),
    );
    let skipped: Vec<Option<i64>> = reply
        .stream()
        .iter()
        .map(|message| message["skippedResults"].as_i64())
        .collect();
    found.equal(
        "E12",
        "KC-533",
        "skippedResults of each message",
        &skipped,
        &vec![Some(2), Some(2), None],
    );
}

/// `recursive=true` with a collection ID lists that collection's subtree; with an empty
/// collection ID (a trailing slash) every collection under the parent; without it the URL names
/// the document itself.
async fn e13_recursive_listing(firestore: &Firestore, found: &mut Findings) {
    let (e13, kc538) = ("E13", "KC-538");
    firestore.put("e13/p", &json!({ "x": int(0) })).await;
    firestore.put("e13/p/a/1", &json!({ "x": int(1) })).await;
    firestore
        .put("e13/p/a/1/deep/2", &json!({ "x": int(2) }))
        .await;
    firestore.put("e13/p/b/3", &json!({ "x": int(3) })).await;

    let with = firestore
        .get(
            "E13 with a collection ID",
            &firestore.documents("/e13/p/a?recursive=true"),
        )
        .await;
    found.equal(
        e13,
        kc538,
        "with a collection ID",
        &(with.status, with.listed()),
        &(200, strings(&["e13/p/a/1", "e13/p/a/1/deep/2"])),
    );
    let slash = firestore
        .get(
            "E13 with a trailing slash",
            &firestore.documents("/e13/p/?recursive=true"),
        )
        .await;
    found.equal(
        e13,
        kc538,
        "with an empty collection ID (a trailing slash)",
        &(slash.status, slash.listed()),
        &(
            200,
            strings(&["e13/p/a/1", "e13/p/a/1/deep/2", "e13/p/b/3"]),
        ),
    );
    let without = firestore
        .get(
            "E13 without a collection ID",
            &firestore.documents("/e13/p?recursive=true"),
        )
        .await;
    found.equal(
        e13,
        kc538,
        "without a collection ID: the document itself",
        &(without.status, without.json["name"].as_str()),
        &(200, Some(firestore.name("e13/p").as_str())),
    );
    let root = firestore
        .get(
            "E13 at the root without a collection ID",
            &firestore.documents("?recursive=true"),
        )
        .await;
    found.not_served(e13, kc538, "at the root without a collection ID", &root);
    let root = firestore
        .get(
            "E13 at the root with a trailing slash",
            &firestore.documents("/?recursive=true"),
        )
        .await;
    let listed = root.listed();
    found.expect(
        e13,
        kc538,
        root.status == 200
            && listed.contains(&String::from("e10/parent/sub/child"))
            && listed.contains(&String::from("e13/p/b/3")),
        || {
            format!(
                "at the root with a trailing slash: expected 200 listing documents of every \
                 collection at any depth, seen {} {listed:?}",
                root.status
            )
        },
    );
}

/// In a quoted field path the emulator takes `\\` as a backslash and `` \` `` as a backtick; a
/// backslash before another character is accepted but names neither `a\b` nor `ab`.
async fn e14_backslash_in_field_paths(firestore: &Firestore, found: &mut Findings) {
    let (e14, kc542) = ("E14", "KC-542");
    let mask = |path: &str, mask: &str| {
        firestore.documents(&format!("/{path}?updateMask.fieldPaths={}", encode(mask)))
    };
    for (label, path, field, quoted, written) in [
        (
            "`a\\\\b` for a\\b",
            "e14/one",
            "a\\b",
            "`a\\\\b`",
            vec!["a\\b"],
        ),
        ("`a\\b` for a\\b", "e14/two", "a\\b", "`a\\b`", vec![]),
        ("`a\\b` for ab", "e14/four", "ab", "`a\\b`", vec![]),
        (
            "`a\\`b` for a`b",
            "e14/three",
            "a`b",
            "`a\\`b`",
            vec!["a`b"],
        ),
    ] {
        let reply = firestore
            .call(
                &format!("E14 {label}"),
                Method::Patch,
                &mask(path, quoted),
                &json!({ "fields": { field: int(1) } }),
            )
            .await;
        found.equal(
            e14,
            kc542,
            &format!("{label}: status and the fields written"),
            &(reply.status, reply.fields()),
            &(200, strings(&written)),
        );
    }
    let reply = firestore
        .call(
            "E14 a\\b unquoted",
            Method::Patch,
            &mask("e14/five", "a\\b"),
            &json!({ "fields": { "a\\b": int(1) } }),
        )
        .await;
    found.error(
        e14,
        kc542,
        "a\\b unquoted",
        &reply,
        (
            400,
            "INVALID_ARGUMENT",
            "Unquoted property paths must match regex ([a-zA-Z_][a-zA-Z_0-9]*), and quoted \
             property paths must match regex (`(?:[^`\\\\]|(?:\\\\.))+`)",
        ),
    );
}

/// A query with an inequality on `a` runs when its explicit order begins with `b`, and the
/// results come in the order of `b`.
async fn e15_order_with_an_inequality(firestore: &Firestore, found: &mut Findings) {
    for (id, a, b) in [("p", 1, 3), ("q", 2, 1), ("r", 3, 2), ("s", 0, 5)] {
        firestore
            .put(&format!("e15/{id}"), &json!({ "a": int(a), "b": int(b) }))
            .await;
    }
    let reply = firestore
        .query(
            "E15 a > 0 ordered by b",
            &json!({
                "from": [{ "collectionId": "e15" }],
                "where": { "fieldFilter": {
                    "field": { "fieldPath": "a" }, "op": "GREATER_THAN", "value": int(0),
                } },
                "orderBy": [{ "field": { "fieldPath": "b" }, "direction": "ASCENDING" }],
            }),
        )
        .await;
    found.equal(
        "E15",
        "KC-543",
        "status and documents in order",
        &(reply.status, reply.ids()),
        &(200, strings(&["q", "r", "p"])),
    );
}

/// The document name in orders, cursors and filters: `__name__` ascending and descending, cursors
/// and filters holding the full name as a `referenceValue`, the ID alone or the relative path as a
/// `stringValue`, the same in a collection-group query, and a two-field order paged with a cursor
/// of both values.
async fn e16_the_document_name_in_queries(firestore: &Firestore, found: &mut Findings) {
    let (e16, kc544) = ("E16", "KC-544");
    for (id, a) in [("d1", 1), ("d2", 1), ("d3", 1), ("d4", 2), ("d5", 2)] {
        firestore
            .put(&format!("e16/{id}"), &json!({ "a": int(a) }))
            .await;
    }
    for parent in ["e16p/one", "e16p/two"] {
        firestore
            .put(&format!("{parent}/e16g/g"), &json!({ "a": int(1) }))
            .await;
    }
    let name =
        |direction: &str| json!([{ "field": { "fieldPath": "__name__" }, "direction": direction }]);
    let from = json!([{ "collectionId": "e16" }]);
    let ascending = firestore
        .query(
            "E16 ordered by __name__ ascending",
            &json!({ "from": from, "orderBy": name("ASCENDING") }),
        )
        .await;
    found.equal(
        e16,
        kc544,
        "ordered by __name__ ascending",
        &(ascending.status, ascending.ids()),
        &(200, strings(&["d1", "d2", "d3", "d4", "d5"])),
    );
    // Production orders by `__name__` descending; the emulator refuses it.
    let descending = firestore
        .query(
            "E16 ordered by __name__ descending",
            &json!({ "from": from, "orderBy": name("DESCENDING") }),
        )
        .await;
    found.error(
        e16,
        kc544,
        "ordered by __name__ descending",
        &descending,
        (
            400,
            "FAILED_PRECONDITION",
            "Firestore does not support descending key scans",
        ),
    );
    let by_a = firestore
        .query(
            "E16 ordered by a descending",
            &json!({ "from": from, "orderBy": [
                { "field": { "fieldPath": "a" }, "direction": "DESCENDING" }
            ] }),
        )
        .await;
    found.equal(
        e16,
        kc544,
        "ordered by a descending",
        &(by_a.status, by_a.ids()),
        &(200, strings(&["d5", "d4", "d3", "d2", "d1"])),
    );

    let refused = (
        400,
        "INVALID_ARGUMENT",
        "Cursor __key__ value is not a document reference.",
    );
    let forms = [
        (
            "a referenceValue with the full name",
            json!({ "referenceValue": firestore.name("e16/d2") }),
        ),
        ("a stringValue with the ID", json!({ "stringValue": "d2" })),
        (
            "a stringValue with the relative path",
            json!({ "stringValue": "e16/d2" }),
        ),
    ];
    for (index, (label, value)) in forms.iter().enumerate() {
        let reply = firestore
            .query(
                &format!("E16 startAt after {label}"),
                &json!({
                    "from": from,
                    "orderBy": name("ASCENDING"),
                    "startAt": { "values": [value], "before": false },
                }),
            )
            .await;
        if index == 0 {
            found.equal(
                e16,
                kc544,
                &format!("a cursor after {label}"),
                &(reply.status, reply.ids()),
                &(200, strings(&["d3", "d4", "d5"])),
            );
        } else {
            found.error(
                e16,
                kc544,
                &format!("a cursor after {label}"),
                &reply,
                refused,
            );
        }
    }
    for (op, label, value, expected) in [
        (
            "EQUAL",
            forms[0].0,
            forms[0].1.clone(),
            Some(strings(&["d2"])),
        ),
        (
            "GREATER_THAN",
            forms[0].0,
            forms[0].1.clone(),
            Some(strings(&["d3", "d4", "d5"])),
        ),
        (
            "IN",
            "references with the full names",
            json!({ "arrayValue": { "values": [
                { "referenceValue": firestore.name("e16/d1") },
                { "referenceValue": firestore.name("e16/d4") },
            ] } }),
            Some(strings(&["d1", "d4"])),
        ),
        ("EQUAL", forms[1].0, forms[1].1.clone(), None),
        ("GREATER_THAN", forms[1].0, forms[1].1.clone(), None),
        (
            "IN",
            "strings with the IDs",
            json!({ "arrayValue": { "values": [
                { "stringValue": "d1" }, { "stringValue": "d4" },
            ] } }),
            None,
        ),
        ("EQUAL", forms[2].0, forms[2].1.clone(), None),
        ("GREATER_THAN", forms[2].0, forms[2].1.clone(), None),
        (
            "IN",
            "strings with the relative paths",
            json!({ "arrayValue": { "values": [
                { "stringValue": "e16/d1" }, { "stringValue": "e16/d4" },
            ] } }),
            None,
        ),
    ] {
        let reply = firestore
            .query(
                &format!("E16 __name__ {op} {label}"),
                &json!({
                    "from": from,
                    "where": { "fieldFilter": {
                        "field": { "fieldPath": "__name__" }, "op": op, "value": value,
                    } },
                }),
            )
            .await;
        match expected {
            Some(expected) => found.equal(
                e16,
                kc544,
                &format!("__name__ {op} {label}"),
                &(reply.status, reply.ids()),
                &(200, expected),
            ),
            None => found.error(
                e16,
                kc544,
                &format!("__name__ {op} {label}"),
                &reply,
                (
                    400,
                    "INVALID_ARGUMENT",
                    "__key__ filter value must be a Key",
                ),
            ),
        }
    }

    let group = json!([{ "collectionId": "e16g", "allDescendants": true }]);
    for (index, (label, value)) in [
        (
            "a referenceValue with the full name",
            json!({ "referenceValue": firestore.name("e16p/one/e16g/g") }),
        ),
        ("a stringValue with the ID", json!({ "stringValue": "g" })),
        (
            "a stringValue with the relative path",
            json!({ "stringValue": "e16p/one/e16g/g" }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let after = firestore
            .query(
                &format!("E16 collection group, startAt after {label}"),
                &json!({
                    "from": group,
                    "orderBy": name("ASCENDING"),
                    "startAt": { "values": [value], "before": false },
                }),
            )
            .await;
        let equal = firestore
            .query(
                &format!("E16 collection group, __name__ EQUAL {label}"),
                &json!({
                    "from": group,
                    "where": { "fieldFilter": {
                        "field": { "fieldPath": "__name__" }, "op": "EQUAL", "value": value,
                    } },
                }),
            )
            .await;
        let label = format!("collection group, {label}");
        if index == 0 {
            found.equal(
                e16,
                kc544,
                &format!("{label}: a cursor after it"),
                &(after.status, after.paths()),
                &(200, strings(&["e16p/two/e16g/g"])),
            );
            found.equal(
                e16,
                kc544,
                &format!("{label}: __name__ EQUAL"),
                &(equal.status, equal.paths()),
                &(200, strings(&["e16p/one/e16g/g"])),
            );
        } else {
            found.error(
                e16,
                kc544,
                &format!("{label}: a cursor after it"),
                &after,
                refused,
            );
            found.error(
                e16,
                kc544,
                &format!("{label}: __name__ EQUAL"),
                &equal,
                (
                    400,
                    "INVALID_ARGUMENT",
                    "__key__ filter value must be a Key",
                ),
            );
        }
    }

    // Two fields: `a`, then `__name__`, two documents a page. The second page starts after the
    // last document of the first, inside the run of documents sharing `a = 1`.
    let order = json!([
        { "field": { "fieldPath": "a" }, "direction": "ASCENDING" },
        { "field": { "fieldPath": "__name__" }, "direction": "ASCENDING" },
    ]);
    let first = firestore
        .query(
            "E16 a then __name__, first page",
            &json!({ "from": from, "orderBy": order, "limit": 2 }),
        )
        .await;
    found.equal(
        e16,
        kc544,
        "a then __name__, first page",
        &(first.status, first.ids()),
        &(200, strings(&["d1", "d2"])),
    );
    let second = firestore
        .query(
            "E16 a then __name__, second page",
            &json!({
                "from": from,
                "orderBy": order,
                "limit": 2,
                "startAt": { "values": [
                    int(1), { "referenceValue": firestore.name("e16/d2") }
                ], "before": false },
            }),
        )
        .await;
    found.equal(
        e16,
        kc544,
        "a then __name__, second page after (1, d2)",
        &(second.status, second.ids()),
        &(200, strings(&["d3", "d4"])),
    );
}

/// A range filter matches only values of its operand's type: numbers for a number, strings for
/// a string.
async fn e17_range_filters_and_types(firestore: &Firestore, found: &mut Findings) {
    for (id, value) in [
        ("three", int(3)),
        ("seven", int(7)),
        ("ten-half", json!({ "doubleValue": 10.5 })),
        ("nine-text", json!({ "stringValue": "9" })),
        ("abc", json!({ "stringValue": "abc" })),
        ("yes", json!({ "booleanValue": true })),
    ] {
        firestore
            .put(&format!("e17/{id}"), &json!({ "n": value }))
            .await;
    }
    for (label, operand, expected) in [
        ("n > 5", int(5), ["seven", "ten-half"]),
        (
            "n > \"5\"",
            json!({ "stringValue": "5" }),
            ["nine-text", "abc"],
        ),
    ] {
        let reply = firestore
            .query(
                &format!("E17 {label}"),
                &json!({
                    "from": [{ "collectionId": "e17" }],
                    "where": { "fieldFilter": {
                        "field": { "fieldPath": "n" }, "op": "GREATER_THAN", "value": operand,
                    } },
                }),
            )
            .await;
        found.equal(
            "E17",
            "KC-545",
            &format!("{label}: status and documents"),
            &(reply.status, reply.ids()),
            &(200, strings(&expected)),
        );
    }
}

/// Without `pageSize`, `documents.list` answers 30 documents and a page token, and
/// `listCollectionIds` every one of 400 IDs and no token.
async fn e18_page_sizes(firestore: &Firestore, found: &mut Findings) {
    for chunk in 0..4 {
        let writes: Vec<Value> = (chunk * 100..(chunk + 1) * 100)
            .flat_map(|n| {
                [
                    json!({ "update": { "name": firestore.name(&format!("e18/d{n:03}")),
                                        "fields": { "n": int(n) } } }),
                    json!({ "update": {
                        "name": firestore.name(&format!("e18p/parent/c{n:03}/x")),
                        "fields": { "n": int(n) } } }),
                ]
            })
            .collect();
        let reply = firestore
            .commit(&format!("E18 writes {chunk}"), &writes)
            .await;
        assert_eq!(reply.status, 200, "{}", shown(&reply.text));
    }
    let list = firestore
        .get("E18 list without pageSize", &firestore.documents("/e18"))
        .await;
    let token = list.json["nextPageToken"]
        .as_str()
        .is_some_and(|token| !token.is_empty());
    found.equal(
        "E18",
        "KC-539",
        "list without pageSize: status, documents, a page token",
        &(list.status, list.listed().len(), token),
        &(200, 30, true),
    );
    let ids = firestore
        .post(
            "E18 listCollectionIds without pageSize",
            &firestore.documents("/e18p/parent:listCollectionIds"),
            &json!({}),
        )
        .await;
    let count = ids.json["collectionIds"].as_array().map_or(0, Vec::len);
    found.equal(
        "E18",
        "KC-540",
        "listCollectionIds without pageSize: status, IDs, a page token",
        &(ids.status, count, ids.json.get("nextPageToken").is_some()),
        &(200, 400, false),
    );
}

/// The document IDs of E19, each with a character that a URL path treats specially.
const SPECIAL_IDS: [&str; 7] = [
    "per%cent",
    "hash#tag",
    "what?",
    "with space",
    "plus+sign",
    "caf\u{e9}",
    "a.b",
];

/// E19: documents whose IDs hold `%`, `#`, `?`, a space, `+`, `é` and a dot, created with
/// `createDocument` (the ID percent-encoded in `documentId`) and with `PATCH` on the
/// percent-encoded path, read back on that path, listed, queried by `__name__` and named in a
/// cursor. Every answer carries the ID as it is, not encoded, and the order is by bytes.
async fn e19_special_characters_in_ids(firestore: &Firestore, found: &mut Findings) {
    let (e19, kc547) = ("E19", "KC-547");
    let body = |id: &str| json!({ "fields": { "id": { "stringValue": id } } });
    for id in SPECIAL_IDS {
        let created = firestore
            .post(
                &format!("E19 createDocument {id:?}"),
                &firestore.documents(&format!("/e19c?documentId={}", encode(id))),
                &body(id),
            )
            .await;
        let patched = firestore
            .call(
                &format!("E19 patch {id:?}"),
                Method::Patch,
                &firestore.documents(&format!("/e19p/{}", encode(id))),
                &body(id),
            )
            .await;
        let read = firestore
            .get(
                &format!("E19 get {id:?}"),
                &firestore.documents(&format!("/e19c/{}", encode(id))),
            )
            .await;
        for (label, reply, collection) in [
            ("createDocument", &created, "e19c"),
            ("patch on the encoded path", &patched, "e19p"),
            ("get on the encoded path", &read, "e19c"),
        ] {
            found.equal(
                e19,
                kc547,
                &format!("{id:?}, {label}: status, name, the ID field"),
                &(
                    reply.status,
                    reply.json["name"].as_str(),
                    &reply.json["fields"]["id"],
                ),
                &(
                    200,
                    Some(firestore.name(&format!("{collection}/{id}")).as_str()),
                    &json!({ "stringValue": id }),
                ),
            );
        }
    }
    // A `+` left bare in the path is a `+`, not a space.
    let plus = firestore
        .call(
            "E19 patch with a bare +",
            Method::Patch,
            &firestore.documents("/e19r/bare+plus"),
            &json!({ "fields": {} }),
        )
        .await;
    found.equal(
        e19,
        kc547,
        "a bare + in the path",
        &(plus.status, plus.json["name"].as_str()),
        &(200, Some(firestore.name("e19r/bare+plus").as_str())),
    );
    let mut sorted = SPECIAL_IDS.to_vec();
    sorted.sort_unstable();
    for collection in ["e19c", "e19p"] {
        let listed = firestore
            .get(
                &format!("E19 list {collection}"),
                &firestore.documents(&format!("/{collection}")),
            )
            .await;
        let expected: Vec<String> = sorted
            .iter()
            .map(|id| format!("{collection}/{id}"))
            .collect();
        found.equal(
            e19,
            kc547,
            &format!("listing {collection}"),
            &(listed.status, listed.listed()),
            &(200, expected),
        );
    }
    let ordered = firestore
        .query(
            "E19 runQuery ordered by __name__",
            &json!({
                "from": [{ "collectionId": "e19c" }],
                "orderBy": [{ "field": { "fieldPath": "__name__" } }],
            }),
        )
        .await;
    found.equal(
        e19,
        kc547,
        "runQuery ordered by __name__",
        &(ordered.status, ordered.ids()),
        &(200, strings(&sorted)),
    );
    for id in SPECIAL_IDS {
        let reply = firestore
            .query(
                &format!("E19 cursor at {id:?}"),
                &json!({
                    "from": [{ "collectionId": "e19c" }],
                    "orderBy": [{ "field": { "fieldPath": "__name__" } }],
                    "startAt": { "values": [
                        { "referenceValue": firestore.name(&format!("e19c/{id}")) }
                    ], "before": true },
                    "limit": 1,
                }),
            )
            .await;
        found.equal(
            e19,
            kc547,
            &format!("a cursor at {id:?}"),
            &(reply.status, reply.ids()),
            &(200, strings(&[id])),
        );
    }
}

/// E20: a `currentDocument.updateTime` in the query of `patch` or `delete` is read as 0, so even
/// the document's own update time fails; the same precondition in `commit` holds.
async fn e20_update_time_in_the_query(firestore: &Firestore, found: &mut Findings) {
    let (e20, kc546) = ("E20", "KC-546");
    let zero = (
        400,
        "FAILED_PRECONDITION",
        "does not match the required base version (0)",
    );
    let time = firestore.put("e20/d", &json!({ "v": int(1) })).await;
    let fields = json!({ "fields": { "v": int(2) } });
    for (label, value) in [("as written", time.clone()), ("encoded", encode(&time))] {
        let reply = firestore
            .call(
                &format!("E20 patch with the right updateTime {label}"),
                Method::Patch,
                &firestore.documents(&format!("/e20/d?currentDocument.updateTime={value}")),
                &fields,
            )
            .await;
        found.error(
            e20,
            kc546,
            &format!("patch with the right updateTime {label}"),
            &reply,
            zero,
        );
    }
    let commit = firestore
        .commit(
            "E20 commit with the right updateTime",
            &[json!({
                "update": { "name": firestore.name("e20/d"), "fields": { "v": int(3) } },
                "currentDocument": { "updateTime": time },
            })],
        )
        .await;
    found.equal(
        e20,
        kc546,
        "commit with the right updateTime",
        &commit.status,
        &200,
    );
    let time = firestore.put("e20/x", &json!({ "v": int(1) })).await;
    let delete = firestore
        .call(
            "E20 delete with the right updateTime",
            Method::Delete,
            &firestore.documents(&format!("/e20/x?currentDocument.updateTime={time}")),
            &Value::Null,
        )
        .await;
    found.error(
        e20,
        kc546,
        "delete with the right updateTime",
        &delete,
        zero,
    );
}

/// E21: an order on `a` descending then `__name__` descending, written out, runs and pages with a
/// cursor of both values, each page starting exactly after the last; `__name__` ascending after
/// `a` descending runs too, ties in ascending name; a cursor with one value more than the order
/// has fields is refused; `documents.list` refuses `__name__ desc` alone and takes it after a
/// field.
async fn e21_descending_name_after_a_field(firestore: &Firestore, found: &mut Findings) {
    let e21 = "E21";
    for (id, a) in [
        ("d1", 1),
        ("d2", 1),
        ("d3", 1),
        ("d4", 2),
        ("d5", 2),
        ("d6", 2),
    ] {
        firestore
            .put(&format!("e21/{id}"), &json!({ "a": int(a) }))
            .await;
    }
    let from = json!([{ "collectionId": "e21" }]);
    let order = |name: &str| {
        json!([
            { "field": { "fieldPath": "a" }, "direction": "DESCENDING" },
            { "field": { "fieldPath": "__name__" }, "direction": name },
        ])
    };
    let both = firestore
        .query(
            "E21 a descending, __name__ descending",
            &json!({ "from": from, "orderBy": order("DESCENDING") }),
        )
        .await;
    found.equal(
        e21,
        "KC-562",
        "a descending, __name__ descending: status and documents",
        &(both.status, both.ids()),
        &(200, strings(&["d6", "d5", "d4", "d3", "d2", "d1"])),
    );
    // Pages of two, each after the last document of the one before: the second page starts
    // inside the run of `a = 2`, the third inside the run of `a = 1`.
    let mut pages = Vec::new();
    let mut after: Option<(i64, String)> = None;
    for page in 1..=4 {
        let mut query = json!({ "from": from, "orderBy": order("DESCENDING"), "limit": 2 });
        if let Some((a, id)) = &after {
            query["startAt"] = json!({ "values": [
                int(*a), { "referenceValue": firestore.name(&format!("e21/{id}")) }
            ], "before": false });
        }
        let reply = firestore
            .query(&format!("E21 a, __name__ descending, page {page}"), &query)
            .await;
        let ids = reply.ids();
        pages.push((reply.status, ids.clone()));
        let Some(last) = ids.last() else { break };
        let a = if last.as_str() > "d3" { 2 } else { 1 };
        after = Some((a, last.clone()));
    }
    found.equal(
        e21,
        "KC-562",
        "a, __name__ descending, paged by two with a cursor of both values",
        &pages,
        &vec![
            (200, strings(&["d6", "d5"])),
            (200, strings(&["d4", "d3"])),
            (200, strings(&["d2", "d1"])),
            (200, Vec::new()),
        ],
    );
    let mixed = firestore
        .query(
            "E21 a descending, __name__ ascending",
            &json!({ "from": from, "orderBy": order("ASCENDING") }),
        )
        .await;
    found.equal(
        e21,
        "KC-563",
        "a descending, __name__ ascending: status and documents",
        &(mixed.status, mixed.ids()),
        &(200, strings(&["d4", "d5", "d6", "d1", "d2", "d3"])),
    );
    let mixed_page = firestore
        .query(
            "E21 a descending, __name__ ascending, after (2, d4)",
            &json!({
                "from": from,
                "orderBy": order("ASCENDING"),
                "limit": 2,
                "startAt": { "values": [
                    int(2), { "referenceValue": firestore.name("e21/d4") }
                ], "before": false },
            }),
        )
        .await;
    found.equal(
        e21,
        "KC-563",
        "a descending, __name__ ascending, after (2, d4)",
        &(mixed_page.status, mixed_page.ids()),
        &(200, strings(&["d5", "d6"])),
    );
    let longer = firestore
        .query(
            "E21 a descending alone, a cursor of two values",
            &json!({
                "from": from,
                "orderBy": [{ "field": { "fieldPath": "a" }, "direction": "DESCENDING" }],
                "startAt": { "values": [
                    int(2), { "referenceValue": firestore.name("e21/d5") }
                ], "before": false },
            }),
        )
        .await;
    found.error(
        e21,
        "KC-564",
        "a descending alone, a cursor of two values",
        &longer,
        (400, "INVALID_ARGUMENT", "Cursor has too many values."),
    );
    let list = |order: &str| firestore.documents(&format!("/e21?orderBy={}", encode(order)));
    let listed = firestore
        .get("E21 list ordered by __name__ desc", &list("__name__ desc"))
        .await;
    found.error(
        e21,
        "KC-565",
        "list ordered by __name__ desc",
        &listed,
        (
            400,
            "FAILED_PRECONDITION",
            "Firestore does not support descending key scans",
        ),
    );
    let listed = firestore
        .get(
            "E21 list ordered by a desc, __name__ desc",
            &list("a desc, __name__ desc"),
        )
        .await;
    found.equal(
        e21,
        "KC-565",
        "list ordered by a desc, __name__ desc",
        &(listed.status, listed.listed()),
        &(
            200,
            strings(&["e21/d6", "e21/d5", "e21/d4", "e21/d3", "e21/d2", "e21/d1"]),
        ),
    );
}

/// E22: a `readTime` on each method that pages. In the query of `documents.list` it is read as 0
/// and refused; in the body of `listCollectionIds`, `runAggregationQuery` and `runQuery` it is
/// honoured, and a second `runQuery` page read at the first page's `readTime` leaves out a
/// document written between the pages.
async fn e22_read_time_on_paging_methods(firestore: &Firestore, found: &mut Findings) {
    let e22 = "E22";
    firestore.put("e22/a", &json!({ "v": int(1) })).await;
    firestore.put("e22p/parent/x1/doc", &json!({})).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let between = rfc3339(SystemTime::now());
    tokio::time::sleep(Duration::from_secs(1)).await;
    firestore.put("e22/b", &json!({ "v": int(1) })).await;
    firestore.put("e22/d", &json!({ "v": int(1) })).await;
    firestore.put("e22p/parent/x2/doc", &json!({})).await;

    for (label, time) in [
        ("as written", between.clone()),
        ("encoded", encode(&between)),
    ] {
        let listed = firestore
            .get(
                &format!("E22 list with readTime {label} in the query"),
                &firestore.documents(&format!("/e22?readTime={time}")),
            )
            .await;
        found.error(
            e22,
            "KC-566",
            &format!("list with readTime {label} in the query"),
            &listed,
            (
                400,
                "INVALID_ARGUMENT",
                "Only timestamps past epoch are supported.",
            ),
        );
    }
    let ids = firestore
        .post(
            "E22 listCollectionIds with readTime in the body",
            &firestore.documents("/e22p/parent:listCollectionIds"),
            &json!({ "readTime": between }),
        )
        .await;
    found.equal(
        e22,
        "KC-567",
        "listCollectionIds with readTime in the body",
        &(ids.status, &ids.json["collectionIds"]),
        &(200, &json!(["x1"])),
    );
    let counted = firestore
        .post(
            "E22 runAggregationQuery with readTime in the body",
            &firestore.documents(":runAggregationQuery"),
            &json!({
                "structuredAggregationQuery": {
                    "structuredQuery": { "from": [{ "collectionId": "e22" }] },
                    "aggregations": [{ "alias": "c", "count": {} }],
                },
                "readTime": between,
            }),
        )
        .await;
    found.equal(
        e22,
        "KC-568",
        "runAggregationQuery with readTime in the body",
        &(
            counted.status,
            &counted.json[0]["result"]["aggregateFields"]["c"],
        ),
        &(200, &int(1)),
    );

    // Two pages of `runQuery`, the second read at the first page's `readTime`, with `e22/c`
    // written between them where the second page would find it.
    let order = json!([{ "field": { "fieldPath": "__name__" }, "direction": "ASCENDING" }]);
    let from = json!([{ "collectionId": "e22" }]);
    let first = firestore
        .query(
            "E22 runQuery, first page",
            &json!({ "from": from, "orderBy": order, "limit": 2 }),
        )
        .await;
    let read_time = first
        .stream()
        .first()
        .and_then(|message| message["readTime"].as_str().map(str::to_owned))
        .unwrap_or_default();
    found.equal(
        e22,
        "KC-569",
        "runQuery, first page: status, documents, a readTime",
        &(first.status, first.ids(), !read_time.is_empty()),
        &(200, strings(&["a", "b"]), true),
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    firestore.put("e22/c", &json!({ "v": int(1) })).await;
    let second = |time: Option<&str>| {
        let mut body = json!({ "structuredQuery": {
            "from": from,
            "orderBy": order,
            "limit": 2,
            "startAt": { "values": [
                { "referenceValue": firestore.name("e22/b") }
            ], "before": false },
        } });
        if let Some(time) = time {
            body["readTime"] = json!(time);
        }
        body
    };
    let past = firestore
        .post(
            "E22 runQuery, second page at the first page's readTime",
            &firestore.documents(":runQuery"),
            &second(Some(&read_time)),
        )
        .await;
    found.equal(
        e22,
        "KC-569",
        "runQuery, second page at the first page's readTime",
        &(past.status, past.ids()),
        &(200, strings(&["d"])),
    );
    let now = firestore
        .post(
            "E22 runQuery, second page without a readTime",
            &firestore.documents(":runQuery"),
            &second(None),
        )
        .await;
    found.equal(
        e22,
        "KC-569",
        "runQuery, second page without a readTime",
        &(now.status, now.ids()),
        &(200, strings(&["c", "d"])),
    );
}

/// E23: `createDocument` with the ID of a document that exists is refused with 409
/// ALREADY_EXISTS and changes nothing.
async fn e23_create_an_existing_document(firestore: &Firestore, found: &mut Findings) {
    firestore.put("e23/d", &json!({ "v": int(1) })).await;
    let reply = firestore
        .post(
            "E23 createDocument with an existing ID",
            &firestore.documents("/e23?documentId=d"),
            &json!({ "fields": { "v": int(2) } }),
        )
        .await;
    found.error(
        "E23",
        "KC-570",
        "createDocument with an existing ID",
        &reply,
        (409, "ALREADY_EXISTS", "entity already exists"),
    );
    let read = firestore
        .get(
            "E23 get after the refused create",
            &firestore.documents("/e23/d"),
        )
        .await;
    found.equal(
        "E23",
        "KC-570",
        "the document after the refused create",
        &(read.status, &read.json["fields"]["v"]),
        &(200, &int(1)),
    );
}

/// E24: one `update` write of a `commit` with `updateMask` and `currentDocument.updateTime`, as
/// an edit is sent: a changed field, a field absent from the body and a nested path change, a
/// fourth field stays; a stale update time changes nothing; a quoted path names a field whose
/// name holds a dot.
async fn e24_an_edit_as_one_commit_write(firestore: &Firestore, found: &mut Findings) {
    let e24 = "E24";
    let map = |fields: Value| json!({ "mapValue": { "fields": fields } });
    let time = firestore
        .put(
            "e24/d",
            &json!({
                "x": int(1),
                "y": int(1),
                "a": map(json!({ "b": int(1), "c": int(1) })),
                "k": int(1),
            }),
        )
        .await;
    let edit = |update_time: &str| {
        json!({
            "update": { "name": firestore.name("e24/d"), "fields": {
                "x": int(2),
                "a": map(json!({ "b": int(2) })),
            } },
            "updateMask": { "fieldPaths": ["x", "y", "a.b"] },
            "currentDocument": { "updateTime": update_time },
        })
    };
    let reply = firestore
        .commit("E24 commit of one masked write", &[edit(&time)])
        .await;
    let written = reply.json["writeResults"][0]["updateTime"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    found.equal(
        e24,
        "KC-571",
        "commit of one masked write: status, an updateTime, a commitTime",
        &(
            reply.status,
            !written.is_empty(),
            reply.json["commitTime"].is_string(),
        ),
        &(200, true, true),
    );
    let expected = json!({
        "x": int(2),
        "a": map(json!({ "b": int(2), "c": int(1) })),
        "k": int(1),
    });
    let read = firestore
        .get("E24 get after the write", &firestore.documents("/e24/d"))
        .await;
    found.equal(
        e24,
        "KC-571",
        "the document after the write: status, fields, updateTime",
        &(
            read.status,
            &read.json["fields"],
            read.json["updateTime"].as_str(),
        ),
        &(200, &expected, Some(written.as_str())),
    );

    let stale = firestore
        .commit("E24 the same write with a stale updateTime", &[edit(&time)])
        .await;
    found.error(
        e24,
        "KC-571",
        "the same write with a stale updateTime",
        &stale,
        (
            400,
            "FAILED_PRECONDITION",
            "does not match the required base version",
        ),
    );
    let after = firestore
        .get(
            "E24 get after the stale write",
            &firestore.documents("/e24/d"),
        )
        .await;
    found.equal(
        e24,
        "KC-571",
        "the document after the stale write: status, fields, updateTime",
        &(
            after.status,
            &after.json["fields"],
            after.json["updateTime"].as_str(),
        ),
        &(200, &expected, Some(written.as_str())),
    );

    let time = firestore
        .put(
            "e24/q",
            &json!({ "a.b": int(1), "a": map(json!({ "b": int(1) })) }),
        )
        .await;
    let quoted = firestore
        .commit(
            "E24 a quoted mask path",
            &[json!({
                "update": { "name": firestore.name("e24/q"), "fields": { "a.b": int(2) } },
                "updateMask": { "fieldPaths": ["`a.b`"] },
                "currentDocument": { "updateTime": time },
            })],
        )
        .await;
    found.equal(
        e24,
        "KC-572",
        "a quoted mask path: status",
        &quoted.status,
        &200,
    );
    let read = firestore
        .get(
            "E24 get after the quoted write",
            &firestore.documents("/e24/q"),
        )
        .await;
    found.equal(
        e24,
        "KC-572",
        "the document after the quoted write",
        &(read.status, &read.json["fields"]),
        &(
            200,
            &json!({ "a.b": int(2), "a": map(json!({ "b": int(1) })) }),
        ),
    );
}

/// E25: with the harness's closed rules loaded, the admin token `Bearer owner` creates, updates,
/// reads, queries, lists collection IDs and deletes in `(default)`, and each write sent without a
/// token is refused by the rules. Every other step of this suite also writes and reads with the
/// admin token under these rules; this step states it on its own (KC-599).
async fn e25_the_admin_token_against_closed_rules(firestore: &Firestore, found: &mut Findings) {
    let (e25, kc599) = ("E25", "KC-599");
    let path = format!("/v1/{}/documents/e25/d", firestore.database("(default)"));
    let create_path = format!(
        "/v1/{}/documents/e25?documentId=d",
        firestore.database("(default)")
    );
    let body = |value: i64| json!({ "fields": { "v": int(value) } });
    let text = |value: i64| serde_json::to_string(&body(value)).unwrap();

    let refused = firestore.without_token(
        "E25 create without a token",
        "POST",
        &create_path,
        Some(&text(1)),
    );
    found.error(
        e25,
        kc599,
        "create without a token",
        &refused,
        (403, "PERMISSION_DENIED", "false for 'create' @ L5"),
    );
    let created = firestore
        .post(
            "E25 create with the admin token",
            &firestore.documents("/e25?documentId=d"),
            &body(1),
        )
        .await;
    found.equal(
        e25,
        kc599,
        "create with the admin token: status, fields",
        &(created.status, &created.json["fields"]),
        &(200, &body(1)["fields"]),
    );

    let refused =
        firestore.without_token("E25 update without a token", "PATCH", &path, Some(&text(2)));
    found.error(
        e25,
        kc599,
        "update without a token",
        &refused,
        (403, "PERMISSION_DENIED", "false for 'update' @ L5"),
    );
    let updated = firestore
        .call(
            "E25 update with the admin token",
            Method::Patch,
            &firestore.documents("/e25/d"),
            &body(2),
        )
        .await;
    found.equal(
        e25,
        kc599,
        "update with the admin token: status, fields",
        &(updated.status, &updated.json["fields"]),
        &(200, &body(2)["fields"]),
    );

    let refused = firestore.without_token("E25 get without a token", "GET", &path, None);
    found.error(
        e25,
        kc599,
        "get without a token",
        &refused,
        (403, "PERMISSION_DENIED", "false for 'get' @ L5"),
    );
    let read = firestore
        .get(
            "E25 get with the admin token",
            &firestore.documents("/e25/d"),
        )
        .await;
    found.equal(
        e25,
        kc599,
        "get with the admin token: status, fields",
        &(read.status, &read.json["fields"]),
        &(200, &body(2)["fields"]),
    );
    let queried = firestore
        .query(
            "E25 runQuery with the admin token",
            &json!({ "from": [{ "collectionId": "e25" }] }),
        )
        .await;
    found.equal(
        e25,
        kc599,
        "runQuery with the admin token: status, documents",
        &(queried.status, queried.ids()),
        &(200, strings(&["d"])),
    );
    firestore.put("e25/d/sub/x", &json!({})).await;
    let ids = firestore
        .post(
            "E25 listCollectionIds with the admin token",
            &firestore.documents("/e25/d:listCollectionIds"),
            &json!({}),
        )
        .await;
    found.equal(
        e25,
        kc599,
        "listCollectionIds with the admin token: status, IDs",
        &(ids.status, &ids.json["collectionIds"]),
        &(200, &json!(["sub"])),
    );

    let refused = firestore.without_token("E25 delete without a token", "DELETE", &path, None);
    found.error(
        e25,
        kc599,
        "delete without a token",
        &refused,
        (403, "PERMISSION_DENIED", "false for 'delete' @ L5"),
    );
    let kept = firestore
        .get(
            "E25 get after the refused delete",
            &firestore.documents("/e25/d"),
        )
        .await;
    found.equal(
        e25,
        kc599,
        "the document after the refused delete",
        &kept.status,
        &200,
    );
    let deleted = firestore
        .call(
            "E25 delete with the admin token",
            Method::Delete,
            &firestore.documents("/e25/d"),
            &Value::Null,
        )
        .await;
    found.equal(
        e25,
        kc599,
        "delete with the admin token: status, body",
        &(deleted.status, &deleted.json),
        &(200, &json!({})),
    );
    let gone = firestore
        .get("E25 get after the delete", &firestore.documents("/e25/d"))
        .await;
    found.equal(
        e25,
        kc599,
        "get after the delete",
        &(gone.status, gone.error_status()),
        &(404, "NOT_FOUND"),
    );
}

/// A request body as JSON text in which each string `"-0.0"` of `body` becomes the JSON number
/// `-0.0`, so that the number is sent exactly as written whatever the JSON library would write.
fn with_negative_zero(body: &Value) -> String {
    serde_json::to_string(body)
        .unwrap()
        .replace(r#""-0.0""#, "-0.0")
}

/// Every `doubleValue` of an answer exactly as the emulator wrote it, in the order of the text.
fn doubles(text: &str) -> Vec<String> {
    text.match_indices(r#""doubleValue""#)
        .map(|(at, key)| {
            text[at + key.len()..]
                .trim_start()
                .trim_start_matches(':')
                .trim_start()
                .chars()
                .take_while(|c| !matches!(c, ',' | '}' | ']') && !c.is_whitespace())
                .collect()
        })
        .collect()
}

/// E26: a double −0.0 written in a `commit` as an edit is sent, in a field, in an array and in a
/// map, comes back from `get`, `batchGet` and `runQuery` as `0.0`; `== 0.0` and `== -0.0` each
/// match it and a document holding +0.0; an edit that sets the field from −0.0 to +0.0, like a
/// write of +0.0 over +0.0, changes nothing and keeps the document's update time.
async fn e26_a_negative_zero_on_a_round_trip(firestore: &Firestore, found: &mut Findings) {
    let e26 = "E26";
    let negative = json!({ "doubleValue": "-0.0" });
    let fields = json!({
        "f": negative,
        "arr": { "arrayValue": { "values": [negative] } },
        "m": { "mapValue": { "fields": { "z": negative } } },
    });
    let time = firestore.put("e26/neg", &json!({})).await;
    let edit = with_negative_zero(&json!({ "writes": [{
        "update": { "name": firestore.name("e26/neg"), "fields": fields },
        "updateMask": { "fieldPaths": ["f", "arr", "m"] },
        "currentDocument": { "updateTime": time },
    }] }));
    found.expect(
        e26,
        "KC-610",
        edit.contains(r#"{"doubleValue":-0.0}"#),
        || format!("the body does not hold the number -0.0: {edit}"),
    );
    let written = firestore
        .call_text(
            "E26 commit of -0.0",
            Method::Post,
            &firestore.documents(":commit"),
            edit,
        )
        .await;
    let negative_time = written.json["writeResults"][0]["updateTime"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    found.equal(
        e26,
        "KC-610",
        "commit of -0.0: status",
        &written.status,
        &200,
    );
    let positive_time = firestore
        .put("e26/pos", &json!({ "f": { "doubleValue": 0.0 } }))
        .await;

    let read = firestore
        .get("E26 get of -0.0", &firestore.documents("/e26/neg"))
        .await;
    found.equal(
        e26,
        "KC-610",
        "get of -0.0: status, the doubles as written",
        &(read.status, doubles(&read.text)),
        &(200, strings(&["0.0", "0.0", "0.0"])),
    );
    let batch = firestore
        .post(
            "E26 batchGet of -0.0",
            &firestore.documents(":batchGet"),
            &json!({ "documents": [firestore.name("e26/neg")] }),
        )
        .await;
    found.equal(
        e26,
        "KC-610",
        "batchGet of -0.0: status, the doubles as written",
        &(batch.status, doubles(&batch.text)),
        &(200, strings(&["0.0", "0.0", "0.0"])),
    );
    let queried = firestore
        .query(
            "E26 runQuery of -0.0",
            &json!({
                "from": [{ "collectionId": "e26" }],
                "orderBy": [{ "field": { "fieldPath": "__name__" } }],
                "limit": 1,
            }),
        )
        .await;
    found.equal(
        e26,
        "KC-610",
        "runQuery of -0.0: status, documents, the doubles as written",
        &(queried.status, queried.ids(), doubles(&queried.text)),
        &(200, strings(&["neg"]), strings(&["0.0", "0.0", "0.0"])),
    );
    let positive = firestore
        .get("E26 get of +0.0", &firestore.documents("/e26/pos"))
        .await;
    found.equal(
        e26,
        "KC-610",
        "get of +0.0: status, the doubles as written",
        &(positive.status, doubles(&positive.text)),
        &(200, strings(&["0.0"])),
    );

    for (label, operand, expected) in [
        ("== 0.0", "0.0", strings(&["neg", "pos"])),
        ("== -0.0", "-0.0", strings(&["neg", "pos"])),
    ] {
        let body = with_negative_zero(&json!({ "structuredQuery": {
            "from": [{ "collectionId": "e26" }],
            "where": { "fieldFilter": {
                "field": { "fieldPath": "f" },
                "op": "EQUAL",
                "value": { "doubleValue": "OPERAND" },
            } },
            "orderBy": [{ "field": { "fieldPath": "__name__" } }],
        } }))
        .replace(r#""OPERAND""#, operand);
        let reply = firestore
            .call_text(
                &format!("E26 runQuery f {label}"),
                Method::Post,
                &firestore.documents(":runQuery"),
                body,
            )
            .await;
        found.equal(
            e26,
            "KC-611",
            &format!("runQuery f {label}: status, documents"),
            &(reply.status, reply.ids()),
            &(200, expected),
        );
    }

    let flipped = firestore
        .commit(
            "E26 edit of f from -0.0 to +0.0",
            &[json!({
                "update": { "name": firestore.name("e26/neg"), "fields": {
                    "f": { "doubleValue": 0.0 },
                } },
                "updateMask": { "fieldPaths": ["f"] },
                "currentDocument": { "updateTime": negative_time },
            })],
        )
        .await;
    let flipped_time = flipped.json["writeResults"][0]["updateTime"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let after = firestore
        .get(
            "E26 get after the edit to +0.0",
            &firestore.documents("/e26/neg"),
        )
        .await;
    // The write result keeps the update time of the -0.0 write, while the commit time is new.
    found.equal(
        e26,
        "KC-612",
        "edit of f from -0.0 to +0.0: status, the write's update time kept, a new commit time, \
         the get's update time kept, the doubles as written",
        &(
            flipped.status,
            flipped_time == negative_time,
            flipped.json["commitTime"]
                .as_str()
                .is_some_and(|commit| commit != negative_time),
            after.json["updateTime"].as_str() == Some(negative_time.as_str()),
            doubles(&after.text),
        ),
        &(200, true, true, true, strings(&["0.0", "0.0", "0.0"])),
    );
    // The same with +0.0 written over +0.0 and no precondition: a write that changes nothing.
    let same = firestore
        .commit(
            "E26 +0.0 written again over +0.0",
            &[
                json!({ "update": { "name": firestore.name("e26/pos"), "fields": {
                "f": { "doubleValue": 0.0 },
            } } }),
            ],
        )
        .await;
    let again = firestore
        .get(
            "E26 get after +0.0 written again",
            &firestore.documents("/e26/pos"),
        )
        .await;
    found.equal(
        e26,
        "KC-612",
        "+0.0 written again over +0.0: status, the write's update time kept, the get's update \
         time kept",
        &(
            same.status,
            same.json["writeResults"][0]["updateTime"].as_str() == Some(positive_time.as_str()),
            again.json["updateTime"].as_str() == Some(positive_time.as_str()),
        ),
        &(200, true, true),
    );
}

/// E27: a document created with one `update` write of a `commit` with `currentDocument.exists`
/// false, then updated once: the create time and update time a `get` shows against the write
/// results and commit times.
async fn e27_the_create_time_after_a_create(firestore: &Firestore, found: &mut Findings) {
    let e27 = "E27";
    let created = firestore
        .commit(
            "E27 create in a commit",
            &[json!({
                "update": { "name": firestore.name("e27/d"), "fields": { "v": int(1) } },
                "currentDocument": { "exists": false },
            })],
        )
        .await;
    let written = created.json["writeResults"][0]["updateTime"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let committed = created.json["commitTime"].as_str().unwrap_or_default();
    let read = firestore
        .get("E27 get after the create", &firestore.documents("/e27/d"))
        .await;
    let create_time = read.json["createTime"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    found.equal(
        e27,
        "KC-613",
        "create: status, an update time, commitTime = updateTime, the get's createTime and \
         updateTime = the write's updateTime",
        &(
            created.status,
            !written.is_empty(),
            committed == written,
            create_time == written,
            read.json["updateTime"].as_str() == Some(written.as_str()),
        ),
        &(200, true, true, true, true),
    );

    let updated = firestore
        .commit(
            "E27 update in a commit",
            &[json!({
                "update": { "name": firestore.name("e27/d"), "fields": { "v": int(2) } },
                "currentDocument": { "updateTime": written },
            })],
        )
        .await;
    let rewritten = updated.json["writeResults"][0]["updateTime"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let after = firestore
        .get("E27 get after the update", &firestore.documents("/e27/d"))
        .await;
    found.equal(
        e27,
        "KC-614",
        "update: status, a new update time, commitTime = updateTime, the get's createTime kept, \
         its updateTime = the write's",
        &(
            updated.status,
            !rewritten.is_empty() && rewritten != written,
            updated.json["commitTime"].as_str() == Some(rewritten.as_str()),
            after.json["createTime"].as_str() == Some(create_time.as_str()),
            after.json["updateTime"].as_str() == Some(rewritten.as_str()),
        ),
        &(200, true, true, true, true),
    );
}

/// A request body as JSON text in which each `doubleValue` given as a string, as
/// `{"doubleValue": "1.0"}`, becomes the JSON number written in that string, so that a double is
/// sent with the fraction the test writes whatever the JSON library would write.
fn with_doubles_as_written(body: &Value) -> String {
    const KEY: &str = r#""doubleValue":""#;
    let text = serde_json::to_string(body).unwrap();
    let mut written = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(KEY) {
        let number_at = at + KEY.len();
        let end = number_at + rest[number_at..].find('"').unwrap();
        written.push_str(&rest[..number_at - 1]);
        written.push_str(&rest[number_at..end]);
        rest = &rest[end + 1..];
    }
    written.push_str(rest);
    written
}

/// A double in its REST form, with its number as the text `written`, for
/// [`with_doubles_as_written`].
fn double(written: &str) -> Value {
    json!({ "doubleValue": written })
}

/// An array of `values` in its REST form.
fn array(values: &[Value]) -> Value {
    json!({ "arrayValue": { "values": values } })
}

/// E28: an integer and a double of the same value in the equality filters `==`, `!=`, `in`,
/// `not-in`, `array-contains` and `array-contains-any`, each run with an integer and with a double
/// operand: each filter takes the integer 1 and the double 1.0 as equal, whichever the operand is,
/// while each value keeps its type on a read. The integer 2^53 + 1 and the double 2^53 are not
/// equal: `==` with each returns only its own document.
async fn e28_integers_and_doubles_in_equality_filters(firestore: &Firestore, found: &mut Findings) {
    let (e28, kc616, kc617) = ("E28", "KC-616", "KC-617");
    let documents = [
        ("e28/int-1", "n", int(1)),
        ("e28/double-1", "n", double("1.0")),
        ("e28/int-2", "n", int(2)),
        ("e28/double-2.5", "n", double("2.5")),
        ("e28/text-1", "n", json!({ "stringValue": "1" })),
        ("e28/array-int-1", "a", array(&[int(1)])),
        ("e28/array-double-1", "a", array(&[double("1.0")])),
        ("e28/array-int-2", "a", array(&[int(2)])),
        (
            "e28big/int",
            "n",
            json!({ "integerValue": "9007199254740993" }),
        ),
        ("e28big/double", "n", double("9007199254740992.0")),
    ];
    let writes: Vec<Value> = documents
        .iter()
        .map(|(path, field, value)| {
            let mut fields = serde_json::Map::new();
            fields.insert((*field).to_owned(), value.clone());
            json!({ "update": { "name": firestore.name(path), "fields": fields } })
        })
        .collect();
    let body = with_doubles_as_written(&json!({ "writes": writes }));
    found.expect(
        e28,
        kc616,
        [
            r#"{"doubleValue":1.0}"#,
            r#"{"doubleValue":2.5}"#,
            r#"{"doubleValue":9007199254740992.0}"#,
            r#"{"integerValue":"9007199254740993"}"#,
        ]
        .iter()
        .all(|number| body.contains(number)),
        || {
            format!(
                "the body does not hold the numbers as written: {}",
                shown(&body)
            )
        },
    );
    let written = firestore
        .call_text(
            "E28 ten documents",
            Method::Post,
            &firestore.documents(":commit"),
            body,
        )
        .await;
    assert_eq!(written.status, 200, "{}", shown(&written.text));

    // The emulator keeps each number's type: read back, the integers are `integerValue` and the
    // doubles `doubleValue`.
    let read = firestore
        .post(
            "E28 batchGet of the numbers",
            &firestore.documents(":batchGet"),
            &json!({ "documents": [
                firestore.name("e28/int-1"),
                firestore.name("e28/double-1"),
                firestore.name("e28/array-double-1"),
                firestore.name("e28big/int"),
                firestore.name("e28big/double"),
            ] }),
        )
        .await;
    let messages = read.stream();
    let integers: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["found"]["fields"]["n"]["integerValue"].as_str())
        .collect();
    found.equal(
        e28,
        kc616,
        "batchGet of the numbers: status, the integers, the doubles as written",
        &(read.status, integers, doubles(&read.text)),
        &(
            200,
            vec!["1", "9007199254740993"],
            strings(&["1.0", "1.0", "9.007199254740992E15"]),
        ),
    );

    let one_or_more = ["double-1", "int-1"];
    let not_one = ["double-2.5", "int-2", "text-1"];
    let arrays_of_one = ["array-double-1", "array-int-1"];
    for (label, field, op, operand, expected) in [
        ("n == 1", "n", "EQUAL", int(1), &one_or_more[..]),
        ("n == 1.0", "n", "EQUAL", double("1.0"), &one_or_more[..]),
        ("n != 1", "n", "NOT_EQUAL", int(1), &not_one[..]),
        ("n != 1.0", "n", "NOT_EQUAL", double("1.0"), &not_one[..]),
        ("n in [1]", "n", "IN", array(&[int(1)]), &one_or_more[..]),
        (
            "n in [1.0]",
            "n",
            "IN",
            array(&[double("1.0")]),
            &one_or_more[..],
        ),
        (
            "n not-in [1]",
            "n",
            "NOT_IN",
            array(&[int(1)]),
            &not_one[..],
        ),
        (
            "n not-in [1.0]",
            "n",
            "NOT_IN",
            array(&[double("1.0")]),
            &not_one[..],
        ),
        (
            "a array-contains 1",
            "a",
            "ARRAY_CONTAINS",
            int(1),
            &arrays_of_one[..],
        ),
        (
            "a array-contains 1.0",
            "a",
            "ARRAY_CONTAINS",
            double("1.0"),
            &arrays_of_one[..],
        ),
        (
            "a array-contains-any [1]",
            "a",
            "ARRAY_CONTAINS_ANY",
            array(&[int(1)]),
            &arrays_of_one[..],
        ),
        (
            "a array-contains-any [1.0]",
            "a",
            "ARRAY_CONTAINS_ANY",
            array(&[double("1.0")]),
            &arrays_of_one[..],
        ),
    ] {
        let body = with_doubles_as_written(&json!({ "structuredQuery": {
            "from": [{ "collectionId": "e28" }],
            "where": { "fieldFilter": {
                "field": { "fieldPath": field }, "op": op, "value": operand,
            } },
        } }));
        let reply = firestore
            .call_text(
                &format!("E28 {label}"),
                Method::Post,
                &firestore.documents(":runQuery"),
                body,
            )
            .await;
        let mut ids = reply.ids();
        ids.sort();
        found.equal(
            e28,
            kc616,
            &format!("{label}: status, documents (sorted)"),
            &(reply.status, ids),
            &(200, strings(expected)),
        );
    }

    for (label, operand, expected) in [
        (
            "n == 9007199254740993",
            json!({ "integerValue": "9007199254740993" }),
            ["int"],
        ),
        (
            "n == 9007199254740992.0",
            double("9007199254740992.0"),
            ["double"],
        ),
    ] {
        let body = with_doubles_as_written(&json!({ "structuredQuery": {
            "from": [{ "collectionId": "e28big" }],
            "where": { "fieldFilter": {
                "field": { "fieldPath": "n" }, "op": "EQUAL", "value": operand,
            } },
        } }));
        let reply = firestore
            .call_text(
                &format!("E28 {label}"),
                Method::Post,
                &firestore.documents(":runQuery"),
                body,
            )
            .await;
        let mut ids = reply.ids();
        ids.sort();
        found.equal(
            e28,
            kc617,
            &format!("{label}: status, documents (sorted)"),
            &(reply.status, ids),
            &(200, strings(&expected)),
        );
    }
}

/// The limit of KC-517 on a document name: 6 KiB.
const NAME_LIMIT: usize = 6 * 1024;

/// A document path below the database of `length` bytes whose first segment begins `e29{tag}`:
/// the fewest even number of segments of at most 1,500 bytes (KC-517) joined by `/`, of ASCII
/// letters, `c` in collection IDs and `d` in document IDs.
fn path_of_length(tag: &str, length: usize) -> String {
    let mut segments = 2;
    while segments * 1501 - 1 < length {
        segments += 2;
    }
    let letters = length - (segments - 1);
    let (base, extra) = (letters / segments, letters % segments);
    (0..segments)
        .map(|index| {
            let size = base + usize::from(index < extra);
            if index == 0 {
                let head = format!("e29{tag}");
                format!("{head}{}", "c".repeat(size - head.len()))
            } else if index % 2 == 0 {
                "c".repeat(size)
            } else {
                "d".repeat(size)
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The three readings of KC-615 of the name of the document at `path`: the UTF-8 bytes of the
/// path below the database, those of the full resource name, and the name's size as KC-511
/// counts it (each collection ID and document ID with one more byte, plus 16).
fn name_readings(firestore: &Firestore, path: &str) -> [usize; 3] {
    [
        path.len(),
        firestore.name(path).len(),
        path.split('/')
            .map(|segment| segment.len() + 1)
            .sum::<usize>()
            + 16,
    ]
}

/// E29: documents whose names lie exactly at 6 KiB and one byte over it by each reading of
/// KC-615, then at twice and ten times the limit, each created with a `commit` as a create is
/// sent: the emulator accepts every one, so it enforces no limit on the name. A request whose
/// request line is over 4,096 bytes is not served (bare 404), so a long name cannot be read with
/// `get` or with a `runQuery` on its parent, while `batchGet` and a query sent to the root read it.
async fn e29_the_length_of_a_document_name(firestore: &Firestore, found: &mut Findings) {
    let (e29, kc618, kc619) = ("E29", "KC-618", "KC-619");
    let prefix = firestore.name("").len();
    let mut cases = Vec::new();
    for (tag, reading, at_limit) in [
        ("r1", 0, NAME_LIMIT),
        ("r2", 1, NAME_LIMIT - prefix),
        ("r3", 2, NAME_LIMIT - 17),
    ] {
        for over in [0, 1] {
            cases.push((format!("{tag}{over}"), reading, at_limit + over));
        }
    }
    cases.push(("x2".to_owned(), 0, 2 * NAME_LIMIT));
    cases.push(("x10".to_owned(), 0, 10 * NAME_LIMIT));

    // Each create: the tag, the reading it is built for, that reading of its name, the status.
    let mut seen = Vec::new();
    let mut paths = Vec::new();
    for (tag, reading, length) in cases {
        let path = path_of_length(&tag, length);
        let readings = name_readings(firestore, &path);
        let reply = firestore
            .commit(
                &format!(
                    "E29 {tag}: {} segments, path {} bytes, full name {}, KC-511 size {}",
                    path.split('/').count(),
                    readings[0],
                    readings[1],
                    readings[2]
                ),
                &[json!({
                    "update": { "name": firestore.name(&path), "fields": { "v": int(1) } },
                    "currentDocument": { "exists": false },
                })],
            )
            .await;
        seen.push((tag.clone(), reading, readings[reading], reply.status));
        paths.push((tag, path));
    }
    let expected: Vec<(String, usize, usize, u16)> = [
        ("r10", 0, NAME_LIMIT),
        ("r11", 0, NAME_LIMIT + 1),
        ("r20", 1, NAME_LIMIT),
        ("r21", 1, NAME_LIMIT + 1),
        ("r30", 2, NAME_LIMIT),
        ("r31", 2, NAME_LIMIT + 1),
        ("x2", 0, 2 * NAME_LIMIT),
        ("x10", 0, 10 * NAME_LIMIT),
    ]
    .iter()
    .map(|(tag, reading, size)| ((*tag).to_owned(), *reading, *size, 200))
    .collect();
    found.equal(
        e29,
        kc618,
        "creates at and one byte over 6 KiB by each reading, at twice and ten times: tag, \
         reading, its size, status",
        &seen,
        &expected,
    );
    let names: Vec<String> = paths.iter().map(|(_, path)| firestore.name(path)).collect();
    let all = firestore
        .post(
            "E29 batchGet of every long name",
            &firestore.documents(":batchGet"),
            &json!({ "documents": names }),
        )
        .await;
    let found_names: Vec<String> = all
        .stream()
        .iter()
        .filter_map(|message| message["found"]["name"].as_str())
        .map(str::to_owned)
        .collect();
    found.equal(
        e29,
        kc618,
        "batchGet of every long name: status, documents found",
        &(
            all.status,
            found_names.len(),
            names.iter().all(|name| found_names.contains(name)),
        ),
        &(200, names.len(), true),
    );

    // The emulator serves a request line of at most 4,096 bytes: `GET /v1/{full name} HTTP/1.1`
    // is 17 bytes longer than the full name. One byte more and it answers its bare 404.
    for (label, line, status) in [("4,096", 4096, 200), ("4,097", 4097, 404)] {
        let full_name = line - "GET /v1/ HTTP/1.1".len();
        let path = path_of_length(&format!("line{line}"), full_name - prefix);
        firestore.put(&path, &json!({ "v": int(1) })).await;
        let url = firestore.documents(&format!("/{path}"));
        let request_line = format!(
            "GET {} HTTP/1.1",
            url.strip_prefix(&firestore.origin).unwrap()
        );
        let read = firestore
            .get(
                &format!("E29 get with a request line of {label} bytes"),
                &url,
            )
            .await;
        found.equal(
            e29,
            kc619,
            &format!("get with a request line of {label} bytes: its length, status"),
            &(request_line.len(), read.status),
            &(line, status),
        );
        if status == 404 {
            found.not_served(
                e29,
                kc619,
                &format!("get with a request line of {label} bytes"),
                &read,
            );
        } else {
            found.equal(
                e29,
                kc619,
                &format!("get with a request line of {label} bytes: the name"),
                &read.json["name"].as_str(),
                &Some(firestore.name(&path).as_str()),
            );
        }
    }

    // The document one byte over every reading: `get` and a `runQuery` on its parent name it in
    // the URL, over 4,096 bytes, and are not served; `batchGet` and a query over every collection
    // with its last collection's ID, sent to the root, read it.
    let path = &paths.iter().find(|(tag, _)| tag == "r11").unwrap().1;
    let name = firestore.name(path);
    let (parent, collection) = path
        .rsplit_once('/')
        .and_then(|(collection_path, _)| collection_path.rsplit_once('/'))
        .unwrap();
    let read = firestore
        .get("E29 get of r11", &firestore.documents(&format!("/{path}")))
        .await;
    found.not_served(
        e29,
        kc619,
        "get of a name of 6,145 bytes below the database",
        &read,
    );
    let queried = firestore
        .post(
            "E29 runQuery on the parent of r11",
            &firestore.documents(&format!("/{parent}:runQuery")),
            &json!({ "structuredQuery": { "from": [{ "collectionId": collection }] } }),
        )
        .await;
    found.not_served(e29, kc619, "runQuery on the parent of r11", &queried);
    let batch = firestore
        .post(
            "E29 batchGet of r11",
            &firestore.documents(":batchGet"),
            &json!({ "documents": [name] }),
        )
        .await;
    found.equal(
        e29,
        kc619,
        "batchGet of r11: status, the name found",
        &(batch.status, batch.json[0]["found"]["name"].as_str()),
        &(200, Some(name.as_str())),
    );
    let group = firestore
        .query(
            "E29 query over every collection for r11",
            &json!({ "from": [{ "collectionId": collection, "allDescendants": true }] }),
        )
        .await;
    found.equal(
        e29,
        kc619,
        "query over every collection for r11: status, the document among those returned",
        &(group.status, group.paths().contains(path)),
        &(200, true),
    );
}
