//! The `Debug` form of what a sign-in holds about an account shows no address (SEC-041): a log
//! line written with `{:?}` must not name the account.

use firecraft_model::OutsideText;
use firecraft_testkit::covers;

use super::client::OAuthClient;
use super::exchange::{ExchangeFailure, Subject};
use super::scopes::ServiceSelection;
use super::signin::{HeldAccount, SignInFailure, SignInFailureKind, SignInMode, SignInRequest};
use crate::test_support::secret;

const HELD: &str = "held.person@example.com";
const OTHER: &str = "other.person@example.com";

fn held() -> HeldAccount {
    HeldAccount {
        sub: Subject::new("1234567890").unwrap(),
        address: Some(OutsideText::clean(HELD)),
    }
}

fn assert_names_no_account(shown: &str) {
    for part in [
        HELD,
        OTHER,
        "held.person",
        "other.person",
        "example.com",
        "@",
    ] {
        assert!(!shown.contains(part), "{shown}");
    }
}

#[test]
fn no_debug_form_of_a_sign_in_names_an_address() {
    covers!("SEC-041", "SEC-128");
    let failure = SignInFailure {
        kind: SignInFailureKind::Exchange(ExchangeFailure::DifferentAccount {
            held: Some(OutsideText::clean(HELD)),
            signed_in: Some(OutsideText::clean(OTHER)),
        }),
        unexpected_requests: 0,
    };
    let again = SignInMode::Again { held: held() };
    let client = OAuthClient::typed(
        String::from("Mine"),
        "4-example.apps.googleusercontent.invalid",
        secret("made-up-client-secret"),
    )
    .unwrap();
    let request = SignInRequest {
        client: &client,
        scopes: ServiceSelection::projects_only().requested(),
        mode: SignInMode::GrantMore {
            held: held(),
            granted: super::scopes::GrantedScopes::default(),
        },
        held: &[],
    };
    for shown in [
        format!("{failure:?}"),
        format!("{failure:#?}"),
        format!("{again:?}"),
        format!("{:?}", held()),
        format!("{request:?}"),
    ] {
        assert_names_no_account(&shown);
    }
    // The addresses stay reachable for the screen that names both accounts (CON-101).
    let SignInFailureKind::Exchange(ExchangeFailure::DifferentAccount { held, signed_in }) =
        failure.kind
    else {
        panic!("another failure");
    };
    assert_eq!(held.as_ref().map(OutsideText::shown), Some(HELD));
    assert_eq!(signed_in.as_ref().map(OutsideText::details), Some(OTHER));
}

#[test]
fn the_debug_form_of_a_client_shows_no_name_the_user_typed() {
    covers!("SEC-041");
    let client = OAuthClient::typed(
        String::from("Synthetic client of held.person"),
        "5-example.apps.googleusercontent.invalid",
        secret("made-up-client-secret"),
    )
    .unwrap();
    let shown = format!("{client:?}");
    assert!(!shown.contains("Synthetic"), "{shown}");
    assert!(!shown.contains("held.person"), "{shown}");
    assert!(!shown.contains("made-up"), "{shown}");
    assert_eq!(client.name(), "Synthetic client of held.person");
}
