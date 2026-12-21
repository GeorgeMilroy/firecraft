//! The test routing of QA-057 in the desktop adapter, built with its test-only `testkit` feature:
//! a request to a routed Google host passes the egress policy and its destination class as in a
//! release build, then reaches the test kit's stand-in on loopback, and every request sent is in
//! the egress record.
//!
//! Two tests need the routing variable in the environment of a client. The environment belongs to
//! the whole process, so they never change their own: each starts this test binary again as a
//! child process, running only itself, with the variable set for that child alone (QA-060), and
//! the child does the part that needs it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code; a failed assumption fails the test"
)]

use std::process::Command;

use firecraft_model::Category;
use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::routing::{ROUTING_VARIABLE, RoutingTable, TestRouting};
use firecraft_ports::{DestinationClass, EgressPolicy, HttpClient, HttpRequest, Method, Url};
use firecraft_testkit::standins::oauth::OAuth;
use firecraft_testkit::standins::{EgressEntry, assert_only_allowed_hosts, read_record};
use firecraft_testkit::{TempDir, covers};

/// Names the test a child process runs; set only in the child's environment.
const CHILD: &str = "FIRECRAFT_ROUTING_TEST_CHILD";

fn token_info(class: DestinationClass) -> HttpRequest {
    HttpRequest::new(
        class,
        Method::Post,
        Url::parse("https://oauth2.googleapis.com/tokeninfo").unwrap(),
    )
    .unwrap()
    .with_header("authorization", "Bearer synthetic-access")
    .unwrap()
    .with_header("content-type", "application/x-www-form-urlencoded")
    .unwrap()
}

/// The record entry of [`token_info`]: names only, no value.
fn token_info_entry() -> EgressEntry {
    EgressEntry {
        method: Method::Post,
        host: String::from("oauth2.googleapis.com"),
        headers: vec![String::from("authorization"), String::from("content-type")],
        query: Vec::new(),
    }
}

/// Runs `test` of this binary again in a child process with `variables` added to its
/// environment; true when it passed.
fn run_in_child(test: &str, variables: &[(&str, String)]) -> bool {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts its own binary again, as a child process"
    )]
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, test);
    for (name, value) in variables {
        command.env(name, value);
    }
    command.status().unwrap().success()
}

fn in_child(test: &str) -> bool {
    std::env::var(CHILD).is_ok_and(|named| named == test)
}

#[tokio::test]
async fn a_routed_request_reaches_its_stand_in_with_the_host_it_named() {
    covers!("QA-057", "SEC-054");
    let standin = OAuth::start().unwrap();
    let (client, record) =
        NativeHttpClient::routed(EgressPolicy::fixed(), standin.routing().unwrap()).unwrap();
    let response = client
        .send(token_info(DestinationClass::RealProject))
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    let received = standin.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].method, "POST");
    assert_eq!(received[0].target, "/tokeninfo");
    assert_eq!(received[0].header("host"), Some("oauth2.googleapis.com"));
    // The record names the host as the caller named it, never the stand-in's address.
    assert_eq!(record.entries(), [token_info_entry()]);
    assert_eq!(client.egress_record().entries().len(), 1);
    assert_only_allowed_hosts(&EgressPolicy::fixed(), &record.entries());
    // The stand-in's address is an IP literal: nothing was looked up.
    assert_eq!(client.dns_lookups_started(), 0);
}

#[tokio::test]
async fn a_routed_host_is_checked_as_in_a_release_build() {
    covers!("QA-057", "SEC-054", "ARC-093");
    let standin = OAuth::start().unwrap();
    let (client, record) =
        NativeHttpClient::routed(EgressPolicy::fixed(), standin.routing().unwrap()).unwrap();
    // The class is checked before the route is taken.
    for class in [DestinationClass::Emulator, DestinationClass::Application] {
        let error = client.send(token_info(class)).await.unwrap_err();
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(error.code().as_str(), "egress.class_mismatch");
    }
    // So are the scheme and the port of the URL the caller named.
    for url in [
        "http://oauth2.googleapis.com/token",
        "https://oauth2.googleapis.com:8443/token",
    ] {
        let request = HttpRequest::new(
            DestinationClass::RealProject,
            Method::Post,
            Url::parse(url).unwrap(),
        )
        .unwrap();
        let error = client.send(request).await.unwrap_err();
        assert!(
            error.code().as_str().starts_with("egress."),
            "{url}: {error}"
        );
    }
    assert!(standin.received().is_empty());
    assert!(record.entries().is_empty(), "a refused request is not sent");
    assert_eq!(client.dns_lookups_started(), 0);
}

#[test]
fn a_route_is_only_for_an_allowed_host_on_loopback() {
    covers!("QA-057");
    let loopback = "127.0.0.1:1".parse().unwrap();
    assert!(
        RoutingTable::new()
            .with_route("evil.example", loopback)
            .is_err()
    );
    let elsewhere = "192.0.2.1:80".parse().unwrap();
    assert!(
        RoutingTable::new()
            .with_route("oauth2.googleapis.com", elsewhere)
            .is_err()
    );
}

/// A process started with the routing variable sends a routed host to its stand-in and writes
/// every request to the record file, which the parent reads.
#[tokio::test]
async fn the_routing_variable_routes_a_process_and_writes_its_record() {
    covers!("QA-057", "QA-046");
    const NAME: &str = "the_routing_variable_routes_a_process_and_writes_its_record";
    if in_child(NAME) {
        let client = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
        let response = client
            .send(token_info(DestinationClass::RealProject))
            .await
            .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(client.egress_record().entries().len(), 1);
        return;
    }
    let standin = OAuth::start().unwrap();
    let directory = TempDir::new("routing").unwrap();
    let path = directory.path().join("egress.jsonl");
    let routing = TestRouting {
        routes: standin.routing().unwrap(),
        record_path: Some(path.to_str().unwrap().to_owned()),
    };
    assert!(run_in_child(NAME, &[(ROUTING_VARIABLE, routing.to_json())]));
    let entries = read_record(&path).unwrap();
    assert_eq!(entries, [token_info_entry()]);
    assert_only_allowed_hosts(&EgressPolicy::fixed(), &entries);
    assert_eq!(standin.received().len(), 1);
}

/// A value the test build cannot read stops the client instead of sending requests where the
/// test did not mean them to go.
#[test]
fn a_routing_variable_that_cannot_be_read_stops_the_client() {
    covers!("QA-057");
    const NAME: &str = "a_routing_variable_that_cannot_be_read_stops_the_client";
    if in_child(NAME) {
        let error = NativeHttpClient::new(EgressPolicy::fixed()).unwrap_err();
        assert_eq!(error.code().as_str(), "testkit.routing_invalid");
        return;
    }
    assert!(run_in_child(
        NAME,
        &[(ROUTING_VARIABLE, String::from("{\"routes\": [1]}"))]
    ));
}

/// The record check of QA-046 fails a test whose record names a host outside the allow list.
#[test]
#[should_panic(expected = "outside the allow list")]
fn the_record_check_fails_on_a_host_outside_the_list() {
    covers!("QA-046", "SEC-090");
    assert_only_allowed_hosts(
        &EgressPolicy::fixed(),
        &[EgressEntry {
            method: Method::Get,
            host: String::from("evil.example"),
            headers: Vec::new(),
            query: Vec::new(),
        }],
    );
}

/// A request to a host that has no route goes where it names, and is in the record all the same:
/// it is the only kind of request that can leave the machine, and the one the checks of QA-046
/// and SEC-090 exist to see. The host here is loopback, so that nothing leaves this machine.
#[tokio::test]
async fn a_request_without_a_route_is_recorded_too() {
    covers!("QA-057", "QA-046", "SEC-090");
    let standin = OAuth::start().unwrap();
    // The table routes the Google host only; the request names the stand-in's loopback address.
    let (client, record) =
        NativeHttpClient::routed(EgressPolicy::fixed(), standin.routing().unwrap()).unwrap();
    let address = standin
        .routing()
        .unwrap()
        .address_for("oauth2.googleapis.com")
        .unwrap();
    let url = format!("http://127.0.0.1:{}/tokeninfo?alt=json", address.port());
    let request = HttpRequest::new(
        DestinationClass::Emulator,
        Method::Post,
        Url::parse(&url).unwrap(),
    )
    .unwrap()
    .with_header("authorization", "Bearer synthetic-access")
    .unwrap();
    let response = client.send(request).await.unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(standin.received().len(), 1);
    assert_eq!(
        record.entries(),
        [EgressEntry {
            method: Method::Post,
            host: String::from("127.0.0.1"),
            headers: vec![String::from("authorization")],
            query: vec![String::from("alt")],
        }]
    );
}

/// A record file that cannot be written fails the request before it is sent: a test that read
/// an incomplete record would pass for the wrong reason (QA-057).
#[tokio::test]
async fn a_record_that_cannot_be_written_fails_the_request() {
    covers!("QA-057", "SEC-090");
    const NAME: &str = "a_record_that_cannot_be_written_fails_the_request";
    if in_child(NAME) {
        let client = NativeHttpClient::new(EgressPolicy::fixed()).unwrap();
        let error = client
            .send(token_info(DestinationClass::RealProject))
            .await
            .unwrap_err();
        assert_eq!(error.category(), Category::Internal);
        assert_eq!(error.code().as_str(), "testkit.record_unwritable");
        assert!(client.egress_record().entries().is_empty());
        return;
    }
    let standin = OAuth::start().unwrap();
    let directory = TempDir::new("routing").unwrap();
    // A directory where the record file should be: it cannot be opened for appending.
    let routing = TestRouting {
        routes: standin.routing().unwrap(),
        record_path: Some(directory.path().to_str().unwrap().to_owned()),
    };
    assert!(run_in_child(NAME, &[(ROUTING_VARIABLE, routing.to_json())]));
    assert!(standin.received().is_empty(), "the request was not sent");
}
