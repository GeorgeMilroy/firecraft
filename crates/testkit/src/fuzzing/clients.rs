//! The harnesses of the clients' parsers (`firecraft-clients`): their JSON reader, Google's error
//! answers, the listing of an account's projects, and what the emulators answer, write and are
//! typed as.

use firecraft_clients::emulators::answers::{
    LOCATOR_LIMITS, MAX_ORIGINS, locator_project, origin_parts, read_emulator_list,
    read_hub_locator, read_locator_file, read_ui_config,
};
use firecraft_clients::emulators::check::identifies;
use firecraft_clients::emulators::requests::EmulatorRequest;
use firecraft_clients::exchange::ANSWER_LIMITS;
use firecraft_clients::json::{self, Limits, ReadError, Value};
use firecraft_clients::projects::MAX_PAGE_TOKEN_LEN;
use firecraft_clients::refusal::MAX_DETAIL_LEN;
use firecraft_clients::request::PAGE_TOKEN_PARAMETER;
use firecraft_clients::{
    AddedHosts, ClientError, EmulatorAddress, EmulatorHost, ProjectId, Refusal, Request,
    list_projects_page, remedy, usable_host,
};
use firecraft_model::{Error, FactValue};
use firecraft_ports::locators::MAX_LOCATOR_BYTES;
use firecraft_ports::{
    BodyStream, BoxFuture, HttpClient, HttpRequest, HttpResponse, PlatformKind, Url,
};
use std::sync::{Mutex, PoisonError};

use super::{
    Outcome, Parts, check_code, check_located_if_placed, check_place, check_within, finish, pick,
    unreachable_in_harness,
};

/// JSON text of `value`, which [`json::read`] reads back as `value`: a number kept as a whole
/// number is written as one, a number that was not is written as `0.5`, which reads back as a
/// number without a value.
fn write(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(Some(number)) => out.push_str(&number.to_string()),
        Value::Number(None) => out.push_str("0.5"),
        Value::String(text) => write_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (index, (name, member)) in members.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(name, out);
                out.push(':');
                write(member, out);
            }
            out.push('}');
        }
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            control if u32::from(control) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", u32::from(control)));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// Checks the refusal of the clients' JSON reader for `input` under `limits`.
fn check_read_error(input: &[u8], limits: Limits, error: ReadError) {
    assert_eq!(
        error == ReadError::TooLarge,
        input.len() > limits.max_bytes,
        "a document was refused as too large exactly when it is above its limit"
    );
    if let Some(at) = error.location() {
        check_place(input, at.line, at.column);
    }
}

/// The clients' JSON reader (SEC-061), with the limits of a probe or listing answer: 1 MiB and a
/// depth of 32. The input is the document.
///
/// Holds: a document above the limits is refused, a refusal that is not about size names a place
/// in the document, and what is accepted, written out again, reads back the same.
pub fn clients_json(data: &[u8]) -> Outcome {
    match json::read(data, ANSWER_LIMITS) {
        Ok(value) => {
            check_within(data, ANSWER_LIMITS.max_bytes, ANSWER_LIMITS.max_depth);
            let mut text = String::new();
            write(&value, &mut text);
            let again = json::read(text.as_bytes(), ANSWER_LIMITS);
            assert!(
                again.as_ref() == Ok(&value),
                "a document read back differently once written out"
            );
            Outcome::Accepted
        }
        Err(error) => {
            check_read_error(data, ANSWER_LIMITS, error);
            Outcome::Refused
        }
    }
}

/// Checks a value a refusal kept from an answer: within the length kept.
fn check_detail(detail: Option<&firecraft_clients::ReceivedText>) {
    if let Some(detail) = detail {
        assert!(
            detail.as_received().len() <= MAX_DETAIL_LEN,
            "a refusal kept a value above its length limit"
        );
    }
}

/// Google's error answer to one of the clients' requests (ARC-051, CON-103, SEC-061). The input
/// is one byte for the request, one for the status, and the body.
///
/// Holds: an answer above 1 MiB is read by its status alone; every value kept is within 512
/// bytes; the refusal, its error and its remedy come out of any answer.
pub fn api_refusal(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let choice = pick(parts.byte(), Request::ALL.len());
    let request = Request::ALL
        .get(choice)
        .copied()
        .unwrap_or(Request::ProjectList);
    let status = parts.status();
    let body = parts.rest();
    let refusal = Refusal::read(request, status, body);
    assert_eq!(refusal.request(), request);
    assert_eq!(refusal.status(), status);
    if body.len() > ANSWER_LIMITS.max_bytes {
        assert!(
            refusal == Refusal::by_status(request, status),
            "an answer above 1 MiB was read for more than its status"
        );
    }
    check_detail(refusal.permission());
    check_detail(refusal.service());
    check_detail(refusal.project());
    check_code(&refusal.error());
    let _ = remedy(&refusal);
    let read = refusal.permission().is_some()
        || refusal.service().is_some()
        || refusal.project().is_some()
        || refusal.enable_link().is_some();
    Outcome::of(read)
}

/// A body given in chunks of a fixed size, never an empty one.
struct Chunks {
    body: Vec<u8>,
    at: usize,
    size: usize,
}

impl BodyStream for Chunks {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let end = self.at.saturating_add(self.size).min(self.body.len());
        let chunk = self.body.get(self.at..end).unwrap_or_default().to_vec();
        self.at = end;
        let next = (!chunk.is_empty()).then_some(chunk);
        Box::pin(async move { Ok(next) })
    }
}

/// An `HttpClient` that answers every request with one status and body, as an adapter would
/// deliver them.
pub(crate) struct Answering {
    pub status: u16,
    pub headers: Vec<(&'static str, Vec<u8>)>,
    pub body: Vec<u8>,
    pub chunk: usize,
    /// The URL of every request sent, in order.
    pub sent: Mutex<Vec<Url>>,
}

impl Answering {
    /// The response, with a fresh body stream.
    pub(crate) fn response(&self) -> Result<HttpResponse, Error> {
        let mut headers = Vec::new();
        for (name, value) in &self.headers {
            headers.push(firecraft_ports::Header::new(name, value.clone())?);
        }
        Ok(HttpResponse {
            status: self.status,
            headers,
            body: Box::new(Chunks {
                body: self.body.clone(),
                at: 0,
                size: self.chunk.max(1),
            }),
        })
    }
}

impl HttpClient for Answering {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request.url().clone());
        let response = self.response();
        Box::pin(async move { response })
    }
}

/// A page of the listing of an account's projects (CON-024, KC-010, SEC-061), read as the client
/// reads it from the `HttpClient` port. The input is one byte for the status, one for the size of
/// the chunks the body arrives in, and the body.
///
/// Holds: a page is taken only from a success within 1 MiB and a depth of 32; every project it
/// lists has an ID and every next-page token is within its length; a failure is an error with a
/// stable code, located when the answer was not JSON.
pub fn project_listing(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let status = parts.status();
    let chunk = usize::from(parts.byte()).saturating_add(1);
    let body = parts.rest().to_vec();
    let http = Answering {
        status,
        headers: Vec::new(),
        body,
        chunk,
        sent: Mutex::new(Vec::new()),
    };
    match finish(list_projects_page(&http, None)) {
        Ok(page) => {
            assert!(
                (200..300).contains(&status),
                "a page was taken from a refusal"
            );
            check_within(&http.body, ANSWER_LIMITS.max_bytes, ANSWER_LIMITS.max_depth);
            for project in &page.projects {
                assert!(
                    !project.project_id.as_received().is_empty(),
                    "a project without an ID was listed"
                );
            }
            if let Some(token) = &page.next {
                // The token goes back into the next request's URL, as the listing sends it.
                let _ = finish(list_projects_page(&http, Some(token)));
                let sent = http.sent.lock().unwrap_or_else(PoisonError::into_inner);
                let carried: Vec<String> = sent
                    .last()
                    .map(|url| {
                        url.query_pairs()
                            .filter(|(name, _)| name == PAGE_TOKEN_PARAMETER)
                            .map(|(_, value)| value.into_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                assert!(
                    matches!(carried.as_slice(), [only] if !only.is_empty() && only.len() <= MAX_PAGE_TOKEN_LEN),
                    "a next-page token outside its length was taken, or not carried once"
                );
            }
            Outcome::Accepted
        }
        Err(failure) => {
            let error = failure.error();
            check_code(&error);
            if let ClientError::Failed(error) = &failure {
                check_located_if_placed(&http.body, error);
            }
            Outcome::Refused
        }
    }
}

/// The readers of the emulator hub's and the Emulator UI's answers, and the answers that identify
/// each emulator (CON-030, CON-117, CON-118, CON-002, SEC-061). The input is one byte for the
/// reader, one for the status (for the identifying answers), and the body.
///
/// Holds: an answer above 1 MiB is refused; a refusal not about size is located; with no host
/// added by the user, only loopback hosts of an answer are usable; a locator lists at most 8
/// origins; an emulator is identified only by a status its answer can have.
pub fn emulator_answers(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let reader = parts.byte();
    let status = parts.status();
    let body = parts.rest();
    let over = body.len() > ANSWER_LIMITS.max_bytes;
    let none = AddedHosts::none();
    let read = match reader % 4 {
        0 => read_emulator_list(body).map(|list| list.emulators),
        1 => read_hub_locator(body).map(|locator| {
            assert!(
                locator.origins.len() <= MAX_ORIGINS,
                "a locator kept more origins than are tried"
            );
            Vec::new()
        }),
        2 => read_ui_config(body).map(|config| config.emulators.emulators),
        _ => {
            let index = pick(reader / 4, EmulatorRequest::ALL.len());
            let request = EmulatorRequest::ALL
                .get(index)
                .copied()
                .unwrap_or(EmulatorRequest::FirestoreRoot);
            let identified = identifies(request, status, body);
            if identified {
                assert!(
                    matches!(status, 200 | 400),
                    "an emulator was identified by a status its answer never has"
                );
                assert!(!over, "an answer above 1 MiB identified an emulator");
            }
            return Outcome::of(identified);
        }
    };
    match read {
        Ok(listed) => {
            assert!(!over, "an answer above 1 MiB was read");
            check_within(body, ANSWER_LIMITS.max_bytes, ANSWER_LIMITS.max_depth);
            for emulator in &listed {
                if let Some(host) = usable_host(emulator.host.as_received(), emulator.port, &none) {
                    assert!(
                        host.is_loopback(),
                        "a host other than loopback was usable with no host added"
                    );
                }
            }
            Outcome::Accepted
        }
        Err(error) => {
            check_code(&error);
            check_located_if_placed(body, &error);
            Outcome::Refused
        }
    }
}

/// A locator file the Firebase CLI writes, and the project part of its name (CON-117, KC-019,
/// SEC-061). The input is the file's name up to a line feed, and its content.
///
/// Holds: a file above 16 KiB or deeper than 8 is refused; a refusal not about size is located;
/// at most 8 origins are kept; only loopback origins are usable with no host added; a project
/// taken from a name reads back the same.
pub fn locator_file(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let name = String::from_utf8_lossy(parts.line()).into_owned();
    let bytes = parts.rest();
    if let Some(part) = firecraft_ports::locators::locator_project(&name)
        && let Ok(Some(project)) = locator_project(part)
    {
        assert_eq!(project.as_str(), part, "a project read from a name changed");
        assert!(
            ProjectId::parse(project.as_str()).is_ok_and(|again| again == project),
            "a project read from a name does not read back the same"
        );
    }
    match read_locator_file(bytes) {
        Ok(locator) => {
            check_within(bytes, MAX_LOCATOR_BYTES, LOCATOR_LIMITS.max_depth);
            assert!(locator.origins.len() <= MAX_ORIGINS);
            for origin in &locator.origins {
                if let Some((host, port)) = origin_parts(origin.as_received()) {
                    assert_ne!(port, 0, "an origin with port 0 was taken");
                    if let Some(host) = usable_host(host, port, &AddedHosts::none()) {
                        assert!(host.is_loopback(), "a host other than loopback was usable");
                    }
                }
            }
            Outcome::Accepted
        }
        Err(error) => {
            if bytes.len() > MAX_LOCATOR_BYTES {
                assert!(
                    error.fact("line").is_none(),
                    "a file above 16 KiB was parsed"
                );
            }
            check_code(&error);
            check_located_if_placed(bytes, &error);
            Outcome::Refused
        }
    }
}

/// The address of an emulator the user types, and a host on its own (CON-031, CON-035, CON-121,
/// CON-122). The input is one byte for the platform, and the text.
///
/// Holds: an address taken has a port from 1, and on the web is plain HTTP to loopback; written
/// out again, an address or a host reads back the same; a refusal names the column of the first
/// wrong character, within the text.
pub fn emulator_address(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let platform = if parts.byte().is_multiple_of(2) {
        PlatformKind::Desktop
    } else {
        PlatformKind::Web
    };
    let text = String::from_utf8_lossy(parts.rest()).into_owned();
    if let Ok(host) = EmulatorHost::parse(&text) {
        assert!(
            EmulatorHost::parse(&host.url_text()).is_ok_and(|again| again == host),
            "a host does not read back the same"
        );
    }
    match EmulatorAddress::parse(&text, platform) {
        Ok(address) => {
            assert_ne!(address.port(), 0, "an address with port 0 was taken");
            if platform == PlatformKind::Web {
                assert!(
                    address.scheme() == firecraft_clients::Scheme::Http
                        && address.host().is_loopback(),
                    "the web took an address other than plain HTTP to loopback"
                );
            }
            let written = format!(
                "{}://{}:{}",
                address.scheme().as_str(),
                address.host().url_text(),
                address.port()
            );
            assert!(
                EmulatorAddress::parse(&written, platform).is_ok_and(|again| again == address),
                "an address does not read back the same"
            );
            Outcome::Accepted
        }
        Err(error) => {
            check_code(&error);
            let characters = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
            match error.fact("column") {
                Some(FactValue::Unsigned(column)) => assert!(
                    column >= 1 && column <= characters.saturating_add(1),
                    "a refusal names a column outside the text"
                ),
                _ => unreachable_in_harness("a refusal of a typed address names no column"),
            }
            Outcome::Refused
        }
    }
}
