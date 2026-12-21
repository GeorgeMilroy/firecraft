//! The token sources against the fakes of the ports: what each sends, and how each answer is
//! classified (CON-011, CON-015, CON-021, CON-028, CON-053, SEC-024, SEC-061).

use std::sync::Arc;
use std::time::Duration;

use firecraft_model::{Category, Error, UtcTime, error_code};
use firecraft_ports::fakes::{FakeClock, FakeHttpClient, FakeProcess, ScriptedResponse, block_on};
use firecraft_ports::http::limits;
use firecraft_ports::system::process::{EntryFacts, Fingerprint, LocationFacts, Owner};
use firecraft_ports::{
    Clock, DestinationClass, EgressPolicy, HostSystem, HttpClient, HttpRequest, Method,
    ProgramLocation, SealedSigningKey, Url,
};
use firecraft_testkit::covers;
use firecraft_testkit::signer::RecordingSigner;

use super::unsettled::{ask_token_info, server_date};
use super::{
    ACCOUNT_MISMATCH, ACCOUNT_NOT_CONFIRMED, GcloudSource, Obtained, PASTE_NEEDED, PastedSource,
    ServiceAccountSource, TokenSource, asks_for_scopes,
};
use crate::cache::{Renewal, RenewalFailure};
use crate::gcloud::run::{ConfirmedLocation, confirm, examine};
use crate::gcloud::{PRINT_TOKEN_ARGS, VERSION_ARGS};
use crate::key_file::ServiceAccountKey;
use crate::scopes::{Access, ScopeNeed, ScopeSet, scopes_for};
use crate::token::AccessToken;
use crate::token_info::{Account, CredentialKind, Expiry, Principal, UNLEARNED_LIFETIME};

const ACCOUNT: &str = "fc-test@demo-project.iam.gserviceaccount.com";
/// 2026-12-25 12:00:00 UTC, and the same instant as an HTTP date.
const NOW_MS: i64 = 1_798_200_000_000;
const NOW_HTTP: &str = "Fri, 25 Dec 2026 12:00:00 GMT";
const TEN_MINUTES_LATER_HTTP: &str = "Fri, 25 Dec 2026 12:10:00 GMT";

fn clock() -> FakeClock {
    FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS))
}

fn key() -> ServiceAccountKey {
    ServiceAccountKey::from_parts(
        String::from(ACCOUNT),
        String::from("demo-project"),
        Some(String::from("key-0")),
        SealedSigningKey::from_bytes(b"sealed-in-the-test".to_vec()),
    )
}

fn scopes() -> ScopeSet {
    scopes_for(ScopeNeed::Firestore, Access::ReadWrite)
}

struct Rig {
    clock: FakeClock,
    http: FakeHttpClient,
    signer: RecordingSigner,
    source: ServiceAccountSource,
}

fn rig() -> Rig {
    let clock = clock();
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    let signer = RecordingSigner::new();
    let source = ServiceAccountSource::new(
        key(),
        Arc::new(signer.clone()),
        Arc::new(clock.clone()),
        Arc::new(http.clone()),
    );
    Rig {
        clock,
        http,
        signer,
        source,
    }
}

fn answer(status: u16, body: &str, date: Option<&str>) -> ScriptedResponse {
    let response = ScriptedResponse::new(status).with_chunk(body.as_bytes().to_vec());
    match date {
        Some(date) => response.with_header("date", date).unwrap(),
        None => response,
    }
}

fn token_endpoint_request() -> HttpRequest {
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Post,
        Url::parse(crate::TOKEN_ENDPOINT).unwrap(),
    )
    .unwrap()
}

/// A token answer and how it is classified.
type Case<'a> = (u16, &'a str, Option<&'a str>, bool, &'a str, Category);

fn failure(rig: &Rig) -> RenewalFailure {
    block_on(rig.source.obtain(scopes())).unwrap().unwrap_err()
}

#[test]
fn a_service_account_token_is_one_post_of_the_assertion_to_the_constant_endpoint() {
    covers!("CON-011", "CON-013", "SEC-024", "SEC-005");
    let rig = rig();
    rig.http.respond(answer(
        200,
        r#"{"access_token":"tok-1","expires_in":3599,"token_type":"Bearer"}"#,
        None,
    ));
    let obtained = block_on(rig.source.obtain(scopes())).unwrap().unwrap();
    let Obtained::Token(obtained) = obtained else {
        panic!("a key's token waits for nothing");
    };
    assert_eq!(obtained.token.expose(), b"tok-1");
    assert_eq!(
        obtained.deadline,
        rig.clock
            .monotonic()
            .saturating_add(Duration::from_secs(3599))
    );
    let sent = rig.http.sent();
    assert_eq!(sent.len(), 1);
    let request = &sent[0];
    assert_eq!(request.method(), Method::Post);
    assert_eq!(request.class(), DestinationClass::RealProject);
    assert_eq!(
        request.url().as_str(),
        "https://oauth2.googleapis.com/token"
    );
    assert!(request.url().query().is_none());
    let names: Vec<&str> = request
        .headers()
        .iter()
        .map(|header| header.name())
        .collect();
    assert_eq!(names, ["content-type"], "no token, no other header");
    let body = std::str::from_utf8(request.body()).unwrap();
    assert!(body.starts_with(
        "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion="
    ));
    // The assertion was signed once, for the scopes asked.
    assert_eq!(rig.signer.sign_calls().len(), 1);
    assert!(!format!("{:?}", rig.source).contains(ACCOUNT));
}

#[test]
fn each_answer_of_the_token_endpoint_is_one_classified_failure() {
    covers!("CON-015", "CON-053", "ARC-050", "ARC-051");
    // Status, body, `Date`, needs attention, code, category.
    let cases: [Case<'_>; 8] = [
        // A clock ten minutes off: the clock is the cause, not the credential.
        (
            400,
            r#"{"error":"invalid_grant"}"#,
            Some(TEN_MINUTES_LATER_HTTP),
            false,
            "auth.token.clock_wrong",
            Category::Auth,
        ),
        // No `Date`: the clock or the key, and the connection needs attention.
        (
            400,
            r#"{"error":"invalid_grant"}"#,
            None,
            true,
            "auth.token.clock_or_key",
            Category::Auth,
        ),
        // A clock that agrees: the credential was refused.
        (
            400,
            r#"{"error":"invalid_grant"}"#,
            Some(NOW_HTTP),
            true,
            "auth.token.credential_refused",
            Category::Auth,
        ),
        (
            400,
            r#"{"error":"disabled_client"}"#,
            Some(NOW_HTTP),
            true,
            "auth.token.credential_refused",
            Category::Auth,
        ),
        (
            400,
            r#"{"error":"invalid_scope"}"#,
            None,
            false,
            "auth.token.unexpected_answer",
            Category::Internal,
        ),
        (
            503,
            "{}",
            None,
            false,
            "auth.token.unavailable",
            Category::Network,
        ),
        (
            429,
            "{}",
            None,
            false,
            "auth.token.rate_limited",
            Category::Quota,
        ),
        // A token answer that is not usable.
        (
            200,
            r#"{"access_token":"tok","token_type":"Bearer"}"#,
            None,
            false,
            "auth.token.unexpected_answer",
            Category::Internal,
        ),
    ];
    for (status, body, date, attention, code, category) in cases {
        let rig = rig();
        rig.http.respond(answer(status, body, date));
        let (needs_attention, error) = match failure(&rig) {
            RenewalFailure::NeedsAttention(error) => (true, error),
            RenewalFailure::Other(error) => (false, error),
        };
        assert_eq!(needs_attention, attention, "{code}");
        assert_eq!(error.code().as_str(), code);
        assert_eq!(error.category(), category, "{code}");
    }
}

#[test]
fn an_answer_above_its_limit_or_a_failed_request_may_be_tried_again() {
    covers!("SEC-061", "CON-051");
    let rig = rig();
    let oversized = "a".repeat(limits::TOKEN_ANSWER + 1);
    rig.http
        .respond(ScriptedResponse::new(200).with_chunk(oversized.into_bytes()));
    let RenewalFailure::Other(error) = failure(&rig) else {
        panic!("not a fault of the credential");
    };
    assert_eq!(error.code().as_str(), "http.body_too_large");
    rig.http.faults().fail_next(
        FakeHttpClient::SEND,
        Error::new(Category::Network, error_code!("test.offline")),
    );
    let RenewalFailure::Other(error) = failure(&rig) else {
        panic!("not a fault of the credential");
    };
    assert_eq!(error.category(), Category::Network);
}

/// KC-271 (Observed): the token endpoint sends `Date` with a refusal and exposes it to a page.
/// This states that a `Date` header, wherever the platform gives one, is read as the server's
/// time, and that an answer without one gives none, so the cause is "the clock or the key"
/// (CON-015).
#[test]
fn assumes_the_token_endpoint_sends_a_date_the_platform_may_not_give() {
    covers!("CON-015");
    let rig = rig();
    rig.http
        .respond(answer(400, r#"{"error":"invalid_grant"}"#, Some(NOW_HTTP)));
    let response = block_on(rig.http.send(token_endpoint_request()))
        .unwrap()
        .unwrap();
    assert_eq!(server_date(&response).as_deref(), Some(NOW_HTTP));
    rig.http.respond(answer(400, "{}", None));
    let response = block_on(rig.http.send(token_endpoint_request()))
        .unwrap()
        .unwrap();
    assert_eq!(server_date(&response), None);
}

/// KC-353: the answer to a real token is known only from library code and samples. This states
/// the assumption that a 200 answer names `expires_in` and `email`, and that anything else
/// teaches nothing: the expiry is assumed and the account unknown (CON-021).
#[test]
fn assumes_token_information_names_the_seconds_left_and_the_address_or_teaches_nothing() {
    covers!("CON-021");
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    let token =
        AccessToken::from_secret(firecraft_model::SecretBytes::new(b"tok-9".to_vec())).unwrap();
    http.respond(answer(
        200,
        r#"{"expires_in":"1200","email":"someone@example.com"}"#,
        None,
    ));
    let info = block_on(ask_token_info(&http, &token)).unwrap();
    assert_eq!(info.expiry, Expiry::Learned(Duration::from_secs(1200)));
    assert_eq!(
        info.account,
        Account::Known(String::from("someone@example.com"))
    );
    http.respond(answer(
        400,
        r#"{"error":"invalid_token","error_description":"Invalid Value"}"#,
        None,
    ));
    let info = block_on(ask_token_info(&http, &token)).unwrap();
    assert_eq!(
        (info.expiry, info.account),
        (Expiry::Assumed, Account::Unknown)
    );
    // No answer at all teaches nothing too.
    let info = block_on(ask_token_info(&http, &token)).unwrap();
    assert_eq!(
        (info.expiry, info.account),
        (Expiry::Assumed, Account::Unknown)
    );
    // The token went in the header only, in a `POST` without a body.
    for request in http.sent() {
        assert_eq!(request.method(), Method::Post);
        assert_eq!(
            request.url().as_str(),
            "https://oauth2.googleapis.com/tokeninfo"
        );
        assert!(request.body().is_empty());
        assert_eq!(request.headers()[1].name(), "authorization");
    }
}

#[test]
fn a_pasted_token_is_never_renewed_and_never_sent_to_be_inspected() {
    covers!("CON-027", "CON-028");
    let source = PastedSource;
    assert_eq!(source.renewal(), Renewal::Never);
    assert!(!asks_for_scopes(source.kind()));
    let Some(Err(RenewalFailure::NeedsAttention(error))) = block_on(source.obtain(ScopeSet::NONE))
    else {
        panic!("a pasted token is supplied by the user only");
    };
    assert_eq!(error.code(), PASTE_NEEDED);
}

#[test]
fn only_a_service_account_and_a_google_sign_in_ask_for_scopes() {
    covers!("CON-013", "CON-050");
    assert!(asks_for_scopes(CredentialKind::ServiceAccountKey));
    assert!(asks_for_scopes(CredentialKind::GoogleSignIn));
    assert!(!asks_for_scopes(CredentialKind::Gcloud));
    assert!(!asks_for_scopes(CredentialKind::PastedToken));
}

const LINUX_GCLOUD: &str = "/home/someone/google-cloud-sdk/bin/gcloud";

/// A Linux system with `gcloud` in the user's home folder, confirmed by the user.
fn gcloud(process: &FakeProcess) -> ConfirmedLocation {
    let at = ProgramLocation::new(HostSystem::Linux, LINUX_GCLOUD).unwrap();
    let mine = EntryFacts {
        owner: Owner::User,
        writable_by_everyone: false,
        writable_by_group: false,
    };
    let root = EntryFacts {
        owner: Owner::Root,
        ..mine
    };
    process.put_file(
        at.as_str(),
        LocationFacts {
            real_path: at.clone(),
            ownership: Some((mine, vec![mine, mine, mine, root, root])),
            fingerprint: Fingerprint {
                owner: Some(1000),
                mode: 0o755,
                size: 4096,
                modified: Some(1),
            },
        },
    );
    let examined = block_on(examine(process, at.clone())).unwrap().unwrap();
    process.script(
        VERSION_ARGS,
        Some(0),
        br#"{"Google Cloud SDK": "500.0.0"}"#,
        b"",
    );
    block_on(confirm(process, &examined, at.as_str()))
        .unwrap()
        .unwrap()
}

fn gcloud_source(principal: Principal) -> (FakeProcess, FakeHttpClient, FakeClock, GcloudSource) {
    let process = FakeProcess::new();
    let location = gcloud(&process);
    let http = FakeHttpClient::new(EgressPolicy::fixed());
    let clock = clock();
    let source = GcloudSource::new(
        Arc::new(process.clone()),
        Arc::new(clock.clone()),
        Arc::new(http.clone()),
        location,
        principal,
    );
    (process, http, clock, source)
}

#[test]
fn a_gcloud_token_is_printed_then_its_expiry_and_account_are_asked_once() {
    covers!("CON-021", "CON-023", "SEC-024");
    let (process, http, clock, source) = gcloud_source(Principal::Unknown);
    process.script(PRINT_TOKEN_ARGS, Some(0), b"tok-printed\n", b"");
    http.respond(answer(
        200,
        r#"{"expires_in":1800,"email":"someone@example.com"}"#,
        None,
    ));
    let Obtained::Token(obtained) = block_on(source.obtain(ScopeSet::NONE)).unwrap().unwrap()
    else {
        panic!("a printed token waits for nothing");
    };
    assert_eq!(obtained.token.expose(), b"tok-printed");
    assert_eq!(
        obtained.deadline,
        clock.monotonic().saturating_add(Duration::from_secs(1800))
    );
    assert_eq!(source.renewal(), Renewal::Gcloud);
    assert_eq!(
        source.account(),
        Account::Known(String::from("someone@example.com"))
    );
    // The first address named for an unknown principal is offered, not taken.
    assert_eq!(
        source.offered_principal().as_deref(),
        Some("someone@example.com")
    );
    let sent = http.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].headers()[1].value(), b"Bearer tok-printed");
    assert_eq!(process.runs().len(), 2, "the version check and one print");

    // Without an answer the token lives 45 minutes from when it was printed.
    process.script(PRINT_TOKEN_ARGS, Some(0), b"tok-again\n", b"");
    let Obtained::Token(obtained) = block_on(source.obtain(ScopeSet::NONE)).unwrap().unwrap()
    else {
        panic!("a printed token waits for nothing");
    };
    assert_eq!(
        obtained.deadline,
        clock.monotonic().saturating_add(UNLEARNED_LIFETIME)
    );
}

#[test]
fn a_gcloud_token_of_another_or_an_unconfirmed_account_is_not_used() {
    covers!("CON-021", "CON-053", "CON-101");
    let principal = Principal::Known(String::from("someone@example.com"));
    let (process, http, _, source) = gcloud_source(principal);
    process.script(PRINT_TOKEN_ARGS, Some(0), b"tok-other\n", b"");
    http.respond(answer(
        200,
        r#"{"expires_in":1800,"email":"other@example.com"}"#,
        None,
    ));
    let Some(Err(RenewalFailure::NeedsAttention(error))) = block_on(source.obtain(ScopeSet::NONE))
    else {
        panic!("another account's token is not used");
    };
    assert_eq!(error.code(), ACCOUNT_MISMATCH);
    assert_eq!(
        source.mismatch(),
        Some((
            String::from("someone@example.com"),
            String::from("other@example.com")
        ))
    );
    assert!(!format!("{error:?}").contains("example.com"));
    process.script(PRINT_TOKEN_ARGS, Some(0), b"tok-unknown\n", b"");
    let Some(Err(RenewalFailure::NeedsAttention(error))) = block_on(source.obtain(ScopeSet::NONE))
    else {
        panic!("a token whose account is unknown is not used for a known principal");
    };
    assert_eq!(error.code(), ACCOUNT_NOT_CONFIRMED);
}

#[test]
fn a_signed_out_gcloud_needs_attention_and_nothing_is_asked() {
    covers!("CON-022", "CON-053");
    let (process, http, _, source) = gcloud_source(Principal::Unknown);
    process.script(PRINT_TOKEN_ARGS, Some(1), b"", b"");
    let Some(Err(RenewalFailure::NeedsAttention(error))) = block_on(source.obtain(ScopeSet::NONE))
    else {
        panic!("a signed-out gcloud needs attention");
    };
    assert_eq!(error.code().as_str(), "auth.gcloud.not_signed_in");
    assert!(http.sent().is_empty());
}

#[test]
fn a_key_the_signer_no_longer_holds_needs_the_credential_again_and_other_failures_are_retried() {
    // On the web a reload, or the release of a removed connection's key, leaves the signer
    // without the key: signing again cannot succeed, so the connection needs attention, and the
    // engine asks for the credential again (SEC-076, CON-127). Any other signing failure may be
    // tried again (CON-051).
    covers!("SEC-076", "CON-053");
    let rig = rig();
    rig.signer
        .fail_next_sign(firecraft_ports::keys::key_not_held());
    match failure(&rig) {
        RenewalFailure::NeedsAttention(error) => {
            assert_eq!(error.code(), firecraft_ports::KEY_NOT_HELD);
        }
        other @ RenewalFailure::Other(_) => panic!("{other:?}"),
    }
    rig.signer.fail_next_sign(Error::new(
        Category::Internal,
        error_code!("test.signer.failed"),
    ));
    assert!(matches!(failure(&rig), RenewalFailure::Other(_)));
    assert!(rig.http.sent().is_empty());
}
