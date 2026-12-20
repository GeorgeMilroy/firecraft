//! An HTTP client that records requests and plays scripted responses.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use firecraft_model::{Category, Error, error_code};

use super::{Faults, lock};
use crate::egress::EgressPolicy;
use crate::http::{BodyStream, Header, HttpClient, HttpRequest, HttpResponse, admit};
use crate::maybe_send::BoxFuture;

/// A response for [`FakeHttpClient`] to return.
pub struct ScriptedResponse {
    /// The status code.
    pub status: u16,
    /// The headers.
    pub headers: Vec<Header>,
    /// The body, delivered one chunk per read. Empty chunks are skipped.
    pub chunks: Vec<Vec<u8>>,
}

impl ScriptedResponse {
    /// A response with `status`, no headers and no body.
    #[must_use]
    pub const fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            chunks: Vec::new(),
        }
    }

    /// Adds a header.
    ///
    /// # Errors
    ///
    /// When the header is malformed.
    pub fn with_header(mut self, name: &str, value: impl Into<Vec<u8>>) -> Result<Self, Error> {
        self.headers.push(Header::new(name, value)?);
        Ok(self)
    }

    /// Adds a body chunk.
    #[must_use]
    pub fn with_chunk(mut self, chunk: impl Into<Vec<u8>>) -> Self {
        self.chunks.push(chunk.into());
        self
    }
}

impl Clone for ScriptedResponse {
    fn clone(&self) -> Self {
        Self {
            status: self.status,
            headers: self.headers.iter().map(Header::duplicate).collect(),
            chunks: self.chunks.clone(),
        }
    }
}

/// Shows the status, the header names and the chunk sizes: a scripted body stands for a real
/// one, which may hold a token or a document (SEC-040).
impl std::fmt::Debug for ScriptedResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptedResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field(
                "chunk_lens",
                &self.chunks.iter().map(Vec::len).collect::<Vec<_>>(),
            )
            .finish()
    }
}

#[derive(Default)]
struct State {
    script: VecDeque<ScriptedResponse>,
    sent: Vec<HttpRequest>,
    refused: Vec<(HttpRequest, Error)>,
}

/// An [`HttpClient`] for tests. It applies the same egress check as the real adapters, then
/// records the request and returns the next scripted response. Nothing leaves the process.
#[derive(Clone)]
pub struct FakeHttpClient {
    policy: EgressPolicy,
    state: Arc<Mutex<State>>,
    faults: Faults,
}

impl FakeHttpClient {
    /// The operation name for [`Faults::fail_next`]. A queued failure is returned after the
    /// request passed the egress check and was recorded, as a network failure would be.
    pub const SEND: &'static str = "send";

    /// A client enforcing `policy`, with an empty script.
    #[must_use]
    pub fn new(policy: EgressPolicy) -> Self {
        Self {
            policy,
            state: Arc::new(Mutex::new(State::default())),
            faults: Faults::default(),
        }
    }

    /// Queues a response.
    pub fn respond(&self, response: ScriptedResponse) {
        lock(&self.state).script.push_back(response);
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Every request that passed the egress check, in order.
    #[must_use]
    pub fn sent(&self) -> Vec<HttpRequest> {
        lock(&self.state)
            .sent
            .iter()
            .map(HttpRequest::duplicate)
            .collect()
    }

    /// Every request the egress check refused, with the error returned for it.
    #[must_use]
    pub fn refused(&self) -> Vec<(HttpRequest, Error)> {
        lock(&self.state)
            .refused
            .iter()
            .map(|(request, error)| (request.duplicate(), error.clone()))
            .collect()
    }

    /// How many scripted responses are left.
    #[must_use]
    pub fn unused_responses(&self) -> usize {
        lock(&self.state).script.len()
    }
}

impl Default for FakeHttpClient {
    fn default() -> Self {
        Self::new(EgressPolicy::fixed())
    }
}

impl std::fmt::Debug for FakeHttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeHttpClient")
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

impl HttpClient for FakeHttpClient {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let result = self.answer(request);
        Box::pin(async move { result })
    }
}

impl FakeHttpClient {
    fn answer(&self, request: HttpRequest) -> Result<HttpResponse, Error> {
        let mut state = lock(&self.state);
        if let Err(error) = admit(&self.policy, &request) {
            state.refused.push((request, error.clone()));
            return Err(error);
        }
        state.sent.push(request);
        if let Some(error) = self.faults.take(Self::SEND) {
            return Err(error);
        }
        let scripted = state
            .script
            .pop_front()
            .ok_or_else(|| Error::new(Category::Internal, error_code!("fake.http.unscripted")))?;
        Ok(HttpResponse {
            status: scripted.status,
            headers: scripted.headers,
            body: Box::new(FakeBody {
                chunks: scripted
                    .chunks
                    .into_iter()
                    .filter(|c| !c.is_empty())
                    .collect(),
            }),
        })
    }
}

struct FakeBody {
    chunks: VecDeque<Vec<u8>>,
}

impl BodyStream for FakeBody {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.chunks.pop_front();
        Box::pin(async move { Ok(chunk) })
    }
}

#[cfg(test)]
mod tests {
    use super::{FakeHttpClient, ScriptedResponse};
    use crate::egress::{DestinationClass, EgressPolicy};
    use crate::fakes::block_on;
    use crate::http::{HttpClient, HttpRequest, Method};
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;
    use url::Url;

    fn get(url: &str) -> HttpRequest {
        let url = Url::parse(url).unwrap();
        let class = EgressPolicy::fixed()
            .check(&url)
            .map_or(DestinationClass::RealProject, |d| d.class());
        HttpRequest::new(class, Method::Get, url)
            .unwrap()
            .with_header("authorization", "Bearer token")
            .unwrap()
    }

    #[test]
    fn records_requests_and_streams_scripted_bodies() {
        covers!("ARC-020");
        let client = FakeHttpClient::default();
        client.respond(
            ScriptedResponse::new(200)
                .with_header("content-type", "application/json")
                .unwrap()
                .with_chunk("{\"a\":")
                .with_chunk("")
                .with_chunk("1}"),
        );
        let response = block_on(client.send(get("https://firestore.googleapis.com/v1/x")))
            .unwrap()
            .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(
            response.header("content-type"),
            Some(&b"application/json"[..])
        );
        let body = block_on(response.read_to_end(1024)).unwrap().unwrap();
        assert_eq!(body, b"{\"a\":1}");
        let sent = client.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].url().path(), "/v1/x");
        assert_eq!(client.unused_responses(), 0);
    }

    #[test]
    fn refuses_hosts_outside_the_policy_without_recording_a_send() {
        covers!("ARC-020", "SEC-020");
        let client = FakeHttpClient::new(EgressPolicy::fixed());
        client.respond(ScriptedResponse::new(200));
        let error = block_on(client.send(get("https://evil.example/")))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code().as_str(), "egress.host_not_allowed");
        assert!(client.sent().is_empty());
        assert_eq!(client.refused().len(), 1);
        assert_eq!(client.unused_responses(), 1);
    }

    #[test]
    fn injected_failures_and_unscripted_requests_fail() {
        covers!("ARC-020");
        let client = FakeHttpClient::default();
        let offline = Error::new(Category::Network, error_code!("network.offline"));
        client
            .faults()
            .fail_next(FakeHttpClient::SEND, offline.clone());
        let result = block_on(client.send(get("http://127.0.0.1:9/"))).unwrap();
        assert_eq!(result.unwrap_err(), offline);
        let result = block_on(client.send(get("http://127.0.0.1:9/"))).unwrap();
        assert_eq!(result.unwrap_err().code().as_str(), "fake.http.unscripted");
        assert_eq!(client.sent().len(), 2);
    }

    #[test]
    fn a_scripted_body_is_not_shown() {
        covers!("SEC-040");
        let scripted = ScriptedResponse::new(200).with_chunk("{\"refresh_token\":\"value\"}");
        let shown = format!("{scripted:?}");
        assert!(!shown.contains("refresh_token"), "{shown}");
        assert!(shown.contains("200"), "{shown}");
    }

    #[test]
    fn body_limit_is_enforced() {
        covers!("ARC-004");
        let client = FakeHttpClient::default();
        client.respond(
            ScriptedResponse::new(200)
                .with_chunk(vec![0; 10])
                .with_chunk(vec![0; 10]),
        );
        let response = block_on(client.send(get("http://localhost:1/")))
            .unwrap()
            .unwrap();
        let error = block_on(response.read_to_end(15)).unwrap().unwrap_err();
        assert_eq!(error.code().as_str(), "http.body_too_large");
    }
}
