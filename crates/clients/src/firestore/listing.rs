//! A collection's listing with its paths without documents (FS-008, KC-110):
//! `GET …/documents/{collection}?pageSize=…&showMissing=true[&pageToken=…]`. A collection's own
//! documents are read by a query (FS-006); this listing serves **Show paths without documents**
//! only. It always sends its own `pageSize` and follows `nextPageToken` (FS-009, KC-465), and
//! sends no `orderBy` (KC-532) and no `readTime` (FS-011, KC-566).
//!
//! An entry that holds only its `name` (KC-110, KC-532) is a path without a document, counted as
//! an estimated read; every other entry is a document, counted as one read (FS-140, FS-142).

use std::num::NonZeroU32;

use firecraft_model::firestore::{CollectionPath, Document, DocumentPath};
use firecraft_model::json::{self, Limits};
use firecraft_model::text;
use firecraft_ports::{HttpRequest, Method};

use super::address::{Target, address};
use super::wire::{document_path, read_document};
use super::{
    Counts, DOCUMENTS_ANSWER_LIMIT, FirestoreDatabase, FirestoreError, MAX_JSON_DEPTH, PageToken,
    PlaceStep, next_page, unreadable, unreadable_text, unreadable_value,
};
use crate::request::Request;
use crate::retry::Retrier;

/// One entry of a listing or of a `batchGet`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A document.
    Found(Document),
    /// A path without a document.
    Missing(DocumentPath),
}

impl Entry {
    /// The entry's path.
    #[must_use]
    pub const fn path(&self) -> &DocumentPath {
        match self {
            Self::Found(document) => &document.path,
            Self::Missing(path) => path,
        }
    }
}

/// One page of the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentsPage {
    /// The entries, in the server's order (KC-465).
    pub entries: Vec<Entry>,
    /// The token of the next page; more exist exactly while one is returned (FS-009).
    pub next: Option<PageToken>,
    /// One read per document, one estimated read per path without a document.
    pub counts: Counts,
}

/// The request of one page of `collection` with its paths without documents.
///
/// # Errors
///
/// The address's ([`super::address`]).
pub fn list_with_missing_request(
    database: &FirestoreDatabase,
    collection: &CollectionPath,
    page_size: NonZeroU32,
    page: Option<&PageToken>,
) -> Result<HttpRequest, firecraft_model::Error> {
    let size = page_size.get().to_string();
    let mut query = vec![("pageSize", size.as_str()), ("showMissing", "true")];
    if let Some(page) = page {
        query.push(("pageToken", page.as_received()));
    }
    address(
        Method::Get,
        Target::Collection(database, collection),
        &query,
    )
}

/// Reads one page of `collection` with its paths without documents (FS-008).
///
/// # Errors
///
/// [`FirestoreError`].
pub async fn list_with_missing(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    collection: &CollectionPath,
    page_size: NonZeroU32,
    page: Option<&PageToken>,
) -> Result<DocumentsPage, FirestoreError> {
    let request = Request::FirestoreDocumentsList;
    let built = list_with_missing_request(database, collection, page_size, page)
        .map_err(FirestoreError::NotSent)?;
    let answered = runner
        .read(request, built, DOCUMENTS_ANSWER_LIMIT)
        .await
        .map_err(FirestoreError::Failed)?;
    read_page(&answered.body, database)
}

/// The page in `body`.
pub(crate) fn read_page(
    body: &[u8],
    database: &FirestoreDatabase,
) -> Result<DocumentsPage, FirestoreError> {
    let request = Request::FirestoreDocumentsList;
    let answer = json::read(
        body,
        Limits {
            max_bytes: DOCUMENTS_ANSWER_LIMIT,
            max_depth: MAX_JSON_DEPTH,
        },
    )
    .map_err(|read| unreadable_text(request, None, read))?;
    let Some(members) = answer.as_object() else {
        return Err(unreadable(request, text!("not_an_object"), Vec::new()));
    };
    let mut entries = Vec::new();
    let mut counts = Counts::default();
    for (name, value) in members {
        match (name.as_str(), value) {
            ("documents", json::Value::Array(items)) => {
                entries.reserve(items.len());
                for (index, item) in items.iter().enumerate() {
                    let entry = read_entry(item, database, index)?;
                    match entry {
                        Entry::Found(_) => counts.reads = counts.reads.saturating_add(1),
                        Entry::Missing(_) => {
                            counts.estimated_reads = counts.estimated_reads.saturating_add(1);
                        }
                    }
                    entries.push(entry);
                }
            }
            ("nextPageToken", _) => {}
            _ => return Err(unreadable(request, text!("member_unknown"), Vec::new())),
        }
    }
    Ok(DocumentsPage {
        entries,
        next: next_page(request, &answer)?,
        counts,
    })
}

/// One entry: a path without a document holds its `name` alone.
fn read_entry(
    item: &json::Value,
    database: &FirestoreDatabase,
    index: usize,
) -> Result<Entry, FirestoreError> {
    let request = Request::FirestoreDocumentsList;
    let only_name = matches!(item.as_object(), Some([(name, _)]) if name == "name");
    if only_name {
        return item
            .get("name")
            .and_then(|name| document_path(name, database.name()))
            .map(Entry::Missing)
            .ok_or_else(|| {
                unreadable(
                    request,
                    text!("document_name_invalid"),
                    vec![PlaceStep::Entry(index)],
                )
            });
    }
    read_document(item, database.name())
        .map(Entry::Found)
        .map_err(|error| unreadable_value(request, Some(index), error))
}
