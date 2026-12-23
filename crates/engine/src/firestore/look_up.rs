//! What became of a change whose answer was lost, by its entry of the activity log (JOB-132,
//! JOB-260, FS-302), and what a change left of each document, as far as the entry tells it.
//!
//! [`look_up`] reads the documents of an entry once and judges each as the undo does: by the hash
//! the entry holds of what the change was to leave, of the fields that it wrote alone, and by the
//! state before it. The entry takes the outcome where every document tells the same; otherwise it
//! stays as it is. Nothing is sent but the read. The parameters, which are cut (JOB-120), are asked
//! only for what to show, and only what has the entry's hash is shown ([`left`]).

use std::collections::BTreeSet;

use firecraft_clients::firestore::FirestoreDatabase;
use firecraft_model::firestore::{DatabaseName, Document, DocumentPath, FieldPath, Map, Value};
use firecraft_model::json::{self, Limits};
use firecraft_model::typed_json::{HashRule, decode};
use firecraft_model::{Category, Error, text};
use firecraft_store::activity::{self, ActivityEntry, Counts, Outcome};

use super::queries::{ReadAsk, large_read_allowed, large_read_asked};
use super::undo::{ENTRY_NOT_FOUND, Recorded, recorded, same_target, too_early, undone};
use super::writes::{NOT_APPLIED, State, UPDATE_MASK, hash, read};
use super::{Reach, masks};
use crate::command::{Confirmation, Context};
use crate::commands::connections::open;
use crate::local::Slot;

/// A document of an entry as it is now.
pub(crate) struct LookedUp {
    pub(crate) path: DocumentPath,
    /// `None` where the entry does not tell.
    pub(crate) state: Option<State>,
    pub(crate) now: Option<Document>,
}

/// What a look-up found.
#[derive(Default)]
pub(crate) struct Found {
    /// The documents, in the entry's order; none when nothing was read.
    pub(crate) documents: Vec<LookedUp>,
    /// The entry was given its outcome by this.
    pub(crate) settled: bool,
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

/// The entry `number` of this connection and database, with every entry there is.
async fn entry_here(
    slot: &mut Slot,
    reach: &Reach,
    database: &str,
    number: u64,
) -> Result<(ActivityEntry, Vec<(u64, ActivityEntry)>), Error> {
    let entries = activity::entries(slot.store()?).await?;
    let entry = entries
        .iter()
        .find(|(of, entry)| {
            *of == number
                && entry.connection_id == *reach.connection()
                && entry.database_id.as_deref() == Some(database)
        })
        .map(|(_, entry)| entry.clone())
        .ok_or_else(|| Error::new(Category::NotFound, ENTRY_NOT_FOUND))?;
    Ok((entry, entries))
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
    let (entry, rule, recorded) = {
        let mut slot = open(context).await?;
        let (entry, entries) = entry_here(&mut slot, reach, id, number).await?;
        same_target(&entry, id, reach.record(), context)?;
        if !tells(number, &entry, &undone(&entries)) {
            return Ok(Found::default());
        }
        too_early(&entry, context)?;
        let rule = HashRule::from_number(
            entry
                .hash_rule
                .map_or(HashRule::CURRENT.number(), u64::from),
        )?;
        let below_root = context.local().below_root();
        let recorded = recorded(slot.store()?, number, &entry, database.name(), below_root).await?;
        (entry, rule, recorded)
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
        .zip(now)
        .map(|(one, now)| LookedUp {
            path: one.path.clone(),
            state: one.state(rule, now.as_ref(), database.name()),
            now,
        })
        .collect();
    let every = |state: State| documents.iter().all(|one| one.state == Some(state));
    let outcome = if every(State::Intended) {
        Some(Outcome::Succeeded)
    } else if every(State::Before) {
        Some(Outcome::Failed {
            category: Category::Network.as_str().to_owned(),
            code: NOT_APPLIED.as_str().to_owned(),
        })
    } else {
        None
    };
    let settled = match outcome {
        Some(outcome) => settle(context, reach, id, (number, &entry), outcome).await?,
        None => false,
    };
    Ok(Found { documents, settled })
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
    let entries = activity::entries(store).await?;
    let entry = entries.iter().find(|(of, _)| *of == number);
    let reads = entry
        .filter(|(_, entry)| tells(number, entry, &undone(&entries)))
        .map_or(0, |(_, entry)| entry.intended.len());
    let (settings, _) = crate::commands::settings::load_or_unread(store).await?;
    let reads = ReadAsk::of_listing(0, u64::try_from(reads).unwrap_or(u64::MAX));
    Ok(large_read_asked(&reads, settings.large_read_threshold()))
}

/// Completes the entry with `outcome`, unless it was changed since it was judged, or says the same
/// already. Whether it was.
async fn settle(
    context: &Context,
    reach: &Reach,
    database: &str,
    (number, was): (u64, &ActivityEntry),
    outcome: Outcome,
) -> Result<bool, Error> {
    let made = outcome == Outcome::Succeeded;
    let failed_already = matches!(was.outcome, Some(Outcome::Failed { .. }));
    if !made && failed_already {
        return Ok(false);
    }
    let settled = {
        let mut slot = open(context).await?;
        let (now, entries) = entry_here(&mut slot, reach, database, number).await?;
        if now.outcome != was.outcome {
            return Ok(false);
        }
        // An undo that was made, or may have been, leaves the documents as before too: they do not
        // say then that the change was never made.
        let put_back = entries.iter().any(|(_, other)| {
            other.undoes == Some(number)
                && matches!(
                    other.outcome,
                    None | Some(Outcome::Unknown | Outcome::Succeeded)
                )
        });
        if !made && put_back {
            return Ok(false);
        }
        let items = now.target_count;
        let counts = Counts {
            changed: if made { items } else { 0 },
            failed: if made { 0 } else { items },
            skipped: now.counts.map_or(0, |counts| counts.skipped),
        };
        activity::complete(slot.store()?, number, outcome, counts).await?
    };
    if settled {
        context.local().changed(|changes| changes.activity = true);
    }
    Ok(settled)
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
