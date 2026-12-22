//! The harnesses of the ports' parsers (`firecraft-ports`): the egress policy's reading of URLs
//! and of a redirect's `Location`, with the percent-decoding of query parameter names; the
//! framing of an answer's body against its limit; and the mapping of Google's error answers.

use firecraft_ports::egress::MAX_URL_LEN;
use firecraft_ports::http::{limits, query_parameter_names};
use firecraft_ports::vault::{
    ARGON2_VERSION, COST_TOO_HIGH, COST_TOO_LOW, Cost, FORMAT_VERSION, MAX_RECORD_BYTES,
    PassphraseRecord, RECORD_UNREADABLE,
};
use firecraft_ports::{
    EgressPolicy, Header, HttpRequest, HttpResponse, Method, Url, map_error_answer,
};

use super::clients::Answering;
use super::{Outcome, Parts, check_code, finish, pick, unreachable_in_harness};

/// The URLs a redirect is received from, chosen by one byte: a Google API, the token endpoint,
/// an emulator on loopback.
const REDIRECT_SOURCES: [&str; 3] = [
    "https://firestore.googleapis.com/v1/projects/demo-project/databases",
    "https://oauth2.googleapis.com/token",
    "http://127.0.0.1:8080/emulator/v1/projects/demo-project",
];

/// The statuses of a redirect, and one that is not.
const REDIRECT_STATUSES: [u16; 6] = [301, 302, 303, 307, 308, 200];

/// The names a URL must never carry as a query parameter (SEC-024), as the request refuses them.
fn names_a_credential(url: &Url) -> bool {
    query_parameter_names(url).any(|name| {
        firecraft_ports::http::CREDENTIAL_QUERY_PARAMETERS
            .iter()
            .any(|credential| name.eq_ignore_ascii_case(credential))
    })
}

/// The egress policy's reading of a URL, and of a redirect's `Location` with the request that
/// follows it (SEC-020, SEC-023, SEC-024). The input is one byte for what is read (a URL, or a
/// `Location` from one of [`REDIRECT_SOURCES`] with one of [`REDIRECT_STATUSES`]), and the text.
///
/// Holds: an accepted URL is within 16 KiB, is plain HTTP or HTTPS without user or password,
/// reads back the same from its own text and is judged the same again; a redirect allowed leads
/// to a URL the policy accepts, in the same destination class, never from HTTPS to HTTP, and a
/// request that follows it lands on that URL and names no credential parameter.
pub fn egress_url(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let mode = parts.byte();
    let text = String::from_utf8_lossy(parts.rest()).into_owned();
    let policy = EgressPolicy::fixed();
    if mode.is_multiple_of(2) {
        return match policy.parse(&text) {
            Ok((url, destination)) => {
                assert!(text.len() <= MAX_URL_LEN, "a URL above 16 KiB was accepted");
                assert!(matches!(url.scheme(), "http" | "https"));
                assert!(url.username().is_empty() && url.password().is_none());
                let again = Url::parse(url.as_str());
                assert!(
                    again.as_ref() == Ok(&url),
                    "an accepted URL does not read back the same from its own text"
                );
                assert_eq!(
                    policy.check(&url),
                    Ok(destination),
                    "an accepted URL is judged otherwise the second time"
                );
                let _ = names_a_credential(&url);
                Outcome::Accepted
            }
            Err(refusal) => {
                let error: firecraft_model::Error = refusal.into();
                check_code(&error);
                Outcome::Refused
            }
        };
    }
    let source = REDIRECT_SOURCES
        .get(pick(mode / 2, REDIRECT_SOURCES.len()))
        .copied()
        .unwrap_or_default();
    let status = REDIRECT_STATUSES
        .get(pick(mode / 8, REDIRECT_STATUSES.len()))
        .copied()
        .unwrap_or(302);
    let Ok(from) = Url::parse(source) else {
        unreachable_in_harness("a fixed source URL does not parse");
    };
    let Ok(from_destination) = policy.check(&from) else {
        unreachable_in_harness("a fixed source URL is refused");
    };
    match policy.redirect(&from, status, &text) {
        Ok(redirect) => {
            let target = redirect.target();
            let Ok(to) = policy.check(target) else {
                unreachable_in_harness("a redirect leads to a URL the policy refuses");
            };
            assert_eq!(
                to.class(),
                from_destination.class(),
                "a redirect crosses destination classes"
            );
            if from.scheme() == "https" {
                assert_eq!(
                    target.scheme(),
                    "https",
                    "a redirect went from HTTPS to HTTP"
                );
            }
            let request = match HttpRequest::new(from_destination.class(), Method::Get, from) {
                Ok(request) => request,
                Err(_) => unreachable_in_harness("a request to a fixed source URL is refused"),
            };
            let followed = request.follow(&redirect);
            if let Ok(next) = &followed {
                assert_eq!(
                    next.url(),
                    target,
                    "a request followed a redirect elsewhere"
                );
                assert!(
                    !names_a_credential(next.url()),
                    "a request followed a redirect that names a credential"
                );
                assert!(next.body().is_empty(), "a GET gained a body");
            }
            if let Err(error) = &followed {
                check_code(error);
            }
            Outcome::of(followed.is_ok())
        }
        Err(refusal) => {
            let error: firecraft_model::Error = refusal.into();
            check_code(&error);
            Outcome::Refused
        }
    }
}

/// The limits an answer is read with, chosen by one byte: those of SEC-061, and two small ones
/// that the fuzzer can pass.
const BODY_LIMITS: [usize; 4] = [limits::TOKEN_ANSWER, limits::PROBE_ANSWER, 64, 0];

/// The framing of an answer's body against its limit, as every parser of an answer reads it
/// (`HttpResponse::read_to_end` and `read_secret`, SEC-061). The input is one byte for the limit,
/// one for the size of the chunks the body arrives in, the `Content-Length` value up to a line
/// feed (none when empty), and the body.
///
/// Holds: a body is read exactly when it is within the limit and its announced length, if it
/// can be read as a number, is too; what is read is the body; both ways of reading agree.
pub fn http_body(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let limit = BODY_LIMITS
        .get(pick(parts.byte(), BODY_LIMITS.len()))
        .copied()
        .unwrap_or(0);
    let chunk = usize::from(parts.byte()).saturating_add(1);
    let announced = parts.line().to_vec();
    let body = parts.rest().to_vec();
    let header_ok =
        announced.is_empty() || Header::new("content-length", announced.clone()).is_ok();
    let headers = if announced.is_empty() || !header_ok {
        Vec::new()
    } else {
        vec![("content-length", announced)]
    };
    let answering = Answering {
        status: 200,
        headers,
        body: body.clone(),
        chunk,
        sent: std::sync::Mutex::new(Vec::new()),
    };
    let response = |answering: &Answering| -> HttpResponse {
        match answering.response() {
            Ok(response) => response,
            Err(_) => unreachable_in_harness("a header the harness checked was refused"),
        }
    };
    let first = response(&answering);
    let announced_over = first
        .content_length()
        .is_some_and(|length| u64::try_from(limit).is_ok_and(|limit| length > limit));
    let expected = body.len() <= limit && !announced_over;
    let whole = finish(first.read_to_end(limit));
    let secret = finish(response(&answering).read_secret(limit));
    assert_eq!(whole.is_ok(), expected, "a body was read against its limit");
    assert_eq!(
        secret.is_ok(),
        expected,
        "a secret body was read against its limit"
    );
    match (whole, secret) {
        (Ok(whole), Ok(secret)) => {
            assert_eq!(whole, body, "what was read is not the body");
            assert_eq!(secret.expose(), body.as_slice());
            Outcome::Accepted
        }
        (Err(whole), Err(secret)) => {
            assert_eq!(whole.code().as_str(), "http.body_too_large");
            assert_eq!(secret.code().as_str(), "http.body_too_large");
            Outcome::Refused
        }
        _ => unreachable_in_harness("the two ways of reading a body disagree"),
    }
}

/// Google's error answers, mapped to an error and its details (ARC-051, CON-103, SEC-061). The
/// input is one byte for the status, and the body.
///
/// Holds: an answer above 1 MiB is mapped by its status alone; every detail kept is within 512
/// bytes; the error has a stable code.
pub fn google_error_answer(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let status = parts.status();
    let body = parts.rest();
    let mapped = map_error_answer(status, body);
    check_code(&mapped.error);
    let details = &mapped.details;
    let kept = [
        details.reason(),
        details.permission(),
        details.service(),
        details.help_url(),
    ];
    for detail in kept.iter().flatten() {
        assert!(
            detail.len() <= firecraft_ports::google_error::MAX_DETAIL_LEN,
            "a detail above its length limit was kept"
        );
    }
    let read = kept.iter().any(Option::is_some);
    if body.len() > limits::PROBE_ANSWER {
        assert!(
            !read,
            "an answer above 1 MiB was read for more than its status"
        );
    }
    Outcome::of(read)
}

/// The reader of the web vault's `passphrase` record (SEC-078, ADR-0018 decision 2), which reads
/// bytes that anything running on the origin could have written into the object store `keys`.
/// The input is the record's bytes.
///
/// Holds: a refusal is `vault.passphrase.record_unreadable`, `cost_too_low` or `cost_too_high`
/// and nothing else; nothing above the record's limit is accepted; an accepted record names the
/// one form this build writes (format 1, Argon2id version 19, one lane) with a cost inside the
/// bounds, and its own text reads back as the same record.
pub fn passphrase_record(data: &[u8]) -> Outcome {
    match PassphraseRecord::read(data) {
        Ok(record) => {
            assert!(
                data.len() <= MAX_RECORD_BYTES,
                "a record above its limit was accepted"
            );
            assert_eq!(
                record.cost.lanes, 1,
                "a record of more than one lane was accepted"
            );
            assert!(
                record.cost.check().is_ok(),
                "a record whose cost is outside the bounds was accepted"
            );
            assert!(
                (Cost::MIN_MEMORY_KIB..=Cost::MAX_MEMORY_KIB).contains(&record.cost.memory_kib)
                    && (Cost::MIN_PASSES..=Cost::MAX_PASSES).contains(&record.cost.passes)
            );
            let text = record.text();
            assert!(text.contains(&format!("\"formatVersion\": {FORMAT_VERSION}")));
            assert!(text.contains(&format!("\"version\": {ARGON2_VERSION}")));
            assert_eq!(
                PassphraseRecord::read(text.as_bytes()),
                Ok(record),
                "an accepted record does not read back the same from its own text"
            );
            Outcome::Accepted
        }
        Err(error) => {
            check_code(&error);
            assert!(
                [RECORD_UNREADABLE, COST_TOO_LOW, COST_TOO_HIGH].contains(&error.code()),
                "a record was refused with another code"
            );
            Outcome::Refused
        }
    }
}
