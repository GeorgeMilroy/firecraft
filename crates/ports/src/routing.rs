//! Test routing and the egress record (QA-057, QA-046, ARC-091), behind the test-only `testkit`
//! feature, which no release build turns on (`cargo xtask layers` proves it).
//!
//! A test build of an `HttpClient` adapter takes a [`RoutingTable`]: allow-listed host names, each
//! mapped to a loopback address where a stand-in of the test kit listens. A request to a listed
//! host is checked against the egress policy and its destination class exactly as in a release
//! build, and only then sent to the mapped address (SEC-054). Every request the adapter sends,
//! routed or not, is appended to an [`EgressRecord`], with the method, the host as the caller named
//! it (never the mapped address), and the names, never the values, of its headers and query
//! parameters ([`EgressEntry`]). A test can then show that nothing left for a host outside the
//! allow list ([`hosts_outside_allow_list`], QA-046, SEC-090) and that no request carried a name
//! outside the lists of SEC-090 ([`names_outside_lists`]).
//!
//! The types live here, in the ports crate, so that the desktop adapter, the web adapter of a
//! later stage and the test kit share them, while the test kit stays out of every build but a
//! test's. Tests that start the CLI or the app as a process hand them the table and the path of a
//! record file in one environment variable, [`ROUTING_VARIABLE`], as JSON ([`TestRouting`]); the
//! adapter reads it only when built with the feature.

use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use firecraft_model::{Category, Error, error_code};
use serde_json::{Map, Value};

use crate::egress::{EgressPolicy, LOOPBACK_NAME, is_allow_listed};
use crate::http::{HttpRequest, Method, query_parameter_names};

/// The environment variable from which a test build reads its [`TestRouting`]. A build without
/// the `testkit` feature never reads it.
pub const ROUTING_VARIABLE: &str = "FIRECRAFT_TEST_ROUTING";

/// The longest [`ROUTING_VARIABLE`] value read: far above a table of every allow-listed host.
pub const MAX_ROUTING_LEN: usize = 64 * 1024;

/// Allow-listed host names, each mapped to the loopback address of a stand-in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoutingTable {
    routes: Vec<(String, SocketAddr)>,
}

impl RoutingTable {
    /// An empty table: every request goes where it names.
    #[must_use]
    pub const fn new() -> Self {
        Self { routes: Vec::new() }
    }

    /// Adds a route.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `testkit.route_invalid` when `host` is not a host name of the
    /// allow list (fixed or wildcard), when `address` is not a loopback address, or when `host`
    /// has a route already: a stand-in only ever stands in for a Google host, and only on this
    /// machine.
    pub fn with_route(mut self, host: &str, address: SocketAddr) -> Result<Self, Error> {
        let host = host.to_ascii_lowercase();
        let valid = is_allow_listed(&host)
            && address.ip().is_loopback()
            && !self.routes.iter().any(|(known, _)| *known == host);
        if !valid {
            return Err(Error::new(
                Category::InvalidInput,
                error_code!("testkit.route_invalid"),
            ));
        }
        self.routes.push((host, address));
        Ok(self)
    }

    /// Adds every route of `other`.
    ///
    /// # Errors
    ///
    /// As [`RoutingTable::with_route`].
    pub fn merged(mut self, other: &Self) -> Result<Self, Error> {
        for (host, address) in &other.routes {
            self = self.with_route(host, *address)?;
        }
        Ok(self)
    }

    /// The stand-in's address for `host`, as the URL parser normalized it.
    #[must_use]
    pub fn address_for(&self, host: &str) -> Option<SocketAddr> {
        self.routes
            .iter()
            .find(|(known, _)| known == host)
            .map(|(_, address)| *address)
    }

    /// The routes, in the order they were added.
    pub fn routes(&self) -> impl Iterator<Item = (&str, SocketAddr)> {
        self.routes
            .iter()
            .map(|(host, address)| (host.as_str(), *address))
    }

    /// Whether the table has no route.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.routes.is_empty()
    }
}

/// One request the adapter sent: its method, the host as the request named it, and the names of
/// its headers and of its query parameters. Never a value: a header value or a parameter value
/// may be a credential or an identifier (SEC-040, SEC-041), while a name is what the check of
/// SEC-090 judges.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct EgressEntry {
    /// The method.
    pub method: Method,
    /// The host as the request's URL names it, after the URL parser normalized it (lower case,
    /// punycode, an IPv6 address in brackets): never the address a route mapped it to.
    pub host: String,
    /// The names of the headers the caller set, in lower case and in the order they were added.
    /// The adapter's own `user-agent` and the framing headers are not the caller's and are not
    /// listed.
    pub headers: Vec<String>,
    /// The names of the URL's query parameters, percent-decoded, in order, with `&` and `;` both
    /// taken as separators ([`crate::http::query_parameter_names`]).
    pub query: Vec<String>,
}

impl EgressEntry {
    /// The entry for `request`.
    #[must_use]
    pub fn of(request: &HttpRequest) -> Self {
        Self {
            method: request.method(),
            host: request.url().host_str().unwrap_or_default().to_owned(),
            headers: request
                .headers()
                .iter()
                .map(|header| header.name().to_owned())
                .collect(),
            query: query_parameter_names(request.url()).collect(),
        }
    }

    /// The entry as one line of JSON, the form of a record file: `{"method": "POST", "host":
    /// "oauth2.googleapis.com", "headers": ["authorization"], "query": []}`.
    #[must_use]
    pub fn to_json_line(&self) -> String {
        let mut object = Map::new();
        object.insert("method".into(), Value::from(self.method.as_str()));
        object.insert("host".into(), Value::from(self.host.as_str()));
        object.insert("headers".into(), Value::from(self.headers.clone()));
        object.insert("query".into(), Value::from(self.query.clone()));
        Value::Object(object).to_string()
    }

    /// Reads one line of a record file.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `testkit.record_invalid` when the line is not an entry: each of
    /// the four members is required.
    pub fn from_json_line(line: &str) -> Result<Self, Error> {
        let invalid = || {
            Error::new(
                Category::InvalidInput,
                error_code!("testkit.record_invalid"),
            )
        };
        let value: Value = serde_json::from_str(line).map_err(|_| invalid())?;
        let method = value
            .get("method")
            .and_then(Value::as_str)
            .and_then(method_named)
            .ok_or_else(invalid)?;
        let host = value
            .get("host")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        let names = |member: &str| -> Option<Vec<String>> {
            value
                .get(member)?
                .as_array()?
                .iter()
                .map(|name| name.as_str().map(str::to_owned))
                .collect()
        };
        Ok(Self {
            method,
            host: host.to_owned(),
            headers: names("headers").ok_or_else(invalid)?,
            query: names("query").ok_or_else(invalid)?,
        })
    }
}

/// Test output: the host and the names are shown, since the record exists to show where requests
/// went and what they carried; it holds no value.
impl fmt::Debug for EgressEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.method.as_str(), self.host)?;
        if !self.headers.is_empty() {
            write!(f, " headers {:?}", self.headers)?;
        }
        if !self.query.is_empty() {
            write!(f, " query {:?}", self.query)?;
        }
        Ok(())
    }
}

fn method_named(name: &str) -> Option<Method> {
    [
        Method::Get,
        Method::Head,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
    ]
    .into_iter()
    .find(|method| method.as_str() == name)
}

/// The requests an adapter sent, in order. Cheap to clone; every clone shares the entries.
#[derive(Clone, Default)]
pub struct EgressRecord {
    entries: Arc<Mutex<Vec<EgressEntry>>>,
}

impl EgressRecord {
    /// An empty record.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an entry.
    pub fn push(&self, entry: EgressEntry) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(entry);
    }

    /// The entries so far.
    #[must_use]
    pub fn entries(&self) -> Vec<EgressEntry> {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl fmt::Debug for EgressRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.entries()).finish()
    }
}

/// QA-046 and SEC-090: the hosts of `entries` that `policy` does not admit, each once, in the
/// order they first appear. Empty when every request went to an allowed host. Loopback counts as
/// allowed in all three of its spellings.
#[must_use]
pub fn hosts_outside_allow_list(policy: &EgressPolicy, entries: &[EgressEntry]) -> Vec<String> {
    let mut outside: Vec<String> = Vec::new();
    for entry in entries {
        let host = entry.host.as_str();
        let allowed = host == "127.0.0.1"
            || host == "[::1]"
            || host == LOOPBACK_NAME
            || policy.may_resolve(host);
        if !allowed && !outside.iter().any(|known| known == host) {
            outside.push(host.to_owned());
        }
    }
    outside
}

/// SEC-090: the header names and query parameter names of `entries` that are not in
/// `allowed_headers` and `allowed_query`, each once, in the order they first appear, written as
/// `header <name>` or `query <name>`. Header names are compared in lower case, as the record
/// keeps them; query names exactly, as servers read them.
#[must_use]
pub fn names_outside_lists(
    entries: &[EgressEntry],
    allowed_headers: &[&str],
    allowed_query: &[&str],
) -> Vec<String> {
    let mut outside: Vec<String> = Vec::new();
    let mut note = |found: String| {
        if !outside.contains(&found) {
            outside.push(found);
        }
    };
    for entry in entries {
        for name in &entry.headers {
            let name = name.to_ascii_lowercase();
            if !allowed_headers.contains(&name.as_str()) {
                note(format!("header {name}"));
            }
        }
        for name in &entry.query {
            if !allowed_query.contains(&name.as_str()) {
                note(format!("query {name}"));
            }
        }
    }
    outside
}

/// What [`ROUTING_VARIABLE`] holds: `{"routes": {"<host>": "<loopback address>", …}, "record":
/// "<path of the record file>"}`. Both members are optional.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestRouting {
    /// The routes.
    pub routes: RoutingTable,
    /// The file to which every sent request is appended as a line of JSON, if any.
    pub record_path: Option<String>,
}

impl TestRouting {
    /// Reads the variable's value.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `testkit.routing_invalid` for a value that is not this shape,
    /// and the errors of [`RoutingTable::with_route`]. A test build refuses to start with a value
    /// it cannot read rather than send requests where the test did not mean them to go.
    pub fn from_json(text: &str) -> Result<Self, Error> {
        let invalid = || {
            Error::new(
                Category::InvalidInput,
                error_code!("testkit.routing_invalid"),
            )
        };
        if text.len() > MAX_ROUTING_LEN {
            return Err(invalid());
        }
        let value: Value = serde_json::from_str(text).map_err(|_| invalid())?;
        let object = value.as_object().ok_or_else(invalid)?;
        if object.keys().any(|key| key != "routes" && key != "record") {
            return Err(invalid());
        }
        let mut routes = RoutingTable::new();
        if let Some(listed) = object.get("routes") {
            for (host, address) in listed.as_object().ok_or_else(invalid)? {
                let address: SocketAddr = address
                    .as_str()
                    .and_then(|text| text.parse().ok())
                    .ok_or_else(invalid)?;
                routes = routes.with_route(host, address)?;
            }
        }
        let record_path = match object.get("record") {
            None => None,
            Some(path) => Some(
                path.as_str()
                    .filter(|path| !path.is_empty())
                    .ok_or_else(invalid)?
                    .to_owned(),
            ),
        };
        Ok(Self {
            routes,
            record_path,
        })
    }

    /// The value to put in [`ROUTING_VARIABLE`].
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut routes = Map::new();
        for (host, address) in self.routes.routes() {
            routes.insert(host.to_owned(), Value::from(address.to_string()));
        }
        let mut object = Map::new();
        object.insert("routes".into(), Value::Object(routes));
        if let Some(path) = &self.record_path {
            object.insert("record".into(), Value::from(path.as_str()));
        }
        Value::Object(object).to_string()
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::{
        EgressEntry, EgressRecord, RoutingTable, TestRouting, hosts_outside_allow_list,
        names_outside_lists,
    };
    use crate::egress::{DestinationClass, EgressPolicy};
    use crate::http::{HttpRequest, Method};
    use firecraft_testkit::covers;
    use url::Url;

    fn loopback(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    #[test]
    fn a_route_stands_in_only_for_an_allow_listed_host_and_only_on_loopback() {
        covers!("QA-057", "SEC-054");
        let table = RoutingTable::new()
            .with_route("oauth2.googleapis.com", loopback(1))
            .unwrap()
            .with_route("Demo-Project-Default-Rtdb.firebaseio.com", loopback(2))
            .unwrap()
            .with_route(
                "firestore.googleapis.com",
                SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 3)),
            )
            .unwrap();
        assert_eq!(
            table.address_for("oauth2.googleapis.com"),
            Some(loopback(1))
        );
        assert_eq!(
            table.address_for("demo-project-default-rtdb.firebaseio.com"),
            Some(loopback(2))
        );
        assert_eq!(table.address_for("storage.googleapis.com"), None);
        for (host, address) in [
            ("evil.example", loopback(1)),
            ("www.googleapis.com", loopback(1)),
            ("localhost", loopback(1)),
            ("127.0.0.1", loopback(1)),
            (
                "storage.googleapis.com",
                SocketAddr::from(([10, 0, 0, 1], 80)),
            ),
            ("oauth2.googleapis.com", loopback(4)),
        ] {
            let error = table.clone().with_route(host, address).unwrap_err();
            assert_eq!(error.code().as_str(), "testkit.route_invalid", "{host}");
        }
    }

    #[test]
    fn the_variable_round_trips_and_refuses_anything_else() {
        covers!("QA-057");
        let routing = TestRouting {
            routes: RoutingTable::new()
                .with_route("oauth2.googleapis.com", loopback(5000))
                .unwrap(),
            record_path: Some(String::from("record.jsonl")),
        };
        assert_eq!(TestRouting::from_json(&routing.to_json()).unwrap(), routing);
        assert_eq!(
            TestRouting::from_json("{}").unwrap(),
            TestRouting::default()
        );
        for text in [
            "",
            "[]",
            "{\"routes\": []}",
            "{\"routes\": {\"oauth2.googleapis.com\": 5}}",
            "{\"routes\": {\"oauth2.googleapis.com\": \"example.com:1\"}}",
            "{\"routes\": {\"evil.example\": \"127.0.0.1:1\"}}",
            "{\"record\": \"\"}",
            "{\"record\": 1}",
            "{\"proxy\": \"127.0.0.1:1\"}",
        ] {
            assert!(TestRouting::from_json(text).is_err(), "{text}");
        }
        let long = format!("{{\"record\": \"{}\"}}", "a".repeat(super::MAX_ROUTING_LEN));
        assert!(TestRouting::from_json(&long).is_err());
    }

    #[test]
    fn the_record_keeps_entries_in_order_and_lines_round_trip() {
        covers!("QA-057", "QA-046");
        let record = EgressRecord::new();
        let shared = record.clone();
        shared.push(EgressEntry {
            method: Method::Post,
            host: String::from("oauth2.googleapis.com"),
            headers: vec![String::from("authorization"), String::from("content-type")],
            query: Vec::new(),
        });
        shared.push(EgressEntry {
            method: Method::Get,
            host: String::from("127.0.0.1"),
            headers: Vec::new(),
            query: vec![String::from("ns")],
        });
        let entries = record.entries();
        assert_eq!(entries.len(), 2);
        for entry in &entries {
            let line = entry.to_json_line();
            assert!(!line.contains('\n'));
            assert_eq!(&EgressEntry::from_json_line(&line).unwrap(), entry);
        }
        assert_eq!(
            format!("{record:?}"),
            "[POST oauth2.googleapis.com headers [\"authorization\", \"content-type\"], GET 127.0.0.1 query [\"ns\"]]"
        );
        for line in [
            "",
            "{}",
            "{\"method\":\"FETCH\",\"host\":\"x\",\"headers\":[],\"query\":[]}",
            "{\"method\":\"GET\"}",
            "{\"method\":\"GET\",\"host\":\"x\"}",
            "{\"method\":\"GET\",\"host\":\"x\",\"headers\":[1],\"query\":[]}",
            "{\"method\":\"GET\",\"host\":\"x\",\"headers\":[],\"query\":\"a\"}",
        ] {
            assert!(EgressEntry::from_json_line(line).is_err(), "{line}");
        }
    }

    /// The entry of a request holds the names of its headers and query parameters and none of
    /// their values (QA-057, SEC-090).
    #[test]
    fn an_entry_names_headers_and_parameters_and_holds_no_value() {
        covers!("QA-057", "SEC-090");
        let url = Url::parse(
            "https://demo-project-default-rtdb.firebaseio.com/a.json?ns=demo-project;print=pretty&x%5Fy=1",
        )
        .unwrap();
        let request = HttpRequest::new(DestinationClass::RealProject, Method::Get, url)
            .unwrap()
            .with_header("Authorization", "Bearer synthetic-access")
            .unwrap()
            .with_header("x-goog-user-project", "demo-billing")
            .unwrap();
        let entry = EgressEntry::of(&request);
        assert_eq!(entry.method, Method::Get);
        assert_eq!(entry.host, "demo-project-default-rtdb.firebaseio.com");
        assert_eq!(entry.headers, ["authorization", "x-goog-user-project"]);
        assert_eq!(entry.query, ["ns", "print", "x_y"]);
        let line = entry.to_json_line();
        for value in ["synthetic-access", "demo-billing", "pretty", "a.json"] {
            assert!(!line.contains(value), "{line}");
            assert!(!format!("{entry:?}").contains(value));
        }
    }

    #[test]
    fn the_name_check_of_sec_090_names_every_unlisted_name_once() {
        covers!("SEC-090");
        let entry = |headers: &[&str], query: &[&str]| EgressEntry {
            method: Method::Get,
            host: String::from("firestore.googleapis.com"),
            headers: headers.iter().map(|name| (*name).to_owned()).collect(),
            query: query.iter().map(|name| (*name).to_owned()).collect(),
        };
        let entries = [
            entry(&["authorization", "content-type"], &[]),
            entry(&["authorization", "x-device-id"], &["alt", "email"]),
            entry(&["X-Device-Id"], &["email"]),
        ];
        assert_eq!(
            names_outside_lists(&entries, &["authorization", "content-type"], &["alt"]),
            ["header x-device-id", "query email"]
        );
        assert!(
            names_outside_lists(&entries[..1], &["authorization", "content-type"], &[]).is_empty()
        );
    }

    #[test]
    fn the_check_of_qa_046_names_every_host_outside_the_list_once() {
        covers!("QA-046", "SEC-090");
        let entry = |host: &str| EgressEntry {
            method: Method::Get,
            host: host.to_owned(),
            headers: Vec::new(),
            query: Vec::new(),
        };
        let policy = EgressPolicy::fixed();
        let allowed = [
            "oauth2.googleapis.com",
            "firestore.googleapis.com",
            "demo-project-default-rtdb.firebaseio.com",
            "127.0.0.1",
            "[::1]",
            "localhost",
        ]
        .map(entry);
        assert!(hosts_outside_allow_list(&policy, &allowed).is_empty());
        let mut mixed = allowed.to_vec();
        mixed.extend(
            [
                "evil.example",
                "www.googleapis.com",
                "evil.example",
                "127.0.0.2",
            ]
            .map(entry),
        );
        assert_eq!(
            hosts_outside_allow_list(&policy, &mixed),
            ["evil.example", "www.googleapis.com", "127.0.0.2"]
        );
    }
}
