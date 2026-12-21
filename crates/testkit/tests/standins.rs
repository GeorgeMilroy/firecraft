//! The stand-ins of QA-057, each driven through the desktop HTTP adapter with its test routing on,
//! as the token source, the connection test and the CLI will drive them: the request names the
//! real Google host, passes the egress policy and its destination class, and reaches the stand-in
//! on loopback.
//!
//! The error answers are also the table of ARC-051: each recorded answer, read as the adapter
//! returns it, maps to the category its documented status and reason give.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use firecraft_model::{Category, Level, UtcTime};
use firecraft_platform_native::NativeHttpClient;
use firecraft_ports::fakes::{FakeClock, FakeLogSink};
use firecraft_ports::http::limits;
use firecraft_ports::{
    DestinationClass, EgressPolicy, HttpClient, HttpRequest, HttpResponse, Logger, Method,
    ResourceScope, Url, map_error_answer,
};
use firecraft_testkit::standins::apis::{GoogleApis, Probe, ProbeAnswer};
use firecraft_testkit::standins::gcloud::{self, FakeGcloud};
use firecraft_testkit::standins::oauth::{
    self, AUDIENCE, GRANT_TYPE, InvalidGrant, OAuth, TokenAnswer, TokenInfoAnswer,
};
use firecraft_testkit::standins::server::Answer;
use firecraft_testkit::standins::{
    EgressEntry, ProxyRecorder, assert_only_allowed_hosts, assert_only_allowed_names,
    citation_problem,
};
use firecraft_testkit::{TempDir, covers};
use rcgen::{KeyPair, PKCS_RSA_SHA256, SigningKey as _};
use serde_json::{Value, json};

/// The knowledge register, which every recorded answer must cite.
const REGISTER: &str = include_str!("../../../docs/research/knowledge-register.md");

const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
const ACCOUNT: &str = "deploy@demo-project.iam.gserviceaccount.com";

fn client_for(standin_routes: firecraft_ports::routing::RoutingTable) -> NativeHttpClient {
    let (client, _) = NativeHttpClient::routed(EgressPolicy::fixed(), standin_routes).unwrap();
    client
}

/// A JWT bearer assertion signed with `key`, with `claims` over the ones of KC-001.
fn assertion(key: &KeyPair, claims: &Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
    let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
    let signed = format!("{header}.{claims}");
    let signature = URL_SAFE_NO_PAD.encode(key.sign(signed.as_bytes()).unwrap());
    format!("{signed}.{signature}")
}

fn claims() -> Value {
    json!({
        "iss": ACCOUNT,
        "scope": SCOPE,
        "aud": AUDIENCE,
        "iat": 1_798_000_000_i64,
        "exp": 1_798_003_600_i64,
    })
}

fn token_request(jwt: &str) -> HttpRequest {
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Post,
        Url::parse("https://oauth2.googleapis.com/token").unwrap(),
    )
    .unwrap()
    .with_header("content-type", "application/x-www-form-urlencoded")
    .unwrap()
    .with_body(format!("grant_type={GRANT_TYPE}&assertion={jwt}").into_bytes())
}

fn token_info_request(with_header: bool) -> HttpRequest {
    let request = HttpRequest::new(
        DestinationClass::RealProject,
        Method::Post,
        Url::parse("https://oauth2.googleapis.com/tokeninfo").unwrap(),
    )
    .unwrap();
    if with_header {
        request
            .with_header("authorization", "Bearer standin-access-0")
            .unwrap()
    } else {
        request
    }
}

fn probe_request(probe: Probe) -> HttpRequest {
    let url = format!("https://{}{}", probe.host(), probe.path("demo-project"));
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse(&url).unwrap(),
    )
    .unwrap()
    .with_header("authorization", "Bearer standin-access-0")
    .unwrap()
    .with_scope(Arc::new(ResourceScope::project("demo-project")))
}

async fn json_of(response: HttpResponse, limit: usize) -> Value {
    serde_json::from_slice(&response.read_to_end(limit).await.unwrap()).unwrap()
}

/// The error a caller maps from an error answer (ARC-051).
async fn mapped(response: HttpResponse) -> firecraft_ports::ApiError {
    let status = response.status;
    let body = response.read_to_end(limits::PROBE_ANSWER).await.unwrap();
    map_error_answer(status, &body)
}

#[tokio::test]
async fn the_token_endpoint_answers_a_signed_assertion_and_keeps_its_claims() {
    covers!("QA-057");
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    let standin = OAuth::start().unwrap();
    standin.verify_with(key.public_key_raw());
    let client = client_for(standin.routing().unwrap());
    let response = client
        .send(token_request(&assertion(&key, &claims())))
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    let body = json_of(response, limits::TOKEN_ANSWER).await;
    assert!(
        body["access_token"]
            .as_str()
            .unwrap()
            .starts_with("standin-access-")
    );
    assert_eq!(body["expires_in"], 3599);
    let kept = standin.assertions();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].header["alg"], "RS256");
    assert_eq!(kept[0].header["typ"], "JWT");
    assert_eq!(kept[0].claim("iss"), Some(ACCOUNT));
    assert_eq!(kept[0].claim("aud"), Some(AUDIENCE));
    assert_eq!(kept[0].claim("scope"), Some(SCOPE));
    // The stand-in keeps the request without its body, so the assertion is not in it.
    let received = standin.received();
    assert_eq!(received[0].path(), "/token");
    assert!(received[0].body_len > 0);
    assert!(!format!("{received:?}").contains("eyJ"));
}

#[tokio::test]
async fn the_token_endpoint_refuses_as_google_does() {
    covers!("QA-057", "ARC-051");
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    let other = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    let standin = OAuth::start().unwrap();
    standin.verify_with(key.public_key_raw());
    let client = client_for(standin.routing().unwrap());

    // Each refusal, with what the request did wrong and the code it maps to.
    let mut late = claims();
    late["exp"] = json!(1_798_007_201_i64);
    let mut no_scope = claims();
    no_scope["scope"] = json!("");
    let mut no_account = claims();
    no_account["iss"] = json!("");
    let cases = [
        (
            assertion(&other, &claims()),
            "oauth.invalid_grant",
            "Invalid JWT Signature.",
        ),
        (
            assertion(&key, &late),
            "oauth.invalid_grant",
            "Check your 'iat' and 'exp'",
        ),
        (
            assertion(&key, &no_account),
            "oauth.invalid_grant",
            "Invalid email",
        ),
        (
            String::from("not-a-jwt"),
            "oauth.invalid_grant",
            "Invalid JWT Signature.",
        ),
        (
            assertion(&key, &no_scope),
            "oauth.invalid_scope",
            "Invalid OAuth scope",
        ),
    ];
    for (jwt, code, description) in cases {
        let response = client.send(token_request(&jwt)).await.unwrap();
        assert_eq!(response.status, 400);
        let body = response.read_to_end(limits::TOKEN_ANSWER).await.unwrap();
        let text = String::from_utf8(body.clone()).unwrap();
        assert!(text.contains(description), "{code}: {text}");
        let error = map_error_answer(400, &body).error;
        assert_eq!(error.code().as_str(), code);
    }

    // The answers a test chooses for a well-formed request.
    let chosen = [
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Time),
            400,
            Category::Auth,
        ),
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Signature),
            400,
            Category::Auth,
        ),
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Account),
            400,
            Category::Auth,
        ),
        (TokenAnswer::DisabledClient, 400, Category::Auth),
        (TokenAnswer::InvalidScope, 400, Category::Internal),
        (TokenAnswer::ServerError, 503, Category::Network),
    ];
    for (answer, status, category) in chosen {
        standin.answer_tokens_with(answer.clone());
        let response = client
            .send(token_request(&assertion(&key, &claims())))
            .await
            .unwrap();
        assert_eq!(response.status, status, "{answer:?}");
        let error = mapped(response).await.error;
        assert_eq!(error.category(), category, "{answer:?}");
    }
}

#[tokio::test]
async fn a_slow_or_oversized_token_answer_is_played_as_chosen() {
    covers!("QA-057", "SEC-061");
    let key = KeyPair::generate_for(&PKCS_RSA_SHA256).unwrap();
    let standin = OAuth::start().unwrap();
    let client = client_for(standin.routing().unwrap());

    let delay = Duration::from_millis(300);
    standin.answer_tokens_with(TokenAnswer::Slow(delay));
    let started = Instant::now();
    let response = client
        .send(token_request(&assertion(&key, &claims())))
        .await
        .unwrap();
    assert_eq!(response.status, 200);
    assert!(started.elapsed() >= delay);

    // One byte over SEC-061's limit for a token answer: the read with that limit fails.
    standin.answer_tokens_with(TokenAnswer::Oversized);
    let response = client
        .send(token_request(&assertion(&key, &claims())))
        .await
        .unwrap();
    assert_eq!(
        response.content_length(),
        Some(u64::try_from(limits::TOKEN_ANSWER.saturating_add(1)).unwrap())
    );
    let error = response
        .read_to_end(limits::TOKEN_ANSWER)
        .await
        .unwrap_err();
    assert_eq!(error.code().as_str(), "http.body_too_large");
}

#[tokio::test]
async fn the_server_time_is_sent_when_a_test_chooses_one() {
    covers!("QA-057");
    let standin = OAuth::start().unwrap();
    let client = client_for(standin.routing().unwrap());
    let date = "Sun, 20 Dec 2026 10:00:00 GMT";
    standin.send_date(date);
    let response = client.send(token_info_request(true)).await.unwrap();
    assert_eq!(response.header("date"), Some(date.as_bytes()));
}

#[tokio::test]
async fn token_information_names_the_account_of_the_token_in_its_header() {
    covers!("QA-057");
    let standin = OAuth::start().unwrap();
    let client = client_for(standin.routing().unwrap());

    let body = json_of(
        client.send(token_info_request(true)).await.unwrap(),
        limits::TOKEN_ANSWER,
    )
    .await;
    assert_eq!(body["email"], "user@example.com");

    standin.answer_token_info_with(TokenInfoAnswer::Account {
        email: String::from("other@example.com"),
        expires_in: 10,
    });
    let body = json_of(
        client.send(token_info_request(true)).await.unwrap(),
        limits::TOKEN_ANSWER,
    )
    .await;
    assert_eq!(body["email"], "other@example.com");
    assert_eq!(body["expires_in"], 10);

    standin.answer_token_info_with(TokenInfoAnswer::NoEmail { expires_in: 10 });
    let body = json_of(
        client.send(token_info_request(true)).await.unwrap(),
        limits::TOKEN_ANSWER,
    )
    .await;
    assert!(body.get("email").is_none());

    standin.answer_token_info_with(TokenInfoAnswer::InvalidToken);
    let error = mapped(client.send(token_info_request(true)).await.unwrap()).await;
    assert_eq!(error.error.code().as_str(), "oauth.invalid_token");
    assert_eq!(error.error.category(), Category::Auth);

    // Without the header the endpoint asks for a token: it is read from the header only.
    let response = client.send(token_info_request(false)).await.unwrap();
    assert_eq!(response.status, 400);
    let received = standin.received();
    assert_eq!(
        received[0].header("authorization"),
        Some("Bearer <16 bytes>")
    );
    assert!(received.iter().all(|request| request.body_len == 0));
}

#[tokio::test]
async fn every_probe_answers_through_the_routed_adapter() {
    covers!("QA-057", "SEC-054");
    let standin = GoogleApis::start().unwrap();
    let (client, record) =
        NativeHttpClient::routed(EgressPolicy::fixed(), standin.routing().unwrap()).unwrap();
    for probe in Probe::ALL {
        let response = client.send(probe_request(probe)).await.unwrap();
        assert_eq!(response.status, 200, "{probe:?}");
        let body = json_of(response, limits::PROBE_ANSWER).await;
        assert!(body.is_object(), "{probe:?}");
    }
    let received = standin.received();
    assert_eq!(received.len(), Probe::ALL.len());
    for (request, probe) in received.iter().zip(Probe::ALL) {
        assert_eq!(request.header("host"), Some(probe.host()));
        assert_eq!(request.path(), probe.path("demo-project"));
    }
    let entries = record.entries();
    assert_eq!(entries.len(), Probe::ALL.len());
    assert_eq!(
        entries[2],
        EgressEntry {
            method: Method::Get,
            host: String::from("firestore.googleapis.com"),
            headers: vec![String::from("authorization")],
            query: Vec::new(),
        }
    );
    assert_only_allowed_hosts(&EgressPolicy::fixed(), &entries);
    assert_only_allowed_names(&entries);
}

/// ARC-051: every recorded error answer of the probes, read through the adapter, maps by its
/// documented status and `ErrorInfo` reason to its category and code; the message text, which
/// the recorded answers vary, decides nothing.
#[tokio::test]
async fn each_recorded_error_answer_maps_to_its_category() {
    covers!("ARC-051", "QA-057");
    let table = [
        (
            ProbeAnswer::Unauthenticated,
            Category::Auth,
            "google.unauthenticated",
        ),
        (
            ProbeAnswer::PermissionDenied,
            Category::Permission,
            "google.permission_denied",
        ),
        (
            ProbeAnswer::ServiceDisabled,
            Category::Permission,
            "google.service_disabled",
        ),
        (
            ProbeAnswer::ScopeInsufficient,
            Category::Permission,
            "google.scope_insufficient",
        ),
        (ProbeAnswer::Quota, Category::Quota, "google.quota"),
        (
            ProbeAnswer::UserProjectDenied,
            Category::Permission,
            "google.user_project_denied",
        ),
        (
            ProbeAnswer::StorageForbidden,
            Category::Permission,
            "google.permission_denied",
        ),
    ];
    let standin = GoogleApis::start().unwrap();
    let client = client_for(standin.routing().unwrap());
    for probe in Probe::ALL {
        for (answer, category, code) in table {
            standin.answer(probe, answer);
            let mapped = mapped(client.send(probe_request(probe)).await.unwrap()).await;
            assert_eq!(mapped.error.category(), category, "{probe:?} {answer:?}");
            assert_eq!(mapped.error.code().as_str(), code, "{probe:?} {answer:?}");
            // The error carries no text of the answer; the details keep what CON-103 shows.
            assert!(
                mapped
                    .error
                    .facts()
                    .iter()
                    .all(|fact| fact.name.as_str() == "status"),
                "{probe:?} {answer:?}"
            );
            match answer {
                ProbeAnswer::PermissionDenied | ProbeAnswer::StorageForbidden => {
                    assert!(mapped.details.permission().is_some());
                }
                ProbeAnswer::ServiceDisabled => {
                    assert_eq!(mapped.details.service(), Some(probe.host()));
                    assert!(mapped.details.help_url().unwrap().starts_with("https://"));
                }
                _ => {}
            }
        }
    }
}

#[test]
fn every_recorded_answer_cites_an_entry_of_the_register() {
    covers!("QA-057");
    // Every cited entry exists and is settled; only a placeholder may cite an open one.
    let mut sources: Vec<(&str, bool)> = oauth::recorded::all()
        .iter()
        .chain(firecraft_testkit::standins::apis::recorded::all().iter())
        .map(|answer: &Answer| (answer.source, false))
        .collect();
    sources.extend(
        gcloud::recorded::ALL
            .iter()
            .map(|run| (run.source, run.placeholder)),
    );
    for (source, placeholder) in sources {
        assert_eq!(
            citation_problem(REGISTER, source, placeholder),
            None,
            "{source}"
        );
    }
    // The check itself: an entry that does not exist, and an open one, are refused.
    assert!(citation_problem(REGISTER, "KC-0", false).is_some());
    let open = REGISTER
        .lines()
        .find_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            (cells.get(1).is_some_and(|id| id.starts_with("KC-")) && cells.get(3) == Some(&"Open"))
                .then(|| cells[1])
        })
        .unwrap();
    assert!(citation_problem(REGISTER, open, false).is_some());
    assert_eq!(citation_problem(REGISTER, open, true), None);
    // A placeholder says so in what it prints, so that no test mistakes it for a recording.
    for run in gcloud::recorded::ALL {
        if run.placeholder {
            let printed = [run.stdout, run.stderr].concat();
            assert!(
                String::from_utf8_lossy(&printed)
                    .to_lowercase()
                    .contains("placeholder")
                    || run.stdout.starts_with(b"standin-"),
                "{}",
                run.source
            );
        }
    }
}

#[test]
fn the_stand_in_gcloud_prints_its_recording_and_keeps_its_arguments() {
    covers!("QA-057");
    let directory = TempDir::new("gcloud").unwrap();
    let installed =
        FakeGcloud::install(directory.path(), &gcloud::recorded::PRINT_ACCESS_TOKEN).unwrap();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the stand-in gcloud it installed"
    )]
    let output = std::process::Command::new(installed.program())
        .args(["auth", "application-default", "print-access-token"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, gcloud::recorded::PRINT_ACCESS_TOKEN.stdout);

    installed.play(&gcloud::recorded::NOT_SIGNED_IN).unwrap();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the stand-in gcloud it installed"
    )]
    let output = std::process::Command::new(installed.program())
        .args(["auth", "application-default", "print-access-token"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, gcloud::recorded::NOT_SIGNED_IN.stderr);

    let starts = installed.starts().unwrap();
    assert_eq!(starts.len(), 2);
    assert_eq!(
        starts[0],
        ["auth", "application-default", "print-access-token"]
    );
}

#[test]
fn the_proxy_recorder_keeps_what_reaches_it() {
    covers!("QA-057");
    use std::io::{Read as _, Write as _};
    let recorder = ProxyRecorder::start().unwrap();
    let address = recorder.url().trim_start_matches("http://").to_owned();
    #[expect(
        clippy::disallowed_methods,
        reason = "a bare request, as a client sends one to a proxy, to the recorder on loopback"
    )]
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .write_all(
            b"GET http://oauth2.googleapis.com/token HTTP/1.1\r\nHost: oauth2.googleapis.com\r\n\
              Authorization: Bearer secret-value\r\nContent-Length: 0\r\n\r\n",
        )
        .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 502"));
    let received = recorder.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].target, "http://oauth2.googleapis.com/token");
    assert_eq!(
        received[0].header("authorization"),
        Some("Bearer <12 bytes>")
    );
    assert!(!format!("{received:?}").contains("secret-value"));
}

/// SEC-042: an exchange is logged with its method, the host's log form, the path template, the
/// status, the duration and the sizes, and with no identifier, token or body.
#[tokio::test]
async fn an_exchange_is_logged_in_the_form_sec_042_allows() {
    covers!("SEC-042", "SEC-041");
    let standin = GoogleApis::start().unwrap();
    let sink = FakeLogSink::new();
    let logger = Logger::new(
        Arc::new(sink.clone()),
        Arc::new(FakeClock::new(UtcTime::EPOCH)),
    );
    let client = client_for(standin.routing().unwrap()).with_logger(logger);
    standin.answer(Probe::FirestoreDatabases, ProbeAnswer::PermissionDenied);
    let response = client
        .send(probe_request(Probe::FirestoreDatabases))
        .await
        .unwrap();
    assert_eq!(response.status, 403);

    let records = sink.records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.level(), Level::Info);
    let line = record.to_string();
    for part in [
        "method=GET",
        "host=firestore.googleapis.com",
        "path=/v1/projects/{project}/databases",
        "status=403",
        "duration_ms=",
        "request_bytes=0",
    ] {
        assert!(line.contains(part), "{part} missing from {line}");
    }
    for secret in ["demo-project", "standin-access", "Bearer", "127.0.0.1"] {
        assert!(!line.contains(secret), "{secret} in {line}");
    }

    // A refused request is logged as a failure, with its code and without a status.
    let refused = HttpRequest::new(
        DestinationClass::Emulator,
        Method::Get,
        Url::parse("https://firestore.googleapis.com/v1/projects/demo-project/databases").unwrap(),
    )
    .unwrap();
    assert!(client.send(refused).await.is_err());
    let records = sink.records();
    let failed = records[1].to_string();
    assert_eq!(records[1].level(), Level::Warn);
    assert!(failed.contains("egress.class_mismatch"), "{failed}");
    assert!(!failed.contains("status="), "{failed}");
    assert!(!failed.contains("demo-project"), "{failed}");
}

/// The stand-in server keeps no credential it was sent: every credential header is reduced to
/// its scheme and length, every query value to its length, and its `Debug` form shows neither.
#[test]
fn the_server_keeps_no_credential_header_or_query_value() {
    covers!("QA-057", "SEC-040");
    use std::io::{Read as _, Write as _};
    let recorder = ProxyRecorder::start().unwrap();
    let address = recorder.url().trim_start_matches("http://").to_owned();
    #[expect(
        clippy::disallowed_methods,
        reason = "a bare request to the recorder on loopback, carrying every credential header"
    )]
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    let mut head = String::from("GET /v1/x?alt=json;key=synthetic-query-key&b HTTP/1.1\r\n");
    head.push_str("Host: firestore.googleapis.com\r\n");
    let mut secrets = Vec::new();
    for name in firecraft_ports::http::CREDENTIAL_HEADERS {
        let secret = format!("synthetic-{name}-value");
        head.push_str(&format!("{name}: {secret}\r\n"));
        secrets.push(secret);
    }
    head.push_str("Authorization2: kept-as-sent\r\nContent-Length: 0\r\n\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let received = recorder.received();
    assert_eq!(received.len(), 1);
    let request = &received[0];
    assert_eq!(request.target, "/v1/x?alt=<4 bytes>&key=<19 bytes>&b");
    assert_eq!(request.path(), "/v1/x");
    assert_eq!(
        request.header("x-goog-api-key"),
        Some(format!("<{} bytes>", "synthetic-x-goog-api-key-value".len()).as_str()),
        "a value without a scheme keeps only its length"
    );
    let shown = format!("{received:?}");
    for secret in secrets
        .iter()
        .map(String::as_str)
        .chain(["synthetic-query-key"])
    {
        assert!(!shown.contains(secret), "{secret} kept:\n{shown}");
    }
    // A header that is not a credential is kept as it was sent.
    assert_eq!(request.header("authorization2"), Some("kept-as-sent"));
}

/// SEC-090: the second check of the record fails on a header name that is not in its list.
#[test]
#[should_panic(expected = "header x-device-id")]
fn the_name_check_fails_on_a_header_outside_its_list() {
    covers!("SEC-090");
    assert_only_allowed_names(&[EgressEntry {
        method: Method::Get,
        host: String::from("firestore.googleapis.com"),
        headers: vec![String::from("authorization"), String::from("x-device-id")],
        query: Vec::new(),
    }]);
}

/// SEC-090: and on a query parameter name that is not in its list.
#[test]
#[should_panic(expected = "query email")]
fn the_name_check_fails_on_a_query_parameter_outside_its_list() {
    covers!("SEC-090");
    assert_only_allowed_names(&[EgressEntry {
        method: Method::Get,
        host: String::from("firestore.googleapis.com"),
        headers: Vec::new(),
        query: vec![String::from("email")],
    }]);
}
