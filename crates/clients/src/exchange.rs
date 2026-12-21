//! One request and its answer: sent through the `HttpClient` port, read within the limit of
//! SEC-061, and turned into a JSON value, a [`Refusal`] or a failure.

use std::fmt;

use firecraft_model::{Category, Error, error_code, text};
use firecraft_ports::http::limits;
use firecraft_ports::{HttpClient, HttpRequest};

use crate::json::{self, Limits, ReadError, Value};
use crate::refusal::Refusal;
use crate::request::Request;

/// The limits of an answer this crate reads: SEC-061's limit of a probe or listing answer (a
/// page of the project listing included), and a nesting far above any of their documented shapes.
pub const ANSWER_LIMITS: Limits = Limits {
    max_bytes: limits::PROBE_ANSWER,
    max_depth: 32,
};

/// Why a request did not give what it asked for.
#[derive(Clone, PartialEq, Eq)]
pub enum ClientError {
    /// Google answered with an error (ARC-051, CON-103).
    Refused(Box<Refusal>),
    /// No usable answer: the network, a timeout, an answer above its limit, a redirect (never
    /// followed here), an answer that is not what the API documents, or the user cancelled.
    Failed(Error),
}

impl ClientError {
    /// The error, with its category and stable code.
    #[must_use]
    pub fn error(&self) -> Error {
        match self {
            Self::Refused(refusal) => refusal.error(),
            Self::Failed(error) => error.clone(),
        }
    }

    /// The refusal, when Google answered with one.
    #[must_use]
    pub const fn refusal(&self) -> Option<&Refusal> {
        match self {
            Self::Refused(refusal) => Some(refusal),
            Self::Failed(_) => None,
        }
    }
}

impl fmt::Debug for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => f.debug_tuple("Refused").field(refusal).finish(),
            Self::Failed(error) => f.debug_tuple("Failed").field(error).finish(),
        }
    }
}

/// The failure of an answer that is not what the API documents, located when the JSON reader
/// gave a place. No text of the answer is in it.
pub(crate) fn unexpected_answer(request: Request, read: Option<ReadError>) -> ClientError {
    let mut error = Error::new(Category::Internal, error_code!("clients.answer_unexpected"))
        .with_fact(text!("request"), request.name());
    match read {
        Some(ReadError::TooLarge) => {
            error = error.with_fact(text!("limit"), ANSWER_LIMITS.max_bytes);
        }
        Some(read) => {
            if let Some(at) = read.location() {
                error = error
                    .with_fact(text!("line"), at.line)
                    .with_fact(text!("column"), at.column);
            }
        }
        None => {}
    }
    ClientError::Failed(error)
}

/// Sends `built`, the request `request`, and reads its answer: a JSON object for a success, a
/// [`Refusal`] for an error status, a failure otherwise. A redirect is never followed: the
/// requests of this crate go to Google's APIs, which do not redirect in normal use (SEC-023).
pub(crate) async fn fetch(
    http: &dyn HttpClient,
    request: Request,
    built: HttpRequest,
) -> Result<Value, ClientError> {
    let response = http.send(built).await.map_err(ClientError::Failed)?;
    let status = response.status;
    if (200..300).contains(&status) {
        let body = response
            .read_to_end(ANSWER_LIMITS.max_bytes)
            .await
            .map_err(ClientError::Failed)?;
        let value = json::read(&body, ANSWER_LIMITS)
            .map_err(|read| unexpected_answer(request, Some(read)))?;
        if value.is_object() {
            Ok(value)
        } else {
            Err(unexpected_answer(request, None))
        }
    } else if status >= 400 {
        // An error answer above the limit is not read: its status alone decides.
        let refusal = match response.read_to_end(ANSWER_LIMITS.max_bytes).await {
            Ok(body) => Refusal::read(request, status, &body),
            Err(_) => Refusal::by_status(request, status),
        };
        Err(ClientError::Refused(Box::new(refusal)))
    } else {
        Err(status_unexpected(request, status, response.is_redirect()))
    }
}

/// The failure of an answer that is neither a success nor an error: a redirect, which the
/// requests of this crate never follow, or another status.
pub(crate) fn status_unexpected(request: Request, status: u16, redirect: bool) -> ClientError {
    let code = if redirect {
        error_code!("clients.redirect_not_followed")
    } else {
        error_code!("clients.status_unexpected")
    };
    ClientError::Failed(
        Error::new(Category::Internal, code)
            .with_fact(text!("status"), status)
            .with_fact(text!("request"), request.name()),
    )
}
