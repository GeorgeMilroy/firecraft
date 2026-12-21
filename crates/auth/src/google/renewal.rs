//! Renewing a Google sign-in's access token, and Google's refusals (CON-130, CON-131, CON-133,
//! CON-135, CON-051, KC-268, KC-365, KC-368 to KC-372).
//!
//! The renewal is a `POST` to the constant token endpoint with a form body that carries
//! `client_id`, `client_secret`, `grant_type=refresh_token` and `refresh_token`, always with the
//! client the credential records (CON-133). Its answer is exactly one of:
//!
//! - a token, together with a new refresh token when the answer carries one, which the caller
//!   stores before it uses the access token (CON-135): [`Renewal::into_step`] reaches the access
//!   token only through the step that hands over the refresh token;
//! - the grant ended (`invalid_grant`), with the cause "the organization requires a new
//!   sign-in" only for the `error_subtype` `invalid_rapt` (KC-368, KC-372);
//! - Google refused the client (`invalid_client`, `unauthorized_client`, KC-268);
//! - any other error code, kept as that code, cleaned for showing (SEC-128);
//! - an ordinary failure that may be tried again (CON-051): every failure that is not a refusal.
//!
//! The answer's `error_description` is never read ([`crate::oauth_answer::OAuthError`] has no
//! place for it, ARC-051), and CON-015's clock rule does not apply: a renewal carries no time.

use std::time::Duration;

use firecraft_model::{Category, Error, OutsideText, error_code, text};
use firecraft_ports::HttpRequest;

use super::client::OAuthClient;
use super::exchange::{RefreshMember, RefreshToken, take_refresh_token, token_endpoint_request};
use super::form;
use super::kept::Kept;
use super::scopes::GrantedScopes;
use crate::json;
use crate::oauth_answer::{LIMITS, read_error, take_bearer};
use crate::token::AccessToken;
use crate::token_answer::IssuedToken;

/// The renewal request (CON-130, KC-365), with the client the credential records (CON-133).
///
/// # Errors
///
/// None in practice: the endpoint and the header are constants.
pub fn refresh_request(client: &OAuthClient, refresh: &RefreshToken) -> Result<HttpRequest, Error> {
    let body = form::form_body(&[
        ("client_id", client.id().as_str().as_bytes()),
        ("client_secret", client.secret().expose()),
        ("grant_type", b"refresh_token"),
        ("refresh_token", refresh.expose()),
    ])?;
    token_endpoint_request(body)
}

/// A renewed access token, not yet usable: see [`Renewal::into_step`].
#[derive(Debug)]
pub struct Renewal {
    token: AccessToken,
    lifetime: Duration,
    granted: Option<GrantedScopes>,
    rotated: Option<RefreshToken>,
}

impl Renewal {
    /// The scopes the answer says are granted, when it lists them.
    #[must_use]
    pub const fn granted(&self) -> Option<&GrantedScopes> {
        self.granted.as_ref()
    }

    /// The next step: the token, or first the new refresh token to store.
    #[must_use]
    pub fn into_step(self) -> RenewalStep {
        let issued = IssuedToken {
            token: self.token,
            lifetime: self.lifetime,
        };
        match self.rotated {
            None => RenewalStep::Ready(issued),
            Some(refresh) => RenewalStep::StoreFirst(Rotated {
                refresh,
                pending: PendingToken::new(issued),
            }),
        }
    }
}

/// What a renewal leaves the caller to do.
#[derive(Debug)]
pub enum RenewalStep {
    /// The answer carried no new refresh token: the access token can be used.
    Ready(IssuedToken),
    /// The answer carried a new refresh token, which replaces the stored one before the access
    /// token is used (CON-135).
    StoreFirst(Rotated),
}

/// A new refresh token and the access token that waits for it to be stored.
#[derive(Debug)]
pub struct Rotated {
    refresh: RefreshToken,
    pending: PendingToken,
}

impl Rotated {
    /// The new refresh token, to store in the vault, and the access token, which
    /// [`PendingToken::stored`] gives for the proof of that write.
    #[must_use]
    pub fn hand_over(self) -> (RefreshToken, PendingToken) {
        (self.refresh, self.pending)
    }
}

/// An access token that may be used once what came with it is stored: the new refresh token of a
/// renewal (CON-135), or the credential of a sign-in (CON-132). Only this crate makes one.
#[derive(Debug)]
pub struct PendingToken(IssuedToken);

impl PendingToken {
    /// Holds `issued` back until it is stored.
    pub(crate) const fn new(issued: IssuedToken) -> Self {
        Self(issued)
    }

    /// The access token, in exchange for the proof that the write it waits for was made
    /// (CON-135, CON-132): see [`super::kept`].
    #[must_use]
    pub fn stored<K: Kept>(self, kept: K) -> IssuedToken {
        drop(kept);
        self.0
    }
}

/// What ended a grant, as far as a documented field names it (CON-130).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrantEndCause {
    /// No field names it: the user removed the access, the token went unused for six months, the
    /// account passed the limit of grants for this client, a client in "Testing" reached its
    /// seven days, or an administrator's session length ran out (KC-368 to KC-372).
    NotNamed,
    /// `error_subtype` `invalid_rapt`: the organization requires a new sign-in (KC-368, KC-372).
    OrganizationRequiresSignIn,
}

/// Which client refusal Google answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientRefusal {
    /// `invalid_client`.
    InvalidClient,
    /// `unauthorized_client`.
    UnauthorizedClient,
}

/// Why a renewal gave no token: exactly one of these (CON-130, CON-051).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RenewalFailure {
    /// `invalid_grant`: the grant has ended. The connections need attention, with **Sign in
    /// again**; the grant is not revoked afterwards (CON-106).
    GrantEnded(GrantEndCause),
    /// Google refused the client: the connections need attention, with the offer to supply the
    /// client again (CON-133).
    ClientRefused(ClientRefusal),
    /// Another OAuth error code, shown as that code (CON-130).
    Refused {
        /// The code, cleaned for showing (SEC-128).
        code: OutsideText,
    },
    /// Not a refusal: a network failure, a rate limit, a server error or an answer that could
    /// not be read. An ordinary error that may be tried again (CON-051).
    Transient {
        /// The status, when an answer arrived.
        status: Option<u16>,
    },
}

impl RenewalFailure {
    /// Whether the connections go into the "needs attention" state (CON-130, CON-053).
    #[must_use]
    pub const fn needs_attention(&self) -> bool {
        !matches!(self, Self::Transient { .. })
    }

    /// The failure as the application's error.
    #[must_use]
    pub fn to_error(&self) -> Error {
        match self {
            Self::GrantEnded(GrantEndCause::NotNamed) => Error::new(
                Category::Auth,
                error_code!("auth.google.renewal.grant_ended"),
            ),
            Self::GrantEnded(GrantEndCause::OrganizationRequiresSignIn) => Error::new(
                Category::Auth,
                error_code!("auth.google.renewal.organization_requires_sign_in"),
            ),
            Self::ClientRefused(refusal) => {
                let name = match refusal {
                    ClientRefusal::InvalidClient => text!("invalid_client"),
                    ClientRefusal::UnauthorizedClient => text!("unauthorized_client"),
                };
                Error::new(
                    Category::Auth,
                    error_code!("auth.google.renewal.client_refused"),
                )
                .with_fact(text!("error"), name)
            }
            Self::Refused { .. } => {
                Error::new(Category::Auth, error_code!("auth.google.renewal.refused"))
            }
            Self::Transient { status: Some(429) } => Error::new(
                Category::Quota,
                error_code!("auth.google.renewal.rate_limited"),
            )
            .with_fact(text!("status"), 429_u16),
            Self::Transient { status } => {
                let error = Error::new(
                    Category::Network,
                    error_code!("auth.google.renewal.unavailable"),
                );
                match status {
                    Some(status) => error.with_fact(text!("status"), *status),
                    None => error,
                }
            }
        }
    }
}

/// Reads the answer to a renewal: its status and its body, which the caller read with
/// `HttpResponse::read_secret` within the token endpoint's limit (SEC-061).
///
/// # Errors
///
/// The one [`RenewalFailure`] that applies.
pub fn read_renewal_answer(status: u16, body: &[u8]) -> Result<Renewal, RenewalFailure> {
    if status == 200 {
        return success(body).ok_or(RenewalFailure::Transient {
            status: Some(status),
        });
    }
    let refusal = matches!(status, 400 | 401)
        .then(|| read_error(body))
        .flatten();
    let Some(error) = refusal else {
        return Err(RenewalFailure::Transient {
            status: Some(status),
        });
    };
    Err(match error.code.as_str() {
        "invalid_grant" => {
            RenewalFailure::GrantEnded(if error.subtype.as_deref() == Some("invalid_rapt") {
                GrantEndCause::OrganizationRequiresSignIn
            } else {
                GrantEndCause::NotNamed
            })
        }
        "invalid_client" => RenewalFailure::ClientRefused(ClientRefusal::InvalidClient),
        "unauthorized_client" => RenewalFailure::ClientRefused(ClientRefusal::UnauthorizedClient),
        other => RenewalFailure::Refused {
            code: OutsideText::clean(other),
        },
    })
}

/// A 200 answer: the bearer token, and the new refresh token and the scopes when it carries
/// them. Unknown members are ignored (KC-366). A refresh token that is there, not empty and not
/// usable makes the answer unusable (`None`): the access token must not be used while the token
/// Google sent is dropped (CON-135), and the stored grant is still good as far as FireCraft knows,
/// so the failure is one that may be tried again.
fn success(body: &[u8]) -> Option<Renewal> {
    let mut answer = json::read(body, LIMITS).ok()?;
    let (token, lifetime) = take_bearer(&mut answer)?;
    let rotated = match take_refresh_token(&mut answer) {
        RefreshMember::Absent => None,
        RefreshMember::Usable(refresh) => Some(refresh),
        RefreshMember::Unusable => return None,
    };
    let granted = answer
        .member("scope")
        .and_then(json::Node::as_text)
        .map(|scope| GrantedScopes::from_answer(Some(scope.as_str())));
    Some(Renewal {
        token,
        lifetime,
        granted,
        rotated,
    })
}

#[cfg(test)]
mod tests;
