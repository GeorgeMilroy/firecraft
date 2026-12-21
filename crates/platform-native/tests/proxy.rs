//! SEC-028: no proxy named by the environment takes effect. With `HTTPS_PROXY`, `HTTP_PROXY` and
//! `ALL_PROXY` (in both letter cases) naming a loopback recorder of the test kit, a request to a
//! stand-in reaches the stand-in and nothing reaches the recorder.
//!
//! Environment variables belong to the whole process, and changing them while other tests run
//! would disturb those tests (QA-060). So the test never changes its own environment: it starts
//! this test binary again as a child process that runs only this test, with the proxy variables
//! set for that child alone, and the child sends the request. The stand-in and the recorder live
//! in the parent, which then reads what each received. This file holds this one test, so that the
//! child cannot run anything else either.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::process::Command;

use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::{DestinationClass, EgressPolicy, HttpClient, HttpRequest, Method, Url};
use firecraft_testkit::covers;
use firecraft_testkit::standins::ProxyRecorder;
use firecraft_testkit::standins::oauth::OAuth;

/// Holds the stand-in's routes in the child's environment; set only there.
const CHILD_ROUTES: &str = "FIRECRAFT_PROXY_TEST_ROUTES";

/// The proxy variables `reqwest` reads, in both letter cases.
const PROXY_VARIABLES: &[&str] = &[
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
];

#[tokio::test]
async fn proxy_variables_take_no_effect() {
    covers!(C: "SEC-028");
    if let Ok(routes) = std::env::var(CHILD_ROUTES) {
        // The child: the variables are set; the request must still go straight to the stand-in.
        let routing = firecraft_ports::routing::TestRouting::from_json(&routes).unwrap();
        let (client, _) = NativeHttpClient::routed(EgressPolicy::fixed(), routing.routes).unwrap();
        let request = HttpRequest::new(
            DestinationClass::RealProject,
            Method::Post,
            Url::parse("https://oauth2.googleapis.com/tokeninfo").unwrap(),
        )
        .unwrap()
        .with_header("authorization", "Bearer synthetic-access")
        .unwrap();
        let response = client.send(request).await.unwrap();
        assert_eq!(response.status, 200);
        return;
    }
    let standin = OAuth::start().unwrap();
    let recorder = ProxyRecorder::start().unwrap();
    let routing = firecraft_ports::routing::TestRouting {
        routes: standin.routing().unwrap(),
        record_path: None,
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts its own binary again, as a child process"
    )]
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "proxy_variables_take_no_effect",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ROUTES, routing.to_json())
        .env_remove("NO_PROXY")
        .env_remove("no_proxy");
    for name in PROXY_VARIABLES {
        command.env(name, recorder.url());
    }
    let status = tokio::task::spawn_blocking(move || command.status().unwrap())
        .await
        .unwrap();
    assert!(status.success(), "the child's request failed");
    assert_eq!(
        standin.received().len(),
        1,
        "the request reached the stand-in"
    );
    assert!(
        recorder.received().is_empty(),
        "a request went through the proxy: {:?}",
        recorder.received()
    );
}
