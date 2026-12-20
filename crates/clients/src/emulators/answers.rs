//! The answers discovery reads, and a locator file: each read within its limit (SEC-061) into
//! values, with unknown members ignored, and a failure located without any text of the input.
//!
//! - The hub's `GET /emulators`: an object keyed by emulator name, each entry with `name`, `host`
//!   and `port` (KC-018); further members (`listen`, `pid`, `reservedPorts`, `timeout`,
//!   `webSocketHost`, `webSocketPort`, KC-308) are ignored. An entry without a usable `host` or
//!   `port` is dropped and counted.
//! - The hub's `GET /` and a locator file: `version`, `origins` and `pid` (KC-019, KC-310).
//! - The Emulator UI's `GET /api/config`: `projectId`, and the hub's map spread at the top level
//!   (KC-176).
//!
//! An emulator name other than the four services' is kept as [`EmulatorName::Other`] and is not
//! offered as a service.

use firecraft_model::{Category, Error, error_code, text};
use firecraft_ports::http::limits;
use firecraft_ports::locators::MAX_LOCATOR_BYTES;

use super::EmulatorService;
use super::requests::EmulatorRequest;
use crate::json::{self, Limits, ReadError, Value};
use crate::received::ReceivedText;
use crate::request::ProjectId;

/// The limits of an answer of the hub or the Emulator UI: SEC-061's 1 MiB for a discovery probe.
pub const ANSWER_LIMITS: Limits = Limits {
    max_bytes: limits::PROBE_ANSWER,
    max_depth: 32,
};

/// The limits of a locator file: the port's 16 KiB, and the depth of its documented shape.
pub const LOCATOR_LIMITS: Limits = Limits {
    max_bytes: MAX_LOCATOR_BYTES,
    max_depth: 8,
};

/// The most origins of one locator that are tried: one per listen address of a hub, which listens
/// on one or two (KC-019).
pub const MAX_ORIGINS: usize = 8;

/// The name the CLI gives a locator file when it runs without a project (KC-019).
pub const NO_PROJECT: &str = "demo-no-project";

/// What an entry of the hub's list names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmulatorName {
    /// One of the four services.
    Service(EmulatorService),
    /// Any other emulator (the hub, the UI, logging, Functions, Hosting, …): kept, never offered
    /// as a service.
    Other(ReceivedText),
}

/// One running emulator, as a hub or the Emulator UI lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedEmulator {
    /// The emulator.
    pub name: EmulatorName,
    /// The host, as written: to be passed through
    /// [`usable_host`](super::address::usable_host) before it is used.
    pub host: ReceivedText,
    /// The port.
    pub port: u16,
}

/// The running emulators of one answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmulatorList {
    /// The entries, in the order of the answer.
    pub emulators: Vec<ListedEmulator>,
    /// How many entries were dropped for a missing or unusable `host` or `port`.
    pub dropped: u32,
}

/// A hub's locator: its own answer to `GET /`, or a locator file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locator {
    /// The CLI's version, when written as text.
    pub version: Option<ReceivedText>,
    /// The hub's origins, `http://host:port` each, at most [`MAX_ORIGINS`] of them.
    pub origins: Vec<ReceivedText>,
    /// The process ID of the CLI that runs the hub.
    pub pid: u64,
}

/// The Emulator UI's configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiConfig {
    /// The project the suite runs for; `None` when absent or not of the form of a project ID.
    pub project: Option<ProjectId>,
    /// The running emulators it lists.
    pub emulators: EmulatorList,
}

/// The failure of an answer that is not what the emulator's source shows, located when the JSON
/// reader gave a place. No text of the answer is in it.
pub(crate) fn unexpected(request: EmulatorRequest, read: Option<ReadError>) -> Error {
    located(
        Error::new(
            Category::Internal,
            error_code!("clients.emulator_answer_unexpected"),
        )
        .with_fact(text!("request"), request.name()),
        read,
        ANSWER_LIMITS,
    )
}

fn located(mut error: Error, read: Option<ReadError>, limits: Limits) -> Error {
    match read {
        Some(ReadError::TooLarge) => {
            error = error.with_fact(text!("limit"), limits.max_bytes);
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
    error
}

fn object(body: &[u8], limits: Limits) -> Result<Value, Option<ReadError>> {
    let value = json::read(body, limits).map_err(Some)?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(None)
    }
}

/// One entry of a hub's map, or `None` when it has no usable `host` and `port`. The entry's key
/// names it; the entry's own `name`, when present, must agree.
fn entry(key: &str, value: &Value) -> Option<ListedEmulator> {
    if !value.is_object() {
        return None;
    }
    if value
        .get("name")
        .is_some_and(|name| name.as_str() != Some(key))
    {
        return None;
    }
    let host = value.get("host")?.as_str()?;
    let port = u16::try_from(value.get("port")?.as_u64()?).ok()?;
    if port == 0 {
        return None;
    }
    let name = EmulatorService::from_hub_name(key).map_or_else(
        || EmulatorName::Other(ReceivedText::new(key.to_owned())),
        EmulatorName::Service,
    );
    Some(ListedEmulator {
        name,
        host: ReceivedText::new(host.to_owned()),
        port,
    })
}

/// Reads the hub's `GET /emulators` (KC-018, KC-308).
///
/// # Errors
///
/// `clients.emulator_answer_unexpected`, located, for an answer that is not a JSON object within
/// [`ANSWER_LIMITS`].
pub fn read_emulator_list(body: &[u8]) -> Result<EmulatorList, Error> {
    let value = object(body, ANSWER_LIMITS)
        .map_err(|read| unexpected(EmulatorRequest::HubEmulators, read))?;
    Ok(list_of(&value, |_| true))
}

/// The emulators of an object of the hub's form: every member for which `keep` holds.
fn list_of(value: &Value, keep: impl Fn(&str) -> bool) -> EmulatorList {
    let mut list = EmulatorList::default();
    if let Value::Object(members) = value {
        for (key, member) in members.iter().filter(|(key, _)| keep(key)) {
            match entry(key, member) {
                Some(listed) => list.emulators.push(listed),
                None => list.dropped = list.dropped.saturating_add(1),
            }
        }
    }
    list
}

fn locator_of(value: &Value) -> Option<Locator> {
    let pid = value.get("pid")?.as_u64()?;
    let origins = value
        .get("origins")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .take(MAX_ORIGINS)
        .map(|origin| ReceivedText::new(origin.to_owned()))
        .collect();
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .map(|version| ReceivedText::new(version.to_owned()));
    Some(Locator {
        version,
        origins,
        pid,
    })
}

/// Reads the hub's `GET /` (KC-310).
///
/// # Errors
///
/// `clients.emulator_answer_unexpected`, located, for an answer that is not a JSON object within
/// [`ANSWER_LIMITS`] with a whole-number `pid` and an `origins` array.
pub fn read_hub_locator(body: &[u8]) -> Result<Locator, Error> {
    let value = object(body, ANSWER_LIMITS)
        .map_err(|read| unexpected(EmulatorRequest::HubLocator, read))?;
    locator_of(&value).ok_or_else(|| unexpected(EmulatorRequest::HubLocator, None))
}

/// Reads a locator file (KC-019).
///
/// # Errors
///
/// `clients.locator_file_unexpected`, located, for a file that is not a JSON object within
/// [`LOCATOR_LIMITS`] with a whole-number `pid` and an `origins` array.
pub fn read_locator_file(bytes: &[u8]) -> Result<Locator, Error> {
    let failed = |read| {
        located(
            Error::new(
                Category::InvalidInput,
                error_code!("clients.locator_file_unexpected"),
            ),
            read,
            LOCATOR_LIMITS,
        )
    };
    let value = object(bytes, LOCATOR_LIMITS).map_err(failed)?;
    locator_of(&value).ok_or_else(|| failed(None))
}

/// The project of a locator file, from the project part of its name (KC-019): `Ok(None)` for
/// [`NO_PROJECT`], the CLI's name for none.
///
/// # Errors
///
/// `clients.project_id_invalid` when the part is not of the form of a project ID (KC-400).
pub fn locator_project(part: &str) -> Result<Option<ProjectId>, Error> {
    if part == NO_PROJECT {
        return Ok(None);
    }
    ProjectId::parse(part).map(Some)
}

/// Reads the Emulator UI's `GET /api/config` (KC-176). The members `projectId`, `experiments` and
/// `analytics` are the UI's own; every other member whose value is an object is an emulator.
///
/// # Errors
///
/// `clients.emulator_answer_unexpected`, located, for an answer that is not a JSON object within
/// [`ANSWER_LIMITS`].
pub fn read_ui_config(body: &[u8]) -> Result<UiConfig, Error> {
    let value =
        object(body, ANSWER_LIMITS).map_err(|read| unexpected(EmulatorRequest::UiConfig, read))?;
    let project = value
        .get("projectId")
        .and_then(Value::as_str)
        .and_then(|id| ProjectId::parse(id).ok());
    let emulators = list_of(&value, |key| {
        !matches!(key, "projectId" | "experiments" | "analytics")
    });
    Ok(UiConfig { project, emulators })
}

/// The host and port of an origin `http://host:port` of a locator (KC-019), or `None` for any
/// other form: another scheme, user information, a path other than `/`, a query, or no port.
#[must_use]
pub fn origin_parts(origin: &str) -> Option<(&str, u16)> {
    let rest = origin.strip_prefix("http://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (host, port) = rest.rsplit_once(':')?;
    if host.is_empty() || host.contains(['/', '@', '?', '#']) {
        return None;
    }
    if !port.bytes().all(|b| b.is_ascii_digit()) || port.starts_with('0') {
        return None;
    }
    let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
    Some((host, port))
}

#[cfg(test)]
mod tests;
