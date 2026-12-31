//! `data.summary`, `data.clear` and `data.erase_all` (LOC-002, LOC-042, LOC-046, SEC-092).
//!
//! From M2 the summary lists the families of M2 too, what the last retention pass removed
//! (LOC-033), and the copy kept before a migration with why it is kept (LOC-073); `data.clear`
//! clears each family of M2, and deletes that copy as a target of its own, `premigration_copy`,
//! since no row names a command of its own for it.

use std::sync::Arc;

use firecraft_i18n::key;
use firecraft_model::{
    Confirm, Effect, Error, Level, Record, RunsAs, Scope, StaticText, Undo, error_code, text,
};
use firecraft_ports::{BoxFuture, KeyRange, KvStore, WriteBatch};
use firecraft_store::activity::{self, Activity, UndoSnapshots};
use firecraft_store::layout::RECORDS;
use firecraft_store::queries::{KnownNames, QueryHistory, SavedQueries};
use firecraft_store::records::{Connections, CredentialRecord, Credentials};
use firecraft_store::usage::UsageHistory;
use firecraft_store::workspace::{SavedViews, Session};
use firecraft_store::{
    ACTIVITY, CONNECTIONS, CREDENTIALS, FamilySpec, FamilyStatus, KNOWN_NAMES, QUERY_HISTORY,
    Refusal, SAVED_QUERIES, SAVED_VIEWS, SETTINGS, Stopped, Store, UNDO_SNAPSHOTS, USAGE_HISTORY,
    WORKSPACE_SESSION,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::saved_queries::still_as_shown;
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::local::Slot;
use crate::local::StoreState;
use crate::local::retention::{self, RetentionReport};
use crate::settings::{Settings, SettingsFamily};
use crate::spec::{CommandMeta, StoreNeed};

/// The page of the Google Account where the user removes FireCraft's access by hand (KC-387):
/// clearing the credentials, or erasing everything, deletes Google sign-ins without revoking
/// them (LOC-002, SEC-092).
pub const GOOGLE_PERMISSIONS_PAGE: StaticText = text!("https://myaccount.google.com/permissions");

/// How many entries one batch of a clearing or an erasure deletes.
const PAGE: usize = 256;

/// A record family, as the data commands name it (spec 004, section 2), and the copy kept
/// before a migration, which `data.clear` deletes as it clears a family (LOC-073).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DataFamily {
    /// `settings`.
    Settings,
    /// `connections`.
    Connections,
    /// `credentials`.
    Credentials,
    /// `workspace_session`.
    WorkspaceSession,
    /// `saved_queries`.
    SavedQueries,
    /// `query_history`.
    QueryHistory,
    /// `known_names`.
    KnownNames,
    /// `activity`: clearing it clears `undo_snapshots` too (JOB-123).
    Activity,
    /// `undo_snapshots`: clearing it marks the entries that named them (JOB-139).
    UndoSnapshots,
    /// `usage_history`.
    UsageHistory,
    /// `saved_views`.
    SavedViews,
    /// The copy kept before a migration (LOC-022): not a family, and never in
    /// [`DataFamily::ALL`]; clearing it deletes the copy (LOC-073).
    PremigrationCopy,
}

impl DataFamily {
    /// The families this build writes, in the order of the tables of spec 004 (LOC-001).
    pub const ALL: [Self; 11] = [
        Self::Settings,
        Self::Connections,
        Self::Credentials,
        Self::WorkspaceSession,
        Self::SavedQueries,
        Self::QueryHistory,
        Self::KnownNames,
        Self::Activity,
        Self::UndoSnapshots,
        Self::UsageHistory,
        Self::SavedViews,
    ];

    /// The family's declaration; the copy, which is no family, has none.
    #[must_use]
    pub const fn declared(self) -> Option<FamilySpec> {
        Some(match self {
            Self::Settings => SETTINGS,
            Self::Connections => CONNECTIONS,
            Self::Credentials => CREDENTIALS,
            Self::WorkspaceSession => WORKSPACE_SESSION,
            Self::SavedQueries => SAVED_QUERIES,
            Self::QueryHistory => QUERY_HISTORY,
            Self::KnownNames => KNOWN_NAMES,
            Self::Activity => ACTIVITY,
            Self::UndoSnapshots => UNDO_SNAPSHOTS,
            Self::UsageHistory => USAGE_HISTORY,
            Self::SavedViews => SAVED_VIEWS,
            Self::PremigrationCopy => return None,
        })
    }

    /// The family's declaration. The copy kept before a migration, which is no family, gives
    /// that of `settings`; use [`DataFamily::declared`] where it can be the copy.
    #[must_use]
    pub const fn spec(self) -> FamilySpec {
        match self.declared() {
            Some(spec) => spec,
            None => SETTINGS,
        }
    }

    /// The family's identifier, which is also the text that confirms clearing it (SEC-124).
    #[must_use]
    pub const fn id(self) -> StaticText {
        match self {
            Self::Settings => text!("settings"),
            Self::Connections => text!("connections"),
            Self::Credentials => text!("credentials"),
            Self::WorkspaceSession => text!("workspace_session"),
            Self::SavedQueries => text!("saved_queries"),
            Self::QueryHistory => text!("query_history"),
            Self::KnownNames => text!("known_names"),
            Self::Activity => text!("activity"),
            Self::UndoSnapshots => text!("undo_snapshots"),
            Self::UsageHistory => text!("usage_history"),
            Self::SavedViews => text!("saved_views"),
            Self::PremigrationCopy => text!("premigration_copy"),
        }
    }

    /// How long its records are kept (spec 004, section 2): the settings of LOC-044 name the
    /// periods and sizes of those that retention deletes.
    #[must_use]
    pub const fn retention(self) -> &'static str {
        match self {
            Self::Settings | Self::WorkspaceSession => "until_changed",
            Self::Connections => "until_removed",
            Self::Credentials => "until_signed_out_or_unused",
            Self::SavedQueries | Self::SavedViews => "until_deleted",
            Self::QueryHistory => "query_history_days_and_items",
            Self::KnownNames => "known_names_days",
            Self::Activity => "activity_days_and_mib",
            Self::UndoSnapshots => "with_activity_entry",
            Self::UsageHistory => "usage_history_days",
            Self::PremigrationCopy => "until_migrations_settle",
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
    /// The copy kept before a migration, when one exists (LOC-073).
    pub copy: Option<CopySummary>,
    /// What the last retention pass that removed something removed and why, and how the last
    /// pass ended, once one has run (LOC-033).
    pub retention: Option<RetentionReport>,
    /// How many kinds of saved data that this build does not know hold a record: they are left
    /// untouched, and only erasing all data removes them (LOC-023, LOC-042).
    pub unknown: u64,
    /// On the web below the root of the origin: the families that hold remote data are kept for
    /// the app at the root, and their clean-up by age waits for it (SEC-079).
    pub below_root: bool,
}

/// The copy kept before a migration (LOC-022, LOC-073).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CopySummary {
    /// Its size in bytes, when the store can tell it: on desktop the size of its files, on the
    /// web that of its records' keys and values as written.
    pub bytes: Option<u64>,
    /// Why it is kept: each family whose migration has not settled, with why. Empty when every
    /// migration has settled and the copy is left only because its removal did not finish: the
    /// next migration or deletion removes it.
    pub kept_for: Vec<CopyKeptFor>,
}

/// A family the copy is kept for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CopyKeptFor {
    /// The family.
    pub family: DataFamily,
    /// `interrupted` (it has a `next` record), `needs_migration` or `refused`.
    pub why: &'static str,
}

/// The copy kept before a migration, and the families it is kept for, when it exists.
async fn copy_summary(store: &Store) -> Result<Option<CopySummary>, Error> {
    if !store.has_copy().await? {
        return Ok(None);
    }
    let kept_for = DataFamily::ALL
        .into_iter()
        .filter_map(|family| {
            let why = match store.status(family.spec().id()) {
                FamilyStatus::Ready {
                    interrupted: true, ..
                } => "interrupted",
                FamilyStatus::NeedsMigration { .. } => "needs_migration",
                FamilyStatus::Refused(_) => "refused",
                FamilyStatus::Empty | FamilyStatus::Ready { .. } => return None,
            };
            Some(CopyKeptFor { family, why })
        })
        .collect();
    Ok(Some(CopySummary {
        bytes: store.copy_size().await?,
        kept_for,
    }))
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
        DataFamily::WorkspaceSession => store.unreadable::<Session>().await,
        DataFamily::SavedQueries => store.unreadable::<SavedQueries>().await,
        DataFamily::QueryHistory => store.unreadable::<QueryHistory>().await,
        DataFamily::KnownNames => store.unreadable::<KnownNames>().await,
        DataFamily::Activity => store.unreadable::<Activity>().await,
        DataFamily::UndoSnapshots => store.unreadable::<UndoSnapshots>().await,
        DataFamily::UsageHistory => store.unreadable::<UsageHistory>().await,
        DataFamily::SavedViews => store.unreadable::<SavedViews>().await,
        DataFamily::PremigrationCopy => return 0,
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
            let copy = copy_summary(store).await?;
            let unknown = store.unknown_families().await?;
            drop(slot);
            let runner = &context.local().runner;
            Ok(SummaryOutput {
                store: if read_only { "read_only" } else { "ready" },
                families,
                copy,
                unknown,
                retention: runner.retention.last(),
                below_root: runner.retention.place()
                    == firecraft_store::retention::Place::BelowRoot,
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

/// Why the store clears nothing of `family`, if it does not: it, or the family that changes with it
/// (JOB-123, JOB-139), is refused (LOC-023). Said before the user is asked to confirm.
pub(crate) fn clearing_refused(store: &Store, family: DataFamily) -> Result<(), Error> {
    let changes: &[DataFamily] = match family {
        DataFamily::PremigrationCopy => &[],
        DataFamily::Activity => &[DataFamily::Activity, DataFamily::UndoSnapshots],
        DataFamily::UndoSnapshots => &[DataFamily::UndoSnapshots, DataFamily::Activity],
        _ => &[family],
    };
    changes
        .iter()
        .find_map(|family| store.refusal(family.spec().id()))
        .map_or(Ok(()), Err)
}

/// What clearing `family` asks, with everything it removes; `store` is `None` while it is not open.
///
/// # Errors
///
/// What [`clearing_refused`] says; the store's error.
async fn clear_question(
    family: DataFamily,
    store: Option<&Store>,
    context: &Context,
) -> Result<Confirmation, Error> {
    if let Some(store) = store {
        clearing_refused(store, family)?;
    }
    let mut facts = if family == DataFamily::Credentials {
        sign_in_facts(google_sign_ins(store).await)
    } else {
        Vec::new()
    };
    // The copy kept before a migration is deleted too, and a migration that has not
    // settled can then no longer fall back to it (LOC-073).
    let copy = match store {
        Some(store) => store.has_copy().await?,
        None => false,
    };
    if copy {
        facts.push((text!("deletes_premigration_copy"), true.into()));
        facts.push((text!("migration_fallback_lost"), true.into()));
    }
    // Clearing the activity log clears its undo snapshots (JOB-123); clearing the
    // snapshots leaves the entries, marked, and nothing they name can be undone (JOB-139).
    match family {
        // With the settings go the periods and limits the user chose, and the pass that
        // follows deletes by the defaults (LOC-044).
        DataFamily::Settings => {
            if let Some(store) = store {
                let place = context.local().runner.retention.place();
                let defaults = Settings::default();
                let clock = &*context.ports().clock;
                let report = retention::preview(store, &defaults, place, clock).await?;
                facts.extend(report.facts());
                facts.extend(report.left_facts());
            }
        }
        DataFamily::Activity => facts.push((text!("clears_too"), text!("undo_snapshots").into())),
        DataFamily::UndoSnapshots => facts.push((text!("undo_lost"), true.into())),
        _ => {}
    }
    Ok(Confirmation {
        text: ConfirmText::Fixed(family.id()),
        facts,
    })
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
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store().ok().map(|store| &*store);
            clear_question(params.family, store, context)
                .await
                .map(Some)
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
            // What goes is judged again under the hold that deletes it: a confirmation of a
            // question that said something else confirms nothing (SEC-131).
            if context.given().shown().is_some() {
                let question = clear_question(params.family, Some(&*store), &context).await?;
                still_as_shown(&context, question)?;
            }
            // The store's own clearing: one batch, fenced as every write of the store is, so
            // that a tab that lost the store deletes nothing (LOC-030, ARC-045); every record of
            // every generation goes, set-aside records included, and the family's pointer
            // records stay, so that the counts of its keys go on from where they were (LOC-012);
            // a family the store refuses is left untouched (LOC-023).
            // Each is a deletion of LOC-073: the copy kept before a migration goes too.
            let removed = match params.family {
                DataFamily::Settings => store.clear::<SettingsFamily>().await?,
                DataFamily::Connections => store.clear::<Connections>().await?,
                DataFamily::Credentials => {
                    let removed = store.clear::<Credentials>().await?;
                    // The saved service account keys go after their records (SEC-078); one that
                    // cannot be dropped now is dropped at the next start (LOC-067).
                    let _ = store.sweep_signing_keys().await;
                    removed
                }
                DataFamily::WorkspaceSession => store.clear::<Session>().await?,
                DataFamily::SavedQueries => store.clear::<SavedQueries>().await?,
                DataFamily::QueryHistory => store.clear::<QueryHistory>().await?,
                DataFamily::KnownNames => store.clear::<KnownNames>().await?,
                // The log with its snapshots, in one batch (JOB-123, ARC-024).
                DataFamily::Activity => {
                    let (entries, snapshots) = store
                        .clear_with::<Activity, UndoSnapshots>(Vec::new(), true)
                        .await?;
                    entries.saturating_add(snapshots)
                }
                // The entries that named them are marked "deleted" in the same batch (JOB-139).
                DataFamily::UndoSnapshots => activity::delete_every_snapshot(store).await?,
                DataFamily::UsageHistory => store.clear::<UsageHistory>().await?,
                DataFamily::SavedViews => store.clear::<SavedViews>().await?,
                DataFamily::PremigrationCopy => u64::from(store.delete_copy().await?),
            };
            // The connections are read again from what is left, so that a cleared connection
            // keeps no token and no mark of the safety policy.
            if matches!(
                params.family,
                DataFamily::Connections | DataFamily::Credentials
            ) {
                context.local().forget_connections(&mut slot);
            }
            // Those kept for the session only, below the root of the origin, go too (SEC-079).
            if params.family == DataFamily::SavedViews {
                context.local().views.clear();
            }
            if params.family == DataFamily::SavedQueries {
                context.local().queries.clear_saved();
            }
            // The counts that are not written yet would bring the history back (PRD-051).
            if params.family == DataFamily::UsageHistory {
                context.local().background.clear_usage();
            }
            if params.family == DataFamily::QueryHistory {
                _ = context.local().queries.clear_history();
            }
            drop(slot);
            context
                .local()
                .changed(|changes| _ = changes.cleared.insert(params.family.id().as_str()));
            if params.family == DataFamily::Settings {
                context.local().changed(|changes| changes.settings = true);
                // What the defaults delete follows at once, as the confirmation said (LOC-044).
                context.local().runner.now();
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
/// it. It runs also while the saved data cannot be read, and while the vault is locked (SEC-129).
/// The instance lock stays held: removing it could let a second instance open the store as well.
/// No epoch fences these deletions, since the store may not open: each step asks anew whether the
/// lock is still held, and the erasure ends when another instance took it (ARC-045).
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
            // From here a cancel leaves nothing half erased: the removal of the key may be under
            // way, and would come to pass after the store was used again. One that outlasts the time
            // limit of the keychain cannot be waited for: the protector gives out no key until it
            // has ended, so the store stays closed as long (LOC-062).
            let _kept = context.keep()?;
            let keys = slot.keys()?;
            let kv = slot.kv()?;
            // Whatever happens next, the store as it was opened is no longer what is stored.
            context.local().close(&mut slot);
            let result = erase(&mut slot, &*keys, &kv).await;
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
            context.local().after_erasure(&mut slot, result.is_ok());
            context.local().follow_lock(&mut slot);
            // What was kept for the session only goes too (SEC-092).
            context.local().views.clear();
            context.local().queries.clear_saved();
            _ = context.local().queries.clear_history();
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

/// Fails, as every use of a store that another instance holds does, once it took the lock.
fn still_held(slot: &Slot) -> Result<(), Error> {
    if slot.lock_lost() {
        Err(StoreState::HeldElsewhere.unavailable())
    } else {
        Ok(())
    }
}

/// The first steps of SEC-092, in its order: the keys, then every stored entry. The store's
/// files, the copy and the logs follow in the command. Directly before each deletion the lock is
/// asked for again: from the moment another instance took it, the records are that instance's.
async fn erase(
    slot: &mut Slot,
    keys: &dyn firecraft_ports::KeyProtector,
    kv: &Arc<dyn KvStore>,
) -> Result<u64, Error> {
    still_held(slot)?;
    keys.erase().await?;
    let mut removed = 0_u64;
    loop {
        let page = kv.scan(RECORDS, KeyRange::all(), PAGE).await?;
        // The last page, an empty one, is followed at once by the removal of the store's files.
        still_held(slot)?;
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
