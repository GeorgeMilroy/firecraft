//! The two places where the token sources rest on register entries that were not settled when
//! they were written. Each is one function, and each has a test that states the assumption, so
//! that settling the entry changes one place.
//!
//! - KC-271, settled since (Observed, 2026-12-21): Google's token endpoint sends
//!   a `Date` header with its `invalid_grant` answer and exposes it to a cross-origin page.
//!   [`server_date`] reads it wherever the platform's HTTP adapter gives it; without it the cause
//!   is "the clock or the key". The decision rests on whether the header was read, never on the
//!   platform (CON-015).
//! - KC-353 (what token information answers to a real token): only Google's library code
//!   (KC-352) and its documented samples (KC-287) describe a successful answer.
//!   [`ask_token_info`] makes the one call of CON-021 and gives what it learned, and every
//!   member that is missing or unreadable has the meaning CON-021 gives it.

use firecraft_ports::HttpClient;
use firecraft_ports::http::{HttpResponse, limits};

use crate::token::AccessToken;
use crate::token_info::{TokenInfo, read_token_info, token_info_request};

/// The `Date` header of the token endpoint's answer, as text, when the answer carries one the
/// platform lets FireCraft read (KC-270, KC-271, KC-299). The web adapter gives a response only
/// the headers a page may read, so there this is `None` when the endpoint does not expose `Date`;
/// Google's token endpoint was seen to expose it (KC-271). Either way the caller decides by
/// whether a value came back, never by the platform (CON-015).
#[must_use]
pub fn server_date(response: &HttpResponse) -> Option<String> {
    response
        .header("date")
        .and_then(|value| std::str::from_utf8(value).ok())
        .map(str::to_owned)
}

/// Asks Google's token-information endpoint about `token`, a token `gcloud` printed (CON-021,
/// KC-352): one `POST`, the token only in the `Authorization` header, no body. The answer is
/// read under the limit of SEC-061. A call that fails or is refused teaches nothing: the expiry is
/// then assumed and the account unknown, as CON-021 says.
pub async fn ask_token_info(http: &dyn HttpClient, token: &AccessToken) -> TokenInfo {
    let Ok(request) = token_info_request(token) else {
        return read_token_info(None);
    };
    let Ok(response) = http.send(request).await else {
        return read_token_info(None);
    };
    let status = response.status;
    match response.read_to_end(limits::TOKEN_ANSWER).await {
        Ok(body) => read_token_info(Some((status, &body))),
        Err(_) => read_token_info(None),
    }
}
