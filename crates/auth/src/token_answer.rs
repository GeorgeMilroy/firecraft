//! Reading the token endpoint's answer to the JWT bearer grant (CON-015, CON-053, KC-262 to
//! KC-271).
//!
//! The answer is read from its status, its body and its `Date` header, and becomes either a token
//! with its lifetime or exactly one classified failure. The classification uses the status and
//! the documented `error` field only:
//!
//! - RFC 6749 section 5.2 (KC-268): an error answer has status 400 (401 for `invalid_client`) and
//!   a JSON body whose `error` member names the error.
//! - `invalid_grant` (KC-262, KC-263, KC-265, KC-269) is the code for a wrong clock, a key that
//!   is not the account's or was deleted, disabled or expired, and a badly encoded assertion.
//!   Google tells a wrong clock from a bad key only in `error_description` (KC-262), which is not
//!   a documented discriminator and is never read here (CON-015, ARC-051). The clock is judged by
//!   the answer's `Date` header instead (KC-270): more than five minutes from the device clock
//!   and the clock is the cause. Without a readable `Date` (on the web, KC-299, KC-271, or when the
//!   answer has none) the cause is "the clock or the key".
//! - `disabled_client` (KC-263) is a disabled key.
//! - What the endpoint answers for a deleted or disabled service account is not documented
//!   (KC-267, Open): until it is, every `invalid_grant` and `disabled_client` that is not a clock
//!   fault means the credential needs attention (CON-053), which is what this module returns.
//! - Each failure that the user can act on carries the fact `next`, the step to offer
//!   ([`NEXT_SET_CLOCK`] and the others below). Where the answer cannot tell two causes apart,
//!   the step names both: Google answers a deleted key and an account that does not exist with the
//!   same `invalid_grant`, told apart only by `error_description` (KC-263, KC-265), which is never
//!   read.
//! - A server error (5xx) or a rate limit (429) is transient. Anything else, including another
//!   OAuth error such as `invalid_scope` (KC-264), is an unexpected answer: a fault of the
//!   request, not of the credential.

use std::time::Duration;

use firecraft_model::{Category, Error, StaticText, UtcTime, error_code, text};

use crate::json;
use crate::oauth_answer::{LIMITS, read_error, take_bearer};
use crate::token::AccessToken;

pub use crate::oauth_answer::MAX_TOKEN_ANSWER_BYTES;

/// How far the device clock may be from the server's `Date` before the clock is named as the
/// cause of an `invalid_grant` (CON-015). How much skew the endpoint itself tolerates is not
/// documented (KC-266, Open); this threshold is FireCraft's own choice, as the row states it.
pub const CLOCK_TOLERANCE: Duration = Duration::from_secs(5 * 60);

/// A token the endpoint issued, with how long it lives from the moment the answer arrived.
#[derive(Debug)]
pub struct IssuedToken {
    /// The token.
    pub token: AccessToken,
    /// `expires_in`: at least one second, and at most [`crate::cache::MAX_TOKEN_LIFETIME`]
    /// whatever the answer named (CON-050).
    pub lifetime: Duration,
}

/// The step after a clock the token endpoint's `Date` shows to be wrong (CON-015): set the
/// device's clock right, then test again.
pub const NEXT_SET_CLOCK: StaticText = text!("set_clock");
/// The step after an `invalid_grant` whose answer carries no time (CON-015): the device's clock or
/// the key may be the cause, so the step names both, setting the clock right and giving the
/// connection a new key.
pub const NEXT_SET_CLOCK_OR_REPLACE_KEY: StaticText = text!("set_clock_or_replace_key");
/// The step after an `invalid_grant` from a server that agrees with the device's clock (CON-053):
/// the key was deleted, disabled or expired, or the service account was deleted (KC-263, KC-265,
/// KC-267). The answer does not tell these apart, so the step names both: a new key of the
/// service account, or a key of another service account where this one was deleted.
pub const NEXT_REPLACE_KEY_OR_ACCOUNT: StaticText = text!("replace_key_or_account");
/// The step after `disabled_client`, a disabled key (KC-263): enable the key in the Google Cloud
/// console, or give the connection a new key.
pub const NEXT_ENABLE_OR_REPLACE_KEY: StaticText = text!("enable_or_replace_key");

/// The OAuth error codes that mean the credential stopped working (CON-053).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrantError {
    /// `invalid_grant`.
    InvalidGrant,
    /// `disabled_client`.
    DisabledClient,
}

/// Why no token was issued: exactly one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TokenFailure {
    /// `invalid_grant`, and the server's `Date` is more than [`CLOCK_TOLERANCE`] from the device
    /// clock: the clock is the cause, and both times are shown (CON-015). Not "needs attention".
    ClockWrong {
        /// The device clock when the answer arrived.
        device: UtcTime,
        /// The server's time, from `Date`.
        server: UtcTime,
    },
    /// `invalid_grant` without a readable `Date`: the device clock or the key may be the cause.
    /// The device's time is shown, and the connection needs attention (CON-015).
    ClockOrKey {
        /// The device clock when the answer arrived.
        device: UtcTime,
    },
    /// `invalid_grant` with a clock that agrees with the server, or `disabled_client`: the
    /// credential stopped working and the connection needs attention (CON-053).
    CredentialRefused {
        /// Which error the endpoint named.
        error: GrantError,
    },
    /// A server error or a rate limit: try again later.
    Unavailable {
        /// The status.
        status: u16,
    },
    /// Anything else: another OAuth error, a malformed or oversized answer, or an unexpected
    /// status. A fault of the request or of the server, not of the credential.
    Unexpected {
        /// The status.
        status: u16,
    },
}

impl TokenFailure {
    /// Whether the connection goes into the "needs attention" state (CON-015, CON-053).
    #[must_use]
    pub const fn needs_attention(&self) -> bool {
        matches!(
            self,
            Self::ClockOrKey { .. } | Self::CredentialRefused { .. }
        )
    }

    /// The failure as the application's error. A refused credential or a clock fault is `Auth`,
    /// with the step to offer as the fact `next`; a rate limit `Quota`; a server error
    /// `Network`; an unexpected answer `Internal`.
    #[must_use]
    pub fn to_error(&self) -> Error {
        match *self {
            Self::ClockWrong { device, server } => {
                Error::new(Category::Auth, error_code!("auth.token.clock_wrong"))
                    .with_fact(text!("device_time_ms"), device.millis_since_epoch())
                    .with_fact(text!("server_time_ms"), server.millis_since_epoch())
                    .with_fact(text!("next"), NEXT_SET_CLOCK)
            }
            Self::ClockOrKey { device } => {
                Error::new(Category::Auth, error_code!("auth.token.clock_or_key"))
                    .with_fact(text!("device_time_ms"), device.millis_since_epoch())
                    .with_fact(text!("next"), NEXT_SET_CLOCK_OR_REPLACE_KEY)
            }
            Self::CredentialRefused { error } => {
                let (name, next) = match error {
                    GrantError::InvalidGrant => {
                        (text!("invalid_grant"), NEXT_REPLACE_KEY_OR_ACCOUNT)
                    }
                    GrantError::DisabledClient => {
                        (text!("disabled_client"), NEXT_ENABLE_OR_REPLACE_KEY)
                    }
                };
                Error::new(Category::Auth, error_code!("auth.token.credential_refused"))
                    .with_fact(text!("error"), name)
                    .with_fact(text!("next"), next)
            }
            Self::Unavailable { status } if status == 429 => {
                Error::new(Category::Quota, error_code!("auth.token.rate_limited"))
                    .with_fact(text!("status"), status)
            }
            Self::Unavailable { status } => {
                Error::new(Category::Network, error_code!("auth.token.unavailable"))
                    .with_fact(text!("status"), status)
            }
            Self::Unexpected { status } => Error::new(
                Category::Internal,
                error_code!("auth.token.unexpected_answer"),
            )
            .with_fact(text!("status"), status),
        }
    }
}

/// Reads the token endpoint's answer.
///
/// `body` is the answer's body. It holds the token, so the caller reads it with
/// `HttpResponse::read_secret` into a buffer that erases itself and passes its bytes here; the
/// token is decoded straight into a buffer of its own that erases itself. `date` the value of its `Date` header, if the platform could read one;
/// `device_now` the device clock when the answer arrived.
///
/// # Errors
///
/// The one [`TokenFailure`] that applies.
pub fn read_token_answer(
    status: u16,
    body: &[u8],
    date: Option<&str>,
    device_now: UtcTime,
) -> Result<IssuedToken, TokenFailure> {
    match status {
        200 => success(body).ok_or(TokenFailure::Unexpected { status }),
        400 | 401 => Err(refusal(status, body, date, device_now)),
        429 | 500..=599 => Err(TokenFailure::Unavailable { status }),
        _ => Err(TokenFailure::Unexpected { status }),
    }
}

/// A 200 answer: `access_token`, `token_type` `Bearer` and a positive `expires_in` (RFC 6749
/// section 5.1, KC-001). Anything less is not a usable answer.
fn success(body: &[u8]) -> Option<IssuedToken> {
    let mut answer = json::read(body, LIMITS).ok()?;
    let (token, lifetime) = take_bearer(&mut answer)?;
    Some(IssuedToken { token, lifetime })
}

fn refusal(status: u16, body: &[u8], date: Option<&str>, device_now: UtcTime) -> TokenFailure {
    let error = read_error(body).and_then(|error| match error.code.as_str() {
        "invalid_grant" => Some(GrantError::InvalidGrant),
        "disabled_client" => Some(GrantError::DisabledClient),
        _ => None,
    });
    match error {
        Some(GrantError::DisabledClient) => TokenFailure::CredentialRefused {
            error: GrantError::DisabledClient,
        },
        Some(GrantError::InvalidGrant) => {
            match date.and_then(|value| crate::http_date::parse(value, device_now)) {
                None => TokenFailure::ClockOrKey { device: device_now },
                Some(server) if clock_differs(device_now, server) => TokenFailure::ClockWrong {
                    device: device_now,
                    server,
                },
                Some(_) => TokenFailure::CredentialRefused {
                    error: GrantError::InvalidGrant,
                },
            }
        }
        None => TokenFailure::Unexpected { status },
    }
}

/// Whether two times are more than [`CLOCK_TOLERANCE`] apart.
fn clock_differs(device: UtcTime, server: UtcTime) -> bool {
    let difference = device
        .millis_since_epoch()
        .abs_diff(server.millis_since_epoch());
    u128::from(difference) > CLOCK_TOLERANCE.as_millis()
}

#[cfg(test)]
mod tests;
