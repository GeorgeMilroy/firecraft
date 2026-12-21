//! The IDs of the collections at a database's root or under a document (KC-466, FS-005, FS-091):
//! `POST …/documents:listCollectionIds` or `…/documents/{document}:listCollectionIds`, with
//! `pageSize` and `pageToken` in the body. One page per call; the caller follows the token.
//! Every request counts one read, whatever it returned (KC-502, FS-140).

use std::num::NonZeroU32;

use firecraft_model::firestore::{CollectionPath, DocumentPath};
use firecraft_model::json::{self, Number, Style};
use firecraft_model::text;
use firecraft_ports::{HttpRequest, Method};

use super::address::{Target, address};
use super::{
    Counts, FirestoreDatabase, FirestoreError, LISTING_ANSWER_LIMIT, PageToken, PlaceStep,
    next_page, read_object, unreadable,
};
use crate::request::Request;
use crate::retry::Retrier;

/// One page of collection IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionIdsPage {
    /// The collections, in the order the server returned their IDs (FS-005).
    pub collections: Vec<CollectionPath>,
    /// The token of the next page; `None` on the last.
    pub next: Option<PageToken>,
    /// One read (KC-502).
    pub counts: Counts,
}

/// The request of one page of the collections under `parent` (the root when `None`).
///
/// # Errors
///
/// The address's ([`super::address`]).
pub fn list_collection_ids_request(
    database: &FirestoreDatabase,
    parent: Option<&DocumentPath>,
    page_size: NonZeroU32,
    page: Option<&PageToken>,
) -> Result<HttpRequest, firecraft_model::Error> {
    const VERB: &str = ":listCollectionIds";
    let target = parent.map_or(Target::Root(database, VERB), |parent| {
        Target::Document(database, parent, VERB)
    });
    let mut body = vec![(
        "pageSize".to_owned(),
        json::Value::Number(Number::from_u64(u64::from(page_size.get()))),
    )];
    if let Some(page) = page {
        body.push((
            "pageToken".to_owned(),
            json::Value::String(page.as_received().to_owned()),
        ));
    }
    Ok(address(Method::Post, target, &[])?
        .with_header("content-type", "application/json")?
        .with_body(json::write(&json::Value::Object(body), Style::Compact).into_bytes()))
}

/// Reads one page of the collections under `parent`, the database's root when `None`.
///
/// # Errors
///
/// [`FirestoreError`].
pub async fn list_collection_ids(
    runner: &Retrier<'_>,
    database: &FirestoreDatabase,
    parent: Option<&DocumentPath>,
    page_size: NonZeroU32,
    page: Option<&PageToken>,
) -> Result<CollectionIdsPage, FirestoreError> {
    let request = Request::FirestoreCollectionIds;
    let built = list_collection_ids_request(database, parent, page_size, page)
        .map_err(FirestoreError::NotSent)?;
    let answered = runner
        .read(request, built, LISTING_ANSWER_LIMIT)
        .await
        .map_err(FirestoreError::Failed)?;
    let answer = read_object(request, &answered.body, LISTING_ANSWER_LIMIT)?;
    read_page(&answer, parent)
}

/// The page in `answer`.
pub(crate) fn read_page(
    answer: &json::Value,
    parent: Option<&DocumentPath>,
) -> Result<CollectionIdsPage, FirestoreError> {
    let request = Request::FirestoreCollectionIds;
    let ids = match answer.get("collectionIds") {
        None => &[][..],
        Some(json::Value::Array(ids)) => ids.as_slice(),
        Some(_) => {
            return Err(unreadable(
                request,
                text!("collection_ids_invalid"),
                Vec::new(),
            ));
        }
    };
    let mut collections = Vec::with_capacity(ids.len());
    for (index, id) in ids.iter().enumerate() {
        let collection = id
            .as_str()
            .and_then(|id| match parent {
                Some(parent) => {
                    let mut segments = parent.segments().to_vec();
                    segments.push(id.to_owned());
                    CollectionPath::from_segments(segments)
                }
                None => CollectionPath::from_segments(vec![id.to_owned()]),
            })
            .ok_or_else(|| {
                unreadable(
                    request,
                    text!("collection_id_invalid"),
                    vec![PlaceStep::Entry(index)],
                )
            })?;
        collections.push(collection);
    }
    Ok(CollectionIdsPage {
        collections,
        next: next_page(request, answer)?,
        counts: Counts {
            reads: 1,
            ..Counts::default()
        },
    })
}
