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
//! A read at a past time takes the time in the body (`readTime`, FS-257, KC-121); nothing sets
//! it in M2.

use std::collections::BTreeMap;

use firecraft_model::firestore::{DocumentPath, Timestamp};
use firecraft_model::json::{self, Limits, Style};
use firecraft_model::text;
use firecraft_ports::{HttpRequest, Method};

use super::address::{Target, address};
use super::listing::Entry;
use super::stream::{StreamError, for_each_message};
use super::wire::{document_path, read_document, read_timestamp, write_timestamp};
use super::{
    Counts, DOCUMENTS_ANSWER_LIMIT, FirestoreDatabase, FirestoreError, MAX_JSON_DEPTH, PlaceStep,
    unreadable, unreadable_text, unreadable_value,
};
use crate::request::Request;
use crate::retry::Retrier;

/// What a `batchGet` read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchGot {
    /// One entry per name asked, in the order asked.
    pub entries: Vec<Entry>,
    /// The latest `readTime` of the answer's messages.
    pub read_time: Option<Timestamp>,
    /// One read per document found, one estimated read per document missing.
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
/// [`FirestoreError`].
pub async fn batch_get(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
    read_time: Option<Timestamp>,
) -> Result<BatchGot, FirestoreError> {
    if paths.is_empty() {
        return Ok(BatchGot {
            entries: Vec::new(),
            read_time: None,
            counts: Counts::default(),
        });
    }
    let request = Request::FirestoreBatchGet;
    let built = batch_get_request(database, paths, read_time).map_err(FirestoreError::NotSent)?;
    let answered = runner
        .read(request, built, DOCUMENTS_ANSWER_LIMIT)
        .await
        .map_err(FirestoreError::Failed)?;
    read_answer(&answered.body, database, paths)
}

/// The answer in `body` to the names of `paths`.
pub(crate) fn read_answer(
    body: &[u8],
    database: &FirestoreDatabase,
    paths: &[DocumentPath],
) -> Result<BatchGot, FirestoreError> {
    let request = Request::FirestoreBatchGet;
    let asked: std::collections::BTreeSet<&DocumentPath> = paths.iter().collect();
    let mut answered: BTreeMap<&DocumentPath, Entry> = BTreeMap::new();
    let mut read_time: Option<Timestamp> = None;
    let mut counts = Counts::default();
    let limits = Limits {
        max_bytes: DOCUMENTS_ANSWER_LIMIT,
        max_depth: MAX_JSON_DEPTH,
    };
    let read = for_each_message(body, limits, |index, message| {
        let place = || vec![PlaceStep::Entry(index)];
        let Some(members) = message.as_object() else {
            return Err(unreadable(request, text!("message_invalid"), place()));
        };
        let mut entry = None;
        for (name, value) in members {
            match name.as_str() {
                "found" => {
                    let document = read_document(value, database.name())
                        .map_err(|error| unreadable_value(request, Some(index), error))?;
                    entry = Some(Entry::Found(document));
                }
                "missing" => {
                    let path = document_path(value, database.name()).ok_or_else(|| {
                        unreadable(request, text!("document_name_invalid"), place())
                    })?;
                    entry = Some(Entry::Missing(path));
                }
                "readTime" => {
                    let time = read_timestamp(value)
                        .ok_or_else(|| unreadable(request, text!("read_time_invalid"), place()))?;
                    read_time = Some(read_time.map_or(time, |kept| kept.max(time)));
                }
                // A message of a transaction, which a read without one never receives.
                "transaction" => {}
                _ => return Err(unreadable(request, text!("member_unknown"), place())),
            }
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
        match entry {
            Entry::Found(_) => counts.reads = counts.reads.saturating_add(1),
            Entry::Missing(_) => counts.estimated_reads = counts.estimated_reads.saturating_add(1),
        }
        answered.insert(key, entry);
        Ok(())
    });
    match read {
        Ok(()) => {}
        Err(StreamError::Each(error)) => return Err(error),
        Err(StreamError::Read(entry, read)) => return Err(unreadable_text(request, entry, read)),
    }
    let mut entries = Vec::with_capacity(paths.len());
    for path in paths {
        let entry = answered
            .get(path)
            .cloned()
            .ok_or_else(|| unreadable(request, text!("name_not_answered"), Vec::new()))?;
        entries.push(entry);
    }
    Ok(BatchGot {
        entries,
        read_time,
        counts,
    })
}
