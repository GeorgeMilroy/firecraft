//! A Google sign-in of a Desktop client through the desktop adapters (QA-057): the sequence of
//! `firecraft-auth` with the real loopback listener and the routed HTTP adapter, against the
//! stand-ins of Google's page, the token endpoint and the browser. No browser is opened and no
//! host but loopback is reached: the stand-in browser is the `Opener`, and the token endpoint's
//! host is routed to its stand-in.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test code; a failed assumption fails the test"
)]

use std::time::Duration;

use firecraft_auth::google::{
    AccountStanding, ExchangeFailure, GrantEndCause, OAuthClient, RefreshOutcome, RefreshToken,
    RenewalFailure, RevocationOutcome, ServiceSelection, SignInFailure, SignInFailureKind,
    SignInGate, SignInMode, SignInPorts, SignInRequest, SignedIn, read_renewal_answer,
    refresh_request, revoke, sign_in,
};
use firecraft_model::{SecretBytes, UtcTime};
use firecraft_platform_native::{NativeHttpClient, NativeLocalListener, OsRandom, SystemClock};
use firecraft_ports::fakes::FakeClock;
use firecraft_ports::routing::EgressRecord;
use firecraft_ports::{
    Clock, DestinationClass, EgressPolicy, HttpClient, HttpRequest, Method, Url,
};
use firecraft_testkit::covers;
use firecraft_testkit::standins::browser::{Hostile, Reply, StandInBrowser, Visit};
use firecraft_testkit::standins::oauth::OAuth;
use firecraft_testkit::standins::signin::{
    self, CLIENT_ID, CLIENT_SECRET, CodeAnswer, EMAIL, RefreshAnswer, RevokeAnswer, SUBJECT,
};
use firecraft_testkit::standins::{assert_only_allowed_hosts, assert_only_allowed_names};
use sha2::{Digest as _, Sha256};

/// Runs `work` while letting the fake `clock` jump: every tenth of a second of real time, the
/// clock moves on to the deadline of its nearest sleep, so that five minutes pass at once while
/// the real loopback I/O of `work` goes on as it is.
async fn with_jumping_clock<T>(clock: &FakeClock, work: impl Future<Output = T>) -> T {
    let jumping = async {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if let Some(nearest) = clock.nearest_sleeper() {
                clock.advance(nearest);
            }
        }
    };
    tokio::select! {
        output = work => output,
        () = jumping => unreachable!("the clock jumps for as long as it is polled"),
    }
}

struct Rig {
    oauth: OAuth,
    browser: StandInBrowser,
    http: NativeHttpClient,
    record: EgressRecord,
    client: OAuthClient,
}

impl Rig {
    fn new() -> Self {
        let oauth = OAuth::start().unwrap();
        let browser = StandInBrowser::new(oauth.sign_in());
        let (http, record) =
            NativeHttpClient::routed(EgressPolicy::fixed(), oauth.routing().unwrap()).unwrap();
        Self {
            oauth,
            browser,
            http,
            record,
            client: client(CLIENT_SECRET),
        }
    }

    async fn sign_in_with(
        &self,
        clock: &dyn Clock,
        mode: SignInMode,
    ) -> Result<SignedIn, SignInFailure> {
        let listener = NativeLocalListener::new();
        let ports = SignInPorts {
            listener: &listener,
            opener: &self.browser,
            http: &self.http,
            clock,
            random: &OsRandom,
        };
        let request = SignInRequest {
            client: &self.client,
            scopes: ServiceSelection::projects_only().requested(),
            mode,
            held: &[],
        };
        sign_in(ports, request, SignInGate::default().begin()).await
    }

    async fn sign_in(&self) -> Result<SignedIn, SignInFailure> {
        self.sign_in_with(&SystemClock::new(), SignInMode::First)
            .await
    }

    fn visit(&self) -> Visit {
        let visits = self.browser.visits();
        assert_eq!(visits.len(), 1, "{visits:?}");
        visits[0].clone()
    }

    /// Nothing secret in the record, in what the stand-in received, or in `shown`.
    fn assert_nothing_secret(&self, shown: &str) {
        let entries = self.record.entries();
        assert_only_allowed_hosts(&EgressPolicy::fixed(), &entries);
        assert_only_allowed_names(&entries);
        assert!(
            entries
                .iter()
                .all(|entry| entry.host == "oauth2.googleapis.com" && entry.query.is_empty()),
            "{entries:?}"
        );
        let received = format!("{:?}", self.oauth.received());
        let state = self
            .browser
            .visits()
            .iter()
            .filter_map(|visit| visit.authorization.as_ref().map(|page| page.state.clone()))
            .collect::<Vec<_>>();
        for text in [&received, shown] {
            for secret in [
                "standin-code",
                "standin-refresh",
                "standin-access",
                CLIENT_SECRET,
            ] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
            for state in &state {
                assert!(!text.contains(state.as_str()), "the state in {text}");
            }
        }
    }
}

fn client(secret: &str) -> OAuthClient {
    OAuthClient::typed(
        String::from("Stand-in client"),
        CLIENT_ID,
        SecretBytes::new(secret.as_bytes().to_vec()),
    )
    .unwrap()
}

fn failure(outcome: Result<SignedIn, SignInFailure>) -> SignInFailure {
    match outcome {
        Ok(signed_in) => panic!("signed in: {signed_in:?}"),
        Err(failure) => failure,
    }
}

fn refresh_token(signed_in: &SignedIn) -> &RefreshToken {
    let RefreshOutcome::New(token) = &signed_in.refresh else {
        panic!("no new refresh token");
    };
    token
}

#[tokio::test]
async fn a_sign_in_reaches_only_the_token_endpoint_and_loopback_and_shows_no_secret() {
    covers!(C: "CON-080", "SEC-012", "SEC-127", "SEC-090", "CON-131");
    let rig = Rig::new();
    let signed_in = rig.sign_in().await.unwrap();
    assert_eq!(signed_in.account.sub().stored_form(), SUBJECT);
    assert_eq!(signed_in.account.address().unwrap().shown(), EMAIL);
    assert_eq!(signed_in.unexpected_requests, 0);
    assert!(matches!(signed_in.standing, AccountStanding::New));
    assert!(signed_in.granted.lists_projects());
    let visit = rig.visit();
    let page = visit.authorization.as_ref().unwrap();
    assert_eq!(
        page.names,
        [
            "client_id",
            "redirect_uri",
            "response_type",
            "scope",
            "code_challenge",
            "code_challenge_method",
            "state"
        ]
    );
    assert_eq!(visit.answer_status, Some(200));
    // One exchange, at the token endpoint, and nothing else left the machine.
    let received = rig.oauth.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].target, "/token");
    assert_eq!(rig.record.entries().len(), 1);
    rig.assert_nothing_secret(&format!("{signed_in:?}"));
}

#[tokio::test]
async fn hostile_requests_first_are_answered_and_counted_and_the_real_answer_completes() {
    covers!(C: "SEC-127");
    let rig = Rig::new();
    let hostile = [
        Hostile::OtherState,
        Hostile::CodeWithoutState,
        Hostile::StateTwice,
        Hostile::CodeAndErrorOtherState,
        Hostile::WrongHost,
        Hostile::WrongMethod,
        Hostile::WrongPath,
        Hostile::NamingNothing,
        Hostile::Silent,
    ];
    rig.browser.send_first(&hostile);
    rig.browser.send_again_after();
    let signed_in = rig.sign_in().await.unwrap();
    // The four that name the parameters at `/` without being the answer are counted; the rest
    // are not found.
    assert_eq!(signed_in.unexpected_requests, 4);
    let visit = rig.visit();
    let statuses: Vec<_> = visit
        .hostile_statuses
        .iter()
        .map(|(_, status)| *status)
        .collect();
    assert_eq!(
        statuses,
        [
            Some(400),
            Some(400),
            Some(400),
            Some(400),
            Some(404),
            Some(404),
            Some(404),
            Some(404),
            None
        ]
    );
    assert_eq!(visit.answer_status, Some(200));
    // Once the answer came, the listener is closed: the same request again finds nobody.
    assert_eq!(visit.closed_after, Some(true));
    assert_eq!(rig.oauth.received().len(), 1);
    rig.assert_nothing_secret(&format!("{signed_in:?}"));
}

#[tokio::test]
async fn a_crowd_of_silent_connections_turns_one_more_away_and_cannot_hold_the_listener() {
    covers!(C: "SEC-127");
    let rig = Rig::new();
    rig.browser.send_first(&[Hostile::Crowd]);
    let signed_in = rig.sign_in().await.unwrap();
    assert_eq!(signed_in.unexpected_requests, 0);
    let visit = rig.visit();
    assert_eq!(visit.crowd_turned_away, Some(true));
    assert_eq!(visit.answer_status, Some(200));
}

#[tokio::test]
async fn each_answer_that_is_not_a_code_ends_the_wait_without_an_exchange() {
    covers!(C: "SEC-127", "CON-080", "SEC-128");
    for (reply, expected) in [
        (Reply::Decline, "refused"),
        (Reply::Error("temporarily_unavailable"), "google"),
        (Reply::CodeAndError, "unusable"),
    ] {
        let rig = Rig::new();
        rig.browser.reply_with(reply);
        let failure = failure(rig.sign_in().await);
        let kind = match &failure.kind {
            SignInFailureKind::RefusedByUser => "refused",
            SignInFailureKind::GoogleError(code) => {
                assert_eq!(code.shown(), "temporarily_unavailable");
                "google"
            }
            SignInFailureKind::UnusableAnswer => "unusable",
            other => panic!("{other:?}"),
        };
        assert_eq!(kind, expected);
        assert_eq!(rig.visit().answer_status, Some(400));
        assert!(rig.oauth.received().is_empty());
        rig.assert_nothing_secret(&format!("{failure:?} {}", failure.to_error()));
    }
}

#[tokio::test]
async fn with_no_answer_the_wait_ends_after_five_minutes_of_the_test_clock() {
    covers!(C: "SEC-127", "CON-080");
    let rig = Rig::new();
    rig.browser.reply_with(Reply::Nothing);
    rig.browser.send_first(&[Hostile::OtherState]);
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_800_000_000_000));
    let failure =
        failure(with_jumping_clock(&clock, rig.sign_in_with(&clock, SignInMode::First)).await);
    assert!(matches!(failure.kind, SignInFailureKind::TimedOut));
    assert_eq!(failure.unexpected_requests, 1);
    assert!(rig.oauth.received().is_empty());
}

#[tokio::test]
async fn a_browser_that_cannot_be_opened_ends_the_sign_in_and_sends_nothing() {
    covers!(C: "CON-080", "SEC-011");
    let rig = Rig::new();
    rig.browser.fail_to_open();
    let failure = failure(rig.sign_in().await);
    assert!(matches!(failure.kind, SignInFailureKind::BrowserNotOpened));
    assert!(rig.browser.visits().is_empty());
    assert!(rig.record.entries().is_empty());
}

#[tokio::test]
async fn each_exchange_answer_the_rows_refuse_leaves_no_account() {
    covers!(C: "CON-131", "CON-080");
    for (answer, expected) in [
        (CodeAnswer::NoRefreshToken, "refresh"),
        (CodeAnswer::NoIdToken, "id"),
        (CodeAnswer::NoSubject, "sub"),
        (CodeAnswer::RepeatedMember, "repeated"),
        (CodeAnswer::ServerError, "unavailable"),
    ] {
        let rig = Rig::new();
        rig.oauth.sign_in().answer_codes_with(answer);
        let failure = failure(rig.sign_in().await);
        let SignInFailureKind::Exchange(exchange) = &failure.kind else {
            panic!("{failure:?}");
        };
        let kind = match exchange {
            ExchangeFailure::MissingRefreshToken => "refresh",
            ExchangeFailure::MissingIdToken => "id",
            ExchangeFailure::InvalidSubject => "sub",
            ExchangeFailure::RepeatedMember => "repeated",
            ExchangeFailure::Unavailable { .. } => "unavailable",
            other => panic!("{other:?}"),
        };
        assert_eq!(kind, expected, "{answer:?}");
        rig.assert_nothing_secret(&format!("{failure:?} {}", failure.to_error()));
    }
}

#[tokio::test]
async fn the_token_endpoint_refuses_a_wrong_secret() {
    covers!(C: "CON-080", "SEC-012");
    let mut rig = Rig::new();
    rig.client = client("another-secret");
    let failure = failure(rig.sign_in().await);
    assert!(
        matches!(
            failure.kind,
            SignInFailureKind::Exchange(ExchangeFailure::ClientRefused)
        ),
        "{failure:?}"
    );
    rig.assert_nothing_secret(&format!("{failure:?}"));
}

#[tokio::test]
async fn a_refresh_renews_rotates_and_reads_every_refusal() {
    covers!(C: "CON-130", "CON-051", "CON-053");
    let rig = Rig::new();
    let signed_in = rig.sign_in().await.unwrap();
    let token = refresh_token(&signed_in);
    let desk = rig.oauth.sign_in();
    let renew = |answer: RefreshAnswer| {
        desk.answer_refreshes_with(answer);
        let request = refresh_request(&rig.client, token).unwrap();
        let http = &rig.http;
        async move {
            let response = http.send(request).await.unwrap();
            let status = response.status;
            let body = response.read_secret(64 * 1024).await.unwrap();
            read_renewal_answer(status, body.expose())
        }
    };
    assert!(renew(RefreshAnswer::Token).await.is_ok());
    assert!(renew(RefreshAnswer::TokenAndRefreshToken).await.is_ok());
    assert!(matches!(
        renew(RefreshAnswer::InvalidGrant).await,
        Err(RenewalFailure::GrantEnded(GrantEndCause::NotNamed))
    ));
    assert!(matches!(
        renew(RefreshAnswer::InvalidRapt).await,
        Err(RenewalFailure::GrantEnded(
            GrantEndCause::OrganizationRequiresSignIn
        ))
    ));
    assert!(matches!(
        renew(RefreshAnswer::InvalidClient).await,
        Err(RenewalFailure::ClientRefused(_))
    ));
    assert!(matches!(
        renew(RefreshAnswer::UnauthorizedClient).await,
        Err(RenewalFailure::ClientRefused(_))
    ));
    assert!(matches!(
        renew(RefreshAnswer::ServerError).await,
        Err(RenewalFailure::Transient { status: Some(503) })
    ));
    rig.assert_nothing_secret("");
}

#[tokio::test]
async fn revocation_is_confirmed_only_by_a_200_and_a_silent_endpoint_does_not_hold_it() {
    covers!(C: "CON-106");
    let rig = Rig::new();
    let signed_in = rig.sign_in().await.unwrap();
    let token = refresh_token(&signed_in);
    let desk = rig.oauth.sign_in();
    desk.answer_revocations_with(RevokeAnswer::InvalidToken);
    assert_eq!(
        revoke(&rig.http, &SystemClock::new(), token).await,
        RevocationOutcome::NotConfirmed
    );
    desk.answer_revocations_with(RevokeAnswer::NoAnswer);
    let started = std::time::Instant::now();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(0));
    assert_eq!(
        with_jumping_clock(&clock, revoke(&rig.http, &clock, token)).await,
        RevocationOutcome::NotConfirmed
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    desk.answer_revocations_with(RevokeAnswer::AsGoogle);
    assert_eq!(
        revoke(&rig.http, &SystemClock::new(), token).await,
        RevocationOutcome::Confirmed
    );
    assert!(desk.live_refresh_tokens().is_empty());
    assert_eq!(desk.revocations(), 1);
    // A token Google no longer holds is not confirmed (KC-389).
    assert_eq!(
        revoke(&rig.http, &SystemClock::new(), token).await,
        RevocationOutcome::NotConfirmed
    );
    rig.assert_nothing_secret("");
}

#[test]
fn every_recorded_answer_of_the_sign_in_cites_the_register() {
    covers!("QA-057");
    let register = include_str!("../../../docs/research/knowledge-register.md");
    for answer in signin::recorded::all() {
        assert_eq!(
            firecraft_testkit::standins::citation_problem(register, answer.source, false),
            None,
            "{answer:?}"
        );
    }
}

/// What the stand-in's token endpoint answers to an exchange: its status and body.
async fn exchange_by_hand(rig: &Rig, code: &str, verifier: &str, redirect: &str) -> (u16, String) {
    let body = format!(
        "client_id={CLIENT_ID}&client_secret={CLIENT_SECRET}&code={code}&code_verifier={verifier}\
         &grant_type=authorization_code&redirect_uri={}",
        redirect.replace(':', "%3A").replace('/', "%2F")
    );
    let request = HttpRequest::new(
        DestinationClass::RealProject,
        Method::Post,
        Url::parse("https://oauth2.googleapis.com/token").unwrap(),
    )
    .unwrap()
    .with_header("content-type", "application/x-www-form-urlencoded")
    .unwrap()
    .with_body(body.into_bytes());
    let response = rig.http.send(request).await.unwrap();
    let status = response.status;
    let body = response.read_secret(64 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(body.expose()).into_owned())
}

#[tokio::test]
async fn the_stand_in_exchanges_a_code_once_with_its_verifier_and_redirect_address() {
    covers!(C: "QA-057", "SEC-012");
    let rig = Rig::new();
    let verifier = "v".repeat(43);
    let challenge = {
        use base64::Engine as _;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
    };
    let redirect = "http://127.0.0.1:50000";
    let address = |challenge: &str| {
        Url::parse_with_params(
            signin::AUTHORIZATION_ENDPOINT,
            [
                ("client_id", CLIENT_ID),
                ("redirect_uri", redirect),
                ("response_type", "code"),
                ("scope", "openid email"),
                ("code_challenge", challenge),
                ("code_challenge_method", "S256"),
                ("state", "s"),
            ],
        )
        .unwrap()
    };
    let desk = rig.oauth.sign_in();
    let (_, code) = desk.authorize(&address(&challenge)).unwrap();
    let wrong = "w".repeat(43);
    assert_eq!(exchange_by_hand(&rig, &code, &wrong, redirect).await.0, 400);
    // A code is spent by its first exchange, even a refused one.
    assert_eq!(
        exchange_by_hand(&rig, &code, &verifier, redirect).await.0,
        400
    );
    let (_, code) = desk.authorize(&address(&challenge)).unwrap();
    let other = "http://127.0.0.1:50001";
    assert_eq!(exchange_by_hand(&rig, &code, &verifier, other).await.0, 400);
    let (_, code) = desk.authorize(&address(&challenge)).unwrap();
    let (status, body) = exchange_by_hand(&rig, &code, &verifier, redirect).await;
    assert_eq!(status, 200);
    assert!(body.contains("\"refresh_token\"") && body.contains("\"id_token\""));
    assert_eq!(
        exchange_by_hand(&rig, &code, &verifier, redirect).await.0,
        400
    );
    // Google's page refuses what FireCraft must never send (KC-360, KC-364, KC-004).
    let plain = Url::parse(&address(&challenge).as_str().replace("S256", "plain")).unwrap();
    assert!(desk.authorize(&plain).is_err());
    let path = Url::parse(
        &address(&challenge)
            .as_str()
            .replace("50000", "50000%2Fcallback"),
    )
    .unwrap();
    assert!(desk.authorize(&path).is_err());
}
