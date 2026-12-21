//! The egress check of the end-to-end suite (QA-046, SEC-090): every machine of these tests reads
//! the egress record of its CLI runs when it is dropped and fails the test on a host outside the
//! allow list or on a header or query parameter whose name is not listed
//! (`end_to_end::check_egress`). These tests show the check itself fails.
//!
//! No FireCraft build can send such a request: the egress policy refuses a host outside the allow
//! list before anything is sent or recorded, and `HttpRequest` refuses identifying headers. So the
//! failing records are written by hand, in the record file a CLI run appends to, beside requests
//! that a real run made; the real run's part shows the same check passing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};

use end_to_end::{Google, Machine, routed_machine};
use firecraft_testkit::covers;
use serde_json::json;

/// A machine with a real CLI run's requests in its record: a pasted-token connection added,
/// whose token is checked and whose services are probed.
fn machine_with_a_real_run(name: &str, google: &Google) -> Machine {
    let machine = routed_machine(name, google);
    machine.ok(
        "connections.add_access_token",
        &json!({
            "token": "synthetic-pasted-token",
            "project_id": "demo-project",
            "name": "Demo",
            "environment": "development",
        }),
    );
    assert!(!machine.egress().is_empty(), "the run sent its requests");
    machine
}

/// Appends `line` to `machine`'s egress record, as a run of the test build would.
fn append(machine: &Machine, line: &str) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(machine.record_path())
        .unwrap();
    writeln!(file, "{line}").unwrap();
}

/// The message with which dropping `machine` fails the test, or `None` when it passes.
fn failure_on_drop(machine: Machine) -> Option<String> {
    let outcome = catch_unwind(AssertUnwindSafe(move || drop(machine)));
    outcome.err().map(|payload| {
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| {
                payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
            })
            .unwrap_or_default()
    })
}

/// A request to a host outside the allow list fails the test that made it, naming the host.
#[test]
fn a_request_to_a_host_outside_the_allow_list_fails_the_test() {
    covers!(E: "QA-046", "SEC-090");
    let google = Google::start();
    let clean = machine_with_a_real_run("egress-clean", &google);
    assert_eq!(
        failure_on_drop(clean),
        None,
        "the real run passes the check"
    );

    let machine = machine_with_a_real_run("egress-host", &google);
    append(
        &machine,
        r#"{"method":"POST","host":"collector.example.com","headers":["content-type"],"query":[]}"#,
    );
    let failure = failure_on_drop(machine).expect("the check fails");
    assert!(failure.contains("collector.example.com"), "{failure}");
    assert!(failure.contains("QA-046"), "{failure}");
}

/// A request that carries a header or a query parameter naming the device or the installation
/// fails the test, naming each such name; an allowed host does not excuse it.
#[test]
fn an_identifier_the_api_does_not_require_fails_the_test() {
    covers!(E: "SEC-090");
    let google = Google::start();
    let machine = machine_with_a_real_run("egress-identifier", &google);
    append(
        &machine,
        r#"{"method":"GET","host":"firebase.googleapis.com","headers":["authorization","x-device-id"],"query":["pageToken","installation_id"]}"#,
    );
    let failure = failure_on_drop(machine).expect("the check fails");
    assert!(failure.contains("header x-device-id"), "{failure}");
    assert!(failure.contains("query installation_id"), "{failure}");
    assert!(!failure.contains("authorization"), "{failure}");
    assert!(!failure.contains("pageToken"), "{failure}");
}
