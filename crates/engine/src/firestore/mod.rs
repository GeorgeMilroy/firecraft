//! Firestore in the engine: the one way a command reaches Firestore for a connection, what the
//! session keeps of the database listings, and the rules of spec 007 that are the engine's.
//!
//! - **The seam** ([`reach`]). For a saved connection it gives a [`Reach`]: the connection's
//!   `HttpClient` (the token driver through the connection's gate for a real project, with its
//!   quota project and access, as `projects.list` reaches Google; the connection's own emulator
//!   transport with the admin token for an emulator connection, CON-032), the project, where its
//!   databases are served, the `Retrier` with `network.retry_attempts` (ARC-052), the
//!   invocation's cancellation (ARC-037) and progress, and the meter it reports to (FS-140).
//!   Every Firestore command calls it; a database ID is checked against KC-522 by
//!   [`Reach::database`] before anything is sent (FS-004).
//! - **The session's listings** ([`Session`]): the databases each connection listed in this
//!   session, so that one no longer listed is marked gone (CON-111), and the judgement of
//!   FS-003 of each, so that a database that must not open is refused before any request.
//! - **The rules** ([`databases`]): FS-003's judgement and CON-115's console address, pure.
//! - **`known_names`** ([`remember_known_names`]): where the listings will write the names they
//!   read, once that record family exists.
//! - **The query commands' rules** ([`queries`], [`index`]): the read time of a later page, the
//!   large read, the meter's path of a query, the checks' refusal, the cursor of the next page,
//!   and the index a refused query may need (FS-011, PRD-015, PRD-052, FS-048, FS-044, FS-051).
//! - **The writes** ([`writes`], [`undo`]): the one path every change takes, with its activity
//!   entry, and the undo of an entry (SEC-055, JOB-132).
//! - **`query_history`** ([`record_query_run`]): where a run of a query is recorded, on a task
//!   that no request waits for (FS-055).

pub mod databases;
pub mod index;
pub(crate) mod look_up;
pub(crate) mod masks;
pub mod queries;
pub mod query_schema;
pub mod undo;
pub mod writes;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use firecraft_clients::firestore::{
    Counts, Destination, FirestoreDatabase, FirestoreError, PageToken, ReadWatch,
};
use firecraft_clients::{
    Cancellation, EmulatorService, ProjectId, Retrier, RetryAttempts, RetryProgress, RetryWait,
};
use firecraft_model::firestore::query::{Answers, Query, write_query};
use firecraft_model::firestore::{
    CollectionPath, DocumentPath, Edition, IdRule, PathError, PathRule, rest,
};
use firecraft_model::json::{self, Style};
use firecraft_model::{Category, Error, ErrorCode, Level, Record, UtcTime, error_code, text};
use firecraft_ports::{Clock, HttpClient, Random};
use firecraft_store::queries::HistoryEntry;
use firecraft_store::records::{ConnectionRecord, Method, RecordId, ResourceKind};
use firecraft_store::retention::Place;

use self::writes::connection_changed;
use crate::command::Context;
use crate::commands::connections::{network, open, saved, usable};
use crate::connections::emulators::{EmulatorJoined, addresses};
use crate::connections::join::{Joined, Quota};
use crate::connections::resources::scope_of;
use crate::connections::uses::UseNote;
use crate::connections::view::{NOT_READY, parse_id, record_access};
use crate::invocation::{Progress, Waiting};
use crate::meter::{Caused, Figures, PathKey, Service, Source};
use crate::recorded::RunRecord;
use crate::settings::{INVALID_VALUE, Settings};

use self::databases::Unsupported;

/// A path refused by the model's rules (FS-007, FS-200, UX-026): the facts `rule` and `segment`
/// (from 1; 0 for the whole path) name what is wrong, never the text.
pub const PATH_INVALID: ErrorCode = error_code!("navigation.path_invalid");

/// A request on a database that does not exist (FS-004): `NotFound`.
pub const DATABASE_NOT_FOUND: ErrorCode = error_code!("firestore.database_not_found");

/// An emulator connection without a Firestore emulator: nothing can be sent.
pub const NO_EMULATOR: ErrorCode = error_code!("firestore.no_emulator");

/// The page size of a listing of documents when neither the call nor the setting gives one
/// (FS-009).
pub const DEFAULT_PAGE_SIZE: u32 = 50;

/// The page sizes a listing of documents may have (FS-009).
pub const PAGE_SIZES: std::ops::RangeInclusive<u32> = 10..=1_000;

/// How many requests expanding everything below a node sends before it asks, when the setting does
/// not say (UX-208).
pub const DEFAULT_EXPAND_ALL_REQUESTS: u32 = 20;

/// What `behavior.expand_all_requests` may be (UX-208).
pub const EXPAND_ALL_REQUESTS: std::ops::RangeInclusive<u32> = 1..=1_000;

/// The key of the page size setting (FS-009).
pub const PAGE_SIZE_SETTING: &str = "behavior.firestore_page_size";

/// The page size of a listing: the call's own when it gives one, the setting's otherwise; one
/// outside 10 to 1,000 is refused with `settings.invalid_value` (FS-009).
///
/// # Errors
///
/// `InvalidInput` with [`INVALID_VALUE`] and the fact `setting`.
pub fn page_size(given: Option<u32>, setting: u32) -> Result<std::num::NonZeroU32, Error> {
    let size = given.unwrap_or(setting);
    std::num::NonZeroU32::new(size)
        .filter(|_| PAGE_SIZES.contains(&size))
        .ok_or_else(|| {
            Error::new(Category::InvalidInput, INVALID_VALUE)
                .with_fact(text!("setting"), text!("behavior.firestore_page_size"))
        })
}

/// The refusal of a path that breaks `error`'s rule.
#[must_use]
pub fn path_invalid(error: PathError) -> Error {
    Error::new(Category::InvalidInput, PATH_INVALID)
        .with_fact(text!("rule"), error.rule.name())
        .with_fact(text!("segment"), error.segment)
}

/// The first thing wrong with the structure of `text` as a path of `segments` parity: an empty
/// segment, or a number of segments that is not the kind asked for.
fn structure_error(text: &str, document: bool) -> PathError {
    let mut count = 0_usize;
    for segment in text.split('/') {
        count = count.saturating_add(1);
        if segment.is_empty() {
            return PathError {
                rule: PathRule::Id(IdRule::Empty),
                segment: count,
            };
        }
    }
    PathError {
        rule: if document {
            PathRule::NotDocument
        } else {
            PathRule::NotCollection
        },
        segment: count,
    }
}

/// `text` read as a document path by its structure alone: segments separated by `/`, none
/// empty, even in number. A command that reads takes a path so, because it also opens what a
/// listing or a query named, whatever its IDs and the length of its name (FS-007); the rules of
/// KC-517 and the limits of the whole name are applied where a path is typed (Go to path,
/// UX-026) and where one is written ([`firecraft_model::firestore::validate_write`]).
///
/// # Errors
///
/// [`PATH_INVALID`].
pub fn document_path(text: &str) -> Result<DocumentPath, Error> {
    DocumentPath::from_text(text).ok_or_else(|| path_invalid(structure_error(text, true)))
}

/// `text` read as a collection path, as [`document_path`] reads a document's: odd in number.
///
/// # Errors
///
/// [`PATH_INVALID`].
pub fn collection_path(text: &str) -> Result<CollectionPath, Error> {
    CollectionPath::from_text(text).ok_or_else(|| path_invalid(structure_error(text, false)))
}

/// Writes `names`, read by a listing through `reach` (the database IDs of `firestore.databases.list`
/// with `database` `None`; the collection paths of `firestore.collections.list` in `database`), to
/// the record family `known_names` (UX-026, FS-001, FS-005), from which Go to path completes.
///
/// Each name is written with the time it was seen (a database's own name as the path of zero
/// segments), in one batch per listing, on a task that no request waits for; a write that fails
/// is logged without the names and fails nothing (UX-026). Nothing is written when the connection
/// reaches another project by then (LOC-041).
pub(crate) fn remember_known_names(
    context: &Context,
    reach: &Reach,
    database: Option<&str>,
    names: &[String],
) {
    let connection = reach.connection();
    let last_seen = context.ports().clock.now_utc().millis_since_epoch();
    let seen = names
        .iter()
        .map(|name| match database {
            None => firecraft_store::queries::KnownName {
                connection_id: connection.clone(),
                database_id: name.clone(),
                path: String::new(),
                last_seen,
            },
            Some(database) => firecraft_store::queries::KnownName {
                connection_id: connection.clone(),
                database_id: database.to_owned(),
                path: name.clone(),
                last_seen,
            },
        })
        .collect();
    context
        .local()
        .background
        .remember_names(reach.listings(), seen);
}

/// The most bytes the texts of one history entry hold together: a query text of the largest size
/// FS-303 allows, and as much again of values given. A larger run is not recorded.
pub(crate) const MAX_RUN_BYTES: usize = 2 * firecraft_model::firestore::query::MAX_QUERY_BYTES;

/// Records a run of `query` on `database` of `connection` at `at`, with the parameter values and
/// the wildcard IDs given (`answers`), in the record family `query_history` (FS-055): its
/// connection, database and time, its query JSON (FS-303), the values given, and never a result
/// (SEC-091). A run whose query JSON and answers equal those of the newest entry of its connection
/// and database updates that entry's time instead.
///
/// `query` is the query as it was asked, where it runs, with its parameters and wildcards still in
/// it: the entry keeps the values beside them, so that running it again asks for them (FS-208). A
/// value for a name the query does not have is not kept.
///
/// It is called once for each run as FS-055 defines it, when the call's parameters hold
/// `recordHistory: true`, after the query is resolved and checked and before its request is sent;
/// a run on several targets calls it once per target (FS-211). The entry is written on a task that
/// no request waits for, and one that cannot be written fails nothing. Which entry the run became
/// is said to `told`, when it is given, once it is written (UX-024).
pub(crate) fn record_query_run(
    context: &Context,
    told: Option<&RunRecord>,
    connection: &RecordId,
    database: &str,
    at: UtcTime,
    query: &Query,
    answers: &Answers,
) {
    let local = context.local();
    // Whatever happens from here on, it is said when this goes.
    let writing = told.map(|told| told.begins(local.notify()));
    let parameters: BTreeMap<String, String> = answers
        .values
        .iter()
        .filter(|(name, _)| query.parameter(name).is_some())
        .map(|(name, value)| {
            let text = json::write(&rest::write_value(value), Style::Compact);
            (name.clone(), text)
        })
        .collect();
    let used = query.target.wildcards();
    let wildcards: BTreeMap<String, String> = answers
        .wildcards
        .iter()
        .filter(|(name, _)| used.contains(&name.as_str()))
        .map(|(name, id)| (name.clone(), id.clone()))
        .collect();
    let query = write_query(query, Style::Compact);
    let bytes = parameters
        .values()
        .chain(wildcards.values())
        .fold(query.len(), |sum, text| sum.saturating_add(text.len()));
    if bytes > MAX_RUN_BYTES {
        context.ports().logger.log(
            Record::new(Level::Warn, text!("query run not recorded: too large"))
                .with_fact(text!("bytes"), bytes),
        );
        return;
    }
    let session =
        (local.runner.retention.place() == Place::BelowRoot).then(|| local.queries.clone());
    local.background.record_run(
        session,
        HistoryEntry {
            connection_id: connection.clone(),
            database_id: database.to_owned(),
            time: at.millis_since_epoch(),
            query,
            parameters,
            wildcards,
        },
        writing,
    );
}

// ----- the session's listings ------------------------------------------------------------------

/// What one connection's database listings told in this session.
#[derive(Clone, Debug, Default)]
pub(crate) struct Listings {
    /// Every database ID a listing of this session named.
    pub(crate) seen: BTreeSet<String>,
    /// The last complete listing: each database ID with FS-003's refusal, when it must not open.
    pub(crate) last: BTreeMap<String, Option<Unsupported>>,
    /// The edition the last complete listing told of each database (FS-003, FS-048).
    pub(crate) editions: BTreeMap<String, Edition>,
}

/// Whose listings: a connection, with the project it reached when it listed. An import can
/// replace a connection by one to another project under the same ID (LOC-041), and what one
/// project's listing said is never applied to another, also when an answer arrives after the
/// change.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ListingsOf {
    connection: RecordId,
    project: String,
    emulator: bool,
}

impl ListingsOf {
    /// The connection.
    pub(crate) const fn connection(&self) -> &RecordId {
        &self.connection
    }

    /// The listings of `record`'s connection as it is.
    pub(crate) fn of(record: &ConnectionRecord) -> Self {
        Self {
            connection: record.id.clone(),
            project: record.project_id.clone(),
            emulator: record.method == Method::Emulator,
        }
    }
}

/// Shows nothing of the connection or its project: identifiers (SEC-041).
impl std::fmt::Debug for ListingsOf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ListingsOf(<identifiers>)")
    }
}

/// The database listings of the session, per connection and project (CON-111, FS-003).
#[derive(Debug, Default)]
pub(crate) struct Session {
    listings: Mutex<BTreeMap<ListingsOf, Listings>>,
}

impl Session {
    /// Records the listing that named `listed`, with the edition it told of each (FS-048), and
    /// returns the IDs of the databases a listing of this session named that this one no longer
    /// names (CON-111).
    pub(crate) fn listed(
        &self,
        of: ListingsOf,
        listed: BTreeMap<String, Option<Unsupported>>,
        editions: BTreeMap<String, Edition>,
    ) -> Vec<String> {
        let mut all = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = all.entry(of).or_default();
        entry.seen.extend(listed.keys().cloned());
        let gone = entry
            .seen
            .iter()
            .filter(|id| !listed.contains_key(*id))
            .cloned()
            .collect();
        entry.last = listed;
        entry.editions = editions;
        gone
    }

    /// Forgets every listing of `connection`: it was removed, or replaced by an import.
    pub(crate) fn forget(&self, connection: &RecordId) {
        self.listings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|of, _| of.connection != *connection);
    }

    /// The edition of `database` as the last listing of this session told it; Standard when no
    /// listing named it (FS-004, FS-048).
    pub(crate) fn edition(&self, of: &ListingsOf, database: &str) -> Edition {
        self.listings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(of)
            .and_then(|listings| listings.editions.get(database).copied())
            .unwrap_or(Edition::Standard)
    }

    /// Whether the last complete listing of this session did not name `database` (CON-111). With no
    /// listing in this session nothing is known, and the answer is no.
    pub(crate) fn is_gone(&self, of: &ListingsOf, database: &str) -> bool {
        self.listings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(of)
            .is_some_and(|listings| !listings.last.contains_key(database))
    }

    /// FS-003's refusal of `database`, when the last listing judged that it must not open.
    pub(crate) fn refusal(&self, of: &ListingsOf, database: &str) -> Option<Unsupported> {
        self.listings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(of)
            .and_then(|listings| listings.last.get(database).cloned().flatten())
    }
}

// ----- the seam --------------------------------------------------------------------------------

/// The invocation's cancellation, as the runner asks it (ARC-037).
struct Watch(Context);

impl Cancellation for Watch {
    fn cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
}

/// Where the runner's waits before a retry go: the invocation's progress, as the retry waited
/// for out of the retries the setting allows (ARC-036, ARC-052).
struct Waits {
    context: Context,
    retries: u64,
}

impl RetryProgress for Waits {
    fn waiting(&self, wait: &RetryWait) {
        self.context.progress(Progress {
            done: u64::from(wait.retry),
            total: Some(self.retries),
            waiting: Some(Waiting {
                cause: wait.cause.category(),
                attempt: wait.retry.saturating_add(1),
                attempts: u32::try_from(self.retries)
                    .unwrap_or(u32::MAX)
                    .saturating_add(1),
                left: wait.left,
            }),
        });
    }
}

/// What a command needs to call `firecraft_clients::firestore` for one connection: made by
/// [`reach`].
pub(crate) struct Reach {
    context: Context,
    connection: RecordId,
    record: ConnectionRecord,
    project: ProjectId,
    destination: Destination,
    http: Box<dyn HttpClient>,
    clock: Arc<dyn Clock>,
    random: Arc<dyn Random>,
    settings: Settings,
    watch: Watch,
    waits: Waits,
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reach")
            .field("destination", &self.destination)
            .finish_non_exhaustive()
    }
}

/// Reaches the saved connection `connection` (its ID as a parameter gives it) for Firestore.
///
/// # Errors
///
/// The connection's ID or record (`connections.unknown`), the store's error, a connection that
/// cannot be used now ([`NOT_READY`]), a program without network ports, a project ID the clients
/// refuse, an emulator connection without a Firestore emulator ([`NO_EMULATOR`]), and
/// `connections.changed_meanwhile` for what was prepared for another place than the connection leads
/// to by now.
pub(crate) async fn reach(context: &Context, connection: &str) -> Result<Reach, Error> {
    let id = parse_id(connection)?;
    let net = context.local().net();
    let ports = network(net)?;
    let (held, settings) = {
        let mut slot = open(context).await?;
        let held = saved(&mut slot, &id)?;
        let (settings, _) = crate::commands::settings::load_or_unread(slot.store()?).await?;
        (held, settings)
    };
    // What says where it was prepared for is not sent elsewhere, a read included (LOC-041).
    if !context.given().fits(&held.record) {
        return Err(connection_changed());
    }
    if !usable(held.holding) {
        return Err(Error::new(Category::InvalidInput, NOT_READY));
    }
    let record = held.record;
    let project = ProjectId::parse(&record.project_id)?;
    let gate = net.gates.of(&id, record.request_concurrency);
    let (destination, http): (Destination, Box<dyn HttpClient>) =
        if record.method == Method::Emulator {
            let emulators = addresses(&record);
            let firestore = emulators
                .iter()
                .find(|(service, _)| *service == EmulatorService::Firestore)
                .map(|(_, address)| address.clone())
                .ok_or_else(|| Error::new(Category::Unsupported, NO_EMULATOR))?;
            (
                Destination::Emulator(firestore),
                Box::new(EmulatorJoined {
                    http: ports.http,
                    emulators,
                    gate: Some(gate),
                }),
            )
        } else {
            (
                Destination::Google,
                Box::new(Joined {
                    driver: (*net.driver).clone(),
                    http: ports.http,
                    connection: id.clone(),
                    access: record_access(&record),
                    quota: Quota::of(&record),
                    gate,
                    uses: Some(UseNote::of(net)),
                    scope: scope_of(&record),
                }),
            )
        };
    let retries = u64::from(settings.retry_attempts.get().saturating_sub(1));
    Ok(Reach {
        context: context.clone(),
        connection: id,
        record,
        project,
        destination,
        http,
        clock: Arc::clone(&context.ports().clock),
        random: context.local().random()?,
        settings,
        watch: Watch(context.clone()),
        waits: Waits {
            context: context.clone(),
            retries,
        },
    })
}

impl Reach {
    /// The runner every request goes through (ARC-052, ARC-053), with the setting
    /// `network.retry_attempts`, the invocation's cancellation and its progress.
    pub(crate) fn retrier(&self) -> Retrier<'_> {
        Retrier {
            http: &*self.http,
            clock: &*self.clock,
            random: &*self.random,
            attempts: self.attempts(),
            cancellation: &self.watch,
            progress: &self.waits,
        }
    }

    /// The setting `network.retry_attempts`.
    pub(crate) const fn attempts(&self) -> RetryAttempts {
        self.settings.retry_attempts
    }

    /// The settings read when the connection was reached.
    pub(crate) const fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The connection's ID.
    pub(crate) const fn connection(&self) -> &RecordId {
        &self.connection
    }

    /// The connection's record.
    pub(crate) const fn record(&self) -> &ConnectionRecord {
        &self.record
    }

    /// Whose listings of the session are this connection's ([`Session`]).
    pub(crate) fn listings(&self) -> ListingsOf {
        ListingsOf::of(&self.record)
    }

    /// The project.
    pub(crate) const fn project(&self) -> &ProjectId {
        &self.project
    }

    /// Where the connection's databases are served.
    pub(crate) const fn destination(&self) -> &Destination {
        &self.destination
    }

    /// Whether the connection is an emulator's.
    pub(crate) const fn is_emulator(&self) -> bool {
        self.destination.is_emulator()
    }

    /// The database IDs added to the connection by hand (CON-104), in the record's order.
    pub(crate) fn added_databases(&self) -> Vec<String> {
        self.record
            .added_resources
            .iter()
            .filter(|resource| resource.kind == ResourceKind::FirestoreDatabase)
            .map(|resource| resource.name.clone())
            .collect()
    }

    /// The database `id`, the connection's default database when `None`: checked against KC-522
    /// (FS-004) and refused when the session's last listing judged that it must not open (FS-003),
    /// before anything is sent.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with `firestore.database_id_invalid` and the fact `rule`; `Unsupported`
    /// with `firestore.database_unsupported`.
    pub(crate) fn database(&self, id: Option<&str>) -> Result<FirestoreDatabase, Error> {
        let id = id.unwrap_or(&self.record.default_database);
        let database = FirestoreDatabase::new(&self.project, id, self.destination.clone())?;
        if let Some(refusal) = self
            .context
            .local()
            .net()
            .firestore
            .refusal(&self.listings(), id)
        {
            return Err(refusal.error());
        }
        Ok(database)
    }

    /// Reports `counts` of a call on `database` that named `path` to the meter (FS-140).
    pub(crate) fn report(&self, database: &str, path: PathKey, counts: &Counts) {
        self.report_figures(database, path, &Figures::of_counts(counts));
    }

    /// Reports `figures` of a call on `database` that named `path` to the meter.
    pub(crate) fn report_figures(&self, database: &str, path: PathKey, figures: &Figures) {
        let caused = Caused {
            connection: self.connection.as_str().to_owned(),
            database: database.to_owned(),
            service: Service::Firestore,
            emulator: self.is_emulator(),
            tab: self.context.tab().cloned(),
            source: Source::of(self.context.caller()),
            path,
        };
        self.context.local().net().meter.report(&caused, figures);
    }

    /// The error of a call that failed: a `NotFound` refusal of a data request is the database's
    /// absence (FS-004), every other failure its own error.
    pub(crate) fn failed(error: &FirestoreError) -> Error {
        let failure = error.error();
        match error.refusal() {
            Some(refusal) if failure.category() == Category::NotFound => {
                Error::new(Category::NotFound, DATABASE_NOT_FOUND)
                    .with_fact(text!("request"), refusal.request().name())
            }
            _ => failure,
        }
    }
}

/// Reports what a read of documents had received when its command was dropped, as a cancelled one
/// is where it waits (FS-140): at least that much was read, since the answer had not ended.
pub(crate) struct CountOnDrop<'a> {
    reach: &'a Reach,
    database: &'a str,
    path: PathKey,
    watch: &'a ReadWatch,
    ended: bool,
}

impl<'a> CountOnDrop<'a> {
    pub(crate) const fn new(
        reach: &'a Reach,
        database: &'a str,
        path: PathKey,
        watch: &'a ReadWatch,
    ) -> Self {
        Self {
            reach,
            database,
            path,
            watch,
            ended: false,
        }
    }

    /// The read ended: its own counts are reported.
    pub(crate) const fn ended(&mut self) {
        self.ended = true;
    }
}

impl Drop for CountOnDrop<'_> {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        let counts = self.watch.counts();
        if counts != Counts::default() {
            let figures = Figures {
                at_least: true,
                ..Figures::of_counts(&counts)
            };
            self.reach
                .report_figures(self.database, self.path.clone(), &figures);
        }
    }
}

/// A page token given back by the caller.
pub(crate) fn token(given: Option<&String>) -> Option<PageToken> {
    given.map(|token| PageToken::new(token.clone()))
}

/// The path key of a collection or document path, for the meter (PRD-052).
pub(crate) fn path_key(segments: &[String]) -> PathKey {
    PathKey::Path(segments.join("/"))
}
