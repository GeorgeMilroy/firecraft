//! `data.summary`, `data.clear` and `data.erase_all` (LOC-002, LOC-042, LOC-046, SEC-092).

use std::sync::Arc;

use firecraft_i18n::key;
use firecraft_model::{
    Confirm, Effect, Error, Level, Record, RunsAs, Scope, StaticText, Undo, error_code, text,
};
use firecraft_ports::{BoxFuture, KeyRange, KvStore, WriteBatch};
use firecraft_store::layout::RECORDS;
use firecraft_store::records::{Connections, CredentialRecord, Credentials};
use firecraft_store::{
    CONNECTIONS, CREDENTIALS, FamilySpec, FamilyStatus, Refusal, SETTINGS, Stopped, Store,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::local::StoreState;
use crate::settings::SettingsFamily;
use crate::spec::{CommandMeta, StoreNeed};

/// The page of the Google Account where the user removes FireCraft's access by hand (KC-387):
/// clearing the credentials, or erasing everything, deletes Google sign-ins without revoking
/// them (LOC-002, SEC-092).
pub const GOOGLE_PERMISSIONS_PAGE: StaticText = text!("https://myaccount.google.com/permissions");

/// How many entries one batch of a clearing or an erasure deletes.
const PAGE: usize = 256;

/// A record family of M1, as the data commands name it (spec 004, section 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DataFamily {
    /// `settings`.
    Settings,
    /// `connections`.
    Connections,
    /// `credentials`.
    Credentials,
}

impl DataFamily {
    /// The families this build writes, in the order of the table of spec 004 (LOC-001).
    pub const ALL: [Self; 3] = [Self::Settings, Self::Connections, Self::Credentials];

    /// The family's declaration.
    #[must_use]
    pub const fn spec(self) -> FamilySpec {
        match self {
            Self::Settings => SETTINGS,
            Self::Connections => CONNECTIONS,
            Self::Credentials => CREDENTIALS,
        }
    }

    /// The family's identifier, which is also the text that confirms clearing it (SEC-124).
    #[must_use]
    pub const fn id(self) -> StaticText {
        match self {
            Self::Settings => text!("settings"),
            Self::Connections => text!("connections"),
            Self::Credentials => text!("credentials"),
        }
    }

    /// How long its records are kept (spec 004, section 2).
    #[must_use]
    pub const fn retention(self) -> &'static str {
        match self {
            Self::Settings => "until_changed",
            Self::Connections => "until_removed",
            Self::Credentials => "until_signed_out_or_unused",
        }
    }
}

/// How many Google sign-ins the store holds, or `None` when the credentials cannot all be read.
/// The records are read as the store's own type, so that what counts as a Google sign-in is
/// decided in one place; each is dropped, and its secrets erased, as soon as it is counted.
async fn google_sign_ins(store: Option<&Store>) -> Option<u64> {
    let listing = store?.list::<Credentials>().await.ok()?;
    let found = listing
        .records
        .iter()
        .filter(|listed| matches!(listed.record, CredentialRecord::GoogleSignIn(_)))
        .count();
    // A credential that cannot be read may be a Google sign-in.
    if listing.unreadable.is_empty() {
        u64::try_from(found).ok()
    } else {
        None
    }
}

/// The facts of a statement that deletes the credentials: how many Google sign-ins go without
/// being revoked at Google, and the page where the user removes the access, whenever there may
/// be one (LOC-002, SEC-092).
fn sign_in_facts(count: Option<u64>) -> Vec<(StaticText, firecraft_model::FactValue)> {
    let mut facts = Vec::new();
    match count {
        Some(count) => facts.push((text!("google_sign_ins"), count.into())),
        None => facts.push((text!("google_sign_ins_unknown"), true.into())),
    }
    if count != Some(0) {
        facts.push((text!("revoked_at_google"), false.into()));
        facts.push((text!("revoke_at"), GOOGLE_PERMISSIONS_PAGE.into()));
    }
    facts
}

/// Every key of `range`, page by page.
async fn keys_in(kv: &dyn KvStore, range: &KeyRange) -> Result<Vec<Vec<u8>>, Error> {
    let mut keys = Vec::new();
    let mut after: Option<Vec<u8>> = None;
    loop {
        let mut page_range = range.clone();
        if let Some(after) = after.take() {
            page_range.start = std::ops::Bound::Excluded(after);
        }
        let page = kv.scan(RECORDS, page_range, PAGE).await?;
        let Some((last, _)) = page.last() else {
            return Ok(keys);
        };
        after = Some(last.clone());
        keys.extend(page.into_iter().map(|(key, _)| key));
    }
}

// ----- data.summary --------------------------------------------------------------------------

/// `data.summary` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SummaryParams {}

/// One record family in the summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FamilySummary {
    /// The family's identifier.
    pub family: DataFamily,
    /// How many records its live generation holds.
    pub records: u64,
    /// The total size of its stored keys and values as written, in bytes. The engines cannot
    /// report a size on disk per family (LOC-002).
    pub bytes: u64,
    /// How many of its records cannot be read and are set aside (LOC-015).
    pub unreadable: u64,
    /// `empty`, `ready`, `interrupted`, `needs_migration` or `refused`.
    pub status: &'static str,
    /// Why it is refused, when it is (LOC-023).
    pub refusal: Option<&'static str>,
    /// Why its migration stopped, while it has not finished: the family is not used until then
    /// (LOC-021).
    pub stopped: Option<MigrationStopped>,
    /// How long its records are kept.
    pub retention: &'static str,
}

/// Why the migration of a family stopped (LOC-021): the code and category of the error that
/// stopped it, and the family it waits for when it waits for another. Nothing of a record is in
/// it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MigrationStopped {
    /// The error's stable code, such as `store.family.migration_stopped` for a record that
    /// cannot be read and must be deleted, or `store.key.unavailable` for a keychain that does
    /// not answer.
    pub code: &'static str,
    /// The error's category.
    pub category: &'static str,
    /// The family whose migration must finish, or whose unreadable records must be deleted,
    /// first.
    pub waits_for: Option<DataFamily>,
}

impl MigrationStopped {
    fn of(stopped: Stopped) -> Self {
        Self {
            code: stopped.code.as_str(),
            category: stopped.category.as_str(),
            waits_for: stopped.waits_for.and_then(|id| {
                DataFamily::ALL
                    .into_iter()
                    .find(|family| family.spec().id() == id)
            }),
        }
    }
}

/// What `data.summary` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SummaryOutput {
    /// `ready`, or `read_only` when every change is refused.
    pub store: &'static str,
    /// The families this build writes (LOC-001).
    pub families: Vec<FamilySummary>,
}

/// The `data.summary` command (LOC-002).
#[derive(Clone, Copy, Debug, Default)]
pub struct Summary;

fn status(status: FamilyStatus) -> (&'static str, Option<&'static str>) {
    match status {
        FamilyStatus::Empty => ("empty", None),
        FamilyStatus::Ready {
            interrupted: false, ..
        } => ("ready", None),
        FamilyStatus::Ready {
            interrupted: true, ..
        } => ("interrupted", None),
        FamilyStatus::NeedsMigration { .. } => ("needs_migration", None),
        FamilyStatus::Refused(refusal) => ("refused", Some(refusal_name(refusal))),
    }
}

const fn refusal_name(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::UnknownFamily => "unknown_family",
        Refusal::NewerSchema { .. } => "newer_schema",
        Refusal::UnknownEnvelope => "unknown_envelope",
        Refusal::UnreadablePointer => "unreadable_pointer",
        Refusal::InconsistentPointer => "inconsistent_pointer",
        Refusal::MissingPointer => "missing_pointer",
    }
}

async fn unreadable(store: &Store, family: DataFamily) -> u64 {
    let found = match family {
        DataFamily::Settings => store.unreadable::<SettingsFamily>().await,
        DataFamily::Connections => store.unreadable::<Connections>().await,
        DataFamily::Credentials => store.unreadable::<Credentials>().await,
    };
    found.map_or(0, |records| {
        u64::try_from(records.len()).unwrap_or(u64::MAX)
    })
}

impl Command for Summary {
    type Params = SummaryParams;
    type Output = SummaryOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("data.summary"),
        title: key!("Show saved data"),
        summary: key!(
            "Lists each kind of saved data with how many records it holds, their size and how \
             long they are kept."
        ),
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
        _params: SummaryParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SummaryOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let kv = slot.kv()?;
            let read_only = matches!(slot.state, StoreState::ReadOnly { .. });
            let store = slot.store()?;
            let mut families = Vec::new();
            for family in DataFamily::ALL {
                let id = family.spec().id();
                // The session's store has no credentials family (SEC-076): it lists the
                // families it can write (LOC-001).
                if !store.knows(id) {
                    continue;
                }
                let (status_name, refusal) = status(store.status(id));
                let all = keys_in(&*kv, &KeyRange::prefix(format!("{id}/").as_bytes())).await?;
                let mut bytes = 0_u64;
                for key in &all {
                    let value = kv.get(RECORDS, key).await?.map_or(0, |value| value.len());
                    let size = u64::try_from(key.len().saturating_add(value)).unwrap_or(u64::MAX);
                    bytes = bytes.saturating_add(size);
                }
                let records = match store.current(id) {
                    Some(current) => {
                        let prefix =
                            firecraft_store::layout::generation_prefix(id, current.generation);
                        let live = all.iter().filter(|key| key.starts_with(prefix.as_bytes()));
                        u64::try_from(live.count()).unwrap_or(u64::MAX)
                    }
                    None => 0,
                };
                families.push(FamilySummary {
                    family,
                    records,
                    bytes,
                    unreadable: unreadable(store, family).await,
                    status: status_name,
                    refusal,
                    stopped: store.stopped(id).map(MigrationStopped::of),
                    retention: family.retention(),
                });
            }
            Ok(SummaryOutput {
                store: if read_only { "read_only" } else { "ready" },
                families,
            })
        })
    }
}

// ----- data.clear ----------------------------------------------------------------------------

/// `data.clear`: `{"family": "settings"}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClearParams {
    /// The family to clear. Its identifier is also the confirmation (SEC-124).
    pub family: DataFamily,
}

/// What `data.clear` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ClearOutput {
    /// The family cleared.
    pub family: DataFamily,
    /// How many stored entries were deleted, records that could not be read included.
    pub removed: u64,
}

/// The `data.clear` command (LOC-042): deletes every record of one family, and leaves the
/// others as they are.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clear;

impl Command for Clear {
    type Params = ClearParams;
    type Output = ClearOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("data.clear"),
        title: key!("Clear saved data"),
        summary: key!("Deletes every record of one kind of saved data."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::Required,
        // A local command that requires a confirmation (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a ClearParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let facts = if params.family == DataFamily::Credentials {
                let mut slot = context.hold(StoreNeed::Open).await?;
                sign_in_facts(google_sign_ins(slot.store().ok().map(|store| &*store)).await)
            } else {
                Vec::new()
            };
            Ok(Some(Confirmation {
                text: ConfirmText::Fixed(params.family.id()),
                facts,
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: ClearParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ClearOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            // The store's own clearing: one batch, fenced as every write of the store is, so
            // that a tab that lost the store deletes nothing (LOC-030, ARC-045); every record of
            // every generation goes, set-aside records included, and the family's pointer
            // records stay, so that the counts of its keys go on from where they were (LOC-012);
            // a family the store refuses is left untouched (LOC-023).
            let removed = match params.family {
                DataFamily::Settings => store.clear::<SettingsFamily>().await?,
                DataFamily::Connections => store.clear::<Connections>().await?,
                DataFamily::Credentials => store.clear::<Credentials>().await?,
            };
            // The connections are read again from what is left, so that a cleared connection
            // keeps no token and no mark of the safety policy.
            if params.family != DataFamily::Settings {
                context.local().forget_connections(&mut slot);
            }
            drop(slot);
            context
                .local()
                .changed(|changes| _ = changes.cleared.insert(params.family.id().as_str()));
            if params.family == DataFamily::Settings {
                context.local().changed(|changes| changes.settings = true);
            }
            Ok(ClearOutput {
                family: params.family,
                removed,
            })
        })
    }
}

// ----- data.erase_all ------------------------------------------------------------------------

/// `data.erase_all` takes no parameters: `{}`. The confirmation is the word `erase` (SEC-124).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EraseParams {}

/// What `data.erase_all` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EraseOutput {
    /// How many stored entries were deleted.
    pub removed: u64,
}

/// The `data.erase_all` command (SEC-092): removes the device's keys first, then every stored
/// entry, then the store itself (on desktop its database file), then the pre-migration copy,
/// then the logs with the crash notes among them. An erasure that stops on the way leaves a
/// store that nothing can read; the next start reports it (LOC-016), and this command finishes
/// it. It runs also while the saved data cannot be read. The instance lock stays held: removing
/// it could let a second instance open the store as well.
#[derive(Clone, Copy, Debug, Default)]
pub struct EraseAll;

impl Command for EraseAll {
    type Params = EraseParams;
    type Output = EraseOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("data.erase_all"),
        title: key!("Erase all data"),
        summary: key!(
            "Removes everything FireCraft saved on this device, and the key that protects it."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::Required,
        interactive_only: true,
        store: StoreNeed::Ports,
    };

    fn confirmation<'a>(
        &'a self,
        _params: &'a EraseParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            // The credentials are counted only when the store is already open: an erasure never
            // opens the store, which could create one only to remove it.
            let mut slot = context.hold(StoreNeed::None).await?;
            let count = google_sign_ins(slot.store().ok().map(|store| &*store)).await;
            Ok(Some(Confirmation {
                text: ConfirmText::Fixed(text!("erase")),
                facts: sign_in_facts(count),
            }))
        })
    }

    fn run<'a>(
        &'a self,
        _params: EraseParams,
        context: Context,
    ) -> BoxFuture<'a, Result<EraseOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Ports).await?;
            let keys = slot.keys()?;
            let kv = slot.kv()?;
            // Whatever happens next, the store as it was opened is no longer what is stored.
            context.local().close(&mut slot);
            let result = erase(&*keys, &kv).await;
            let result = match result {
                Ok(removed) => {
                    // The store is gone from the device, or its removal was tried: whatever is
                    // opened next is a new one.
                    let destroyed = kv.destroy().await;
                    slot.forget_adapters();
                    drop(kv);
                    let logs = context.ports().logger.erase().await;
                    finished(removed, destroyed, logs)
                }
                Err(error) => Err(error),
            };
            if result.is_ok() {
                context
                    .ports()
                    .logger
                    .log(Record::new(Level::Info, text!("all data erased")));
            }
            drop(slot);
            context.local().changed(|changes| {
                changes.erased = result.is_ok();
                changes.settings = true;
            });
            result.map(|removed| EraseOutput { removed })
        })
    }
}

/// The store's files could not be removed after its keys and records were (SEC-092): nothing
/// readable is left, and the next erasure removes them.
pub const STORE_NOT_REMOVED: firecraft_model::ErrorCode =
    error_code!("data.erase.store_not_removed");

/// The log files, with the crash notes among them, could not all be removed (SEC-092).
pub const LOGS_NOT_REMOVED: firecraft_model::ErrorCode = error_code!("data.erase.logs_not_removed");

/// The result of the erasure, from the removal of the store and of the logs: the first failure,
/// each with its own error.
fn finished(
    removed: u64,
    destroyed: Result<(), Error>,
    logs: Result<(), Error>,
) -> Result<u64, Error> {
    destroyed.map_err(|error| Error::new(error.category(), STORE_NOT_REMOVED))?;
    logs.map_err(|error| Error::new(error.category(), LOGS_NOT_REMOVED))?;
    Ok(removed)
}

/// The first steps of SEC-092, in its order: the keys, then every stored entry. The store's
/// files, the copy and the logs follow in the command.
async fn erase(
    keys: &dyn firecraft_ports::KeyProtector,
    kv: &Arc<dyn KvStore>,
) -> Result<u64, Error> {
    keys.erase().await?;
    let mut removed = 0_u64;
    loop {
        let page = kv.scan(RECORDS, KeyRange::all(), PAGE).await?;
        if page.is_empty() {
            break;
        }
        removed = removed.saturating_add(u64::try_from(page.len()).unwrap_or(u64::MAX));
        let batch = page.into_iter().fold(WriteBatch::new(), |batch, (key, _)| {
            batch.delete(RECORDS, key)
        });
        kv.write(batch).await?;
    }
    Ok(removed)
}
