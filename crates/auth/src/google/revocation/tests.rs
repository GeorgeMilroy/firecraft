use std::time::Duration;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeClock, FakeHttpClient, ScriptedResponse};
use firecraft_ports::{BoxFuture, Clock, HttpClient, HttpRequest, HttpResponse, Method};
use firecraft_testkit::covers;

use super::{
    CredentialDrop, RevocationDecision, RevocationOutcome, read_revocation_answer,
    revocation_decision, revocation_request, revoke,
};
use crate::google::exchange::RefreshToken;
use crate::test_support::{run, run_advancing, secret};

/// An endpoint that never answers.
struct Silent;

impl HttpClient for Silent {
    fn send(&self, _: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(std::future::pending())
    }
}

fn token() -> RefreshToken {
    RefreshToken::from_secret(secret("1//made-up-refresh")).unwrap()
}

#[test]
fn the_token_goes_in_the_form_body_and_never_in_the_address() {
    covers!("CON-106", "SEC-024");
    let request = revocation_request(&token()).unwrap();
    assert_eq!(request.method(), Method::Post);
    assert_eq!(
        request.url().as_str(),
        "https://oauth2.googleapis.com/revoke"
    );
    assert_eq!(request.url().query(), None);
    assert_eq!(request.body(), b"token=1%2F%2Fmade-up-refresh");
    let headers: Vec<&str> = request
        .headers()
        .iter()
        .map(|header| header.name())
        .collect();
    assert_eq!(headers, ["content-type"]);
}

#[test]
fn only_success_confirms_a_revocation() {
    covers!("CON-106");
    assert_eq!(read_revocation_answer(200), RevocationOutcome::Confirmed);
    for status in [204, 400, 401, 500, 503] {
        assert_eq!(
            read_revocation_answer(status),
            RevocationOutcome::NotConfirmed
        );
    }
    let http = FakeHttpClient::default();
    // A clock that is never advanced: only the answer can end these.
    let clock = FakeClock::default();
    http.respond(ScriptedResponse::new(200));
    assert_eq!(
        run(revoke(&http, &clock, &token())),
        RevocationOutcome::Confirmed
    );
    http.respond(ScriptedResponse::new(400).with_chunk(br#"{"error":"invalid_token"}"#.to_vec()));
    assert_eq!(
        run(revoke(&http, &clock, &token())),
        RevocationOutcome::NotConfirmed
    );
    http.faults().fail_next(
        FakeHttpClient::SEND,
        Error::new(Category::Network, error_code!("test.offline")),
    );
    assert_eq!(
        run(revoke(&http, &clock, &token())),
        RevocationOutcome::NotConfirmed
    );
}

#[test]
fn a_revocation_without_an_answer_in_ten_seconds_is_not_confirmed() {
    covers!("CON-106");
    let clock = FakeClock::default();
    assert_eq!(
        run_advancing(&clock, revoke(&Silent, &clock, &token())),
        RevocationOutcome::NotConfirmed
    );
    // Given up when the ten seconds were over, and not before.
    assert_eq!(
        clock
            .monotonic()
            .saturating_duration_since(firecraft_model::MonotonicTime::ORIGIN),
        Duration::from_secs(10)
    );
    assert_eq!(super::REVOCATION_TIME_LIMIT, Duration::from_secs(10));
}

#[test]
fn only_signing_out_revokes_and_not_after_google_ended_the_grant() {
    covers!("CON-106", "CON-132", "CON-135");
    assert_eq!(
        revocation_decision(CredentialDrop::SignOut, false),
        RevocationDecision::Revoke
    );
    assert_eq!(
        revocation_decision(CredentialDrop::SignOut, true),
        RevocationDecision::AlreadyEndedByGoogle
    );
    for drop in [
        CredentialDrop::ConnectionRemoved,
        CredentialDrop::ReplacedToAddScope,
        CredentialDrop::ReplacedBySecondSignIn,
        CredentialDrop::NewAccountDeclined,
        CredentialDrop::EarlierGrantKept,
        CredentialDrop::DataCleared,
    ] {
        for ended in [false, true] {
            assert_eq!(
                revocation_decision(drop, ended),
                RevocationDecision::DeleteWithoutRevoking,
                "{drop:?}"
            );
        }
    }
}
