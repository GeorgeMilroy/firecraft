use super::{MAX_DETAIL_LEN, Refusal, RefusalKind};
use crate::remedy::{Principal, Remedy, command, remedy};
use crate::request::{ProjectId, Request};
use firecraft_model::Category;
use firecraft_ports::http::limits;
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

/// An AIP-193 answer (KC-274) with `status` and one `ErrorInfo`, and a `Help` link before it.
fn answer(code: u16, status: Option<&str>, reason: &str, domain: &str, metadata: &str) -> String {
    let status = status.map_or(String::new(), |s| format!(r#""status":"{s}","#));
    format!(
        r#"{{"error":{{"code":{code},"message":"Words that decide nothing.",{status}"details":[
        {{"@type":"type.googleapis.com/google.rpc.Help","links":[{{"description":"d","url":"https://console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project"}}]}},
        {{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"{reason}","domain":"{domain}","metadata":{metadata}}}]}}}}"#
    )
}

fn read(status: u16, body: &str) -> Refusal {
    Refusal::read(Request::FirestoreDatabases, status, body.as_bytes())
}

#[test]
fn each_documented_reason_gives_its_kind_and_what_the_answer_named() {
    covers!("CON-103", "ARC-051", "CON-002");
    let disabled = read(
        403,
        &answer(
            403,
            Some("PERMISSION_DENIED"),
            "SERVICE_DISABLED",
            "googleapis.com",
            r#"{"consumer":"projects/demo-project","service":"firestore.googleapis.com"}"#,
        ),
    );
    assert_eq!(disabled.kind(), RefusalKind::ServiceDisabled);
    assert_eq!(
        disabled.service().map(|s| s.as_received()),
        Some("firestore.googleapis.com")
    );
    assert_eq!(
        disabled.project().map(|s| s.as_received()),
        Some("projects/demo-project")
    );
    assert_eq!(
        disabled.enable_link().map(|url| url.host_str()),
        Some(Some("console.developers.google.com"))
    );
    assert_eq!(disabled.permission(), None);

    let missing = read(
        403,
        &answer(
            403,
            Some("PERMISSION_DENIED"),
            "IAM_PERMISSION_DENIED",
            "googleapis.com",
            r#"{"resource":"projects/demo-project","permission":"datastore.databases.list"}"#,
        ),
    );
    assert_eq!(missing.kind(), RefusalKind::PermissionMissing);
    assert_eq!(
        missing.permission().map(|s| s.as_received()),
        Some("datastore.databases.list")
    );
    assert_eq!(
        missing.project().map(|s| s.as_received()),
        Some("projects/demo-project")
    );
    assert_eq!(
        missing.enable_link(),
        None,
        "a link is kept for a disabled API only"
    );

    // KC-276: Cloud Storage's shape, without `status`, under the reason `forbidden`.
    let storage = read(
        403,
        &answer(
            403,
            None,
            "forbidden",
            "global",
            r#"{"permission":"storage.buckets.list","error_info_id":"x"}"#,
        ),
    );
    assert_eq!(storage.kind(), RefusalKind::PermissionMissing);
    assert_eq!(
        storage.permission().map(|s| s.as_received()),
        Some("storage.buckets.list")
    );

    for (reason, kind) in [
        (
            "ACCESS_TOKEN_SCOPE_INSUFFICIENT",
            RefusalKind::ScopeInsufficient,
        ),
        ("USER_PROJECT_DENIED", RefusalKind::UserProjectDenied),
        ("ACCESS_TOKEN_EXPIRED", RefusalKind::Unauthenticated),
    ] {
        let refusal = read(
            403,
            &answer(
                403,
                Some("PERMISSION_DENIED"),
                reason,
                "googleapis.com",
                r#"{"consumer":"projects/123456789012","service":"firestore.googleapis.com"}"#,
            ),
        );
        assert_eq!(refusal.kind(), kind, "{reason}");
        assert_eq!(
            refusal.project().map(|s| s.as_received()),
            Some("projects/123456789012")
        );
    }
}

#[test]
fn a_missing_scope_is_never_a_missing_role() {
    covers!("CON-103", "SEC-008");
    // Even when the answer also names a permission, the scope reason decides (KC-277).
    let refusal = read(
        403,
        &answer(
            403,
            Some("PERMISSION_DENIED"),
            "ACCESS_TOKEN_SCOPE_INSUFFICIENT",
            "googleapis.com",
            r#"{"service":"firestore.googleapis.com","permission":"datastore.databases.list"}"#,
        ),
    );
    assert_eq!(refusal.kind(), RefusalKind::ScopeInsufficient);
    assert_eq!(refusal.permission(), None);
    assert_eq!(refusal.error().code().as_str(), "google.scope_insufficient");
}

#[test]
fn a_refusal_that_names_no_permission_names_the_request() {
    covers!("CON-103");
    for body in [
        answer(
            403,
            Some("PERMISSION_DENIED"),
            "IAM_PERMISSION_DENIED",
            "googleapis.com",
            "{}",
        ),
        String::from(r#"{"error":{"code":403,"status":"PERMISSION_DENIED"}}"#),
        String::from("<html>forbidden</html>"),
        // A reason of another domain is not one the register records.
        answer(
            403,
            Some("PERMISSION_DENIED"),
            "SERVICE_DISABLED",
            "example.com",
            "{}",
        ),
    ] {
        let refusal = read(403, &body);
        assert_eq!(refusal.kind(), RefusalKind::RefusedUnnamed, "{body}");
        assert_eq!(refusal.request(), Request::FirestoreDatabases);
        let error = refusal.error();
        assert_eq!(error.category(), Category::Permission);
        assert_eq!(
            error.fact("request").and_then(|f| f.as_text()),
            Some("firestore.projects.databases.list")
        );
    }
}

#[test]
fn the_status_decides_when_no_reason_does_and_the_message_never() {
    covers!("ARC-051", "ARC-050");
    for (http, status, kind, category, code) in [
        (
            401,
            "UNAUTHENTICATED",
            RefusalKind::Unauthenticated,
            Category::Auth,
            "google.unauthenticated",
        ),
        (
            404,
            "NOT_FOUND",
            RefusalKind::NotFound,
            Category::NotFound,
            "google.not_found",
        ),
        (
            429,
            "RESOURCE_EXHAUSTED",
            RefusalKind::RateLimited,
            Category::Quota,
            "google.quota",
        ),
        (
            400,
            "INVALID_ARGUMENT",
            RefusalKind::InvalidArgument,
            Category::InvalidInput,
            "google.invalid_argument",
        ),
        (
            503,
            "UNAVAILABLE",
            RefusalKind::ServerFailed,
            Category::Network,
            "google.unavailable",
        ),
    ] {
        for message in ["", "PERMISSION_DENIED SERVICE_DISABLED quota"] {
            let body = format!(
                r#"{{"error":{{"code":{http},"message":"{message}","status":"{status}"}}}}"#
            );
            let refusal = read(http, &body);
            assert_eq!(refusal.kind(), kind, "{body}");
            assert_eq!(refusal.error().category(), category);
            assert_eq!(refusal.error().code().as_str(), code);
            // The documented status wins over the HTTP status.
            assert_eq!(read(418, &body).kind(), kind, "{body}");
        }
        // Without a body, the HTTP status alone.
        assert_eq!(Refusal::read(Request::ProjectList, http, b"").kind(), kind);
    }
    assert_eq!(read(418, "").kind(), RefusalKind::Unexpected);
    assert_eq!(read(418, "").error().category(), Category::Internal);
}

#[test]
fn an_answer_above_the_limit_is_read_by_its_status_alone() {
    covers!("SEC-061", "ARC-051");
    let mut body = answer(
        403,
        Some("PERMISSION_DENIED"),
        "SERVICE_DISABLED",
        "googleapis.com",
        r#"{"service":"firestore.googleapis.com","pad":""#,
    )
    .into_bytes();
    body.truncate(body.len().saturating_sub(4));
    body.resize(limits::PROBE_ANSWER, b' ');
    body.extend_from_slice(br#""}}]}}"#);
    let refusal = Refusal::read(Request::FirestoreDatabases, 403, &body);
    assert_eq!(refusal.kind(), RefusalKind::RefusedUnnamed);
    assert_eq!(refusal.service(), None);
}

#[test]
fn what_the_answer_named_is_kept_apart_and_never_shown() {
    covers!("SEC-041", "SEC-040", "SEC-128");
    let long = "p".repeat(MAX_DETAIL_LEN + 1);
    let refusal = read(
        403,
        &answer(
            403,
            Some("PERMISSION_DENIED"),
            "SERVICE_DISABLED",
            "googleapis.com",
            &format!(r#"{{"consumer":"projects/demo-project","service":"{long}"}}"#),
        ),
    );
    assert_eq!(refusal.service(), None, "a value past the limit is dropped");
    let shown = format!("{refusal:?} {}", refusal.error());
    assert!(!shown.contains("demo-project"), "{shown}");
    assert!(!shown.contains("console"), "{shown}");
    for fact in refusal.error().facts() {
        assert!(["status", "request"].contains(&fact.name.as_str()));
    }
    // Only an `https` link is kept.
    let plain = read(
        403,
        &answer(
            403,
            Some("PERMISSION_DENIED"),
            "SERVICE_DISABLED",
            "googleapis.com",
            "{}",
        )
        .replace("https://console", "http://console"),
    );
    assert_eq!(plain.enable_link(), None);
}

/// The page KC-279 records for enabling `firestore.googleapis.com` in `demo-project`.
const ENABLE_PAGE: &str = "https://console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project";

/// A `SERVICE_DISABLED` answer (KC-182) for `firestore.googleapis.com` and the project
/// `consumer`, whose `Help` link is `link`.
fn disabled_with(link: &str, consumer: Option<&str>) -> Refusal {
    let consumer = consumer.map_or(String::new(), |c| format!(r#""consumer":"{c}","#));
    let body = format!(
        r#"{{"error":{{"code":403,"status":"PERMISSION_DENIED","details":[
        {{"@type":"type.googleapis.com/google.rpc.Help","links":[{{"description":"d","url":"{link}"}}]}},
        {{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{{{consumer}"service":"firestore.googleapis.com"}}}}]}}}}"#
    );
    read(403, &body)
}

#[test]
fn the_enable_link_is_kept_in_the_form_the_register_records() {
    covers!("CON-103", "SEC-011");
    for (link, consumer) in [
        (ENABLE_PAGE, Some("projects/demo-project")),
        (ENABLE_PAGE, None),
        (
            "https://console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=123456789012",
            Some("projects/123456789012"),
        ),
    ] {
        let refusal = disabled_with(link, consumer);
        assert_eq!(refusal.kind(), RefusalKind::ServiceDisabled);
        assert_eq!(
            refusal.enable_link().map(|url| url.as_str()),
            Some(link),
            "{link}"
        );
    }
}

#[test]
fn an_enable_link_of_any_other_form_is_dropped_and_the_command_is_still_offered() {
    covers!("CON-103", "SEC-011");
    let page = |rest: &str| format!("https://console.developers.google.com{rest}");
    let overview = "/apis/api/firestore.googleapis.com/overview";
    let hostile = [
        // Another host, and hosts that only contain or end with the console's name.
        String::from(
            "https://example.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://evil.console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://xconsole.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://console.developers.google.com.example.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://CONSOLE.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        // Another scheme, a port (the default one included), user information.
        String::from(
            "http://console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://console.developers.google.com:443/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://console.developers.google.com:8443/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://someone@console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        String::from(
            "https://someone:pw@console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project",
        ),
        // Another path, and paths that a parser would turn into the right one.
        page("/apis/library/firestore.googleapis.com?project=demo-project"),
        page("/apis/api/firestore.googleapis.com?project=demo-project"),
        page("/apis/api/firestore.googleapis.com/overview/?project=demo-project"),
        page("/apis/api/firestore.googleapis.com/overview/more?project=demo-project"),
        page("/x/apis/api/firestore.googleapis.com/overview?project=demo-project"),
        page("/apis/api/x/../firestore.googleapis.com/overview?project=demo-project"),
        page("/apis/api/firestore.googleapis.com/./overview?project=demo-project"),
        page("/apis/api/firestore.googleapis.com%2Foverview?project=demo-project"),
        page("/apis/api/firestore.googleapis.com%2Fx/overview?project=demo-project"),
        page("/apis/api//overview?project=demo-project"),
        // A service that is not the refusal's.
        page("/apis/api/storage.googleapis.com/overview?project=demo-project"),
        // A query of any other form.
        page(overview),
        page(&format!("{overview}?")),
        page(&format!("{overview}?project=demo-project&authuser=1")),
        page(&format!("{overview}?authuser=1&project=demo-project")),
        page(&format!(
            "{overview}?project=demo-project&project=demo-project"
        )),
        page(&format!("{overview}?project=demo-elsewhere")),
        page(&format!("{overview}?project=demo%2Dproject")),
        page(&format!("{overview}?project=")),
        page(&format!("{overview}?Project=demo-project")),
        // A fragment.
        page(&format!("{overview}?project=demo-project#x")),
        page(&format!("{overview}?project=demo-project#")),
    ];
    let project = ProjectId::parse("demo-project").unwrap();
    let principal = Principal::parse("someone@example.com").unwrap();
    for link in &hostile {
        let refusal = disabled_with(link, Some("projects/demo-project"));
        assert_eq!(refusal.kind(), RefusalKind::ServiceDisabled, "{link}");
        assert_eq!(refusal.enable_link(), None, "{link}");
        // The refusal is complete without a link: the command alone is offered.
        let next = remedy(&refusal);
        let Remedy::EnableService {
            service,
            link: None,
        } = &next
        else {
            panic!("{link}: {next:?}");
        };
        assert!(service.is_some());
        assert_eq!(
            command(&next, &project, &principal).as_deref(),
            Some("gcloud services enable firestore.googleapis.com --project=demo-project")
        );
    }
    // The page of another project than the one the refusal names, by ID or by number.
    for consumer in [
        "projects/demo-elsewhere",
        "projects/123456789012",
        "demo-project",
    ] {
        assert_eq!(
            disabled_with(ENABLE_PAGE, Some(consumer)).enable_link(),
            None,
            "{consumer}"
        );
    }
}

/// One part of a link: the part KC-279 records three times in four, else one of `others`, so
/// that links which differ from the page in one part alone are frequent.
fn part(good: &'static str, others: Vec<&'static str>) -> BoxedStrategy<&'static str> {
    prop_oneof![3 => Just(good), 1 => prop::sample::select(others)].boxed()
}

/// A link of an error answer for the property test below: the page KC-279 records, or the page
/// with any of its parts replaced by one of the ways of not being it.
fn any_link() -> impl Strategy<Value = String> {
    (
        part(
            "https://",
            vec!["http://", "HTTPS://", "https:/", "//", "ftp://"],
        ),
        part(
            "",
            vec!["someone@", "someone:pw@", "console.developers.google.com@"],
        ),
        part(
            "console.developers.google.com",
            vec![
                "Console.developers.google.com",
                "console.developers.google.com.",
                "evil.console.developers.google.com",
                "xconsole.developers.google.com",
                "console.developers.google.com.example.com",
                "example.com",
                "127.0.0.1",
                "[::1]",
                "console.developers.google.com\\@example.com",
            ],
        ),
        part("", vec![":443", ":0", ":8443", ":"]),
        part(
            "/apis/api/firestore.googleapis.com/overview",
            vec![
                "/apis/api/storage.googleapis.com/overview",
                "/apis/api/firestore.googleapis.com/overview/",
                "/apis/api/x/../firestore.googleapis.com/overview",
                "/apis/api/firestore.googleapis.com%2Foverview",
                "/APIS/api/firestore.googleapis.com/overview",
                "",
                "/",
            ],
        ),
        part(
            "?project=demo-project",
            vec![
                "?project=123456789012",
                "?project=demo-elsewhere",
                "?project=demo-project&a=b",
                "?a=b",
                "",
                "?",
            ],
        ),
        part("", vec!["#", "#x"]),
        prop_oneof![3 => Just(String::new()), 1 => "[ -~]{1,3}"],
    )
        .prop_map(|(scheme, user, host, port, path, query, fragment, noise)| {
            format!("{scheme}{user}{host}{port}{path}{query}{fragment}{noise}")
        })
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn any_error_answer_gives_one_refusal_and_shows_none_of_it(
        status in 0_u16..1000,
        bytes in prop::collection::vec(any::<u8>(), 0..256),
        reason in prop::sample::select(vec![
            "SERVICE_DISABLED", "IAM_PERMISSION_DENIED", "forbidden", "USER_PROJECT_DENIED",
            "ACCESS_TOKEN_SCOPE_INSUFFICIENT", "OTHER",
        ]),
        permission in "[a-z.]{0,12}synthetic[a-z.]{0,12}",
        link in any_link(),
        consumer in prop::sample::select(vec![
            None, Some("projects/demo-project"), Some("projects/123456789012"),
        ]),
    ) {
        covers!(P: "SEC-061", "ARC-004", "ARC-051", "CON-103");
        // Whatever link a disabled API's answer carries, one that is kept is the console's page
        // for the refusal's service and project, on no other host and in no other form.
        let mut quoted = String::new();
        for c in link.chars() {
            match c {
                '"' | '\\' => {
                    quoted.push('\\');
                    quoted.push(c);
                }
                _ => quoted.push(c),
            }
        }
        if let Some(kept) = disabled_with(&quoted, consumer).enable_link() {
            prop_assert_eq!(kept.host_str(), Some("console.developers.google.com"));
            // The project is the one the refusal names, or, when it names none, one of the
            // well-formed projects the links carry.
            let projects = consumer.map_or(vec!["demo-project", "123456789012", "demo-elsewhere"], |c| {
                vec![c.strip_prefix("projects/").unwrap()]
            });
            let pages: Vec<String> = projects
                .iter()
                .map(|project| format!(
                    "https://console.developers.google.com/apis/api/firestore.googleapis.com/overview?project={project}"
                ))
                .collect();
            prop_assert!(pages.iter().any(|page| page == kept.as_str()), "{}", kept);
            prop_assert_eq!(link.as_str(), kept.as_str());
        }
        // Raw bytes, and a well-formed answer naming a recognisable permission.
        let shaped = answer(status, Some("PERMISSION_DENIED"), reason, "googleapis.com",
            &format!(r#"{{"permission":"{permission}","service":"{permission}"}}"#));
        for body in [bytes.clone(), shaped.into_bytes()] {
            let refusal = Refusal::read(Request::ProjectList, status, &body);
            let shown = format!("{refusal:?} {} {:?}", refusal.error(), refusal.error());
            prop_assert!(!shown.contains("synthetic"), "{}", shown);
            prop_assert_eq!(refusal.status(), status);
            if refusal.kind() == RefusalKind::ScopeInsufficient {
                prop_assert_eq!(refusal.permission(), None);
            }
        }
    }
}

#[test]
fn a_refused_firestore_write_is_read_by_its_status_as_the_register_records_it() {
    covers!("ARC-051", "FS-080", "ARC-053");
    // The answers of KC-541 (the emulator) and KC-478, with messages that name a document, which
    // the reader never reads.
    for (http, status, kind, category, code) in [
        (
            400,
            "FAILED_PRECONDITION",
            RefusalKind::PreconditionFailed,
            Category::Conflict,
            "google.failed_precondition",
        ),
        (
            409,
            "ALREADY_EXISTS",
            RefusalKind::AlreadyExists,
            Category::Conflict,
            "google.already_exists",
        ),
        (
            404,
            "NOT_FOUND",
            RefusalKind::NotFound,
            Category::NotFound,
            "google.not_found",
        ),
    ] {
        let body = format!(
            r#"{{"error":{{"code":{http},"message":"entity already exists: EntityRef{{path=/c/secret-name}}","status":"{status}"}}}}"#
        );
        let refusal = Refusal::read(Request::FirestoreCommit, http, body.as_bytes());
        assert_eq!(refusal.kind(), kind, "{body}");
        let error = refusal.error();
        assert_eq!(error.category(), category);
        assert_eq!(error.code().as_str(), code);
        assert!(!format!("{error:?} {refusal:?}").contains("secret-name"));
        assert_eq!(remedy(&refusal), Remedy::Nothing);
    }
    // A 409 without Google's error body: the one 409 the register records.
    assert_eq!(
        Refusal::read(Request::FirestoreCommit, 409, b"Conflict").kind(),
        RefusalKind::AlreadyExists
    );
}

#[test]
fn a_failed_precondition_is_a_data_conflict_only_when_it_answers_a_commit() {
    covers!("ARC-051", "FS-051");
    let body = br#"{"error":{"code":400,"message":"Firestore does not support descending key scans","status":"FAILED_PRECONDITION"}}"#;
    // A listing or a query refused so is a request that cannot be served as it stands (a
    // missing index, KC-475; a descending key scan, KC-544, KC-565), never a changed document.
    for request in [
        Request::FirestoreDocumentsList,
        Request::FirestoreRunQuery,
        Request::FirestoreRunAggregationQuery,
        Request::FirestoreBatchGet,
    ] {
        let refusal = Refusal::read(request, 400, body);
        assert_eq!(
            refusal.kind(),
            RefusalKind::PreconditionNotMet,
            "{request:?}"
        );
        let error = refusal.error();
        assert_eq!(error.category(), Category::Unsupported, "{request:?}");
        assert_eq!(error.code().as_str(), "google.precondition_not_met");
        // The server's words are kept apart, as outside text, and never in the error.
        assert_eq!(
            refusal.message().map(|text| text.as_received()),
            Some("Firestore does not support descending key scans")
        );
        assert!(!format!("{error:?} {refusal:?}").contains("descending"));
        assert_eq!(remedy(&refusal), Remedy::Nothing);
    }
    let commit = Refusal::read(Request::FirestoreCommit, 400, body);
    assert_eq!(commit.kind(), RefusalKind::PreconditionFailed);
    assert_eq!(commit.error().category(), Category::Conflict);
}

#[test]
fn an_aborted_answer_is_read_by_its_status_and_a_bare_409_only_without_one() {
    covers!("ARC-051");
    let body = br#"{"error":{"code":409,"message":"Too much contention on these documents. Please try again.","status":"ABORTED"}}"#;
    let refusal = Refusal::read(Request::FirestoreCommit, 409, body);
    assert_eq!(refusal.kind(), RefusalKind::Aborted);
    let error = refusal.error();
    assert_eq!(error.category(), Category::Conflict);
    assert_eq!(error.code().as_str(), "google.aborted");
    // A 409 that names a status this reader does not know is not taken for ALREADY_EXISTS.
    let unknown = br#"{"error":{"code":409,"message":"m","status":"SOMETHING_NEW"}}"#;
    assert_eq!(
        Refusal::read(Request::FirestoreCommit, 409, unknown).kind(),
        RefusalKind::Unexpected
    );
    // With no status named, the one 409 the register records.
    let bare = br#"{"error":{"code":409,"message":"m"}}"#;
    assert_eq!(
        Refusal::read(Request::FirestoreCommit, 409, bare).kind(),
        RefusalKind::AlreadyExists
    );
}

#[test]
fn a_message_longer_than_its_limit_is_dropped_rather_than_cut() {
    covers!("FS-051", "SEC-061");
    let long = "m".repeat(super::MAX_MESSAGE_LEN + 1);
    let body =
        format!(r#"{{"error":{{"code":400,"message":"{long}","status":"FAILED_PRECONDITION"}}}}"#);
    let refusal = Refusal::read(Request::FirestoreRunQuery, 400, body.as_bytes());
    assert_eq!(refusal.message(), None);
    let fits = "m".repeat(super::MAX_MESSAGE_LEN);
    let body =
        format!(r#"{{"error":{{"code":400,"message":"{fits}","status":"FAILED_PRECONDITION"}}}}"#);
    let refusal = Refusal::read(Request::FirestoreRunQuery, 400, body.as_bytes());
    assert_eq!(
        refusal.message().map(|text| text.as_received().len()),
        Some(fits.len())
    );
}

#[test]
fn an_error_is_read_alone_or_as_the_one_element_of_an_array() {
    covers!("ARC-051");
    let error = r#"{"error":{"code":429,"message":"slow","status":"RESOURCE_EXHAUSTED"}}"#;
    for body in [error.to_owned(), format!(" [ {error} ] ")] {
        let refusal = Refusal::read(Request::FirestoreRunQuery, 429, body.as_bytes());
        assert_eq!(refusal.kind(), RefusalKind::RateLimited);
        assert_eq!(refusal.message().unwrap().as_received(), "slow");
    }
    // Any other array says nothing of its own: the HTTP status decides.
    for body in ["[]", &format!("[{error},{error}]"), &format!("[[{error}]]")] {
        let refusal = Refusal::read(Request::FirestoreRunQuery, 400, body.as_bytes());
        assert_eq!(refusal.kind(), RefusalKind::InvalidArgument, "{body}");
        assert!(refusal.message().is_none());
    }
}
