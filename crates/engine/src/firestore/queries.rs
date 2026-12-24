//! The rules of the query commands that are the engine's (spec 007, section 9), each a pure
//! function so that it is tested on its own:
//!
//! - **The read time** (FS-011): a later page is read at the first page's read time while that
//!   time is less than 55 minutes old by the device clock ([`read_time_usable`]).
//! - **The large read** (PRD-015, SEC-059): a read that would take the total of items above
//!   `safety.large_read_items` is made only once confirmed, and then no further than the number
//!   confirmed. [`judge_large_read`] judges it for every command that reads documents: a listing,
//!   a query, a run on several targets and a saved query.
//! - **The meter's path** (FS-140, PRD-052): a query is counted under its collection path, or
//!   under its collection ID for a collection group ([`query_path_key`]).
//! - **The checks' refusal** (FS-048): every violation a database of the edition refuses, in one
//!   error ([`check_violations`]).
//! - **The cursor of the next page** (FS-044): the last document of a page, handed to the caller
//!   as text it gives back unchanged ([`write_cursor`], [`read_cursor`]), with nothing but its name
//!   and what the order needs ([`ordered_part`]); after one that cannot be
//!   read, only while what the order needs of it could be ([`cursor_after_unread`]).
//! - **A target** (FS-211): a query moved to another collection or collection group
//!   ([`retarget`]).

use std::ops::RangeInclusive;
use std::time::Duration;

use firecraft_clients::firestore::{DOCUMENTS_ANSWER_LIMIT, MAX_VALUE_DEPTH};
use firecraft_model::firestore::query::{
    ParentSegment, Query, QueryViolation, Target, cursor_values, query_violations, written_order,
};
use firecraft_model::firestore::{DatabaseName, Document, Edition, Map, Timestamp, Value, rest};
use firecraft_model::json::{self, Limits, Style};
use firecraft_model::{Category, Error, ErrorCode, UtcTime, error_code, text};

use crate::command::{ConfirmText, Confirmation};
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

/// A read to judge, in items as PRD-015 counts them: what the service bills as one read, so a
/// document delivered and a document an offset skips (FS-044, FS-140).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadAsk {
    /// The documents loaded already.
    pub loaded: u64,
    /// The documents the query's offset skips: billed with its first page, and part of the total
    /// of every later one.
    pub skipped: u64,
    /// The documents the next page can deliver: its page size, or what is left of the query's own
    /// limit when that is less (FS-009). Nothing is sent for none.
    pub page: u64,
    /// How many times this is read: the targets of a run on several (FS-211), 1 for any other.
    pub times: u64,
    /// The documents that the pages after the first can deliver, of all targets together, where a
    /// run on several reads more than one page of some (FS-012).
    pub further: u64,
}

impl ReadAsk {
    /// A page of `size` entries of a listing, after `loaded`.
    #[must_use]
    pub const fn of_listing(loaded: u64, size: u64) -> Self {
        Self {
            loaded,
            skipped: 0,
            page: size,
            times: 1,
            further: 0,
        }
    }

    /// A page of `size` documents of `query` after `loaded`, on each of `times` targets.
    #[must_use]
    pub fn of_query(query: &Query, loaded: u64, size: u64, times: u64) -> Self {
        let left = query
            .limit
            .map_or(u64::MAX, |limit| u64::from(limit).saturating_sub(loaded));
        Self {
            loaded,
            skipped: query.offset.map_or(0, u64::from),
            page: size.min(left),
            times,
            further: 0,
        }
    }

    /// The same for a run on targets of which each reads as many pages as `pages` says.
    #[must_use]
    pub fn with_pages(self, query: &Query, size: u64, pages: impl Iterator<Item = u64>) -> Self {
        let each = |pages: u64| {
            let all = Self::of_query(query, self.loaded, size.saturating_mul(pages), 1);
            all.page.saturating_sub(self.page)
        };
        Self {
            further: pages.map(each).fold(0, u64::saturating_add),
            ..self
        }
    }

    /// The items read in all once this is read.
    #[must_use]
    pub const fn total(&self) -> u64 {
        self.loaded.saturating_add(self.further).saturating_add(
            self.skipped
                .saturating_add(self.page)
                .saturating_mul(self.times),
        )
    }

    /// The most documents a page may ask for when `confirmed` items were confirmed in all: the
    /// whole page when none had to be. 0 when nothing is left of that number.
    #[must_use]
    pub const fn page_within(&self, confirmed: Option<u64>) -> u64 {
        let Some(number) = confirmed else {
            return self.page;
        };
        let left = number
            .saturating_sub(self.loaded)
            .saturating_sub(self.skipped);
        if left < self.page { left } else { self.page }
    }
}

/// What a read may do (PRD-015).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LargeRead {
    /// The total stays within the threshold: it is read as asked.
    Within,
    /// The total would pass the threshold and no number confirms it: nothing is sent, and the
    /// caller is asked.
    Unconfirmed {
        /// The least number that confirms it: the threshold, or, once that many items are read
        /// or an offset skips them, the first number that lets the read go on.
        least: u64,
    },
    /// Confirmed: no more than `number` items are read in all.
    Confirmed {
        /// The number confirmed.
        number: u64,
    },
}

/// The one judgement of a large read (PRD-015), for every command that reads documents: `ask`
/// against `threshold`, with `confirmed`, the number the caller confirmed, if any.
#[must_use]
pub const fn judge_large_read(ask: &ReadAsk, threshold: u64, confirmed: Option<u64>) -> LargeRead {
    if ask.page == 0 || ask.total() <= threshold {
        return LargeRead::Within;
    }
    let first = ask.loaded.saturating_add(ask.skipped).saturating_add(1);
    let least = if first > threshold { first } else { threshold };
    match confirmed {
        Some(number) if number >= least => LargeRead::Confirmed { number },
        _ => LargeRead::Unconfirmed { least },
    }
}

/// The confirmation `ask` needs before it is read (PRD-015, SEC-059), with the fact `items`, the
/// total judged; `None` within `threshold`.
#[must_use]
pub fn large_read_asked(ask: &ReadAsk, threshold: u64) -> Option<Confirmation> {
    match judge_large_read(ask, threshold, None) {
        LargeRead::Within | LargeRead::Confirmed { .. } => None,
        LargeRead::Unconfirmed { least } => Some(Confirmation {
            text: ConfirmText::AtLeast(least),
            facts: vec![(text!("items"), ask.total().into())],
        }),
    }
}

/// The number of items `ask` may read in all, `None` when it needed no confirmation: judged
/// again where it is read, since the threshold or a saved query can have changed after the
/// engine compared the confirmation.
///
/// # Errors
///
/// [`crate::CONFIRMATION_REQUIRED`], as the engine gives it.
pub(crate) fn large_read_allowed(
    ask: &ReadAsk,
    threshold: u64,
    confirmed: Option<u64>,
) -> Result<Option<u64>, Error> {
    match judge_large_read(ask, threshold, confirmed) {
        LargeRead::Within => Ok(None),
        LargeRead::Confirmed { number } => Ok(Some(number)),
        LargeRead::Unconfirmed { .. } => Err(crate::dispatch::refusal(
            large_read_asked(ask, threshold).into_iter().collect(),
            confirmed.is_some(),
        )),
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
            error = error.with_fact(fact.name, fact.value.clone());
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

/// The part of `last` that the page after it starts from: its name and the values at the paths that
/// `query` is ordered by, those a projection hides included (FS-044). What is beside such a value
/// in its map is left out, and so is all else of the document (SEC-061).
#[must_use]
pub fn ordered_part(last: &Document, query: &Query) -> Document {
    let mut fields = Map::new();
    for order in &written_order(query) {
        let mut segments = order.field.segments().iter();
        let mut value = segments.next().and_then(|name| last.fields.get(name));
        for segment in segments {
            value = match value {
                Some(Value::Map(map)) => map.get(segment),
                _ => None,
            };
        }
        if let Some(value) = value {
            put_at(&mut fields, order.field.segments(), value);
        }
    }
    Document {
        path: last.path.clone(),
        fields,
        create_time: None,
        update_time: None,
    }
}

/// Puts `value` at the path `segments` of `fields`, with the maps above it.
fn put_at(fields: &mut Map, segments: &[String], value: &Value) {
    let Some((name, below)) = segments.split_first() else {
        return;
    };
    if below.is_empty() {
        fields.insert(name.clone(), value.clone());
        return;
    }
    let mut map = match fields.get(name) {
        Some(Value::Map(map)) => map.clone(),
        _ => Map::new(),
    };
    put_at(&mut map, below, value);
    fields.insert(name.clone(), Value::Map(map));
}

/// The cursor of the page after `last`, a document of `database`: its name and its fields in the
/// REST form, as one line of JSON. The caller gives it back as it is. It is made of an
/// [`ordered_part`].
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

/// The cursor of the page after `last`, a document of which only a part could be read: with no
/// value but those that the order of `query` needs, or `None` when one of them is missing. None is
/// guessed, since a page that began elsewhere would leave documents out, or repeat them, in silence
/// (FS-044, SEC-061).
#[must_use]
pub fn cursor_after_unread(
    last: &Document,
    query: &Query,
    database: &DatabaseName,
) -> Option<String> {
    cursor_values(&written_order(query), last, database).ok()?;
    Some(write_cursor(&ordered_part(last, query), database))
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
