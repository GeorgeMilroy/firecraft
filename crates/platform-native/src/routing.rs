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
//!
//! A route to [`NativeHttpClient::UNRESOLVED_ROUTE`] stands for a name that does not resolve: the
//! request is recorded and then fails as a failed lookup of the adapter's resolver does, with
//! the category `network` and the code `network.connect`, and nothing is looked up or sent, so a
//! test can show that failure without asking the real resolver (QA-032).

use std::fs::OpenOptions;
use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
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
        if address == NativeHttpClient::UNRESOLVED_ROUTE {
            return Err(lookup_failed());
        }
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

/// What the adapter reports when its resolver could not look a name up: the HTTP library
/// reports a failure of its resolver as a failure to connect (`is_connect`), which the adapter's
/// mapping of errors turns into this category and code, as it does a refused connection. The test
/// `a_failed_lookup_is_a_failure_to_connect` below holds the library to that.
fn lookup_failed() -> Error {
    Error::new(Category::Network, error_code!("network.connect"))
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
    /// The address of a route that stands for a name that does not resolve: a request to its
    /// host fails as a failed lookup does, and nothing is looked up or sent. Port 0 of the
    /// loopback address, which no stand-in can listen on. Only in a build with the `testkit`
    /// feature (QA-032, ARC-091).
    pub const UNRESOLVED_ROUTE: SocketAddr =
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));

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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use firecraft_model::Category;
    use firecraft_ports::routing::RoutingTable;
    use firecraft_ports::{DestinationClass, EgressPolicy, HttpClient, HttpRequest, Method, Url};
    use firecraft_testkit::covers;

    use super::lookup_failed;
    use crate::NativeHttpClient;

    fn token_request() -> HttpRequest {
        HttpRequest::new(
            DestinationClass::RealProject,
            Method::Post,
            Url::parse("https://oauth2.googleapis.com/token").unwrap(),
        )
        .unwrap()
    }

    /// A route to the unresolved address fails as a failed lookup does, after the request was
    /// recorded, and without a lookup.
    #[tokio::test]
    async fn a_host_routed_as_unresolved_fails_as_a_lookup_does_without_one() {
        covers!("QA-057");
        let table = RoutingTable::new()
            .with_route("oauth2.googleapis.com", NativeHttpClient::UNRESOLVED_ROUTE)
            .unwrap();
        let (client, record) = NativeHttpClient::routed(EgressPolicy::fixed(), table).unwrap();
        let error = client.send(token_request()).await.unwrap_err();
        assert_eq!(error.category(), Category::Network);
        assert_eq!(error.code().as_str(), "network.connect");
        assert_eq!(error.code(), lookup_failed().code());
        assert_eq!(record.entries().len(), 1, "the request is recorded");
        assert_eq!(client.dns_lookups_started(), 0, "nothing was looked up");
    }

    /// A resolver that never finds a name, as a lookup of a name that does not exist ends.
    struct NoSuchName;

    impl reqwest::dns::Resolve for NoSuchName {
        fn resolve(&self, _name: reqwest::dns::Name) -> reqwest::dns::Resolving {
            Box::pin(async {
                Err(Box::new(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no such host is known",
                ))
                    as Box<dyn std::error::Error + Send + Sync>)
            })
        }
    }

    /// What the HTTP library reports when its resolver fails: a failure to connect, neither a
    /// time-out nor a failure of the body, which the adapter's mapping turns into
    /// `network.connect` (`http.rs`, `map_error`). If a new version of the library reported it
    /// otherwise, the unresolved route would no longer answer as a real lookup does, and this
    /// fails. The resolver here never asks the system's: nothing leaves the machine.
    #[tokio::test]
    async fn a_failed_lookup_is_a_failure_to_connect() {
        covers!("QA-057");
        // The library needs a cryptography provider to build any client, even one that never
        // uses TLS, as this one does not. Installing it only affects this test's process.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        #[expect(
            clippy::disallowed_methods,
            reason = "a client of the test's own, whose resolver finds no name, to read how the \
                      library reports a failed lookup; it sends nothing"
        )]
        let builder = reqwest::Client::builder();
        #[expect(
            clippy::disallowed_methods,
            reason = "the test's resolver, which never asks the system's"
        )]
        let builder = builder.dns_resolver(Arc::new(NoSuchName));
        let client = builder.no_proxy().build().unwrap();
        let error = client
            .get("http://name-that-does-not-resolve.invalid/")
            .send()
            .await
            .unwrap_err();
        assert!(error.is_connect(), "{error:?}");
        assert!(!error.is_timeout(), "{error:?}");
        assert!(!error.is_body() && !error.is_decode() && !error.is_builder());
        // The unresolved route is the one address the table holds that nothing can listen on.
        assert_eq!(NativeHttpClient::UNRESOLVED_ROUTE.port(), 0);
        assert!(NativeHttpClient::UNRESOLVED_ROUTE.ip().is_loopback());
    }
}
