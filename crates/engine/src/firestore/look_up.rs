//! What became of a change whose answer was lost, by its entry of the activity log (JOB-132,
//! JOB-260, FS-302), and what a change left of each document, as far as the entry tells it.
//!
//! [`look_up`] reads the documents of an entry once and judges each as the undo does: by the hash
//! the entry holds of what the change was to leave, of the fields that it wrote alone, and by the
//! state before it. The entry takes the outcome where every document tells the same; otherwise it
//! stays as it is. That the documents are as before does not say that the change was never made
//! once a later entry of the log can have left them so ([`After`]). Nothing is sent but the read.
//! What was read is told also when the log cannot take it. The parameters, which are cut (JOB-120),
//! are asked only for what to show, and only what has the entry's hash is shown ([`left`]).
//!
//! The entry is read by its number, and of the log only what comes after it.

use std::collections::{BTreeMap, BTreeSet};

use firecraft_clients::firestore::FirestoreDatabase;
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, FieldPath, Map, Timestamp, Value,
};
use firecraft_model::json::{self, Limits};
use firecraft_model::typed_json::{HashRule, decode};
use firecraft_model::{Category, Error, ErrorCode, StaticText, text};
use firecraft_store::Store;
use firecraft_store::activity::{self, ActivityEntry, Counts, Intended, Outcome};
use firecraft_store::errors::RECORD_UNREADABLE;
use firecraft_store::records::Environment;

use super::queries::{ReadAsk, large_read_allowed, large_read_asked};
use super::undo::{
    Back, ENTRY_NOT_FOUND, Recorded, entry_in, entry_of, recorded, same_target, too_early,
};
use super::writes::{NOT_APPLIED, State, UPDATE_MASK, hash, read};
use super::{Reach, masks};
use crate::command::{Confirmation, Context};
use crate::commands::connections::open;

/// A document of an entry as it is now.
pub(crate) struct LookedUp {
    pub(crate) path: DocumentPath,
    /// `None` where the entry does not tell.
    pub(crate) state: Option<State>,
    pub(crate) now: Option<Document>,
}

/// What a look-up found.
pub(crate) struct Found {
    /// The entry as it is in the log now, with the numbers of those whose change is undone; `None`
    /// once it is not there any more.
    pub(crate) entry: Option<(ActivityEntry, BTreeSet<u64>)>,
    /// The documents, in the entry's order; none when nothing was read.
    pub(crate) documents: Vec<LookedUp>,
    /// When those that are not there were not.
    pub(crate) gone_at: Option<Timestamp>,
    /// Whether the change was made: as the documents tell it, or the log where it knows for good.
    pub(crate) made: Option<bool>,
    /// The entry was given its outcome by this.
    pub(crate) settled: bool,
    /// Why the log does not say what the documents seem to.
    pub(crate) open: Option<Open>,
}

/// Why an entry does not take the outcome that its documents seem to tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Open {
    /// An undo of it was made or may have been, which leaves the documents as before too.
    Undone,
    /// A later entry of the log wrote the same, or may have: it can have put back what was before.
    WrittenSince,
    /// A later entry cannot be read, so it is not known whether it is one of those.
    LaterUnreadable,
    /// The log could not take the outcome, for this error.
    NotStored(ErrorCode),
    /// The entry is not in the log any more.
    Gone,
}

impl Open {
    pub(crate) const fn name(self) -> StaticText {
        match self {
            Self::Undone => text!("undone"),
            Self::WrittenSince => text!("written_since"),
            Self::LaterUnreadable => text!("later_unreadable"),
            Self::NotStored(_) => text!("not_stored"),
            Self::Gone => text!("entry_gone"),
        }
    }
}

/// Whether a look-up can tell what became of `entry`: its outcome is open, it holds the hashes of
/// what the change was to leave, and no undo of it stands.
pub(crate) fn tells(number: u64, entry: &ActivityEntry, undone: &BTreeSet<u64>) -> bool {
    is_open(entry)
        && !entry.intended.is_empty()
        && entry
            .hash_rule
            .is_some_and(|rule| HashRule::from_number(u64::from(rule)).is_ok())
        && !undone.contains(&number)
}

/// Whether what became of `entry` is not known for good: one that was not applied when it was
/// checked may have been since (JOB-132).
fn is_open(entry: &ActivityEntry) -> bool {
    match &entry.outcome {
        None | Some(Outcome::Unknown) => true,
        Some(Outcome::Failed { code, .. }) => code == NOT_APPLIED.as_str(),
        Some(Outcome::Succeeded | Outcome::Cancelled) => false,
    }
}

/// Whether the change of `entry` was made, or may have been.
fn may_have_been_made(entry: &ActivityEntry) -> bool {
    is_open(entry) || entry.outcome == Some(Outcome::Succeeded)
}

/// Whether the change of `entry` was made, where the log says so for good or nothing else will.
fn as_logged(entry: &ActivityEntry) -> Option<bool> {
    match &entry.outcome {
        Some(Outcome::Succeeded) => Some(true),
        Some(Outcome::Failed { .. } | Outcome::Cancelled) => Some(false),
        None | Some(Outcome::Unknown) => None,
    }
}

/// What the entries after one say of it.
struct After {
    /// See [`Back::undone`].
    undone: BTreeSet<u64>,
    /// Why documents that are as before do not say that the change was never made.
    open: Option<Open>,
}

impl After {
    async fn of(store: &Store, number: u64, entry: &ActivityEntry) -> Result<Self, Error> {
        let wrote = Wrote::of(entry);
        let mut back = Back::after(store, number).await?;
        let (mut put_back, mut written) = (false, false);
        loop {
            let entries = back.next().await?;
            if entries.is_empty() {
                break;
            }
            for (_, other) in entries.iter().filter(|(_, it)| may_have_been_made(it)) {
                if other.undoes == Some(number) {
                    put_back = true;
                } else if !written {
                    written = wrote.meets(other);
                }
            }
        }
        let open = if put_back {
            Some(Open::Undone)
        } else if written {
            Some(Open::WrittenSince)
        } else {
            (back.unreadable > 0).then_some(Open::LaterUnreadable)
        };
        Ok(Self {
            undone: back.undone,
            open,
        })
    }
}

/// What the change of an entry wrote: of each document its fields, or `None` for the whole of it.
struct Wrote<'a> {
    project: &'a str,
    /// An emulator holds other documents than the project whose ID it is given (JOB-140).
    emulated: bool,
    database: Option<&'a str>,
    documents: BTreeMap<&'a str, Option<&'a [String]>>,
}

impl<'a> Wrote<'a> {
    fn of(entry: &'a ActivityEntry) -> Self {
        let intended = entry.intended.iter();
        Self {
            project: &entry.project_id,
            emulated: is_emulated(entry),
            database: entry.database_id.as_deref(),
            documents: intended
                .map(|it: &Intended| (it.path.as_str(), it.mask.as_deref()))
                .collect(),
        }
    }

    /// Whether `other` wrote a part of the same, through whatever connection. One that does not say
    /// which fields it wrote may have written each.
    fn meets(&self, other: &ActivityEntry) -> bool {
        if other.project_id != self.project
            || is_emulated(other) != self.emulated
            || other.database_id.as_deref() != self.database
        {
            return false;
        }
        if other.intended.is_empty() {
            let named = u64::try_from(other.targets.len()).unwrap_or(u64::MAX);
            let mut targets = other.targets.iter();
            return named < other.target_count
                || targets.any(|path| self.documents.contains_key(path.as_str()));
        }
        other.intended.iter().any(|it| {
            let mine = self.documents.get(it.path.as_str());
            mine.is_some_and(|mine| match (mine, &it.mask) {
                (Some(mine), Some(theirs)) => overlap(mine, theirs),
                _ => true,
            })
        })
    }
}

fn is_emulated(entry: &ActivityEntry) -> bool {
    entry.environment == Environment::Local
}

/// Whether a path of the one mask is the same as one of the other, above it or below it. A path that
/// cannot be read may be any.
fn overlap(one: &[String], other: &[String]) -> bool {
    let read = |mask: &[String]| -> Option<Vec<FieldPath>> {
        mask.iter()
            .map(|path| FieldPath::parse(path).ok())
            .collect()
    };
    let (Some(one), Some(other)) = (read(one), read(other)) else {
        return true;
    };
    one.iter().any(|one| {
        let mut other = other.iter();
        other.any(|other| {
            let (one, other) = (one.segments(), other.segments());
            one.starts_with(other) || other.starts_with(one)
        })
    })
}

/// Finds out what became of the entry `number`, as the module documentation says.
///
/// # Errors
///
/// [`ENTRY_NOT_FOUND`]; `activity.undo_target_changed`; `activity.undo_too_early`;
/// `activity.undo_snapshot_mismatch`; the confirmation of a large read; the read's.
pub(crate) async fn look_up(
    context: &Context,
    reach: &Reach,
    database: &FirestoreDatabase,
    number: u64,
) -> Result<Found, Error> {
    let id = database.name().database();
    let (entry, after, rule, recorded) = {
        let mut slot = open(context).await?;
        let store = slot.store()?;
        let entry = entry_in(store, reach.connection(), id, number).await?;
        same_target(&entry, id, reach.record(), context)?;
        let after = After::of(store, number, &entry).await?;
        if !tells(number, &entry, &after.undone) {
            // One that was undone was made, whatever its own outcome says.
            let undone = is_open(&entry) && after.undone.contains(&number);
            return Ok(Found {
                made: as_logged(&entry).filter(|_| !undone),
                open: undone.then_some(Open::Undone),
                entry: Some((entry, after.undone)),
                documents: Vec::new(),
                gone_at: None,
                settled: false,
            });
        }
        too_early(&entry, context)?;
        let rule = HashRule::from_number(
            entry
                .hash_rule
                .map_or(HashRule::CURRENT.number(), u64::from),
        )?;
        let below_root = context.local().below_root();
        let recorded = recorded(store, number, &entry, database.name(), below_root).await?;
        (entry, after, rule, recorded)
    };
    let reads = u64::try_from(recorded.len()).unwrap_or(u64::MAX);
    large_read_allowed(
        &ReadAsk::of_listing(0, reads),
        reach.settings().large_read_threshold(),
        context.confirmed_items(),
    )?;
    let paths: Vec<DocumentPath> = recorded.iter().map(|one| one.path.clone()).collect();
    let now = read(reach, database, &paths).await?;
    let documents: Vec<LookedUp> = recorded
        .iter()
        .zip(now.documents)
        .map(|(one, now)| LookedUp {
            path: one.path.clone(),
            state: one.state(rule, now.as_ref(), database.name()),
            now,
        })
        .collect();
    let every = |state: State| documents.iter().all(|one| one.state == Some(state));
    let told = if every(State::Intended) {
        Some(true)
    } else {
        every(State::Before).then_some(false)
    };
    let end = settle(context, reach, id, number, told).await;
    let end = end.unwrap_or_else(|error| End::unstored(entry, after, told, &error));
    Ok(Found {
        entry: end.entry,
        documents,
        gone_at: now.gone_at,
        made: end.made,
        settled: end.settled,
        open: end.open,
    })
}

/// What a look-up of the entry `number` asks before it reads many documents (PRD-015).
///
/// # Errors
///
/// The store's.
pub(crate) async fn confirmation(
    context: &Context,
    number: u64,
) -> Result<Option<Confirmation>, Error> {
    let mut slot = open(context).await?;
    let store = slot.store()?;
    let entry = match entry_of(store, number).await {
        Ok(entry) => entry,
        // The look-up itself says so.
        Err(error) if error.code() == ENTRY_NOT_FOUND || error.code() == RECORD_UNREADABLE => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let (settings, _) = crate::commands::settings::load_or_unread(store).await?;
    let reads = u64::try_from(entry.intended.len()).unwrap_or(u64::MAX);
    let asked = large_read_asked(
        &ReadAsk::of_listing(0, reads),
        settings.large_read_threshold(),
    );
    if asked.is_none() {
        return Ok(None);
    }
    let undone = Back::undone_after(store, number).await?;
    Ok(asked.filter(|_| tells(number, &entry, &undone)))
}

/// How a look-up ends.
struct End {
    entry: Option<(ActivityEntry, BTreeSet<u64>)>,
    made: Option<bool>,
    settled: bool,
    open: Option<Open>,
}

impl End {
    /// The end when the log could not take what the documents told, for `error`: by the entry and
    /// those after it as they were before the documents were read.
    fn unstored(entry: ActivityEntry, after: After, told: Option<bool>, error: &Error) -> Self {
        let gone = error.code() == ENTRY_NOT_FOUND;
        let open = after.open.filter(|_| told == Some(false));
        let made = told.filter(|_| open.is_none());
        // Only what the entry did not say already was to be written.
        let new = told.is_some() && told != as_logged(&entry);
        let why = if gone {
            Some(Open::Gone)
        } else {
            new.then(|| Open::NotStored(error.code()))
        };
        Self {
            entry: (!gone).then_some((entry, after.undone)),
            made,
            settled: false,
            open: open.filter(|_| !gone).or(why),
        }
    }
}

/// Completes the entry `number` with what its documents `told`, unless its outcome was settled
/// since it was judged, says the same already, or a later entry can have left them so.
async fn settle(
    context: &Context,
    reach: &Reach,
    database: &str,
    number: u64,
    told: Option<bool>,
) -> Result<End, Error> {
    let mut slot = open(context).await?;
    let store = slot.store()?;
    let mut entry = entry_in(store, reach.connection(), database, number).await?;
    let after = After::of(store, number, &entry).await?;
    let end = |entry, made, settled, open| End {
        entry: Some((entry, after.undone.clone())),
        made,
        settled,
        open,
    };
    if !is_open(&entry) {
        let made = as_logged(&entry);
        return Ok(end(entry, made, false, None));
    }
    let Some(made) = told else {
        return Ok(end(entry, None, false, None));
    };
    if !made && after.open.is_some() {
        return Ok(end(entry, None, false, after.open));
    }
    if !made && as_logged(&entry) == Some(false) {
        return Ok(end(entry, Some(false), false, None));
    }
    let outcome = if made {
        Outcome::Succeeded
    } else {
        Outcome::Failed {
            category: Category::Network.as_str().to_owned(),
            code: NOT_APPLIED.as_str().to_owned(),
        }
    };
    let items = entry.target_count;
    let counts = Counts {
        changed: if made { items } else { 0 },
        failed: if made { 0 } else { items },
        skipped: entry.counts.map_or(0, |counts| counts.skipped),
    };
    if !activity::complete(store, number, outcome.clone(), counts).await? {
        return Err(Error::new(Category::NotFound, ENTRY_NOT_FOUND));
    }
    entry.outcome = Some(outcome);
    entry.counts = Some(counts);
    drop(slot);
    context.local().changed(|changes| changes.activity = true);
    Ok(End {
        entry: Some((entry, after.undone)),
        made: Some(made),
        settled: true,
        open: None,
    })
}

// ----- what a change left -----------------------------------------------------------------------

/// What the change of an entry left of a document: its fields, or `None` for no document.
pub(crate) type Left = Option<Map>;

/// The values of the parameters that an entry kept whole.
struct Values {
    /// The fields written into one document.
    fields: Option<Map>,
    /// They are the whole document.
    whole: bool,
    /// The values given to a field of several documents, each once.
    added: Vec<Value>,
}

impl Values {
    fn of(parameters: &str, this: &DatabaseName) -> Self {
        let mut values = Self {
            fields: None,
            whole: true,
            added: Vec::new(),
        };
        let limits = Limits {
            max_bytes: usize::MAX,
            max_depth: usize::MAX,
        };
        let Ok(json::Value::Object(members)) = json::read(parameters.as_bytes(), limits) else {
            return values;
        };
        for (name, member) in &members {
            if name == UPDATE_MASK {
                values.whole = false;
            } else if name == "values"
                && let json::Value::Array(added) = member
            {
                for value in added.iter().filter_map(|value| decode(value, this).ok()) {
                    if !values.added.contains(&value) {
                        values.added.push(value);
                    }
                }
            } else if name == "fields"
                && let Ok(Value::Map(fields)) = decode(member, this)
            {
                values.fields = Some(fields);
            }
        }
        values
    }

    /// What the change can have left of a document that was `before`, with `mask` for one of some
    /// fields. Which of them it was, the entry's hash says.
    fn candidates(&self, before: Option<&Map>, mask: Option<&[FieldPath]>) -> Vec<Map> {
        let mut all = Vec::new();
        if self.whole {
            all.extend(self.fields.clone());
        }
        let (Some(before), Some(mask)) = (before, mask) else {
            return all;
        };
        let with = |values: &dyn Fn(&FieldPath) -> Option<Value>| {
            let mut after = before.clone();
            for path in mask {
                masks::set(&mut after, path, values(path));
            }
            after
        };
        all.push(with(&|_| None));
        if let Some(fields) = &self.fields {
            all.push(with(&|path| masks::value_at(fields, path).cloned()));
        }
        match mask {
            [_] => all.extend(
                self.added
                    .iter()
                    .map(|value| with(&|_| Some(value.clone()))),
            ),
            // A field that was given another name.
            [one, other] => {
                for (from, to) in [(one, other), (other, one)] {
                    let value = masks::value_at(before, from);
                    if value.is_some() && masks::value_at(before, to).is_none() {
                        all.push(with(&|path| value.filter(|_| path == to).cloned()));
                    }
                }
            }
            _ => {}
        }
        all
    }
}

/// What the change of `entry` left of each of its documents, `None` where the entry does not tell:
/// what its earlier versions and its parameters make possible, and its hash proves.
pub(crate) fn left(
    entry: &ActivityEntry,
    recorded: &[Recorded],
    this: &DatabaseName,
) -> Vec<Option<Left>> {
    let rule = entry
        .hash_rule
        .and_then(|rule| HashRule::from_number(u64::from(rule)).ok());
    let Some(rule) = rule else {
        return recorded.iter().map(|_| None).collect();
    };
    let values = Values::of(&entry.parameters, this);
    recorded
        .iter()
        .map(|one| {
            let Some(intended) = &one.intended else {
                return Some(None);
            };
            let mask = one.mask.as_deref();
            let before = one.before.as_ref().map(|before| &before.fields);
            values
                .candidates(before, mask)
                .into_iter()
                .find(|after| hash(rule, &one.path, after, mask, this) == *intended)
                .map(Some)
        })
        .collect()
}

/// The error of a change that was sent, with the entry that a look-up of it names.
pub(crate) fn with_entry(error: Error, number: u64) -> Error {
    error.with_fact(text!("entry"), number)
}
