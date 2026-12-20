//! What Google's token-information endpoint says about a token `gcloud` printed, and what that
//! means for the connection (CON-020, CON-021, CON-023, KC-352, KC-353).
//!
//! FireCraft asks with one `POST` to [`TOKEN_INFO_ENDPOINT`], the token only in the
//! `Authorization` header, a form content type and no body (CON-021, SEC-024, KC-352). From the
//! answer it reads the seconds left (`expires_in`) and the account (`email`). The call is made for
//! `gcloud` tokens only: a pasted token is never sent anywhere to be inspected (CON-028), and
//! this module offers nothing that takes one.
//!
//! The project has not yet seen the answer to a real token (KC-353): only Google's library code
//! (KC-352) and the documented samples (KC-287) describe it, and whether `email` is left out for a
//! token without the `userinfo.email` scope is Inferred (KC-288). So every member that is missing
//! or unreadable has a defined meaning here, as CON-021 states it: no seconds left means the token
//! is treated as expiring [`UNLEARNED_LIFETIME`] after it was printed, and no address means the
//! account is unknown. `expires_in` is read as a number or as a string of digits, since Google's
//! token-information answers have been seen to write their numbers both ways.

use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, error_code};
use firecraft_ports::{DestinationClass, HttpRequest, Method, Url};

use crate::cache::MAX_TOKEN_LIFETIME;
use crate::json::{self, Limits};

/// The token-information endpoint (CON-021, KC-352). On the egress allow list already, as the
/// host of the token exchange (SEC-020).
pub const TOKEN_INFO_ENDPOINT: &str = "https://oauth2.googleapis.com/tokeninfo";

/// The content type of the token-information request, which has no body (KC-352).
pub const TOKEN_INFO_CONTENT_TYPE: &str = "application/x-www-form-urlencoded";

/// The largest token-information answer read, in bytes (SEC-061).
pub const MAX_TOKEN_INFO_BYTES: usize = 64 * 1024;

/// How long a printed token is taken to live when its expiry was not learned: 45 minutes from
/// when it was printed (CON-021).
pub const UNLEARNED_LIFETIME: Duration = Duration::from_secs(45 * 60);

/// The domain that ends every service account's address (CON-023).
pub const SERVICE_ACCOUNT_SUFFIX: &str = ".gserviceaccount.com";

/// The token-information request for a token `gcloud` printed (CON-021, KC-352): a `POST` to
/// [`TOKEN_INFO_ENDPOINT`] with the token in the `Authorization` header only, held as a secret
/// (SEC-005, SEC-024), the form content type, and no body. Never for a pasted token (CON-028).
///
/// # Errors
///
/// None in practice: the endpoint and the header are constants and a token has the bearer shape.
pub fn token_info_request(token: &crate::token::AccessToken) -> Result<HttpRequest, Error> {
    let url = Url::parse(TOKEN_INFO_ENDPOINT)
        .map_err(|_| Error::new(Category::Internal, error_code!("auth.token_info.endpoint")))?;
    let request = HttpRequest::new(DestinationClass::RealProject, Method::Post, url)?
        .with_header("content-type", TOKEN_INFO_CONTENT_TYPE)?;
    token.authorize(request)
}

const LIMITS: Limits = Limits {
    max_bytes: MAX_TOKEN_INFO_BYTES,
    max_depth: 16,
};

/// The account a token belongs to, as the token-information answer names it.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Account {
    /// The call failed, or the answer named no address (CON-021, KC-288).
    Unknown,
    /// The address the answer named.
    Known(String),
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // An address is an identifier, kept out of anything that may reach a log (SEC-041).
        match self {
            Self::Unknown => f.write_str("Unknown"),
            Self::Known(_) => f.write_str("Known(<identifier>)"),
        }
    }
}

/// When a printed token expires.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Expiry {
    /// The answer gave the seconds left, counted from when the answer arrived, cut to
    /// [`MAX_TOKEN_LIFETIME`] (CON-050).
    Learned(Duration),
    /// The expiry was not learned: [`UNLEARNED_LIFETIME`] from when the token was printed.
    Assumed,
}

impl Expiry {
    /// The instant the token stops being used, given when `gcloud` printed it and when the
    /// token-information answer arrived.
    #[must_use]
    pub fn deadline(self, printed: MonotonicTime, answered: MonotonicTime) -> MonotonicTime {
        match self {
            Self::Learned(left) => answered.saturating_add(left),
            Self::Assumed => printed.saturating_add(UNLEARNED_LIFETIME),
        }
    }
}

/// What the token-information answer told.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TokenInfo {
    /// When the token expires.
    pub expiry: Expiry,
    /// Whose token it is.
    pub account: Account,
}

/// Reads the token-information answer: `Some((status, body))` when the call returned an answer,
/// `None` when it failed (no connection, a timeout, a refusal by the egress policy).
///
/// Only a 200 answer is read. A failed call, any other status, an answer above
/// [`MAX_TOKEN_INFO_BYTES`] or one that is not a JSON object teaches nothing: the expiry is then
/// [`Expiry::Assumed`] and the account [`Account::Unknown`].
#[must_use]
pub fn read_token_info(answer: Option<(u16, &[u8])>) -> TokenInfo {
    let unknown = TokenInfo {
        expiry: Expiry::Assumed,
        account: Account::Unknown,
    };
    let Some((200, body)) = answer else {
        return unknown;
    };
    let Ok(document) = json::read(body, LIMITS) else {
        return unknown;
    };
    let expiry = document
        .member("expires_in")
        .and_then(json::Node::as_whole_number)
        .map_or(Expiry::Assumed, |seconds| {
            // CON-050: never longer than twelve hours, whatever the answer says.
            Expiry::Learned(Duration::from_secs(seconds).min(MAX_TOKEN_LIFETIME))
        });
    let account = document
        .member("email")
        .and_then(json::Node::as_text)
        .map(json::Text::as_str)
        .filter(|address| !address.is_empty())
        .map_or(Account::Unknown, |address| {
            Account::Known(address.to_owned())
        });
    TokenInfo { expiry, account }
}

/// The principal a connection has recorded.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Principal {
    /// Not yet known: the connection was created while the account was unknown, and is labelled
    /// "Unknown" (CON-021).
    Unknown,
    /// The account the user confirmed.
    Known(String),
}

impl std::fmt::Debug for Principal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown => f.write_str("Unknown"),
            Self::Known(_) => f.write_str("Known(<identifier>)"),
        }
    }
}

/// Whether a printed token may be used on a connection (CON-021).
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum TokenCheck {
    /// Use the token.
    Use,
    /// Use the token, and ask the user to confirm this address as the connection's principal:
    /// the first address an answer names for a connection whose principal is unknown becomes its
    /// principal only once the user confirms it.
    UseAndOfferPrincipal(String),
    /// Do not use it: the principal is known and the account could not be confirmed. The
    /// connection needs attention and says so.
    AccountNotConfirmed,
    /// Do not use it: the token belongs to another account. The connection needs attention and
    /// names both, as CON-101 does.
    AccountMismatch {
        /// The connection's principal.
        principal: String,
        /// The account the token belongs to.
        account: String,
    },
}

impl std::fmt::Debug for TokenCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Use => f.write_str("Use"),
            Self::UseAndOfferPrincipal(_) => f.write_str("UseAndOfferPrincipal(<identifier>)"),
            Self::AccountNotConfirmed => f.write_str("AccountNotConfirmed"),
            Self::AccountMismatch { .. } => f.write_str("AccountMismatch(<identifiers>)"),
        }
    }
}

impl TokenCheck {
    /// Whether the token may be used.
    #[must_use]
    pub const fn uses_token(&self) -> bool {
        matches!(self, Self::Use | Self::UseAndOfferPrincipal(_))
    }
}

/// Two addresses name the same account. Google writes addresses in lower case; one typed or
/// stored with other capitals is still the same account.
pub(crate) fn same_address(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Whether the token of `account` may be used on a connection whose principal is `principal`.
#[must_use]
pub fn check_token(principal: &Principal, account: &Account) -> TokenCheck {
    match (principal, account) {
        (Principal::Unknown, Account::Unknown) => TokenCheck::Use,
        (Principal::Unknown, Account::Known(address)) => {
            TokenCheck::UseAndOfferPrincipal(address.clone())
        }
        (Principal::Known(_), Account::Unknown) => TokenCheck::AccountNotConfirmed,
        (Principal::Known(expected), Account::Known(found)) if same_address(expected, found) => {
            TokenCheck::Use
        }
        (Principal::Known(expected), Account::Known(found)) => TokenCheck::AccountMismatch {
            principal: expected.clone(),
            account: found.clone(),
        },
    }
}

/// Whether `address` is a service account's: it ends in `.gserviceaccount.com` (CON-023).
#[must_use]
pub fn is_service_account(address: &str) -> bool {
    let length = address.len();
    length > SERVICE_ACCOUNT_SUFFIX.len()
        && address
            .get(length.saturating_sub(SERVICE_ACCOUNT_SUFFIX.len())..)
            .is_some_and(|end| end.eq_ignore_ascii_case(SERVICE_ACCOUNT_SUFFIX))
}

/// How a connection holds its credential, as far as the requests it makes are concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CredentialKind {
    /// A service account key (CON-010).
    ServiceAccountKey,
    /// The user's `gcloud` sign-in (CON-021).
    Gcloud,
    /// A token the user pasted (CON-026).
    PastedToken,
    /// A Google sign-in with the user's OAuth client (CON-080): a user credential, whose
    /// connection may choose to send no `x-goog-user-project` (CON-023).
    GoogleSignIn,
}

/// Whether requests carry the `x-goog-user-project` header (CON-023, CON-029).
///
/// Never for a service account key. For a `gcloud` connection, unless the account the
/// token-information answer named is a service account: while it is unknown, the header is sent.
/// Always for a pasted token, which is a user credential (CON-029) and is never inspected, and
/// for a Google sign-in unless its connection chose to send none, which is the caller's to apply
/// (CON-023).
#[must_use]
pub fn sends_user_project(kind: CredentialKind, account: &Account) -> bool {
    match kind {
        CredentialKind::ServiceAccountKey => false,
        CredentialKind::PastedToken | CredentialKind::GoogleSignIn => true,
        CredentialKind::Gcloud => match account {
            Account::Unknown => true,
            Account::Known(address) => !is_service_account(address),
        },
    }
}

#[cfg(test)]
mod tests;
