//! The only decisions of Google sign-in that rest on register entries which are Open, or which
//! disagree with themselves. Each is one function here, and each has a test that states the
//! assumption, so that the owner's checks (OA-15, OA-16 of spec 013) change one place when they
//! settle an entry. Every choice here is the side the rows took: the one that fails closed.
//!
//! - KC-362 (Open): whether Google accepts a path after the loopback port. FireCraft names the
//!   redirect address with no path, and the listener answers only `/`.
//! - KC-363 (Open): whether `state` comes back in the query or in the fragment. FireCraft reads
//!   `state`, `code` and `error` from the query, the only part a browser sends; an answer without
//!   `state` there ends nothing.
//! - KC-365 (Verified, with an unobserved part): Google marks the secret "Optional", but nobody
//!   has seen it accept a Desktop client's exchange without one. A client without a secret is
//!   refused.
//! - KC-366 (disagrees with itself): "refresh tokens are always returned for installed
//!   applications", and "a new refresh token for a user who already has one needs
//!   `prompt=consent` or a revocation". FireCraft sends no `prompt`; an answer without a refresh
//!   token is refused at a first sign-in and at a sign-in again, and when one more scope is
//!   granted the stored token is kept and the scope reported as not granted (CON-105).

use firecraft_model::SecretBytes;

use super::client::ClientFileRefusal;
use super::exchange::{ExchangeFailure, RefreshToken};
use super::signin::{RefreshOutcome, SignInMode};

/// The redirect address named to Google, and the address of the exchange: `http://127.0.0.1:`
/// and the port, with no path (KC-361, KC-362).
#[must_use]
pub fn redirect_address_text(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// The one path the listener answers (SEC-127): the redirect address has none (KC-362).
pub const REDIRECT_PATH: &[u8] = b"/";

/// Where `state`, `code` and `error` are read from in the request target the listener received:
/// the query, after the first `?` (KC-363). `None` when there is no query. A fragment never
/// reaches the listener: a browser does not send it.
#[must_use]
pub fn answer_parameters(target: &[u8]) -> Option<&[u8]> {
    let at = target.iter().position(|byte| *byte == b'?')?;
    target.get(at.saturating_add(1)..)
}

/// A client's secret, which must be there (KC-365): a client without one is refused rather than
/// tried, since whether Google accepts it has not been observed.
///
/// # Errors
///
/// [`ClientFileRefusal::NoSecret`] when there is none.
pub fn require_client_secret(
    secret: Option<SecretBytes>,
) -> Result<SecretBytes, ClientFileRefusal> {
    secret.ok_or(ClientFileRefusal::NoSecret)
}

/// What an exchange's refresh token, or its absence, means for a sign-in of `mode` (KC-366,
/// CON-131, CON-105).
///
/// # Errors
///
/// [`ExchangeFailure::MissingRefreshToken`] for a first sign-in or a sign-in again without one.
pub fn refresh_token_rule(
    mode: &SignInMode,
    refresh: Option<RefreshToken>,
) -> Result<RefreshOutcome, ExchangeFailure> {
    match (refresh, mode) {
        (Some(token), _) => Ok(RefreshOutcome::New(token)),
        (None, SignInMode::GrantMore { .. }) => Ok(RefreshOutcome::KeepStored),
        (None, SignInMode::First | SignInMode::Again { .. }) => {
            Err(ExchangeFailure::MissingRefreshToken)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        REDIRECT_PATH, answer_parameters, redirect_address_text, refresh_token_rule,
        require_client_secret,
    };
    use crate::google::client::ClientFileRefusal;
    use crate::google::exchange::{ExchangeFailure, RefreshToken, Subject};
    use crate::google::scopes::GrantedScopes;
    use crate::google::signin::{HeldAccount, RefreshOutcome, SignInMode};
    use firecraft_model::SecretBytes;
    use firecraft_testkit::covers;

    /// KC-362 is Open: the redirect address carries no path, and only `/` is answered. If OA-15
    /// shows that Google accepts a path, nothing needs to change; if it shows that Google needs
    /// one, these two values change together.
    #[test]
    fn assumes_the_redirect_address_has_no_path() {
        covers!("SEC-012", "SEC-127");
        assert_eq!(redirect_address_text(49_152), "http://127.0.0.1:49152");
        assert_eq!(REDIRECT_PATH, b"/");
    }

    /// KC-363 is Open: `state` is read from the query. If Google put it in the fragment, the
    /// browser would not send it, no request would match, and the sign-in would time out: it
    /// fails closed.
    #[test]
    fn assumes_state_code_and_error_arrive_in_the_query() {
        covers!("SEC-127", "SEC-012");
        assert_eq!(
            answer_parameters(b"/?state=s&code=c"),
            Some(&b"state=s&code=c"[..])
        );
        assert_eq!(answer_parameters(b"/"), None);
        assert_eq!(answer_parameters(b"/#state=s"), None);
    }

    /// KC-365: a client without a secret has not been seen to work, so it is refused.
    #[test]
    fn assumes_a_client_needs_its_secret() {
        covers!("CON-129");
        assert_eq!(
            require_client_secret(None).unwrap_err(),
            ClientFileRefusal::NoSecret
        );
        assert_eq!(
            require_client_secret(Some(SecretBytes::new(b"s".to_vec())))
                .unwrap()
                .expose(),
            b"s"
        );
    }

    /// KC-366 disagrees with itself: an answer without a refresh token is refused unless one
    /// more scope was being granted, where the stored token is kept.
    #[test]
    fn assumes_a_missing_refresh_token_is_refused_except_when_granting_one_more_scope() {
        covers!("CON-131", "CON-105");
        let held = HeldAccount {
            sub: Subject::new("1234567890").unwrap(),
            address: None,
        };
        let token = || RefreshToken::from_secret(SecretBytes::new(b"1//made-up".to_vec()));
        for mode in [
            SignInMode::First,
            SignInMode::Again { held: held.clone() },
            SignInMode::GrantMore {
                held: held.clone(),
                granted: GrantedScopes::default(),
            },
        ] {
            assert!(matches!(
                refresh_token_rule(&mode, token()),
                Ok(RefreshOutcome::New(_))
            ));
        }
        assert_eq!(
            refresh_token_rule(&SignInMode::First, None).unwrap_err(),
            ExchangeFailure::MissingRefreshToken
        );
        assert_eq!(
            refresh_token_rule(&SignInMode::Again { held: held.clone() }, None).unwrap_err(),
            ExchangeFailure::MissingRefreshToken
        );
        assert!(matches!(
            refresh_token_rule(
                &SignInMode::GrantMore {
                    held,
                    granted: GrantedScopes::default()
                },
                None
            ),
            Ok(RefreshOutcome::KeepStored)
        ));
    }
}
