//! The Firestore client of `firecraft-clients` through the desktop HTTP adapter with its test
//! routing on, against this stand-in (QA-057): the database listing a real project gives, and the
//! refusals of every request that only a real project gives, read as the register records them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

use std::time::Duration;

use std::ops::ControlFlow;

use firecraft_clients::firestore::{
    Arrival, Attribute, CommitOutcome, DataAccess, DatabaseMode, Destination, FirestoreDatabase,
    FirestoreError, Precondition, Write, batch_get, commit, list_collection_ids, list_databases,
    list_with_missing, run_aggregation, run_query,
};
use firecraft_clients::{ProjectId, RefusalKind, Retrier, RetryAttempts, RetryWait};
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{
    Aggregation, AggregationFunction, Page, Query, Target, prepare_aggregation, prepare_page,
};
use firecraft_model::firestore::{CollectionPath, DocumentPath, Edition, Map};
use firecraft_platform_native::{NativeHttpClient, OsRandom, SystemClock};
use firecraft_ports::{Clock, EgressPolicy};

use super::{FirestoreAnswer, FirestoreApi, FirestoreRequest, recorded};
use crate::covers;
use crate::standins::{assert_only_allowed_hosts, citation_problem};

/// The knowledge register, which every recorded answer must cite.
const REGISTER: &str = include_str!("../../../../../docs/research/knowledge-register.md");

fn never_cancelled() -> bool {
    false
}

fn no_progress(_: &RetryWait) {}

fn project() -> ProjectId {
    ProjectId::parse("demo-project").unwrap()
}

fn database() -> FirestoreDatabase {
    FirestoreDatabase::new(&project(), "(default)", Destination::Google).unwrap()
}

/// The desktop adapter routed to the stand-in, with its clock and random source.
struct Rig {
    standin: FirestoreApi,
    adapter: NativeHttpClient,
    record: firecraft_ports::routing::EgressRecord,
    clock: SystemClock,
    random: OsRandom,
}

impl Rig {
    fn start() -> Self {
        let standin = FirestoreApi::start().unwrap();
        let (adapter, record) =
            NativeHttpClient::routed(EgressPolicy::fixed(), standin.routing().unwrap()).unwrap();
        Self {
            standin,
            adapter,
            record,
            clock: SystemClock::new(),
            random: OsRandom,
        }
    }

    /// One attempt only: a refusal is read as it came, with no wait before another.
    fn retrier(&self) -> Retrier<'_> {
        Retrier {
            http: &self.adapter,
            clock: &self.clock,
            random: &self.random,
            attempts: RetryAttempts::new(1).unwrap(),
            cancellation: &never_cancelled,
            progress: &no_progress,
        }
    }

    /// Sends `request` through its client, and gives the error it ended with.
    async fn refused(&self, request: FirestoreRequest) -> FirestoreError {
        let runner = self.retrier();
        let database = database();
        let path = DocumentPath::from_text("users/a").unwrap();
        match request {
            FirestoreRequest::Databases => {
                list_databases(&runner, &project(), &Destination::Google)
                    .await
                    .unwrap_err()
            }
            FirestoreRequest::CollectionIds => list_collection_ids(
                &runner,
                &database,
                Some(&path),
                std::num::NonZeroU32::MIN,
                None,
            )
            .await
            .unwrap_err(),
            FirestoreRequest::List => list_with_missing(
                &runner,
                &database,
                &CollectionPath::from_text("users").unwrap(),
                std::num::NonZeroU32::MIN,
                None,
            )
            .await
            .unwrap_err(),
            FirestoreRequest::BatchGet => batch_get(&runner, &database, &[path], None)
                .await
                .unwrap_err(),
            FirestoreRequest::Commit => {
                let writes = [Write::Update {
                    path,
                    fields: Map::new(),
                    mask: None,
                    precondition: Precondition::Missing,
                }];
                let start_by = self
                    .clock
                    .monotonic()
                    .saturating_add(Duration::from_secs(30));
                match commit(&runner, &database, &writes, start_by).await {
                    CommitOutcome::NotApplied(error, counts) => {
                        assert_eq!(counts.failed, 1);
                        assert_eq!(counts.writes + counts.unknown, 0);
                        error
                    }
                    other => panic!("a refused commit was {other:?}"),
                }
            }
            FirestoreRequest::RunQuery => {
                run_query(&runner, &database, &page_request(), None, |_| {
                    ControlFlow::Continue(())
                })
                .await
                .unwrap_err()
                .error
            }
            FirestoreRequest::RunAggregationQuery => {
                run_aggregation(&runner, &database, &count_request(), None)
                    .await
                    .unwrap_err()
            }
        }
    }
}

fn users() -> Query {
    Query::new(Target::collection("users").unwrap())
}

/// The first page of `users`, as the engine prepares it.
fn page_request() -> firecraft_model::firestore::query::wire::RunQueryRequest {
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    prepare_page(
        &users(),
        &this,
        &Page {
            page_size: 50,
            loaded: 0,
            after: None,
        },
    )
    .unwrap()
    .unwrap()
    .request
}

/// A count of `users`, as the engine prepares it.
fn count_request() -> firecraft_model::firestore::query::wire::RunAggregationQueryRequest {
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    let mut query = users();
    query.aggregations = vec![Aggregation {
        alias: None,
        function: AggregationFunction::Count { up_to: None },
    }];
    prepare_aggregation(&query, &this).unwrap()
}

#[tokio::test]
async fn a_query_that_needs_a_missing_index_is_refused_with_the_servers_message() {
    covers!(C: "FS-051", "QA-057");
    let rig = Rig::start();
    rig.standin.answer(FirestoreAnswer::IndexMissing);
    for request in [
        FirestoreRequest::RunQuery,
        FirestoreRequest::RunAggregationQuery,
    ] {
        let error = rig.refused(request).await;
        let refusal = error.refusal().unwrap();
        assert_eq!(
            refusal.kind(),
            RefusalKind::PreconditionNotMet,
            "{request:?}"
        );
        // Not a data conflict: a request that cannot be served as it stands (ARC-050).
        assert_eq!(
            error.error().category(),
            firecraft_model::Category::Unsupported
        );
        assert_eq!(error.error().code().as_str(), "google.precondition_not_met");
        // The server's words, with the link to create the index, kept as outside text only.
        let message = refusal.message().unwrap().as_received();
        assert!(
            message.starts_with("The query requires an index."),
            "{message}"
        );
        assert!(message.contains("https://console.firebase.google.com/"));
        assert!(!format!("{:?}", error.error()).contains("index"));
    }
}

#[tokio::test]
async fn a_stream_that_ends_with_an_error_keeps_the_documents_before_it() {
    covers!(C: "FS-052", "QA-057");
    let rig = Rig::start();
    rig.standin.answer(FirestoreAnswer::StreamError);
    let mut seen = Vec::new();
    let failure = run_query(
        &rig.retrier(),
        &database(),
        &page_request(),
        None,
        |arrival| {
            let Arrival::Document(document) = arrival else {
                panic!("every document of the answer can be read");
            };
            seen.push(document.path.format());
            ControlFlow::Continue(())
        },
    )
    .await
    .unwrap_err();
    assert_eq!(seen, ["users/u0", "users/u1"]);
    assert_eq!(failure.page.received, 2);
    assert_eq!(failure.page.counts.reads, 2);
    assert!(matches!(failure.error, FirestoreError::StreamEnded(_)));
    assert_eq!(
        failure.error.refusal().unwrap().kind(),
        RefusalKind::ServerFailed
    );
    assert_eq!(rig.standin.received().len(), 1);
}

#[tokio::test]
async fn an_aggregation_not_finished_in_its_sixty_seconds_is_shown_as_failed() {
    covers!(C: "FS-010", "QA-057");
    let rig = Rig::start();
    rig.standin.answer(FirestoreAnswer::DeadlineExceeded);
    let error = rig.refused(FirestoreRequest::RunAggregationQuery).await;
    assert_eq!(error.refusal().unwrap().kind(), RefusalKind::ServerFailed);
    assert_eq!(error.refusal().unwrap().status(), 504);
    assert_eq!(error.error().code().as_str(), "google.unavailable");
}

#[tokio::test]
async fn the_database_listing_of_a_real_project_is_read_with_every_attribute() {
    covers!(C: "FS-001", "QA-057");
    let rig = Rig::start();
    let listing = list_databases(&rig.retrier(), &project(), &Destination::Google)
        .await
        .unwrap();
    let names: Vec<&str> = listing
        .databases
        .iter()
        .map(|listed| listed.name.database())
        .collect();
    assert_eq!(names, ["(default)", "legacy", "enterprise-db"]);
    let [standard, legacy, enterprise] = listing.databases.as_slice() else {
        panic!("{listing:?}")
    };
    assert_eq!(standard.edition, Attribute::Known(Edition::Standard));
    assert_eq!(
        standard.mode,
        Attribute::Known(DatabaseMode::FirestoreNative)
    );
    assert_eq!(
        standard.firestore_access,
        Attribute::Known(DataAccess::Enabled)
    );
    assert_eq!(
        standard.location.as_ref().map(|text| text.as_received()),
        Some("nam5")
    );
    assert_eq!(legacy.mode, Attribute::Known(DatabaseMode::DatastoreMode));
    assert_eq!(legacy.firestore_access, Attribute::Absent);
    assert_eq!(enterprise.edition, Attribute::Known(Edition::Enterprise));
    assert_eq!(
        enterprise.firestore_access,
        Attribute::Known(DataAccess::Disabled)
    );
    // The listing is not a read of documents.
    assert_eq!(listing.counts.reads, 0);
    let received = rig.standin.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].method, "GET");
    assert_eq!(received[0].target, "/v1/projects/demo-project/databases");
    assert_only_allowed_hosts(&EgressPolicy::fixed(), &rig.record.entries());
}

#[tokio::test]
async fn every_request_refused_for_a_permission_names_the_permission_it_needs() {
    covers!(C: "FS-004", "ARC-051", "QA-057");
    let rig = Rig::start();
    rig.standin.answer(FirestoreAnswer::PermissionDenied);
    for request in FirestoreRequest::ALL {
        let error = rig.refused(request).await;
        let refusal = error
            .refusal()
            .unwrap_or_else(|| panic!("{request:?}: {error:?}"));
        assert_eq!(
            refusal.kind(),
            RefusalKind::PermissionMissing,
            "{request:?}"
        );
        assert_eq!(refusal.status(), 403);
        assert_eq!(
            refusal.permission().map(|text| text.as_received()),
            Some(request.permission()),
            "{request:?}"
        );
        assert_eq!(error.error().code().as_str(), "google.permission_denied");
    }
    assert_eq!(rig.standin.received().len(), FirestoreRequest::ALL.len());
}

#[tokio::test]
async fn every_request_reads_a_disabled_api_with_its_link_and_a_quota_refusal() {
    covers!(C: "ARC-051", "QA-057");
    let rig = Rig::start();
    rig.standin.answer(FirestoreAnswer::ServiceDisabled);
    for request in FirestoreRequest::ALL {
        let error = rig.refused(request).await;
        let refusal = error.refusal().unwrap();
        assert_eq!(refusal.kind(), RefusalKind::ServiceDisabled, "{request:?}");
        assert_eq!(
            refusal.service().map(|text| text.as_received()),
            Some(super::HOST)
        );
        assert!(refusal.enable_link().is_some(), "{request:?}");
    }
    rig.standin.answer(FirestoreAnswer::Quota);
    for request in FirestoreRequest::ALL {
        let error = rig.refused(request).await;
        assert_eq!(
            error.refusal().unwrap().kind(),
            RefusalKind::RateLimited,
            "{request:?}"
        );
        assert_eq!(error.error().category(), firecraft_model::Category::Quota);
    }
}

#[test]
fn every_recorded_answer_cites_an_entry_of_the_register() {
    covers!("QA-057");
    let all = recorded::all();
    assert!(all.len() > FirestoreRequest::ALL.len());
    for answer in all {
        assert_eq!(
            citation_problem(REGISTER, answer.source, false),
            None,
            "{answer:?}"
        );
    }
}
