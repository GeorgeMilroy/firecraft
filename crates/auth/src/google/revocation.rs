//! Signing a Google account out, and when revoking is attempted at all (CON-106, CON-132,
//! CON-135, KC-175, KC-387 to KC-389).
//!
//! Revoking is a `POST` to the constant revocation endpoint with the refresh token in a form body
//! (`token=…`), never in the address (KC-175, SEC-024). It is given ten seconds. Success (200)
//! is a confirmed revocation; every other answer, and no answer, is a revocation that could not
//! be confirmed (KC-389), for which the screen names the Google Account page where the access is
//! removed by hand (KC-387). The credential is deleted whatever happened: that is the engine's.
//!
//! Revoking ends every grant of the account to any client of the same Google Cloud project, on
//! any device (KC-388). So it is attempted only when the user signs the account out, and never
//! otherwise ([`revocation_decision`]).

use std::time::Duration;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{Clock, DestinationClass, HttpClient, HttpRequest, Method, Url};

use super::exchange::RefreshToken;
use super::form;
use super::signin::{Raced, race};
use crate::FORM_CONTENT_TYPE;

/// Google's revocation endpoint (KC-175). A constant of the application.
pub const REVOCATION_ENDPOINT: &str = "https://oauth2.googleapis.com/revoke";

/// How long a revocation is given (CON-106).
pub const REVOCATION_TIME_LIMIT: Duration = Duration::from_secs(10);

/// The revocation request: the refresh token in the form body, as `token` (KC-175).
///
/// # Errors
///
/// None in practice: the endpoint and the header are constants.
pub fn revocation_request(token: &RefreshToken) -> Result<HttpRequest, Error> {
    let url = Url::parse(REVOCATION_ENDPOINT)
        .map_err(|_| Error::new(Category::Internal, error_code!("auth.google.endpoint")))?;
    Ok(
        HttpRequest::new(DestinationClass::RealProject, Method::Post, url)?
            .with_header("content-type", FORM_CONTENT_TYPE)?
            .with_secret_body(form::form_body(&[("token", token.expose())])?),
    )
}

/// What a revocation came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RevocationOutcome {
    /// Google answered 200.
    Confirmed,
    /// Any other answer, or none within ten seconds (KC-389): the screen names the Google Account
    /// page where the access is removed by hand (KC-387).
    NotConfirmed,
}

/// What an answer of the revocation endpoint means: only 200 confirms (KC-389). The body is not
/// read.
#[must_use]
pub const fn read_revocation_answer(status: u16) -> RevocationOutcome {
    if status == 200 {
        RevocationOutcome::Confirmed
    } else {
        RevocationOutcome::NotConfirmed
    }
}

/// Revokes `token`, giving it [`REVOCATION_TIME_LIMIT`] by `clock` (CON-106).
pub async fn revoke(
    http: &dyn HttpClient,
    clock: &dyn Clock,
    token: &RefreshToken,
) -> RevocationOutcome {
    let Ok(request) = revocation_request(token) else {
        return RevocationOutcome::NotConfirmed;
    };
    let sent = Box::pin(async move { http.send(request).await });
    match race(sent, clock.sleep(REVOCATION_TIME_LIMIT)).await {
        Raced::First(Ok(response)) => read_revocation_answer(response.status),
        Raced::First(Err(_)) | Raced::Second(()) => RevocationOutcome::NotConfirmed,
    }
}

/// Why FireCraft lets go of a Google sign-in's refresh token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CredentialDrop {
    /// The user signs the account out (`connections.remove_credential`, CON-106).
    SignOut,
    /// A connection of the account is removed, the last one included (CON-132, CON-054).
    ConnectionRemoved,
    /// The token is replaced by a grant that adds a scope (CON-105).
    ReplacedToAddScope,
    /// The token is replaced by a second sign-in of the same account and client (CON-135).
    ReplacedBySecondSignIn,
    /// The user declined to keep a newly signed-in account (CON-132).
    NewAccountDeclined,
    /// The user kept the earlier grant over a narrower new one: the new token is dropped
    /// (CON-135).
    EarlierGrantKept,
    /// The Credentials family is cleared, or **Erase all data** (LOC-002, SEC-092).
    DataCleared,
}

/// Whether a refresh token that FireCraft lets go of is revoked first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RevocationDecision {
    /// Revoke, then delete whatever the answer (CON-106).
    Revoke,
    /// Delete without revoking: revoking would end the account's other grants to the same Google
    /// Cloud project (KC-388).
    DeleteWithoutRevoking,
    /// Delete without revoking, and say that Google had already ended the grant: the last
    /// renewal was answered `invalid_grant` (CON-106).
    AlreadyEndedByGoogle,
}

/// Decides whether a refresh token let go of for `drop` is revoked (CON-106): only when the user
/// signs the account out, and not even then when the last renewal was answered `invalid_grant`.
#[must_use]
pub const fn revocation_decision(
    drop: CredentialDrop,
    last_renewal_ended_grant: bool,
) -> RevocationDecision {
    match drop {
        CredentialDrop::SignOut if last_renewal_ended_grant => {
            RevocationDecision::AlreadyEndedByGoogle
        }
        CredentialDrop::SignOut => RevocationDecision::Revoke,
        CredentialDrop::ConnectionRemoved
        | CredentialDrop::ReplacedToAddScope
        | CredentialDrop::ReplacedBySecondSignIn
        | CredentialDrop::NewAccountDeclined
        | CredentialDrop::EarlierGrantKept
        | CredentialDrop::DataCleared => RevocationDecision::DeleteWithoutRevoking,
    }
}

#[cfg(test)]
mod tests;
