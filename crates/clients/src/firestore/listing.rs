//! A collection's listing, `GET …/documents/{collection}?pageSize=…[&pageToken=…]`: of its
//! documents, as the navigator lists them (FS-006), and with its paths without documents
//! (`showMissing=true`, FS-008, KC-110). Each page always sends its own `pageSize` and follows
//! `nextPageToken` (FS-009, KC-465), and sends no `orderBy` (KC-532) and no `readTime` (FS-011,
//! KC-566).
//!
//! With `showMissing`, an entry that holds no field and no time (KC-110, KC-532) is a path without
//! a document, counted as an estimated read; every other entry is a document, counted as one read
//! (FS-140, FS-142). An entry outside the collection asked refuses the page whole (FS-306); a
//! member FireCraft does not know is passed over (SEC-061). A page is refused once it passes
//! 64 MiB while it arrives (SEC-061). A page is handed on whole or not at all, so one whose body
//! breaks off is read again from its first byte (ARC-052).

use std::num::NonZeroU32;
use std::ops::ControlFlow;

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
use crate::retry::{ChunkSink, Retrier};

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

/// The request of one page of the documents of `collection` (FS-006, FS-009): its own
/// `pageSize`, the token of the page when it is not the first, no `orderBy` (KC-532) and no
/// `readTime`, which the emulator refuses in an address (FS-011, KC-566).
///
/// # Errors
///
/// The address's ([`super::address`]).
pub fn list_documents_request(
    database: &FirestoreDatabase,
    collection: &CollectionPath,
    page_size: NonZeroU32,
    page: Option<&PageToken>,
) -> Result<HttpRequest, firecraft_model::Error> {
    let size = page_size.get().to_string();
    let mut query = vec![("pageSize", size.as_str())];
    if let Some(page) = page {
        query.push(("pageToken", page.as_received()));
    }
    address(
        Method::Get,
        Target::Collection(database, collection),
        &query,
    )
}

/// Reads one page of the documents of `collection` (FS-006, FS-009, FS-011), each counted as one
/// read; every entry is a document. More exist exactly while the page returns a token.
///
/// # Errors
///
/// [`FirestoreError`].
pub async fn list_documents(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    collection: &CollectionPath,
    page_size: NonZeroU32,
    page: Option<&PageToken>,
) -> Result<DocumentsPage, FirestoreError> {
    let built = list_documents_request(database, collection, page_size, page)
        .map_err(FirestoreError::NotSent)?;
    let body = read_listing(runner, built, DOCUMENTS_ANSWER_LIMIT).await?;
    read_page(&body, database, collection, Listing::Documents)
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
    let built = list_with_missing_request(database, collection, page_size, page)
        .map_err(FirestoreError::NotSent)?;
    let body = read_listing(runner, built, DOCUMENTS_ANSWER_LIMIT).await?;
    read_page(&body, database, collection, Listing::WithMissing)
}

/// The body of a page of the listing, `built`: refused once it passes `limit` bytes while it
/// arrives, or before a byte of it is read when it announces more (SEC-061). A page is one JSON
/// object, read once whole.
pub(crate) async fn read_listing(
    runner: &Retrier<'_>,
    built: HttpRequest,
    limit: usize,
) -> Result<Vec<u8>, FirestoreError> {
    let mut sink = WholePage(Vec::new());
    runner
        .read_streamed(Request::FirestoreDocumentsList, built, limit, &mut sink)
        .await
        .map_err(FirestoreError::Failed)?;
    Ok(sink.0)
}

/// The body of a page as it arrives. Nothing of it is read before its end, so a page that broke
/// off is asked again.
struct WholePage(Vec<u8>);

impl ChunkSink for WholePage {
    fn chunk(&mut self, chunk: &[u8]) -> ControlFlow<()> {
        self.0.extend_from_slice(chunk);
        ControlFlow::Continue(())
    }

    fn restart(&mut self) -> bool {
        self.0.clear();
        true
    }
}

/// Which listing a page is of.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listing {
    /// The documents alone.
    Documents,
    /// The documents and the paths without one (`showMissing`).
    WithMissing,
}

/// The page in `body`, a page of the listing of `collection`.
pub(crate) fn read_page(
    body: &[u8],
    database: &FirestoreDatabase,
    collection: &CollectionPath,
    listing: Listing,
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
    if !answer.is_object() {
        return Err(unreadable(request, text!("not_an_object"), Vec::new()));
    }
    let mut entries = Vec::new();
    let mut counts = Counts::default();
    // The documents and the token are read; any member Google adds later is passed over
    // (SEC-061).
    if let Some(value) = answer.get("documents") {
        let Some(items) = value.as_array() else {
            return Err(unreadable(request, text!("documents_invalid"), Vec::new()));
        };
        // Everything that arrived counts, whatever of it is then refused (FS-140): Google read
        // each document before it sent the page.
        counts = arrived(items, listing);
        let refused = |error: FirestoreError| error.with_counts(counts);
        entries.reserve(items.len());
        for (index, item) in items.iter().enumerate() {
            let entry = read_entry(item, database, index, listing).map_err(refused)?;
            // An entry outside the collection asked would be shown, and later written, in the
            // wrong place: the page is refused whole (FS-306).
            if entry.path().parent() != *collection {
                return Err(refused(unreadable(
                    request,
                    text!("name_outside_collection"),
                    vec![PlaceStep::Entry(index)],
                )));
            }
            entries.push(entry);
        }
    }
    Ok(DocumentsPage {
        entries,
        next: next_page(request, &answer).map_err(|error| error.with_counts(counts))?,
        counts,
    })
}

/// What `items`, the entries of a page as they arrived, count for the meter: one read each, or
/// one estimated read for a path without a document (FS-140, FS-142).
fn arrived(items: &[json::Value], listing: Listing) -> Counts {
    let mut counts = Counts::default();
    for item in items.iter().filter(|item| item.is_object()) {
        if is_without_document(item, listing) {
            counts.estimated_reads = counts.estimated_reads.saturating_add(1);
        } else {
            counts.reads = counts.reads.saturating_add(1);
        }
    }
    counts
}

/// Whether `item` is a path without a document: with `showMissing`, an entry that holds no field
/// and no time (KC-110, KC-532).
fn is_without_document(item: &json::Value, listing: Listing) -> bool {
    listing == Listing::WithMissing
        && item.is_object()
        && ["fields", "createTime", "updateTime"]
            .iter()
            .all(|member| item.get(member).is_none())
}

/// One entry. With `showMissing`, a path without a document holds no field and no time (KC-110,
/// KC-532), whatever other member it may carry; every other entry is a document.
fn read_entry(
    item: &json::Value,
    database: &FirestoreDatabase,
    index: usize,
    listing: Listing,
) -> Result<Entry, FirestoreError> {
    let request = Request::FirestoreDocumentsList;
    if is_without_document(item, listing) {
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
