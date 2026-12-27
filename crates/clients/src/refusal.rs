//! Google's error answer, read into a typed refusal (ARC-051, CON-103).
//!
//! One reader, under the limit of SEC-061, for the error body of Google's REST APIs in the shape
//! of AIP-193 (KC-274): `{"error": {"code", "message", "status", "details"}}`, alone or as the one
//! element of a JSON array, in which a method that streams its answer may send it (KC-627). It
//! reads the HTTP
//! status, `error.status` and, from `error.details`, the first `google.rpc.ErrorInfo` (its
//! `reason`, `domain` and `metadata`) and the first `google.rpc.Help` link. The kind is decided in
//! this order:
//!
//! 1. an `ErrorInfo` reason of the `googleapis.com` domain that the register records:
//!    `SERVICE_DISABLED` (KC-182), `ACCESS_TOKEN_SCOPE_INSUFFICIENT` (KC-277),
//!    `USER_PROJECT_DENIED` (KC-273), `IAM_PERMISSION_DENIED` and `ACCESS_TOKEN_EXPIRED` (KC-275);
//! 2. a refusal that names a permission in `metadata.permission`, whatever its reason: Cloud
//!    Storage sends one under the reason `forbidden` of the domain `global`, without `status`
//!    (KC-276);
//! 3. `error.status`, the `google.rpc.Code` name (KC-274);
//! 4. the HTTP status, for an answer without either.
//!
//! Firestore's refused writes (KC-478, KC-541) are read the same way, by `error.status`: a stale
//! `updateTime` is `FAILED_PRECONDITION` and an `exists: false` on a document that exists is
//! `ALREADY_EXISTS`, both of the category `Conflict`; an `exists: true` on a missing document is
//! `NOT_FOUND`; contention is `ABORTED`, a `Conflict` of its own. `FAILED_PRECONDITION` is a data
//! conflict only when it answers a commit: answering any other request (a query that needs a
//! missing index, KC-475; the emulator's refused descending key scan, KC-544, KC-565) it says
//! that the request cannot be served as it stands, of the category `Unsupported`. A bare 409 is
//! `ALREADY_EXISTS` only when the body names no status. The kind says only what the server answered: whether a write was applied is
//! settled by reading when an earlier attempt of it went unanswered (ARC-053, JOB-260).
//!
//! `error.message` decides nothing. It is kept apart, as received text within
//! [`MAX_MESSAGE_LEN`], for the one place that shows the server's own words as inert text: a
//! refused Firestore query (FS-051, SEC-030), whose message may name a missing index (KC-474).
//! It is never in the [`Error`], a fact, a log line or the `Debug` form. The older error shape of the Cloud Storage JSON API (`error.errors[]`) is not read, because the
//! register does not record it; such an answer is read by its status.
//!
//! What the answer named (the service, the permission, the project and the link that enables a
//! service) is kept as [`ReceivedText`], apart from the [`Error`], whose facts are the status and
//! the request's name alone.

use std::fmt;

use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::Url;
use firecraft_ports::http::limits;

use crate::json::{self, Limits, Value};
use crate::received::ReceivedText;
use crate::remedy::ServiceName;
use crate::request::{ProjectId, ProjectNumber, Request};

/// The limits of an error answer: SEC-061's limit of a probe or listing answer, and a nesting
/// far above the four levels AIP-193 uses.
pub const ERROR_ANSWER_LIMITS: Limits = Limits {
    max_bytes: limits::PROBE_ANSWER,
    max_depth: 32,
};

/// The longest value kept from an answer: far above any permission, service, project or link
/// Google documents. A longer value is dropped rather than cut, since a cut name would be wrong.
pub const MAX_DETAIL_LEN: usize = 512;

/// The longest `error.message` kept: far above the messages the register records, a missing
/// index's with its link included (KC-474), and above the longest address that is opened
/// (SEC-032), so that a longer one is seen and the reason said. A longer message is dropped
/// rather than cut.
pub const MAX_MESSAGE_LEN: usize = 16_384;

/// The domain of the `ErrorInfo` reasons the register records (KC-182, KC-273, KC-275).
const GOOGLEAPIS_DOMAIN: &str = "googleapis.com";

/// The host of the page that enables an API (KC-279).
const CONSOLE_HOST: &str = "console.developers.google.com";

/// What kind of refusal an error answer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefusalKind {
    /// The API is disabled for the project (`SERVICE_DISABLED`, KC-182).
    ServiceDisabled,
    /// A permission is missing, and the answer named it (`IAM_PERMISSION_DENIED`, KC-275; Cloud
    /// Storage's `forbidden`, KC-276).
    PermissionMissing,
    /// The token lacks a scope (`ACCESS_TOKEN_SCOPE_INSUFFICIENT`, KC-277): never a missing role.
    ScopeInsufficient,
    /// The quota project of `x-goog-user-project` refused the caller (`USER_PROJECT_DENIED`,
    /// KC-273, CON-023).
    UserProjectDenied,
    /// The credential was not accepted (401, `UNAUTHENTICATED`, `ACCESS_TOKEN_EXPIRED`).
    Unauthenticated,
    /// The resource does not exist (404, `NOT_FOUND`).
    NotFound,
    /// Rate limited or over quota (429, `RESOURCE_EXHAUSTED`).
    RateLimited,
    /// Refused without naming why (403 or `PERMISSION_DENIED` with neither a known reason nor a
    /// permission): the request is named instead (CON-103).
    RefusedUnnamed,
    /// The request was refused as malformed (400, `INVALID_ARGUMENT`).
    InvalidArgument,
    /// A precondition of a commit did not hold (`FAILED_PRECONDITION` answering a commit): an
    /// `updateTime` that is no longer the document's (KC-478, KC-541).
    PreconditionFailed,
    /// A request other than a commit was refused with `FAILED_PRECONDITION`: the system is not
    /// in the state the request needs, such as a missing index (KC-475) or a descending scan of
    /// the document name the emulator does not serve (KC-544, KC-565). Not a data conflict.
    PreconditionNotMet,
    /// The server gave up the request for contention (`ABORTED`).
    Aborted,
    /// What the request would create exists already (409, `ALREADY_EXISTS`): for a Firestore
    /// write, `exists: false` on a document that exists (KC-478, KC-541).
    AlreadyExists,
    /// Google failed to answer (5xx, `UNAVAILABLE`, `INTERNAL` and their kin).
    ServerFailed,
    /// Any other status.
    Unexpected,
}

impl RefusalKind {
    /// The category and stable code of the kind (ARC-050).
    #[must_use]
    pub const fn category_and_code(self) -> (Category, ErrorCode) {
        match self {
            Self::ServiceDisabled => (Category::Permission, error_code!("google.service_disabled")),
            Self::PermissionMissing => (
                Category::Permission,
                error_code!("google.permission_denied"),
            ),
            Self::ScopeInsufficient => (
                Category::Permission,
                error_code!("google.scope_insufficient"),
            ),
            Self::UserProjectDenied => (
                Category::Permission,
                error_code!("google.user_project_denied"),
            ),
            Self::Unauthenticated => (Category::Auth, error_code!("google.unauthenticated")),
            Self::NotFound => (Category::NotFound, error_code!("google.not_found")),
            Self::RateLimited => (Category::Quota, error_code!("google.quota")),
            Self::RefusedUnnamed => (Category::Permission, error_code!("google.refused")),
            Self::InvalidArgument => (
                Category::InvalidInput,
                error_code!("google.invalid_argument"),
            ),
            Self::PreconditionFailed => (
                Category::Conflict,
                error_code!("google.failed_precondition"),
            ),
            Self::AlreadyExists => (Category::Conflict, error_code!("google.already_exists")),
            Self::PreconditionNotMet => (
                Category::Unsupported,
                error_code!("google.precondition_not_met"),
            ),
            Self::Aborted => (Category::Conflict, error_code!("google.aborted")),
            Self::ServerFailed => (Category::Network, error_code!("google.unavailable")),
            Self::Unexpected => (Category::Internal, error_code!("google.unexpected_status")),
        }
    }
}

/// A refused request: the kind, the request and its status, and what the answer named.
#[derive(Clone, PartialEq, Eq)]
pub struct Refusal {
    request: Request,
    status: u16,
    kind: RefusalKind,
    permission: Option<ReceivedText>,
    service: Option<ReceivedText>,
    project: Option<ReceivedText>,
    enable_link: Option<Url>,
    message: Option<ReceivedText>,
}

impl Refusal {
    /// Reads the error answer of `request`: its HTTP `status` and its `body`. A body that is not
    /// JSON, is above [`ERROR_ANSWER_LIMITS`] or has no `error` object is read by its status alone.
    #[must_use]
    pub fn read(request: Request, status: u16, body: &[u8]) -> Self {
        let parsed = json::read(body, ERROR_ANSWER_LIMITS).ok();
        match parsed.as_ref().and_then(error_object) {
            Some(error) => Self::from_error(request, status, error),
            None => Self::by_status(request, status),
        }
    }

    /// The refusal of an answer whose body could not be read, by its HTTP status alone.
    #[must_use]
    pub const fn by_status(request: Request, status: u16) -> Self {
        Self {
            request,
            status,
            kind: kind_of_http_status(status),
            permission: None,
            service: None,
            project: None,
            enable_link: None,
            message: None,
        }
    }

    fn from_error(request: Request, status: u16, error: &Value) -> Self {
        let info = first_detail(error, "google.rpc.ErrorInfo");
        let metadata = info.and_then(|info| info.get("metadata"));
        let reason = info
            .and_then(|info| info.get("reason"))
            .and_then(Value::as_str);
        let domain = info
            .and_then(|info| info.get("domain"))
            .and_then(Value::as_str);
        let permission = kept(metadata.and_then(|m| m.get("permission")));
        let by_reason = if domain == Some(GOOGLEAPIS_DOMAIN) {
            reason.and_then(kind_of_reason)
        } else {
            None
        };
        let named_status = error.get("status").and_then(Value::as_str);
        let refused = status == 403 || named_status == Some("PERMISSION_DENIED");
        let kind = by_reason
            .map(|kind| {
                // An `IAM_PERMISSION_DENIED` that names no permission names the request instead.
                if kind == RefusalKind::PermissionMissing && permission.is_none() {
                    RefusalKind::RefusedUnnamed
                } else {
                    kind
                }
            })
            .or_else(|| (refused && permission.is_some()).then_some(RefusalKind::PermissionMissing))
            .or_else(|| named_status.and_then(|named| kind_of_status(request, named)))
            .unwrap_or_else(|| {
                // A 409 is ALREADY_EXISTS only when the body names no status at all.
                if named_status.is_some() && status == 409 {
                    RefusalKind::Unexpected
                } else {
                    kind_of_http_status(status)
                }
            });
        let service = kept(metadata.and_then(|m| m.get("service")));
        let consumer = kept(metadata.and_then(|m| m.get("consumer")));
        let enable_link = (kind == RefusalKind::ServiceDisabled)
            .then(|| help_link(error, service.as_ref(), consumer.as_ref()))
            .flatten();
        Self {
            request,
            status,
            kind,
            permission: matches!(kind, RefusalKind::PermissionMissing)
                .then_some(permission)
                .flatten(),
            service,
            project: consumer.or_else(|| kept(metadata.and_then(|m| m.get("resource")))),
            enable_link,
            message: error
                .get("message")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty() && text.len() <= MAX_MESSAGE_LEN)
                .map(|text| ReceivedText::new(text.to_owned())),
        }
    }

    /// The kind.
    #[must_use]
    pub const fn kind(&self) -> RefusalKind {
        self.kind
    }

    /// The request that was refused.
    #[must_use]
    pub const fn request(&self) -> Request {
        self.request
    }

    /// The HTTP status of the answer.
    #[must_use]
    pub const fn status(&self) -> u16 {
        self.status
    }

    /// The missing permission, from `metadata.permission` (KC-275, KC-276), for a
    /// [`RefusalKind::PermissionMissing`] only.
    #[must_use]
    pub const fn permission(&self) -> Option<&ReceivedText> {
        self.permission.as_ref()
    }

    /// The service the answer named in `metadata.service` (KC-182, KC-273, KC-275).
    #[must_use]
    pub const fn service(&self) -> Option<&ReceivedText> {
        self.service.as_ref()
    }

    /// The project the answer named: `metadata.consumer` (KC-182, KC-273), else
    /// `metadata.resource` (KC-275). Whichever project Google counted the request against
    /// (CON-023, CON-024).
    #[must_use]
    pub const fn project(&self) -> Option<&ReceivedText> {
        self.project.as_ref()
    }

    /// For a disabled API, the link of the answer's first `google.rpc.Help`, kept only when it is
    /// the page KC-279 records (see [`help_link`]). Never opened here: the opener's rules judge it.
    #[must_use]
    pub const fn enable_link(&self) -> Option<&Url> {
        self.enable_link.as_ref()
    }

    /// The server's message (`error.message`), as it came: outside text, shown only as inert
    /// text beside the error (FS-051, SEC-030), never decided on, logged or put in a fact.
    #[must_use]
    pub const fn message(&self) -> Option<&ReceivedText> {
        self.message.as_ref()
    }

    /// The error: its category and stable code (ARC-050), with the status and the request's name
    /// as facts, which are safe to show and to log.
    #[must_use]
    pub fn error(&self) -> Error {
        let (category, code) = self.kind.category_and_code();
        Error::new(category, code)
            .with_fact(text!("status"), self.status)
            .with_fact(text!("request"), self.request.name())
    }
}

/// Shows the kind, the request and the status, and only which details are present: they came
/// from the answer and may name a project (SEC-041).
impl fmt::Debug for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Refusal")
            .field("request", &self.request)
            .field("status", &self.status)
            .field("kind", &self.kind)
            .field("permission", &self.permission.is_some())
            .field("service", &self.service.is_some())
            .field("project", &self.project.is_some())
            .field("enable_link", &self.enable_link.is_some())
            .field("message", &self.message.is_some())
            .finish()
    }
}

/// The `error` object of an error answer: a member of the body itself, or of the one element of
/// a body that is an array (KC-627).
pub(crate) fn error_object(body: &Value) -> Option<&Value> {
    let holder = match body.as_array() {
        None => body,
        Some([only]) => only,
        Some(_) => return None,
    };
    holder.get("error").filter(|error| error.is_object())
}

fn kind_of_reason(reason: &str) -> Option<RefusalKind> {
    Some(match reason {
        "SERVICE_DISABLED" => RefusalKind::ServiceDisabled,
        "ACCESS_TOKEN_SCOPE_INSUFFICIENT" => RefusalKind::ScopeInsufficient,
        "USER_PROJECT_DENIED" => RefusalKind::UserProjectDenied,
        "IAM_PERMISSION_DENIED" => RefusalKind::PermissionMissing,
        "ACCESS_TOKEN_EXPIRED" => RefusalKind::Unauthenticated,
        _ => return None,
    })
}

fn kind_of_status(request: Request, status: &str) -> Option<RefusalKind> {
    Some(match status {
        "UNAUTHENTICATED" => RefusalKind::Unauthenticated,
        "PERMISSION_DENIED" => RefusalKind::RefusedUnnamed,
        "NOT_FOUND" => RefusalKind::NotFound,
        "RESOURCE_EXHAUSTED" => RefusalKind::RateLimited,
        "INVALID_ARGUMENT" | "OUT_OF_RANGE" => RefusalKind::InvalidArgument,
        "FAILED_PRECONDITION" if request == Request::FirestoreCommit => {
            RefusalKind::PreconditionFailed
        }
        "FAILED_PRECONDITION" => RefusalKind::PreconditionNotMet,
        "ABORTED" => RefusalKind::Aborted,
        "ALREADY_EXISTS" => RefusalKind::AlreadyExists,
        "UNAVAILABLE" | "DEADLINE_EXCEEDED" | "INTERNAL" | "UNKNOWN" | "CANCELLED" => {
            RefusalKind::ServerFailed
        }
        _ => return None,
    })
}

const fn kind_of_http_status(status: u16) -> RefusalKind {
    match status {
        400 => RefusalKind::InvalidArgument,
        401 => RefusalKind::Unauthenticated,
        403 => RefusalKind::RefusedUnnamed,
        404 => RefusalKind::NotFound,
        // The one 409 the register records is ALREADY_EXISTS (KC-478, KC-541).
        409 => RefusalKind::AlreadyExists,
        429 => RefusalKind::RateLimited,
        500..=599 => RefusalKind::ServerFailed,
        _ => RefusalKind::Unexpected,
    }
}

/// The first item of `error.details` whose `@type` ends with `kind`.
fn first_detail<'a>(error: &'a Value, kind: &str) -> Option<&'a Value> {
    error
        .get("details")
        .and_then(Value::as_array)?
        .iter()
        .find(|item| {
            item.get("@type")
                .and_then(Value::as_str)
                .is_some_and(|name| name.ends_with(kind))
        })
}

/// The `url` of the first link of the first `google.rpc.Help`, when it is exactly the page that
/// enables an API as KC-279 records it, so that its scheme, host and path are those of one page
/// FireCraft knows (SEC-011); anything else is dropped, and the refusal offers the command alone.
fn help_link(
    error: &Value,
    service: Option<&ReceivedText>,
    consumer: Option<&ReceivedText>,
) -> Option<Url> {
    let link = first_detail(error, "google.rpc.Help")?
        .get("links")
        .and_then(Value::as_array)?
        .first()?;
    let text = kept(link.get("url"))?;
    let url = Url::parse(text.as_received()).ok()?;
    is_enable_page(&url, text.as_received(), service, consumer).then_some(url)
}

/// Whether `url`, parsed from `received`, is
/// `https://console.developers.google.com/apis/api/<service>/overview?project=<project>`
/// (KC-279) and nothing more.
///
/// - The text received is the URL as the parser writes it, byte for byte: a link the parser
///   would change (`..` or `.` in its path, an upper-case letter in its scheme or host, a default
///   port, an empty query or fragment) is not the page, whatever it would become.
/// - Scheme `https`, host exactly [`CONSOLE_HOST`], no user, password, port or fragment.
/// - The path is four segments, the third the service the refusal names; when it names none, a
///   service name of the form [`ServiceName`] accepts. A segment with an encoded `/` or `%` fails
///   that form.
/// - The query is the one parameter `project`, unencoded, whose value is a project ID or number
///   of the forms [`ProjectId`] and [`ProjectNumber`] accept; when the refusal names its project
///   (`metadata.consumer`, `projects/<project>`, KC-182), the value is that project. KC-279 writes
///   the project's ID there; a number is accepted too, since the consumer may name the project by
///   its number. A consumer of any other form drops the link.
fn is_enable_page(
    url: &Url,
    received: &str,
    service: Option<&ReceivedText>,
    consumer: Option<&ReceivedText>,
) -> bool {
    let plain = url.as_str() == received
        && url.scheme() == "https"
        && url.host_str() == Some(CONSOLE_HOST)
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none();
    let Some(mut segments) = url.path_segments().filter(|_| plain) else {
        return false;
    };
    let (Some("apis"), Some("api"), Some(named), Some("overview"), None) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return false;
    };
    let service_matches = ServiceName::parse(named).is_ok()
        && service.is_none_or(|service| service.as_received() == named);
    let Some(project) = url.query().and_then(|query| query.strip_prefix("project=")) else {
        return false;
    };
    let project_shaped = ProjectId::parse(project).is_ok() || ProjectNumber::parse(project).is_ok();
    let project_matches = consumer
        .is_none_or(|consumer| consumer.as_received().strip_prefix("projects/") == Some(project));
    service_matches && project_shaped && project_matches
}

/// A string member, when it is not empty and within [`MAX_DETAIL_LEN`].
fn kept(value: Option<&Value>) -> Option<ReceivedText> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty() && text.len() <= MAX_DETAIL_LEN)
        .map(|text| ReceivedText::new(text.to_owned()))
}

#[cfg(test)]
mod tests;
