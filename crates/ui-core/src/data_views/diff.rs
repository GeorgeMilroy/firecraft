//! The comparison of two versions (UX-114), as pure functions: two versions of a record field
//! by field, by field path with nested maps and arrays included, and two texts line by line.
//!
//! Two values are the same exactly when JOB-040's equality says so (`Value`'s `PartialEq`):
//! the same type and the same value, every NaN equal to every NaN, −0.0 apart from +0.0, an
//! integer never equal to a double. A map and a map are compared field by field and an array
//! and an array item by item, at any depth; any other pair that is not the same is one change of
//! the whole value. A value FireCraft does not edit (FS-094) is compared whole.
//!
//! The changes of a record, applied in their order to the first version, give the second
//! ([`apply`]). An array's items are compared by position: the items both versions have are
//! compared where they stand, and the items only the longer one has are added or removed at its
//! end, so that a removed item is always at the end of what is left.
//!
//! [`update_mask`] turns the changes into the field paths FS-087 names in an update's mask: a
//! changed field inside a map by its full path, any change inside an array by the array's field.

use std::collections::HashSet;
use std::hash::Hash;

use firecraft_model::firestore::{FieldPath, Map, Value};

use super::list::touch;
use crate::tokens::data::TEXT_DIFF_CELLS;

/// One step of the path to a change: a field of a map, or an item of an array, from 0.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Step {
    Field(String),
    Index(usize),
}

/// The path of a change from the top of the record.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DiffPath(pub Vec<Step>);

impl DiffPath {
    /// The path as a person reads it: field names joined by dots, quoted as KC-480 quotes
    /// them where they need it (FS-084), and an item's index in brackets (`items[2].name`).
    /// It is text from outside: the caller draws it inert.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = String::new();
        for step in &self.0 {
            match step {
                Step::Field(name) => {
                    if !out.is_empty() {
                        out.push('.');
                    }
                    let quoted = FieldPath::of(name)
                        .map_or_else(|| format!("`{name}`"), |path| path.format());
                    out.push_str(&quoted);
                }
                Step::Index(index) => {
                    out.push('[');
                    out.push_str(&index.to_string());
                    out.push(']');
                }
            }
        }
        out
    }

    /// The path of the field an update's mask names for this change (FS-087): the field names
    /// up to the first array item.
    #[must_use]
    pub fn mask_path(&self) -> Option<FieldPath> {
        let names = self
            .0
            .iter()
            .map_while(|step| match step {
                Step::Field(name) => Some(name.clone()),
                Step::Index(_) => None,
            })
            .collect::<Vec<_>>();
        FieldPath::new(names)
    }

    /// The path one step further.
    #[must_use]
    pub fn with(&self, step: Step) -> Self {
        let mut steps = self.0.clone();
        steps.push(step);
        Self(steps)
    }
}

/// What a change does, marked `+`, `−` and `~` (UX-114).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// Only the second version has it.
    Added,
    /// Only the first version has it.
    Removed,
    /// Both have it, and it is not the same.
    Changed,
}

impl ChangeKind {
    /// The mark drawn beside the change, besides its color (UX-123).
    #[must_use]
    pub const fn mark(self) -> char {
        match self {
            Self::Added => '+',
            Self::Removed => '\u{2212}',
            Self::Changed => '~',
        }
    }
}

/// One difference between two versions of a record.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: ChangeKind,
    pub path: DiffPath,
    /// The value in the first version; `None` when it was added.
    pub before: Option<Value>,
    /// The value in the second version; `None` when it was removed.
    pub after: Option<Value>,
}

/// The differences between two versions of a record, either of which may not exist (a record
/// created, or deleted).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecordDiff {
    /// Whether the first version exists.
    pub before_exists: bool,
    /// Whether the second version exists.
    pub after_exists: bool,
    /// The changes, in the order of the fields (their names' UTF-8 order) and, inside an array,
    /// of its items.
    pub changes: Changes,
}

/// The changes between two versions, which may be as many as a document has values. Whoever
/// reads them is counted in debug builds (see [`touched`](super::list::touched)); how many there
/// are of each kind is counted once, as they are found, so that a frame can say it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    all: Vec<Change>,
    counts: Counts,
}

/// How many values a comparison found to be added, changed and removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

impl Changes {
    fn push(&mut self, change: Change) {
        let count = match change.kind {
            ChangeKind::Added => &mut self.counts.added,
            ChangeKind::Changed => &mut self.counts.changed,
            ChangeKind::Removed => &mut self.counts.removed,
        };
        *count = count.saturating_add(1);
        self.all.push(change);
    }

    /// How many there are of each kind, without a look at them.
    #[must_use]
    pub const fn counts(&self) -> Counts {
        self.counts
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.all.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&Change> {
        touch(1);
        self.all.get(index)
    }

    /// Those from `from` up to `to`, as far as there are any.
    pub fn between(&self, from: usize, to: usize) -> impl Iterator<Item = &Change> {
        let all = self.all.iter().take(to).skip(from);
        all.inspect(|_| touch(1))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Change> {
        self.between(0, self.len())
    }
}

impl RecordDiff {
    /// Whether the two versions are the same: both absent, or both present with no change.
    #[must_use]
    pub fn is_same(&self) -> bool {
        self.before_exists == self.after_exists && self.changes.is_empty()
    }
}

/// One step of the path to a change, borrowed from the versions compared.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StepRef<'a> {
    Field(&'a str),
    Index(usize),
}

impl DiffPath {
    /// The path of borrowed `steps`.
    pub(super) fn of(steps: &[StepRef<'_>]) -> Self {
        Self(
            steps
                .iter()
                .map(|step| match step {
                    StepRef::Field(name) => Step::Field((*name).to_owned()),
                    StepRef::Index(index) => Step::Index(*index),
                })
                .collect(),
        )
    }
}

/// One difference, borrowed from the versions compared.
pub(super) struct ChangeRef<'a, 'p> {
    pub kind: ChangeKind,
    pub path: &'p [StepRef<'a>],
    pub before: Option<&'a Value>,
    pub after: Option<&'a Value>,
}

/// Compares two versions of a record's fields; `None` is a version that does not exist.
#[must_use]
pub fn diff_fields(before: Option<&Map>, after: Option<&Map>) -> RecordDiff {
    let empty = Map::new();
    let mut changes = Changes::default();
    each_change(
        before.unwrap_or(&empty),
        after.unwrap_or(&empty),
        &mut |change| {
            changes.push(Change {
                kind: change.kind,
                path: DiffPath::of(change.path),
                before: change.before.cloned(),
                after: change.after.cloned(),
            });
        },
    );
    RecordDiff {
        before_exists: before.is_some(),
        after_exists: after.is_some(),
        changes,
    }
}

/// Calls `found` with each difference between two versions of a record's fields, in the order of
/// [`RecordDiff::changes`]. Each value of the two is walked once, and nothing is copied: a caller
/// that keeps few of the changes pays for those alone.
pub(super) fn each_change<'a>(
    before: &'a Map,
    after: &'a Map,
    found: &mut dyn FnMut(ChangeRef<'a, '_>),
) {
    Walk {
        path: Vec::new(),
        found,
    }
    .maps(before, after);
}

/// The walk of two versions: the path of what is being compared, and who is told of a change.
struct Walk<'a, 'f> {
    path: Vec<StepRef<'a>>,
    found: &'f mut dyn FnMut(ChangeRef<'a, '_>),
}

impl<'a> Walk<'a, '_> {
    fn found_at(&mut self, step: StepRef<'a>, before: Option<&'a Value>, after: Option<&'a Value>) {
        self.path.push(step);
        self.found_here(before, after);
        self.path.pop();
    }

    fn found_here(&mut self, before: Option<&'a Value>, after: Option<&'a Value>) {
        let kind = match (before, after) {
            (None, _) => ChangeKind::Added,
            (_, None) => ChangeKind::Removed,
            _ => ChangeKind::Changed,
        };
        (self.found)(ChangeRef {
            kind,
            path: &self.path,
            before,
            after,
        });
    }

    fn maps(&mut self, before: &'a Map, after: &'a Map) {
        // Both maps list their names in the same order, so one merge walks them.
        let mut left = before.iter().peekable();
        let mut right = after.iter().peekable();
        loop {
            let order = match (left.peek(), right.peek()) {
                (None, None) => break,
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some((left, _)), Some((right, _))) => left.as_str().cmp(right.as_str()),
            };
            let old = if order.is_le() { left.next() } else { None };
            let new = if order.is_ge() { right.next() } else { None };
            match (old, new) {
                (Some((name, old)), Some((_, new))) => {
                    self.path.push(StepRef::Field(name));
                    self.values(old, new);
                    self.path.pop();
                }
                (Some((name, old)), None) => {
                    self.found_at(StepRef::Field(name), Some(old), None);
                }
                (None, Some((name, new))) => {
                    self.found_at(StepRef::Field(name), None, Some(new));
                }
                (None, None) => break,
            }
        }
    }

    fn values(&mut self, before: &'a Value, after: &'a Value) {
        match (before, after) {
            (Value::Map(left), Value::Map(right))
                if !before.is_read_only() && !after.is_read_only() =>
            {
                self.maps(left, right);
            }
            (Value::Array(left), Value::Array(right)) => {
                for (index, (left, right)) in left.iter().zip(right).enumerate() {
                    self.path.push(StepRef::Index(index));
                    self.values(left, right);
                    self.path.pop();
                }
                for (index, value) in left.iter().enumerate().skip(right.len()) {
                    self.found_at(StepRef::Index(index), Some(value), None);
                }
                for (index, value) in right.iter().enumerate().skip(left.len()) {
                    self.found_at(StepRef::Index(index), None, Some(value));
                }
            }
            _ if before == after => {}
            _ => self.found_here(Some(before), Some(after)),
        }
    }
}

/// The first version with `diff`'s changes applied in their order: the second version, when
/// `diff` was made from the two. `None` when the second version does not exist. A change whose
/// path does not lead anywhere in what it is applied to is left out.
#[must_use]
pub fn apply(before: Option<&Map>, diff: &RecordDiff) -> Option<Map> {
    if !diff.after_exists {
        return None;
    }
    let mut fields = before.cloned().unwrap_or_default();
    for change in diff.changes.iter() {
        apply_change(&mut fields, &change.path.0, change.after.as_ref());
    }
    Some(fields)
}

fn apply_change(fields: &mut Map, path: &[Step], after: Option<&Value>) {
    let Some((Step::Field(name), rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        match after {
            Some(value) => {
                fields.insert(name.clone(), value.clone());
            }
            None => {
                fields.remove(name);
            }
        }
    } else if let Some(value) = fields.get_mut(name) {
        apply_in_value(value, rest, after);
    }
}

fn apply_in_value(value: &mut Value, path: &[Step], after: Option<&Value>) {
    match value {
        Value::Map(map) => apply_change(map, path, after),
        Value::Array(items) => {
            let Some((Step::Index(index), rest)) = path.split_first() else {
                return;
            };
            let index = *index;
            if rest.is_empty() {
                match after {
                    // An added item stands at the end; one that replaces stands where it was.
                    Some(new) if index < items.len() => {
                        if let Some(slot) = items.get_mut(index) {
                            *slot = new.clone();
                        }
                    }
                    Some(new) if index == items.len() => items.push(new.clone()),
                    Some(_) => {}
                    // A removed item is at the end of what is left: the array ends there.
                    None => items.truncate(index),
                }
            } else if let Some(item) = items.get_mut(index) {
                apply_in_value(item, rest, after);
            }
        }
        _ => {}
    }
}

/// The field paths an update's mask lists for `changes` (FS-087), each once, in the order of
/// the changes: a changed field inside a map by its full path, any change inside an array by
/// the array's field, a removed field by its path.
#[must_use]
pub fn update_mask(changes: &Changes) -> Vec<FieldPath> {
    distinct(changes.iter().filter_map(|change| change.path.mask_path()))
}

/// Each of `items` once, in the order it first appears. Each is looked up in a set, never
/// compared with all those before it.
fn distinct<T: Clone + Eq + Hash>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

/// What a line of a text comparison is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LineKind {
    /// In both texts.
    Same,
    /// Only in the second text.
    Added,
    /// Only in the first text.
    Removed,
}

/// One line of a text comparison, with its number in each text, from 1, where it has one.
#[derive(Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: LineKind,
    pub before: Option<usize>,
    pub after: Option<usize>,
    pub text: String,
}

/// Two texts compared line by line: the lines of both in order, each the same, added or
/// removed, with as many lines kept the same as the longest common sequence allows. When the
/// lines that differ between the common start and end are too many to compare
/// ([`TEXT_DIFF_CELLS`]), those of the first text are all removed and those of the second all
/// added: still a true comparison, only a longer one.
#[must_use]
pub fn diff_lines(before: &str, after: &str) -> Vec<Line> {
    let left = before.split('\n').collect::<Vec<_>>();
    let right = after.split('\n').collect::<Vec<_>>();
    let prefix = left.iter().zip(&right).take_while(|(a, b)| a == b).count();
    let suffix = left
        .iter()
        .skip(prefix)
        .rev()
        .zip(right.iter().skip(prefix).rev())
        .take_while(|(a, b)| a == b)
        .count();
    let left_middle = left
        .get(prefix..left.len().saturating_sub(suffix))
        .unwrap_or_default();
    let right_middle = right
        .get(prefix..right.len().saturating_sub(suffix))
        .unwrap_or_default();

    let mut out = Vec::with_capacity(left.len().max(right.len()));
    let mut numbers = Numbers::default();
    for line in left.iter().take(prefix) {
        out.push(numbers.same(line));
    }
    for (kind, line) in middle(left_middle, right_middle) {
        out.push(match kind {
            LineKind::Same => numbers.same(line),
            LineKind::Added => numbers.added(line),
            LineKind::Removed => numbers.removed(line),
        });
    }
    for line in left.iter().skip(left.len().saturating_sub(suffix)) {
        out.push(numbers.same(line));
    }
    out
}

/// The numbers of the next line of each text.
#[derive(Default)]
struct Numbers {
    before: usize,
    after: usize,
}

impl Numbers {
    fn same(&mut self, text: &str) -> Line {
        self.before = self.before.saturating_add(1);
        self.after = self.after.saturating_add(1);
        Line {
            kind: LineKind::Same,
            before: Some(self.before),
            after: Some(self.after),
            text: text.to_owned(),
        }
    }

    fn added(&mut self, text: &str) -> Line {
        self.after = self.after.saturating_add(1);
        Line {
            kind: LineKind::Added,
            before: None,
            after: Some(self.after),
            text: text.to_owned(),
        }
    }

    fn removed(&mut self, text: &str) -> Line {
        self.before = self.before.saturating_add(1);
        Line {
            kind: LineKind::Removed,
            before: Some(self.before),
            after: None,
            text: text.to_owned(),
        }
    }
}

/// The lines between the common start and end, by the longest common subsequence.
fn middle<'a>(left: &[&'a str], right: &[&'a str]) -> Vec<(LineKind, &'a str)> {
    let width = right.len().saturating_add(1);
    let cells = left.len().saturating_add(1).saturating_mul(width);
    if left.is_empty() || right.is_empty() || cells > TEXT_DIFF_CELLS {
        return left
            .iter()
            .map(|line| (LineKind::Removed, *line))
            .chain(right.iter().map(|line| (LineKind::Added, *line)))
            .collect();
    }
    // `table[i * width + j]` is the length of the longest common subsequence of `left[i..]`
    // and `right[j..]`, filled from the end.
    let mut table = vec![0_u32; cells];
    let at = |i: usize, j: usize| i.saturating_mul(width).saturating_add(j);
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            let value = if left.get(i) == right.get(j) {
                table
                    .get(at(i.saturating_add(1), j.saturating_add(1)))
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(1)
            } else {
                let down = table.get(at(i.saturating_add(1), j)).copied().unwrap_or(0);
                let across = table.get(at(i, j.saturating_add(1))).copied().unwrap_or(0);
                down.max(across)
            };
            if let Some(cell) = table.get_mut(at(i, j)) {
                *cell = value;
            }
        }
    }
    let mut out = Vec::with_capacity(left.len().saturating_add(right.len()));
    let (mut i, mut j) = (0, 0);
    while i < left.len() || j < right.len() {
        match (left.get(i), right.get(j)) {
            (Some(a), Some(b)) if a == b => {
                out.push((LineKind::Same, *a));
                i = i.saturating_add(1);
                j = j.saturating_add(1);
            }
            (Some(a), Some(_)) => {
                let down = table.get(at(i.saturating_add(1), j)).copied().unwrap_or(0);
                let across = table.get(at(i, j.saturating_add(1))).copied().unwrap_or(0);
                if down >= across {
                    out.push((LineKind::Removed, *a));
                    i = i.saturating_add(1);
                } else if let Some(b) = right.get(j) {
                    out.push((LineKind::Added, *b));
                    j = j.saturating_add(1);
                }
            }
            (Some(a), None) => {
                out.push((LineKind::Removed, *a));
                i = i.saturating_add(1);
            }
            (None, Some(b)) => {
                out.push((LineKind::Added, *b));
                j = j.saturating_add(1);
            }
            (None, None) => break,
        }
    }
    out
}

/// The second text, rebuilt from a comparison: its same and added lines, in order.
#[must_use]
pub fn second_text(lines: &[Line]) -> String {
    lines
        .iter()
        .filter(|line| line.kind != LineKind::Removed)
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The first text, rebuilt from a comparison: its same and removed lines, in order.
#[must_use]
pub fn first_text(lines: &[Line]) -> String {
    lines
        .iter()
        .filter(|line| line.kind != LineKind::Added)
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A run of lines that differ, which Next difference and Previous difference step through: the
/// index of its first and one past its last line, and whether it adds, removes or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub start: usize,
    pub end: usize,
    pub kind: ChangeKind,
}

/// The runs of lines that differ, in order.
#[must_use]
pub fn hunks(lines: &[Line]) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    let mut open: Option<(usize, bool, bool)> = None;
    for (index, line) in lines.iter().enumerate() {
        let kind = line.kind;
        if kind == LineKind::Same {
            if let Some((start, adds, removes)) = open.take() {
                out.push(hunk(start, index, adds, removes));
            }
            continue;
        }
        let (start, adds, removes) = open.unwrap_or((index, false, false));
        open = Some((
            start,
            adds || kind == LineKind::Added,
            removes || kind == LineKind::Removed,
        ));
    }
    if let Some((start, adds, removes)) = open {
        out.push(hunk(start, lines.len(), adds, removes));
    }
    out
}

const fn hunk(start: usize, end: usize, adds: bool, removes: bool) -> Hunk {
    let kind = match (adds, removes) {
        (true, false) => ChangeKind::Added,
        (false, true) => ChangeKind::Removed,
        _ => ChangeKind::Changed,
    };
    Hunk { start, end, kind }
}

// A field's name and a line's text are the project's data (SEC-091): their `Debug` forms show
// their sizes only.

impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut tuple = f.debug_tuple(std::any::type_name::<Self>());
        match self {
            Self::Field(name) => tuple.field(&name.len()),
            Self::Index(index) => tuple.field(index),
        };
        tuple.finish()
    }
}

impl std::fmt::Debug for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.kind)
            .field(&self.before)
            .field(&self.after)
            .field(&self.text.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::hash::{Hash, Hasher};
    use std::rc::Rc;

    use firecraft_testkit::covers;

    use super::distinct;

    /// A value that counts how often it is compared.
    #[derive(Clone)]
    struct Counted(usize, Rc<Cell<usize>>);

    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            self.1.set(self.1.get().saturating_add(1));
            self.0 == other.0
        }
    }

    impl Eq for Counted {}

    impl Hash for Counted {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.0.hash(state);
        }
    }

    /// The mask of a save of many fields, made in every frame that draws the save row.
    #[test]
    fn the_paths_of_a_mask_are_told_apart_in_linear_work() {
        covers!("FS-086");
        const FIELDS: usize = 4_000;
        let compared = Rc::new(Cell::new(0));
        let items = (0..FIELDS).chain(0..FIELDS);
        let kept = distinct(items.map(|item| Counted(item, Rc::clone(&compared))));
        assert!(kept.iter().map(|item| item.0).eq(0..FIELDS));
        // One comparison for each repeated item, and few for those that share a hash's place.
        assert!(compared.get() <= 2 * 2 * FIELDS, "{}", compared.get());
    }
}
