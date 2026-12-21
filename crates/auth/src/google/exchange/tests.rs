use std::time::Duration;

use firecraft_model::SecretBytes;
use firecraft_ports::Method;
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    AuthorizationCode, ExchangeFailure, RefreshToken, Subject, exchange_request,
    read_exchange_answer,
};
use crate::google::client::OAuthClient;
use crate::google::request::{RedirectAddress, new_sign_in_secrets};
use crate::google::scopes::SignInService;
use crate::test_support::secret;

/// A made-up ID token: a header, `payload` in base64url, and a signature nobody checks.
pub(crate) fn id_token(payload: &str) -> String {
    let mut encoded = Vec::new();
    crate::base64::encode_url_safe(payload.as_bytes(), &mut encoded);
    format!(
        "eyJhbGciOiJSUzI1NiJ9.{}.not-a-signature",
        String::from_utf8(encoded).unwrap()
    )
}

/// The payload of a made-up ID token for `sub` and `email`.
pub(crate) fn payload(sub: &str, email: &str) -> String {
    format!(
        r#"{{"iss":"https://accounts.google.com","aud":"client.invalid","sub":"{sub}","email":"{email}","email_verified":true,"iat":1,"exp":2}}"#
    )
}

/// An exchange answer with these members, written as Google writes them (KC-366).
pub(crate) fn answer(members: &[(&str, &str)]) -> String {
    let inner: Vec<String> = members
        .iter()
        .map(|(name, value)| format!(r#""{name}":{value}"#))
        .collect();
    format!("{{{}}}", inner.join(","))
}

fn quoted(text: &str) -> String {
    format!("\"{text}\"")
}

pub(crate) fn full_answer(sub: &str) -> String {
    answer(&[
        ("access_token", &quoted("made-up-access")),
        ("expires_in", "3599"),
        ("token_type", &quoted("Bearer")),
        (
            "scope",
            &quoted("openid https://www.googleapis.com/auth/firebase.readonly"),
        ),
        ("refresh_token", &quoted("1//made-up-refresh")),
        (
            "id_token",
            &quoted(&id_token(&payload(sub, "user@example.com"))),
        ),
        ("unknown_member", "{\"ignored\":[1,2]}"),
    ])
}

#[test]
fn a_full_answer_gives_the_tokens_the_scopes_and_who_signed_in() {
    covers!("CON-131", "CON-105");
    let exchanged =
        read_exchange_answer(200, full_answer("10769150350006150715113082367").as_bytes()).unwrap();
    assert_eq!(exchanged.access.token.expose(), b"made-up-access");
    assert_eq!(exchanged.access.lifetime, Duration::from_secs(3599));
    assert_eq!(
        exchanged.refresh.as_ref().unwrap().expose(),
        b"1//made-up-refresh"
    );
    assert!(exchanged.granted.covers(SignInService::Projects));
    assert!(!exchanged.granted.covers(SignInService::Firestore));
    assert_eq!(
        exchanged.account.sub().stored_form(),
        "10769150350006150715113082367"
    );
    assert_eq!(
        exchanged.account.address().unwrap().shown(),
        "user@example.com"
    );
    let shown = format!("{exchanged:?}");
    for secret in ["made-up", "1076915035", "user@example.com"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn a_lifetime_above_twelve_hours_is_cut_to_twelve() {
    covers!("CON-050");
    let body = full_answer("1").replace("3599", "86400");
    let exchanged = read_exchange_answer(200, body.as_bytes()).unwrap();
    assert_eq!(exchanged.access.lifetime, Duration::from_secs(12 * 3600));
}

#[test]
fn each_missing_part_is_refused_with_its_own_reason() {
    covers!("CON-131", "SEC-061");
    let without = |name: &str| {
        full_answer("1")
            .split(',')
            .filter(|member| !member.contains(&format!("\"{name}\"")))
            .collect::<Vec<_>>()
            .join(",")
    };
    // A missing refresh token is read here; whether it refuses depends on the kind of sign-in.
    assert!(
        read_exchange_answer(200, without("refresh_token").as_bytes())
            .unwrap()
            .refresh
            .is_none()
    );
    let cases: Vec<(String, ExchangeFailure)> = vec![
        (
            full_answer("1").replace("\"Bearer\"", "\"MAC\""),
            ExchangeFailure::NotBearer,
        ),
        (without("token_type"), ExchangeFailure::NotBearer),
        (without("id_token"), ExchangeFailure::MissingIdToken),
        (
            full_answer("1").replace(&id_token(&payload("1", "user@example.com")), "a.b"),
            ExchangeFailure::MissingIdToken,
        ),
        (
            answer(&[
                ("access_token", "\"t\""),
                ("expires_in", "1"),
                ("token_type", "\"Bearer\""),
                ("id_token", &quoted(&id_token("[1]"))),
            ]),
            ExchangeFailure::MissingIdToken,
        ),
        (full_answer(""), ExchangeFailure::InvalidSubject),
        (full_answer("has space"), ExchangeFailure::InvalidSubject),
        (
            full_answer(&"1".repeat(256)),
            ExchangeFailure::InvalidSubject,
        ),
        (
            full_answer("1").replace(
                &id_token(&payload("1", "user@example.com")),
                &id_token(r#"{"email":"a@example.com"}"#),
            ),
            ExchangeFailure::InvalidSubject,
        ),
        (
            full_answer("1").replace(
                &id_token(&payload("1", "user@example.com")),
                &id_token(r#"{"sub":"1","sub":"2"}"#),
            ),
            ExchangeFailure::RepeatedMember,
        ),
        (
            full_answer("1").replace("\"unknown_member\"", "\"access_token\""),
            ExchangeFailure::RepeatedMember,
        ),
        (without("access_token"), ExchangeFailure::Malformed),
        (without("expires_in"), ExchangeFailure::Malformed),
        (String::from("not json"), ExchangeFailure::Malformed),
        (String::from("[]"), ExchangeFailure::Malformed),
    ];
    for (body, expected) in cases {
        assert_eq!(
            read_exchange_answer(200, body.as_bytes()).unwrap_err(),
            expected,
            "{body}"
        );
    }
    let large = format!("{}{}", full_answer("1"), " ".repeat(64 * 1024));
    assert_eq!(
        read_exchange_answer(200, large.as_bytes()).unwrap_err(),
        ExchangeFailure::Malformed
    );
}

#[test]
fn a_refusal_of_the_token_endpoint_is_classified_by_its_code_only() {
    covers!("CON-131", "ARC-051");
    let refused = read_exchange_answer(
        400,
        br#"{"error":"invalid_grant","error_description":"Bad Request"}"#,
    )
    .unwrap_err();
    let ExchangeFailure::Refused { code } = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code.shown(), "invalid_grant");
    assert_eq!(
        read_exchange_answer(401, br#"{"error":"invalid_client"}"#).unwrap_err(),
        ExchangeFailure::ClientRefused
    );
    let ExchangeFailure::Refused { code } =
        read_exchange_answer(400, b"{\"error\":\"odd\\u202Ecode\"}").unwrap_err()
    else {
        panic!("not a refusal");
    };
    assert_eq!(code.shown(), "odd\u{25A1}code");
    assert_eq!(
        read_exchange_answer(503, b"").unwrap_err(),
        ExchangeFailure::Unavailable { status: 503 }
    );
    assert_eq!(
        read_exchange_answer(400, b"<html>").unwrap_err(),
        ExchangeFailure::Unexpected { status: 400 }
    );
    assert_eq!(
        read_exchange_answer(302, b"").unwrap_err(),
        ExchangeFailure::Unexpected { status: 302 }
    );
}

#[test]
fn the_exchange_carries_every_secret_in_its_form_body_only() {
    covers!("CON-131", "SEC-024", "SEC-005");
    let client = OAuthClient::typed(
        String::from("Mine"),
        "1-example.apps.googleusercontent.invalid",
        secret("made-up+secret/1"),
    )
    .unwrap();
    let (verifier, _) =
        new_sign_in_secrets(&firecraft_ports::fakes::FakeRandom::with_seed(9)).unwrap();
    let code = AuthorizationCode::new(secret("4/made-up code")).unwrap();
    let request = exchange_request(&client, code, &verifier, RedirectAddress::new(5000)).unwrap();
    assert_eq!(request.method(), Method::Post);
    assert_eq!(
        request.url().as_str(),
        "https://oauth2.googleapis.com/token"
    );
    assert_eq!(request.url().query(), None);
    let headers: Vec<&str> = request
        .headers()
        .iter()
        .map(|header| header.name())
        .collect();
    assert_eq!(headers, ["content-type"]);
    let body = std::str::from_utf8(request.body()).unwrap().to_owned();
    let verifier_text = std::str::from_utf8(verifier.expose()).unwrap();
    assert_eq!(
        body,
        format!(
            "code=4%2Fmade-up%20code&code_verifier={verifier_text}\
             &client_id=1-example.apps.googleusercontent.invalid\
             &client_secret=made-up%2Bsecret%2F1&redirect_uri=http%3A%2F%2F127.0.0.1%3A5000\
             &grant_type=authorization_code"
        )
    );
    let shown = format!("{request:?}");
    assert!(!shown.contains("made-up"), "{shown}");
}

#[test]
fn a_subject_is_printable_ascii_without_a_space_and_shows_nowhere() {
    covers!("CON-131", "SEC-041");
    assert!(Subject::new(&"~".repeat(255)).is_some());
    for bad in ["", " ", "a b", "a\u{e9}", "a\u{7f}"] {
        assert!(Subject::new(bad).is_none(), "{bad:?}");
    }
    let sub = Subject::new("1234567890").unwrap();
    assert!(sub.same_account(&Subject::new("1234567890").unwrap()));
    assert!(!sub.same_account(&Subject::new("1234567891").unwrap()));
    assert!(!format!("{sub:?}").contains("123456"));
    assert!(RefreshToken::from_secret(SecretBytes::new(b"a b".to_vec())).is_none());
    assert!(AuthorizationCode::new(SecretBytes::new(Vec::new())).is_none());
}

/// A full exchange answer whose `refresh_token` member is `member`, written as JSON (`None`: no
/// such member).
fn exchange_with(member: Option<&str>) -> String {
    let token = quoted(&id_token(&payload("1234567890", "user@example.com")));
    let mut members = vec![
        ("access_token", "\"made-up-access\""),
        ("expires_in", "3599"),
        ("token_type", "\"Bearer\""),
        ("id_token", token.as_str()),
    ];
    if let Some(member) = member {
        members.push(("refresh_token", member));
    }
    answer(&members)
}

#[test]
fn an_answer_without_a_refresh_token_null_or_empty_carries_none() {
    covers!("CON-131", "CON-135");
    // An empty string carries no token: the sign-in's own rule for an absent one applies
    // (a first sign-in is refused, one more scope keeps the stored token).
    for member in [None, Some("null"), Some(r#""""#)] {
        let exchanged = read_exchange_answer(200, exchange_with(member).as_bytes()).unwrap();
        assert!(exchanged.refresh.is_none(), "{member:?}");
    }
}

#[test]
fn a_refresh_token_that_is_present_but_unusable_is_a_malformed_answer() {
    covers!("CON-131", "CON-135");
    let longest = format!("\"1//{}\"", "a".repeat(8 * 1024 - 3));
    let exchanged = read_exchange_answer(200, exchange_with(Some(&longest)).as_bytes()).unwrap();
    assert_eq!(exchanged.refresh.unwrap().expose().len(), 8 * 1024);

    let too_long = format!("\"1//{}\"", "a".repeat(8 * 1024 - 2));
    for member in [
        r#""1//has a space""#,
        r#""1//caf\u00e9""#,
        r#""1//tab\there""#,
        r#""1//made-up\u0000""#,
        too_long.as_str(),
        "5",
        "true",
        "{}",
        r#"["1//made-up"]"#,
    ] {
        // Not `MissingRefreshToken`, whose message sends the user to their Google Account, and
        // never a success that keeps the stored token while the new one is dropped.
        let failure =
            read_exchange_answer(200, exchange_with(Some(member)).as_bytes()).unwrap_err();
        assert_eq!(failure, ExchangeFailure::Malformed, "{member}");
        let error = failure.to_error();
        let shown = format!("{failure:?} {error} {error:?}");
        for part in ["1//", "space", "caf", "aaaa"] {
            assert!(!shown.contains(part), "{shown}");
        }
    }
}

proptest! {
    #![proptest_config(config(256))]

    /// Whatever the token endpoint answers, it is read or refused with one reason, never a
    /// panic; and an ID token's payload, whatever it holds, gives a valid `sub` or a refusal.
    #[test]
    fn any_answer_and_any_payload_is_read_or_refused(
        body in firecraft_testkit::property::json_value(4),
        claims in firecraft_testkit::property::json_value(3),
        status in prop::sample::select(vec![200_u16, 400, 401, 429, 500, 302]),
    ) {
        covers!(P: "CON-131", "SEC-061");
        let _ = read_exchange_answer(status, body.to_string().as_bytes());
        let with_payload = answer(&[
            ("access_token", "\"t\""),
            ("expires_in", "1"),
            ("token_type", "\"Bearer\""),
            ("id_token", &quoted(&id_token(&claims.to_string()))),
        ]);
        match read_exchange_answer(200, with_payload.as_bytes()) {
            Ok(exchanged) => {
                let sub = exchanged.account.sub().stored_form();
                prop_assert!(!sub.is_empty() && sub.len() <= 255);
                prop_assert!(sub.bytes().all(|byte| (0x21..=0x7e).contains(&byte)));
            }
            Err(failure) => prop_assert!(matches!(
                failure,
                ExchangeFailure::MissingIdToken
                    | ExchangeFailure::InvalidSubject
                    | ExchangeFailure::RepeatedMember
            )),
        }
    }

    /// Whatever string the answer's `refresh_token` is, the exchange either carries it whole or
    /// is refused: a non-empty `refresh_token` is never dropped from an answer that is used.
    #[test]
    fn a_refresh_token_of_any_text_is_carried_whole_or_refused(
        text in prop_oneof![
            firecraft_testkit::property::hostile_text(64),
            "[!-~]{1,64}",
            (8180_usize..8200).prop_map(|len| "a".repeat(len)),
        ],
    ) {
        covers!(P: "CON-131", "CON-135");
        let mut member = Vec::new();
        crate::json::write_string(&mut member, &text);
        let member = String::from_utf8(member).unwrap();
        match read_exchange_answer(200, exchange_with(Some(&member)).as_bytes()) {
            Ok(exchanged) => match exchanged.refresh {
                None => prop_assert!(text.is_empty()),
                Some(refresh) => prop_assert_eq!(refresh.expose(), text.as_bytes()),
            },
            Err(failure) => {
                prop_assert!(!text.is_empty());
                prop_assert_eq!(failure, ExchangeFailure::Malformed);
            }
        }
    }
}
