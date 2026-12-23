//! The start of each desktop program without a network, in a test build (PRD-017, QA-054): every Google host
//! of the allow list is routed to a loopback port where nothing listens, as on a machine without
//! a network, and the egress record of the test build shows what the start sent.
//!
//! What this can show, and what it cannot. The test kit's routing and egress record exist only
//! in a build with the test-only `testkit` feature (ARC-091), and the self-test of such a build
//! refuses to go on, by design: its first check is that the test kit is absent, so it ends with
//! exit code 16 before the window opens, and draws nothing. The release build, whose self-test
//! draws (`self_test.rs`, in the `desktop` row), reads no routing and writes no record. So this
//! test proves the part of the start that runs before the window in a build that can be
//! routed: the checks run, the test kit's presence is refused, and nothing is sent but the
//! self-test's own request to its own loopback listener; no Google host is asked anything. It
//! does not prove that the window starts without a network.
//!
//! It needs neither a display nor a graphics adapter, so it runs with the ordinary tests, in
//! every build with the `testkit` feature (`--all-features`).

#![cfg(feature = "testkit")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::process::Command;
use std::time::{Duration, Instant};

use firecraft_ports::egress::FIXED_HOSTS;
use firecraft_ports::routing::{EgressEntry, ROUTING_VARIABLE, RoutingTable, TestRouting};
use firecraft_testkit::{TempDir, covers};

/// The app's exit code when a check beyond the renderer failed (`apps/firecraft/src/lib.rs`).
const SYSTEM_CHECK: i32 = 16;

/// How long the test waits for the app at most; the checks before the window take a second.
const BOUND: Duration = Duration::from_secs(60);

/// Every fixed host of the allow list, routed to a loopback port where nothing listens.
fn nowhere() -> RoutingTable {
    // The listener is dropped at once: its port is then one where nothing listens.
    let closed = firecraft_testkit::loopback_listener()
        .unwrap()
        .local_addr()
        .unwrap();
    FIXED_HOSTS.iter().fold(RoutingTable::new(), |table, host| {
        table.with_route(host, closed).unwrap()
    })
}

/// The current log file below `dir`, wherever the platform puts it.
fn find_log(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|name| name == "firecraft.log") {
                return Some(path);
            }
        }
    }
    None
}

#[test]
fn without_a_network_the_test_build_refuses_itself_and_asks_no_google_host() {
    covers!(E: "QA-054");
    starts_without_a_network(env!("CARGO_BIN_EXE_firecraft"));
}

/// The same for the program that is to replace it, on the same composition.
#[cfg(feature = "gpui-interface")]
#[test]
fn the_program_on_the_new_interface_refuses_itself_and_asks_no_google_host_either() {
    covers!(E: "QA-054");
    starts_without_a_network(env!("CARGO_BIN_EXE_firecraft-gpui"));
}

fn starts_without_a_network(program: &str) {
    let scratch = TempDir::new("firecraft-offline").unwrap();
    let record = scratch.path().join("egress.jsonl");
    let routing = TestRouting {
        routes: nowhere(),
        record_path: Some(record.to_string_lossy().into_owned()),
    }
    .to_json();
    let started = Instant::now();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts the app it tests"
    )]
    let output = Command::new(program)
        .arg("--self-test")
        .env(ROUTING_VARIABLE, routing)
        // The log and the temporary folder in the scratch directory (LOC-005 locations).
        .env("LOCALAPPDATA", scratch.path())
        .env("HOME", scratch.path())
        .env("XDG_STATE_HOME", scratch.path())
        .env("TMP", scratch.path())
        .env("TEMP", scratch.path())
        .env("TMPDIR", scratch.path())
        // Never the store or the keychain: those are asked for on a runner's packaged app only.
        .env_remove("FIRECRAFT_SELF_TEST_SYSTEM")
        .env_remove("FIRECRAFT_TEST_DATA_DIR")
        .output()
        .expect("the app could not be started");
    assert!(
        started.elapsed() < BOUND,
        "the start took {:?}",
        started.elapsed()
    );
    let log = find_log(scratch.path())
        .and_then(|log| std::fs::read_to_string(log).ok())
        .unwrap_or_default();
    let checks = log
        .lines()
        .find(|line| line.contains("self-test system checks"))
        .unwrap_or("(the app logged no system checks)");
    // The checks ran without a network, the request over loopback among them, and the test
    // kit's presence ended the self-test before the window, as it must in a build that ships.
    // Each part of the kit this build holds is named: the app's feature and the routing of the
    // desktop adapter and of the ports (ARC-091).
    assert_eq!(output.status.code(), Some(SYSTEM_CHECK), "{checks}");
    assert!(
        checks.contains("ERROR self-test system checks ")
            && checks.ends_with(
                "testkit_absent=failed loopback=passed store=not_asked keychain=not_asked \
                 testkit_app_feature=present testkit_adapter_routing=present \
                 testkit_ports_routing=present"
            ),
        "{checks}"
    );
    // What the start sent: the self-test's own request to its own listener, and nothing else.
    let sent: Vec<EgressEntry> = std::fs::read_to_string(&record)
        .unwrap_or_default()
        .lines()
        .map(|line| EgressEntry::from_json_line(line).unwrap())
        .collect();
    let outside: Vec<&EgressEntry> = sent
        .iter()
        .filter(|entry| entry.host != "127.0.0.1")
        .collect();
    assert!(outside.is_empty(), "the start asked {outside:?}");
    assert_eq!(sent.len(), 1, "{sent:?}");
}
