//! Version 1 of the `connections` and `credentials` families, as M1 wrote them (`connections/v1`,
//! `credentials/v1`), and how version 2 reads them (LOC-021, LOC-070).
//!
//! A connection of version 1 is the record of version 2 without its six new members; reading it
//! gives each of them its default and changes nothing else. Every credential record of version 1
//! is valid at version 2 unchanged, but a service account key's holds no ID: the migration gives
//! it the ID of the connection that names it ([`crate::migrations`]).

use std::fmt;

use serde::{Deserialize, Serialize};

#[cfg(test)]
use super::Credentials;
use super::{
    ConnectionRecord, CredentialRecord, EmulatorHost, Environment, Method, RecordId, UserProject,
};
#[cfg(test)]
use crate::family::{Family, FamilySpec, Lookup};

/// A record of `connections/v1`, member for member as M1 declared it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConnectionRecordV1 {
    pub(crate) id: RecordId,
    pub(crate) name: String,
    pub(crate) project_id: String,
    pub(crate) method: Method,
    pub(crate) environment: Environment,
    pub(crate) read_only: bool,
    pub(crate) principal: Option<String>,
    pub(crate) credential: Option<RecordId>,
    pub(crate) user_project: UserProject,
    pub(crate) emulators: Vec<EmulatorHost>,
    pub(crate) principal_label: Option<String>,
    pub(crate) group: Option<String>,
    pub(crate) position: u32,
    pub(crate) colour: Option<u8>,
    pub(crate) notes: String,
    pub(crate) default_database: String,
    pub(crate) request_concurrency: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) added: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_used: Option<i64>,
}

impl fmt::Debug for ConnectionRecordV1 {
    // The ID alone: the rest names the user's projects and machines (SEC-041).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionRecordV1")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl From<ConnectionRecordV1> for ConnectionRecord {
    /// The members of version 1 as they were, and those of version 2 at their defaults: no
    /// number, empty lists, false (LOC-070).
    fn from(record: ConnectionRecordV1) -> Self {
        Self {
            id: record.id,
            name: record.name,
            project_id: record.project_id,
            method: record.method,
            environment: record.environment,
            read_only: record.read_only,
            principal: record.principal,
            credential: record.credential,
            user_project: record.user_project,
            emulators: record.emulators,
            principal_label: record.principal_label,
            group: record.group,
            position: record.position,
            colour: record.colour,
            notes: record.notes,
            default_database: record.default_database,
            request_concurrency: record.request_concurrency,
            project_number: None,
            added_resources: Vec::new(),
            resource_set: Vec::new(),
            read_only_resources: Vec::new(),
            skip_single_confirmation: false,
            automatic_counts: false,
            added: record.added,
            last_used: record.last_used,
        }
    }
}

/// The connection a plaintext of `connections/v1` holds, at version 2, or `None` if it is not
/// valid at version 1, a member of version 2 included (LOC-068).
pub(crate) fn connection(plaintext: &[u8]) -> Option<ConnectionRecord> {
    serde_json::from_slice::<ConnectionRecordV1>(plaintext)
        .ok()
        .map(ConnectionRecord::from)
}

/// The credential a plaintext of `credentials/v1` holds, or `None` if it is not valid at version
/// 1: a service account key that holds an ID, or a kind that version 1 does not have, is not
/// (LOC-068).
pub(crate) fn credential(plaintext: &[u8]) -> Option<CredentialRecord> {
    match serde_json::from_slice::<CredentialRecord>(plaintext).ok()? {
        CredentialRecord::ServiceAccountKey(key) if key.id.is_some() => None,
        CredentialRecord::ManualProxy(_) => None,
        record => Some(record),
    }
}

/// `connections/v1` as M1 declared it: what writes the fixture of version 1 again.
#[cfg(test)]
pub(crate) enum ConnectionsV1 {}

#[cfg(test)]
impl Family for ConnectionsV1 {
    const SPEC: FamilySpec = FamilySpec::new("connections", 1, Lookup::NaturalKey);
    type Record = ConnectionRecordV1;
}

/// `credentials/v1` as M1 declared it, written as version 2 writes a credential: its records are
/// those of version 2 that version 1 has (see [`credential`]).
#[cfg(test)]
pub(crate) enum CredentialsV1 {}

#[cfg(test)]
impl Family for CredentialsV1 {
    const SPEC: FamilySpec = FamilySpec::new("credentials", 1, Lookup::NaturalKey);
    type Record = CredentialRecord;

    fn decode(schema_version: u32, plaintext: &[u8]) -> Option<CredentialRecord> {
        (schema_version == 1)
            .then(|| credential(plaintext))
            .flatten()
    }

    fn encode(record: &CredentialRecord) -> Result<Vec<u8>, firecraft_model::Error> {
        Credentials::encode(record)
    }
}
