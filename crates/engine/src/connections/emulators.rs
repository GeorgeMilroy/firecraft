//! Emulator connections in the engine (spec 005 section 6): the ports they need, the transports
//! their requests go through, the emulator hosts the user added, and what the engine remembers in
//! memory of the emulators it found and of whether each runs (CON-030 to CON-035, CON-117 to
//! CON-123).
//!
//! - **Never a real credential, never a Google host** (CON-032, CON-033, SEC-054). An emulator
//!   connection has no token source in the driver. Its requests go through [`EmulatorJoined`],
//!   which sends only requests of the emulator class, only to the connection's own emulators,
//!   attaches the admin token with `attach_admin` and runs `check_emulator_request` before
//!   anything is sent. Discovery's requests go through [`DiscoveryTransport`], which runs the same
//!   check and attaches nothing.
//! - **One list of added hosts** (CON-030, CON-035). The egress policy's emulator hosts are set
//!   from the saved emulator connections ([`sync_hosts`]) when they are read, and whenever one is
//!   added or removed; discovery is given the same hosts ([`added_hosts`]), so that neither
//!   accepts a host the other refuses. Each keeps the scheme the user chose (CON-122).
//! - **What was found lives in memory** (CON-123). A discovery run replaces the found emulators it
//!   could have found, so one that no longer answers leaves the list; a saved emulator connection
//!   never leaves, and each of its emulators is marked running or stopped by the last test or
//!   discovery that reached it.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use firecraft_clients::{
    AddedHosts, Discovery, DiscoveryOptions, EmulatorAddress, EmulatorHost, EmulatorPorts,
    EmulatorResult, EmulatorService, FoundBy, FoundEmulator, ProjectId, Scheme, Target,
    attach_admin, check_emulator_request, discover, test_emulators,
};
use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::{
    AddedEmulatorHost, BoxFuture, DestinationClass, HttpClient, HttpRequest, HttpResponse,
    HubLocators, PlatformKind,
};
use firecraft_store::records::{
    ConnectionRecord, EmulatorHost as StoredHost, EmulatorService as StoredService, Method,
};
use schemars::JsonSchema;
use serde::Serialize;

use super::limit::Gate;
use super::view::{ServiceName, Shown, TestReport};
use super::{Book, Net};

/// What finding and reaching emulators needs besides the HTTP client.
#[derive(Clone)]
pub struct EmulatorReach {
    /// The platform: a host other than loopback and `https` are desktop only (CON-035,
    /// CON-122), and the web never discovers at start (CON-117).
    pub platform: PlatformKind,
    /// The hub locator files (CON-030): the desktop's adapter, `None` on the web.
    pub locators: Option<Arc<dyn HubLocators>>,
}

impl EmulatorReach {
    /// What a program that reads no locator file gives: the web app, a test.
    #[must_use]
    pub const fn without_locators(platform: PlatformKind) -> Self {
        Self {
            platform,
            locators: None,
        }
    }
}

impl std::fmt::Debug for EmulatorReach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmulatorReach")
            .field("platform", &self.platform)
            .field("locators", &self.locators.is_some())
            .finish()
    }
}

/// The time limit of each discovery request: every one goes to loopback or a host the user added,
/// where an emulator answers at once or not at all.
pub const DISCOVERY_LIMIT: Duration = Duration::from_secs(3);
/// The time limit of each request of an emulator connection's test, which may reach another
/// machine (CON-035).
pub const TEST_LIMIT: Duration = Duration::from_secs(10);

/// A request of an emulator connection, or of discovery, that is not of the emulator class: it is
/// refused before it is sent (CON-033, SEC-054, ARC-093).
pub const WRONG_CLASS: ErrorCode = error_code!("connections.emulator.wrong_class");
/// A request of an emulator connection to an address that is none of its emulators': a
/// connection's hosts are fixed when it is created (SEC-054).
pub const NOT_ITS_EMULATOR: ErrorCode = error_code!("connections.emulator.not_its_emulator");
/// `connections.add_emulator` was given no emulator.
pub const NO_EMULATOR: ErrorCode = error_code!("connections.emulator.none_given");
/// No project ID was found for the emulators and none was given (CON-120): ask the user.
pub const PROJECT_NEEDED: ErrorCode = error_code!("connections.emulator.project_needed");

// ----- the record and the clients' types -------------------------------------------------------

/// The service of a stored emulator, for the four that a connection tests; `None` for the hub and
/// the Emulator UI.
pub(crate) const fn service_of(stored: StoredService) -> Option<EmulatorService> {
    match stored {
        StoredService::Firestore => Some(EmulatorService::Firestore),
        StoredService::Authentication => Some(EmulatorService::Authentication),
        StoredService::Database => Some(EmulatorService::RealtimeDatabase),
        StoredService::Storage => Some(EmulatorService::CloudStorage),
        StoredService::Hub | StoredService::Ui => None,
    }
}

const fn stored_service(service: EmulatorService) -> StoredService {
    match service {
        EmulatorService::Firestore => StoredService::Firestore,
        EmulatorService::Authentication => StoredService::Authentication,
        EmulatorService::RealtimeDatabase => StoredService::Database,
        EmulatorService::CloudStorage => StoredService::Storage,
    }
}

/// The service as the connection test names it.
pub(crate) const fn service_name(service: EmulatorService) -> ServiceName {
    match service {
        EmulatorService::Firestore => ServiceName::Firestore,
        EmulatorService::Authentication => ServiceName::Authentication,
        EmulatorService::RealtimeDatabase => ServiceName::RealtimeDatabase,
        EmulatorService::CloudStorage => ServiceName::CloudStorage,
    }
}

/// How a saved connection stores `address` for `service`.
pub(crate) fn stored(service: EmulatorService, address: &EmulatorAddress) -> StoredHost {
    StoredHost {
        service: stored_service(service),
        host: address.host().url_text(),
        port: address.port(),
        https: address.scheme() == Scheme::Https,
    }
}

/// The emulators of an emulator connection, each with its address; an entry the store holds but
/// this build cannot read is left out, and so is every emulator of another kind of connection.
pub(crate) fn addresses(record: &ConnectionRecord) -> Vec<(EmulatorService, EmulatorAddress)> {
    if record.method != Method::Emulator {
        return Vec::new();
    }
    record
        .emulators
        .iter()
        .filter_map(|entry| {
            let service = service_of(entry.service)?;
            Some((service, address_of(entry)?))
        })
        .collect()
}

/// The address that the store holds as `entry`, if this build can read it.
fn address_of(entry: &StoredHost) -> Option<EmulatorAddress> {
    let host = EmulatorHost::parse(&entry.host).ok()?;
    let scheme = if entry.https {
        Scheme::Https
    } else {
        Scheme::Http
    };
    Some(EmulatorAddress::new(scheme, host, entry.port))
}

/// Where the Firestore emulator of an emulator connection listens, as an activity entry keeps it
/// (JOB-140): written as the address reads, so that two of the same address are the same.
pub(crate) fn firestore_host(record: &ConnectionRecord) -> Option<StoredHost> {
    let (service, address) = addresses(record)
        .into_iter()
        .find(|(service, _)| *service == EmulatorService::Firestore)?;
    Some(stored(service, &address))
}

// ----- the added hosts -------------------------------------------------------------------------

/// Every address of every saved emulator connection, each once.
fn saved_addresses(book: &Book) -> Vec<EmulatorAddress> {
    let mut all: Vec<EmulatorAddress> = Vec::new();
    for held in book.entries.values() {
        for (_, address) in addresses(&held.record) {
            if !all.contains(&address) {
                all.push(address);
            }
        }
    }
    all
}

/// The egress policy's form of `address`: `None` for loopback, which is reached without one.
fn policy_form(address: &EmulatorAddress) -> Option<AddedEmulatorHost> {
    AddedEmulatorHost::of_url(&address.root_url().ok()?)
}

/// Sets the egress policy's emulator hosts from the saved emulator connections (CON-035): their
/// hosts other than loopback, each with its port and scheme. A policy that takes none, the web
/// build's, is left as it is: no such connection can be saved there.
pub(crate) fn sync_hosts(net: &Net, book: Option<&Book>) {
    let Some(network) = &net.network else {
        return;
    };
    if !network.policy.accepts_emulator_hosts() {
        return;
    }
    let hosts = book
        .map(saved_addresses)
        .unwrap_or_default()
        .iter()
        .filter_map(policy_form)
        .collect();
    // A fillable policy always takes them.
    let _ = network.policy.set_emulator_hosts(hosts);
}

/// The added hosts discovery is given: the saved emulator connections' addresses that the egress
/// policy admits as they are, so that discovery asks no host the policy would refuse, and none in
/// a scheme the user did not choose (CON-030, CON-122). None when the run is on loopback only
/// (CON-117).
pub(crate) fn added_hosts(net: &Net, book: &Book, loopback_only: bool) -> AddedHosts {
    if loopback_only {
        return AddedHosts::none();
    }
    let held = net
        .network
        .as_ref()
        .map(|network| network.policy.emulator_hosts())
        .unwrap_or_default();
    AddedHosts::new(
        saved_addresses(book)
            .into_iter()
            .filter(|address| match policy_form(address) {
                Some(form) => held.contains(&form),
                None => address.host().is_loopback(),
            })
            .collect(),
    )
}

// ----- the transports --------------------------------------------------------------------------

/// The `HttpClient` of an emulator connection's requests (CON-032, CON-033, SEC-054): only of the
/// emulator class, only to one of the connection's own emulators, with the admin token of that
/// emulator and no other credential.
pub(crate) struct EmulatorJoined {
    pub(crate) http: Arc<dyn HttpClient>,
    pub(crate) emulators: Vec<(EmulatorService, EmulatorAddress)>,
    /// The connection's gate (ARC-044); `None` for the re-check of a discovery, which is no
    /// connection's.
    pub(crate) gate: Option<Gate>,
}

impl EmulatorJoined {
    fn prepare(&self, request: HttpRequest) -> Result<HttpRequest, Error> {
        if request.class() != DestinationClass::Emulator {
            return Err(Error::new(Category::InvalidInput, WRONG_CLASS));
        }
        let origin = request.url().origin();
        let service = self
            .emulators
            .iter()
            .find(|(_, address)| address.root_url().is_ok_and(|root| root.origin() == origin))
            .map(|(service, _)| *service)
            .ok_or_else(|| Error::new(Category::InvalidInput, NOT_ITS_EMULATOR))?;
        // A request that already carries a credential is refused here, before the admin token
        // could be added beside it.
        check_emulator_request(&request)?;
        let request = attach_admin(request, Target::Service(service))?;
        check_emulator_request(&request)?;
        Ok(request)
    }
}

impl HttpClient for EmulatorJoined {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let prepared = self.prepare(request);
        Box::pin(async move {
            let prepared = prepared?;
            match &self.gate {
                // Sent only once a place is taken: the adapter's `send` starts nothing before.
                Some(gate) => gate.send(async { self.http.send(prepared).await }).await,
                None => self.http.send(prepared).await,
            }
        })
    }
}

/// The `HttpClient` of discovery: only requests of the emulator class, carrying no credential
/// (CON-030, CON-032); the hub, the Emulator UI and the probes take no token.
pub(crate) struct DiscoveryTransport {
    pub(crate) http: Arc<dyn HttpClient>,
}

impl HttpClient for DiscoveryTransport {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        let checked = if request.class() == DestinationClass::Emulator {
            check_emulator_request(&request).map(|()| request)
        } else {
            Err(Error::new(Category::InvalidInput, WRONG_CLASS))
        };
        Box::pin(async move { self.http.send(checked?).await })
    }
}

// ----- what the interface reads ----------------------------------------------------------------

/// Where an emulator listens, as the interface shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AddressView {
    /// `http` or `https`.
    pub scheme: &'static str,
    /// The host as a URL writes it: an IPv6 address in brackets. It is loopback, or a host the
    /// user typed; never text taken from an answer (CON-030).
    pub host: String,
    /// The port.
    pub port: u16,
    /// Plain HTTP to a host other than loopback: the interface shows the persistent "not
    /// encrypted" marker (CON-035, SEC-022).
    pub not_encrypted: bool,
}

impl AddressView {
    pub(crate) fn of(address: &EmulatorAddress) -> Self {
        Self {
            scheme: address.scheme().as_str(),
            host: address.host().url_text(),
            port: address.port(),
            not_encrypted: not_encrypted(address),
        }
    }

    /// The address of an activity entry; `None` for one that this build cannot read.
    pub(crate) fn of_stored(stored: &StoredHost) -> Option<Self> {
        address_of(stored).map(|address| Self::of(&address))
    }
}

/// Whether requests to `address` go in clear to another machine (CON-035, SEC-022).
pub(crate) fn not_encrypted(address: &EmulatorAddress) -> bool {
    address.scheme() == Scheme::Http && !address.host().is_loopback()
}

/// Whether an emulator runs, as the last test or discovery that reached it found (CON-034).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Running {
    /// It answered as only it answers.
    Running,
    /// Nothing listens there: it is stopped.
    Stopped,
    /// Something else answers at that address.
    SomethingElse,
    /// No usable answer: see the code.
    Failed,
    /// Neither a test nor a discovery reached it in this run.
    Unknown,
}

/// One emulator of a saved emulator connection (CON-034).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EmulatorView {
    /// The service.
    pub service: ServiceName,
    /// Where it listens.
    pub address: AddressView,
    /// Whether it runs.
    pub running: Running,
    /// The error's code, when `running` is `failed`.
    pub code: Option<&'static str>,
}

/// One emulator a connection names and where it would be reached, before the connection is
/// saved: in the import preview, so that the user sees each host an import would add (CON-035,
/// SEC-065).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NamedEmulator {
    /// The service.
    pub service: ServiceName,
    /// Where it would be reached.
    pub address: AddressView,
}

/// The emulators of `record`, each with where it would be reached; none for a connection of
/// another kind.
pub(crate) fn named(record: &ConnectionRecord) -> Vec<NamedEmulator> {
    addresses(record)
        .iter()
        .map(|(service, address)| NamedEmulator {
            service: service_name(*service),
            address: AddressView::of(address),
        })
        .collect()
}

/// How a found emulator was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FoundByName {
    /// The Emulator Hub at the configured port listed it.
    Hub,
    /// A hub confirmed by a locator file listed it (desktop).
    LocatorFile,
    /// The Emulator UI's configuration listed it.
    EmulatorUi,
    /// Its own answer at its default port, no hub having answered (CON-119).
    Probe,
}

impl From<FoundBy> for FoundByName {
    fn from(found_by: FoundBy) -> Self {
        match found_by {
            FoundBy::Hub => Self::Hub,
            FoundBy::LocatorFile => Self::LocatorFile,
            FoundBy::EmulatorUi => Self::EmulatorUi,
            FoundBy::Probe => Self::Probe,
        }
    }
}

/// A running emulator that discovery found (CON-030, CON-123). Nothing is added: the interface
/// offers it, and `connections.add_emulator` adds it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FoundView {
    /// The service.
    pub service: ServiceName,
    /// Where it listens.
    pub address: AddressView,
    /// The project it runs for, when the Emulator UI or a locator file's name says (CON-120);
    /// text from outside, cleaned (SEC-128).
    pub project: Option<Shown>,
    /// How it was found first.
    pub found_by: FoundByName,
    /// The saved connections that already reach it, by ID.
    pub connections: Vec<String>,
}

/// What one emulator's test found (CON-002, CON-034).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmulatorOutcome {
    /// It answered as only it answers.
    Reachable,
    /// Nothing listens there: the emulator is not running.
    NotRunning,
    /// Something else answers at that address.
    SomethingElse,
    /// No usable answer.
    Failed,
}

/// One emulator's result in the connection test of an emulator connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EmulatorReport {
    /// The service.
    pub service: ServiceName,
    /// Where it was asked.
    pub address: AddressView,
    /// What its requests found.
    pub outcome: EmulatorOutcome,
    /// The error's category, for a failure.
    pub category: Option<&'static str>,
    /// The error's code, for a failure.
    pub code: Option<&'static str>,
}

// ----- what the engine remembers ---------------------------------------------------------------

/// What one emulator was last seen doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    running: Running,
    code: Option<ErrorCode>,
}

impl Seen {
    fn of(result: &EmulatorResult) -> Self {
        let (running, code) = match result {
            EmulatorResult::Reachable => (Running::Running, None),
            EmulatorResult::NotRunning => (Running::Stopped, None),
            EmulatorResult::SomethingElse => (Running::SomethingElse, None),
            EmulatorResult::Failed(error) => (Running::Failed, Some(error.code())),
        };
        Self { running, code }
    }
}

#[derive(Default)]
struct State {
    /// The emulators the last runs found, each address once.
    found: Vec<FoundEmulator>,
    /// What each emulator a test or discovery reached was doing then.
    seen: Vec<(EmulatorService, EmulatorAddress, Seen)>,
}

impl State {
    /// Records what the emulator of `service` at `address` was doing, for that address and for
    /// every other address that names the same place ([`same_place`]).
    fn see(&mut self, service: EmulatorService, address: &EmulatorAddress, seen: Seen) {
        let mut exact = false;
        for entry in &mut self.seen {
            if entry.0 == service && same_place(&entry.1, address) {
                exact |= entry.1 == *address;
                entry.2 = seen;
            }
        }
        if !exact {
            self.seen.push((service, address.clone(), seen));
        }
    }
}

/// Whether `a` and `b` reach the same emulator: the same scheme and port, and the same host,
/// where the name `localhost` is the same place as either loopback address, since it means them
/// and is never looked up (SEC-020). A hub lists `127.0.0.1` where the user may type `localhost`.
pub(crate) fn same_place(a: &EmulatorAddress, b: &EmulatorAddress) -> bool {
    let named = |address: &EmulatorAddress| {
        matches!(address.host(), EmulatorHost::Name(_)) && address.host().is_loopback()
    };
    a.scheme() == b.scheme()
        && a.port() == b.port()
        && (a.host() == b.host()
            || (named(a) && b.host().is_loopback())
            || (named(b) && a.host().is_loopback()))
}

/// The emulators found and seen in this run of the program, in memory only (CON-123): never in
/// the store, and forgotten when the program ends.
#[derive(Default)]
pub(crate) struct Emulators {
    state: Mutex<State>,
}

impl Emulators {
    fn with<T>(&self, work: impl FnOnce(&mut State) -> T) -> T {
        work(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Takes in a discovery run: the found emulators it could have found are replaced by what it
    /// found (CON-123), and each one it found is marked running.
    pub(crate) fn found(
        &self,
        run: &Discovery,
        could_have_found: &dyn Fn(&EmulatorAddress) -> bool,
    ) {
        self.with(|state| {
            state
                .found
                .retain(|known| !could_have_found(&known.address));
            for emulator in &run.emulators {
                state.see(
                    emulator.service,
                    &emulator.address,
                    Seen::of(&EmulatorResult::Reachable),
                );
                match state.found.iter_mut().find(|known| {
                    known.service == emulator.service && known.address == emulator.address
                }) {
                    Some(known) => *known = emulator.clone(),
                    None => state.found.push(emulator.clone()),
                }
            }
        });
    }

    /// Takes in what a test or a re-check found. A found emulator that is not running leaves the
    /// list (CON-123).
    pub(crate) fn tested(&self, results: &[(EmulatorService, EmulatorAddress, EmulatorResult)]) {
        self.with(|state| {
            for (service, address, result) in results {
                state.see(*service, address, Seen::of(result));
                if *result != EmulatorResult::Reachable {
                    state.found.retain(|known| {
                        !(known.service == *service && same_place(&known.address, address))
                    });
                }
            }
        });
    }

    /// The project the found emulators at these addresses run for, when one names it (CON-120).
    pub(crate) fn project_of(
        &self,
        emulators: &[(EmulatorService, EmulatorAddress)],
    ) -> Option<ProjectId> {
        self.with(|state| {
            state.found.iter().find_map(|known| {
                emulators
                    .iter()
                    .any(|(service, address)| {
                        known.service == *service && same_place(&known.address, address)
                    })
                    .then(|| known.project.clone())
                    .flatten()
            })
        })
    }

    /// The emulators of `record`, each with whether it runs (CON-034).
    pub(crate) fn views(&self, record: &ConnectionRecord) -> Vec<EmulatorView> {
        let emulators = addresses(record);
        self.with(|state| {
            emulators
                .iter()
                .map(|(service, address)| {
                    let seen = state
                        .seen
                        .iter()
                        .find(|(known, at, _)| known == service && at == address)
                        .or_else(|| {
                            state
                                .seen
                                .iter()
                                .find(|(known, at, _)| known == service && same_place(at, address))
                        })
                        .map(|(_, _, seen)| *seen);
                    EmulatorView {
                        service: service_name(*service),
                        address: AddressView::of(address),
                        running: seen.map_or(Running::Unknown, |seen| seen.running),
                        code: seen.and_then(|seen| seen.code).map(ErrorCode::as_str),
                    }
                })
                .collect()
        })
    }

    /// The found emulators, each marked with the saved connections that reach it.
    pub(crate) fn found_views(&self, book: Option<&Book>) -> Vec<FoundView> {
        let saved: Vec<(String, Vec<(EmulatorService, EmulatorAddress)>)> = book
            .map(|book| {
                book.entries
                    .values()
                    .map(|held| (held.record.id.as_str().to_owned(), addresses(&held.record)))
                    .collect()
            })
            .unwrap_or_default();
        self.with(|state| {
            state
                .found
                .iter()
                .map(|known| FoundView {
                    service: service_name(known.service),
                    address: AddressView::of(&known.address),
                    project: known
                        .project
                        .as_ref()
                        .map(|project| Shown::of(project.as_str())),
                    found_by: known.found_by.into(),
                    connections: saved
                        .iter()
                        .filter(|(_, emulators)| {
                            emulators.iter().any(|(service, address)| {
                                *service == known.service && same_place(address, &known.address)
                            })
                        })
                        .map(|(id, _)| id.clone())
                        .collect(),
                })
                .collect()
        })
    }
}

// ----- running discovery and the test ----------------------------------------------------------

/// What one discovery run is given.
pub(crate) struct Run<'a> {
    /// The ports on loopback (CON-118).
    pub(crate) ports: EmulatorPorts,
    /// The saved emulator connections' addresses, each with its service.
    pub(crate) saved: Vec<(EmulatorService, EmulatorAddress)>,
    /// The hosts the user added; none for a run on loopback only.
    pub(crate) added: AddedHosts,
    /// Whether the user cancelled (ARC-037).
    pub(crate) cancel: &'a dyn firecraft_clients::Cancellation,
}

/// Runs discovery once (CON-030, CON-119, CON-120), then re-checks each saved emulator that the
/// run could have found and did not, with the requests of the connection test, so that it is
/// marked stopped or running (CON-034, CON-123). Remembers what it found; adds nothing.
///
/// # Errors
///
/// [`NETWORK_UNAVAILABLE`](super::view::NETWORK_UNAVAILABLE) without network ports; `Cancelled`
/// when the user cancelled.
pub(crate) async fn run_discovery(net: &Net, run: Run<'_>) -> Result<Discovery, Error> {
    let network = network(net)?;
    let transport = DiscoveryTransport {
        http: Arc::clone(&network.http),
    };
    let clock = Arc::clone(&net.clock);
    let limit = move || clock.sleep(DISCOVERY_LIMIT);
    let locators = network
        .emulators
        .locators
        .as_deref()
        .filter(|_| network.emulators.platform == PlatformKind::Desktop);
    let options = DiscoveryOptions {
        ports: run.ports,
        added: &run.added,
        limit: &limit,
        cancel: run.cancel,
    };
    let found = discover(&transport, locators, &options).await?;
    let added = run.added.clone();
    let could_have_found = move |address: &EmulatorAddress| {
        address.host().is_loopback() || added_contains(&added, address)
    };
    net.emulators.found(&found, &could_have_found);
    let missing: Vec<(EmulatorService, EmulatorAddress)> =
        run.saved
            .into_iter()
            .filter(|(service, address)| {
                could_have_found(address)
                    && !found.emulators.iter().any(|known| {
                        known.service == *service && same_place(&known.address, address)
                    })
            })
            .collect();
    if !missing.is_empty() && !run.cancel.cancelled() {
        recheck(net, &network.http, &missing, None).await;
    }
    Ok(found)
}

fn added_contains(added: &AddedHosts, address: &EmulatorAddress) -> bool {
    firecraft_clients::usable_address(&address.host().url_text(), address.port(), added)
        .is_some_and(|usable| usable == *address)
}

/// Tests `emulators` and remembers what each was doing; through `gate`, for a connection's
/// test.
async fn recheck(
    net: &Net,
    http: &Arc<dyn HttpClient>,
    emulators: &[(EmulatorService, EmulatorAddress)],
    gate: Option<Gate>,
) -> Vec<(EmulatorService, EmulatorAddress, EmulatorResult)> {
    let transport = EmulatorJoined {
        http: Arc::clone(http),
        emulators: emulators.to_vec(),
        gate,
    };
    let clock = Arc::clone(&net.clock);
    let limit = move || clock.sleep(TEST_LIMIT);
    let results: Vec<(EmulatorService, EmulatorAddress, EmulatorResult)> =
        test_emulators(&transport, emulators, &limit)
            .await
            .into_iter()
            .zip(emulators)
            .map(|((service, result), (_, address))| (service, address.clone(), result))
            .collect();
    net.emulators.tested(&results);
    results
}

/// The connection test of the emulator connection `record` (CON-002, CON-034): the requests of the
/// emulator probe table for each of its emulators, with the admin token where the table says.
///
/// # Errors
///
/// [`NETWORK_UNAVAILABLE`](super::view::NETWORK_UNAVAILABLE) without network ports.
pub(crate) async fn test(net: &Net, record: &ConnectionRecord) -> Result<TestReport, Error> {
    let network = network(net)?;
    let emulators = addresses(record);
    let gate = net.gates.of(&record.id, record.request_concurrency);
    let results = recheck(net, &network.http, &emulators, Some(gate)).await;
    let emulators = results
        .iter()
        .map(|(service, address, result)| {
            let (outcome, error) = match result {
                EmulatorResult::Reachable => (EmulatorOutcome::Reachable, None),
                EmulatorResult::NotRunning => (EmulatorOutcome::NotRunning, None),
                EmulatorResult::SomethingElse => (EmulatorOutcome::SomethingElse, None),
                EmulatorResult::Failed(error) => (EmulatorOutcome::Failed, Some(error)),
            };
            EmulatorReport {
                service: service_name(*service),
                address: AddressView::of(address),
                outcome,
                category: error.map(|error| error.category().as_str()),
                code: error.map(|error| error.code().as_str()),
            }
        })
        .collect();
    Ok(TestReport {
        project_unknown: false,
        services: Vec::new(),
        emulators,
    })
}

fn network(net: &Net) -> Result<super::NetworkPorts, Error> {
    net.network
        .clone()
        .ok_or_else(|| Error::new(Category::Unsupported, super::view::NETWORK_UNAVAILABLE))
}

#[cfg(test)]
mod tests;
