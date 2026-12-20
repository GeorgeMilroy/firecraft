use std::time::Duration;

use firecraft_model::MonotonicTime;
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    Account, CredentialKind, Expiry, MAX_TOKEN_INFO_BYTES, Principal, TOKEN_INFO_CONTENT_TYPE,
    TOKEN_INFO_ENDPOINT, TokenCheck, TokenInfo, UNLEARNED_LIFETIME, check_token,
    is_service_account, read_token_info, sends_user_project, token_info_request,
};

const USER: &str = "someone@example.com";
const OTHER: &str = "another@example.com";
const ROBOT: &str = "fc-test@demo-project.iam.gserviceaccount.com";

fn info(body: &str) -> TokenInfo {
    read_token_info(Some((200, body.as_bytes())))
}

fn known(address: &str) -> Account {
    Account::Known(address.to_owned())
}

#[test]
fn reads_the_seconds_left_and_the_account() {
    covers!("CON-021");
    // The members Google's library reads (KC-352) and the documented sample holds (KC-287).
    let body = format!(
        r#"{{"azp": "x", "aud": "x", "sub": "1", "scope": "openid", "exp": "1798203599", "expires_in": "3599", "email": "{USER}", "email_verified": "true"}}"#
    );
    assert_eq!(
        info(&body),
        TokenInfo {
            expiry: Expiry::Learned(Duration::from_secs(3599)),
            account: known(USER),
        }
    );
    // `expires_in` as a JSON number reads the same.
    let body = format!(r#"{{"expires_in": 120, "email": "{USER}"}}"#);
    assert_eq!(
        info(&body).expiry,
        Expiry::Learned(Duration::from_secs(120))
    );
}

#[test]
fn a_failed_call_or_a_missing_member_means_unknown_and_forty_five_minutes() {
    covers!("CON-021");
    let unknown = TokenInfo {
        expiry: Expiry::Assumed,
        account: Account::Unknown,
    };
    assert_eq!(read_token_info(None), unknown);
    // Any status but 200, whatever the body says.
    let body = format!(r#"{{"expires_in": 3599, "email": "{USER}"}}"#);
    for status in [400, 401, 403, 500, 302] {
        assert_eq!(read_token_info(Some((status, body.as_bytes()))), unknown);
    }
    // The answer to a made-up token (KC-353).
    assert_eq!(
        read_token_info(Some((
            400,
            br#"{"error": "invalid_token", "error_description": "Invalid Value"}"#
        ))),
        unknown
    );
    for body in [
        "",
        "not json",
        "[]",
        "{}",
        r#"{"email": ""}"#,
        r#"{"email": 5}"#,
    ] {
        assert_eq!(info(body), unknown, "{body}");
    }
    // No address (KC-288): the expiry is still learned.
    assert_eq!(
        info(r#"{"expires_in": "100", "scope": "https://www.googleapis.com/auth/cloud-platform"}"#),
        TokenInfo {
            expiry: Expiry::Learned(Duration::from_secs(100)),
            account: Account::Unknown,
        }
    );
    // No usable `expires_in`: the account is still learned.
    for expires in [r#""soon""#, "-1", "1.5", "null"] {
        let body = format!(r#"{{"expires_in": {expires}, "email": "{USER}"}}"#);
        assert_eq!(
            info(&body),
            TokenInfo {
                expiry: Expiry::Assumed,
                account: known(USER),
            },
            "{expires}"
        );
    }
    // An answer above the limit is not read.
    let padded = format!(
        r#"{{"expires_in": 3599, "email": "{USER}"{}}}"#,
        " ".repeat(MAX_TOKEN_INFO_BYTES)
    );
    assert_eq!(info(&padded), unknown);
}

#[test]
fn the_deadline_counts_from_the_answer_or_forty_five_minutes_from_printing() {
    covers!("CON-021", "CON-050");
    let printed = MonotonicTime::from_nanos(1_000_000_000);
    let answered = printed.saturating_add(Duration::from_secs(2));
    assert_eq!(
        Expiry::Learned(Duration::from_secs(3599)).deadline(printed, answered),
        answered.saturating_add(Duration::from_secs(3599))
    );
    assert_eq!(
        Expiry::Assumed.deadline(printed, answered),
        printed.saturating_add(Duration::from_secs(45 * 60))
    );
    assert_eq!(UNLEARNED_LIFETIME, Duration::from_secs(2700));
}

#[test]
fn a_token_is_used_only_for_its_own_principal() {
    covers!("CON-021", "CON-101");
    let user = Principal::Known(USER.to_owned());
    // The principal unknown: the token is used, and a named address is offered for confirmation.
    assert_eq!(
        check_token(&Principal::Unknown, &Account::Unknown),
        TokenCheck::Use
    );
    assert_eq!(
        check_token(&Principal::Unknown, &known(USER)),
        TokenCheck::UseAndOfferPrincipal(USER.to_owned())
    );
    // The principal known: the same account is used, letter case aside.
    assert_eq!(check_token(&user, &known(USER)), TokenCheck::Use);
    assert_eq!(
        check_token(&user, &known(&USER.to_ascii_uppercase())),
        TokenCheck::Use
    );
    // An unknown account or another account is not used.
    let not_confirmed = check_token(&user, &Account::Unknown);
    assert_eq!(not_confirmed, TokenCheck::AccountNotConfirmed);
    assert!(!not_confirmed.uses_token());
    let mismatch = check_token(&user, &known(OTHER));
    assert_eq!(
        mismatch,
        TokenCheck::AccountMismatch {
            principal: USER.to_owned(),
            account: OTHER.to_owned(),
        }
    );
    assert!(!mismatch.uses_token());
    // An address that only contains the principal's is another account.
    assert!(!check_token(&user, &known(&format!("x{USER}"))).uses_token());
}

#[test]
fn a_service_account_is_known_by_its_suffix_and_gets_no_user_project_header() {
    covers!("CON-023", "CON-029");
    assert!(is_service_account(ROBOT));
    assert!(is_service_account(
        "fc-test@demo-project.IAM.GSERVICEACCOUNT.COM"
    ));
    for address in [
        USER,
        "gserviceaccount.com",
        ".gserviceaccount.com",
        "x@gserviceaccount.com.example.com",
        "x@gserviceaccount.co.example.com",
    ] {
        assert!(!is_service_account(address), "{address}");
    }
    let cases = [
        (CredentialKind::ServiceAccountKey, Account::Unknown, false),
        (CredentialKind::ServiceAccountKey, known(USER), false),
        (CredentialKind::Gcloud, Account::Unknown, true),
        (CredentialKind::Gcloud, known(USER), true),
        (CredentialKind::Gcloud, known(ROBOT), false),
        (CredentialKind::PastedToken, Account::Unknown, true),
    ];
    for (kind, account, expected) in cases {
        assert_eq!(
            sends_user_project(kind, &account),
            expected,
            "{kind:?} {account:?}"
        );
    }
}

#[test]
fn addresses_never_show_in_debug() {
    covers!("SEC-041", "SEC-040");
    let shown = format!(
        "{:?} {:?} {:?} {:?}",
        known(USER),
        Principal::Known(USER.to_owned()),
        check_token(&Principal::Known(USER.to_owned()), &known(OTHER)),
        check_token(&Principal::Unknown, &known(USER)),
    );
    assert!(!shown.contains("example.com"), "{shown}");
    assert!(!shown.contains("someone"), "{shown}");
    // Every form, one by one: what each variant shows.
    for (value, expected) in [
        (format!("{:?}", Account::Unknown), "Unknown"),
        (format!("{:?}", known(USER)), "Known(<identifier>)"),
        (format!("{:?}", Principal::Unknown), "Unknown"),
        (
            format!("{:?}", Principal::Known(USER.to_owned())),
            "Known(<identifier>)",
        ),
        (format!("{:?}", TokenCheck::Use), "Use"),
        (
            format!("{:?}", TokenCheck::UseAndOfferPrincipal(USER.to_owned())),
            "UseAndOfferPrincipal(<identifier>)",
        ),
        (
            format!("{:?}", TokenCheck::AccountNotConfirmed),
            "AccountNotConfirmed",
        ),
        (
            format!(
                "{:?}",
                TokenCheck::AccountMismatch {
                    principal: USER.to_owned(),
                    account: OTHER.to_owned()
                }
            ),
            "AccountMismatch(<identifiers>)",
        ),
    ] {
        assert_eq!(value, expected);
    }
}

/// CON-050: a lifetime the token-information answer names is never more than twelve hours, and
/// a deadline is never pushed out of reach.
#[test]
fn a_learned_lifetime_above_twelve_hours_is_cut_to_twelve() {
    covers!("CON-050");
    for expires_in in ["43201", "\"86400\"", "18446744073709551615"] {
        let body = format!(r#"{{"expires_in": {expires_in}, "email": "{USER}"}}"#);
        assert_eq!(
            info(&body).expiry,
            Expiry::Learned(Duration::from_secs(12 * 3600)),
            "{expires_in}"
        );
    }
    let answered = MonotonicTime::from_nanos(5_000_000_000);
    let deadline = info(r#"{"expires_in": 18446744073709551615}"#)
        .expiry
        .deadline(answered, answered);
    assert_eq!(
        deadline,
        answered.saturating_add(Duration::from_secs(43_200))
    );
}

/// CON-021, SEC-024, SEC-005: the token-information request carries the token in the
/// `Authorization` header only, given to the request as a secret, and no body.
#[test]
fn the_token_information_request_carries_the_token_in_its_header_only() {
    covers!("CON-021", "SEC-024", "SEC-005");
    let token = crate::token::AccessToken::from_secret(firecraft_model::SecretBytes::new(
        b"synthetic-tok".to_vec(),
    ))
    .unwrap();
    let request = token_info_request(&token).unwrap();
    assert_eq!(request.method(), firecraft_ports::Method::Post);
    assert_eq!(request.url().as_str(), TOKEN_INFO_ENDPOINT);
    assert_eq!(request.url().query(), None);
    assert!(request.body().is_empty());
    let headers: Vec<(&str, &[u8])> = request
        .headers()
        .iter()
        .map(|header| (header.name(), header.value()))
        .collect();
    assert_eq!(
        headers,
        [
            ("content-type", TOKEN_INFO_CONTENT_TYPE.as_bytes()),
            ("authorization", &b"Bearer synthetic-tok"[..]),
        ]
    );
    assert!(!format!("{request:?}").contains("synthetic-tok"));
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn any_answer_reads_without_failing(
        status in prop_oneof![Just(200_u16), any::<u16>()],
        body in prop::collection::vec(any::<u8>(), 0..200),
    ) {
        covers!(P: "CON-021", "SEC-061");
        let read = read_token_info(Some((status, &body)));
        if status != 200 {
            prop_assert_eq!(read.expiry, Expiry::Assumed);
            prop_assert_eq!(read.account, Account::Unknown);
        }
    }
}
