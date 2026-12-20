//! What the loopback listener of a sign-in reads, and what it answers (SEC-127, KC-363, KC-367,
//! CON-080).
//!
//! Each connection carries one request, of which the request line and the headers are read, at
//! most [`MAX_REQUEST_HEAD`] bytes. [`judge_request`] decides, in this order:
//!
//! 1. A method other than `GET`, a path other than `/`, a `Host` other than `127.0.0.1:<port>`,
//!    or a request that cannot be read: answered 404 and ignored.
//! 2. A request to `/` whose query names none of `state`, `code` and `error`: 404, ignored.
//! 3. A request to `/` whose query names `state` exactly once, with this sign-in's value
//!    (compared without stopping at the first difference): it ends the wait. It must name
//!    exactly one of `code` and `error`, and that one once; otherwise the answer cannot be used.
//! 4. Every other request to `/` that names `state`, `code` or `error`: answered with the
//!    failure page, nothing exchanged, the wait goes on, and the request is counted.
//!
//! `state`, `code` and `error` are read from the query after percent-decoding
//! ([`super::unsettled::answer_parameters`]). Of an `error`, only its code is used: `access_denied`
//! is the user's refusal, any other code is kept, cleaned for showing (SEC-128); the query's
//! `error_description`, `error_uri` and `scope` are never read.
//!
//! The answer is one of two fixed pages from the translation catalog, or an empty 404, with no
//! script and nothing taken from the request, and exactly the four headers SEC-127 names. The
//! connection is closed after it, which ends the body.

use firecraft_i18n::tr;
use firecraft_model::{OutsideText, SecretBytes};

use super::exchange::AuthorizationCode;
use super::form::decode_component;
use super::request::{RedirectAddress, SignInState};
use super::unsettled::{REDIRECT_PATH, answer_parameters};

/// The most bytes of request line and headers read from one connection (SEC-127, SEC-061).
pub const MAX_REQUEST_HEAD: usize = 8 * 1024;

/// What a request that ends the wait carried.
#[derive(Debug)]
pub enum RedirectAnswer {
    /// A code, to exchange.
    Code(AuthorizationCode),
    /// `error=access_denied`: the user refused on Google's page (KC-367).
    Refused,
    /// Another `error` code, cleaned for showing (SEC-128, CON-080).
    GoogleError(OutsideText),
    /// Neither, both, or one of them named twice or empty: an answer that cannot be used.
    Unusable,
}

/// What the listener does with one request.
#[derive(Debug)]
pub enum RequestVerdict {
    /// Answered 404 and ignored; not counted.
    NotFound,
    /// Answered with the failure page and counted; the wait goes on.
    Unexpected,
    /// Ends the wait.
    Ends(RedirectAnswer),
}

impl RequestVerdict {
    /// The page this verdict is answered with.
    #[must_use]
    pub const fn page(&self) -> Page {
        match self {
            Self::NotFound => Page::NotFound,
            Self::Unexpected
            | Self::Ends(
                RedirectAnswer::Refused | RedirectAnswer::GoogleError(_) | RedirectAnswer::Unusable,
            ) => Page::Failure,
            Self::Ends(RedirectAnswer::Code(_)) => Page::Success,
        }
    }
}

/// The answers the listener sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    /// An empty 404.
    NotFound,
    /// The success page: the sign-in can go on in FireCraft.
    Success,
    /// The failure page: return to FireCraft, which says what happened.
    Failure,
}

impl Page {
    /// The whole answer: status line, the four headers of SEC-127, and the page. The connection
    /// is closed after it.
    #[must_use]
    pub fn response(self) -> Vec<u8> {
        let (status, body) = match self {
            Self::NotFound => ("404 Not Found", String::new()),
            Self::Success => (
                "200 OK",
                html(
                    &tr!("Signed in"),
                    &tr!("You can close this page and return to FireCraft."),
                ),
            ),
            Self::Failure => (
                "400 Bad Request",
                html(
                    &tr!("Sign-in not completed"),
                    &tr!("Return to FireCraft, which says what happened."),
                ),
            ),
        };
        let mut out = format!(
            "HTTP/1.1 {status}\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Content-Security-Policy: default-src 'none'\r\n\
             Cache-Control: no-store\r\n\
             Referrer-Policy: no-referrer\r\n\
             \r\n"
        )
        .into_bytes();
        out.extend_from_slice(body.as_bytes());
        out
    }
}

/// A page of a title and one paragraph, with no script, no style and no link.
fn html(title: &str, message: &str) -> String {
    let title = escape(title);
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body><h1>{title}</h1><p>{}</p></body></html>",
        escape(message)
    )
}

/// Escapes text for HTML, so that no translation can add markup.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Where the request line and headers end: the offset just after the empty line, if `received`
/// holds it.
#[must_use]
pub fn head_end(received: &[u8]) -> Option<usize> {
    received
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .and_then(|at| at.checked_add(4))
}

/// The request line's target, if `head` is a `GET` of HTTP/1.0 or 1.1 whose headers are well
/// formed and name `Host` exactly once, with the value `host`.
fn target_of<'a>(head: &'a [u8], host: &[u8]) -> Option<&'a [u8]> {
    // Every line, the last one included, keeps its CR once the empty line is taken off.
    let head = head.strip_suffix(b"\n\r\n")?;
    let mut lines = head.split(|byte| *byte == b'\n');
    let request_line = lines.next()?.strip_suffix(b"\r")?;
    let mut parts = request_line.split(|byte| *byte == b' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if method != b"GET" || !matches!(version, b"HTTP/1.1" | b"HTTP/1.0") {
        return None;
    }
    let mut hosts = 0_u32;
    for line in lines {
        let line = line.strip_suffix(b"\r")?;
        let colon = line.iter().position(|byte| *byte == b':')?;
        let (name, value) = (line.get(..colon)?, line.get(colon.saturating_add(1)..)?);
        // A header name is a token: no space before the colon, no folded line (RFC 9112).
        let token = !name.is_empty()
            && name
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(byte));
        if !token {
            return None;
        }
        if name.eq_ignore_ascii_case(b"host") {
            hosts = hosts.saturating_add(1);
            if value.trim_ascii() != host {
                return None;
            }
        }
    }
    (hosts == 1).then_some(target)
}

/// The parameters `state`, `code` and `error` of a query, decoded, in memory that erases itself.
#[derive(Default)]
struct Named {
    state: Vec<SecretBytes>,
    code: Vec<SecretBytes>,
    error: Vec<SecretBytes>,
}

impl Named {
    fn of(query: &[u8]) -> Self {
        let mut named = Self::default();
        for parameter in query
            .split(|byte| matches!(byte, b'&' | b';'))
            .filter(|parameter| !parameter.is_empty())
        {
            let (name, value) = match parameter.iter().position(|byte| *byte == b'=') {
                Some(at) => (
                    parameter.get(..at).unwrap_or_default(),
                    parameter.get(at.saturating_add(1)..).unwrap_or_default(),
                ),
                None => (parameter, &[][..]),
            };
            let slot = match decode_component(name).as_slice() {
                b"state" => &mut named.state,
                b"code" => &mut named.code,
                b"error" => &mut named.error,
                _ => continue,
            };
            slot.push(SecretBytes::new(decode_component(value)));
        }
        named
    }

    fn names_any(&self) -> bool {
        !(self.state.is_empty() && self.code.is_empty() && self.error.is_empty())
    }
}

/// Decides what to do with one request, whose request line and headers are `head` (up to and
/// including the empty line), for the sign-in of `state` listening at `redirect` (SEC-127).
#[must_use]
pub fn judge_request(
    head: &[u8],
    redirect: RedirectAddress,
    state: &SignInState,
) -> RequestVerdict {
    if head.len() > MAX_REQUEST_HEAD {
        return RequestVerdict::NotFound;
    }
    let host = redirect.host_header();
    let Some(target) = target_of(head, host.as_bytes()) else {
        return RequestVerdict::NotFound;
    };
    let path = target
        .split(|byte| *byte == b'?')
        .next()
        .unwrap_or_default();
    if path != REDIRECT_PATH {
        return RequestVerdict::NotFound;
    }
    let named = answer_parameters(target).map(Named::of).unwrap_or_default();
    if !named.names_any() {
        return RequestVerdict::NotFound;
    }
    let ends = matches!(named.state.as_slice(), [only] if state.matches(only.expose()));
    if !ends {
        return RequestVerdict::Unexpected;
    }
    let Named { code, error, .. } = named;
    let answer = match (code.as_slice(), error.as_slice()) {
        ([_], []) => code
            .into_iter()
            .next()
            .and_then(AuthorizationCode::new)
            .map_or(RedirectAnswer::Unusable, RedirectAnswer::Code),
        ([], [only]) if only.expose() == b"access_denied" => RedirectAnswer::Refused,
        ([], [only]) => {
            RedirectAnswer::GoogleError(OutsideText::clean(&String::from_utf8_lossy(only.expose())))
        }
        _ => RedirectAnswer::Unusable,
    };
    RequestVerdict::Ends(answer)
}

#[cfg(test)]
mod tests;
