//! The typed client of Firestore's REST API (v1): the database listing, the IDs of collections,
//! the listing of paths without documents, every read of a document by its name and every write.
//!
//! # What it does and what it leaves to the engine
//!
//! Each method builds its request for one database ([`FirestoreDatabase`]) of a real project or
//! of an emulator, hands it to the [`Retrier`] it is given, which sends it through the
//! connection's `HttpClient` (the token, or the emulator's admin token, is attached there:
//! CON-032), and reads the answer into model types (`firecraft_model::firestore`). It registers
//! no command, writes no activity entry, applies no safety policy and counts nothing into the
//! meter: each result carries the [`Counts`] the meter needs (FS-140, FS-141, FS-142), and a
//! commit's result says whether it was applied, not applied, or is unknown (JOB-260).
//!
//! - [`list_databases`]: `projects.databases.list` (KC-011), real projects only (KC-526,
//!   FS-173). Each attribute of FS-001 is read as [`Attribute`]: a value FireCraft does not know
//!   is kept as not known, never an error.
//! - [`list_collection_ids`]: `listCollectionIds` at the root or under a document (KC-466,
//!   FS-005, FS-091), one page per call.
//! - [`list_documents`]: `documents.list` of a collection's documents (FS-006, FS-009, FS-011),
//!   one page per call, with its own `pageSize`, the page token, and no read time.
//! - [`list_with_missing`]: `documents.list` with `showMissing` (KC-110, FS-008), one page per
//!   call, always with its own `pageSize` (FS-009).
//! - [`batch_get`]: `batchGet` (KC-494): every read of a document by name, so that no document
//!   name is put into an address (FS-306). Missing documents are reported, in the order asked.
//! - [`commit`]: `commit` of typed writes ([`Write`]), each with its precondition (FS-087,
//!   FS-088, FS-080, FS-091, FS-216), retried only as ARC-053 allows.
//!
//! - [`run_query`]: one page of `runQuery` (KC-033, KC-468), sent as the query model prepared
//!   it, each document handed on as its message is read (FS-052), one that cannot be read as a
//!   count (SEC-061); [`run_aggregation`]: one to
//!   five aggregations of `runAggregationQuery` (KC-460), each result typed (FS-047).
//!
//! # Addresses
//!
//! One function, [`address::address`], builds every address: the API's root on
//! `firestore.googleapis.com` or the emulator's address, the database, and the path of a
//! document or collection with every byte of each ID percent-encoded but the ASCII letters,
//! digits and `-._~` (FS-306). A name in a body is sent unencoded. An address the destination
//! would not serve is refused before anything is sent ([`ADDRESS_TOO_LONG`]).
//!
//! # Values
//!
//! [`wire`], the model's converter, reads and writes the REST JSON of a value (KC-035, KC-483,
//! KC-531), through `firecraft_model::json` so that no number is rounded. A value FireCraft does not edit
//! (FS-094) reads and writes back to a value equal to it (JOB-040).
//!
//! # Answers
//!
//! An answer that carries documents is read as it arrives and refused once it passes 64 MiB;
//! one of the database listing, `listCollectionIds`, `runAggregationQuery` or `commit` is refused
//! above 1 MiB; none is read deeper than 200 levels of JSON or with a value deeper than 64
//! (SEC-061). A member FireCraft does not know, in a document, a page of a listing, a message of
//! a stream or the result of a write, is passed over, since Google may add one at any time; a
//! value is held to KC-035, and one with no type member, more than one, or one FireCraft does
//! not know is refused with its place. An answer that names a document outside the database
//! asked or, for a listing, outside the collection asked, is refused whole (FS-306).
//!
//! # Errors
//!
//! A refusal is read by [`crate::refusal`] into the categories of ARC-050 (ARC-051), an error
//! message inside a streamed answer too (KC-468); an answer that is not what the API documents
//! fails as `clients.answer_unexpected`, with the rule it breaks and where, never a name or a
//! value of the answer (SEC-091, ARC-081).

pub mod address;
mod batch_get;
mod collections;
mod commit;
mod databases;
mod listing;
mod query;
mod stream;
mod watch;

/// The REST JSON of a value, both ways: the model's one converter
/// ([`firecraft_model::firestore::rest`]), which the query JSON uses too.
pub use firecraft_model::firestore::rest as wire;

#[cfg(test)]
mod golden;
#[cfg(test)]
mod support;
#[cfg(test)]
mod tests;

use std::fmt;
use std::num::NonZeroU32;

use firecraft_model::firestore::{DatabaseName, check_database_id};
use firecraft_model::json::{self, Limits, ReadError};
use firecraft_model::{Category, Error, ErrorCode, StaticText, error_code, text};

pub use address::{
    ADDRESS_INVALID, ADDRESS_TOO_LONG, EMULATOR_REQUEST_LINE_LIMIT, EMULATOR_REQUESTS, encode_id,
};
pub use batch_get::{BatchGot, batch_get, batch_get_request, batch_get_watched};
pub use collections::{CollectionIdsPage, list_collection_ids, list_collection_ids_request};
pub use commit::{
    CommitOutcome, Committed, Precondition, Write, commit, commit_request, write_shapes,
};
pub use databases::{
    Attribute, DATABASE_LIST_UNSUPPORTED, DataAccess, DatabaseListing, DatabaseMode,
    ListedDatabase, PointInTimeRecovery, list_databases, list_databases_request,
};
pub use firecraft_model::firestore::MAX_VALUE_DEPTH;
pub use listing::{
    DocumentsPage, Entry, Listing, list_documents, list_documents_request, list_watched,
    list_with_missing, list_with_missing_request,
};
pub use query::{
    AGGREGATION_ANSWER_LIMIT, AggregateResult, AggregateValue, Aggregated, Arrival, PARENT_INVALID,
    QueryFailure, QueryPage, run_aggregation, run_aggregation_request, run_query,
    run_query_request, structured_query_json,
};
pub use watch::ReadWatch;
pub use wire::{PlaceStep, WireError, WireRule};

use crate::emulators::address::EmulatorAddress;
use crate::request::{ProjectId, Request};
use crate::retry::Failure;

/// The most bytes of an answer that carries documents (`batchGet`, `documents.list`,
/// `runQuery`): 64 MiB, as SEC-061 gives it from M2. The answer is read as it arrives and
/// refused once it has passed the limit, or before a byte is read when it announces more.
pub const DOCUMENTS_ANSWER_LIMIT: usize = 64 * 1024 * 1024;

/// The most bytes of an answer of the database listing or of `listCollectionIds`: 1 MiB
/// (SEC-061).
pub const LISTING_ANSWER_LIMIT: usize = 1024 * 1024;

/// The most bytes of a commit's answer: 1 MiB (SEC-061).
pub const COMMIT_ANSWER_LIMIT: usize = 1024 * 1024;

/// The page size of the navigator's collection listing (FS-005).
pub const COLLECTION_PAGE_SIZE: NonZeroU32 = match NonZeroU32::new(100) {
    Some(size) => size,
    None => NonZeroU32::MIN,
};

/// The page size of the check for subcollections before a delete (FS-091).
pub const SUBCOLLECTION_CHECK_PAGE_SIZE: NonZeroU32 = NonZeroU32::MIN;

/// The deepest JSON an answer may be: 200 levels (SEC-061). Each level of value is three levels
/// of JSON (the value, `mapValue` or `arrayValue`, `fields` or `values`), which leaves eight for
/// the answer's own shape.
pub(crate) const MAX_JSON_DEPTH: usize = 3 * MAX_VALUE_DEPTH + 8;

/// The code of an invalid database ID (FS-004).
pub const DATABASE_ID_INVALID: ErrorCode = error_code!("firestore.database_id_invalid");

/// Where a database is served.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// A database of a real project, on `firestore.googleapis.com`.
    Google,
    /// A database of the Firestore emulator at this address: the one the connection holds.
    Emulator(EmulatorAddress),
}

impl Destination {
    /// Whether this is an emulator.
    #[must_use]
    pub const fn is_emulator(&self) -> bool {
        matches!(self, Self::Emulator(_))
    }
}

/// A database as the client addresses it: its name and where it is served. The destination
/// comes from the connection, never from a URL.
#[derive(Clone, PartialEq, Eq)]
pub struct FirestoreDatabase {
    name: DatabaseName,
    destination: Destination,
}

impl FirestoreDatabase {
    /// The database `database` of `project`, served at `destination`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with [`DATABASE_ID_INVALID`] and the fact `rule` when `database` is
    /// neither `(default)` nor an ID KC-522 allows (FS-004, FS-173): every ID that passes is
    /// written into an address as it is.
    pub fn new(
        project: &ProjectId,
        database: &str,
        destination: Destination,
    ) -> Result<Self, Error> {
        check_database_id(database).map_err(|rule| {
            Error::new(Category::InvalidInput, DATABASE_ID_INVALID)
                .with_fact(text!("rule"), rule.name())
        })?;
        let name = DatabaseName::new(project.as_str(), database).ok_or_else(|| {
            Error::new(Category::InvalidInput, DATABASE_ID_INVALID)
                .with_fact(text!("rule"), text!("database_id_character"))
        })?;
        Ok(Self { name, destination })
    }

    /// The database's name, `projects/{project}/databases/{database}`.
    #[must_use]
    pub const fn name(&self) -> &DatabaseName {
        &self.name
    }

    /// Where it is served.
    #[must_use]
    pub const fn destination(&self) -> &Destination {
        &self.destination
    }
}

/// Names neither the project nor the database (SEC-041).
impl fmt::Debug for FirestoreDatabase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirestoreDatabase")
            .field("destination", &self.destination)
            .finish_non_exhaustive()
    }
}

/// What a result counts for the meter, as the answer confirms it (FS-140, FS-141, FS-142).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Counts {
    /// Reads: one per document returned, one per `listCollectionIds` request (KC-502).
    pub reads: u64,
    /// Reads that are estimates (`~`): one per document a `batchGet` reported missing and one per
    /// path `showMissing` listed without a document, since Google does not document whether
    /// they are billed (FS-142, KC-504).
    pub estimated_reads: u64,
    /// Documents created or updated, as the commit's answer confirms (FS-141).
    pub writes: u64,
    /// Documents deleted, as the commit's answer confirms, a missing one included (KC-503).
    pub deletes: u64,
    /// Writes and deletes of a commit that was refused: counted apart, not in the totals.
    pub failed: u64,
    /// Writes and deletes of a commit whose outcome is unknown: counted apart until settled.
    pub unknown: u64,
}

impl Counts {
    /// These counts and `other`'s together.
    pub(crate) const fn plus(self, other: Self) -> Self {
        Self {
            reads: self.reads.saturating_add(other.reads),
            estimated_reads: self.estimated_reads.saturating_add(other.estimated_reads),
            writes: self.writes.saturating_add(other.writes),
            deletes: self.deletes.saturating_add(other.deletes),
            failed: self.failed.saturating_add(other.failed),
            unknown: self.unknown.saturating_add(other.unknown),
        }
    }
}

/// An opaque page token from a listing's answer, handed back for the next page. It is not shown:
/// it may encode where the listing stands.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PageToken(String);

impl PageToken {
    /// A token kept from an earlier page.
    #[must_use]
    pub const fn new(token: String) -> Self {
        Self(token)
    }

    /// The token as received.
    #[must_use]
    pub fn as_received(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PageToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PageToken(<redacted>)")
    }
}

/// Why a call gave no result.
#[derive(Clone, PartialEq, Eq)]
pub enum FirestoreError {
    /// Nothing was sent: the request could not be built for its destination (an address too
    /// long, the database listing of an emulator, a path that cannot be addressed).
    NotSent(Error),
    /// The request was sent and failed: a refusal (read by [`crate::refusal`]), the network, the
    /// time limits of ARC-052, a cancellation, an answer above its limit.
    Failed(Failure),
    /// The answer was a success that is not what the API documents.
    Unreadable(Unreadable),
    /// The answer was a success whose stream ended with an error message after what it had
    /// sent (KC-468), read as a refusal by its status.
    StreamEnded(Box<StreamEnd>),
}

/// The end of a streamed answer by an error message (KC-468): the refusal it carries, read by
/// its status as any refusal is (ARC-051), and what arrived before it, which is kept and counted.
#[derive(Clone, PartialEq, Eq)]
pub struct StreamEnd {
    /// The refusal.
    pub refusal: crate::refusal::Refusal,
    /// What arrived before it, in the order it arrived: the entries of a `batchGet`. A query's
    /// documents were handed on as they arrived, and its page says how many.
    pub received: Vec<Entry>,
    /// What arrived before it counts for the meter (FS-140, FS-142).
    pub counts: Counts,
}

/// Shows the refusal, how many entries arrived and the counts: the entries are remote data.
impl fmt::Debug for StreamEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamEnd")
            .field("refusal", &self.refusal)
            .field("received", &self.received.len())
            .field("counts", &self.counts)
            .finish()
    }
}

impl FirestoreError {
    /// The error, with its category and stable code.
    #[must_use]
    pub fn error(&self) -> Error {
        match self {
            Self::NotSent(error) => error.clone(),
            Self::Failed(failure) => failure.error(),
            Self::Unreadable(unreadable) => unreadable.error.clone(),
            Self::StreamEnded(ended) => ended.refusal.error(),
        }
    }

    /// The refusal, when Google or the emulator answered with one.
    #[must_use]
    pub const fn refusal(&self) -> Option<&crate::refusal::Refusal> {
        match self {
            Self::Failed(failure) => failure.refusal(),
            Self::StreamEnded(ended) => Some(&ended.refusal),
            Self::NotSent(_) | Self::Unreadable(_) => None,
        }
    }

    /// What a `batchGet` received before it failed, the attempts that were retried included, or
    /// what the pages of a listing held that broke off or were refused, for the meter (FS-140, FS-142): each
    /// document that arrived, one that cannot be read included; nothing for any other call. A query's page and a commit's
    /// outcome carry their own counts.
    #[must_use]
    pub fn counts(&self) -> Counts {
        match self {
            Self::NotSent(_) => Counts::default(),
            Self::Failed(failure) => failure.counts,
            Self::Unreadable(unreadable) => unreadable.counts,
            Self::StreamEnded(ended) => ended.counts,
        }
    }

    /// The error, holding `counts` as what was received before it.
    pub(crate) fn with_counts(mut self, counts: Counts) -> Self {
        match &mut self {
            Self::NotSent(_) => {}
            Self::Failed(failure) => failure.counts = counts,
            Self::Unreadable(unreadable) => unreadable.counts = counts,
            Self::StreamEnded(ended) => ended.counts = counts,
        }
        self
    }

    /// The error, as one of a document that was asked for and arrived ([`Unreadable::is_of_document`]).
    pub(crate) fn of_document(mut self) -> Self {
        if let Self::Unreadable(unreadable) = &mut self {
            unreadable.of_document = true;
        }
        self
    }

    /// The runner's failure, when the request was sent.
    #[must_use]
    pub const fn failure(&self) -> Option<&Failure> {
        match self {
            Self::Failed(failure) => Some(failure),
            Self::NotSent(_) | Self::Unreadable(_) | Self::StreamEnded(_) => None,
        }
    }
}

impl fmt::Debug for FirestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSent(error) => f.debug_tuple("NotSent").field(error).finish(),
            Self::Failed(failure) => f.debug_tuple("Failed").field(failure).finish(),
            Self::Unreadable(unreadable) => f.debug_tuple("Unreadable").field(unreadable).finish(),
            Self::StreamEnded(ended) => f.debug_tuple("StreamEnded").field(ended).finish(),
        }
    }
}

/// A successful answer that is not what the API documents: the error, whose facts are the
/// request, the rule and the depth or the position in the text, and apart from it the place in
/// the answer, which may name fields and so is remote data (SEC-091).
#[derive(Clone, PartialEq, Eq)]
pub struct Unreadable {
    error: Error,
    place: Box<[PlaceStep]>,
    counts: Counts,
    of_document: bool,
}

impl Unreadable {
    /// The error: `Internal`, `clients.answer_unexpected`.
    #[must_use]
    pub const fn error(&self) -> &Error {
        &self.error
    }

    /// Whether a document that was asked for arrived, by its full name, and is itself what cannot be
    /// read, so that reading it again ends the same. Otherwise it is the answer that is wrong: no JSON, cut off, or not about what
    /// was asked, as from a proxy or a transfer that broke.
    #[must_use]
    pub const fn is_of_document(&self) -> bool {
        self.of_document
    }

    /// Where in the answer: the entry, then the fields and elements down to the value. Remote
    /// data: for a detail the user opens, never for a log.
    #[must_use]
    pub fn place(&self) -> &[PlaceStep] {
        &self.place
    }
}

impl fmt::Debug for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Unreadable")
            .field("error", &self.error)
            .field("place_steps", &self.place.len())
            .finish()
    }
}

/// The code of an answer that is not what the API documents, as the crate's other clients name
/// it.
const ANSWER_UNEXPECTED: ErrorCode = error_code!("clients.answer_unexpected");

/// The failure of an answer of `request` that breaks `rule` at `place`.
pub(crate) fn unreadable(
    request: Request,
    rule: StaticText,
    place: Vec<PlaceStep>,
) -> FirestoreError {
    let depth = place
        .iter()
        .filter(|step| !matches!(step, PlaceStep::Entry(_)))
        .count();
    FirestoreError::Unreadable(Unreadable {
        error: Error::new(Category::Internal, ANSWER_UNEXPECTED)
            .with_fact(text!("request"), request.name())
            .with_fact(text!("rule"), rule)
            .with_fact(text!("depth"), depth),
        place: place.into_boxed_slice(),
        counts: Counts::default(),
        of_document: false,
    })
}

/// The failure of a value of `request` that `wire` refused, in the answer's entry `entry`.
pub(crate) fn unreadable_value(
    request: Request,
    entry: Option<usize>,
    error: WireError,
) -> FirestoreError {
    let mut place: Vec<PlaceStep> = entry.map(PlaceStep::Entry).into_iter().collect();
    place.extend(error.place);
    unreadable(request, error.rule.name(), place)
}

/// The failure of an answer of `request` that is not JSON, or JSON beyond the limits.
pub(crate) fn unreadable_text(
    request: Request,
    entry: Option<usize>,
    read: ReadError,
) -> FirestoreError {
    let rule = match read {
        ReadError::TooLarge => text!("too_large"),
        ReadError::TooDeep(_) => text!("too_deep"),
        ReadError::NotJson(_) => text!("not_json"),
        ReadError::RepeatedName(_) => text!("repeated_name"),
    };
    let mut error = Error::new(Category::Internal, ANSWER_UNEXPECTED)
        .with_fact(text!("request"), request.name())
        .with_fact(text!("rule"), rule);
    if let Some(at) = read.location() {
        error = error
            .with_fact(text!("line"), at.line)
            .with_fact(text!("column"), at.column);
    }
    FirestoreError::Unreadable(Unreadable {
        error,
        place: entry.map(PlaceStep::Entry).into_iter().collect(),
        counts: Counts::default(),
        of_document: false,
    })
}

/// Reads a whole answer of `request` that must be one JSON object.
pub(crate) fn read_object(
    request: Request,
    body: &[u8],
    max_bytes: usize,
) -> Result<json::Value, FirestoreError> {
    let value = json::read(
        body,
        Limits {
            max_bytes,
            max_depth: MAX_JSON_DEPTH,
        },
    )
    .map_err(|read| unreadable_text(request, None, read))?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(unreadable(request, text!("not_an_object"), Vec::new()))
    }
}

/// The page token of a listing's answer: `nextPageToken`, absent or empty on the last page.
pub(crate) fn next_page(
    request: Request,
    answer: &json::Value,
) -> Result<Option<PageToken>, FirestoreError> {
    match answer.get("nextPageToken") {
        None | Some(json::Value::Null) => Ok(None),
        Some(json::Value::String(token)) if token.is_empty() => Ok(None),
        Some(json::Value::String(token)) => Ok(Some(PageToken(token.clone()))),
        Some(_) => Err(unreadable(request, text!("page_token_invalid"), Vec::new())),
    }
}
