//! The exchange of the code, and who signed in (CON-131, CON-130, CON-101, SEC-061, KC-365,
//! KC-366, KC-375).
//!
//! The exchange is a `POST` to the constant token endpoint with a form body that carries the
//! code, the verifier, the client ID, the secret, the redirect address and the grant type; none
//! of them is ever in the URL or a header (SEC-024). The answer is read within the token
//! endpoint's limit (SEC-061) into the access token, its lifetime (at most twelve hours,
//! CON-050), the refresh token, the scopes granted, and the `sub` and `email` of the ID token's
//! payload.
//!
//! The ID token's signature is not checked: KC-375 allows that for a token received directly
//! from Google's token endpoint over HTTPS. Its two values are therefore held in types that can
//! do nothing but name the account ([`AccountIdentity::address`]) and recognise it
//! ([`Subject::same_account`], and the stored form a credential keeps to recognise it later).

use std::fmt;

use firecraft_model::{Category, Error, OutsideText, SecretBytes, error_code, text};
use firecraft_ports::{DestinationClass, HttpRequest, Method, Url};

use super::client::OAuthClient;
use super::form;
use super::request::{PkceVerifier, RedirectAddress};
use super::scopes::GrantedScopes;
use crate::base64::decode_url_safe;
use crate::json::{self, ReadError};
use crate::oauth_answer::{LIMITS, MAX_TOKEN_ANSWER_BYTES, read_error, take_bearer};
use crate::token::MAX_TOKEN_BYTES;
use crate::token_answer::IssuedToken;
use crate::{FORM_CONTENT_TYPE, TOKEN_ENDPOINT};

/// The longest `sub` accepted, in bytes (KC-375).
pub const MAX_SUBJECT_BYTES: usize = 255;

/// The code Google's redirect carried: in memory that erases itself (SEC-012), used once, in the
/// exchange's form body, and never printed.
pub struct AuthorizationCode(SecretBytes);

impl AuthorizationCode {
    /// The code, if it is not empty.
    #[must_use]
    pub fn new(code: SecretBytes) -> Option<Self> {
        (!code.is_empty()).then_some(Self(code))
    }

    /// The code.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }
}

impl fmt::Debug for AuthorizationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuthorizationCode(<redacted>)")
    }
}

/// A refresh token of a Google sign-in: kept in the vault and nowhere else (CON-135, SEC-001),
/// in memory that erases itself, never printed. Only text of the shape Google writes is taken:
/// 1 to 8 KiB of printable ASCII without a space.
pub struct RefreshToken(SecretBytes);

impl RefreshToken {
    /// The token, if `bytes` has a refresh token's shape. Anything else is dropped, and erased.
    #[must_use]
    pub fn from_secret(bytes: SecretBytes) -> Option<Self> {
        let text = bytes.expose();
        let shaped = !text.is_empty()
            && text.len() <= MAX_TOKEN_BYTES
            && text.iter().all(|byte| (0x21..=0x7e).contains(byte));
        shaped.then_some(Self(bytes))
    }

    /// The token. Every call site is a place where it is sent or stored.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }
}

impl fmt::Debug for RefreshToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RefreshToken(<redacted>)")
    }
}

/// What an answer of the token endpoint says about a refresh token (CON-131, CON-135).
pub(super) enum RefreshMember {
    /// The answer carries none: no `refresh_token` member, `null`, or the empty string, which
    /// holds no token and so drops nothing Google sent.
    Absent,
    /// A refresh token of the shape [`RefreshToken::from_secret`] takes.
    Usable(RefreshToken),
    /// A member that is there and not empty but is no usable token: not a string, or text that
    /// [`RefreshToken::from_secret`] refuses. The answer must not be used, since using it would
    /// drop the token Google sent. What it held is erased and never described.
    Unusable,
}

/// Takes the `refresh_token` member out of `answer` and says which of the three it is.
pub(super) fn take_refresh_token(answer: &mut json::Node) -> RefreshMember {
    let Some(member) = answer.take_member("refresh_token") else {
        return RefreshMember::Absent;
    };
    match member.value {
        json::Value::Null => RefreshMember::Absent,
        json::Value::String(text) if text.bytes().is_empty() => RefreshMember::Absent,
        json::Value::String(text) => RefreshToken::from_secret(text.into_secret())
            .map_or(RefreshMember::Unusable, RefreshMember::Usable),
        _ => RefreshMember::Unusable,
    }
}

/// The `sub` of the ID token: Google's stable identifier of the account, 1 to 255 printable ASCII
/// characters without a space (CON-131, KC-375). It recognises the account and nothing else: it
/// can be compared, stored with the credential and given back as `login_hint` (CON-080).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Subject(String);

impl Subject {
    /// The subject, if `text` is one: also how the store gives a stored one back.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let valid = !text.is_empty()
            && text.len() <= MAX_SUBJECT_BYTES
            && text.bytes().all(|byte| (0x21..=0x7e).contains(&byte));
        valid.then(|| Self(text.to_owned()))
    }

    /// Whether `other` is the same account (CON-130, CON-135).
    #[must_use]
    pub fn same_account(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    /// The form the credential keeps, to recognise the account later (CON-135).
    #[must_use]
    pub fn stored_form(&self) -> &str {
        &self.0
    }

    /// The value of `login_hint` (CON-080, KC-360), which the address percent-encodes.
    pub(super) fn login_hint(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // An account identifier: never in a log (SEC-041).
        f.write_str("Subject(<identifier>)")
    }
}

/// Who signed in: the `sub`, which identifies the account, and the address, which names it and
/// can change (CON-131, KC-375).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct AccountIdentity {
    sub: Subject,
    address: Option<OutsideText>,
}

impl AccountIdentity {
    /// An identity as the store gives it back.
    #[must_use]
    pub const fn new(sub: Subject, address: Option<OutsideText>) -> Self {
        Self { sub, address }
    }

    /// The `sub`.
    #[must_use]
    pub const fn sub(&self) -> &Subject {
        &self.sub
    }

    /// The address, cleaned for showing (SEC-128), if the ID token named one.
    #[must_use]
    pub const fn address(&self) -> Option<&OutsideText> {
        self.address.as_ref()
    }
}

impl fmt::Debug for AccountIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountIdentity")
            .field("sub", &self.sub)
            .field("address", &self.address.as_ref().map(|_| "<identifier>"))
            .finish()
    }
}

/// What a successful exchange gave.
#[derive(Debug)]
pub struct Exchanged {
    /// The access token and its lifetime, at most twelve hours (CON-050).
    pub access: IssuedToken,
    /// The refresh token, if the answer carried one: whether its absence refuses the sign-in
    /// depends on the kind of sign-in ([`super::unsettled::refresh_token_rule`]).
    pub refresh: Option<RefreshToken>,
    /// The scopes granted (CON-105).
    pub granted: GrantedScopes,
    /// Who signed in.
    pub account: AccountIdentity,
}

/// Why an exchange gave nothing usable: exactly one of these. The access token, if the answer
/// had one, is dropped with it (CON-131).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ExchangeFailure {
    /// The answer carried no refresh token (CON-131, KC-366). Google may be keeping an earlier
    /// grant: removing FireCraft's access in the Google Account (KC-387) and signing in again
    /// gives a new one.
    MissingRefreshToken,
    /// The token type was not `Bearer`.
    NotBearer,
    /// The answer carried no ID token, or one that is not a JWT whose payload is a JSON object.
    MissingIdToken,
    /// The ID token's payload named no `sub` of 1 to 255 printable ASCII characters without a
    /// space (KC-375).
    InvalidSubject,
    /// An object in the answer, or in the ID token's payload, named a member twice (SEC-061).
    RepeatedMember,
    /// A 200 answer that is not JSON, is larger than 64 KiB or deeper than 16, lacks a usable
    /// access token or lifetime, or carries a refresh token that is not empty and not usable.
    Malformed,
    /// The token endpoint refused the code with an OAuth error, such as `invalid_grant` for a
    /// code that was used or a verifier that does not match (KC-368). The code is cleaned for
    /// showing (SEC-128).
    Refused {
        /// The `error` code.
        code: OutsideText,
    },
    /// `invalid_client` or `unauthorized_client`: Google refused the client (KC-268).
    ClientRefused,
    /// A rate limit or a server error: try again later.
    Unavailable {
        /// The status.
        status: u16,
    },
    /// Any other status, or a refusal without an OAuth error.
    Unexpected {
        /// The status.
        status: u16,
    },
    /// The request could not be sent or the answer not read: the port's error.
    NotSent(Error),
    /// A sign-in again, or a grant of one more scope, answered by another account than the
    /// credential's, compared by `sub` (CON-130, CON-101). Both addresses are named.
    DifferentAccount {
        /// The address of the account FireCraft holds, as it was stored.
        held: Option<OutsideText>,
        /// The address of the account that signed in.
        signed_in: Option<OutsideText>,
    },
}

impl ExchangeFailure {
    /// The failure as the application's error, with no text from the answer: the cleaned
    /// code of a refusal is for the screen, which reads it from the failure itself.
    #[must_use]
    pub fn to_error(&self) -> Error {
        match self {
            Self::MissingRefreshToken => Error::new(
                Category::Auth,
                error_code!("auth.google.exchange.no_refresh_token"),
            ),
            Self::NotBearer => Error::new(
                Category::Internal,
                error_code!("auth.google.exchange.not_bearer"),
            ),
            Self::MissingIdToken => Error::new(
                Category::Internal,
                error_code!("auth.google.exchange.no_id_token"),
            ),
            Self::InvalidSubject => Error::new(
                Category::Internal,
                error_code!("auth.google.exchange.invalid_sub"),
            ),
            Self::RepeatedMember => Error::new(
                Category::Internal,
                error_code!("auth.google.exchange.repeated_member"),
            ),
            Self::Malformed => Error::new(
                Category::Internal,
                error_code!("auth.google.exchange.malformed"),
            )
            .with_fact(text!("limit_bytes"), MAX_TOKEN_ANSWER_BYTES),
            Self::Refused { .. } => {
                Error::new(Category::Auth, error_code!("auth.google.exchange.refused"))
            }
            Self::ClientRefused => Error::new(
                Category::Auth,
                error_code!("auth.google.exchange.client_refused"),
            ),
            Self::Unavailable { status } if *status == 429 => Error::new(
                Category::Quota,
                error_code!("auth.google.exchange.rate_limited"),
            )
            .with_fact(text!("status"), *status),
            Self::Unavailable { status } => Error::new(
                Category::Network,
                error_code!("auth.google.exchange.unavailable"),
            )
            .with_fact(text!("status"), *status),
            Self::Unexpected { status } => Error::new(
                Category::Internal,
                error_code!("auth.google.exchange.unexpected_answer"),
            )
            .with_fact(text!("status"), *status),
            Self::NotSent(error) => error.clone(),
            Self::DifferentAccount { .. } => Error::new(
                Category::Auth,
                error_code!("auth.google.exchange.different_account"),
            ),
        }
    }
}

/// The exchange request (CON-131, KC-365): a `POST` to the constant token endpoint with the form
/// content type and a form body that carries `code`, `code_verifier`, `client_id`,
/// `client_secret`, `redirect_uri` and `grant_type=authorization_code`, each percent-encoded,
/// handed to the request as a secret (SEC-005, SEC-024). `code` is consumed and erased.
///
/// # Errors
///
/// None in practice: the endpoint and the header are constants.
pub fn exchange_request(
    client: &OAuthClient,
    code: AuthorizationCode,
    verifier: &PkceVerifier,
    redirect: RedirectAddress,
) -> Result<HttpRequest, Error> {
    let redirect_text = redirect.as_text();
    let body = form::form_body(&[
        ("code", code.expose()),
        ("code_verifier", verifier.expose()),
        ("client_id", client.id().as_str().as_bytes()),
        ("client_secret", client.secret().expose()),
        ("redirect_uri", redirect_text.as_bytes()),
        ("grant_type", b"authorization_code"),
    ])?;
    drop(code);
    token_endpoint_request(body)
}

/// A `POST` of `body` to the constant token endpoint, with the form content type.
pub(super) fn token_endpoint_request(body: SecretBytes) -> Result<HttpRequest, Error> {
    let url = Url::parse(TOKEN_ENDPOINT)
        .map_err(|_| Error::new(Category::Internal, error_code!("auth.google.endpoint")))?;
    Ok(
        HttpRequest::new(DestinationClass::RealProject, Method::Post, url)?
            .with_header("content-type", FORM_CONTENT_TYPE)?
            .with_secret_body(body),
    )
}

/// What a refusal of the token endpoint is, for the exchange (CON-131).
fn refusal(status: u16, body: &[u8]) -> ExchangeFailure {
    match status {
        400 | 401 => match read_error(body) {
            Some(error)
                if matches!(
                    error.code.as_str(),
                    "invalid_client" | "unauthorized_client"
                ) =>
            {
                ExchangeFailure::ClientRefused
            }
            Some(error) => ExchangeFailure::Refused {
                code: OutsideText::clean(&error.code),
            },
            None => ExchangeFailure::Unexpected { status },
        },
        429 | 500..=599 => ExchangeFailure::Unavailable { status },
        _ => ExchangeFailure::Unexpected { status },
    }
}

/// Reads the answer to the exchange: its status and its body, which the caller read with
/// `HttpResponse::read_secret` within the token endpoint's limit.
///
/// The checks, in order: the status; the answer is a JSON object within 64 KiB and a depth of 16,
/// with no member named twice; `token_type` is `Bearer`; a usable access token and lifetime; an
/// ID token whose payload, within the same limit and with no member named twice, names a valid
/// `sub`. Unknown members are ignored (KC-366). The refresh token is read when it is there; one
/// that is there, not empty and not usable makes the answer malformed.
///
/// # Errors
///
/// The one [`ExchangeFailure`] that applies.
pub fn read_exchange_answer(status: u16, body: &[u8]) -> Result<Exchanged, ExchangeFailure> {
    if status != 200 {
        return Err(refusal(status, body));
    }
    let mut answer = json::read(body, LIMITS).map_err(|error| match error {
        ReadError::RepeatedName(_) => ExchangeFailure::RepeatedMember,
        ReadError::TooLarge | ReadError::TooDeep(_) | ReadError::NotJson(_) => {
            ExchangeFailure::Malformed
        }
    })?;
    if !matches!(answer.value, json::Value::Object(_)) {
        return Err(ExchangeFailure::Malformed);
    }
    let bearer = answer
        .member("token_type")
        .and_then(json::Node::as_text)
        .is_some_and(|kind| kind.as_str().eq_ignore_ascii_case("bearer"));
    if !bearer {
        return Err(ExchangeFailure::NotBearer);
    }
    let (token, lifetime) = take_bearer(&mut answer).ok_or(ExchangeFailure::Malformed)?;
    let account = answer
        .member("id_token")
        .and_then(json::Node::as_text)
        .ok_or(ExchangeFailure::MissingIdToken)
        .and_then(|id_token| read_id_token(id_token.bytes()))?;
    // A refresh token that is there but unusable is not an absent one: reading it as absent
    // would refuse a first sign-in with the wrong remedy, or keep the stored token while the new
    // one is dropped (CON-131, CON-135).
    let refresh = match take_refresh_token(&mut answer) {
        RefreshMember::Absent => None,
        RefreshMember::Usable(token) => Some(token),
        RefreshMember::Unusable => return Err(ExchangeFailure::Malformed),
    };
    let granted = GrantedScopes::from_answer(
        answer
            .member("scope")
            .and_then(json::Node::as_text)
            .map(json::Text::as_str),
    );
    Ok(Exchanged {
        access: IssuedToken { token, lifetime },
        refresh,
        granted,
        account,
    })
}

/// Reads who signed in from an ID token: the payload, its second part, decoded from base64url and
/// read as JSON within the token endpoint's limit (SEC-061). The signature is not checked
/// (KC-375).
fn read_id_token(id_token: &[u8]) -> Result<AccountIdentity, ExchangeFailure> {
    let mut parts = id_token.split(|byte| *byte == b'.');
    let (Some(_header), Some(payload), Some(_signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ExchangeFailure::MissingIdToken);
    };
    let payload = decode_url_safe(payload).ok_or(ExchangeFailure::MissingIdToken)?;
    let claims = json::read(payload.expose(), LIMITS).map_err(|error| match error {
        ReadError::RepeatedName(_) => ExchangeFailure::RepeatedMember,
        ReadError::TooLarge | ReadError::TooDeep(_) | ReadError::NotJson(_) => {
            ExchangeFailure::MissingIdToken
        }
    })?;
    if !matches!(claims.value, json::Value::Object(_)) {
        return Err(ExchangeFailure::MissingIdToken);
    }
    let sub = claims
        .member("sub")
        .and_then(json::Node::as_text)
        .and_then(|sub| Subject::new(sub.as_str()))
        .ok_or(ExchangeFailure::InvalidSubject)?;
    let address = claims
        .member("email")
        .and_then(json::Node::as_text)
        .map(|email| OutsideText::clean(email.as_str()));
    Ok(AccountIdentity::new(sub, address))
}

#[cfg(test)]
pub(crate) mod tests;
