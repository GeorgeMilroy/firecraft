//! The privacy statement held to the code (SEC-093): it speaks of exactly the kinds of request
//! that `firecraft-auth` and `firecraft-clients` can send, on the hosts they send them to; it says
//! that documents are changed, and of no other change, for the commands of the engine that change a
//! project; and it names every kind of data the engine keeps. A session's own requests are held to it by the tests of
//! `firecraft-gui`.
//!
//! These tests live in the test kit because it may see the clients and the interface both.

#![allow(clippy::unwrap_used, reason = "a failed unwrap is how a test reports")]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use firecraft_auth::assertion::TOKEN_ENDPOINT;
use firecraft_auth::google::request::AUTHORIZATION_ENDPOINT;
use firecraft_auth::google::revocation::REVOCATION_ENDPOINT;
use firecraft_auth::token_info::TOKEN_INFO_ENDPOINT;
use firecraft_clients::firestore::EMULATOR_REQUESTS;
use firecraft_clients::{EmulatorRequest, Request};
use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::commands::registry;
use firecraft_engine::{About, BuildInfo};
use firecraft_model::Effect;
use firecraft_ports::{CapabilityReport, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::requests::kind_of;
use firecraft_ui_core::app::data::family_name;
use firecraft_ui_core::app::privacy::{Block, statement};

/// The path of each request to Google, as the clients build it. A request that is added to the
/// clients does not compile here until its path is given, and fails below until the statement
/// speaks of it.
const fn paths(request: Request) -> &'static [&'static str] {
    match request {
        Request::ProjectList => &["/v1beta1/projects"],
        Request::ProjectGet => &["/v1beta1/projects/p"],
        Request::FirestoreDatabases => &["/v1/projects/p/databases"],
        Request::AuthUsers => &["/v1/projects/p/accounts:batchGet"],
        Request::LinkedBuckets => &["/v1beta/projects/p/buckets"],
        Request::DatabaseInstances => &["/v1beta/projects/1/locations/-/instances"],
        // Those of `EMULATOR_REQUESTS`, which are the same at Google.
        Request::FirestoreCollectionIds
        | Request::FirestoreDocumentsList
        | Request::FirestoreBatchGet
        | Request::FirestoreCommit
        | Request::FirestoreRunQuery
        | Request::FirestoreRunAggregationQuery => &[],
    }
}

/// Every `(host, kind)` the code can send.
fn sendable() -> BTreeSet<(String, String)> {
    let mut all = BTreeSet::new();
    let mut add = |host: &str, path: &str| {
        let kind = kind_of(path);
        assert!(kind.is_some(), "no kind of request for {path}");
        let _ = all.insert((host.to_owned(), kind.unwrap_or_default().to_owned()));
    };
    for endpoint in [TOKEN_ENDPOINT, REVOCATION_ENDPOINT, TOKEN_INFO_ENDPOINT] {
        let (host, path) = endpoint
            .strip_prefix("https://")
            .and_then(|rest| rest.split_once('/'))
            .unwrap();
        add(host, &format!("/{path}"));
    }
    for request in Request::ALL {
        for path in paths(request) {
            add(request.host(), path);
        }
    }
    for (_, path) in EMULATOR_REQUESTS {
        for host in [Request::FirestoreRunQuery.host(), "127.0.0.1", "added"] {
            add(host, path);
        }
    }
    for request in EmulatorRequest::ALL {
        for host in ["127.0.0.1", "added"] {
            add(host, request.path());
        }
    }
    all
}

#[test]
fn the_statement_speaks_of_exactly_the_requests_the_code_can_send() {
    covers!("SEC-093");
    let sendable = sendable();
    let mut said = BTreeSet::new();
    for block in statement() {
        let Block::Host(row) = block else { continue };
        let hosts: Vec<&str> = if row.hosts.starts_with("An emulator host you added") {
            vec!["added"]
        } else if row.hosts.contains("127.0.0.1") {
            vec!["127.0.0.1"]
        } else {
            row.hosts.split(", ").collect()
        };
        for kind in &row.requests {
            let kind = format!("{kind:?}");
            let pairs: Vec<(String, String)> = hosts
                .iter()
                .map(|host| ((*host).to_owned(), kind.clone()))
                .filter(|pair| sendable.contains(pair))
                .collect();
            assert!(!pairs.is_empty(), "{}: nothing sends {kind}", row.hosts);
            said.extend(pairs);
        }
        // A row that says nothing is sent to its hosts is right.
        if row.requests.is_empty() {
            for host in hosts {
                assert!(!sendable.iter().any(|(to, _)| to == host), "{host}");
            }
        }
    }
    assert_eq!(said, sendable);
}

/// Every address that the sources in `directory` give a constant named `…_ENDPOINT`.
fn endpoints(directory: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(endpoints(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let source = fs::read_to_string(&path).unwrap();
            // The value may stand on the next line.
            for (_, value) in source
                .split("const ")
                .filter_map(|one| one.split_once("_ENDPOINT: &str ="))
                .filter(|(name, _)| !name.contains(char::is_whitespace))
            {
                found.insert(value.split('"').nth(1).unwrap().to_owned());
            }
        }
    }
    found
}

#[test]
fn every_address_of_the_sign_in_is_held_to_the_statement() {
    // An endpoint added to `firecraft-auth` fails here until `sendable` holds it to the statement.
    // The browser, and not FireCraft, opens that of the authorization.
    covers!("SEC-093");
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("../auth/src");
    let known = [
        TOKEN_ENDPOINT,
        REVOCATION_ENDPOINT,
        TOKEN_INFO_ENDPOINT,
        AUTHORIZATION_ENDPOINT,
    ];
    assert_eq!(endpoints(&sources), known.map(str::to_owned).into());
}

#[test]
fn nothing_but_documents_can_be_changed_as_the_statement_says() {
    covers!("SEC-093");
    let about = About {
        build: BuildInfo {
            version: "0.0.0",
            commit: "unknown",
            date: "unknown",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    };
    let registry = registry(about).unwrap();
    let changing: Vec<_> = registry
        .specs()
        .filter(|spec| matches!(spec.meta().effect, Effect::Write | Effect::Destructive))
        .map(|spec| spec.id().to_string())
        // The engine's own test command, which no build of an app has.
        .filter(|id| !id.starts_with("testkit."))
        .collect();
    // The statement speaks of creating, editing, copying and deleting documents and of undoing
    // that. A command of another service or kind fails here until the statement speaks of it.
    let said = [
        "activity.undo",
        "firestore.documents.create",
        "firestore.documents.delete",
        "firestore.documents.delete_selected",
        "firestore.documents.duplicate",
        "firestore.documents.update",
        "firestore.documents.update_many",
    ];
    assert_eq!(changing, said);
}

#[test]
fn the_statement_names_every_kind_of_data_that_is_kept() {
    covers!("SEC-093");
    let texts: Vec<String> = statement()
        .into_iter()
        .filter_map(|block| match block {
            Block::Item(text) => Some(text),
            _ => None,
        })
        .collect();
    let families = DataFamily::ALL
        .into_iter()
        .chain([DataFamily::PremigrationCopy]);
    // Credentials are said first, in a sentence of their own.
    for family in families.filter(|family| *family != DataFamily::Credentials) {
        let name = family_name(family);
        let named = texts.iter().any(|text| {
            text.split_once(": ").is_some_and(|(names, _)| {
                names.split(" and ").any(|one| one == name) || names == name
            })
        });
        assert!(named, "{name} is not named");
    }
}
