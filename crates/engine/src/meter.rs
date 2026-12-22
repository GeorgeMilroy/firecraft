//! The session meter (PRD-016, FS-140 to FS-144, PRD-050, PRD-052): what FireCraft caused in the
//! units each service is billed by, held in memory for the session.
//!
//! - **One place.** Every Firestore call reports its counts here, through [`Meter::report`], with
//!   where it was made ([`Caused`]): the connection, the database, the service, whether the
//!   connection is an emulator's, the tab (PRD-050), the source and the path (PRD-052). The
//!   clients count what the answers confirm (`firecraft_clients::firestore::Counts`); the meter
//!   only adds them up.
//! - **Exact and estimated apart.** A figure ([`Figures`]) holds two [`Tally`]s, each with reads,
//!   writes, deletes, failed writes and writes whose outcome is unknown as separate counters, and
//!   a mark that the figure is only a lower bound. A missing `batchGet` entry and a `showMissing`
//!   entry are estimated reads (FS-142); the rules of a query's offsets and of several range
//!   fields (FS-140), the writes of FS-141 and the aggregations of FS-142 are added by the
//!   packages that send them, as other [`Figures`] reported here, without changing the type.
//! - **Emulators apart** (FS-144). Each figure carries whether its connection is an emulator's,
//!   so that the interface labels it "Emulator requests, not billed" and the usage history keeps
//!   it apart from real projects.
//! - **Read, reset, take.** `usage.session.get` reads the totals per connection and database and
//!   per tab ([`Meter::session`]); `usage.session.reset` zeroes one connection or all, and every
//!   tab's figure of that connection ([`Meter::reset`]). The usage history (PRD-051) takes the
//!   counts added since its last take, by connection, database, service, source and path, once a
//!   minute ([`Meter::take`]); a reset does not change what it will take, since the history
//!   records what was caused, not what the user last zeroed.
//! - **Bounded.** At most [`MAX_PATHS`] distinct paths are kept per connection, database and
//!   service, in the session and in each take; further paths are counted together as "other
//!   paths" (PRD-052).
//! - **Nothing of the data.** The meter never holds a field name or a value. A path is a name of
//!   remote data (SEC-091): it stays here and in the answer of `usage.session.get`, and the meter
//!   has no `Debug` form that shows it and writes nothing to a log or a fact.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use firecraft_clients::firestore::Counts;
use schemars::JsonSchema;
use serde::Serialize;

use crate::safety::Caller;

#[cfg(test)]
mod tests;

/// The most distinct paths kept per connection, database and service (PRD-052).
pub const MAX_PATHS: usize = 1_000;

/// The service a figure counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    /// Cloud Firestore, counted in reads, writes and deletes (FS-140 to FS-142).
    Firestore,
}

/// Where a request came from (PRD-052).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// An action of the user in the interface or the CLI.
    Interactive,
    /// A job (from M3).
    Job,
    /// A script, the automation interface or the assistant (from M9).
    Automation,
}

impl Source {
    /// The source of an invocation by `caller`.
    #[must_use]
    pub const fn of(caller: Caller) -> Self {
        // The interface and the CLI are the user; every other caller runs a script, an
        // automation client or the assistant.
        if caller.is_interactive() {
            Self::Interactive
        } else {
            Self::Automation
        }
    }
}

/// The counters of one kind of figure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, JsonSchema)]
pub struct Tally {
    /// Documents read, `listCollectionIds` requests and other billed reads (FS-140).
    pub reads: u64,
    /// Documents created or updated (FS-141).
    pub writes: u64,
    /// Documents deleted (FS-141).
    pub deletes: u64,
    /// Writes and deletes refused: counted apart, not in the totals (FS-141).
    pub failed: u64,
    /// Writes and deletes whose outcome is unknown: counted apart (FS-141, JOB-260).
    pub unknown: u64,
}

impl Tally {
    fn add(&mut self, other: &Self) {
        self.reads = self.reads.saturating_add(other.reads);
        self.writes = self.writes.saturating_add(other.writes);
        self.deletes = self.deletes.saturating_add(other.deletes);
        self.failed = self.failed.saturating_add(other.failed);
        self.unknown = self.unknown.saturating_add(other.unknown);
    }

    /// Whether every counter is zero.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        *self == Self::default()
    }
}

/// A figure of the meter: what is known exactly, what is an estimate shown with `~` (FS-142),
/// and whether the whole is only a lower bound, as a query over several range fields is (KC-500).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, JsonSchema)]
pub struct Figures {
    /// Counts the answers confirm.
    pub exact: Tally,
    /// Counts FireCraft cannot know Google bills, shown with `~`.
    pub estimated: Tally,
    /// The figure is at least what it shows: Google also bills what FireCraft cannot see.
    pub at_least: bool,
}

impl Figures {
    /// The figures of a client call's `counts`: reads, writes, deletes, failed and unknown as the
    /// answer confirms them, and its estimated reads (FS-140, FS-141, FS-142).
    #[must_use]
    pub const fn of_counts(counts: &Counts) -> Self {
        Self {
            exact: Tally {
                reads: counts.reads,
                writes: counts.writes,
                deletes: counts.deletes,
                failed: counts.failed,
                unknown: counts.unknown,
            },
            estimated: Tally {
                reads: counts.estimated_reads,
                writes: 0,
                deletes: 0,
                failed: 0,
                unknown: 0,
            },
            at_least: false,
        }
    }

    /// Adds `other`.
    pub fn add(&mut self, other: &Self) {
        self.exact.add(&other.exact);
        self.estimated.add(&other.estimated);
        self.at_least |= other.at_least;
    }

    /// Whether nothing is counted.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.exact.is_zero() && self.estimated.is_zero() && !self.at_least
    }
}

/// A tab of the interface, as the interface names it: opaque to the engine (PRD-050).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct Tab(String);

impl Tab {
    /// The tab the interface calls `id`.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The interface's name for it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Tab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tab(<identifier>)")
    }
}

/// The path a request named (PRD-052): for Firestore, the collection path with its document IDs,
/// or the collection ID of a collection-group query.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PathKey {
    /// The request named no path, as the database listing does.
    None,
    /// The path, `""` for a database's root.
    Path(String),
    /// Any path beyond the first [`MAX_PATHS`] of a connection, database and service.
    Other,
    /// The collection ID of a collection-group query (PRD-052), kept apart from a root
    /// collection of the same ID.
    Group(String),
}

impl PathKey {
    /// Whether the key names a path, and so counts towards [`MAX_PATHS`].
    const fn names_path(&self) -> bool {
        matches!(self, Self::Path(_) | Self::Group(_))
    }
}

impl std::fmt::Debug for PathKey {
    // A path is a name of remote data (SEC-091).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Path(_) => f.write_str("Path(<path>)"),
            Self::Other => f.write_str("Other"),
            Self::Group(_) => f.write_str("Group(<collection ID>)"),
        }
    }
}

/// Where a call's counts were caused.
#[derive(Clone)]
pub struct Caused {
    /// The connection, by its ID.
    pub connection: String,
    /// The database (for Firestore), instance or bucket.
    pub database: String,
    /// The service.
    pub service: Service,
    /// The connection is an emulator's (FS-144).
    pub emulator: bool,
    /// The tab the invocation came from, when it came from one (PRD-050).
    pub tab: Option<Tab>,
    /// The source (PRD-052).
    pub source: Source,
    /// The path the request named (PRD-052).
    pub path: PathKey,
}

impl std::fmt::Debug for Caused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Caused")
            .field("service", &self.service)
            .field("emulator", &self.emulator)
            .field("tab", &self.tab)
            .field("source", &self.source)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The key of a resource's figures: connection, whether it was an emulator's when the call was
/// made, service, database. A connection that is replaced keeps the figures it had under the
/// label they were counted with (FS-144).
type ResourceKey = (String, bool, Service, String);

/// A resource's figures in the session.
#[derive(Clone, Default)]
struct ResourceState {
    total: Figures,
    sources: BTreeMap<Source, Figures>,
    paths: BTreeMap<PathKey, Figures>,
}

/// The counts added since the last take, for one resource.
#[derive(Clone, Default)]
struct Pending {
    by: BTreeMap<(Source, PathKey), Figures>,
    paths: usize,
}

#[derive(Default)]
struct State {
    resources: BTreeMap<ResourceKey, ResourceState>,
    tabs: BTreeMap<(Tab, ResourceKey), Figures>,
    pending: BTreeMap<ResourceKey, Pending>,
}

/// The path under which a new count of `path` is kept, when `known` paths are kept already and
/// `holds` says whether this one is among them.
fn bounded(path: PathKey, known: usize, holds: bool) -> PathKey {
    if holds || known < MAX_PATHS || matches!(path, PathKey::None | PathKey::Other) {
        path
    } else {
        PathKey::Other
    }
}

/// The meter of one session.
#[derive(Default)]
pub struct Meter {
    state: Mutex<State>,
}

impl std::fmt::Debug for Meter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meter").finish_non_exhaustive()
    }
}

impl Meter {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds `figures`, caused as `caused` says. A figure that counts nothing still makes its
    /// resource and tab appear, at zero: the request was made.
    pub fn report(&self, caused: &Caused, figures: &Figures) {
        let key: ResourceKey = (
            caused.connection.clone(),
            caused.emulator,
            caused.service,
            caused.database.clone(),
        );
        let mut state = self.lock();
        let resource = state.resources.entry(key.clone()).or_default();
        resource.total.add(figures);
        resource
            .sources
            .entry(caused.source)
            .or_default()
            .add(figures);
        let holds = resource.paths.contains_key(&caused.path);
        let known = resource
            .paths
            .keys()
            .filter(|known| known.names_path())
            .count();
        let path = bounded(caused.path.clone(), known, holds);
        resource.paths.entry(path).or_default().add(figures);
        if let Some(tab) = &caused.tab {
            state
                .tabs
                .entry((tab.clone(), key.clone()))
                .or_default()
                .add(figures);
        }
        let pending = state.pending.entry(key).or_default();
        let holds = pending.by.keys().any(|(_, known)| *known == caused.path);
        let path = bounded(caused.path.clone(), pending.paths, holds);
        if !holds && path.names_path() {
            pending.paths = pending.paths.saturating_add(1);
        }
        pending
            .by
            .entry((caused.source, path))
            .or_default()
            .add(figures);
    }

    /// The figures of the session (PRD-016, PRD-050), each connection with its total and its
    /// resources, then each tab's.
    #[must_use]
    pub fn session(&self) -> SessionUsage {
        let state = self.lock();
        let mut connections: Vec<ConnectionUsage> = Vec::new();
        for ((connection, emulator, service, database), resource) in &state.resources {
            let usage = ResourceUsage {
                service: *service,
                database: database.clone(),
                figures: resource.total,
                sources: resource
                    .sources
                    .iter()
                    .map(|(source, figures)| SourceUsage {
                        source: *source,
                        figures: *figures,
                    })
                    .collect(),
                paths: resource
                    .paths
                    .iter()
                    .map(|(path, figures)| PathUsage::of(path, figures))
                    .collect(),
            };
            match connections.last_mut() {
                Some(last) if last.connection == *connection && last.emulator == *emulator => {
                    last.figures.add(&usage.figures);
                    last.resources.push(usage);
                }
                _ => connections.push(ConnectionUsage {
                    connection: connection.clone(),
                    emulator: *emulator,
                    figures: usage.figures,
                    resources: vec![usage],
                }),
            }
        }
        let tabs = state
            .tabs
            .iter()
            .map(
                |((tab, (connection, emulator, service, database)), figures)| TabUsage {
                    tab: tab.clone(),
                    connection: connection.clone(),
                    service: *service,
                    database: database.clone(),
                    emulator: *emulator,
                    figures: *figures,
                },
            )
            .collect();
        SessionUsage { connections, tabs }
    }

    /// Sets the figures of `connection`, or of every connection when `None`, to zero, and every
    /// tab's figure of it (PRD-016, PRD-050). What the usage history will take is kept.
    pub fn reset(&self, connection: Option<&str>) {
        let mut state = self.lock();
        match connection {
            None => {
                state.resources.clear();
                state.tabs.clear();
            }
            Some(connection) => {
                state.resources.retain(|(owner, ..), _| owner != connection);
                state.tabs.retain(|(_, (owner, ..)), _| owner != connection);
            }
        }
    }

    /// The counts added since the last take, for the usage history (PRD-051, PRD-052); the next
    /// take starts from nothing. Each holds its connection, database, service, source and path,
    /// whether the connection is an emulator's, and its figures; none counts nothing.
    #[must_use]
    pub fn take(&self) -> Vec<Taken> {
        let pending = std::mem::take(&mut self.lock().pending);
        let mut taken = Vec::new();
        for ((connection, emulator, service, database), resource) in pending {
            for ((source, path), figures) in resource.by {
                taken.push(Taken {
                    connection: connection.clone(),
                    service,
                    database: database.clone(),
                    emulator,
                    source,
                    path,
                    figures,
                });
            }
        }
        taken
    }
}

/// Counts added since the last take, for one connection, database, service, source and path.
#[derive(Clone, PartialEq, Eq)]
pub struct Taken {
    /// The connection, by its ID.
    pub connection: String,
    /// The service.
    pub service: Service,
    /// The database, instance or bucket.
    pub database: String,
    /// The connection is an emulator's: kept apart from real projects (FS-144).
    pub emulator: bool,
    /// The source (PRD-052).
    pub source: Source,
    /// The path (PRD-052).
    pub path: PathKey,
    /// The figures.
    pub figures: Figures,
}

impl std::fmt::Debug for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Taken")
            .field("service", &self.service)
            .field("emulator", &self.emulator)
            .field("source", &self.source)
            .field("path", &self.path)
            .field("figures", &self.figures)
            .finish_non_exhaustive()
    }
}

/// What `usage.session.get` returns: the meter of this session (PRD-016, PRD-050).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SessionUsage {
    /// Each connection that caused a request since the session began or its last reset, by ID;
    /// twice when it was an emulator's for some of them and a real project's for others.
    pub connections: Vec<ConnectionUsage>,
    /// Each tab's figures, per connection and resource (PRD-050).
    pub tabs: Vec<TabUsage>,
}

/// A connection's figures.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ConnectionUsage {
    /// The connection's ID.
    pub connection: String,
    /// An emulator's requests: "Emulator requests, not billed" (FS-144), as the connection was
    /// when they were made. A connection that was an emulator's and is a real project's now has
    /// one entry for each.
    pub emulator: bool,
    /// The connection's totals.
    pub figures: Figures,
    /// Its databases, instances and buckets.
    pub resources: Vec<ResourceUsage>,
}

/// A database's (instance's, bucket's) figures.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ResourceUsage {
    /// The service.
    pub service: Service,
    /// The database ID, instance or bucket.
    pub database: String,
    /// The totals.
    pub figures: Figures,
    /// The totals by source (PRD-052).
    pub sources: Vec<SourceUsage>,
    /// The totals by path (PRD-052).
    pub paths: Vec<PathUsage>,
}

/// The figures of one source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SourceUsage {
    /// The source.
    pub source: Source,
    /// Its figures.
    pub figures: Figures,
}

/// The figures of one path.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PathUsage {
    /// The path, `""` for the database's root; `None` for requests that name none, and for the
    /// "other paths" beyond the first 1,000.
    pub path: Option<String>,
    /// The figure counts the paths beyond the first 1,000 together ("other paths").
    pub other_paths: bool,
    /// `path` is the collection ID of a collection-group query (PRD-052).
    pub collection_group: bool,
    /// Its figures.
    pub figures: Figures,
}

impl PathUsage {
    fn of(path: &PathKey, figures: &Figures) -> Self {
        Self {
            path: match path {
                PathKey::Path(path) | PathKey::Group(path) => Some(path.clone()),
                PathKey::None | PathKey::Other => None,
            },
            other_paths: *path == PathKey::Other,
            collection_group: matches!(path, PathKey::Group(_)),
            figures: *figures,
        }
    }
}

impl std::fmt::Debug for PathUsage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PathUsage")
            .field("path", &self.path.as_ref().map(|_| "<path>"))
            .field("other_paths", &self.other_paths)
            .field("collection_group", &self.collection_group)
            .field("figures", &self.figures)
            .finish()
    }
}

/// A tab's figures for one connection and resource (PRD-050).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TabUsage {
    /// The tab, as the interface named it.
    pub tab: Tab,
    /// The connection's ID.
    pub connection: String,
    /// The service.
    pub service: Service,
    /// The database ID, instance or bucket.
    pub database: String,
    /// An emulator connection (FS-144).
    pub emulator: bool,
    /// What the tab's requests caused.
    pub figures: Figures,
}
