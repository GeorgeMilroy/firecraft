//! Every read of a document by its name, one or many (FS-306, KC-494):
//! `POST …/documents:batchGet` with the names in the body, unencoded, so that the length of a name
//! never decides whether a document can be read (KC-619). FireCraft sends no `documents.get`.
//!
//! The answer is a stream of messages, each a `found` document or a `missing` name with a
//! `readTime`, in no promised order and without repeats (KC-494). It is read one message at a time
//! within [`DOCUMENTS_ANSWER_LIMIT`], and returned in the order the names were asked, a name asked
//! twice being sent once and answered at each place. A document found counts one read, a document
//! missing one estimated read (FS-140, FS-142).
//!
//! The answer is read as it arrives ([`Retrier::read_streamed`]): each message is read once its
//! last byte is in, and the answer is refused as soon as it passes its limit. A message that
//! holds both a document and a missing name, or either twice, is refused; a message that carries
//! an `error` ends the answer as a refusal read by its status, with what arrived before it
//! (KC-468); a member FireCraft does not know is passed over (SEC-061).
//!
//! The entries are returned only once the answer has ended, so an answer whose body breaks off is
//! read again from its first byte (ARC-052). Every document received is counted, those of an
//! attempt that broke off included, and a failure carries what was received before it
//! ([`FirestoreError::counts`], FS-140).
//!
//! A read at a past time takes the time in the body (`readTime`, FS-257, KC-121); nothing sets
//! it in M2.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use firecraft_model::firestore::{DocumentPath, Timestamp};
use firecraft_model::json::{self, Limits, Style};
use firecraft_model::text;
use firecraft_ports::{HttpRequest, Method};

use super::address::{Target, address};
use super::listing::Entry;
use super::query::stream_ended;
use super::stream::{MessageStream, StreamError};
use super::watch::ReadWatch;
use super::wire::{document_path, read_document, read_timestamp, write_timestamp};
use super::{
    Counts, DOCUMENTS_ANSWER_LIMIT, FirestoreDatabase, FirestoreError, MAX_JSON_DEPTH, PlaceStep,
    unreadable, unreadable_text, unreadable_value,
};
use crate::request::Request;
use crate::retry::{ChunkSink, Retrier};

/// What a `batchGet` read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchGot {
    /// One entry per name asked, in the order asked.
    pub entries: Vec<Entry>,
    /// The latest `readTime` of the answer's messages.
    pub read_time: Option<Timestamp>,
    /// Until when none of the missing documents was there: the earliest `readTime` of the messages
    /// that name one; none when one of these gives none.
    pub missed_at: Option<Timestamp>,
    /// One read per document found, one estimated read per document missing, those received by an
    /// attempt that broke off and was retried included.
    pub counts: Counts,
}

/// The names of `paths`, each once, in the order first asked.
fn unique(paths: &[DocumentPath]) -> Vec<&DocumentPath> {
    let mut seen = std::collections::BTreeSet::new();
    paths.iter().filter(|path| seen.insert(*path)).collect()
}

/// The request that reads `paths` of `database`, at `read_time` when one is given.
///
/// # Errors
///
/// The address's ([`super::address`]).
pub fn batch_get_request(
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
    read_time: Option<Timestamp>,
) -> Result<HttpRequest, firecraft_model::Error> {
    let names = unique(paths)
        .into_iter()
        .map(|path| json::Value::String(database.name().resource_name(&path.to_any())))
        .collect();
    let mut body = vec![("documents".to_owned(), json::Value::Array(names))];
    if let Some(time) = read_time {
        body.push(("readTime".to_owned(), write_timestamp(time)));
    }
    Ok(
        address(Method::Post, Target::Root(database, ":batchGet"), &[])?
            .with_header("content-type", "application/json")?
            .with_body(json::write(&json::Value::Object(body), Style::Compact).into_bytes()),
    )
}

/// Reads `paths` of `database`. With no path, nothing is sent.
///
/// # Errors
///
/// [`FirestoreError`]; an error message inside the answer ends it as
/// [`FirestoreError::StreamEnded`], with what arrived before it (KC-468).
pub async fn batch_get(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
    read_time: Option<Timestamp>,
) -> Result<BatchGot, FirestoreError> {
    batch_get_watched(runner, database, paths, read_time, &ReadWatch::new()).await
}

/// [`batch_get`], for a caller that may drop the read before it ends: `watch` tells what had
/// arrived by then (FS-140).
///
/// # Errors
///
/// As [`batch_get`].
pub async fn batch_get_watched(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
    read_time: Option<Timestamp>,
    watch: &ReadWatch,
) -> Result<BatchGot, FirestoreError> {
    batch_get_within(
        runner,
        database,
        paths,
        read_time,
        DOCUMENTS_ANSWER_LIMIT,
        watch,
    )
    .await
}

/// [`batch_get`], refusing the answer once it passes `limit` bytes: the limit is a parameter so
/// that its tests need not send 64 MiB.
pub(crate) async fn batch_get_within(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
    read_time: Option<Timestamp>,
    limit: usize,
    watch: &ReadWatch,
) -> Result<BatchGot, FirestoreError> {
    if paths.is_empty() {
        return Ok(BatchGot {
            entries: Vec::new(),
            read_time: None,
            missed_at: None,
            counts: Counts::default(),
        });
    }
    let request = Request::FirestoreBatchGet;
    let built = batch_get_request(database, paths, read_time).map_err(FirestoreError::NotSent)?;
    let mut reading = Reading::new(database, paths, limit, watch);
    let streamed = runner
        .read_streamed(request, built, limit, &mut reading)
        .await;
    if let Some(error) = reading.failed.take() {
        return Err(reading.ended(error));
    }
    match streamed {
        Ok(_) => reading.finish(),
        Err(failure) => Err(reading.ended(FirestoreError::Failed(failure))),
    }
}

/// The read times of an answer's messages.
#[derive(Default)]
struct Times {
    latest: Option<Timestamp>,
    /// The earliest of those that name a missing document, once there is one.
    missed: Option<Option<Timestamp>>,
}

/// Where the reading of a `batchGet` answer stands.
struct Reading<'a> {
    database: &'a FirestoreDatabase,
    paths: &'a [DocumentPath],
    asked: BTreeSet<&'a DocumentPath>,
    answered: BTreeMap<&'a DocumentPath, Entry>,
    /// The entries in the order they arrived, for an answer that ends with an error.
    arrived: Vec<&'a DocumentPath>,
    times: Times,
    counts: Counts,
    /// What the attempts that broke off received.
    before: Counts,
    limit: usize,
    stream: MessageStream,
    /// Told what arrived after each chunk, for a caller that drops the read.
    watch: &'a ReadWatch,
    /// Why the reading stopped before the answer's end.
    failed: Option<FirestoreError>,
}

/// Each message is read as soon as its last byte has arrived, and the answer is refused while it
/// is read, never once it is held whole (SEC-061).
impl ChunkSink for Reading<'_> {
    fn chunk(&mut self, chunk: &[u8]) -> ControlFlow<()> {
        let read = self.feed(chunk);
        self.watch.attempt_received(self.total());
        match read {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                self.failed = Some(error);
                ControlFlow::Break(())
            }
        }
    }

    /// The caller has received nothing: the reading starts again, and keeps only the counts.
    fn restart(&mut self) -> bool {
        self.before = self.total();
        self.counts = Counts::default();
        self.answered.clear();
        self.arrived.clear();
        self.times = Times::default();
        self.stream = new_stream(self.limit);
        true
    }
}

fn new_stream(limit: usize) -> MessageStream {
    MessageStream::new(Limits {
        max_bytes: limit,
        max_depth: MAX_JSON_DEPTH,
    })
}

impl<'a> Reading<'a> {
    fn new(
        database: &'a FirestoreDatabase,
        paths: &'a [DocumentPath],
        limit: usize,
        watch: &'a ReadWatch,
    ) -> Self {
        Self {
            database,
            paths,
            asked: paths.iter().collect(),
            answered: BTreeMap::new(),
            arrived: Vec::new(),
            times: Times::default(),
            counts: Counts::default(),
            before: Counts::default(),
            limit,
            stream: new_stream(limit),
            watch,
            failed: None,
        }
    }

    /// What every attempt received so far.
    const fn total(&self) -> Counts {
        self.before.plus(self.counts)
    }

    /// Reads the next bytes of the answer.
    fn feed(&mut self, chunk: &[u8]) -> Result<(), FirestoreError> {
        let request = Request::FirestoreBatchGet;
        let Self {
            database,
            asked,
            answered,
            arrived,
            times,
            counts,
            stream,
            ..
        } = self;
        let mut each = |index: usize, message: json::Value| {
            read_message(
                index, &message, database, asked, answered, arrived, times, counts,
            )
        };
        match stream.feed(chunk, &mut each) {
            Ok(()) => Ok(()),
            Err(StreamError::Each(error)) => Err(error),
            Err(StreamError::Read(entry, read)) => Err(unreadable_text(request, entry, read)),
        }
    }

    /// The failure `error`, with the counts of what arrived before it (FS-140) and, when it is
    /// an error message of the stream (KC-468), the entries.
    fn ended(&self, mut error: FirestoreError) -> FirestoreError {
        if let FirestoreError::StreamEnded(ended) = &mut error {
            ended.received = self
                .arrived
                .iter()
                .filter_map(|path| self.answered.get(*path).cloned())
                .collect();
        }
        error.with_counts(self.total())
    }

    /// The answer, once its last byte has arrived: an entry for each name asked.
    fn finish(mut self) -> Result<BatchGot, FirestoreError> {
        let request = Request::FirestoreBatchGet;
        match self.stream.finish::<FirestoreError>() {
            Ok(()) | Err(StreamError::Each(_)) => {}
            Err(StreamError::Read(entry, read)) => {
                return Err(self.ended(unreadable_text(request, entry, read)));
            }
        }
        let mut entries = Vec::with_capacity(self.paths.len());
        for path in self.paths {
            let entry = self.answered.get(path).cloned().ok_or_else(|| {
                self.ended(unreadable(request, text!("name_not_answered"), Vec::new()))
            })?;
            entries.push(entry);
        }
        Ok(BatchGot {
            entries,
            read_time: self.times.latest,
            missed_at: self.times.missed.flatten(),
            counts: self.total(),
        })
    }
}

/// One message of the answer: a `found` document or a `missing` name, never both and never
/// either twice (KC-494); an `error` ends the answer (KC-468); a member FireCraft does not know
/// is passed over (SEC-061).
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of the reading one message changes, borrowed apart"
)]
fn read_message<'a>(
    index: usize,
    message: &json::Value,
    database: &FirestoreDatabase,
    asked: &BTreeSet<&'a DocumentPath>,
    answered: &mut BTreeMap<&'a DocumentPath, Entry>,
    arrived: &mut Vec<&'a DocumentPath>,
    times: &mut Times,
    counts: &mut Counts,
) -> Result<(), FirestoreError> {
    let request = Request::FirestoreBatchGet;
    let place = || vec![PlaceStep::Entry(index)];
    let Some(members) = message.as_object() else {
        return Err(unreadable(request, text!("message_invalid"), place()));
    };
    if let Some(error) = message.get("error") {
        return Err(stream_ended(request, error));
    }
    // What arrived counts, whatever of it is then refused (FS-140, FS-142).
    if message.get("found").is_some() {
        counts.reads = counts.reads.saturating_add(1);
    } else if message.get("missing").is_some() {
        counts.estimated_reads = counts.estimated_reads.saturating_add(1);
    }
    let (mut entry, mut read_at) = (None, None);
    for (name, value) in members {
        let read = match name.as_str() {
            "found" => {
                Entry::Found(read_document(value, database.name()).map_err(|error| {
                    let error = unreadable_value(request, Some(index), error);
                    // Only what bears the full name of a document asked for is that document.
                    let of_asked = value
                        .get("name")
                        .and_then(|name| document_path(name, database.name()))
                        .is_some_and(|path| asked.contains(&path) && !answered.contains_key(&path))
                        && message.get("missing").is_none();
                    if of_asked { error.of_document() } else { error }
                })?)
            }
            "missing" => Entry::Missing(
                document_path(value, database.name())
                    .ok_or_else(|| unreadable(request, text!("document_name_invalid"), place()))?,
            ),
            "readTime" => {
                let time = read_timestamp(value)
                    .ok_or_else(|| unreadable(request, text!("read_time_invalid"), place()))?;
                read_at = Some(time);
                times.latest = times.latest.max(read_at);
                continue;
            }
            // A transaction's, which a read without one never receives, and any member Google
            // adds later.
            _ => continue,
        };
        // A message is one document or one missing name: a second would leave open which one
        // the answer means.
        if entry.is_some() {
            return Err(unreadable(request, text!("message_invalid"), place()));
        }
        entry = Some(read);
    }
    let Some(entry) = entry else {
        // A message with neither, such as one carrying only a read time, names no document.
        return Ok(());
    };
    let Some(key) = asked.get(entry.path()).copied() else {
        return Err(unreadable(request, text!("name_not_asked"), place()));
    };
    if answered.contains_key(key) {
        return Err(unreadable(request, text!("name_repeated"), place()));
    }
    if matches!(entry, Entry::Missing(_)) {
        let earliest = |kept: Option<Timestamp>| kept.zip(read_at).map(|(a, b)| a.min(b));
        times.missed = Some(times.missed.map_or(read_at, earliest));
    }
    answered.insert(key, entry);
    arrived.push(key);
    Ok(())
}
