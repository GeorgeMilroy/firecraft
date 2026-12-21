//! Finding the emulators that run (CON-030, CON-117 to CON-120): what discovery may ask, in which
//! order, and what it returns. It adds nothing anywhere: the result is a list, and the caller
//! decides what to show and what the user adds (CON-117, CON-123).
//!
//! 1. At the same time: the hub at the configured port on loopback, `GET /emulators` (KC-018);
//!    the Emulator UI at its configured port, `GET /api/config` (KC-176); and, on desktop, the
//!    locator files of the system's temporary directory (KC-019), through the `HubLocators` port.
//! 2. Each locator file, at the same time as the others: its project from its name, then its
//!    origins one after another, each passed through [`usable_address`]. A file is used only when the
//!    hub at one of its origins answers `GET /` with the file's `pid` (KC-309, KC-310); that hub's
//!    `GET /emulators` then gives its emulators, of the file's project. A file no hub confirms is
//!    stale and ignored.
//! 3. When no hub answered, neither at the configured port nor through a file (CON-119): each
//!    service's identifying request to its configured port on loopback, at the same time; only an
//!    answer that identifies the expected emulator is offered.
//!
//! A host from an answer or a file is used only when [`usable_address`] allows it; every other is
//! dropped and counted, never asked about. An added host is asked with the scheme the user chose
//! for it (CON-122), so that a host added as `https` is never asked in clear. Each request has a time limit of its own, which the
//! caller passes in, and no request starts once the caller says that discovery is cancelled
//! (ARC-037); dropping the future stops every request at once.

use std::fmt;

use firecraft_model::Error;
use firecraft_ports::{BoxFuture, HttpClient, HubLocators, LocatorFile};

use super::address::{AddedHosts, EmulatorAddress, EmulatorHost, usable_address};
use super::answers::{
    EmulatorList, EmulatorName, UiConfig, locator_project, origin_parts, read_emulator_list,
    read_hub_locator, read_locator_file, read_ui_config,
};
use super::check::{Asked, ask, identifies};
use super::requests::EmulatorRequest;
use super::{Cancellation, EmulatorPorts, EmulatorService, TimeLimit, cancelled};
use crate::join::{join_all, within};
use crate::request::ProjectId;

/// How an emulator or a hub was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FoundBy {
    /// The hub at the configured port listed it.
    Hub,
    /// A hub confirmed by a locator file listed it, or is that hub.
    LocatorFile,
    /// The Emulator UI's configuration listed it.
    EmulatorUi,
    /// Its own identifying request, sent because no hub answered.
    Probe,
}

/// A running emulator of a service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundEmulator {
    /// The service.
    pub service: EmulatorService,
    /// Where it listens.
    pub address: EmulatorAddress,
    /// The project it runs for, when a locator file's name or the Emulator UI says (CON-120);
    /// otherwise the user is asked.
    pub project: Option<ProjectId>,
    /// How it was found first.
    pub found_by: FoundBy,
}

/// A running Emulator Hub.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundHub {
    /// Where it listens.
    pub address: EmulatorAddress,
    /// The project, from a locator file's name.
    pub project: Option<ProjectId>,
    /// [`FoundBy::Hub`] for the configured port, [`FoundBy::LocatorFile`] for a confirmed file.
    pub found_by: FoundBy,
}

/// What one discovery run found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    /// The running emulators of the four services, each address once.
    pub emulators: Vec<FoundEmulator>,
    /// The hubs that answered.
    pub hubs: Vec<FoundHub>,
    /// Entries of a hub's list that name another emulator than the four services (the hub
    /// itself, the logging emulator, Functions, …): not offered.
    pub other_emulators: u32,
    /// Hosts of an answer or a file that are neither loopback nor added, and entries or origins
    /// that are not of the documented form: dropped.
    pub dropped_hosts: u32,
    /// Locator files whose name or content is not of the documented form.
    pub unusable_locators: u32,
    /// Locator files that no hub confirmed (KC-309): ignored.
    pub stale_locators: u32,
    /// Whether the locator files could not be read (the port failed or took too long).
    pub locators_unread: bool,
    /// Whether the service probes were sent, because no hub answered (CON-119).
    pub probed: bool,
}

/// What discovery is given.
pub struct DiscoveryOptions<'a> {
    /// The ports to ask on loopback (CON-118).
    pub ports: EmulatorPorts,
    /// The emulator hosts the user already added (CON-030); none on the web.
    pub added: &'a AddedHosts,
    /// The time limit of each request.
    pub limit: &'a dyn TimeLimit,
    /// Whether the user cancelled.
    pub cancel: &'a dyn Cancellation,
}

impl fmt::Debug for DiscoveryOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoveryOptions")
            .field("ports", &self.ports)
            .field("added", &self.added)
            .finish_non_exhaustive()
    }
}

/// What one locator file gave.
enum FileOutcome {
    /// Its name or content is not of the documented form.
    Unusable,
    /// No hub at its origins answered with its `pid`.
    Stale { dropped: u32 },
    /// A hub confirmed it.
    Hub {
        address: EmulatorAddress,
        project: Option<ProjectId>,
        list: EmulatorList,
        dropped: u32,
    },
}

/// What the first step gathered.
enum Gathered {
    Hub(Option<EmulatorList>),
    Ui(Option<UiConfig>),
    Files(Option<Vec<LocatorFile>>),
}

/// Finds the emulators that run. `locators` is the desktop's `HubLocators` port, `None` on the
/// web, where no file is read (CON-030).
///
/// # Errors
///
/// `Cancelled` with code `clients.emulators_cancelled` when the caller cancelled; nothing else
/// fails discovery: an emulator that does not answer is simply not found.
pub async fn discover(
    http: &dyn HttpClient,
    locators: Option<&dyn HubLocators>,
    options: &DiscoveryOptions<'_>,
) -> Result<Discovery, Error> {
    let loopback = |port| EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, port);
    let hub_address = loopback(options.ports.hub);
    let ui_address = loopback(options.ports.ui);
    if options.cancel.cancelled() {
        return Err(cancelled());
    }

    // 1. The configured hub, the UI and the locator files, at the same time.
    let mut first: Vec<BoxFuture<'_, Gathered>> = vec![
        Box::pin(async { Gathered::Hub(list_at(http, &hub_address, options).await) }),
        Box::pin(async {
            let config =
                match ask_unless_cancelled(http, EmulatorRequest::UiConfig, &ui_address, options)
                    .await
                {
                    Asked::Answer { status: 200, body } => read_ui_config(&body).ok(),
                    _ => None,
                };
            Gathered::Ui(config)
        }),
    ];
    if let Some(locators) = locators {
        first.push(Box::pin(async move {
            let files = within(locators.read(), options.limit.start()).await;
            Gathered::Files(files.and_then(Result::ok))
        }));
    }
    let mut discovery = Discovery::default();
    let mut configured_hub = None;
    let mut ui = None;
    let mut files = Vec::new();
    for gathered in join_all(first).await {
        match gathered {
            Gathered::Hub(list) => configured_hub = list,
            Gathered::Ui(config) => ui = config,
            Gathered::Files(Some(read)) => files = read,
            Gathered::Files(None) => discovery.locators_unread = true,
        }
    }
    if options.cancel.cancelled() {
        return Err(cancelled());
    }

    // 2. Each locator file, at the same time as the others.
    let outcomes = join_all(
        files
            .iter()
            .map(|file| {
                let future: BoxFuture<'_, FileOutcome> = Box::pin(follow(http, file, options));
                future
            })
            .collect(),
    )
    .await;
    if options.cancel.cancelled() {
        return Err(cancelled());
    }

    let mut found = Found::default();
    if let Some(list) = &configured_hub {
        found.hub(&mut discovery, hub_address.clone(), None, FoundBy::Hub);
        found.list(
            &mut discovery,
            list,
            None,
            FoundBy::Hub,
            options.added,
            true,
        );
    }
    for outcome in outcomes {
        match outcome {
            FileOutcome::Unusable => {
                discovery.unusable_locators = discovery.unusable_locators.saturating_add(1);
            }
            FileOutcome::Stale { dropped } => {
                discovery.stale_locators = discovery.stale_locators.saturating_add(1);
                discovery.dropped_hosts = discovery.dropped_hosts.saturating_add(dropped);
            }
            FileOutcome::Hub {
                address,
                project,
                list,
                dropped,
            } => {
                discovery.dropped_hosts = discovery.dropped_hosts.saturating_add(dropped);
                // The configured hub's own list was counted already.
                let counted = configured_hub.is_some() && address == hub_address;
                found.hub(
                    &mut discovery,
                    address,
                    project.clone(),
                    FoundBy::LocatorFile,
                );
                found.list(
                    &mut discovery,
                    &list,
                    project,
                    FoundBy::LocatorFile,
                    options.added,
                    !counted,
                );
            }
        }
    }
    if let Some(config) = ui {
        found.list(
            &mut discovery,
            &config.emulators,
            config.project,
            FoundBy::EmulatorUi,
            options.added,
            false,
        );
    }

    // 3. No hub answered: each service's own request at its configured port (CON-119).
    if discovery.hubs.is_empty() {
        discovery.probed = true;
        let probes = join_all(
            EmulatorService::ALL
                .iter()
                .map(|service| {
                    let service = *service;
                    let future: BoxFuture<'_, Option<FoundEmulator>> = Box::pin(async move {
                        probe(http, service, options.ports.of(service), options).await
                    });
                    future
                })
                .collect(),
        )
        .await;
        if options.cancel.cancelled() {
            return Err(cancelled());
        }
        for emulator in probes.into_iter().flatten() {
            found.emulator(emulator);
        }
    }
    discovery.emulators = found.emulators;
    discovery
        .emulators
        .sort_by_key(|emulator| (emulator.service, emulator.address.port()));
    Ok(discovery)
}

/// The emulators and hubs found so far, each address once.
#[derive(Default)]
struct Found {
    emulators: Vec<FoundEmulator>,
}

impl Found {
    /// Adds `emulator`, or gives the one already found at its address the project it lacks.
    fn emulator(&mut self, emulator: FoundEmulator) {
        match self
            .emulators
            .iter_mut()
            .find(|known| known.service == emulator.service && known.address == emulator.address)
        {
            Some(known) => {
                if known.project.is_none() {
                    known.project = emulator.project;
                }
            }
            None => self.emulators.push(emulator),
        }
    }

    fn hub(
        &mut self,
        discovery: &mut Discovery,
        address: EmulatorAddress,
        project: Option<ProjectId>,
        found_by: FoundBy,
    ) {
        match discovery
            .hubs
            .iter_mut()
            .find(|known| known.address == address)
        {
            Some(known) => {
                if known.project.is_none() {
                    known.project = project;
                }
            }
            None => discovery.hubs.push(FoundHub {
                address,
                project,
                found_by,
            }),
        }
    }

    /// Adds the services of `list`; counts the other emulators when `count_others`, and the
    /// hosts that may not be used.
    fn list(
        &mut self,
        discovery: &mut Discovery,
        list: &EmulatorList,
        project: Option<ProjectId>,
        found_by: FoundBy,
        added: &AddedHosts,
        count_others: bool,
    ) {
        discovery.dropped_hosts = discovery.dropped_hosts.saturating_add(list.dropped);
        for listed in &list.emulators {
            let service = match &listed.name {
                EmulatorName::Service(service) => *service,
                EmulatorName::Other(_) => {
                    if count_others {
                        discovery.other_emulators = discovery.other_emulators.saturating_add(1);
                    }
                    continue;
                }
            };
            let Some(address) = usable_address(listed.host.as_received(), listed.port, added)
            else {
                discovery.dropped_hosts = discovery.dropped_hosts.saturating_add(1);
                continue;
            };
            self.emulator(FoundEmulator {
                service,
                address,
                project: project.clone(),
                found_by,
            });
        }
    }
}

/// `ask`, unless the caller cancelled: then no request is sent.
async fn ask_unless_cancelled(
    http: &dyn HttpClient,
    request: EmulatorRequest,
    address: &EmulatorAddress,
    options: &DiscoveryOptions<'_>,
) -> Asked {
    if options.cancel.cancelled() {
        return Asked::Failed(cancelled());
    }
    ask(http, request, address, options.limit).await
}

/// The list of the hub at `address`, when it answers with one.
async fn list_at(
    http: &dyn HttpClient,
    address: &EmulatorAddress,
    options: &DiscoveryOptions<'_>,
) -> Option<EmulatorList> {
    match ask_unless_cancelled(http, EmulatorRequest::HubEmulators, address, options).await {
        Asked::Answer { status: 200, body } => read_emulator_list(&body).ok(),
        _ => None,
    }
}

/// Follows one locator file to its hub (CON-030, KC-309, KC-310).
async fn follow(
    http: &dyn HttpClient,
    file: &LocatorFile,
    options: &DiscoveryOptions<'_>,
) -> FileOutcome {
    let (Ok(project), Ok(locator)) = (
        locator_project(file.project()),
        read_locator_file(file.bytes()),
    ) else {
        return FileOutcome::Unusable;
    };
    let mut dropped: u32 = 0;
    for origin in &locator.origins {
        let address = origin_parts(origin.as_received())
            .and_then(|(host, port)| usable_address(host, port, options.added));
        let Some(address) = address else {
            dropped = dropped.saturating_add(1);
            continue;
        };
        let confirmed = match ask_unless_cancelled(
            http,
            EmulatorRequest::HubLocator,
            &address,
            options,
        )
        .await
        {
            Asked::Answer { status: 200, body } => {
                read_hub_locator(&body).is_ok_and(|answer| answer.pid == locator.pid)
            }
            _ => false,
        };
        if !confirmed {
            continue;
        }
        if let Some(list) = list_at(http, &address, options).await {
            return FileOutcome::Hub {
                address,
                project,
                list,
                dropped,
            };
        }
    }
    FileOutcome::Stale { dropped }
}

/// The emulator of `service` at `port` on loopback, when its identifying request is answered as
/// only it answers (CON-119).
async fn probe(
    http: &dyn HttpClient,
    service: EmulatorService,
    port: u16,
    options: &DiscoveryOptions<'_>,
) -> Option<FoundEmulator> {
    let address = EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, port);
    let request = EmulatorRequest::identifying(service);
    match ask_unless_cancelled(http, request, &address, options).await {
        Asked::Answer { status, body } if identifies(request, status, &body) => {
            Some(FoundEmulator {
                service,
                address,
                project: None,
                found_by: FoundBy::Probe,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
