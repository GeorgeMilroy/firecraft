//! The proof of QA-058: the pinned emulators start, each answers one real request sent through
//! the app's own HTTP adapter, their data resets, and stopping leaves no process and no open port.
//!
//! Needs Java 21 and the pinned Firebase CLI, so it is ignored in the ordinary test run; see
//! `firecraft_testkit::emulators` for the command that runs it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::net::TcpStream;
use std::time::{Duration, Instant};

use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::{Destination, EgressPolicy, HttpClient, HttpRequest, Method, Url};
use firecraft_testkit::emulators::{ADMIN_TOKEN, EmulatorSuite, Service, still_running};
use serde_json::{Value, json};

/// Sends one request through the desktop adapter and returns the status and body. Every URL is
/// first checked to be loopback: the policy also admits the Google hosts, and this test must
/// reach nothing but the emulators.
async fn send(
    client: &NativeHttpClient,
    method: Method,
    url: &str,
    content_type: &str,
    body: Vec<u8>,
) -> (u16, Vec<u8>) {
    let (url, destination): (Url, Destination) = EgressPolicy::fixed().parse(url).unwrap();
    assert_eq!(destination, Destination::Loopback, "{url}");
    let request = HttpRequest::new(method, url)
        .with_header("authorization", format!("Bearer {ADMIN_TOKEN}"))
        .unwrap()
        .with_header("content-type", content_type)
        .unwrap()
        .with_body(body);
    let described = format!("{method:?} {}", url_text_of(&request));
    let mut response = client
        .send(request)
        .await
        .unwrap_or_else(|error| panic!("{described}: {error:?}"));
    let mut bytes = Vec::new();
    while let Some(chunk) = response.body.next_chunk().await.unwrap() {
        bytes.extend_from_slice(&chunk);
    }
    (response.status, bytes)
}

async fn send_json(
    client: &NativeHttpClient,
    method: Method,
    url: &str,
    body: &Value,
) -> (u16, Value) {
    let payload = if body.is_null() {
        Vec::new()
    } else {
        serde_json::to_vec(body).unwrap()
    };
    let (status, bytes) = send(client, method, url, "application/json", payload).await;
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

/// The URL without its query, for a failure message.
fn url_text_of(request: &HttpRequest) -> String {
    let mut url = request.url().clone();
    url.set_query(None);
    url.to_string()
}

/// A name nobody else uses, for synthetic data (QA-071).
fn generated(prefix: &str, suite: &EmulatorSuite) -> String {
    format!(
        "{prefix}-{}",
        suite.project_id().trim_start_matches("demo-")
    )
}

#[tokio::test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
async fn the_pinned_emulators_start_answer_reset_and_stop() {
    firecraft_testkit::covers!(E: "QA-058");
    let started = Instant::now();
    let suite = EmulatorSuite::start().unwrap();
    eprintln!("the suite answered after {:?}", started.elapsed());
    let client = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
    let project = suite.project_id().to_owned();

    // Firestore: create a document, read it back (KC-020).
    let firestore = suite.endpoint(Service::Firestore).origin();
    let documents = format!("{firestore}/v1/projects/{project}/databases/(default)/documents");
    let name = generated("name", &suite);
    let (status, _) = send_json(
        &client,
        Method::Post,
        &format!("{documents}/things?documentId=first"),
        &json!({ "fields": { "name": { "stringValue": name } } }),
    )
    .await;
    assert_eq!(status, 200);
    let document_url = format!("{documents}/things/first");
    let (status, document) = send_json(&client, Method::Get, &document_url, &Value::Null).await;
    assert_eq!(status, 200, "{document}");
    assert_eq!(document["fields"]["name"]["stringValue"], name.as_str());

    // Authentication: create an account and look it up (KC-057), as an administrator.
    let auth = suite.endpoint(Service::Auth).origin();
    let accounts = format!("{auth}/identitytoolkit.googleapis.com/v1/projects/{project}/accounts");
    let email = format!("{}@example.com", generated("user", &suite));
    let (status, created) = send_json(
        &client,
        Method::Post,
        &accounts,
        &json!({ "email": email, "password": generated("password", &suite) }),
    )
    .await;
    assert_eq!(status, 200, "{created}");
    let uid = created["localId"].as_str().unwrap().to_owned();
    let lookup = format!("{accounts}:lookup");
    let (status, found) =
        send_json(&client, Method::Post, &lookup, &json!({ "localId": [uid] })).await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["users"][0]["email"], email.as_str());

    // Realtime Database: write a value and read it back, selecting the instance with `ns`
    // (KC-066).
    let database = suite.endpoint(Service::Database).origin();
    let value_url = format!(
        "{database}/things/first.json?ns={}",
        suite.database_namespace()
    );
    let (status, _) = send_json(&client, Method::Put, &value_url, &json!({ "name": name })).await;
    assert_eq!(status, 200);
    let (status, value) = send_json(&client, Method::Get, &value_url, &Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(value, json!({ "name": name }));

    // Cloud Storage: upload a small object and download it again (KC-073).
    let storage = suite.endpoint(Service::Storage).origin();
    let bucket = suite.storage_bucket();
    let content = format!("generated content for {name}").into_bytes();
    let (status, uploaded) = send(
        &client,
        Method::Post,
        &format!(
            "{storage}/upload/storage/v1/b/{bucket}/o?uploadType=media&name=things%2Ffirst.txt"
        ),
        "text/plain",
        content.clone(),
    )
    .await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&uploaded));
    let object_url = format!("{storage}/storage/v1/b/{bucket}/o/things%2Ffirst.txt?alt=media");
    let (status, downloaded) =
        send(&client, Method::Get, &object_url, "text/plain", Vec::new()).await;
    assert_eq!(status, 200);
    assert_eq!(downloaded, content);

    // Reset, and every value is gone.
    suite.reset_all().unwrap();
    let (status, _) = send_json(&client, Method::Get, &document_url, &Value::Null).await;
    assert_eq!(status, 404);
    let (status, found) =
        send_json(&client, Method::Post, &lookup, &json!({ "localId": [uid] })).await;
    assert_eq!(status, 200);
    assert!(found.get("users").is_none(), "{found}");
    let (status, value) = send_json(&client, Method::Get, &value_url, &Value::Null).await;
    assert_eq!((status, value), (200, Value::Null));
    let (status, _) = send(&client, Method::Get, &object_url, "text/plain", Vec::new()).await;
    assert_eq!(status, 404);

    // Stop: no process the harness started is left, and every port is closed.
    let processes = suite.processes().to_vec();
    let names: Vec<&str> = processes.iter().map(|p| p.name()).collect();
    assert!(
        names.iter().filter(|name| name.starts_with("java")).count() >= 3,
        "expected the Firestore, Database and Storage rules JVMs among {names:?}"
    );
    let endpoints: Vec<_> = Service::ALL
        .iter()
        .map(|service| suite.endpoint(*service))
        .chain([suite.hub()])
        .collect();
    let stopping = Instant::now();
    suite.stop().unwrap();
    eprintln!(
        "stopped {} processes ({}) in {:?}",
        processes.len(),
        names.join(", "),
        stopping.elapsed()
    );
    assert_eq!(still_running(&processes).unwrap(), []);
    for endpoint in endpoints {
        #[expect(
            clippy::disallowed_methods,
            reason = "a bare connection attempt to a loopback port of a stopped emulator, to \
                      show that nothing listens there any more"
        )]
        let connected = TcpStream::connect_timeout(&endpoint.socket_addr(), Duration::from_secs(2));
        assert!(
            connected.is_err(),
            "{} still accepts connections",
            endpoint.origin()
        );
    }
}

#[test]
#[ignore = "needs Java 21 and the pinned Firebase CLI: run with the e2e nextest profile"]
fn a_test_that_panics_leaves_no_process_and_no_directory() {
    firecraft_testkit::covers!(E: "QA-055");
    let recorded = std::sync::Mutex::new(Vec::new());
    let directory = std::env::temp_dir();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let suite = EmulatorSuite::start().unwrap();
        *recorded.lock().unwrap() = suite.processes().to_vec();
        let project = suite.project_id().to_owned();
        panic!("a deliberate failure while the suite of {project} runs");
    }));
    let message = outcome.unwrap_err();
    let message = message.downcast_ref::<String>().unwrap();
    let project = message.rsplit(' ').nth(1).unwrap();
    let processes = recorded.into_inner().unwrap();
    assert!(processes.len() >= 5, "{processes:?}");
    assert_eq!(still_running(&processes).unwrap(), []);
    assert!(
        !directory
            .join(format!("firecraft-emulators-{project}"))
            .exists(),
        "the suite's directory is left behind"
    );
}
