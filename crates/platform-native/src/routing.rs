//! The test routing and egress record of QA-057 in the desktop adapter. This module exists only
//! in a build with the test-only `testkit` feature, which no release build turns on (ARC-091,
//! proven by `cargo xtask layers`).
//!
//! The order is what SEC-054 requires: the request is admitted by the egress policy and its
//! destination class first, exactly as in a release build, and only then is a routed host sent
//! to its stand-in, in plain HTTP to the loopback address of the route, with the host the caller
//! named kept in the `Host` header. Every request sent, routed or not, is appended to the egress
//! record with the host as the caller named it and the names, never the values, of its headers
//! and query parameters; a request whose record cannot be written fails.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::PathBuf;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::routing::{
    EgressEntry, EgressRecord, ROUTING_VARIABLE, RoutingTable, TestRouting,
};
use firecraft_ports::{EgressPolicy, HttpRequest, Url};

use crate::http::NativeHttpClient;

/// A client's routing table, its record, and the record file a test process names.
#[derive(Clone, Debug, Default)]
pub(crate) struct Routing {
    table: RoutingTable,
    record: EgressRecord,
    file: Option<PathBuf>,
}

impl Routing {
    /// The routing of [`ROUTING_VARIABLE`], or none when the variable is not set.
    pub(crate) fn from_environment() -> Result<Self, Error> {
        let Some(value) = std::env::var_os(ROUTING_VARIABLE) else {
            return Ok(Self::default());
        };
        let text = value.to_str().ok_or_else(|| {
            Error::new(
                Category::InvalidInput,
                error_code!("testkit.routing_invalid"),
            )
        })?;
        let routing = TestRouting::from_json(text)?;
        Ok(Self {
            table: routing.routes,
            record: EgressRecord::new(),
            file: routing.record_path.map(PathBuf::from),
        })
    }

    /// Records `request`, which has passed every check, and returns the URL to contact with the
    /// `Host` header to send, which is set only for a routed host.
    pub(crate) fn route(&self, request: &HttpRequest) -> Result<(Url, Option<String>), Error> {
        let named = request.url();
        let host = named.host_str().unwrap_or_default().to_owned();
        // Every request is recorded before a route is looked for, so that a request with no
        // stand-in, the only kind that can leave the machine, is in the record too (QA-057,
        // SEC-090). A record that cannot be written stops the request.
        let entry = EgressEntry::of(request);
        if let Some(path) = &self.file {
            append(path, &entry)?;
        }
        self.record.push(entry);
        let Some(address) = self.table.address_for(&host) else {
            return Ok((named.clone(), None));
        };
        let mut mapped = named.clone();
        let rewritten = mapped
            .set_scheme("http")
            .and_then(|()| mapped.set_ip_host(address.ip()))
            .and_then(|()| mapped.set_port(Some(address.port())));
        rewritten
            .map_err(|()| Error::new(Category::Internal, error_code!("testkit.route_failed")))?;
        Ok((mapped, Some(host)))
    }
}

/// Appends one entry to the record file. A record that cannot be written fails the request: a
/// test that reads an incomplete record would pass for the wrong reason.
fn append(path: &PathBuf, entry: &EgressEntry) -> Result<(), Error> {
    let line = format!("{}\n", entry.to_json_line());
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(line.as_bytes()))
        .map_err(|_| Error::new(Category::Internal, error_code!("testkit.record_unwritable")))
}

impl NativeHttpClient {
    /// A client that enforces `policy` and sends every request to a host of `table` to that
    /// host's stand-in, after the same checks as a release build. Returns the client and the
    /// record of what it sends, for an in-process test. Only in a build with the `testkit`
    /// feature (QA-057, ARC-091); the environment's routing is not read.
    ///
    /// # Errors
    ///
    /// As [`NativeHttpClient::new`].
    pub fn routed(
        policy: EgressPolicy,
        table: RoutingTable,
    ) -> Result<(Self, EgressRecord), Error> {
        let mut client = Self::build(policy)?;
        let record = EgressRecord::new();
        client.routing = Routing {
            table,
            record: record.clone(),
            file: None,
        };
        Ok((client, record))
    }

    /// The record of the requests this client sent. Empty unless the client is routed or its
    /// process was given a routing.
    #[must_use]
    pub fn egress_record(&self) -> EgressRecord {
        self.routing.record.clone()
    }
}
