use super::{CredentialKind, Service, ServiceResult, probe, test_connection, unsettled};
use crate::refusal::RefusalKind;
use crate::request::ProjectId;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeHttpClient, ScriptedResponse, block_on};
use firecraft_ports::http::limits;
use firecraft_ports::{BoxFuture, HttpClient, HttpRequest, HttpResponse};
use firecraft_testkit::covers;

fn project() -> ProjectId {
    ProjectId::parse("demo-project").unwrap()
}

fn ok(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200).with_chunk(body.as_bytes().to_vec())
}

fn refused(status: u16, reason: &str, metadata: &str) -> ScriptedResponse {
    ScriptedResponse::new(status).with_chunk(
        format!(
            r#"{{"error":{{"code":{status},"status":"PERMISSION_DENIED","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"{reason}","domain":"googleapis.com","metadata":{metadata}}}]}}}}"#
        )
        .into_bytes(),
    )
}

fn not_found() -> ScriptedResponse {
    ScriptedResponse::new(404)
        .with_chunk(br#"{"error":{"code":404,"status":"NOT_FOUND"}}"#.to_vec())
}

#[test]
fn each_probe_sends_its_request_and_reads_nothing_of_a_success() {
    covers!("CON-002", "SEC-054");
    let cases = [
        (
            Service::Firestore,
            "firestore.googleapis.com",
            "/v1/projects/demo-project/databases",
            None,
        ),
        (
            Service::Authentication,
            "identitytoolkit.googleapis.com",
            "/v1/projects/demo-project/accounts:batchGet",
            Some("maxResults=1"),
        ),
        (
            Service::CloudStorage,
            "firebasestorage.googleapis.com",
            "/v1beta/projects/demo-project/buckets",
            None,
        ),
    ];
    for (service, host, path, query) in cases {
        let http = FakeHttpClient::default();
        http.respond(ok(r#"{"anything":[{"name":"demo-hidden"}]}"#));
        let result = block_on(probe(
            &http,
            service,
            &project(),
            CredentialKind::ServiceAccount,
        ))
        .unwrap();
        assert_eq!(result, ServiceResult::Reachable, "{service:?}");
        let sent = http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].url().host_str(), Some(host));
        assert_eq!(sent[0].url().path(), path);
        assert_eq!(sent[0].url().query(), query);
        assert!(sent[0].headers().is_empty(), "the client adds no header");
    }
}

#[test]
fn the_realtime_database_probe_reads_the_project_number_first() {
    covers!("CON-002");
    let http = FakeHttpClient::default();
    http.respond(ok(
        r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#,
    ));
    http.respond(ok(r#"{"instances":[]}"#));
    let result = block_on(probe(
        &http,
        Service::RealtimeDatabase,
        &project(),
        CredentialKind::ServiceAccount,
    ))
    .unwrap();
    assert_eq!(result, ServiceResult::Reachable);
    let paths: Vec<String> = http
        .sent()
        .iter()
        .map(|r| r.url().path().to_owned())
        .collect();
    assert_eq!(
        paths,
        [
            "/v1beta1/projects/demo-project",
            "/v1beta/projects/123456789012/locations/-/instances"
        ]
    );
}

#[test]
fn with_a_pasted_or_gcloud_token_the_realtime_database_data_is_not_known() {
    covers!("CON-029");
    for (credential, expected) in [
        (
            CredentialKind::PastedToken,
            ServiceResult::ListingWorksDataUnknown,
        ),
        (
            CredentialKind::Gcloud,
            ServiceResult::ListingWorksDataUnknown,
        ),
        (CredentialKind::ServiceAccount, ServiceResult::Reachable),
        (CredentialKind::GoogleSignIn, ServiceResult::Reachable),
    ] {
        let http = FakeHttpClient::default();
        http.respond(ok(
            r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#,
        ));
        http.respond(ok("{}"));
        let result = block_on(probe(
            &http,
            Service::RealtimeDatabase,
            &project(),
            credential,
        ))
        .unwrap();
        assert_eq!(result, expected, "{credential:?}");
        // Firestore is not affected by the kind of token.
        let http = FakeHttpClient::default();
        http.respond(ok("{}"));
        assert_eq!(
            block_on(probe(&http, Service::Firestore, &project(), credential)).unwrap(),
            ServiceResult::Reachable
        );
    }
    // A refused listing stays a refusal: never "unknown".
    let http = FakeHttpClient::default();
    http.respond(ok(
        r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#,
    ));
    http.respond(refused(
        403,
        "IAM_PERMISSION_DENIED",
        r#"{"permission":"firebasedatabase.instances.list"}"#,
    ));
    let result = block_on(probe(
        &http,
        Service::RealtimeDatabase,
        &project(),
        CredentialKind::PastedToken,
    ))
    .unwrap();
    assert!(super::is_refused_as(
        &result,
        RefusalKind::PermissionMissing
    ));
}

#[test]
fn a_missing_scope_and_a_missing_role_are_told_apart() {
    covers!("CON-002", "CON-103");
    let http = FakeHttpClient::default();
    http.respond(refused(
        403,
        "ACCESS_TOKEN_SCOPE_INSUFFICIENT",
        r#"{"service":"firestore.googleapis.com"}"#,
    ));
    http.respond(refused(
        403,
        "IAM_PERMISSION_DENIED",
        r#"{"permission":"datastore.databases.list"}"#,
    ));
    let first = block_on(probe(
        &http,
        Service::Firestore,
        &project(),
        CredentialKind::GoogleSignIn,
    ))
    .unwrap();
    let second = block_on(probe(
        &http,
        Service::Firestore,
        &project(),
        CredentialKind::GoogleSignIn,
    ))
    .unwrap();
    assert!(super::is_refused_as(&first, RefusalKind::ScopeInsufficient));
    assert!(super::is_refused_as(
        &second,
        RefusalKind::PermissionMissing
    ));
}

/// An `HttpClient` that answers by host, and fails the network for one host, so that each
/// service's result can be told apart from the others'.
struct ByHost {
    fail_host: &'static str,
    inner: FakeHttpClient,
}

impl HttpClient for ByHost {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        if request.url().host_str() == Some(self.fail_host) {
            return Box::pin(async {
                Err(Error::new(Category::Network, error_code!("test.offline")))
            });
        }
        let host = request.url().host_str().unwrap_or_default().to_owned();
        let answer = match host.as_str() {
            "firestore.googleapis.com" => ok("{}"),
            "identitytoolkit.googleapis.com" => refused(
                403,
                "SERVICE_DISABLED",
                r#"{"service":"identitytoolkit.googleapis.com"}"#,
            ),
            "firebase.googleapis.com" => {
                ok(r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#)
            }
            _ => ok("[]"),
        };
        self.inner.respond(answer);
        self.inner.send(request)
    }
}

#[test]
fn one_services_failure_never_changes_anothers_result() {
    covers!("CON-002");
    let http = ByHost {
        fail_host: "firebasestorage.googleapis.com",
        inner: FakeHttpClient::default(),
    };
    let test = block_on(test_connection(
        &http,
        &project(),
        CredentialKind::ServiceAccount,
    ))
    .unwrap();
    let services: Vec<Service> = test.results().iter().map(|(s, _)| *s).collect();
    assert_eq!(services, Service::ALL);
    assert_eq!(
        test.result(Service::Firestore),
        Some(&ServiceResult::Reachable)
    );
    assert!(super::is_refused_as(
        test.result(Service::Authentication).unwrap(),
        RefusalKind::ServiceDisabled
    ));
    let Some(ServiceResult::Failed(offline)) = test.result(Service::CloudStorage) else {
        panic!("{test:?}");
    };
    assert_eq!(offline.code().as_str(), "test.offline");
    // The instance listing answered `[]`, which is not what the API documents.
    let Some(ServiceResult::Failed(unexpected)) = test.result(Service::RealtimeDatabase) else {
        panic!("{test:?}");
    };
    assert_eq!(unexpected.code().as_str(), "clients.answer_unexpected");
    assert!(!test.project_unknown());
}

#[test]
fn an_answer_above_the_limit_fails_the_probe() {
    covers!("SEC-061", "CON-002");
    let http = FakeHttpClient::default();
    let mut body = b"{\"databases\":[] ".to_vec();
    body.resize(limits::PROBE_ANSWER + 1, b' ');
    body.push(b'}');
    http.respond(ScriptedResponse::new(200).with_chunk(body));
    let result = block_on(probe(
        &http,
        Service::Firestore,
        &project(),
        CredentialKind::Gcloud,
    ))
    .unwrap();
    let ServiceResult::Failed(error) = result else {
        panic!("{result:?}");
    };
    assert_eq!(error.code().as_str(), "http.body_too_large");
}

/// States the assumption of `unsettled::project_unknown`: a project Google does not know is
/// answered "not found" by every probe, the `projects.get` before the instance listing included,
/// and a permission refusal is never taken for it.
#[test]
fn assumes_a_project_google_does_not_know_is_not_found_by_every_api() {
    covers!("CON-002");
    let unknown = FakeHttpClient::default();
    for _ in 0..4 {
        unknown.respond(not_found());
    }
    let test = block_on(test_connection(
        &unknown,
        &project(),
        CredentialKind::Gcloud,
    ))
    .unwrap();
    assert!(unsettled::project_unknown(&test), "{test:?}");
    assert_eq!(
        unknown.sent().len(),
        4,
        "no instance listing without a number"
    );

    // One "not found" among refusals is a refusal, not an unknown project.
    let mixed = FakeHttpClient::default();
    mixed.respond(not_found());
    for _ in 0..3 {
        mixed.respond(refused(403, "IAM_PERMISSION_DENIED", "{}"));
    }
    let test = block_on(test_connection(&mixed, &project(), CredentialKind::Gcloud)).unwrap();
    assert!(!test.project_unknown(), "{test:?}");
}
