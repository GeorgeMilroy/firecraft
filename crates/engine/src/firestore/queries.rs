//! The rules of the query commands that are the engine's (spec 007, section 9), each a pure
//! function so that it is tested on its own:
//!
//! - **The read time** (FS-011): a later page is read at the first page's read time while that
//!   time is less than 55 minutes old by the device clock ([`read_time_usable`]).
//! - **The large read** (PRD-015, SEC-059): a page that would take the invocation's total of
//!   documents above `safety.large_read_items` is read only once confirmed, and then no further
//!   than the number confirmed ([`judge_large_read`], [`large_read_confirmation`]).
//! - **The meter's path** (FS-140, PRD-052): a query is counted under its collection path, or
//!   under its collection ID for a collection group ([`query_path_key`]).
//! - **The checks' refusal** (FS-048): every violation a database of the edition refuses, in one
//!   error ([`check_violations`]).
//! - **The cursor of the next page** (FS-044): the last document of a page, handed to the caller
//!   as text it gives back unchanged ([`write_cursor`], [`read_cursor`]).
//! - **A target** (FS-211): a query moved to another collection or collection group
//!   ([`retarget`]).

use std::ops::RangeInclusive;
use std::time::Duration;

use firecraft_clients::firestore::{DOCUMENTS_ANSWER_LIMIT, MAX_VALUE_DEPTH};
use firecraft_model::firestore::query::{
    ParentSegment, Query, QueryViolation, Target, query_violations,
};
use firecraft_model::firestore::{DatabaseName, Document, Edition, Timestamp, rest};
use firecraft_model::json::{self, Limits, Style};
use firecraft_model::{Category, Error, ErrorCode, UtcTime, error_code, text};

use crate::meter::PathKey;

/// The key of the threshold of a large read (PRD-015).
pub const LARGE_READ_SETTING: &str = "safety.large_read_items";

/// The threshold of a large read when the user has not set one (PRD-015).
pub const DEFAULT_LARGE_READ_ITEMS: u32 = 1_000;

/// The thresholds a user may set (PRD-015).
pub const LARGE_READ_ITEMS: RangeInclusive<u32> = 1..=1_000_000;

/// How old the first page's read time may be for a later page to be read at it: less than 55
/// minutes, inside the one-hour window of KC-037 (FS-011).
pub const READ_TIME_WINDOW: Duration = Duration::from_secs(55 * 60);

/// The most targets one run of a query takes (FS-211).
pub const MAX_TARGETS: usize = 20;

/// The most violations a refusal lists; it counts the rest (FS-048).
pub const MAX_VIOLATIONS_LISTED: usize = 100;

/// The most decimal digits of the confirmation of a large read (PRD-015).
const MAX_CONFIRMATION_DIGITS: usize = 20;

/// A cursor given back that is not one a page of this database gave (FS-044): `InvalidInput`
/// with the fact `rule`.
pub const CURSOR_INVALID: ErrorCode = error_code!("firestore.cursor_invalid");

/// The targets of a run on several targets that cannot be run (FS-211): `InvalidInput` with the
/// fact `rule`.
pub const TARGETS_INVALID: ErrorCode = error_code!("firestore.targets_invalid");

// ----- the read time ---------------------------------------------------------------------------

/// Whether a page read at `now` by the device clock is still read at `read_time`, the first
/// page's: while that time is less than 55 minutes old (FS-011). A read time ahead of the device
/// clock is not old.
#[must_use]
pub fn read_time_usable(read_time: Timestamp, now: UtcTime) -> bool {
    let now = i128::from(now.millis_since_epoch()).saturating_mul(1_000);
    let then = i128::from(read_time.micros());
    let window = i128::try_from(READ_TIME_WINDOW.as_micros()).unwrap_or(i128::MAX);
    now.saturating_sub(then) < window
}

// ----- the large read --------------------------------------------------------------------------

/// The number a confirmation of a large read gives (PRD-015, SEC-059): a whole number written in
/// at most 20 decimal digits with no leading zero, one above `u64::MAX` taken as `u64::MAX`, and
/// not less than `threshold`. `None` for any other text, which fails as if none were given.
#[must_use]
pub fn large_read_confirmation(text: &str, threshold: u64) -> Option<u64> {
    let digits = text.as_bytes();
    if digits.is_empty()
        || digits.len() > MAX_CONFIRMATION_DIGITS
        || !digits.iter().all(u8::is_ascii_digit)
        || (digits.len() > 1 && digits.first() == Some(&b'0'))
    {
        return None;
    }
    let number = digits.iter().fold(0_u64, |number, digit| {
        number
            .saturating_mul(10)
            .saturating_add(u64::from(digit.saturating_sub(b'0')))
    });
    (number >= threshold).then_some(number)
}

/// What a read of `asked` more documents after `loaded` may do (PRD-015).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LargeRead {
    /// The total stays within the threshold: the page is read as asked.
    Within,
    /// The total would pass the threshold and nothing confirms it: nothing is sent, and the
    /// caller is asked for the threshold.
    Unconfirmed {
        /// The threshold, which the confirmation names.
        threshold: u64,
    },
    /// Confirmed: the page asks for at most `page` documents, so that the total stays within
    /// the number confirmed. `page` is 0 once that number is loaded: nothing more is read.
    Confirmed {
        /// The most documents the page asks for.
        page: u64,
    },
}

/// The judgement of PRD-015 of a read that has `loaded` documents and asks for `asked` more,
/// against `threshold`, with `confirmed`, the number the caller confirmed, if any: the total
/// judged is `loaded + asked`.
#[must_use]
pub const fn judge_large_read(
    loaded: u64,
    asked: u64,
    threshold: u64,
    confirmed: Option<u64>,
) -> LargeRead {
    if loaded.saturating_add(asked) <= threshold {
        return LargeRead::Within;
    }
    match confirmed {
        Some(number) if number >= threshold => {
            let left = number.saturating_sub(loaded);
            LargeRead::Confirmed {
                page: if left < asked { left } else { asked },
            }
        }
        _ => LargeRead::Unconfirmed { threshold },
    }
}

// ----- the meter's path ------------------------------------------------------------------------

/// The path the meter counts a query of `target` under (PRD-052): the collection path with its
/// document IDs, or the collection ID of a collection-group query, whatever its parent.
#[must_use]
pub fn query_path_key(target: &Target) -> PathKey {
    if target.all_descendants {
        return PathKey::Group(target.collection_id.clone());
    }
    let mut segments: Vec<String> = target
        .parent
        .iter()
        .map(|segment| match segment {
            ParentSegment::Id(id) => id.clone(),
            ParentSegment::Wildcard(_) => segment.format(),
        })
        .collect();
    segments.push(target.collection_id.clone());
    PathKey::Path(segments.join("/"))
}

// ----- the checks ------------------------------------------------------------------------------

/// The check of FS-048 before sending to a database of `edition` (Standard when not known,
/// FS-004): the violations to show as warnings (on Enterprise, those Google gives as Standard
/// limits), or the refusal.
///
/// The refusal is the model's refusal of the first violation the edition refuses, followed by
/// the facts of each further one, at most [`MAX_VIOLATIONS_LISTED`] in all, each beginning with
/// its fact `rule`, and the fact `more`, the count of the rest, when there are more.
///
/// # Errors
///
/// `InvalidInput` with `firestore.query_invalid`.
pub fn check_violations(query: &Query, edition: Edition) -> Result<Vec<QueryViolation>, Error> {
    let violations = query_violations(query);
    let refused: Vec<&QueryViolation> = violations
        .iter()
        .filter(|violation| edition == Edition::Standard || !violation.rule.is_edition_limit())
        .collect();
    let Some((first, rest)) = refused.split_first() else {
        return Ok(violations);
    };
    let mut error = first.to_error();
    let listed = rest.len().min(MAX_VIOLATIONS_LISTED.saturating_sub(1));
    for violation in rest.iter().take(listed) {
        for fact in violation.to_error().facts() {
            error = error.with_fact(fact.name, fact.value);
        }
    }
    let more = rest.len().saturating_sub(listed);
    if more > 0 {
        error = error.with_fact(text!("more"), more);
    }
    Err(error)
}

// ----- the cursor ------------------------------------------------------------------------------

/// The deepest cursor read: as deep as a page of documents may be.
const MAX_CURSOR_DEPTH: usize = 3 * MAX_VALUE_DEPTH + 8;

fn cursor_invalid(rule: firecraft_model::StaticText) -> Error {
    Error::new(Category::InvalidInput, CURSOR_INVALID).with_fact(text!("rule"), rule)
}

/// The cursor of the page after `last`, a document of `database`: its name and its fields in the
/// REST form, as one line of JSON. The caller gives it back as it is; it holds every value the
/// order of the next page needs, the fields a projection hides included (FS-044).
#[must_use]
pub fn write_cursor(last: &Document, database: &DatabaseName) -> String {
    let document = json::Value::Object(vec![
        (
            "name".to_owned(),
            json::Value::String(database.resource_name(&last.path.to_any())),
        ),
        ("fields".to_owned(), rest::write_fields(&last.fields)),
    ]);
    json::write(&document, Style::Compact)
}

/// The document `text`, a cursor [`write_cursor`] wrote for `database`.
///
/// # Errors
///
/// [`CURSOR_INVALID`] with the rule `not_readable`, or `other_database` for a cursor of another
/// database.
pub fn read_cursor(text: &str, database: &DatabaseName) -> Result<Document, Error> {
    let value = json::read(
        text.as_bytes(),
        Limits {
            max_bytes: DOCUMENTS_ANSWER_LIMIT,
            max_depth: MAX_CURSOR_DEPTH,
        },
    )
    .map_err(|_| cursor_invalid(text!("not_readable")))?;
    let named = value
        .get("name")
        .and_then(json::Value::as_str)
        .and_then(DatabaseName::split_document_name)
        .ok_or_else(|| cursor_invalid(text!("not_readable")))?;
    if named.0 != *database {
        return Err(cursor_invalid(text!("other_database")));
    }
    rest::read_document(&value, database).map_err(|_| cursor_invalid(text!("not_readable")))
}

// ----- a target --------------------------------------------------------------------------------

/// Where a query runs, when the call moves it (FS-211): a collection path, or a collection
/// group below a document or the database's root.
#[derive(Clone, PartialEq, Eq)]
pub enum Retarget {
    /// The collection at this path, by its structure (FS-007).
    Collection(firecraft_model::firestore::CollectionPath),
    /// Every collection with this ID below `parent`, the database's root when `None`.
    Group {
        /// The collection ID.
        collection_id: String,
        /// The document below which it runs.
        parent: Option<firecraft_model::firestore::DocumentPath>,
    },
}

impl std::fmt::Debug for Retarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Collection(_) => "Collection(<path>)",
            Self::Group { .. } => "Group(<collection ID>)",
        })
    }
}

/// `query` run on `target` instead of its own: the same conditions, orders, cursors, limit and
/// projection, on another collection or collection group.
///
/// # Errors
///
/// [`TARGETS_INVALID`] with the rule `collection_id` for a collection ID that is no segment.
pub fn retarget(query: &Query, target: &Retarget) -> Result<Query, Error> {
    let moved = match target {
        Retarget::Collection(path) => {
            let segments = path.segments();
            let (collection_id, parent) = segments
                .split_last()
                .ok_or_else(|| targets_invalid(text!("collection_id")))?;
            Target {
                parent: parent.iter().cloned().map(ParentSegment::Id).collect(),
                collection_id: collection_id.clone(),
                all_descendants: false,
            }
        }
        Retarget::Group {
            collection_id,
            parent,
        } => Target::group(
            parent
                .iter()
                .flat_map(|parent| parent.segments().iter().cloned().map(ParentSegment::Id))
                .collect(),
            collection_id,
        )
        .ok_or_else(|| targets_invalid(text!("collection_id")))?,
    };
    let mut query = query.clone();
    query.target = moved;
    Ok(query)
}

/// The refusal of targets that cannot be run, naming `rule`.
#[must_use]
pub fn targets_invalid(rule: firecraft_model::StaticText) -> Error {
    Error::new(Category::InvalidInput, TARGETS_INVALID).with_fact(text!("rule"), rule)
}

#[cfg(test)]
mod tests;
