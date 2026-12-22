//! The records of the `saved_queries`, `query_history` and `known_names` families (spec 004,
//! section 2; FS-055, FS-056, FS-303, UX-026), at schema version 1, and the operations their
//! users call.
//!
//! A saved query is found by its ID, the history is read in the order the queries were run, and
//! a known name by its connection, database and path, framed as section 2 says
//! ([`crate::layout::natural_key`]). A saved query and a history entry may hold literal values
//! of remote data (spec 004 marks them **Possibly**); a known name holds identifiers only. No
//! `Debug` form here shows a name, a path or a query (SEC-040, SEC-091). A query and a value are
//! kept as their JSON text, as the model's writer writes it, so that every number keeps its
//! exact token.

use std::collections::BTreeMap;
use std::fmt;

use firecraft_model::{Category, Error};
use serde::{Deserialize, Serialize};

use crate::errors::KEY_TOO_LONG;
use crate::family::{Family, FamilySpec, KNOWN_NAMES, QUERY_HISTORY, SAVED_QUERIES};
use crate::layout::natural_key;
use crate::records::RecordId;
use crate::store::{Change, Found, RecordKey, Store};

/// The record key of the parts `parts`, framed as spec 004, section 2 says.
pub(crate) fn framed(parts: &[&[u8]]) -> Result<RecordKey, Error> {
    natural_key(parts)
        .map(RecordKey::Natural)
        .ok_or_else(|| Error::new(Category::InvalidInput, KEY_TOO_LONG))
}

/// One database of one connection, for a saved query whose scope is a set of databases
/// (FS-212).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DatabaseRef {
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The project the connection had when the entry was saved, so that a database of another
    /// project is never taken for this one, and an entry whose connection is gone still says
    /// which project it was for (FS-212); left out of the record when it is not known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_id: String,
    /// The database ID.
    pub database_id: String,
}

/// Where a saved query runs (FS-056).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum QueryScope {
    /// One connection, by its ID.
    Connection(RecordId),
    /// A chosen set of databases across connections (FS-212).
    Databases(Vec<DatabaseRef>),
    /// Every connection, on the database of the tab it is run in.
    All,
}

/// What a saved query reads (FS-056).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum QueryTarget {
    /// A collection pattern, the resource pattern of spec 006, section 8, such as
    /// `users/{uid}/orders`.
    Pattern(String),
    /// A collection group, by its collection ID.
    CollectionGroup(String),
}

/// A record of the `saved_queries` family (FS-056).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedQuery {
    /// Its ID, the record's natural key (LOC-068).
    pub id: RecordId,
    /// Its name, unique among the saved queries of its scope.
    pub name: String,
    /// The folder the user keeps it in, the names of the folders joined by `/`; left out of the
    /// record when it is in none. A folder is only this name: one that holds no query is no
    /// more.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// Its scope.
    pub scope: QueryScope,
    /// Its target.
    pub target: QueryTarget,
    /// The query JSON of FS-303, as its text.
    pub query: String,
}

impl fmt::Debug for SavedQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedQuery")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// A record of the `query_history` family (FS-055): one run of a query, without its results
/// (SEC-091).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HistoryEntry {
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The database ID.
    pub database_id: String,
    /// When it was run, in milliseconds since the Unix epoch; a run equal to the newest entry
    /// of its connection and database updates this instead of adding an entry.
    pub time: i64,
    /// The query JSON of FS-303, as its text.
    pub query: String,
    /// The parameter values given, by the parameter's name, each as the text of its REST JSON
    /// (FS-057).
    pub parameters: BTreeMap<String, String>,
    /// The values given for the wildcard segments of its pattern, by the wildcard's name
    /// (FS-057).
    pub wildcards: BTreeMap<String, String>,
}

impl fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("connection_id", &self.connection_id)
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

impl HistoryEntry {
    /// Whether `other` is the same run: its connection, database, query JSON, parameter values
    /// and wildcard values are equal (FS-055).
    #[must_use]
    pub fn same_run(&self, other: &Self) -> bool {
        self.connection_id == other.connection_id
            && self.database_id == other.database_id
            && self.query == other.query
            && self.parameters == other.parameters
            && self.wildcards == other.wildcards
    }
}

/// A record of the `known_names` family (UX-026, FS-001, FS-005): a name seen, for completion.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KnownName {
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The database ID.
    pub database_id: String,
    /// The path of the name seen, its segments joined by `/`: empty for the database's own name,
    /// a collection's path for a collection.
    pub path: String,
    /// When it was last seen, in milliseconds since the Unix epoch: it is kept for
    /// `retention.known_names_days` after that (LOC-032).
    pub last_seen: i64,
}

impl fmt::Debug for KnownName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KnownName")
            .field("connection_id", &self.connection_id)
            .field("last_seen", &self.last_seen)
            .finish_non_exhaustive()
    }
}

impl KnownName {
    /// Its natural key: the connection's ID, the database ID and the path (spec 004, section 2).
    ///
    /// # Errors
    ///
    /// [`KEY_TOO_LONG`] for a part that cannot be framed.
    pub fn record_key(&self) -> Result<RecordKey, Error> {
        framed(&[
            self.connection_id.as_str().as_bytes(),
            self.database_id.as_bytes(),
            self.path.as_bytes(),
        ])
    }
}

/// The `saved_queries` family.
#[derive(Debug)]
pub enum SavedQueries {}

impl Family for SavedQueries {
    const SPEC: FamilySpec = SAVED_QUERIES;
    type Record = SavedQuery;
}

/// The `query_history` family.
#[derive(Debug)]
pub enum QueryHistory {}

impl Family for QueryHistory {
    const SPEC: FamilySpec = QUERY_HISTORY;
    type Record = HistoryEntry;
}

/// The `known_names` family.
#[derive(Debug)]
pub enum KnownNames {}

impl Family for KnownNames {
    const SPEC: FamilySpec = KNOWN_NAMES;
    type Record = KnownName;
}

/// Saves `query`, replacing a saved query of the same ID.
///
/// # Errors
///
/// The store's error.
pub async fn save_query(store: &mut Store, query: SavedQuery) -> Result<(), Error> {
    store
        .write::<SavedQueries>(vec![Change::Put(query.id.record_key(), query)])
        .await
}

/// Deletes the saved query `id`, if it is saved.
///
/// # Errors
///
/// The store's error.
pub async fn delete_query(store: &mut Store, id: &RecordId) -> Result<(), Error> {
    store
        .write::<SavedQueries>(vec![Change::Delete(id.record_key())])
        .await
}

/// Records a run (FS-055): when it is the same run as the newest entry of its connection and
/// database, that entry's time is updated instead of an entry being added. Returns the entry's
/// sequence number, which a tab of the workspace session names (UX-024).
///
/// # Errors
///
/// The store's error.
pub async fn record_run(store: &mut Store, run: HistoryEntry) -> Result<u64, Error> {
    let newest = store
        .list::<QueryHistory>()
        .await?
        .records
        .into_iter()
        .rev()
        .find(|listed| {
            listed.record.connection_id == run.connection_id
                && listed.record.database_id == run.database_id
        });
    if let Some(newest) = newest
        && let Some(number) = newest.sequence
        && newest.record.same_run(&run)
    {
        let mut entry = newest.record;
        entry.time = run.time;
        store
            .write::<QueryHistory>(vec![Change::Put(RecordKey::Sequence(number), entry)])
            .await?;
        return Ok(number);
    }
    store.append::<QueryHistory>(run).await
}

/// The history entry `number`, if it is kept.
///
/// # Errors
///
/// The store's error.
pub async fn history_entry(store: &Store, number: u64) -> Result<Option<HistoryEntry>, Error> {
    Ok(
        match store
            .get::<QueryHistory>(&RecordKey::Sequence(number))
            .await?
        {
            Found::Present(entry) => Some(entry),
            Found::Missing | Found::Unreadable(_) => None,
        },
    )
}

/// Writes that `names` were seen at their `last_seen` times (UX-026), in one batch.
///
/// # Errors
///
/// [`KEY_TOO_LONG`] for a name whose key cannot be framed; or the store's error.
pub async fn see_names(store: &mut Store, names: Vec<KnownName>) -> Result<(), Error> {
    let mut changes = Vec::with_capacity(names.len());
    for name in names {
        changes.push(Change::Put(name.record_key()?, name));
    }
    store.write::<KnownNames>(changes).await
}

/// The known names of one connection and database whose path begins with `prefix`, for
/// completion (UX-026), at most `limit` of them, in the order of their paths.
///
/// # Errors
///
/// The store's error.
pub async fn names_under(
    store: &Store,
    connection: &RecordId,
    database: &str,
    prefix: &str,
    limit: usize,
) -> Result<Vec<KnownName>, Error> {
    let mut names: Vec<KnownName> = store
        .list::<KnownNames>()
        .await?
        .records
        .into_iter()
        .map(|listed| listed.record)
        .filter(|name| {
            name.connection_id == *connection
                && name.database_id == database
                && name.path.starts_with(prefix)
        })
        .collect();
    names.sort_by(|a, b| a.path.cmp(&b.path));
    names.truncate(limit);
    Ok(names)
}
