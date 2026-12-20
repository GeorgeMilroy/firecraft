//! Google API error answers mapped to the categories of spec 002, section 9 (ARC-051).
//!
//! The mapping reads only what Google documents as machine-readable, never a message text:
//!
//! - the OAuth error shape of the token and token-information endpoints, a JSON object whose
//!   `error` member is a string (RFC 6749 section 5.2, KC-268): `invalid_grant` (KC-262, KC-263,
//!   KC-265), `disabled_client` (KC-263), `invalid_scope` (KC-264), `invalid_token` (KC-353);
//! - the shape of AIP-193 (KC-274), `{"error": {"code", "message", "status", "details"}}`, keyed
//!   first on the `ErrorInfo` reason of `details` (KC-182, KC-273, KC-275, KC-277) and then on
//!   `status`, the `google.rpc.Code` name;
//! - for an answer with neither, such as Cloud Storage's, which has no `status` (KC-276), the HTTP
//!   status code.
//!
//! The `error_description` and `message` members are never read: they decide nothing (CON-015,
//! ARC-051). What CON-103 needs to name for the user (the missing permission, the disabled
//! service, the link that enables it) comes back in [`ApiErrorDetails`], apart from the
//! [`Error`], which holds source text only; and the details' `Debug` form says only which of them
//! are present, because they are remote data (SEC-041).

use std::fmt;

use firecraft_model::{Category, Error, ErrorCode, error_code};
use serde_json::Value;

use crate::http::limits;

/// The longest detail text kept: far above any permission, service name or reason Google
/// documents. A longer value is dropped rather than cut, since a cut name would be wrong.
pub const MAX_DETAIL_LEN: usize = 512;

/// An error answer, mapped.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiError {
    /// The error, with its category and a stable code.
    pub error: Error,
    /// What the answer named, for the next step shown to the user (CON-103).
    pub details: ApiErrorDetails,
}

impl fmt::Debug for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiError")
            .field("error", &self.error)
            .field("details", &self.details)
            .finish()
    }
}

/// What an error answer named, each part only when the answer held it in its documented place.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ApiErrorDetails {
    reason: Option<String>,
    permission: Option<String>,
    service: Option<String>,
    help_url: Option<String>,
}

impl ApiErrorDetails {
    /// The `ErrorInfo` reason, such as `SERVICE_DISABLED` (KC-275).
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// The missing permission, from `metadata.permission` (KC-275, KC-276).
    #[must_use]
    pub fn permission(&self) -> Option<&str> {
        self.permission.as_deref()
    }

    /// The service named in `metadata.service` (KC-182).
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.service.as_deref()
    }

    /// The first `google.rpc.Help` link, when it is an `https` URL (KC-279).
    #[must_use]
    pub fn help_url(&self) -> Option<&str> {
        self.help_url.as_deref()
    }
}

/// Says which details are present, never their text: they come from the answer (SEC-041).
impl fmt::Debug for ApiErrorDetails {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiErrorDetails")
            .field("reason", &self.reason.is_some())
            .field("permission", &self.permission.is_some())
            .field("service", &self.service.is_some())
            .field("help_url", &self.help_url.is_some())
            .finish()
    }
}

/// The `ErrorInfo` reasons that decide the category before `status` does, with their codes.
const REASONS: &[(&str, Category, ErrorCode)] = &[
    // KC-182: a disabled API is a 403 PERMISSION_DENIED whose reason says so.
    (
        "SERVICE_DISABLED",
        Category::Permission,
        error_code!("google.service_disabled"),
    ),
    // KC-277: a scope fault is not a missing role, so it has a code of its own.
    (
        "ACCESS_TOKEN_SCOPE_INSUFFICIENT",
        Category::Permission,
        error_code!("google.scope_insufficient"),
    ),
    // KC-273: the quota project of `x-goog-user-project` refused the caller.
    (
        "USER_PROJECT_DENIED",
        Category::Permission,
        error_code!("google.user_project_denied"),
    ),
    // KC-275.
    (
        "IAM_PERMISSION_DENIED",
        Category::Permission,
        error_code!("google.permission_denied"),
    ),
    (
        "ACCESS_TOKEN_EXPIRED",
        Category::Auth,
        error_code!("google.token_expired"),
    ),
];

/// The `google.rpc.Code` names of AIP-193's `status` member (KC-274), with their categories.
const STATUSES: &[(&str, Category, ErrorCode)] = &[
    (
        "UNAUTHENTICATED",
        Category::Auth,
        error_code!("google.unauthenticated"),
    ),
    (
        "PERMISSION_DENIED",
        Category::Permission,
        error_code!("google.permission_denied"),
    ),
    (
        "NOT_FOUND",
        Category::NotFound,
        error_code!("google.not_found"),
    ),
    (
        "ALREADY_EXISTS",
        Category::Conflict,
        error_code!("google.conflict"),
    ),
    (
        "ABORTED",
        Category::Conflict,
        error_code!("google.conflict"),
    ),
    (
        "FAILED_PRECONDITION",
        Category::Conflict,
        error_code!("google.conflict"),
    ),
    (
        "RESOURCE_EXHAUSTED",
        Category::Quota,
        error_code!("google.quota"),
    ),
    (
        "INVALID_ARGUMENT",
        Category::InvalidInput,
        error_code!("google.invalid_argument"),
    ),
    (
        "OUT_OF_RANGE",
        Category::InvalidInput,
        error_code!("google.invalid_argument"),
    ),
    (
        "UNIMPLEMENTED",
        Category::Unsupported,
        error_code!("google.unimplemented"),
    ),
    (
        "UNAVAILABLE",
        Category::Network,
        error_code!("google.unavailable"),
    ),
    (
        "DEADLINE_EXCEEDED",
        Category::Network,
        error_code!("google.unavailable"),
    ),
    (
        "INTERNAL",
        Category::Network,
        error_code!("google.server_error"),
    ),
    (
        "UNKNOWN",
        Category::Network,
        error_code!("google.server_error"),
    ),
    (
        "CANCELLED",
        Category::Network,
        error_code!("google.unavailable"),
    ),
    (
        "DATA_LOSS",
        Category::Internal,
        error_code!("google.data_loss"),
    ),
];

/// The OAuth `error` values (KC-268), with their categories. `invalid_scope` and
/// `invalid_request` mean that FireCraft asked wrongly: its scopes and its request form are
/// constants, so either is a bug.
const OAUTH_ERRORS: &[(&str, Category, ErrorCode)] = &[
    // KC-262, KC-263, KC-265, KC-269: a bad key, a deleted key, a wrong clock or an unknown
    // account. Which of them it was is CON-015's to tell, from the clock, not from the text.
    (
        "invalid_grant",
        Category::Auth,
        error_code!("oauth.invalid_grant"),
    ),
    // KC-263: a disabled key.
    (
        "disabled_client",
        Category::Auth,
        error_code!("oauth.disabled_client"),
    ),
    // KC-353: token information refused the token.
    (
        "invalid_token",
        Category::Auth,
        error_code!("oauth.invalid_token"),
    ),
    (
        "invalid_client",
        Category::Auth,
        error_code!("oauth.invalid_client"),
    ),
    (
        "unauthorized_client",
        Category::Auth,
        error_code!("oauth.invalid_client"),
    ),
    // KC-264.
    (
        "invalid_scope",
        Category::Internal,
        error_code!("oauth.invalid_scope"),
    ),
    (
        "invalid_request",
        Category::Internal,
        error_code!("oauth.invalid_request"),
    ),
    (
        "unsupported_grant_type",
        Category::Internal,
        error_code!("oauth.invalid_request"),
    ),
];

/// Maps an error answer: its HTTP status and its body, which the caller read with
/// [`crate::HttpResponse::read_to_end`] and a limit of [`limits`]. A body that is not JSON, is
/// above [`limits::PROBE_ANSWER`] or has neither documented shape is mapped by its status alone.
#[must_use]
pub fn map_error_answer(status: u16, body: &[u8]) -> ApiError {
    let parsed: Option<Value> = if body.len() <= limits::PROBE_ANSWER {
        serde_json::from_slice(body).ok()
    } else {
        None
    };
    let member = parsed.as_ref().and_then(|value| value.get("error"));
    match member {
        Some(Value::String(oauth)) => map_oauth(status, oauth),
        Some(object @ Value::Object(_)) => map_aip_193(status, object),
        _ => ApiError {
            error: by_http_status(status),
            details: ApiErrorDetails::default(),
        },
    }
}

fn map_oauth(status: u16, oauth: &str) -> ApiError {
    let error = OAUTH_ERRORS
        .iter()
        .find(|(name, _, _)| *name == oauth)
        .map_or_else(
            || by_http_status(status),
            |(_, category, code)| Error::new(*category, *code),
        );
    ApiError {
        error,
        details: ApiErrorDetails::default(),
    }
}

fn map_aip_193(status: u16, error: &Value) -> ApiError {
    let details = read_details(error);
    let by_reason = details
        .reason
        .as_deref()
        .and_then(|reason| REASONS.iter().find(|(name, _, _)| *name == reason));
    let by_status = || {
        error
            .get("status")
            .and_then(Value::as_str)
            .and_then(|name| STATUSES.iter().find(|(known, _, _)| *known == name))
    };
    let mapped = by_reason.or_else(by_status).map_or_else(
        || by_http_status(status),
        |(_, category, code)| Error::new(*category, *code),
    );
    // Cloud Storage names a missing permission under the reason `forbidden` (KC-276): the
    // permission, not the reason, says that a role is missing.
    let mapped = if mapped.category() == Category::Permission
        || details.permission.is_none()
        || by_reason.is_some()
    {
        mapped
    } else {
        Error::new(
            Category::Permission,
            error_code!("google.permission_denied"),
        )
    };
    ApiError {
        error: mapped,
        details,
    }
}

/// The parts of `details` that CON-103 uses: the first `ErrorInfo`'s reason and its `permission`
/// and `service` metadata, and the first `Help` link.
fn read_details(error: &Value) -> ApiErrorDetails {
    let mut out = ApiErrorDetails::default();
    let Some(items) = error.get("details").and_then(Value::as_array) else {
        return out;
    };
    for item in items {
        let kind = item
            .get("@type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind.ends_with("google.rpc.ErrorInfo") && out.reason.is_none() {
            out.reason = short(item.get("reason"));
            let metadata = item.get("metadata");
            out.permission = short(metadata.and_then(|m| m.get("permission")));
            out.service = short(metadata.and_then(|m| m.get("service")));
        } else if kind.ends_with("google.rpc.Help") && out.help_url.is_none() {
            out.help_url = item
                .get("links")
                .and_then(Value::as_array)
                .and_then(|links| links.first())
                .and_then(|link| short(link.get("url")))
                .filter(|url| url.starts_with("https://"));
        }
    }
    out
}

fn short(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty() && text.len() <= MAX_DETAIL_LEN)
        .map(str::to_owned)
}

/// The category of a status code alone, for an answer without a documented shape.
#[must_use]
pub fn by_http_status(status: u16) -> Error {
    let (category, code) = match status {
        400 => (
            Category::InvalidInput,
            error_code!("google.invalid_argument"),
        ),
        401 => (Category::Auth, error_code!("google.unauthenticated")),
        403 => (
            Category::Permission,
            error_code!("google.permission_denied"),
        ),
        404 => (Category::NotFound, error_code!("google.not_found")),
        409 | 412 => (Category::Conflict, error_code!("google.conflict")),
        429 => (Category::Quota, error_code!("google.quota")),
        501 => (Category::Unsupported, error_code!("google.unimplemented")),
        500..=599 => (Category::Network, error_code!("google.unavailable")),
        _ => (Category::Internal, error_code!("google.unexpected_status")),
    };
    Error::new(category, code).with_fact(firecraft_model::text!("status"), status)
}

#[cfg(test)]
mod tests {
    use super::{MAX_DETAIL_LEN, map_error_answer};
    use firecraft_model::Category;
    use firecraft_testkit::covers;

    #[test]
    fn the_message_text_never_decides() {
        covers!("ARC-051");
        // Two answers that differ only in their messages map alike; a message that names another
        // error changes nothing.
        let answer = |message: &str| {
            format!(
                r#"{{"error":{{"code":403,"message":"{message}","status":"PERMISSION_DENIED"}}}}"#
            )
        };
        let a = map_error_answer(
            403,
            answer("The caller does not have permission").as_bytes(),
        );
        let b = map_error_answer(
            403,
            answer("NOT_FOUND quota exceeded unauthenticated").as_bytes(),
        );
        assert_eq!(a, b);
        assert_eq!(a.error.category(), Category::Permission);
        let oauth = |description: &str| {
            format!(r#"{{"error":"invalid_grant","error_description":"{description}"}}"#)
        };
        assert_eq!(
            map_error_answer(400, oauth("Invalid JWT Signature.").as_bytes()),
            map_error_answer(400, oauth("Token must be a short-lived token").as_bytes())
        );
    }

    #[test]
    fn answers_without_a_documented_shape_map_by_status() {
        covers!("ARC-051", "SEC-061");
        for (status, category) in [
            (400, Category::InvalidInput),
            (401, Category::Auth),
            (403, Category::Permission),
            (404, Category::NotFound),
            (409, Category::Conflict),
            (412, Category::Conflict),
            (429, Category::Quota),
            (500, Category::Network),
            (503, Category::Network),
            (501, Category::Unsupported),
            (418, Category::Internal),
        ] {
            for body in [&b""[..], b"<html>", b"{}", b"{\"error\":3}", b"[1]"] {
                let mapped = map_error_answer(status, body);
                assert_eq!(mapped.error.category(), category, "{status} {body:?}");
                assert_eq!(mapped.details, super::ApiErrorDetails::default());
            }
        }
        // A body past the limit is not parsed at all.
        let mut huge = br#"{"error":"invalid_grant","x":""#.to_vec();
        huge.resize(super::limits::PROBE_ANSWER + 1, b'a');
        huge.extend_from_slice(b"\"}");
        assert_eq!(
            map_error_answer(400, &huge).error.code().as_str(),
            "google.invalid_argument"
        );
    }

    #[test]
    fn details_are_kept_apart_from_the_error_and_not_shown() {
        covers!("SEC-041", "SEC-040", "ARC-051");
        let long = "p".repeat(MAX_DETAIL_LEN + 1);
        let body = format!(
            r#"{{"error":{{"code":403,"status":"PERMISSION_DENIED","message":"m","details":[
            {{"@type":"type.googleapis.com/google.rpc.Help","links":[{{"url":"http://plain.example/"}}]}},
            {{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"IAM_PERMISSION_DENIED",
              "metadata":{{"permission":"datastore.databases.list","service":"{long}"}}}}]}}}}"#
        );
        let mapped = map_error_answer(403, body.as_bytes());
        assert_eq!(
            mapped.details.permission(),
            Some("datastore.databases.list")
        );
        assert_eq!(
            mapped.details.service(),
            None,
            "a value past the limit is dropped"
        );
        assert_eq!(
            mapped.details.help_url(),
            None,
            "only an https link is kept"
        );
        let shown = format!("{mapped:?} {}", mapped.error);
        assert!(!shown.contains("datastore"), "{shown}");
        assert!(
            mapped
                .error
                .facts()
                .iter()
                .all(|f| f.value.as_text().is_none() || !f.value.to_string().contains("datastore"))
        );
    }
}
