//! The connection test of an emulator connection (CON-002, CON-034): per service, the request of
//! the emulator probe table, and a result as the clients name results: reachable, not running,
//! something else answered at that port, or failed.
//!
//! An emulator is recognised by an answer that only it gives (KC-177, KC-311, KC-312):
//!
//! | Service | Request | Recognised by |
//! | --- | --- | --- |
//! | Cloud Firestore | `GET /` | status 200 and the body `Ok` |
//! | Authentication | `GET /` | status 200 and `authEmulator.ready` true |
//! | Realtime Database | `GET /` | status 400 and `Append .json to your URL to use the REST API.` |
//! | Cloud Storage | `GET /v0`, then `GET /b` | `{"emulator": "storage"}`; then `kind` `storage#buckets` |
//!
//! The answer is read within 1 MiB (SEC-061). The engine's transport attaches the admin token of
//! [`super::admin`] and checks the request before it is sent; this module adds no header.

use firecraft_model::{Category, Error, error_code, text};
use firecraft_ports::HttpClient;
use firecraft_ports::http::limits;

use super::address::EmulatorAddress;
use super::answers::ANSWER_LIMITS;
use super::requests::EmulatorRequest;
use super::{EmulatorService, TimeLimit};
use crate::join::{join_all, within};
use crate::json::{self, Value};

/// The text the Realtime Database emulator answers at its root (KC-177).
pub const DATABASE_ROOT_TEXT: &str = "Append .json to your URL to use the REST API.";

/// The code a desktop adapter gives a connection that was refused or could not be made
/// (`firecraft-platform-native`): nothing listens at that port.
const NOT_CONNECTED: &str = "network.connect";

/// What came of one request.
#[derive(Debug)]
pub(crate) enum Asked {
    /// An answer, with its body read within the limit.
    Answer {
        /// The status.
        status: u16,
        /// The body.
        body: Vec<u8>,
    },
    /// No connection could be made: nothing listens there.
    NotConnected,
    /// Anything else: the time limit, a body above its limit, another network failure.
    Failed(Error),
}

/// The error of a request that did not finish within its time limit.
fn timed_out(request: EmulatorRequest) -> Error {
    Error::new(
        Category::Network,
        error_code!("clients.emulator_time_limit"),
    )
    .with_fact(text!("request"), request.name())
}

/// Sends `request` to `address` and reads the answer, all within one time limit of `limit`.
pub(crate) async fn ask(
    http: &dyn HttpClient,
    request: EmulatorRequest,
    address: &EmulatorAddress,
    limit: &dyn TimeLimit,
) -> Asked {
    let built = match request.build(address) {
        Ok(built) => built,
        Err(error) => return Asked::Failed(error),
    };
    let exchange = Box::pin(async move {
        let response = match http.send(built).await {
            Ok(response) => response,
            Err(error) if error.code().as_str() == NOT_CONNECTED => return Asked::NotConnected,
            Err(error) => return Asked::Failed(error),
        };
        let status = response.status;
        match response.read_to_end(limits::PROBE_ANSWER).await {
            Ok(body) => Asked::Answer { status, body },
            Err(error) => Asked::Failed(error),
        }
    });
    within(exchange, limit.start())
        .await
        .unwrap_or_else(|| Asked::Failed(timed_out(request)))
}

/// Whether an answer to `request` is the one only its emulator gives (KC-177, KC-311, KC-312).
/// The hub and the UI are recognised by their readers in [`super::answers`].
#[must_use]
pub fn identifies(request: EmulatorRequest, status: u16, body: &[u8]) -> bool {
    match request {
        EmulatorRequest::FirestoreRoot => status == 200 && trimmed(body) == b"Ok",
        EmulatorRequest::DatabaseRoot => {
            status == 400 && trimmed(body) == DATABASE_ROOT_TEXT.as_bytes()
        }
        EmulatorRequest::AuthRoot => {
            status == 200
                && read(body).is_some_and(|value| {
                    matches!(
                        value.get("authEmulator").and_then(|auth| auth.get("ready")),
                        Some(Value::Bool(true))
                    )
                })
        }
        EmulatorRequest::StorageVersion => {
            status == 200
                && read(body).is_some_and(|value| {
                    value.get("emulator").and_then(Value::as_str) == Some("storage")
                })
        }
        EmulatorRequest::StorageBuckets => {
            status == 200
                && read(body).is_some_and(|value| {
                    value.get("kind").and_then(Value::as_str) == Some("storage#buckets")
                })
        }
        EmulatorRequest::HubEmulators | EmulatorRequest::HubLocator | EmulatorRequest::UiConfig => {
            false
        }
    }
}

fn trimmed(body: &[u8]) -> &[u8] {
    body.trim_ascii()
}

fn read(body: &[u8]) -> Option<Value> {
    json::read(body, ANSWER_LIMITS)
        .ok()
        .filter(Value::is_object)
}

/// The result of one service's test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmulatorResult {
    /// The emulator answered as only it answers.
    Reachable,
    /// Nothing listens at that address: the emulator is not running (CON-034).
    NotRunning,
    /// Something answered, but not as the expected emulator does.
    SomethingElse,
    /// No usable answer: the time limit, an answer above its limit, another network failure, or
    /// a Storage emulator whose bucket listing failed.
    Failed(Error),
}

/// Tests the emulator of `service` at `address`.
pub async fn check_emulator(
    http: &dyn HttpClient,
    service: EmulatorService,
    address: &EmulatorAddress,
    limit: &dyn TimeLimit,
) -> EmulatorResult {
    let first = EmulatorRequest::identifying(service);
    match ask(http, first, address, limit).await {
        Asked::NotConnected => EmulatorResult::NotRunning,
        Asked::Failed(error) => EmulatorResult::Failed(error),
        Asked::Answer { status, body } if !identifies(first, status, &body) => {
            EmulatorResult::SomethingElse
        }
        Asked::Answer { .. } if service == EmulatorService::CloudStorage => {
            let listing = EmulatorRequest::StorageBuckets;
            match ask(http, listing, address, limit).await {
                Asked::Answer { status, body } if identifies(listing, status, &body) => {
                    EmulatorResult::Reachable
                }
                Asked::Failed(error) => EmulatorResult::Failed(error),
                Asked::NotConnected | Asked::Answer { .. } => EmulatorResult::Failed(
                    Error::new(
                        Category::Internal,
                        error_code!("clients.emulator_listing_failed"),
                    )
                    .with_fact(text!("request"), listing.name()),
                ),
            }
        }
        Asked::Answer { .. } => EmulatorResult::Reachable,
    }
}

/// Tests every emulator of a connection at the same time, each with a time limit of its own;
/// the results are in the order of `emulators`.
pub async fn test_emulators(
    http: &dyn HttpClient,
    emulators: &[(EmulatorService, EmulatorAddress)],
    limit: &dyn TimeLimit,
) -> Vec<(EmulatorService, EmulatorResult)> {
    let futures = emulators
        .iter()
        .map(|(service, address)| {
            let service = *service;
            let future: firecraft_ports::BoxFuture<'_, (EmulatorService, EmulatorResult)> =
                Box::pin(
                    async move { (service, check_emulator(http, service, address, limit).await) },
                );
            future
        })
        .collect();
    join_all(futures).await
}

#[cfg(test)]
mod tests;
