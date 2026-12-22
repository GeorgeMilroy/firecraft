//! The records of the `usage_history` family (spec 004, section 2; PRD-051, PRD-052), at schema
//! version 1, and the operations its users call.
//!
//! A record holds one day's counts of one connection, service and resource, broken down by
//! source and by path, those of an emulator apart. It is found by those four parts, framed as section 2 says. It holds
//! identifiers only; no `Debug` form shows a path.

use std::fmt;

use firecraft_model::Error;
use serde::{Deserialize, Serialize};

use crate::family::{Family, FamilySpec, USAGE_HISTORY};
use crate::queries::framed;
use crate::records::RecordId;
use crate::store::{Change, Found, RecordKey, Store};
use crate::workspace::Service;

/// Where a request came from (PRD-052).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// An interactive action in the interface or the CLI.
    Interactive,
    /// A job, from M3.
    Job,
    /// A script or the automation interface, from M9.
    Script,
}

/// The counts of one source and one path of a day, of an emulator or of a real project
/// (PRD-051, PRD-052, FS-144).
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageCount {
    /// The source.
    pub source: Source,
    /// The path the requests named; `None` for "other paths", where those beyond the first
    /// 1,000 of the day are counted together.
    pub path: Option<String>,
    /// Whether `path` is the collection ID of a collection-group query, which is another path
    /// than a root collection of the same ID.
    pub group: bool,
    /// Whether the connection was an emulator's when the requests were made (FS-144): a
    /// connection can become another's by an import, and what was counted before stays what it
    /// was.
    pub emulator: bool,
    /// Documents read.
    pub reads: u64,
    /// Documents written.
    pub writes: u64,
    /// Documents deleted.
    pub deletes: u64,
    /// Bytes.
    pub bytes: u64,
}

impl fmt::Debug for UsageCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsageCount")
            .field("source", &self.source)
            .field("other_paths", &self.path.is_none())
            .field("group", &self.group)
            .field("emulator", &self.emulator)
            .field("reads", &self.reads)
            .field("writes", &self.writes)
            .field("deletes", &self.deletes)
            .field("bytes", &self.bytes)
            .finish()
    }
}

/// A record of the `usage_history` family (PRD-051): one day's counts.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UsageDay {
    /// The connection's ID.
    pub connection_id: RecordId,
    /// The service.
    pub service: Service,
    /// The database ID, instance host or bucket name; empty where the count belongs to no one
    /// resource.
    pub resource: String,
    /// The day as `YYYY-MM-DD` in the time zone of `appearance.time_zone` (PRD-051).
    pub day: String,
    /// The counts, by source and path, those of an emulator apart (FS-144).
    pub counts: Vec<UsageCount>,
}

impl fmt::Debug for UsageDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsageDay")
            .field("connection_id", &self.connection_id)
            .field("service", &self.service)
            .field("day", &self.day)
            .field("counts", &self.counts.len())
            .finish_non_exhaustive()
    }
}

impl UsageDay {
    /// Its natural key: the connection's ID, the service, the resource and the day (spec 004,
    /// section 2).
    ///
    /// # Errors
    ///
    /// [`crate::errors::KEY_TOO_LONG`] for a part that cannot be framed.
    pub fn record_key(&self) -> Result<RecordKey, Error> {
        framed(&[
            self.connection_id.as_str().as_bytes(),
            self.service.as_str().as_bytes(),
            self.resource.as_bytes(),
            self.day.as_bytes(),
        ])
    }
}

/// The `usage_history` family.
#[derive(Debug)]
pub enum UsageHistory {}

impl Family for UsageHistory {
    const SPEC: FamilySpec = USAGE_HISTORY;
    type Record = UsageDay;
}

/// The day's record of `day`'s connection, service, resource and day, if one is kept.
///
/// # Errors
///
/// [`crate::errors::KEY_TOO_LONG`]; or the store's error.
pub async fn usage_day(store: &Store, day: &UsageDay) -> Result<Option<UsageDay>, Error> {
    Ok(match store.get::<UsageHistory>(&day.record_key()?).await? {
        Found::Present(found) => Some(found),
        Found::Missing | Found::Unreadable(_) => None,
    })
}

/// Saves `days`, each replacing the record of its connection, service, resource and day, in
/// one batch: the writer of PRD-051 adds its counts to what it read and saves the sums.
///
/// # Errors
///
/// [`crate::errors::KEY_TOO_LONG`]; or the store's error.
pub async fn save_days(store: &mut Store, days: Vec<UsageDay>) -> Result<(), Error> {
    let mut changes = Vec::with_capacity(days.len());
    for day in days {
        changes.push(Change::Put(day.record_key()?, day));
    }
    store.write::<UsageHistory>(changes).await
}
