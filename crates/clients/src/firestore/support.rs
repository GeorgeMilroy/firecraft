//! What the client's tests share: a runner over the scripted HTTP client, which admits each
//! request as an adapter does so that its sends are counted, and an executor that moves the fake
//! clock whenever the future waits for it.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use firecraft_model::firestore::{CollectionPath, DocumentPath};
use firecraft_model::{Category, Error, MonotonicTime, error_code};
use firecraft_ports::fakes::{FakeClock, FakeHttpClient, FakeRandom, ScriptedResponse};
use firecraft_ports::{Clock, EgressPolicy, HttpRequest};

use super::{Destination, FirestoreDatabase};
use crate::emulators::address::{EmulatorAddress, EmulatorHost};
use crate::request::ProjectId;
use crate::retry::{Retrier, RetryAttempts, RetryWait};

fn never_cancelled() -> bool {
    false
}

fn no_progress(_: &RetryWait) {}

/// The scripted client, its clock and its random source.
pub(crate) struct Rig {
    pub(crate) http: FakeHttpClient,
    pub(crate) clock: FakeClock,
    random: FakeRandom,
}

impl Rig {
    pub(crate) fn new() -> Self {
        Self {
            http: FakeHttpClient::new(EgressPolicy::fixed()),
            clock: FakeClock::default(),
            random: FakeRandom::with_seed(7),
        }
    }

    /// The runner, with the default number of attempts.
    pub(crate) fn retrier(&self) -> Retrier<'_> {
        Retrier {
            http: &self.http,
            clock: &self.clock,
            random: &self.random,
            attempts: RetryAttempts::DEFAULT,
            cancellation: &never_cancelled,
            progress: &no_progress,
        }
    }

    /// The next request is answered with `status` and `body`.
    pub(crate) fn answer(&self, status: u16, body: &str) {
        self.http
            .respond(ScriptedResponse::new(status).with_chunk(body.as_bytes().to_vec()));
    }

    /// The next request leaves and its answer is lost, as when the connection breaks.
    pub(crate) fn lose_answer(&self) {
        self.http.faults().fail_next(
            FakeHttpClient::SEND,
            Error::new(Category::Network, error_code!("fake.connection_reset")),
        );
    }

    /// The requests sent.
    pub(crate) fn sent(&self) -> Vec<HttpRequest> {
        self.http.sent()
    }

    /// A start deadline far ahead.
    pub(crate) fn start_by(&self) -> MonotonicTime {
        self.clock
            .monotonic()
            .saturating_add(Duration::from_secs(30))
    }

    /// Runs `future` to its end, moving the clock on whenever it waits for it.
    pub(crate) fn drive<F: Future>(&self, future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        for _ in 0..100_000 {
            if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
                return output;
            }
            if let Some(due) = self.clock.nearest_sleeper() {
                self.clock.advance(due);
            }
        }
        panic!("the future never ended");
    }
}

pub(crate) fn project() -> ProjectId {
    ProjectId::parse("demo-project").unwrap()
}

/// `(default)` of `demo-project` on Google.
pub(crate) fn google() -> FirestoreDatabase {
    FirestoreDatabase::new(&project(), "(default)", Destination::Google).unwrap()
}

/// `(default)` of `demo-project` on an emulator at `127.0.0.1:8080`.
pub(crate) fn emulator() -> FirestoreDatabase {
    FirestoreDatabase::new(
        &project(),
        "(default)",
        Destination::Emulator(EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, 8080)),
    )
    .unwrap()
}

pub(crate) fn document(text: &str) -> DocumentPath {
    DocumentPath::from_text(text).unwrap()
}

pub(crate) fn collection(text: &str) -> CollectionPath {
    CollectionPath::from_text(text).unwrap()
}

/// The full name of `path` in `(default)` of `demo-project`.
pub(crate) fn name(path: &str) -> String {
    format!("projects/demo-project/databases/(default)/documents/{path}")
}
