//! What the token endpoint's answers have in common, whatever the grant: the bearer token of a
//! success (RFC 6749 section 5.1, KC-001, KC-366) and the error of a refusal (RFC 6749 section
//! 5.2, KC-268). The JWT bearer grant of a service account ([`crate::token_answer`]) and the
//! grants of a Google sign-in ([`crate::google`]) both read their answers here, so that the two
//! decide alike.
//!
//! A refusal is read from its `error` member, and from `error_subtype` where Google documents one
//! (KC-368). Its `error_description` and `error_uri` are never read: [`OAuthError`] has no place
//! for them, so no caller can decide by them or show them (ARC-051, CON-015, CON-130).

use std::time::Duration;

use crate::cache::MAX_TOKEN_LIFETIME;
use crate::json::{self, Limits};
use crate::token::AccessToken;

/// The largest answer read from the token endpoint, in bytes (SEC-061).
pub const MAX_TOKEN_ANSWER_BYTES: usize = 64 * 1024;

/// The nesting the reader accepts in an answer. The documented answers are flat objects.
pub(crate) const MAX_ANSWER_DEPTH: usize = 16;

/// The limits of every answer of the token endpoint (SEC-061).
pub(crate) const LIMITS: Limits = Limits {
    max_bytes: MAX_TOKEN_ANSWER_BYTES,
    max_depth: MAX_ANSWER_DEPTH,
};

/// The bearer token of a 200 answer: `token_type` `Bearer`, a positive `expires_in`, and an
/// `access_token` of a bearer token's shape, taken out of `answer` without a copy. The lifetime
/// is cut to [`MAX_TOKEN_LIFETIME`] whatever the answer named (CON-050). `None` for anything
/// less: not a usable answer.
pub(crate) fn take_bearer(answer: &mut json::Node) -> Option<(AccessToken, Duration)> {
    let token_type = answer.member("token_type")?.as_text()?;
    if !token_type.as_str().eq_ignore_ascii_case("bearer") {
        return None;
    }
    let seconds = answer.member("expires_in")?.as_whole_number()?;
    if seconds == 0 {
        return None;
    }
    let token = answer
        .take_member("access_token")?
        .into_text()?
        .into_secret();
    Some((
        AccessToken::from_secret(token)?,
        Duration::from_secs(seconds).min(MAX_TOKEN_LIFETIME),
    ))
}

/// An OAuth error answer, as far as FireCraft reads it: the code and, where there is one, the
/// subtype. There is deliberately no field for `error_description` or `error_uri`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OAuthError {
    /// `error`.
    pub code: String,
    /// `error_subtype`, which Google sends with `invalid_grant` when a session-control policy
    /// ended the session (`invalid_rapt`, KC-368).
    pub subtype: Option<String>,
}

/// Reads the error of a refusal: a JSON object, within [`LIMITS`], whose `error` member is a
/// string. `None` for anything else, which is not a refusal FireCraft can name.
pub(crate) fn read_error(body: &[u8]) -> Option<OAuthError> {
    let answer = json::read(body, LIMITS).ok()?;
    let code = answer.member("error")?.as_text()?.as_str().to_owned();
    let subtype = answer
        .member("error_subtype")
        .and_then(json::Node::as_text)
        .map(|text| text.as_str().to_owned());
    Some(OAuthError { code, subtype })
}

#[cfg(test)]
mod tests {
    use super::{OAuthError, read_error};
    use firecraft_testkit::covers;

    #[test]
    fn a_refusal_is_read_from_its_code_and_subtype_and_never_its_description() {
        covers!("ARC-051", "CON-130");
        assert_eq!(
            read_error(
                br#"{"error":"invalid_grant","error_description":"invalid_rapt","error_uri":"https://example.com/"}"#
            ),
            Some(OAuthError {
                code: String::from("invalid_grant"),
                subtype: None
            })
        );
        assert_eq!(
            read_error(br#"{"error":"invalid_grant","error_subtype":"invalid_rapt"}"#),
            Some(OAuthError {
                code: String::from("invalid_grant"),
                subtype: Some(String::from("invalid_rapt"))
            })
        );
        for body in [
            &b""[..],
            b"{}",
            br#"{"error":1}"#,
            br#"{"error":"a","error":"b"}"#,
            b"<html>",
        ] {
            assert_eq!(read_error(body), None);
        }
    }
}
