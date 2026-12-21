//! Stand-ins, on loopback, for the Google endpoints that no emulator offers (QA-057), behind the
//! `standins` feature, which only tests turn on (ARC-091).
//!
//! Each stand-in is a small HTTP server on a port of its own ([`server`]), started per test,
//! with recorded answers that cite the register entry they were taken from. It returns its
//! routing entries, which a test build of the HTTP adapter takes ([`RoutingTable`]): a request to
//! a listed Google host then passes the egress policy and its destination class as in a release
//! build, and reaches the stand-in in plain HTTP with its `Host` header kept.
//!
//! - [`oauth::OAuth`]: the token endpoint and token information of `oauth2.googleapis.com`, and
//!   on the same host the code exchange, refresh and revocation of a Google sign-in, with
//!   Google's page for the stand-in browser ([`signin`]);
//! - [`browser::StandInBrowser`]: the `Opener` a sign-in hands Google's address to, which plays
//!   the user and the browser, hostile requests included;
//! - [`apis::GoogleApis`]: project listing, `projects.get` and the four probes of CON-002;
//! - [`firestore::FirestoreApi`]: the Firestore database listing, and the refusals only a real
//!   project gives to each request of the Firestore client;
//! - [`gcloud::FakeGcloud`]: a stand-in `gcloud` program;
//! - [`ProxyRecorder`]: a server that records whatever reaches it, to show that no request goes
//!   through a proxy (SEC-028).
//!
//! Every stand-in records the requests it received, without their bodies, with every credential
//! header reduced to its scheme and length and every query value to its length
//! ([`server::ReceivedRequest`]).
//!
//! The egress record of a test build is checked with [`assert_only_allowed_hosts`] (QA-046,
//! SEC-090) and with [`assert_only_allowed_names`] (SEC-090), and a record file written by a CLI
//! or app process is read with [`read_record`].

pub mod apis;
pub mod browser;
pub mod firestore;
pub mod gcloud;
pub mod oauth;
pub mod server;
pub mod signin;

use std::path::Path;
use std::sync::Arc;

use firecraft_ports::EgressPolicy;
pub use firecraft_ports::routing::{
    EgressEntry, EgressRecord, ROUTING_VARIABLE, RoutingTable, TestRouting,
};
use firecraft_ports::routing::{hosts_outside_allow_list, names_outside_lists};

use server::{Answer, ReceivedRequest, Server};

/// A loopback server that records every request that reaches it and answers 502: named as a
/// proxy, it shows whether any request went through one (SEC-028).
#[derive(Debug)]
pub struct ProxyRecorder {
    server: Server,
}

impl ProxyRecorder {
    /// Starts the recorder.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub fn start() -> std::io::Result<Self> {
        let server = Server::start(Arc::new(|_: &ReceivedRequest, _: &[u8]| {
            Answer::json(502, "{}", "KC-268")
        }))?;
        Ok(Self { server })
    }

    /// The recorder as a proxy URL, `http://127.0.0.1:<port>`.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}", self.server.address())
    }

    /// Every request that reached the recorder.
    #[must_use]
    pub fn received(&self) -> Vec<ReceivedRequest> {
        self.server.received()
    }
}

/// Why `source`, the register entry a recorded answer cites, cannot back it, or `None` when it
/// can (QA-057): the entry must be a row of `register` (the text of
/// `docs/research/knowledge-register.md`), and its status must not be `Open`, since an open
/// question is not a recording. A placeholder that says so in what it prints may cite an open
/// entry: `placeholder` lets it.
#[must_use]
pub fn citation_problem(register: &str, source: &str, placeholder: bool) -> Option<String> {
    let row = register
        .lines()
        .find(|line| line.starts_with(&format!("| {source} |")));
    let Some(row) = row else {
        return Some(format!("{source} is not an entry of the register"));
    };
    // `| ID | Claim | Status | ...`: the status is the third cell.
    let status = row.split('|').nth(3).map(str::trim).unwrap_or_default();
    match status {
        "Verified" | "Observed" | "Inferred" => None,
        "Open" if placeholder => None,
        "Open" => Some(format!(
            "{source} is Open: an answer resting on it must be marked a placeholder"
        )),
        other => Some(format!(
            "{source} has the status {other:?}, which the register does not use"
        )),
    }
}

/// QA-046 and SEC-090: fails the test when any entry of `entries` names a host outside the
/// allow list of `policy`, listing every such host.
///
/// # Panics
///
/// When a host outside the allow list was contacted: that is the test failing.
#[expect(
    clippy::panic,
    reason = "the check is a test assertion; a panic is how a test fails"
)]
pub fn assert_only_allowed_hosts(policy: &EgressPolicy, entries: &[EgressEntry]) {
    let outside = hosts_outside_allow_list(policy, entries);
    if !outside.is_empty() {
        panic!("requests left for hosts outside the allow list (QA-046): {outside:?}");
    }
}

/// The header names FireCraft's requests may carry (SEC-090). A name is added here only together
/// with the requirement that needs it, named beside it.
pub const ALLOWED_HEADER_NAMES: &[&str] = &[
    // SEC-024, CON-011, CON-021: the access token, and only there.
    "authorization",
    // CON-011 and CON-021: the form content type of the token and token-information requests.
    "content-type",
    // CON-023: the project a user credential's requests are billed to.
    "x-goog-user-project",
];

/// The query parameter names FireCraft's requests may carry (SEC-090). A name is added here only
/// together with the requirement that needs it, named beside it.
pub const ALLOWED_QUERY_NAMES: &[&str] = &[
    // CON-024: the page token of the project listing (KC-010).
    "pageToken",
    // CON-002: the page size of one of the Authentication probe (KC-050).
    "maxResults",
];

/// SEC-090: fails the test when any entry of `entries` carries a header or a query parameter
/// whose name is not in [`ALLOWED_HEADER_NAMES`] or [`ALLOWED_QUERY_NAMES`], listing every such
/// name.
///
/// # Panics
///
/// When a request carried a name that is not listed: that is the test failing.
#[expect(
    clippy::panic,
    reason = "the check is a test assertion; a panic is how a test fails"
)]
pub fn assert_only_allowed_names(entries: &[EgressEntry]) {
    let outside = names_outside_lists(entries, ALLOWED_HEADER_NAMES, ALLOWED_QUERY_NAMES);
    if !outside.is_empty() {
        panic!("requests carried names outside the lists of SEC-090: {outside:?}");
    }
}

/// Reads a record file that a test build wrote for the routing in [`ROUTING_VARIABLE`]. A file
/// that does not exist is an empty record: nothing was sent.
///
/// # Errors
///
/// The file system's error, or `InvalidData` for a line that is not an entry.
pub fn read_record(path: &Path) -> std::io::Result<Vec<EgressEntry>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    text.lines()
        .map(|line| {
            EgressEntry::from_json_line(line).map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "a line of the egress record is not an entry",
                )
            })
        })
        .collect()
}
