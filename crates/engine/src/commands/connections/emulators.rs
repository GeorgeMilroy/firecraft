//! `connections.discover_emulators` and `connections.add_emulator` (CON-002, CON-030 to CON-035,
//! CON-117 to CON-123, SEC-022, SEC-051, SEC-054).
//!
//! Discovery adds nothing: it returns what runs, remembered in memory with what earlier runs found
//! (CON-123), and marks what a saved connection already reaches. An emulator connection is always
//! tagged Local, whatever the caller sends (CON-033), and is saved whatever its test says about
//! running, so that a stopped emulator can be added and works once it answers (CON-123); an
//! address that is refused saves nothing. A host other than loopback and `https` are desktop
//! only (CON-035, CON-122), and only this command, which only the user runs (ARC-039), adds one.

use firecraft_clients::{EmulatorAddress, EmulatorPorts, EmulatorService, ProjectId};
use firecraft_i18n::key;
use firecraft_model::{
    Category, Confirm, Effect, Error, FactValue, RunsAs, Scope, StaticText, Undo, text,
};
use firecraft_ports::egress::EMULATOR_HOSTS_FIXED;
use firecraft_ports::{BoxFuture, PlatformKind};
use firecraft_store::records::{ConnectionRecord, Environment, Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{network, open, shown};
use crate::command::{Command, Context};
use crate::commands::settings::load as load_settings;
use crate::connections::emulators::{
    self, AddressView, FoundView, NO_EMULATOR, PROJECT_NEEDED, Run, not_encrypted, service_name,
    stored,
};
use crate::connections::view::{
    ConnectionView, LastTest, ServiceName, Shown, Tag, TestReport, setting_refused,
};
use crate::connections::{Held, Holding, Net};
use crate::local::Slot;
use crate::spec::{CommandMeta, StoreNeed};

/// What a discovery run needs from the store: the ports of the settings (CON-118), whether to run
/// at start (CON-117), and the saved emulators.
struct Known {
    ports: EmulatorPorts,
    at_start: bool,
    saved: Vec<(EmulatorService, EmulatorAddress)>,
    added: firecraft_clients::AddedHosts,
}

async fn known(slot: &mut Slot, net: &Net, loopback_only: bool) -> Result<Known, Error> {
    let settings = load_settings(slot.store()?).await?.0;
    let (_, _, book) = slot.connections()?;
    let mut saved = Vec::new();
    for held in book.entries.values() {
        for entry in emulators::addresses(&held.record) {
            if !saved.contains(&entry) {
                saved.push(entry);
            }
        }
    }
    Ok(Known {
        ports: EmulatorPorts {
            hub: settings.emulator_hub_port,
            ui: settings.emulator_ui_port,
            ..EmulatorPorts::DEFAULT
        },
        at_start: settings.find_emulators_at_start,
        saved,
        added: emulators::added_hosts(net, book, loopback_only),
    })
}

/// Runs discovery once with what `known` gives, and tells the interface.
async fn discover(context: &Context, known: Known) -> Result<firecraft_clients::Discovery, Error> {
    let net = context.local().net();
    let cancel = || context.is_cancelled();
    let found = emulators::run_discovery(
        net,
        Run {
            ports: known.ports,
            saved: known.saved,
            added: known.added,
            cancel: &cancel,
        },
    )
    .await?;
    context
        .local()
        .changed(|changes| changes.connections.emulators = true);
    Ok(found)
}

// ----- connections.discover_emulators ----------------------------------------------------------

/// `connections.discover_emulators`: `{}`, or `{"at_start": true}` for the one run the desktop
/// app makes when it starts (CON-117).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DiscoverParams {
    /// The run the desktop app makes when it starts: on loopback only, and only when the setting
    /// `behavior.find_emulators_at_start` is on; never on the web (CON-117).
    #[serde(default)]
    pub at_start: bool,
}

/// What `connections.discover_emulators` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DiscoverOutput {
    /// Whether discovery ran: not at start when the setting is off or on the web.
    pub ran: bool,
    /// The running emulators found, this run's and those earlier runs found where this one could
    /// not look, each marked with the saved connections that reach it (CON-123).
    pub emulators: Vec<FoundView>,
    /// How many Emulator Hubs answered.
    pub hubs: u32,
    /// Whether each service was probed at its default port, because no hub answered (CON-119).
    pub probed: bool,
    /// Entries of a hub's list that name an emulator of another kind: not offered.
    pub other_emulators: u32,
    /// Hosts in an answer or a file that are neither loopback nor added, and entries not of the
    /// documented form: dropped, never asked (CON-030).
    pub dropped_hosts: u32,
    /// Locator files whose name or content is not of the documented form.
    pub unusable_locators: u32,
    /// Locator files that no hub confirmed: ignored (KC-309).
    pub stale_locators: u32,
    /// Whether the locator files could not be read.
    pub locators_unread: bool,
}

/// `connections.discover_emulators` (CON-030, CON-117, CON-119, CON-120, CON-123): one discovery
/// run. It adds no connection and polls nothing; cancelling it stops its requests at once
/// (ARC-037).
#[derive(Clone, Copy, Debug, Default)]
pub struct DiscoverEmulators;

impl Command for DiscoverEmulators {
    type Params = DiscoverParams;
    type Output = DiscoverOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.discover_emulators"),
        title: key!("Find running emulators"),
        summary: key!(
            "Looks for the Firebase emulators that run on this machine, and on the emulator \
             hosts already added, without adding any connection."
        ),
        effect: Effect::Read,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: DiscoverParams,
        context: Context,
    ) -> BoxFuture<'a, Result<DiscoverOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let network = network(net)?;
            let known = {
                let mut slot = open(&context).await?;
                known(&mut slot, net, params.at_start).await?
            };
            // The web never discovers at start, and the desktop only with the setting on.
            let skip = params.at_start
                && (network.emulators.platform == PlatformKind::Web || !known.at_start);
            let found = if skip {
                None
            } else {
                Some(discover(&context, known).await?)
            };
            let emulators = {
                let mut slot = open(&context).await?;
                let (_, _, book) = slot.connections()?;
                net.emulators.found_views(Some(book))
            };
            let found = found.unwrap_or_default();
            Ok(DiscoverOutput {
                ran: !skip,
                emulators,
                hubs: u32::try_from(found.hubs.len()).unwrap_or(u32::MAX),
                probed: found.probed,
                other_emulators: found.other_emulators,
                dropped_hosts: found.dropped_hosts,
                unusable_locators: found.unusable_locators,
                stale_locators: found.stale_locators,
                locators_unread: found.locators_unread,
            })
        })
    }
}

// ----- connections.add_emulator ----------------------------------------------------------------

/// `connections.add_emulator`: the project and one address per service, each as the user typed
/// it or the interface prefilled it from a discovery or the defaults (CON-031): `127.0.0.1:8080`,
/// `[::1]:9099`, `https://emulators.example.test:8443`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddEmulatorParams {
    /// The project ID. The one the Emulator UI or a locator file names for these emulators is
    /// used where one does (CON-120); this one otherwise, and it must then be given.
    #[serde(default)]
    pub project_id: Option<String>,
    /// The connection's name; the project ID when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// Ignored: an emulator connection is always tagged Local (CON-033).
    #[serde(default)]
    pub environment: Option<Tag>,
    /// Whether the connection is read-only (SEC-050).
    #[serde(default)]
    pub read_only: bool,
    /// The Cloud Firestore emulator's address.
    #[serde(default)]
    pub firestore: Option<String>,
    /// The Authentication emulator's address.
    #[serde(default)]
    pub authentication: Option<String>,
    /// The Realtime Database emulator's address.
    #[serde(default)]
    pub realtime_database: Option<String>,
    /// The Cloud Storage emulator's address.
    #[serde(default)]
    pub cloud_storage: Option<String>,
}

/// What `connections.add_emulator` returns: the connection saved and its test, or why nothing
/// was saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AddEmulatorOutput {
    /// The connection saved, tagged Local; `None` when nothing was saved (`not_saved`).
    pub connection: Option<ConnectionView>,
    /// What the test found per emulator (CON-002): a stopped emulator is saved too. `None` when
    /// nothing was saved.
    pub test: Option<TestReport>,
    /// The services whose traffic goes unencrypted to another machine: the interface shows the
    /// warning of CON-035 and SEC-022 and keeps the "not encrypted" marker.
    pub not_encrypted: Vec<ServiceName>,
    /// Why nothing was saved, when nothing was: the answer the user acts on, not a failure.
    pub not_saved: Option<EmulatorNotSaved>,
}

/// Why `connections.add_emulator` saved nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EmulatorNotSaved {
    /// The project the emulators at these addresses run for, as the Emulator UI or a locator
    /// file names it, which differs from the project ID given (CON-120, CON-122): text from
    /// outside, cleaned (SEC-128). Leaving the project ID out uses it.
    pub project: Shown,
}

/// The name of a service, as the fact `service` of a refused address.
const fn fact_name(service: EmulatorService) -> StaticText {
    match service {
        EmulatorService::Firestore => text!("firestore"),
        EmulatorService::Authentication => text!("authentication"),
        EmulatorService::RealtimeDatabase => text!("realtime_database"),
        EmulatorService::CloudStorage => text!("cloud_storage"),
    }
}

/// The addresses given, by service, in the order of the parameters.
fn given(params: &AddEmulatorParams) -> [(EmulatorService, &Option<String>); 4] {
    [
        (EmulatorService::Firestore, &params.firestore),
        (EmulatorService::Authentication, &params.authentication),
        (EmulatorService::RealtimeDatabase, &params.realtime_database),
        (EmulatorService::CloudStorage, &params.cloud_storage),
    ]
}

/// One address as the user typed it, read on `platform` (CON-031, CON-035, CON-121, CON-122):
/// the one reading both adding and checking use. A host other than loopback is refused where
/// the egress policy cannot take it.
fn read_address(
    service: EmulatorService,
    text: &str,
    platform: PlatformKind,
    accepts_hosts: bool,
) -> Result<EmulatorAddress, Error> {
    let address = EmulatorAddress::parse(text, platform)
        .map_err(|error| error.with_fact(text!("service"), fact_name(service)))?;
    // A host other than loopback is reached only through the egress policy's added hosts,
    // which a policy fixed when it was built cannot take (SEC-070).
    if !address.host().is_loopback() && !accepts_hosts {
        return Err(Error::new(Category::Unsupported, EMULATOR_HOSTS_FIXED)
            .with_fact(text!("service"), fact_name(service)));
    }
    Ok(address)
}

/// The addresses given, each read on `platform` (CON-031, CON-035, CON-121, CON-122).
fn read_addresses(
    params: &AddEmulatorParams,
    platform: PlatformKind,
    accepts_hosts: bool,
) -> Result<Vec<(EmulatorService, EmulatorAddress)>, Error> {
    let mut read = Vec::new();
    for (service, text) in given(params) {
        let Some(text) = text else {
            continue;
        };
        read.push((
            service,
            read_address(service, text, platform, accepts_hosts)?,
        ));
    }
    if read.is_empty() {
        return Err(Error::new(Category::InvalidInput, NO_EMULATOR));
    }
    Ok(read)
}

/// The project of the emulators at `addresses`, as [`project_for`] finds it.
enum ProjectFor {
    /// The project to save the connection with.
    Use(String),
    /// The project the emulators run for, which differs from the one given: nothing is saved.
    Differs(String),
}

/// The project of the emulators at `addresses` (CON-120): the one the Emulator UI or a locator
/// file names, found by an earlier discovery or by one run now; otherwise `given`. A `given` one
/// that differs from the one named is answered, not refused: it is the user's to settle.
async fn project_for(
    context: &Context,
    addresses: &[(EmulatorService, EmulatorAddress)],
    given: Option<String>,
) -> Result<ProjectFor, Error> {
    let net = context.local().net();
    let mut named = net.emulators.project_of(addresses);
    if named.is_none() {
        let known = {
            let mut slot = open(context).await?;
            known(&mut slot, net, false).await?
        };
        discover(context, known).await?;
        named = net.emulators.project_of(addresses);
    }
    match (named, given) {
        (Some(named), Some(given)) if named.as_str() != given => {
            Ok(ProjectFor::Differs(named.as_str().to_owned()))
        }
        (Some(named), _) => Ok(ProjectFor::Use(named.as_str().to_owned())),
        (None, Some(given)) => {
            ProjectId::parse(&given)?;
            Ok(ProjectFor::Use(given))
        }
        (None, None) => Err(Error::new(Category::InvalidInput, PROJECT_NEEDED)),
    }
}

/// `connections.add_emulator` (CON-002, CON-031 to CON-035, CON-120 to CON-123).
#[derive(Clone, Copy, Debug, Default)]
pub struct AddEmulator;

impl Command for AddEmulator {
    type Params = AddEmulatorParams;
    type Output = AddEmulatorOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.add_emulator"),
        title: key!("Add an emulator connection"),
        summary: key!(
            "Saves a connection to Firebase emulators, tagged Local, and tests each emulator."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        // It changes connections, and is the only way an emulator host is added (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: AddEmulatorParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AddEmulatorOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let network = network(net)?;
            let addresses = read_addresses(
                &params,
                network.emulators.platform,
                network.policy.accepts_emulator_hosts(),
            )?;
            let project_id =
                match project_for(&context, &addresses, params.project_id.clone()).await? {
                    ProjectFor::Use(project_id) => project_id,
                    // Nothing is saved, and the project found is named, so that the user can
                    // leave the project ID out or start the emulators for theirs (CON-120).
                    ProjectFor::Differs(found) => {
                        return Ok(AddEmulatorOutput {
                            connection: None,
                            test: None,
                            not_encrypted: Vec::new(),
                            not_saved: Some(EmulatorNotSaved {
                                project: Shown::of(&found),
                            }),
                        });
                    }
                };
            let name = match params.name {
                Some(name) if name.trim().is_empty() => {
                    return Err(setting_refused(text!("name")));
                }
                Some(name) => name,
                None => project_id.clone(),
            };
            let random = context.local().random()?;
            let mut record = ConnectionRecord::new(
                RecordId::new(&*random)?,
                name,
                project_id,
                Method::Emulator,
                // Always Local, whatever the caller sent (CON-033, SEC-051).
                Environment::Local,
                None,
                None,
            );
            record.read_only = params.read_only;
            record.added = Some(context.ports().clock.now_utc().millis_since_epoch());
            record.emulators = addresses
                .iter()
                .map(|(service, address)| stored(*service, address))
                .collect();
            let id = record.id.clone();
            // Saved first, so that the egress policy holds its hosts before the test asks them.
            {
                let mut slot = open(&context).await?;
                let (store, keeper, book) = slot.connections()?;
                record.position = book.next_position();
                keeper.save(store, &id, record.clone(), None).await?;
                let holding = net.attach(&record, None);
                book.entries.insert(
                    id.clone(),
                    Held {
                        record: record.clone(),
                        holding,
                        project_gone: false,
                        last_test: None,
                        last_used: None,
                    },
                );
                emulators::sync_hosts(net, Some(book));
            }
            context.local().changed(|changes| {
                changes.connections.appeared.insert(id.as_str().to_owned());
            });
            let test = emulators::test(net, &record).await?;
            let ended = net.clock.now_utc();
            let connection = {
                let mut slot = open(&context).await?;
                let (_, _, book) = slot.connections()?;
                match book.entries.get_mut(&id) {
                    Some(now) => {
                        now.last_test = Some(LastTest {
                            at: ended,
                            test: test.clone(),
                        });
                        now.last_used = Some(ended);
                        shown(&context, now)
                    }
                    None => shown(
                        &context,
                        &Held {
                            record: record.clone(),
                            holding: Holding::Emulator,
                            project_gone: false,
                            last_test: None,
                            last_used: None,
                        },
                    ),
                }
            };
            context.local().changed(|changes| {
                changes.connections.emulators = true;
            });
            Ok(AddEmulatorOutput {
                connection: Some(connection),
                test: Some(test),
                not_encrypted: addresses
                    .iter()
                    .filter(|(_, address)| not_encrypted(address))
                    .map(|(service, _)| service_name(*service))
                    .collect(),
                not_saved: None,
            })
        })
    }
}

// ----- connections.check_emulator_addresses ----------------------------------------------------

/// One address as `connections.check_emulator_addresses` read it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AddressCheck {
    /// The service.
    pub service: ServiceName,
    /// The scheme, host and port as the engine reads them, with whether the connection would be
    /// marked not encrypted (CON-035, SEC-022); `None` when the address is refused.
    pub address: Option<AddressView>,
    /// Why the address is refused; `None` when it is read.
    pub refused: Option<AddressRefusal>,
}

/// Why a typed address is refused: what `connections.add_emulator` would refuse it with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AddressRefusal {
    /// The error's category.
    pub category: &'static str,
    /// The error's code, such as `clients.emulator_address_port`.
    pub code: &'static str,
    /// The column of the first character that is wrong, counted in characters from 1, when the
    /// text could not be read.
    pub column: Option<u64>,
}

/// What `connections.check_emulator_addresses` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckEmulatorOutput {
    /// Each address given, in the order Cloud Firestore, Authentication, Realtime Database,
    /// Cloud Storage.
    pub addresses: Vec<AddressCheck>,
    /// The project the found emulators at these addresses run for, as the Emulator UI or a
    /// locator file named it to a discovery of this run (CON-120); text from outside, cleaned
    /// (SEC-128). `None` when no discovery of this run found one: adding then runs a discovery
    /// of its own, and when the project it finds differs, saves nothing and names it
    /// (`not_saved`).
    pub project: Option<Shown>,
    /// Whether `project_id` was given and differs from `project`: adding would save nothing
    /// (CON-120).
    pub project_differs: bool,
}

/// `connections.check_emulator_addresses` (CON-031, CON-035, CON-120 to CON-122): reads the
/// addresses the user typed exactly as `connections.add_emulator` would, and says per service
/// what it read and whether the connection would be marked not encrypted, or why the address is
/// refused. It saves nothing and sends nothing: the project comes from what the discoveries of
/// this run remember.
///
/// A command of its own rather than a parameter of `connections.add_emulator`, which changes
/// connections and is interactive-only (ARC-039): a read must not need either.
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckEmulatorAddresses;

impl Command for CheckEmulatorAddresses {
    type Params = AddEmulatorParams;
    type Output = CheckEmulatorOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.check_emulator_addresses"),
        title: key!("Check emulator addresses"),
        summary: key!(
            "Reads the emulator addresses typed as adding would, and says which are not \
             encrypted, without saving or sending anything."
        ),
        // It sends nothing: what it reads is the typed text and what this run remembers.
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::None,
    };

    fn run<'a>(
        &'a self,
        params: AddEmulatorParams,
        context: Context,
    ) -> BoxFuture<'a, Result<CheckEmulatorOutput, Error>> {
        Box::pin(async move {
            let net = context.local().net();
            let network = network(net)?;
            let platform = network.emulators.platform;
            let accepts_hosts = network.policy.accepts_emulator_hosts();
            let mut addresses = Vec::new();
            let mut read = Vec::new();
            for (service, text) in given(&params) {
                let Some(text) = text else {
                    continue;
                };
                let check = match read_address(service, text, platform, accepts_hosts) {
                    Ok(address) => {
                        let view = AddressView::of(&address);
                        read.push((service, address));
                        AddressCheck {
                            service: service_name(service),
                            address: Some(view),
                            refused: None,
                        }
                    }
                    Err(error) => AddressCheck {
                        service: service_name(service),
                        address: None,
                        refused: Some(AddressRefusal {
                            category: error.category().as_str(),
                            code: error.code().as_str(),
                            column: match error.fact("column") {
                                Some(FactValue::Unsigned(column)) => Some(column),
                                _ => None,
                            },
                        }),
                    },
                };
                addresses.push(check);
            }
            let found = net.emulators.project_of(&read);
            let project_differs = matches!(
                (&found, &params.project_id),
                (Some(found), Some(given)) if found.as_str() != given
            );
            Ok(CheckEmulatorOutput {
                addresses,
                project: found.map(|project| Shown::of(project.as_str())),
                project_differs,
            })
        })
    }
}
