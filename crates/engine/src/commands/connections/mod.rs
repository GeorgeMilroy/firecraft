//! The connection commands of spec 005 section 10 that need no `gcloud`, no browser and no
//! emulator: listing, adding with a service account key, a pasted token or another project of a
//! credential already held, replacing a credential, changing, duplicating, arranging, removing,
//! removing a credential, and the connection test.
//!
//! Every command that changes connections or credentials is interactive-only (ARC-039). Each
//! change is written to the store through the keeper before the engine shows it, and is then
//! told through [`Changes::connections`](crate::Changes).

mod account;
pub mod add;
pub mod edit;
pub mod emulators;
pub mod remove;
pub mod resources;
pub mod save;
pub mod test;

pub use add::{
    AddAccessToken, AddAccessTokenParams, AddOutput, AddProject, AddProjectParams,
    AddServiceAccount, AddServiceAccountParams, NotSaved, Notice,
};
pub use edit::{
    Arrange, ArrangeOutput, ArrangeParams, CheckCredential, CheckCredentialOutput,
    CheckCredentialParams, Duplicate, DuplicateParams, Placement, PrincipalShown, Principals,
    SetCredential, SetCredentialParams, Update, UpdateOutput, UpdateParams,
};
pub use emulators::{
    AddEmulator, AddEmulatorOutput, AddEmulatorParams, AddressCheck, AddressRefusal,
    CheckEmulatorAddresses, CheckEmulatorOutput, DiscoverEmulators, DiscoverOutput, DiscoverParams,
};
pub use remove::{
    CredentialUsers, CredentialUsersOutput, OldKey, Remove, RemoveConnection,
    RemoveConnectionParams, RemoveCredential, RemoveCredentialOutput, RemoveCredentialParams,
    RemoveOutput, RemoveParams, RemovedKind, StayReason, Stayed,
};
pub use resources::{
    AddResource, AddResourceParams, RemoveResource, RemoveResourceParams, ResourceOutput,
    SetReadOnlyMark, SetReadOnlyMarkParams,
};
pub use save::{SaveCredential, SaveCredentialOutput, SaveCredentialParams};
pub use test::{Test, TestOutput, TestParams};

use firecraft_auth::{ScopeNeed, scopes_for};
use firecraft_clients::{ProjectId, test_connection};
use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::records::{ConnectionRecord, Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, Context};
use crate::connections::join::{Joined, Quota};
use crate::connections::view::{
    self, ConnectionView, LOCAL_IS_FOR_EMULATORS, NETWORK_UNAVAILABLE, ReportFor, Tag, TestReport,
    WRONG_KIND,
};
use crate::connections::{Held, Holding, Net, NetworkPorts, access};
use crate::dispatch::outdated;
use crate::firestore::writes::connection_changed;
use crate::local::{Held as Guard, Slot};
use crate::spec::{CommandMeta, StoreNeed};

/// The store held, with the connections read.
pub(crate) async fn open(context: &Context) -> Result<Guard<Slot>, Error> {
    let mut slot = context.hold(StoreNeed::Open).await?;
    context.local().read_connections(&mut slot).await?;
    Ok(slot)
}

/// The saved connection `id`, as held now.
pub(crate) fn saved(slot: &mut Slot, id: &RecordId) -> Result<Held, Error> {
    let (_, _, book) = slot.connections()?;
    book.get(id)
        .cloned()
        .ok_or_else(|| Error::new(Category::NotFound, view::UNKNOWN))
}

/// The saved connection `id` as held now, for a command that acts on it. An import can turn a
/// connection into another project's under the same ID (LOC-041): what was asked about the project
/// it led to before is refused, as `connections.changed_meanwhile`, before anything of it is
/// changed. A caller that says no place acts on the connection as it is.
pub(crate) fn meant(context: &Context, slot: &mut Slot, id: &RecordId) -> Result<Held, Error> {
    let held = saved(slot, id)?;
    if !context.given().fits(&held.record) {
        return Err(connection_changed());
    }
    as_shown(context, &held.record)?;
    Ok(held)
}

/// Refuses, as unconfirmed, what was answered to a question that showed the connection of `record`
/// with another name, environment tag or quota project than it has now, or as read-only when it is
/// not, or the other way round (SEC-131).
pub(crate) fn as_shown(context: &Context, record: &ConnectionRecord) -> Result<(), Error> {
    if context.given().fits_shown(record) {
        Ok(())
    } else {
        Err(outdated(Vec::new()))
    }
}

/// The network ports, or the refusal of a program that has none.
pub(crate) fn network(net: &Net) -> Result<NetworkPorts, Error> {
    net.network.clone().ok_or_else(|| {
        Error::new(Category::Unsupported, NETWORK_UNAVAILABLE)
            .with_fact(text!("reason"), net.without_network)
    })
}

/// The view of `held`.
pub(crate) fn shown(context: &Context, held: &Held) -> ConnectionView {
    view::view(held, context.local().net(), context.local().home())
}

/// The environment tag of a real project's connection: Local is the emulators' alone (CON-033).
pub(crate) fn real_project_tag(tag: Tag) -> Result<Tag, Error> {
    if tag == Tag::Local {
        return Err(Error::new(Category::InvalidInput, LOCAL_IS_FOR_EMULATORS));
    }
    Ok(tag)
}

/// The requests of the connection test, whose scope sets a test may renew at once (CON-051).
const PROBED: [ScopeNeed; 5] = [
    ScopeNeed::FirebaseProjects,
    ScopeNeed::Firestore,
    ScopeNeed::Authentication,
    ScopeNeed::StorageBuckets,
    ScopeNeed::RealtimeDatabaseInstances,
];

/// How a connection test comes by its tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Renew {
    /// As any request does.
    WhenNeeded,
    /// The user's own test: the pause after a failed renewal ends, "needs attention" holds no probe
    /// back, and new tokens are asked for while the ones held are used (CON-051).
    Now,
    /// The same, and the probes wait for the answers: whether the credential is good is what the
    /// test is to find out, and probes with the tokens held would end before it is known (CON-130).
    First,
}

/// Whether the credential of `record` was refused for a request of the connection test.
fn probes_need_attention(net: &Net, record: &ConnectionRecord) -> bool {
    PROBED.iter().any(|need| {
        let scopes = scopes_for(*need, access(record));
        net.driver.needs_attention(&record.id, scopes).is_some()
    })
}

/// Runs the connection test of `record` (CON-002), whose source is in the driver under its ID.
pub(crate) async fn run_test(
    net: &Net,
    record: &ConnectionRecord,
    renew: Renew,
) -> Result<TestReport, Error> {
    if record.method == Method::Emulator {
        return crate::connections::emulators::test(net, record).await;
    }
    let network = network(net)?;
    let project = ProjectId::parse(&record.project_id)?;
    let kind = view::client_kind(record.method)
        .ok_or_else(|| Error::new(Category::InvalidInput, WRONG_KIND))?;
    let quota = Quota::of(record);
    let scopes = PROBED.map(|need| scopes_for(need, access(record)));
    if renew != Renew::WhenNeeded {
        for scopes in scopes {
            // A failure here is the probe's to report.
            let _ = net.driver.renewal_requested(&record.id, scopes);
        }
    }
    if renew == Renew::First {
        for scopes in scopes {
            net.driver.renewal_ended(&record.id, scopes).await;
        }
    }
    let joined = Joined {
        driver: (*net.driver).clone(),
        http: network.http,
        connection: record.id.clone(),
        access: access(record),
        quota: quota.clone(),
        gate: net.gates.of(&record.id, record.request_concurrency),
        uses: Some(crate::connections::uses::UseNote::of(net)),
        // The test reads the project's number and lists the instances by it in one run.
        scope: crate::connections::resources::scope_of(record).learning_number(),
    };
    let test = test_connection(&joined, &project, kind).await;
    let quota_project = match &quota {
        Quota::Project(project) => project.as_str(),
        Quota::NotChosen | Quota::NoneChosen => record.project_id.as_str(),
    };
    Ok(view::report(
        &test,
        &ReportFor {
            project: &record.project_id,
            quota_project,
            principal: record.principal.as_deref(),
            google_sign_in: record.method == Method::GoogleSignIn,
        },
    ))
}

/// Whether the connection can send a request now.
pub(crate) const fn usable(holding: Holding) -> bool {
    matches!(
        holding,
        Holding::Source { .. } | Holding::Pasted { token: Some(_) } | Holding::Emulator
    )
}

// ----- connections.list ------------------------------------------------------------------------

/// `connections.list` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {}

/// What `connections.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListOutput {
    /// Every saved connection, in the user's order (CON-061): by position, then by name.
    pub connections: Vec<ConnectionView>,
    /// How many saved connections cannot be read (LOC-015).
    pub unreadable: u64,
    /// The running emulators discovery found in this run, each marked with the saved
    /// connections that reach it (CON-030, CON-123); kept in memory only.
    pub found_emulators: Vec<crate::connections::emulators::FoundView>,
}

/// `connections.list`: the saved connections, with their state (UX-360). It sends no request.
#[derive(Clone, Copy, Debug, Default)]
pub struct List;

impl Command for List {
    type Params = ListParams;
    type Output = ListOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.list"),
        title: key!("List connections"),
        summary: key!("Lists the saved connections in the user's order, with their state."),
        effect: Effect::Local,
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
        _params: ListParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            let (_, _, book) = slot.connections()?;
            let mut connections: Vec<ConnectionView> = book
                .entries
                .values()
                .map(|held| shown(&context, held))
                .collect();
            connections
                .sort_by(|a, b| (a.position, &a.name, &a.id).cmp(&(b.position, &b.name, &b.id)));
            let found_emulators = context.local().net().emulators.found_views(Some(book));
            Ok(ListOutput {
                connections,
                unreadable: book.unreadable,
                found_emulators,
            })
        })
    }
}
