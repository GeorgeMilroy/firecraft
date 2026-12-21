use std::time::Duration;

use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    ClientRefusal, GrantEndCause, RenewalFailure, RenewalStep, read_renewal_answer, refresh_request,
};
use crate::google::client::OAuthClient;
use crate::google::exchange::RefreshToken;
use crate::test_support::secret;

fn client() -> OAuthClient {
    OAuthClient::typed(
        String::from("Mine"),
        "2-example.apps.googleusercontent.invalid",
        secret("made-up-secret"),
    )
    .unwrap()
}

#[test]
fn the_renewal_sends_the_recorded_client_and_the_token_in_its_form_body_only() {
    covers!("CON-131", "CON-133", "SEC-024");
    let token = RefreshToken::from_secret(secret("1//made-up/refresh")).unwrap();
    let request = refresh_request(&client(), &token).unwrap();
    assert_eq!(
        request.url().as_str(),
        "https://oauth2.googleapis.com/token"
    );
    assert_eq!(
        std::str::from_utf8(request.body()).unwrap(),
        "client_id=2-example.apps.googleusercontent.invalid&client_secret=made-up-secret\
         &grant_type=refresh_token&refresh_token=1%2F%2Fmade-up%2Frefresh"
    );
    assert!(!format!("{request:?}").contains("made-up"));
}

#[test]
fn a_token_without_a_new_refresh_token_is_ready_at_once() {
    covers!("CON-130", "CON-050");
    let renewal = read_renewal_answer(
        200,
        br#"{"access_token":"made-up-access","expires_in":99999,"token_type":"Bearer","scope":"openid"}"#,
    )
    .unwrap();
    assert!(renewal.granted().unwrap().has("openid"));
    let RenewalStep::Ready(issued) = renewal.into_step() else {
        panic!("a step to store");
    };
    assert_eq!(issued.token.expose(), b"made-up-access");
    assert_eq!(issued.lifetime, Duration::from_secs(12 * 3600));
}

#[test]
fn a_new_refresh_token_is_handed_over_before_the_access_token_can_be_used() {
    covers!("CON-135");
    let renewal = read_renewal_answer(
        200,
        br#"{"access_token":"made-up-access","expires_in":3599,"token_type":"Bearer","refresh_token":"1//made-up-new","refresh_token_expires_in":5}"#,
    )
    .unwrap();
    let RenewalStep::StoreFirst(rotated) = renewal.into_step() else {
        panic!("the new refresh token was not handed over");
    };
    let (refresh, pending) = rotated.hand_over();
    assert_eq!(refresh.expose(), b"1//made-up-new");
    assert_eq!(
        pending.stored(crate::test_support::TestKept).token.expose(),
        b"made-up-access"
    );
}

#[test]
fn googles_refusals_are_told_apart_by_their_documented_fields_only() {
    covers!("CON-130", "ARC-051");
    let cases: Vec<(u16, &[u8], RenewalFailure)> = vec![
        (
            400,
            br#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
            RenewalFailure::GrantEnded(GrantEndCause::NotNamed),
        ),
        (
            400,
            br#"{"error":"invalid_grant","error_description":"invalid_rapt"}"#,
            RenewalFailure::GrantEnded(GrantEndCause::NotNamed),
        ),
        (
            400,
            br#"{"error":"invalid_grant","error_subtype":"invalid_rapt"}"#,
            RenewalFailure::GrantEnded(GrantEndCause::OrganizationRequiresSignIn),
        ),
        (
            401,
            br#"{"error":"invalid_client"}"#,
            RenewalFailure::ClientRefused(ClientRefusal::InvalidClient),
        ),
        (
            400,
            br#"{"error":"unauthorized_client"}"#,
            RenewalFailure::ClientRefused(ClientRefusal::UnauthorizedClient),
        ),
        (500, b"", RenewalFailure::Transient { status: Some(500) }),
        (429, b"{}", RenewalFailure::Transient { status: Some(429) }),
        (400, b"<html>", RenewalFailure::Transient { status: Some(400) }),
        (403, br#"{"error":"x"}"#, RenewalFailure::Transient { status: Some(403) }),
        (200, b"{}", RenewalFailure::Transient { status: Some(200) }),
    ];
    for (status, body, expected) in cases {
        let failure = read_renewal_answer(status, body).unwrap_err();
        assert_eq!(failure, expected, "{status}");
        assert_eq!(
            failure.needs_attention(),
            !matches!(expected, RenewalFailure::Transient { .. })
        );
        let _ = failure.to_error();
    }
    let RenewalFailure::Refused { code } =
        read_renewal_answer(400, br#"{"error":"invalid_dpop_proof"}"#).unwrap_err()
    else {
        panic!("not kept as a code");
    };
    assert_eq!(code.shown(), "invalid_dpop_proof");
}

/// A renewal answer of Google's shape whose `refresh_token` member is `member`, written as JSON
/// (`None`: no such member).
fn renewal_with(member: Option<&str>) -> String {
    let refresh = member.map_or(String::new(), |value| {
        format!(r#","refresh_token":{value}"#)
    });
    format!(
        r#"{{"access_token":"made-up-access","expires_in":3599,"token_type":"Bearer"{refresh}}}"#
    )
}

#[test]
fn an_answer_without_a_refresh_token_null_or_empty_gives_the_access_token_at_once() {
    covers!("CON-135", "CON-130");
    // An empty string carries no token: nothing Google sent is dropped by reading it as none.
    for member in [None, Some("null"), Some(r#""""#)] {
        let renewal = read_renewal_answer(200, renewal_with(member).as_bytes()).unwrap();
        assert!(
            matches!(renewal.into_step(), RenewalStep::Ready(_)),
            "{member:?}"
        );
    }
}

#[test]
fn a_refresh_token_that_is_present_but_unusable_makes_the_answer_unusable() {
    covers!("CON-135", "CON-130", "CON-051");
    let longest = format!("\"1//{}\"", "a".repeat(8 * 1024 - 3));
    let renewal = read_renewal_answer(200, renewal_with(Some(&longest)).as_bytes()).unwrap();
    let RenewalStep::StoreFirst(rotated) = renewal.into_step() else {
        panic!("a token of 8 KiB was not handed over");
    };
    assert_eq!(rotated.hand_over().0.expose().len(), 8 * 1024);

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
        let failure = read_renewal_answer(200, renewal_with(Some(member)).as_bytes()).unwrap_err();
        assert_eq!(
            failure,
            RenewalFailure::Transient { status: Some(200) },
            "{member}"
        );
        // The stored grant is still good as far as FireCraft knows: try again, no attention.
        assert!(!failure.needs_attention());
        let error = failure.to_error();
        let shown = format!("{failure:?} {error} {error:?}");
        for part in ["1//", "space", "caf", "aaaa"] {
            assert!(!shown.contains(part), "{shown}");
        }
    }
}

proptest! {
    #![proptest_config(config(256))]

    /// Whatever the endpoint answers to a renewal, it is one outcome, never a panic; and only an
    /// answer with an OAuth error asks for attention.
    #[test]
    fn any_renewal_answer_is_one_outcome(
        body in firecraft_testkit::property::json_value(3),
        status in prop::sample::select(vec![200_u16, 400, 401, 403, 429, 503]),
    ) {
        covers!(P: "CON-130", "CON-051");
        if let Err(failure) = read_renewal_answer(status, body.to_string().as_bytes())
            && failure.needs_attention()
        {
            prop_assert!(matches!(status, 400 | 401));
            prop_assert!(body.get("error").is_some_and(|value| value.is_string()));
        }
    }

    /// Whatever string the answer's `refresh_token` is, the answer either hands the rotated token
    /// over to be stored first or is refused: the access token is never ready while a non-empty
    /// `refresh_token` is dropped.
    #[test]
    fn a_refresh_token_of_any_text_is_stored_first_or_refused(
        text in prop_oneof![
            firecraft_testkit::property::hostile_text(64),
            "[!-~]{1,64}",
            (8180_usize..8200).prop_map(|len| "a".repeat(len)),
        ],
    ) {
        covers!(P: "CON-130", "CON-135");
        let mut member = Vec::new();
        crate::json::write_string(&mut member, &text);
        let member = String::from_utf8(member).unwrap();
        match read_renewal_answer(200, renewal_with(Some(&member)).as_bytes()) {
            Ok(renewal) => match renewal.into_step() {
                RenewalStep::Ready(_) => prop_assert!(text.is_empty()),
                RenewalStep::StoreFirst(rotated) => {
                    let (refresh, _) = rotated.hand_over();
                    prop_assert_eq!(refresh.expose(), text.as_bytes());
                }
            },
            Err(failure) => {
                prop_assert!(!text.is_empty());
                prop_assert!(!failure.needs_attention());
            }
        }
    }
}
