//! `connections.resources.add`, `connections.resources.remove` (CON-042, CON-104) and
//! `connections.read_only_marks.set` (SEC-110): the resources a connection gains by hand and the
//! read-only marks of its resources.
//!
//! All three are `local` and interactive-only, because they change a resource set or a read-only
//! mark (ARC-039). Each change is written to the store before the engine shows it, the safety
//! policy reads the new marks at once, and the change is told through
//! [`Changes::connections`](crate::Changes).
//!
//! What each confirms (SEC-124): adding an instance, with its host, or a bucket, with its name,
//! after saying it may belong to another project (CON-042); removing a resource that carries a
//! read-only mark, and removing a mark, with the resource's name: the database ID, the instance's
//! name or the bucket's name (SEC-110). Nothing else asks.

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::records::{
    ConnectionRecord, RecordId, Resource, ResourceKind, ResourceMark, ResourceSetEntry,
    ResourceSetKind,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::commands::connections::{as_shown, meant, open, saved, shown};
use crate::connections::Held;
use crate::connections::resources::{
    ALREADY_ADDED, NOT_ADDED, check_bucket, check_database, check_name, instance_host,
    instance_name,
};
use crate::connections::texts::{is_resource_name, resource_shown};
use crate::connections::view::{ConnectionView, ResourceKindName, parse_id};
use crate::firestore::writes::check_place;
use crate::local::{Held as Guard, Slot};
use crate::safety::resource_kind_text;
use crate::spec::{CommandMeta, StoreNeed};

/// What a resource command returns: the connection as it is now, and whether the command changed
/// anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ResourceOutput {
    /// The connection now, with its resources, marks and resource set.
    pub connection: ConnectionView,
    /// Whether the command changed the connection: false for a mark set as it already was.
    pub changed: bool,
}

/// The saved record of the connection `id`, for a judgement before the body.
async fn record_of(context: &Context, id: &RecordId) -> Result<ConnectionRecord, Error> {
    let mut slot = open(context).await?;
    Ok(meant(context, &mut slot, id)?.record)
}

/// The connection `id` for a change of what protects its resources. A mark is named by its database
/// alone, and another project can have one of the same name: the interface says which project it
/// asked about, and is refused when it does not (SEC-110, LOC-041).
fn protected(context: &Context, slot: &mut Slot, id: &RecordId) -> Result<Held, Error> {
    let held = saved(slot, id)?;
    check_place(context, &held.record)?;
    as_shown(context, &held.record)?;
    Ok(held)
}

/// Saves `record`, which was made from `held` under the hold `slot`, gives the safety policy its
/// marks, and tells the interface. One hold reads, judges and writes, so that no change another
/// command makes is written over (SEC-131).
async fn keep(
    context: &Context,
    mut slot: Guard<Slot>,
    held: Held,
    record: ConnectionRecord,
) -> Result<ConnectionView, Error> {
    let id = record.id.clone();
    let (store, keeper, book) = slot.connections()?;
    keeper
        .save_connections(store, vec![(id.clone(), record.clone())])
        .await?;
    // The safety policy reads the new marks from now on (SEC-110).
    context.local().net().mark(&record);
    let now = Held { record, ..held };
    let view = shown(context, &now);
    book.entries.insert(id.clone(), now);
    drop(slot);
    context.local().changed(|changes| {
        changes.connections.changed.insert(id.as_str().to_owned());
    });
    Ok(view)
}

/// The resource-set entries of `record` that are the resource `kind` and `name`: a bucket by its
/// name, an instance by its host's first label, which is its name.
fn is_entry_of(entry: &ResourceSetEntry, kind: ResourceKind, name: &str) -> bool {
    match (entry.kind, kind) {
        (ResourceSetKind::Bucket, ResourceKind::Bucket) => entry.name == name,
        (ResourceSetKind::DatabaseInstance, ResourceKind::DatabaseInstance) => {
            instance_name(&entry.name) == name
        }
        _ => false,
    }
}

/// The confirmation of a resource's name (SEC-110).
fn by_name(kind: ResourceKind, name: &str) -> Confirmation {
    Confirmation {
        text: ConfirmText::Typed {
            kind: text!("resource_name"),
            text: name.to_owned(),
        },
        facts: vec![(text!("resource_kind"), resource_kind_text(kind).into())],
    }
}

/// The confirmation that removing the read-only mark of `resource` from `record` needs, when it
/// has one (SEC-110, SEC-131).
fn mark_goes(record: &ConnectionRecord, resource: &Resource) -> Option<Confirmation> {
    record
        .read_only_resources
        .contains(resource)
        .then(|| by_name(resource.kind, &resource_shown(&resource.name)))
}

/// The resource of `kind` that `name` names when its read-only mark is taken away: the one marked by
/// that name; or one whose name an earlier version took and none can have today, by the form it is
/// shown in. A mark is never set by this: a resource can have the shown form for its name.
fn marked(record: &ConnectionRecord, kind: ResourceKind, name: &str) -> Resource {
    let named = Resource {
        kind,
        name: name.to_owned(),
    };
    let marks = &record.read_only_resources;
    if marks.contains(&named) {
        return named;
    }
    let is_it = |held: &&Resource| {
        held.kind == kind && !is_resource_name(&held.name) && resource_shown(&held.name) == name
    };
    marks.iter().find(is_it).cloned().unwrap_or(named)
}

// ----- connections.resources.add ---------------------------------------------------------------

/// `connections.resources.add`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddResourceParams {
    /// The connection.
    pub connection: String,
    /// What is added.
    pub kind: ResourceKindName,
    /// For a database, its ID (KC-522); for an instance, its `https` address, such as
    /// `https://<name>.<region>.firebasedatabase.app`; for a bucket, its name.
    pub name: String,
}

/// What an addition is, once read.
enum Addition {
    Database(String),
    Instance { host: String },
    Bucket(String),
}

impl Addition {
    fn read(record: &ConnectionRecord, params: &AddResourceParams) -> Result<Self, Error> {
        match params.kind {
            ResourceKindName::FirestoreDatabase => {
                check_database(record, &params.name)?;
                Ok(Self::Database(params.name.clone()))
            }
            ResourceKindName::DatabaseInstance => Ok(Self::Instance {
                host: instance_host(&params.name)?,
            }),
            ResourceKindName::Bucket => {
                check_bucket(&params.name)?;
                Ok(Self::Bucket(params.name.clone()))
            }
        }
    }

    /// The resource as `addedResources` holds it.
    fn resource(&self) -> Resource {
        match self {
            Self::Database(id) => Resource {
                kind: ResourceKind::FirestoreDatabase,
                name: id.clone(),
            },
            Self::Instance { host } => Resource {
                kind: ResourceKind::DatabaseInstance,
                name: instance_name(host).to_owned(),
            },
            Self::Bucket(name) => Resource {
                kind: ResourceKind::Bucket,
                name: name.clone(),
            },
        }
    }

    /// The resource-set entry, for an instance or a bucket.
    fn entry(&self) -> Option<(ResourceSetKind, &str)> {
        match self {
            Self::Database(_) => None,
            Self::Instance { host } => Some((ResourceSetKind::DatabaseInstance, host)),
            Self::Bucket(name) => Some((ResourceSetKind::Bucket, name)),
        }
    }

    /// Whether `record` holds it already as added and, for an instance or a bucket, confirmed.
    fn already_in(&self, record: &ConnectionRecord) -> bool {
        let added = record.added_resources.contains(&self.resource());
        let confirmed = self.entry().is_none_or(|(kind, name)| {
            record.resource_set.iter().any(|entry| {
                entry.kind == kind && entry.name == name && entry.mark == ResourceMark::Confirmed
            })
        });
        added && confirmed
    }

    /// The confirmation an instance or a bucket needs (CON-042, SEC-027).
    fn confirmation(&self) -> Option<Confirmation> {
        let text = match self {
            Self::Database(_) => return None,
            Self::Instance { host } => ConfirmText::Typed {
                kind: text!("instance_host"),
                text: host.clone(),
            },
            Self::Bucket(name) => ConfirmText::Typed {
                kind: text!("bucket_name"),
                text: name.clone(),
            },
        };
        Some(Confirmation {
            text,
            facts: vec![
                (
                    text!("resource_kind"),
                    resource_kind_text(self.resource().kind).into(),
                ),
                // What the statement says (CON-042): it may belong to another project.
                (text!("may_belong_to_another_project"), true.into()),
            ],
        })
    }

    /// `record` with the resource added by hand and, for an instance or a bucket, in the resource
    /// set marked as confirmed by the user. An entry that was there already, found by discovery
    /// or from a file, takes that mark: the user confirmed it by name (LOC-070, SEC-065).
    fn apply(&self, mut record: ConnectionRecord) -> ConnectionRecord {
        let resource = self.resource();
        if !record.added_resources.contains(&resource) {
            record.added_resources.push(resource);
        }
        if let Some((kind, name)) = self.entry() {
            record
                .resource_set
                .retain(|entry| !(entry.kind == kind && entry.name == name));
            record.resource_set.push(ResourceSetEntry {
                kind,
                name: name.to_owned(),
                mark: ResourceMark::Confirmed,
            });
        }
        record
    }
}

/// `connections.resources.add` (CON-042, CON-104): adds a Firestore database, a Realtime Database
/// instance or a bucket by hand. An instance or a bucket also joins the resource set, marked as
/// added and confirmed by the user, after a confirmation that names its host or name and says it
/// may belong to another project (SEC-027). Adding what was already added is refused.
#[derive(Clone, Copy, Debug, Default)]
pub struct AddResource;

impl Command for AddResource {
    type Params = AddResourceParams;
    type Output = ResourceOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.resources.add"),
        title: key!("Add a resource by hand"),
        summary: key!(
            "Adds a database, an instance or a bucket to a connection by hand; an instance or a bucket after a confirmation."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        // An instance or a bucket asks for a confirmation; a database does not.
        confirm: Confirm::None,
        // It changes a resource set (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &AddResourceParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a AddResourceParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let record = record_of(context, &id).await?;
            let addition = Addition::read(&record, params)?;
            if addition.already_in(&record) {
                return Err(Error::new(Category::Conflict, ALREADY_ADDED));
            }
            Ok(addition.confirmation())
        })
    }

    fn run<'a>(
        &'a self,
        params: AddResourceParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ResourceOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            let held = meant(&context, &mut slot, &id)?;
            let record = held.record.clone();
            let addition = Addition::read(&record, &params)?;
            if addition.already_in(&record) {
                return Err(Error::new(Category::Conflict, ALREADY_ADDED));
            }
            context.still_confirmed(addition.confirmation().into_iter().collect(), &[])?;
            let connection = keep(&context, slot, held, addition.apply(record)).await?;
            Ok(ResourceOutput {
                connection,
                changed: true,
            })
        })
    }
}

// ----- connections.resources.remove ------------------------------------------------------------

/// `connections.resources.remove`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveResourceParams {
    /// The connection.
    pub connection: String,
    /// What is removed.
    pub kind: ResourceKindName,
    /// The database ID, the instance's name (never a host) or the bucket's name.
    pub name: String,
}

/// `connections.resources.remove` (CON-042, CON-104): removes a resource added by hand, from the
/// resource set (every entry of it, an instance at any of its hosts) and from the read-only marks
/// as well, after a confirmation with its name when it carries a mark (SEC-110).
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoveResource;

impl Command for RemoveResource {
    type Params = RemoveResourceParams;
    type Output = ResourceOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.resources.remove"),
        title: key!("Remove a resource added by hand"),
        summary: key!(
            "Removes a resource added by hand, with its read-only mark after a confirmation."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        // A resource with a read-only mark asks for a confirmation; any other does not.
        confirm: Confirm::None,
        // It changes a resource set and may remove a read-only mark (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &RemoveResourceParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a RemoveResourceParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(context).await?;
            let record = protected(context, &mut slot, &id)?.record;
            drop(slot);
            let resource = Resource {
                kind: params.kind.into(),
                name: params.name.clone(),
            };
            Ok(mark_goes(&record, &resource))
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveResourceParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ResourceOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            let held = protected(&context, &mut slot, &id)?;
            let mut record = held.record.clone();
            let kind: ResourceKind = params.kind.into();
            check_name(&record, kind, &params.name)?;
            let resource = Resource {
                kind,
                name: params.name.clone(),
            };
            if !record.added_resources.contains(&resource) {
                return Err(Error::new(Category::NotFound, NOT_ADDED)
                    .with_fact(text!("resource_kind"), resource_kind_text(kind)));
            }
            context.still_confirmed(mark_goes(&record, &resource).into_iter().collect(), &[])?;
            record.added_resources.retain(|added| *added != resource);
            record
                .resource_set
                .retain(|entry| !is_entry_of(entry, kind, &params.name));
            record
                .read_only_resources
                .retain(|marked| *marked != resource);
            let connection = keep(&context, slot, held, record).await?;
            Ok(ResourceOutput {
                connection,
                changed: true,
            })
        })
    }
}

// ----- connections.read_only_marks.set ---------------------------------------------------------

/// `connections.read_only_marks.set`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetReadOnlyMarkParams {
    /// The connection.
    pub connection: String,
    /// The kind of the resource.
    pub kind: ResourceKindName,
    /// The database ID, the instance's name (never a host) or the bucket's name.
    pub name: String,
    /// True to mark the resource read-only, false to remove its mark.
    pub read_only: bool,
}

/// `connections.read_only_marks.set` (SEC-110): sets or removes the read-only mark of one
/// resource of a connection, by its kind and name; an instance by its name, so that the mark
/// holds at every host that reaches it. A resource needs not have been added by hand: a database
/// found by discovery is marked by its ID. Removing a mark needs a confirmation with the
/// resource's name; setting a mark that is there, or removing one that is not, changes nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct SetReadOnlyMark;

impl Command for SetReadOnlyMark {
    type Params = SetReadOnlyMarkParams;
    type Output = ResourceOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.read_only_marks.set"),
        title: key!("Set a resource's read-only mark"),
        summary: key!(
            "Marks one resource of a connection read-only, or removes its mark after a confirmation."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        // Removing a mark asks for a confirmation; setting one does not.
        confirm: Confirm::None,
        // It changes a read-only mark (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &SetReadOnlyMarkParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a SetReadOnlyMarkParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            if params.read_only {
                return Ok(None);
            }
            let id = parse_id(&params.connection)?;
            let mut slot = open(context).await?;
            let record = protected(context, &mut slot, &id)?.record;
            drop(slot);
            let resource = marked(&record, params.kind.into(), &params.name);
            Ok(mark_goes(&record, &resource))
        })
    }

    fn run<'a>(
        &'a self,
        params: SetReadOnlyMarkParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ResourceOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            let held = protected(&context, &mut slot, &id)?;
            let mut record = held.record.clone();
            let kind: ResourceKind = params.kind.into();
            let resource = if params.read_only {
                Resource {
                    kind,
                    name: params.name.clone(),
                }
            } else {
                marked(&record, kind, &params.name)
            };
            let is_marked = record.read_only_resources.contains(&resource);
            if !is_marked {
                check_name(&record, kind, &params.name)?;
            }
            if is_marked == params.read_only {
                return Ok(ResourceOutput {
                    connection: shown(&context, &held),
                    changed: false,
                });
            }
            if params.read_only {
                record.read_only_resources.push(resource);
                record.read_only_resources.sort();
            } else {
                context
                    .still_confirmed(mark_goes(&record, &resource).into_iter().collect(), &[])?;
                record.read_only_resources.retain(|mark| *mark != resource);
            }
            let connection = keep(&context, slot, held, record).await?;
            Ok(ResourceOutput {
                connection,
                changed: true,
            })
        })
    }
}
