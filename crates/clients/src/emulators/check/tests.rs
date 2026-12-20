use super::{DATABASE_ROOT_TEXT, EmulatorResult, check_emulator, identifies, test_emulators};
use crate::emulators::EmulatorService;
use crate::emulators::address::{EmulatorAddress, EmulatorHost};
use crate::emulators::requests::EmulatorRequest;
use crate::emulators::stand_in::{Reply, StandIn, turns};
use firecraft_ports::fakes::block_on;
use firecraft_ports::http::limits;
use firecraft_testkit::covers;

const AUTH_ROOT: &str = r#"{"authEmulator":{"ready":true,"docs":"https://firebase.google.com/docs/emulator-suite","apiSpec":"/emulator/openapi.json"}}"#;

fn at(port: u16) -> EmulatorAddress {
    EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, port)
}

/// Each emulator of the pinned CLI, as KC-177, KC-311 and KC-312 record its answers.
fn suite() -> StandIn {
    let http = StandIn::new();
    http.answer("127.0.0.1:8080 /", 200, "Ok")
        .answer("127.0.0.1:9099 /", 200, AUTH_ROOT)
        .answer("127.0.0.1:9000 /", 400, DATABASE_ROOT_TEXT)
        .answer("127.0.0.1:9199 /v0", 200, r#"{"emulator":"storage"}"#)
        .answer(
            "127.0.0.1:9199 /b",
            200,
            r#"{"kind":"storage#buckets","items":[]}"#,
        );
    http
}

#[test]
fn each_emulator_is_recognised_by_the_answer_only_it_gives() {
    covers!("CON-002", "CON-128");
    let http = suite();
    let emulators: Vec<(EmulatorService, EmulatorAddress)> = EmulatorService::ALL
        .iter()
        .map(|service| (*service, EmulatorAddress::default_for(*service)))
        .collect();
    let results = block_on(test_emulators(&http, &emulators, &turns(5))).unwrap();
    assert_eq!(
        results,
        EmulatorService::ALL
            .iter()
            .map(|service| (*service, EmulatorResult::Reachable))
            .collect::<Vec<_>>()
    );
    // Only the requests of the table, each a bare GET.
    assert_eq!(
        http.places(),
        [
            "127.0.0.1:8080 /",
            "127.0.0.1:9000 /",
            "127.0.0.1:9099 /",
            "127.0.0.1:9199 /b",
            "127.0.0.1:9199 /v0",
        ]
    );
    assert!(
        http.sent()
            .iter()
            .all(|sent| sent.method == "GET" && sent.headers.is_empty())
    );
}

#[test]
fn not_running_something_else_and_failed_are_told_apart() {
    covers!("CON-002");
    let http = StandIn::new();
    // Firestore's port answers as the Realtime Database does; Authentication's is closed; the
    // Realtime Database's never answers; Storage's answers 501 at `/v0`.
    http.answer("127.0.0.1:8080 /", 400, DATABASE_ROOT_TEXT)
        .reply("127.0.0.1:9000 /", Reply::Silent)
        .answer("127.0.0.1:9199 /v0", 501, "");
    let check = |service| {
        block_on(check_emulator(
            &http,
            service,
            &EmulatorAddress::default_for(service),
            &turns(3),
        ))
        .unwrap()
    };
    assert_eq!(
        check(EmulatorService::Firestore),
        EmulatorResult::SomethingElse
    );
    assert_eq!(
        check(EmulatorService::Authentication),
        EmulatorResult::NotRunning
    );
    assert_eq!(
        check(EmulatorService::CloudStorage),
        EmulatorResult::SomethingElse
    );
    match check(EmulatorService::RealtimeDatabase) {
        EmulatorResult::Failed(error) => {
            assert_eq!(error.code().as_str(), "clients.emulator_time_limit");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_storage_emulator_whose_bucket_listing_fails_is_reported_failed() {
    covers!("CON-002");
    let http = StandIn::new();
    http.answer("127.0.0.1:9199 /v0", 200, r#"{"emulator":"storage"}"#)
        .answer("127.0.0.1:9199 /b", 403, r#"{"error":{}}"#);
    match block_on(check_emulator(
        &http,
        EmulatorService::CloudStorage,
        &at(9199),
        &turns(3),
    ))
    .unwrap()
    {
        EmulatorResult::Failed(error) => {
            assert_eq!(error.code().as_str(), "clients.emulator_listing_failed");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_answer_above_the_limit_fails_the_test() {
    covers!("SEC-061", "CON-002");
    let http = StandIn::new();
    let mut padded = String::from("Ok");
    padded.push_str(&" ".repeat(limits::PROBE_ANSWER));
    http.answer("127.0.0.1:8080 /", 200, &padded);
    match block_on(check_emulator(
        &http,
        EmulatorService::Firestore,
        &at(8080),
        &turns(3),
    ))
    .unwrap()
    {
        EmulatorResult::Failed(error) => {
            assert_eq!(error.code().as_str(), "http.body_too_large");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn only_the_exact_answers_identify_an_emulator() {
    covers!("CON-002");
    use EmulatorRequest::{AuthRoot, DatabaseRoot, FirestoreRoot, StorageBuckets, StorageVersion};
    assert!(identifies(FirestoreRoot, 200, b"Ok\n"));
    assert!(!identifies(FirestoreRoot, 200, b"OK"));
    assert!(!identifies(FirestoreRoot, 404, b"Ok"));
    assert!(identifies(DatabaseRoot, 400, DATABASE_ROOT_TEXT.as_bytes()));
    assert!(!identifies(
        DatabaseRoot,
        200,
        DATABASE_ROOT_TEXT.as_bytes()
    ));
    assert!(identifies(AuthRoot, 200, AUTH_ROOT.as_bytes()));
    assert!(!identifies(
        AuthRoot,
        200,
        br#"{"authEmulator":{"ready":"true"}}"#
    ));
    assert!(!identifies(AuthRoot, 200, b"Ok"));
    assert!(identifies(
        StorageVersion,
        200,
        br#"{"emulator":"storage"}"#
    ));
    assert!(!identifies(
        StorageVersion,
        200,
        br#"{"emulator":"firestore"}"#
    ));
    assert!(identifies(
        StorageBuckets,
        200,
        br#"{"kind":"storage#buckets"}"#
    ));
    assert!(!identifies(
        StorageBuckets,
        200,
        br#"{"kind":"storage#objects"}"#
    ));
    for request in [
        EmulatorRequest::HubEmulators,
        EmulatorRequest::HubLocator,
        EmulatorRequest::UiConfig,
    ] {
        assert!(!identifies(request, 200, b"{}"));
    }
}
