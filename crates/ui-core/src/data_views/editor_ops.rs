//! What the typed editors do to the drafts of a record (UX-113, FS-081 to FS-085): each change
//! is made after the entries are drawn, on the entry an index path names. Nothing here draws.

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Kind};

use super::diff::{DiffPath, Step};
use super::editors::{Draft, Entry};
use super::list::touch;

/// A change of type being looked at (FS-085): the value's place, the type chosen, and whether
/// the loss is confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changing {
    pub at: Vec<usize>,
    pub kind: Option<Kind>,
    pub loss_confirmed: bool,
}

/// A change to the entries, made after they are drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Remove(Vec<usize>),
    Move(Vec<usize>, bool),
    Add(Vec<usize>, Kind),
    /// A new item of this type before the item at the path.
    Insert(Vec<usize>, Kind),
    Replace(Vec<usize>, Draft),
    /// Remove the other entry of the map at the path that has this one's name (FS-084's
    /// confirmed replacement).
    ReplaceNamesake(Vec<usize>),
    Changing(Option<Changing>),
}

/// The draft at index path `at` among `entries`.
pub fn draft_at<'a>(entries: &'a mut [Entry], at: &[usize]) -> Option<&'a mut Draft> {
    let (first, rest) = at.split_first()?;
    let mut draft = &mut entries.get_mut(*first)?.draft;
    for index in rest {
        draft = match draft {
            Draft::Map(entries) => &mut entries.get_mut(*index)?.draft,
            Draft::Array(items) => items.get_mut(*index)?,
            _ => return None,
        };
    }
    Some(draft)
}

pub fn apply(
    entries: &mut Vec<Entry>,
    op: Op,
    changing: &mut Option<Changing>,
    this: &DatabaseName,
) {
    match op {
        Op::Remove(at) => {
            let Some((last, parent)) = at.split_last() else {
                return;
            };
            if parent.is_empty() {
                if *last < entries.len() {
                    entries.remove(*last);
                }
            } else {
                match draft_at(entries, parent) {
                    Some(Draft::Map(children)) if *last < children.len() => {
                        children.remove(*last);
                    }
                    Some(Draft::Array(items)) if *last < items.len() => {
                        items.remove(*last);
                    }
                    _ => {}
                }
            }
            *changing = None;
        }
        Op::Move(at, up) => {
            let Some((last, parent)) = at.split_last() else {
                return;
            };
            let target = if up {
                last.checked_sub(1)
            } else {
                last.checked_add(1)
            };
            if let (Some(Draft::Array(items)), Some(target)) = (draft_at(entries, parent), target)
                && target < items.len()
            {
                items.swap(*last, target);
            }
            *changing = None;
        }
        Op::Add(at, kind) => {
            let Some(new) = Draft::new(kind, this) else {
                return;
            };
            if at.is_empty() {
                entries.push(Entry {
                    name: String::new(),
                    draft: new,
                });
                return;
            }
            match draft_at(entries, &at) {
                Some(Draft::Map(children)) => children.push(Entry {
                    name: String::new(),
                    draft: new,
                }),
                Some(Draft::Array(items)) => items.push(new),
                _ => {}
            }
        }
        Op::Insert(at, kind) => {
            let (Some((index, parent)), Some(new)) = (at.split_last(), Draft::new(kind, this))
            else {
                return;
            };
            if let Some(Draft::Array(items)) = draft_at(entries, parent) {
                items.insert((*index).min(items.len()), new);
            }
            *changing = None;
        }
        Op::Replace(at, draft) => {
            // A change of type is offered for no value that holds one FireCraft does not edit; one
            // asked for before the value came to hold it is not made (FS-094).
            if let Some(slot) = draft_at(entries, &at)
                && !holds_read_only(slot)
            {
                *slot = draft;
            }
            *changing = None;
        }
        Op::ReplaceNamesake(at) => {
            let Some((last, parent)) = at.split_last() else {
                return;
            };
            let siblings = if parent.is_empty() {
                Some(&mut *entries)
            } else {
                match draft_at(entries, parent) {
                    Some(Draft::Map(children)) => Some(children),
                    _ => None,
                }
            };
            if let Some(siblings) = siblings
                && let Some(name) = siblings.get(*last).map(|entry| entry.name.clone())
                && let Some(other) = siblings
                    .iter()
                    .enumerate()
                    .position(|(index, entry)| index != *last && entry.name == name)
            {
                siblings.remove(other);
            }
        }
        Op::Changing(next) => *changing = next,
    }
}

/// The record path of index path `at`: field names through maps, indexes through arrays.
pub fn record_path(entries: &[Entry], at: &[usize]) -> DiffPath {
    let mut steps = Vec::new();
    let Some((first, rest)) = at.split_first() else {
        return DiffPath(steps);
    };
    let Some(entry) = entries.get(*first) else {
        return DiffPath(steps);
    };
    steps.push(Step::Field(entry.name.clone()));
    let mut draft = &entry.draft;
    for index in rest {
        match draft {
            Draft::Map(children) => {
                let Some(child) = children.get(*index) else {
                    break;
                };
                steps.push(Step::Field(child.name.clone()));
                draft = &child.draft;
            }
            Draft::Array(items) => {
                let Some(item) = items.get(*index) else {
                    break;
                };
                steps.push(Step::Index(*index));
                draft = item;
            }
            _ => break,
        }
    }
    DiffPath(steps)
}

/// The name of one input of the value `label` names: its type, or a part of it (UX-128).
pub fn named(label: &str, part: &str) -> String {
    tr!("{value}: {part}", value = label, part = part)
}

/// Whether a draft is, or holds, a value FireCraft does not edit (FS-094): [`Draft::of`] carries
/// each one whole as [`Draft::ReadOnly`], as the value itself says
/// ([`firecraft_model::firestore::Value::is_read_only`]).
pub fn holds_read_only(draft: &Draft) -> bool {
    touch(1);
    match draft {
        Draft::ReadOnly(_) => true,
        Draft::Map(entries) => entries.iter().any(|entry| holds_read_only(&entry.draft)),
        Draft::Array(items) => items.iter().any(holds_read_only),
        _ => false,
    }
}
