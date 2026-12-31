//! `usage.history.get` and `usage.history.clear` (PRD-051, PRD-052, FS-144): each day's counts
//! per connection, database, service, source and path, read for a period, and cleared. Both are
//! `local`. The counts are written by the engine's own task ([`crate::local::background`]).

use std::collections::BTreeMap;

use firecraft_i18n::key;
use firecraft_model::{
    Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, Undo, error_code, text,
};
use firecraft_ports::BoxFuture;
use firecraft_store::usage::{Source as StoredSource, UsageCount, UsageDay, UsageHistory};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::data::{DataFamily, clearing_refused};
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::connections::view::parse_id;
use crate::local::StoreState;
use crate::local::background::add_count;
use crate::spec::{CommandMeta, StoreNeed};

/// How many distinct paths a day keeps for each connection, service and resource (PRD-052).
pub use crate::local::background::MAX_DAY_PATHS as PATHS_A_DAY;

/// The day asked for is not one of the period.
pub const NOT_IN_PERIOD: ErrorCode = error_code!("usage.day_not_in_period");

/// The periods the history is shown for (PRD-051).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    /// Today.
    Today,
    /// Yesterday.
    Yesterday,
    /// The last 7 days, today included.
    #[serde(rename = "last_7_days")]
    Last7Days,
    /// The last 30 days, today included.
    #[serde(rename = "last_30_days")]
    Last30Days,
}

impl Period {
    /// The days it spans, from the oldest, as offsets back from today.
    const fn days_back(self) -> (u32, u32) {
        match self {
            Self::Today => (0, 0),
            Self::Yesterday => (1, 1),
            Self::Last7Days => (6, 0),
            Self::Last30Days => (29, 0),
        }
    }

    /// How many days it spans.
    const fn length(self) -> u32 {
        let (from, to) = self.days_back();
        from.saturating_sub(to).saturating_add(1)
    }
}

/// `usage.history.get`: `{"period": "today"}`, and `"connection"` for one connection.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {
    /// The period.
    pub period: Period,
    /// Only this connection's counts; every connection's when not given.
    #[serde(default)]
    pub connection: Option<String>,
    /// Only this day of the period, `YYYY-MM-DD`, in the totals by connection, source and path;
    /// `days` gives the others all the same.
    #[serde(default)]
    pub day: Option<String>,
}

/// Counts of reads, writes, deletes and bytes, and of the writes counted apart (FS-141).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Totals {
    /// Documents read.
    pub reads: u64,
    /// Documents written.
    pub writes: u64,
    /// Documents deleted.
    pub deletes: u64,
    /// Bytes.
    pub bytes: u64,
    /// How many of the reads are an estimate of what Google bills (FS-142).
    pub estimated_reads: u64,
    /// The reads are at least those counted: Google also bills what FireCraft cannot see (KC-500).
    pub at_least: bool,
    /// Writes and deletes that were refused, counted in neither.
    pub failed: u64,
    /// Writes and deletes whose outcome is not known, counted in neither.
    pub unknown: u64,
}

impl Totals {
    fn add(&mut self, other: &Self) {
        self.reads = self.reads.saturating_add(other.reads);
        self.writes = self.writes.saturating_add(other.writes);
        self.deletes = self.deletes.saturating_add(other.deletes);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.estimated_reads = self.estimated_reads.saturating_add(other.estimated_reads);
        self.at_least |= other.at_least;
        self.failed = self.failed.saturating_add(other.failed);
        self.unknown = self.unknown.saturating_add(other.unknown);
    }

    /// Whether nothing was counted.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        *self == Self::default()
    }

    const fn of(count: &UsageCount) -> Self {
        Self {
            reads: count.reads,
            writes: count.writes,
            deletes: count.deletes,
            bytes: count.bytes,
            estimated_reads: count.apart.estimated_reads,
            at_least: count.apart.at_least,
            failed: count.apart.failed,
            unknown: count.apart.unknown,
        }
    }
}

/// Where requests came from (PRD-052).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// An interactive action in the interface or the CLI.
    Interactive,
    /// A job, from M3.
    Job,
    /// A script or the automation interface, from M9.
    Script,
}

const fn source_of(source: StoredSource) -> Source {
    match source {
        StoredSource::Interactive => Source::Interactive,
        StoredSource::Job => Source::Job,
        StoredSource::Script => Source::Script,
    }
}

/// One source's counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SourceTotals {
    /// The source.
    pub source: Source,
    /// Its counts.
    pub totals: Totals,
}

/// One path's counts from one source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PathTotals {
    /// The path a request named: for Firestore the collection path with its document IDs, or a
    /// collection group's ID; `null` for "other paths", beyond the first 1,000 of a day.
    pub path: Option<String>,
    /// `path` is the ID of a collection group (PRD-052), not the root collection of that ID.
    pub collection_group: bool,
    /// The source.
    pub source: Source,
    /// Its counts over the period.
    pub totals: Totals,
}

/// One service and resource of a connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ResourceHistory {
    /// The service: `firestore`.
    pub service: &'static str,
    /// The database ID, instance host or bucket name; empty where the counts belong to no one
    /// resource.
    pub resource: String,
    /// Its counts over the period.
    pub totals: Totals,
    /// By source.
    pub sources: Vec<SourceTotals>,
    /// By path and source.
    pub paths: Vec<PathTotals>,
}

/// One connection's history; a connection that was an emulator's for some of the period and a
/// real project's for the rest has one for each.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ConnectionHistory {
    /// The connection, by ID.
    pub connection: String,
    /// An emulator's: "Emulator requests, not billed", counted apart (FS-144), as the connection
    /// was when the requests were made.
    pub emulator: bool,
    /// Its counts over the period.
    pub totals: Totals,
    /// By service and resource.
    pub resources: Vec<ResourceHistory>,
}

/// The counts of one day of the period.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DayTotals {
    /// The day, `YYYY-MM-DD`, in the time zone of the history.
    pub day: String,
    /// The counts of real projects.
    pub billed: Totals,
    /// The counts of emulator connections, never added to the others (FS-144).
    pub emulator: Totals,
    /// The databases of real projects that `billed` is of: which edition they are of decides how
    /// their counts are to be read (FS-140).
    pub databases: Vec<DayDatabase>,
}

/// A database of a real project that something was counted for on a day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DayDatabase {
    /// The connection.
    pub connection: String,
    /// The database.
    pub resource: String,
}

/// What `usage.history.get` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The period.
    pub period: Period,
    /// Its first day, `YYYY-MM-DD`, in the time zone of the history.
    pub from: String,
    /// Its last day.
    pub to: String,
    /// How many days the history keeps (`retention.usage_history_days`).
    pub kept_days: u32,
    /// The period is longer than what is kept: its oldest days are gone.
    pub longer_than_kept: bool,
    /// This program does not hold the store: its counts are kept for the session only, and the
    /// history saved by the program that holds it is not shown.
    pub session_only: bool,
    /// Every day of the period, the newest first; one without counts too.
    pub days: Vec<DayTotals>,
    /// The day that the totals below are of, when only one was asked for.
    pub day: Option<String>,
    /// The counts of real projects.
    pub billed: Totals,
    /// The counts of emulator connections: not billed, never added to the others (FS-144).
    pub emulator: Totals,
    /// Each connection with counts in the period.
    pub connections: Vec<ConnectionHistory>,
}

/// `usage.history.get` (PRD-051, PRD-052, FS-144).
#[derive(Clone, Copy, Debug, Default)]
pub struct Get;

impl Command for Get {
    type Params = GetParams;
    type Output = GetOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("usage.history.get"),
        title: key!("Show the usage history"),
        summary: key!(
            "Shows the reads, writes and deletes of each day of a period, per connection, \
             database, source and path."
        ),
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
        params: GetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<GetOutput, Error>> {
        Box::pin(async move {
            let connection = params.connection.as_deref().map(parse_id).transpose()?;
            let background = &context.local().background;
            let now = context.ports().clock.now_utc();
            // A program that holds the store reads what is saved; one that does not shows the
            // counts of its own session.
            context.local().open().await;
            let mut slot = context.hold(StoreNeed::None).await?;
            let mut days: Vec<UsageDay> = Vec::new();
            let mut kept_days = firecraft_store::retention::Policy::default().usage_history_days;
            let held = matches!(
                slot.state,
                StoreState::Ready { .. } | StoreState::ReadOnly { .. }
            );
            if held {
                context.local().read_connections(&mut slot).await?;
                let store = slot.store()?;
                let (settings, unreadable) =
                    crate::commands::settings::load_or_unread(store).await?;
                background.follow_time_zone(&settings, unreadable);
                kept_days = settings.data.policy(settings.time_zone).usage_history_days;
                days = store
                    .list::<UsageHistory>()
                    .await?
                    .records
                    .into_iter()
                    .map(|listed| listed.record)
                    .collect();
            }
            // Before the store is given up: a write that waits for it moves counts from the
            // unwritten to the saved ones, and would hide them from both readings.
            let unwritten = background.unwritten(connection.as_ref().map(|id| id.as_str()));
            drop(slot);
            let session_only = !held || background.session_only();
            let day_back = |back: u32| background.days_before(now, back);
            let (from_back, to_back) = params.period.days_back();
            let from = day_back(from_back);
            let to = day_back(to_back);
            let in_period: Vec<DayTotals> = (to_back..=from_back)
                .map(|back| DayTotals {
                    day: day_back(back),
                    billed: Totals::default(),
                    emulator: Totals::default(),
                    databases: Vec::new(),
                })
                .collect();
            if let Some(day) = &params.day
                && !in_period.iter().any(|it| it.day == *day)
            {
                return Err(Error::new(Category::InvalidInput, NOT_IN_PERIOD));
            }
            // What is saved, with what is counted and not yet written added to its day.
            let mut merged: BTreeMap<(String, &'static str, String, String), UsageDay> =
                BTreeMap::new();
            for day in days.into_iter().chain(unwritten) {
                let is_in = day.day.as_str() >= from.as_str() && day.day.as_str() <= to.as_str();
                let wanted = connection
                    .as_ref()
                    .is_none_or(|id| day.connection_id == *id);
                if !is_in || !wanted {
                    continue;
                }
                let key = (
                    day.connection_id.as_str().to_owned(),
                    day.service.as_str(),
                    day.resource.clone(),
                    day.day.clone(),
                );
                match merged.get_mut(&key) {
                    Some(kept) => {
                        for count in day.counts {
                            add_count(kept, count);
                        }
                    }
                    None => {
                        merged.insert(key, day);
                    }
                }
            }
            let mut output = GetOutput {
                period: params.period,
                from,
                to,
                kept_days,
                longer_than_kept: params.period.length() > kept_days,
                session_only,
                days: in_period,
                day: params.day,
                billed: Totals::default(),
                emulator: Totals::default(),
                connections: Vec::new(),
            };
            count_days(&mut output.days, merged.values());
            let day = output.day.clone();
            let of_day = |it: &UsageDay| day.as_ref().is_none_or(|day| it.day == *day);
            summarize(&mut output, merged.into_values().filter(of_day));
            Ok(output)
        })
    }
}

/// Adds each of `counted` to its day of `days`.
fn count_days<'a>(days: &mut [DayTotals], counted: impl Iterator<Item = &'a UsageDay>) {
    for day in counted {
        let Some(sum) = days.iter_mut().find(|it| it.day == day.day) else {
            continue;
        };
        for count in &day.counts {
            let of = if count.emulator {
                &mut sum.emulator
            } else {
                &mut sum.billed
            };
            of.add(&Totals::of(count));
        }
        if day.counts.iter().any(|count| !count.emulator) {
            // Each is there once: the days were merged by connection, service and database.
            sum.databases.push(DayDatabase {
                connection: day.connection_id.as_str().to_owned(),
                resource: day.resource.clone(),
            });
        }
    }
}

/// Adds the days `days` to `output`, by connection, resource, source and path.
fn summarize(output: &mut GetOutput, days: impl Iterator<Item = UsageDay>) {
    type Resources = BTreeMap<
        (&'static str, String),
        (
            Totals,
            BTreeMap<Source, Totals>,
            BTreeMap<(Option<String>, bool, Source), Totals>,
        ),
    >;
    let mut by_connection: BTreeMap<(String, bool), Resources> = BTreeMap::new();
    for day in days {
        for count in day.counts {
            let resource = by_connection
                .entry((day.connection_id.as_str().to_owned(), count.emulator))
                .or_default()
                .entry((day.service.as_str(), day.resource.clone()))
                .or_default();
            let totals = Totals::of(&count);
            let source = source_of(count.source);
            resource.0.add(&totals);
            resource.1.entry(source).or_default().add(&totals);
            resource
                .2
                .entry((count.path, count.group, source))
                .or_default()
                .add(&totals);
        }
    }
    for ((connection, emulator), resources) in by_connection {
        let mut totals = Totals::default();
        let resources = resources
            .into_iter()
            .map(|((service, resource), (sum, sources, paths))| {
                totals.add(&sum);
                ResourceHistory {
                    service,
                    resource,
                    totals: sum,
                    sources: sources
                        .into_iter()
                        .map(|(source, totals)| SourceTotals { source, totals })
                        .collect(),
                    paths: paths
                        .into_iter()
                        .map(|((path, collection_group, source), totals)| PathTotals {
                            path,
                            collection_group,
                            source,
                            totals,
                        })
                        .collect(),
                }
            })
            .collect();
        if emulator {
            output.emulator.add(&totals);
        } else {
            output.billed.add(&totals);
        }
        output.connections.push(ConnectionHistory {
            connection,
            emulator,
            totals,
            resources,
        });
    }
}

// ----- usage.history.clear ------------------------------------------------------------------

/// `usage.history.clear` takes no parameters: `{}`. The confirmation is `usage_history`
/// (SEC-124).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClearParams {}

/// What `usage.history.clear` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ClearOutput {
    /// How many stored entries were deleted, records that could not be read included.
    pub removed: u64,
}

/// `usage.history.clear` (PRD-051): deletes every day of the usage history, and the counts not
/// yet written. A deletion of saved data (LOC-073): the copy kept before a migration goes too,
/// which the confirmation says beforehand.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clear;

impl Command for Clear {
    type Params = ClearParams;
    type Output = ClearOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("usage.history.clear"),
        title: key!("Clear the usage history"),
        summary: key!("Deletes every day of the usage history."),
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
        _params: &'a ClearParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            clearing_refused(store, DataFamily::UsageHistory)?;
            Ok(Some(Confirmation {
                text: ConfirmText::Fixed(text!("usage_history")),
                facts: copy_facts(store.has_copy().await?),
            }))
        })
    }

    fn run<'a>(
        &'a self,
        _params: ClearParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ClearOutput, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::Open).await?;
            let store = slot.store()?;
            let removed = store.clear::<UsageHistory>().await?;
            context.local().background.clear_usage();
            drop(slot);
            context
                .local()
                .changed(|changes| _ = changes.cleared.insert("usage_history"));
            Ok(ClearOutput { removed })
        })
    }
}

/// The facts a confirmation of a deletion of saved data adds when the copy kept before a
/// migration exists: it goes too, and a migration that has not settled can then no longer fall
/// back to it (LOC-073).
pub(crate) fn copy_facts(
    copy: bool,
) -> Vec<(firecraft_model::StaticText, firecraft_model::FactValue)> {
    if copy {
        vec![
            (text!("deletes_premigration_copy"), true.into()),
            (text!("migration_fallback_lost"), true.into()),
        ]
    } else {
        Vec::new()
    }
}
