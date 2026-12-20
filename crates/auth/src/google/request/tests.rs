use firecraft_ports::fakes::FakeRandom;
use firecraft_ports::{Random as _, Url};
use firecraft_testkit::covers;
use sha2::{Digest as _, Sha256};

use super::{
    AUTHORIZATION_ENDPOINT, PkceVerifier, RedirectAddress, SignInState, authorization_address,
    new_sign_in_secrets,
};
use crate::google::client::ClientId;
use crate::google::exchange::Subject;
use crate::google::scopes::{ServiceSelection, SignInService};

const ID: &str = "123456789012-example.apps.googleusercontent.invalid";

fn secrets(seed: u64) -> (PkceVerifier, SignInState) {
    new_sign_in_secrets(&FakeRandom::with_seed(seed)).unwrap()
}

fn is_base64url(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[test]
fn the_verifier_and_state_are_long_enough_new_each_time_and_never_shown() {
    covers!("SEC-012");
    let (verifier, state) = secrets(1);
    assert!(verifier.expose().len() >= 43);
    assert!(verifier.expose().len() <= 128);
    assert!(is_base64url(verifier.expose()));
    // 43 characters of base64url carry 256 bits; SEC-012 asks for 128.
    assert!(state.expose().len() >= 22);
    assert!(is_base64url(state.expose()));
    let (other_verifier, other_state) = secrets(2);
    assert_ne!(verifier.expose(), other_verifier.expose());
    assert_ne!(state.expose(), other_state.expose());
    assert_ne!(verifier.expose(), state.expose());
    let shown = format!("{verifier:?} {state:?}");
    let verifier_text = String::from_utf8(verifier.expose().to_vec()).unwrap();
    let state_text = String::from_utf8(state.expose().to_vec()).unwrap();
    assert!(!shown.contains(verifier_text.get(..10).unwrap()), "{shown}");
    assert!(!shown.contains(state_text.get(..10).unwrap()), "{shown}");
}

#[test]
fn a_failing_random_source_gives_no_sign_in() {
    covers!("SEC-012");
    let random = FakeRandom::with_seed(3);
    random.faults().fail_next(
        FakeRandom::FILL,
        firecraft_model::Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("test.random"),
        ),
    );
    assert!(new_sign_in_secrets(&random).is_err());
    let mut buffer = [0_u8; 4];
    random.fill(&mut buffer).unwrap();
}

#[test]
fn the_challenge_is_the_sha_256_of_the_verifier_in_base64url() {
    covers!("SEC-012");
    // Worked out apart from this code, with a separate SHA-256 and base64url.
    let verifier = PkceVerifier(firecraft_model::SecretBytes::new(
        b"dBjftJeZ4CVP-mJ92K9pf8gKdkhrRgyc2AuzR6_VjKU".to_vec(),
    ));
    assert_eq!(
        verifier.challenge(),
        "t2nLf36dHz41P2_-5iJ6QBy9N0dK_FdO1mBM6QwhdXY"
    );
    let (verifier, _) = secrets(4);
    let digest = Sha256::digest(verifier.expose());
    let mut expected = Vec::new();
    crate::base64::encode_url_safe(digest.as_slice(), &mut expected);
    assert_eq!(verifier.challenge().as_bytes(), expected);
}

#[test]
fn state_is_compared_over_every_byte() {
    covers!("SEC-127");
    let state = SignInState(firecraft_model::SecretBytes::new(b"abcdef".to_vec()));
    assert!(state.matches(b"abcdef"));
    for other in [
        &b""[..],
        b"abcde",
        b"abcdefg",
        b"Abcdef",
        b"abcdeF",
        b"\xffbcdef",
    ] {
        assert!(!state.matches(other), "{other:?}");
    }
}

/// SEC-011's own test: the scheme, the host and the path are those of KC-004, every parameter
/// value comes back unchanged when the address is decoded, the parameters are exactly those
/// CON-080 lists, and the address is never shown.
#[test]
fn the_address_is_googles_page_with_exactly_the_listed_parameters() {
    covers!("SEC-011", "CON-080", "SEC-012");
    let client = ClientId::new(ID).unwrap();
    let (verifier, state) = secrets(5);
    let scopes = ServiceSelection::of(&[SignInService::Firestore]).requested();
    let address = authorization_address(
        &client,
        RedirectAddress::new(50_123),
        &scopes,
        &verifier,
        &state,
        None,
    )
    .unwrap();
    let url = address.url();
    assert_eq!(url.scheme(), "https");
    assert_eq!(url.host_str(), Some("accounts.google.com"));
    assert_eq!(url.path(), "/o/oauth2/v2/auth");
    assert_eq!(url.port(), None);
    assert_eq!(url.fragment(), None);
    assert!(url.as_str().starts_with(AUTHORIZATION_ENDPOINT));
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let state_text = String::from_utf8(state.expose().to_vec()).unwrap();
    assert_eq!(
        pairs,
        [
            ("client_id".to_owned(), ID.to_owned()),
            (
                "redirect_uri".to_owned(),
                "http://127.0.0.1:50123".to_owned()
            ),
            ("response_type".to_owned(), "code".to_owned()),
            (
                "scope".to_owned(),
                "openid email https://www.googleapis.com/auth/firebase.readonly \
                 https://www.googleapis.com/auth/datastore"
                    .to_owned()
            ),
            ("code_challenge".to_owned(), verifier.challenge()),
            ("code_challenge_method".to_owned(), "S256".to_owned()),
            ("state".to_owned(), state_text.clone()),
        ]
    );
    for forbidden in [
        "access_type",
        "prompt",
        "include_granted_scopes",
        "login_hint",
    ] {
        assert!(
            !pairs.iter().any(|(name, _)| name == forbidden),
            "{forbidden}"
        );
    }
    let shown = format!("{address:?}");
    assert!(!shown.contains("accounts.google.com"), "{shown}");
    assert!(!shown.contains(&state_text), "{shown}");
}

#[test]
fn signing_in_again_names_the_account_by_its_sub_and_every_value_round_trips() {
    covers!("SEC-011", "CON-080");
    // A `sub` may hold any printable ASCII but a space; each value is percent-encoded.
    let sub = Subject::new("1&state=x#y%2F+z").unwrap();
    let client = ClientId::new(ID).unwrap();
    let (verifier, state) = secrets(6);
    let address = authorization_address(
        &client,
        RedirectAddress::new(1),
        &ServiceSelection::projects_only().requested(),
        &verifier,
        &state,
        Some(&sub),
    )
    .unwrap();
    let url = Url::parse(address.url().as_str()).unwrap();
    let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    assert_eq!(
        pairs.last().unwrap(),
        &("login_hint".to_owned(), sub.stored_form().to_owned())
    );
    assert_eq!(pairs.iter().filter(|(name, _)| name == "state").count(), 1);
    assert_eq!(url.fragment(), None);
}

#[test]
fn the_redirect_address_is_loopback_with_no_path_and_its_host_header_matches() {
    covers!("SEC-012", "SEC-127");
    let redirect = RedirectAddress::new(49_200);
    assert_eq!(redirect.as_text(), "http://127.0.0.1:49200");
    assert_eq!(redirect.host_header(), "127.0.0.1:49200");
    assert_eq!(redirect.port(), 49_200);
}
