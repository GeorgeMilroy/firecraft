//! Every write: one `commit` of typed writes (FS-087, JOB-261), `POST …/documents:commit`.
//!
//! - An update writes the document's fields, with an `updateMask` of the changed field paths
//!   written by the model's `FieldPath` (KC-480, FS-084), or with none to overwrite the document
//!   (KC-477); a delete names the document. Each carries its precondition in `currentDocument`
//!   ([`Precondition`], KC-476): never in the address, which the emulator reads as 0 (KC-546).
//!   No field transform is sent in M2.
//! - The commit is sent with `Retrier::change`, its idempotence computed here from the shapes of
//!   the same writes it sends ([`write_shapes`], ARC-053), so that the two cannot disagree.
//! - The result is one of three outcomes the caller cannot confuse ([`CommitOutcome`], JOB-260):
//!   applied, with the commit time and each write's update time (KC-571); not applied, with the
//!   error, a refused precondition among them (KC-478, KC-541); or unknown, when an attempt went
//!   unanswered, whatever a later attempt answered, which the caller settles by reading.

use std::fmt;

use firecraft_model::firestore::{DocumentPath, FieldPath, Map, Timestamp};
use firecraft_model::json::{self, Style};
use firecraft_model::{Error, MonotonicTime, text};
use firecraft_ports::{HttpRequest, Method};

use super::address::{Target, address};
use super::wire::{read_timestamp, write_fields, write_timestamp};
use super::{
    COMMIT_ANSWER_LIMIT, Counts, FirestoreDatabase, FirestoreError, PlaceStep, read_object,
    unreadable,
};
use crate::request::Request;
use crate::retry::{
    Change, DocumentId, Retrier, WriteOperation, WritePrecondition, WriteShape, commit_idempotence,
};

/// A write's precondition, in its `currentDocument` (KC-476).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Precondition {
    /// None: only the restore anyway of an undo is sent so (FS-088, JOB-132).
    None,
    /// `exists: true`: never retried (ARC-053).
    Exists,
    /// `exists: false`: a create under an ID given in the write (FS-080).
    Missing,
    /// `updateTime`: the version read (FS-088, FS-091, FS-216).
    UpdateTime(Timestamp),
}

/// Names the kind only: an update time is the document's data.
impl fmt::Debug for Precondition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Exists => "Exists",
            Self::Missing => "Missing",
            Self::UpdateTime(_) => "UpdateTime",
        })
    }
}

/// One write of a commit.
#[derive(Clone, PartialEq, Eq)]
pub enum Write {
    /// Sets the document's fields: those of `mask` only when there is one (a masked field absent
    /// from `fields` is removed), the whole document when there is none (KC-477).
    Update {
        /// The document.
        path: DocumentPath,
        /// The fields written.
        fields: Map,
        /// The field paths changed, or `None` to overwrite the document.
        mask: Option<Vec<FieldPath>>,
        /// The precondition.
        precondition: Precondition,
    },
    /// Deletes the document.
    Delete {
        /// The document.
        path: DocumentPath,
        /// The precondition.
        precondition: Precondition,
    },
}

impl Write {
    /// The document written.
    #[must_use]
    pub const fn path(&self) -> &DocumentPath {
        match self {
            Self::Update { path, .. } | Self::Delete { path, .. } => path,
        }
    }

    /// The precondition.
    #[must_use]
    pub const fn precondition(&self) -> Precondition {
        match self {
            Self::Update { precondition, .. } | Self::Delete { precondition, .. } => *precondition,
        }
    }

    /// Whether the write deletes.
    #[must_use]
    pub const fn is_delete(&self) -> bool {
        matches!(self, Self::Delete { .. })
    }

    /// The shape that decides whether it may be retried (ARC-053). Every write names its
    /// document, so none is created under an ID the server chooses, and none holds a field
    /// transform in M2.
    #[must_use]
    pub const fn shape(&self) -> WriteShape {
        WriteShape {
            operation: if self.is_delete() {
                WriteOperation::Delete
            } else {
                WriteOperation::Update
            },
            document: DocumentId::Given,
            precondition: match self.precondition() {
                Precondition::None => WritePrecondition::None,
                Precondition::Exists => WritePrecondition::Exists,
                Precondition::Missing => WritePrecondition::Missing,
                Precondition::UpdateTime(_) => WritePrecondition::UpdateTime,
            },
            field_transforms: false,
        }
    }
}

/// Names the kind, the precondition and the size only: the rest is the document's data.
impl fmt::Debug for Write {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Update {
                fields,
                mask,
                precondition,
                ..
            } => f
                .debug_struct("Update")
                .field("fields", &fields.len())
                .field("mask", &mask.as_ref().map(Vec::len))
                .field("precondition", precondition)
                .finish_non_exhaustive(),
            Self::Delete { precondition, .. } => f
                .debug_struct("Delete")
                .field("precondition", precondition)
                .finish_non_exhaustive(),
        }
    }
}

/// The shapes of `writes`, from which a commit's idempotence is computed (ARC-053).
#[must_use]
pub fn write_shapes(writes: &[Write]) -> Vec<WriteShape> {
    writes.iter().map(Write::shape).collect()
}

/// An applied commit.
#[derive(Clone, PartialEq, Eq)]
pub struct Committed {
    /// The commit's time.
    pub commit_time: Timestamp,
    /// Each write's update time, in the order of the writes: the document's new update time
    /// (KC-571); `None` where the answer gives none, as for a delete.
    pub update_times: Vec<Option<Timestamp>>,
    /// The writes and deletes, as the answer confirms them (FS-141).
    pub counts: Counts,
}

impl fmt::Debug for Committed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Committed")
            .field("writes", &self.update_times.len())
            .field("counts", &self.counts)
            .finish_non_exhaustive()
    }
}

/// How a commit ended (JOB-260).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitOutcome {
    /// Applied: the answer gave the commit time and every write's result.
    Applied(Committed),
    /// Not applied: nothing was sent, or every attempt was answered and the last was refused or
    /// failed. Its counts hold the refused writes apart (FS-141).
    NotApplied(FirestoreError, Counts),
    /// Unknown: an attempt went unanswered (ARC-052), so the commit may have been applied,
    /// whatever a later attempt answered; or the commit was answered as a success whose answer
    /// could not be read. The caller settles it by reading (JOB-260); never "failed".
    Unknown(FirestoreError, Counts),
}

impl CommitOutcome {
    /// What the outcome counts for the meter.
    #[must_use]
    pub const fn counts(&self) -> Counts {
        match self {
            Self::Applied(committed) => committed.counts,
            Self::NotApplied(_, counts) | Self::Unknown(_, counts) => *counts,
        }
    }
}

/// The request of the commit of `writes` to `database`.
///
/// # Errors
///
/// The address's ([`super::address`]).
pub fn commit_request(
    database: &FirestoreDatabase,
    writes: &[Write],
) -> Result<HttpRequest, Error> {
    let body = json::Value::Object(vec![(
        "writes".to_owned(),
        json::Value::Array(
            writes
                .iter()
                .map(|write| write_json(database, write))
                .collect(),
        ),
    )]);
    Ok(
        address(Method::Post, Target::Root(database, ":commit"), &[])?
            .with_header("content-type", "application/json")?
            .with_body(json::write(&body, Style::Compact).into_bytes()),
    )
}

/// One write's JSON.
fn write_json(database: &FirestoreDatabase, write: &Write) -> json::Value {
    let name = database.name().resource_name(&write.path().to_any());
    let mut members = match write {
        Write::Update { fields, mask, .. } => {
            let mut members = vec![(
                "update".to_owned(),
                json::Value::Object(vec![
                    ("name".to_owned(), json::Value::String(name)),
                    ("fields".to_owned(), write_fields(fields)),
                ]),
            )];
            if let Some(mask) = mask {
                let paths = mask
                    .iter()
                    .map(|path| json::Value::String(path.format()))
                    .collect();
                members.push((
                    "updateMask".to_owned(),
                    json::Value::Object(vec![("fieldPaths".to_owned(), json::Value::Array(paths))]),
                ));
            }
            members
        }
        Write::Delete { .. } => vec![("delete".to_owned(), json::Value::String(name))],
    };
    let current = match write.precondition() {
        Precondition::None => None,
        Precondition::Exists => Some(("exists", json::Value::Bool(true))),
        Precondition::Missing => Some(("exists", json::Value::Bool(false))),
        Precondition::UpdateTime(time) => Some(("updateTime", write_timestamp(time))),
    };
    if let Some((name, value)) = current {
        members.push((
            "currentDocument".to_owned(),
            json::Value::Object(vec![(name.to_owned(), value)]),
        ));
    }
    json::Value::Object(members)
}

/// What `writes` count when they were refused, or when their outcome is unknown.
fn items(writes: &[Write]) -> u64 {
    u64::try_from(writes.len()).unwrap_or(u64::MAX)
}

/// Sends the commit of `writes` to `database`, whose first attempt must start by `start_by`
/// (30 seconds after the time its activity entry records, ARC-052).
pub async fn commit(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    writes: &[Write],
    start_by: MonotonicTime,
) -> CommitOutcome {
    let request = Request::FirestoreCommit;
    let built = match commit_request(database, writes) {
        Ok(built) => built,
        Err(error) => {
            return CommitOutcome::NotApplied(FirestoreError::NotSent(error), Counts::default());
        }
    };
    let change = Change {
        idempotence: commit_idempotence(&write_shapes(writes)),
        start_by,
    };
    match runner
        .change(request, built, COMMIT_ANSWER_LIMIT, change)
        .await
    {
        Ok(answered) => match read_answer(&answered.body, writes) {
            Ok(committed) => CommitOutcome::Applied(committed),
            // Answered as applied, but what it applied cannot be read: settled by reading.
            Err(error) => CommitOutcome::Unknown(
                error,
                Counts {
                    unknown: items(writes),
                    ..Counts::default()
                },
            ),
        },
        Err(failure) if failure.outcome_unknown() => CommitOutcome::Unknown(
            FirestoreError::Failed(failure),
            Counts {
                unknown: items(writes),
                ..Counts::default()
            },
        ),
        Err(failure) => {
            // A commit that never left wrote nothing and is not counted.
            let failed = if failure.attempts() == 0 {
                0
            } else {
                items(writes)
            };
            CommitOutcome::NotApplied(
                FirestoreError::Failed(failure),
                Counts {
                    failed,
                    ..Counts::default()
                },
            )
        }
    }
}

/// The applied commit in `body`: `commitTime`, and one `writeResults` entry per write.
pub(crate) fn read_answer(body: &[u8], writes: &[Write]) -> Result<Committed, FirestoreError> {
    let request = Request::FirestoreCommit;
    let answer = read_object(request, body, COMMIT_ANSWER_LIMIT)?;
    let commit_time = answer
        .get("commitTime")
        .and_then(read_timestamp)
        .ok_or_else(|| unreadable(request, text!("commit_time_invalid"), Vec::new()))?;
    let results = match answer.get("writeResults") {
        None => &[][..],
        Some(json::Value::Array(results)) => results.as_slice(),
        Some(_) => {
            return Err(unreadable(
                request,
                text!("write_results_invalid"),
                Vec::new(),
            ));
        }
    };
    if results.len() != writes.len() {
        return Err(unreadable(
            request,
            text!("write_results_count"),
            Vec::new(),
        ));
    }
    let mut update_times = Vec::with_capacity(results.len());
    for (index, result) in results.iter().enumerate() {
        if !result.is_object() {
            return Err(unreadable(
                request,
                text!("write_result_invalid"),
                vec![PlaceStep::Entry(index)],
            ));
        }
        let time = match result.get("updateTime") {
            None | Some(json::Value::Null) => None,
            Some(time) => Some(read_timestamp(time).ok_or_else(|| {
                unreadable(
                    request,
                    text!("update_time_invalid"),
                    vec![PlaceStep::Entry(index)],
                )
            })?),
        };
        update_times.push(time);
    }
    let deletes =
        u64::try_from(writes.iter().filter(|write| write.is_delete()).count()).unwrap_or(u64::MAX);
    Ok(Committed {
        commit_time,
        update_times,
        counts: Counts {
            writes: items(writes).saturating_sub(deletes),
            deletes,
            ..Counts::default()
        },
    })
}
