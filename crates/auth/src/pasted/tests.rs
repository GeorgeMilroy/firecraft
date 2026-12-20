#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the times, sizes and offsets here are small and fixed by the test"
)]

use firecraft_model::{FactValue, MonotonicTime, SecretBytes};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    CredentialPrincipal, PastedTokenRefusal, ReadOnlyEnforcement, RealtimeDatabaseData,
    ReplacementConfirmation, read_only_enforcement, read_pasted_token, realtime_database_data,
    replacement_confirmation,
};
use crate::cache::{Decision, Renewal, TokenSlot};
use crate::scopes::{ScopeNeed, scope_row};
use crate::test_support::{CLIENT_EMAIL, secret, shows_part_of};
use crate::token::MAX_TOKEN_BYTES;
use crate::token_info::{Account, CredentialKind, Principal, sends_user_project};

const OTHER_EMAIL: &str = "fc-other@demo-project.iam.gserviceaccount.com";
const USER_EMAIL: &str = "someone@example.com";

#[test]
fn white_space_around_a_pasted_token_is_removed() {
    covers!("CON-026", "CON-027");
    let token = read_pasted_token(secret("  test-token.abc_9-Z~+/==\r\n")).unwrap();
    assert_eq!(token.expose(), b"test-token.abc_9-Z~+/==");
    let token = read_pasted_token(secret("\ttest-token\n")).unwrap();
    assert_eq!(token.expose(), b"test-token");
}

#[test]
fn text_that_is_not_a_token_is_refused_with_its_reason() {
    covers!("CON-026");
    assert_eq!(
        read_pasted_token(secret("")).unwrap_err(),
        PastedTokenRefusal::Empty
    );
    assert_eq!(
        read_pasted_token(secret(" \r\n\t ")).unwrap_err(),
        PastedTokenRefusal::Empty
    );
    for text in [
        "test token",
        "\"test-token\"",
        "test-token;",
        "Bearer test-token",
        "tök",
    ] {
        assert_eq!(
            read_pasted_token(secret(text)).unwrap_err(),
            PastedTokenRefusal::NotAToken,
            "{text:?}"
        );
    }
    let longest = "a".repeat(MAX_TOKEN_BYTES);
    assert!(read_pasted_token(secret(&longest)).is_ok());
    let too_long = "a".repeat(MAX_TOKEN_BYTES + 1);
    assert_eq!(
        read_pasted_token(secret(&too_long)).unwrap_err(),
        PastedTokenRefusal::TooLong
    );

    let error = PastedTokenRefusal::TooLong.to_error();
    assert_eq!(error.code().as_str(), "auth.pasted_token.refused");
    assert_eq!(
        error.fact("reason").and_then(|v| v.as_text()),
        Some("too_long")
    );
    assert_eq!(error.fact("limit_bytes"), Some(FactValue::Unsigned(8192)));
    assert_eq!(
        PastedTokenRefusal::NotAToken
            .to_error()
            .fact("reason")
            .and_then(|v| v.as_text()),
        Some("not_a_token")
    );
}

#[test]
fn a_pasted_token_and_its_principal_are_never_printed() {
    covers!("CON-027", "SEC-005", "SEC-040");
    let token = read_pasted_token(secret("test-token-not-shown-anywhere")).unwrap();
    let shown = format!("{token:?}");
    assert!(
        !shows_part_of(&shown, "test-token-not-shown-anywhere", 8),
        "{shown}"
    );

    for principal in [
        CredentialPrincipal::ServiceAccount(CLIENT_EMAIL.to_owned()),
        CredentialPrincipal::Gcloud(Principal::Known(USER_EMAIL.to_owned())),
        CredentialPrincipal::Pasted {
            label: Some("label-not-shown".to_owned()),
        },
    ] {
        let shown = format!("{principal:?}");
        assert!(!shown.contains("demo-project"), "{shown}");
        assert!(!shown.contains("example.com"), "{shown}");
        assert!(!shown.contains("not-shown"), "{shown}");
    }
    // Every form, one by one.
    for (principal, expected) in [
        (
            CredentialPrincipal::ServiceAccount(CLIENT_EMAIL.to_owned()),
            "ServiceAccount(<identifier>)",
        ),
        (
            CredentialPrincipal::Gcloud(Principal::Known(USER_EMAIL.to_owned())),
            "Gcloud(Known(<identifier>))",
        ),
        (
            CredentialPrincipal::Gcloud(Principal::Unknown),
            "Gcloud(Unknown)",
        ),
        (
            CredentialPrincipal::Pasted {
                label: Some(USER_EMAIL.to_owned()),
            },
            "Pasted { label: <label> }",
        ),
        (
            CredentialPrincipal::Pasted { label: None },
            "Pasted { label: None }",
        ),
    ] {
        assert_eq!(format!("{principal:?}"), expected);
    }
}

#[test]
fn replacing_a_credential_names_every_principal_that_is_known() {
    covers!("CON-101", "CON-029");
    use ReplacementConfirmation as R;
    let account = |email: &str| CredentialPrincipal::ServiceAccount(email.to_owned());
    let gcloud = |email: &str| CredentialPrincipal::Gcloud(Principal::Known(email.to_owned()));
    let unknown = CredentialPrincipal::Gcloud(Principal::Unknown);
    let pasted = CredentialPrincipal::Pasted {
        label: Some(USER_EMAIL.to_owned()),
    };
    let unlabelled = CredentialPrincipal::Pasted { label: None };
    let both = |old: &str, new: &str| R::BothNamed {
        old: old.to_owned(),
        new: new.to_owned(),
    };

    // Both known and different: both are named.
    for (old, new, expected) in [
        (
            account(CLIENT_EMAIL),
            account(OTHER_EMAIL),
            both(CLIENT_EMAIL, OTHER_EMAIL),
        ),
        (
            account(CLIENT_EMAIL),
            gcloud(USER_EMAIL),
            both(CLIENT_EMAIL, USER_EMAIL),
        ),
        (
            gcloud(USER_EMAIL),
            account(CLIENT_EMAIL),
            both(USER_EMAIL, CLIENT_EMAIL),
        ),
    ] {
        assert_eq!(replacement_confirmation(&old, &new), expected);
    }
    // The same address, whatever its case, is the same principal.
    assert_eq!(
        replacement_confirmation(
            &account(CLIENT_EMAIL),
            &account(&CLIENT_EMAIL.to_ascii_uppercase())
        ),
        R::NotNeeded
    );
    // One known: it is named and the other is said to be unknown. A pasted token's principal is
    // not known, even when its label is an address.
    for (old, new) in [
        (&account(CLIENT_EMAIL), &unknown),
        (&account(CLIENT_EMAIL), &pasted),
    ] {
        assert_eq!(
            replacement_confirmation(old, new),
            R::OldNamedNewUnknown {
                old: CLIENT_EMAIL.to_owned()
            },
            "{old:?} {new:?}"
        );
    }
    for (old, new) in [
        (&unknown, &gcloud(OTHER_EMAIL)),
        (&pasted, &gcloud(OTHER_EMAIL)),
    ] {
        assert_eq!(
            replacement_confirmation(old, new),
            R::NewNamedOldUnknown {
                new: OTHER_EMAIL.to_owned()
            },
            "{old:?} {new:?}"
        );
    }
    // The next token of a pasted-token connection is not a replacement and asks nothing.
    for (old, new) in [
        (&pasted, &unlabelled),
        (&unlabelled, &pasted),
        (&pasted, &pasted),
    ] {
        let confirmation = replacement_confirmation(old, new);
        assert_eq!(confirmation, R::NotNeeded);
        assert!(!confirmation.asks());
    }
    // Neither known otherwise: it asks, saying so.
    assert_eq!(replacement_confirmation(&unknown, &pasted), R::NeitherKnown);
    assert!(R::NeitherKnown.asks());
    // No address is ever shown in the outcome's `Debug` form (SEC-041).
    let shown = format!(
        "{:?} {:?} {:?}",
        both(CLIENT_EMAIL, OTHER_EMAIL),
        R::OldNamedNewUnknown {
            old: CLIENT_EMAIL.to_owned()
        },
        R::NewNamedOldUnknown {
            new: OTHER_EMAIL.to_owned()
        }
    );
    assert!(!shown.contains('@'), "{shown}");
}

#[test]
fn a_pasted_token_is_a_user_credential_for_the_probes() {
    covers!("CON-029", "SEC-008", "CON-002");
    for need in ScopeNeed::ALL.iter() {
        assert_eq!(
            read_only_enforcement(CredentialKind::PastedToken, *need),
            ReadOnlyEnforcement::EngineAlone
        );
        assert_eq!(
            read_only_enforcement(CredentialKind::Gcloud, *need),
            ReadOnlyEnforcement::EngineAlone
        );
        // A service account key is held by its scope wherever the scope table says so.
        let expected = if scope_row(*need).read_only_by_scope {
            ReadOnlyEnforcement::ScopeAndEngine
        } else {
            ReadOnlyEnforcement::EngineAlone
        };
        assert_eq!(
            read_only_enforcement(CredentialKind::ServiceAccountKey, *need),
            expected
        );
    }
    assert!(sends_user_project(
        CredentialKind::PastedToken,
        &Account::Unknown
    ));
    assert_eq!(
        realtime_database_data(CredentialKind::ServiceAccountKey),
        RealtimeDatabaseData::FromProbe
    );
}

#[test]
fn the_realtime_database_data_result_is_not_known_for_user_tokens() {
    // Rests on KC-095 (Open): whether the Realtime Database reads data with a token that carries
    // only the scopes of a user's sign-in is not settled, so the result says "not known".
    covers!("CON-029", "CON-002");
    assert_eq!(
        realtime_database_data(CredentialKind::PastedToken),
        RealtimeDatabaseData::NotKnown
    );
    assert_eq!(
        realtime_database_data(CredentialKind::Gcloud),
        RealtimeDatabaseData::NotKnown
    );
}

#[test]
fn a_pasted_token_is_used_until_rejected_and_then_asked_for_again() {
    covers!("CON-028", "CON-026");
    let at = |seconds: u64| MonotonicTime::from_nanos(seconds * 1_000_000_000);
    let mut slot = TokenSlot::new(Renewal::Never);
    assert!(matches!(slot.need_token(at(0)), Decision::Fail(_)));

    let first = slot
        .supply(read_pasted_token(secret("test-token-one\n")).unwrap())
        .unwrap();
    // Never renewed, however long it is held: its expiry is not known.
    for seconds in [1, 3_600, 86_400 * 30] {
        assert!(matches!(slot.need_token(at(seconds)), Decision::Use(g) if g == first));
    }
    let Decision::Fail(error) = slot.rejected(at(100_000), first, false) else {
        panic!("a rejected pasted token is not renewed");
    };
    assert_eq!(error.code().as_str(), "auth.token.paste_needed");
    assert!(slot.needs_attention().is_some());
    assert!(slot.token(first).is_none());
    assert!(!slot.is_renewing());

    let second = slot
        .supply(read_pasted_token(secret("test-token-two")).unwrap())
        .unwrap();
    assert!(slot.needs_attention().is_none());
    assert!(matches!(slot.need_token(at(100_001)), Decision::Use(g) if g == second));
    assert_eq!(slot.token(second).unwrap().expose(), b"test-token-two");
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn any_pasted_text_is_taken_trimmed_or_refused_without_showing_it(
        bytes in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        covers!(P: "CON-026", "SEC-005");
        let text = String::from_utf8_lossy(&bytes).into_owned();
        match read_pasted_token(SecretBytes::new(bytes.clone())) {
            Ok(token) => {
                prop_assert_eq!(token.expose(), bytes.trim_ascii());
                let shown = format!("{token:?}");
                prop_assert!(!shows_part_of(&shown, text.trim(), 6));
            }
            Err(refusal) => {
                let shown = format!("{refusal:?} {:?}", refusal.to_error());
                prop_assert!(!shows_part_of(&shown, text.trim(), 6));
            }
        }
    }
}
