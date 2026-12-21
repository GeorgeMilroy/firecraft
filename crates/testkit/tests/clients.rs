//! The clients of `firecraft-clients` (the project listing, `projects.get` and the probes of the
//! connection test) through the desktop HTTP adapter with its test routing on, against the API
//! stand-in on loopback (QA-057): the requests name the real Google hosts, pass the egress policy
//! and their destination class, and reach the stand-in.
//!
//! Between the clients and the adapter sits an `HttpClient` made here that adds a made-up token
//! the way the engine's will (`firecraft_auth::driver`), and notes the header names of every
//! request as the clients built it, before it adds its own: that shows that the clients add no
//! credential and no `x-goog-user-project` of their own. The egress record shows which hosts were
//! reached and which names were sent (QA-046, SEC-090).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use firecraft_clients::refusal::RefusalKind;
use firecraft_clients::remedy::Remedy;
use firecraft_clients::{
    ClientError, CredentialKind, MAX_PAGES, Principal, ProjectId, ProjectState, Request, Service,
    ServiceResult, command, list_projects, list_projects_page, project_number, remedy,
    test_connection,
};
use firecraft_model::{Category, Error, SecretBytes};
use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::routing::EgressRecord;
use firecraft_ports::{
    BoxFuture, EgressPolicy, HttpClient, HttpRequest, HttpResponse, ResourceScope,
};
use firecraft_testkit::covers;
use firecraft_testkit::standins::apis::{GoogleApis, Probe, ProbeAnswer};
use firecraft_testkit::standins::{assert_only_allowed_hosts, assert_only_allowed_names};

/// The engine's `HttpClient`, as far as these tests need it: it adds a made-up token to every
/// request, and notes what the clients had put on the request before it did.
struct WithMadeUpToken {
    adapter: NativeHttpClient,
    /// The header names of each request as the clients built it.
    built_with: Mutex<Vec<Vec<String>>>,
    /// The connection's scope, attached with the token the way the engine's driver does.
    scope: Option<Arc<ResourceScope>>,
}

impl HttpClient for WithMadeUpToken {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        self.built_with.lock().unwrap().push(
            request
                .headers()
                .iter()
                .map(|header| header.name().to_owned())
                .collect(),
        );
        let request = match &self.scope {
            Some(scope) => request.with_scope(Arc::clone(scope)),
            None => request,
        };
        let request = request
            .with_secret_header(
                "authorization",
                SecretBytes::new(b"Bearer made-up".to_vec()),
            )
            .unwrap();
        self.adapter.send(request)
    }
}

impl WithMadeUpToken {
    /// Every request the clients built carried no header at all: no credential, no quota project.
    fn assert_clients_added_no_header(&self) {
        let built = self.built_with.lock().unwrap();
        assert!(!built.is_empty());
        assert!(
            built.iter().all(Vec::is_empty),
            "a client added a header: {built:?}"
        );
    }
}

fn routed(standin: &GoogleApis) -> (WithMadeUpToken, EgressRecord) {
    let (adapter, record) =
        NativeHttpClient::routed(EgressPolicy::fixed(), standin.routing().unwrap()).unwrap();
    (
        WithMadeUpToken {
            adapter,
            built_with: Mutex::default(),
            // As the engine's connection test does: the number is learned from `projects.get`.
            scope: Some(Arc::new(
                ResourceScope::project("demo-project").learning_number(),
            )),
        },
        record,
    )
}

fn project() -> ProjectId {
    ProjectId::parse("demo-project").unwrap()
}

/// The hosts of the record, each once.
fn hosts(record: &EgressRecord) -> BTreeSet<String> {
    record.entries().into_iter().map(|e| e.host).collect()
}

#[tokio::test]
async fn the_listing_follows_every_page_and_reads_the_id_the_name_and_the_state() {
    covers!(C: "CON-024", "CON-110", "SEC-054", "QA-046");
    let standin = GoogleApis::start().unwrap();
    standin.answer(Probe::ProjectList, ProbeAnswer::Paged);
    let (http, record) = routed(&standin);
    let listing = list_projects(&http, &|| false).await.unwrap();
    assert!(listing.complete);
    assert_eq!(listing.pages, 3);
    let read: Vec<(&str, Option<&str>, ProjectState)> = listing
        .projects
        .iter()
        .map(|p| {
            (
                p.project_id.as_received(),
                p.display_name.as_ref().map(|n| n.as_received()),
                p.state,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            ("demo-project", Some("Demo project"), ProjectState::Active),
            (
                "demo-second",
                Some("Second \u{202e} demo"),
                ProjectState::Active
            ),
            ("demo-deleted", Some("Deleted demo"), ProjectState::Deleted),
            ("demo-last", None, ProjectState::Unspecified),
        ]
    );
    // The page token went back in the query, encoded; the server keeps only its length.
    let targets: Vec<String> = standin.received().into_iter().map(|r| r.target).collect();
    assert_eq!(
        targets,
        [
            "/v1beta1/projects",
            "/v1beta1/projects?pageToken=<6 bytes>",
            "/v1beta1/projects?pageToken=<10 bytes>",
        ]
    );
    http.assert_clients_added_no_header();
    let entries = record.entries();
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|e| e.host == "firebase.googleapis.com"));
    assert_eq!(entries[1].query, ["pageToken"]);
    assert_eq!(entries[1].headers, ["authorization"]);
    assert_only_allowed_hosts(&EgressPolicy::fixed(), &entries);
    assert_only_allowed_names(&entries);
}

#[tokio::test]
async fn a_listing_that_never_ends_stops_after_a_hundred_pages() {
    covers!(C: "CON-024");
    let standin = GoogleApis::start().unwrap();
    standin.answer(Probe::ProjectList, ProbeAnswer::Endless);
    let (http, record) = routed(&standin);
    let listing = list_projects(&http, &|| false).await.unwrap();
    assert!(!listing.complete, "the listing says it is incomplete");
    assert_eq!(listing.pages, MAX_PAGES);
    assert_eq!(listing.projects.len(), 100);
    assert_eq!(record.entries().len(), 100);
}

#[tokio::test]
async fn the_listing_can_be_cancelled_between_pages() {
    covers!(C: "ARC-037");
    let standin = GoogleApis::start().unwrap();
    standin.answer(Probe::ProjectList, ProbeAnswer::Paged);
    let (http, record) = routed(&standin);
    let asked = AtomicUsize::new(0);
    let cancelled = || asked.fetch_add(1, Ordering::SeqCst) >= 1;
    let error = list_projects(&http, &cancelled).await.unwrap_err();
    assert_eq!(error.error().category(), Category::Cancelled);
    assert_eq!(
        record.entries().len(),
        1,
        "no request after the cancellation"
    );
}

#[tokio::test]
async fn a_refused_listing_names_the_api_and_the_project_of_the_answer() {
    covers!(C: "CON-024", "ARC-051");
    let standin = GoogleApis::start().unwrap();
    let (http, _) = routed(&standin);
    for (answer, kind) in [
        (ProbeAnswer::ServiceDisabled, RefusalKind::ServiceDisabled),
        (
            ProbeAnswer::UserProjectDenied,
            RefusalKind::UserProjectDenied,
        ),
        (
            ProbeAnswer::ScopeInsufficient,
            RefusalKind::ScopeInsufficient,
        ),
    ] {
        standin.answer(Probe::ProjectList, answer);
        let error = list_projects_page(&http, None).await.unwrap_err();
        let ClientError::Refused(refusal) = &error else {
            panic!("{error:?}");
        };
        assert_eq!(refusal.kind(), kind, "{answer:?}");
        assert_eq!(refusal.request(), Request::ProjectList);
        assert_eq!(
            refusal.service().map(|s| s.as_received()),
            Some("firebase.googleapis.com")
        );
        if answer != ProbeAnswer::ScopeInsufficient {
            assert_eq!(
                refusal.project().map(|p| p.as_received()),
                Some("projects/demo-project")
            );
        }
    }
}

#[tokio::test]
async fn the_project_number_is_read_through_the_adapter() {
    covers!(C: "CON-002");
    let standin = GoogleApis::start().unwrap();
    let (http, _) = routed(&standin);
    let number = project_number(&http, &project()).await.unwrap();
    assert_eq!(number.as_str(), "123456789012");
    assert_eq!(
        standin.received()[0].path(),
        "/v1beta1/projects/demo-project"
    );
}

/// The project number is read with the connection's scope on the request, and the adapter
/// admits it for the connection's own project only: a scope of another project is refused at
/// the adapter and nothing reaches the stand-in (CON-040).
#[tokio::test]
async fn the_project_number_is_read_within_the_connections_scope() {
    covers!(C: "CON-040");
    let standin = GoogleApis::start().unwrap();
    let (mut http, _) = routed(&standin);
    http.scope = Some(Arc::new(ResourceScope::project("other-project")));
    let refused = project_number(&http, &project()).await.unwrap_err();
    assert_eq!(
        refused.error().code().as_str(),
        "http.project_outside_scope"
    );
    assert!(standin.received().is_empty(), "nothing left");

    http.scope = Some(Arc::new(ResourceScope::project("demo-project")));
    let number = project_number(&http, &project()).await.unwrap();
    assert_eq!(number.as_str(), "123456789012");
    assert_eq!(standin.received().len(), 1);
}

#[tokio::test]
async fn every_probe_is_reachable_and_sends_only_what_it_needs() {
    covers!(C: "CON-002", "CON-029", "SEC-054", "QA-046");
    for (credential, realtime) in [
        (CredentialKind::ServiceAccount, ServiceResult::Reachable),
        (CredentialKind::GoogleSignIn, ServiceResult::Reachable),
        (
            CredentialKind::Gcloud,
            ServiceResult::ListingWorksDataUnknown,
        ),
        (
            CredentialKind::PastedToken,
            ServiceResult::ListingWorksDataUnknown,
        ),
    ] {
        let standin = GoogleApis::start().unwrap();
        let (http, record) = routed(&standin);
        let test = test_connection(&http, &project(), credential).await;
        for service in [
            Service::Firestore,
            Service::Authentication,
            Service::CloudStorage,
        ] {
            assert_eq!(test.result(service), Some(&ServiceResult::Reachable));
        }
        assert_eq!(test.result(Service::RealtimeDatabase), Some(&realtime));
        http.assert_clients_added_no_header();
        assert_eq!(
            hosts(&record),
            BTreeSet::from(
                [
                    "firestore.googleapis.com",
                    "identitytoolkit.googleapis.com",
                    "firebasestorage.googleapis.com",
                    "firebase.googleapis.com",
                    "firebasedatabase.googleapis.com",
                ]
                .map(String::from)
            )
        );
        let entries = record.entries();
        assert_eq!(entries.len(), 5);
        assert_only_allowed_hosts(&EgressPolicy::fixed(), &entries);
        assert_only_allowed_names(&entries);
        let mut paths: Vec<String> = standin.received().into_iter().map(|r| r.target).collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                "/v1/projects/demo-project/accounts:batchGet?maxResults=<1 bytes>",
                "/v1/projects/demo-project/databases",
                "/v1beta/projects/123456789012/locations/-/instances",
                "/v1beta/projects/demo-project/buckets",
                "/v1beta1/projects/demo-project",
            ]
        );
    }
}

/// Each recorded refusal, given to one probe at a time, gives that probe its kind and remedy, and
/// leaves the other probes reachable (CON-002, CON-103).
#[tokio::test]
async fn each_refusal_reaches_its_probe_alone_with_its_remedy() {
    covers!(C: "CON-002", "ARC-051", "CON-023");
    let principal = Principal::parse("someone@example.com").unwrap();
    let probes = [
        (Probe::FirestoreDatabases, Service::Firestore),
        (Probe::AuthUsers, Service::Authentication),
        (Probe::LinkedBuckets, Service::CloudStorage),
        (Probe::DatabaseInstances, Service::RealtimeDatabase),
    ];
    for (probe, service) in probes {
        for (answer, kind) in [
            (
                ProbeAnswer::PermissionDenied,
                RefusalKind::PermissionMissing,
            ),
            (ProbeAnswer::ServiceDisabled, RefusalKind::ServiceDisabled),
            (
                ProbeAnswer::ScopeInsufficient,
                RefusalKind::ScopeInsufficient,
            ),
            (
                ProbeAnswer::UserProjectDenied,
                RefusalKind::UserProjectDenied,
            ),
            (
                ProbeAnswer::StorageForbidden,
                RefusalKind::PermissionMissing,
            ),
            (ProbeAnswer::Unauthenticated, RefusalKind::Unauthenticated),
            (ProbeAnswer::Quota, RefusalKind::RateLimited),
        ] {
            let standin = GoogleApis::start().unwrap();
            standin.answer(probe, answer);
            let (http, _) = routed(&standin);
            let test = test_connection(&http, &project(), CredentialKind::ServiceAccount).await;
            let Some(ServiceResult::Refused(refusal)) = test.result(service) else {
                panic!("{probe:?} {answer:?}: {test:?}");
            };
            assert_eq!(refusal.kind(), kind, "{probe:?} {answer:?}");
            let next = remedy(refusal);
            let pasted = command(&next, &project(), &principal);
            match kind {
                RefusalKind::PermissionMissing => {
                    let Remedy::GrantRole { role } = next else {
                        panic!("{probe:?} {answer:?}: {next:?}");
                    };
                    assert!(
                        pasted
                            .unwrap()
                            .ends_with(&format!("--role={} --condition=None", role.as_str()))
                    );
                }
                RefusalKind::ServiceDisabled => {
                    assert_eq!(
                        pasted.unwrap(),
                        format!(
                            "gcloud services enable {} --project=demo-project",
                            probe.host()
                        )
                    );
                }
                RefusalKind::UserProjectDenied => {
                    assert_eq!(next, Remedy::GrantServiceUsageConsumer);
                    assert!(
                        pasted
                            .unwrap()
                            .contains("serviceusage.serviceUsageConsumer")
                    );
                }
                RefusalKind::ScopeInsufficient => assert_eq!(next, Remedy::GrantScope),
                _ => assert_eq!(next, Remedy::Nothing),
            }
            for (_, other) in probes.iter().filter(|(_, other)| *other != service) {
                assert_eq!(
                    test.result(*other),
                    Some(&ServiceResult::Reachable),
                    "{probe:?} {answer:?} changed {other:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn a_project_google_does_not_know_is_its_own_outcome() {
    covers!(C: "CON-102", "CON-002");
    let standin = GoogleApis::start().unwrap();
    for probe in Probe::ALL {
        standin.answer(probe, ProbeAnswer::NotFound);
    }
    let (http, _) = routed(&standin);
    let test = test_connection(&http, &project(), CredentialKind::Gcloud).await;
    assert!(test.project_unknown(), "{test:?}");
    // A missing permission is not an unknown project.
    let standin = GoogleApis::start().unwrap();
    for probe in Probe::ALL {
        standin.answer(probe, ProbeAnswer::PermissionDenied);
    }
    let (http, _) = routed(&standin);
    let test = test_connection(&http, &project(), CredentialKind::Gcloud).await;
    assert!(!test.project_unknown(), "{test:?}");
}

#[tokio::test]
async fn an_answer_above_the_limit_fails_its_probe_alone() {
    covers!(C: "SEC-061", "CON-002");
    let standin = GoogleApis::start().unwrap();
    standin.answer(Probe::FirestoreDatabases, ProbeAnswer::TooLarge);
    standin.answer(Probe::ProjectList, ProbeAnswer::TooLarge);
    let (http, _) = routed(&standin);
    let test = test_connection(&http, &project(), CredentialKind::ServiceAccount).await;
    let Some(ServiceResult::Failed(error)) = test.result(Service::Firestore) else {
        panic!("{test:?}");
    };
    assert_eq!(error.code().as_str(), "http.body_too_large");
    assert_eq!(
        test.result(Service::Authentication),
        Some(&ServiceResult::Reachable)
    );
    let page = list_projects_page(&http, None).await.unwrap_err();
    assert_eq!(page.error().code().as_str(), "http.body_too_large");
}
