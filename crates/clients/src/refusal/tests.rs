use super::{MAX_DETAIL_LEN, Refusal, RefusalKind};
use crate::request::Request;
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
    ) {
        covers!(P: "SEC-061", "ARC-004", "ARC-051");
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
