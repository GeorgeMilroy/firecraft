//! The documents that were read together, and what is known of all of them: their columns, their
//! order and which of them pass the local filter. A document that arrives is added to each of
//! these, and nothing is worked out anew for the ones before it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_model::firestore::query::Query;
use firecraft_model::firestore::{DatabaseName, FieldPath, Kind, Value};

use super::super::changes::{Changes, Missed};
use super::super::query::local::LocalFilter;
use super::super::rows::{PATH, metadata, path_of};
use super::super::running::LargeRead;
use super::super::spot::Spot;
use super::{Column, Source};
use crate::data_views::find::matches;
use crate::data_views::layout::{ColumnKey, ColumnLayout, Discovery, value_at};
use crate::data_views::list::List;
use crate::data_views::rows::{DataRow, Marks, More, SortKey, SortNotes, compared, sorted};
use crate::tokens::data::{
    FIELD_COLUMNS, GEOPOINT_CHARACTERS, MEASURED_CHARACTERS, NUMBER_CHARACTERS,
    TIMESTAMP_CHARACTERS, WATCHED_COLUMNS, WIDE_CHARACTERS,
};

/// Loaded documents. A copy is made at once, and shares them.
pub type Rows = List<Arc<DataRow>>;

/// The rows in the order in which they are shown. A copy is made at once.
#[derive(Clone, Default)]
pub struct Ordered {
    rows: Rows,
    /// What FireCraft orders them by; nothing leaves them as they were read.
    keys: Vec<SortKey>,
    /// Their places among the rows; none while all are shown as they were read.
    order: Option<List<usize>>,
}

/// How many there are: the names of the columns are the project's data (SEC-091).
impl std::fmt::Debug for Ordered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(crate::wire!("ordered"))
            .field(&self.len())
            .finish()
    }
}

impl Ordered {
    /// All of `rows` as they were read.
    #[must_use]
    pub fn as_read(rows: Rows) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }

    /// How many rows are shown.
    #[must_use]
    pub fn len(&self) -> usize {
        self.order.as_ref().map_or(self.rows.len(), List::len)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The row that is shown at `place`.
    #[must_use]
    pub fn row_at(&self, place: usize) -> Option<usize> {
        match &self.order {
            Some(order) => order.get(place).copied(),
            None => (place < self.rows.len()).then_some(place),
        }
    }

    /// The rows from the first that is shown on.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        let as_read = self.order.is_none().then_some(0..self.rows.len());
        let ordered = self.order.iter().flatten().copied();
        as_read.into_iter().flatten().chain(ordered)
    }

    /// Where `row` is shown; none when it is not.
    #[must_use]
    pub fn place_of(&self, row: usize) -> Option<usize> {
        let Some(order) = &self.order else {
            return (row < self.rows.len()).then_some(row);
        };
        let place = if self.keys.is_empty() {
            order.partition_point(|other| *other < row)
        } else {
            self.first_after(order, row)
        };
        (order.get(place) == Some(&row)).then_some(place)
    }

    /// Where `row` belongs, whose equals stand as they were read: before those after it.
    fn first_after(&self, order: &List<usize>, row: usize) -> usize {
        let Some(this) = self.rows.get(row) else {
            return order.len();
        };
        let metadata = metadata();
        order.partition_point(|other| {
            let Some(there) = self.rows.get(*other) else {
                return false;
            };
            let way = compared(there, this, &self.keys, &metadata);
            way.is_lt() || (way.is_eq() && *other < row)
        })
    }

    /// The same without the rows whose IDs do not hold `text`, which a panel is filtered by.
    pub(super) fn named(&self, text: &str) -> Self {
        if text.is_empty() {
            return self.clone();
        }
        let holds = |at: &usize| {
            let row = self.rows.get(*at);
            row.is_some_and(|row| matches(&row.id, text, false))
        };
        Self {
            rows: self.rows.clone(),
            keys: self.keys.clone(),
            order: Some(self.iter().filter(holds).collect()),
        }
    }

    /// Whether what is read next is shown after everything there is.
    #[must_use]
    pub fn grows_at_its_end(&self) -> bool {
        self.keys.is_empty()
    }
}

/// The field at the top of the documents that `paths` begin with, all with the same one.
fn its_first(paths: &[FieldPath]) -> Option<&String> {
    paths.first()?.segments().first()
}

/// Which columns a layout asks for beyond the fields at the top of the documents: a bounded number
/// of each, since it may come from the store.
#[derive(Clone, Default, PartialEq, Eq)]
pub(in super::super) struct Watched {
    /// The maps that have a column for each of their fields (UX-106).
    split: Vec<FieldPath>,
    /// The fields that the user asked for by their path (UX-200).
    added: Vec<FieldPath>,
}

impl Watched {
    pub(super) fn of(layout: &ColumnLayout) -> Self {
        let which = |which: fn(&crate::data_views::layout::LayoutColumn) -> bool| {
            let columns = layout.columns.iter().filter(|column| which(column));
            let paths = columns.filter_map(|column| column.key.field().cloned());
            paths.take(WATCHED_COLUMNS).collect()
        };
        Self {
            split: which(|column| column.split),
            added: which(|column| column.added),
        }
    }

    /// Whether the column `key` is one that nothing but the layout brings, and it does not.
    pub(super) fn lacks(&self, key: &ColumnKey) -> bool {
        let Some(path) = key.field() else {
            return false;
        };
        let Some((_, above)) = path.segments().split_last() else {
            return false;
        };
        let is_split = |above: &[String]| self.split.iter().any(|it| it.segments() == above);
        !above.is_empty() && !is_split(above) && !self.added.contains(path)
    }

    pub(super) fn is_full(&self, split: bool) -> bool {
        let paths = if split { &self.split } else { &self.added };
        paths.len() >= WATCHED_COLUMNS
    }
}

/// The fields of a map column that is split.
#[derive(Default)]
struct Parts {
    /// In the order in which each first appears.
    names: Vec<String>,
    values: HashMap<String, Values>,
    /// Those that were found when there were columns enough.
    beyond: HashSet<String>,
    /// A row has something there that the columns of the fields do not show.
    other: bool,
}

impl Parts {
    /// Reads what a row has there. `room` is how many further names get a column.
    fn read(&mut self, at: usize, value: &Value, of_first: bool, room: &mut usize) {
        let Value::Map(map) = value else {
            self.other = true;
            return;
        };
        // One without a field has none to show it, and one without a name no path.
        self.other |= map.is_empty();
        for (name, value) in map {
            if let Some(values) = self.values.get_mut(name) {
                values.read(value, of_first);
            } else if name.is_empty() {
                self.other = true;
            } else if self.beyond.contains(name) {
            } else if *room == 0 {
                self.beyond.insert(name.clone());
            } else {
                *room = room.saturating_sub(1);
                let mut values = Values {
                    since: at,
                    ..Values::default()
                };
                values.read(value, of_first);
                self.values.insert(name.clone(), values);
                self.names.push(name.clone());
            }
        }
    }
}

/// What the values of a field are.
#[derive(Default)]
struct Values {
    /// The types they have.
    kinds: Vec<Kind>,
    /// The most characters one shows, on the first page and on all.
    first: Option<usize>,
    widest: Option<usize>,
    /// The first row that has it.
    since: usize,
}

impl Values {
    fn read(&mut self, value: &Value, of_first: bool) {
        let kind = value.kind();
        if !self.kinds.contains(&kind) {
            self.kinds.push(kind);
        }
        let shown = Some(characters(value));
        self.widest = self.widest.max(shown);
        if of_first {
            self.first = self.first.max(shown);
        }
    }

    /// The type they share. A null says that a value is missing, so it counts only when there is
    /// nothing else.
    fn kind(&self) -> Option<Kind> {
        let kinds = self.kinds.iter().copied();
        let mut kinds = kinds.filter(|kind| *kind != Kind::Null);
        match (kinds.next(), kinds.next()) {
            (None, _) => Some(Kind::Null),
            (one, None) => one,
            _ => None,
        }
    }
}

/// The columns of what is known about the documents besides their fields (FS-203).
fn meta_columns(wide: impl Fn(&ColumnKey, usize) -> usize) -> impl Iterator<Item = Column> {
    metadata().into_iter().map(move |column| {
        let (kind, characters) = if column.key == PATH {
            (Kind::String, WIDE_CHARACTERS)
        } else if column.estimate {
            (Kind::Integer, NUMBER_CHARACTERS)
        } else {
            (Kind::Timestamp, TIMESTAMP_CHARACTERS)
        };
        let key = ColumnKey::Metadata(column.key);
        Column {
            characters: wide(&key, characters),
            kind: Some(kind),
            itself: true,
            key,
        }
    })
}

/// How many characters of `value` count for the width of its column.
fn characters(value: &Value) -> usize {
    match value {
        Value::String(text) => text.chars().take(MEASURED_CHARACTERS).count(),
        Value::Timestamp(_) => TIMESTAMP_CHARACTERS,
        Value::Reference(_) | Value::Map(_) | Value::Array(_) | Value::Bytes(_) => WIDE_CHARACTERS,
        Value::GeoPoint(_) => GEOPOINT_CHARACTERS,
        _ => NUMBER_CHARACTERS,
    }
}

/// What the columns are made of, counted as the rows are read.
#[derive(Default)]
pub(in super::super) struct Tally {
    pub discovery: Discovery,
    values: HashMap<String, Values>,
    watched: Watched,
    parts: HashMap<FieldPath, Parts>,
    /// How many fields of split maps have a column.
    nested: usize,
    added: HashMap<FieldPath, Values>,
    /// The most characters an ID has, on the first page and on all.
    first_id: usize,
    widest_id: usize,
    marks: Marks,
}

impl Tally {
    pub(in super::super) fn read(&mut self, at: usize, row: &DataRow, of_first: bool) {
        self.discovery.read(&row.fields);
        self.marks.count(row);
        // What a mark says stands after the ID.
        let mark = row.mark.map(|mark| mark.after("").chars().count());
        let mark = mark.unwrap_or(0);
        let id = row.id.chars().count().saturating_add(mark);
        self.widest_id = self.widest_id.max(id);
        if of_first {
            self.first_id = self.first_id.max(id);
        }
        for (name, value) in &row.fields {
            if let Some(values) = self.values.get_mut(name) {
                values.read(value, of_first);
            } else if !self.discovery.is_beyond(name) {
                let mut values = Values {
                    since: at,
                    ..Values::default()
                };
                values.read(value, of_first);
                self.values.insert(name.clone(), values);
            }
        }
        self.read_below(at, row, of_first);
    }

    /// Reads of `row` what the layout asks for beyond the fields at the top.
    fn read_below(&mut self, at: usize, row: &DataRow, of_first: bool) {
        for path in &self.watched.split {
            if let Some(value) = value_at(&row.fields, path) {
                let mut room = FIELD_COLUMNS.saturating_sub(self.nested);
                let before = room;
                let parts = self.parts.entry(path.clone()).or_default();
                parts.read(at, value, of_first, &mut room);
                let more = before.saturating_sub(room);
                self.nested = self.nested.saturating_add(more);
            }
        }
        for path in &self.watched.added {
            if let Some(value) = value_at(&row.fields, path) {
                let new = || Values {
                    since: at,
                    ..Values::default()
                };
                let values = self.added.entry(path.clone()).or_insert_with(new);
                values.read(value, of_first);
            }
        }
    }

    /// What was read at `path` where the rows bring a column for it by themselves, or for a map
    /// that is split.
    fn brought(&self, path: &FieldPath) -> Option<&Values> {
        let nested = || {
            let (name, above) = path.segments().split_last()?;
            let above = FieldPath::new(above.to_vec())?;
            self.parts.get(&above)?.values.get(name)
        };
        match path.segments() {
            [name] => self.values.get(name),
            _ => nested(),
        }
    }

    fn values_at(&self, path: &FieldPath) -> Option<&Values> {
        self.brought(path).or_else(|| self.added.get(path))
    }

    /// Whether the column of `path` is there without being asked for by its path.
    pub(super) fn brings(&self, path: &FieldPath) -> bool {
        self.brought(path).is_some()
    }

    /// The columns of the fields: those at the top in the order in which each first appears, the
    /// fields of each map that is split after it, and those that were asked for and that nothing else
    /// brings after what there is of the same field, or at the end.
    pub(super) fn fields(&self) -> Vec<FieldPath> {
        let mut all = Vec::new();
        for name in self.discovery.names() {
            if let Some(path) = FieldPath::of(name) {
                self.with_parts(path, &mut all);
            }
        }
        let there: HashSet<&FieldPath> = all.iter().collect();
        let further = self.watched.added.iter().filter(|it| !there.contains(it));
        let further: Vec<FieldPath> = further.cloned().collect();
        let mut seen: HashSet<FieldPath> = all.iter().cloned().collect();
        for path in further {
            let mut its = Vec::new();
            self.with_parts(path, &mut its);
            // Beside what the rows bring of the same field.
            let of = |it: &FieldPath| it.segments().first() == its_first(&its);
            let after = all.iter().rposition(of);
            let at = after.map_or(all.len(), |after| after.saturating_add(1));
            let new = its.into_iter().filter(|it| seen.insert(it.clone()));
            all.splice(at..at, new.collect::<Vec<_>>());
        }
        all
    }

    fn with_parts(&self, path: FieldPath, all: &mut Vec<FieldPath>) {
        let parts = self.parts.get(&path);
        let parts = parts.map(|it| it.names.iter().filter_map(|name| path.child(name)));
        let parts: Vec<FieldPath> = parts.into_iter().flatten().collect();
        all.push(path);
        for part in parts {
            self.with_parts(part, all);
        }
    }

    /// The columns: the ID, and the [`Self::fields`]. `wide` says how wide one is that has as many
    /// characters by what was read.
    pub(in super::super) fn columns(
        &self,
        wide: impl Fn(&ColumnKey, usize) -> usize,
    ) -> Vec<Column> {
        let id = Column {
            characters: wide(&ColumnKey::Id, self.id_characters()),
            key: ColumnKey::Id,
            kind: None,
            itself: true,
        };
        let fields = self.fields().into_iter().map(|path| {
            let (kind, characters) = self.of(&path);
            let itself = self.shows_itself(&path);
            let key = ColumnKey::Field(path);
            Column {
                characters: wide(&key, characters),
                kind,
                itself,
                key,
            }
        });
        let columns = std::iter::once(id).chain(fields);
        columns.chain(meta_columns(&wide)).collect()
    }

    pub(in super::super) const fn watched(&self) -> &Watched {
        &self.watched
    }

    /// Nothing was read yet, and the same is asked for beyond the fields at the top.
    pub(in super::super) fn anew(watched: Watched) -> Self {
        Self {
            watched,
            ..Self::default()
        }
    }

    /// Has the columns that `watched` asks for made of `rows`, each with whether it is of a first
    /// page, and of those to come. Whether that changes anything.
    pub(in super::super) fn watch<'a>(
        &mut self,
        watched: &Watched,
        rows: impl Iterator<Item = (&'a DataRow, bool)>,
    ) -> bool {
        if self.watched == *watched {
            return false;
        }
        self.watched.clone_from(watched);
        self.parts.clear();
        self.added.clear();
        self.nested = 0;
        for (at, (row, of_first)) in rows.enumerate() {
            self.read_below(at, row, of_first);
        }
        true
    }

    /// Whether the column of `path` is shown itself: it is not split, or a row has something
    /// there that the columns of its fields do not show (UX-106).
    pub(super) fn shows_itself(&self, path: &FieldPath) -> bool {
        let parts = self.parts.get(path);
        parts.is_none_or(|parts| parts.other || parts.names.is_empty())
    }

    /// Whether a row has a map at `path`.
    pub(super) fn has_map(&self, path: &FieldPath) -> bool {
        let values = self.values_at(path);
        values.is_some_and(|values| values.kinds.contains(&Kind::Map))
    }

    /// How many fields were found that have no column.
    pub(super) fn not_shown(&self) -> usize {
        let nested = self.parts.values().map(|parts| parts.beyond.len());
        nested.fold(self.discovery.not_shown(), usize::saturating_add)
    }

    /// The type that the values at `path` share, and the most characters one shows.
    pub(super) fn of(&self, path: &FieldPath) -> (Option<Kind>, usize) {
        self.values_at(path).map_or((None, 0), |values| {
            let characters = values.first.or(values.widest).unwrap_or(0);
            (values.kind(), characters)
        })
    }

    /// The first row that has a value at `path`.
    pub(super) fn since_path(&self, path: &FieldPath) -> usize {
        self.values_at(path).map_or(usize::MAX, |it| it.since)
    }

    #[cfg(test)]
    pub(super) fn kind(&self, name: &str) -> Option<Kind> {
        self.values.get(name).map_or(Some(Kind::Null), Values::kind)
    }

    /// The most characters a value of the first page shows, or of a later one when it has none.
    #[cfg(test)]
    pub(super) fn characters(&self, name: &str) -> usize {
        let of = self.values.get(name);
        of.and_then(|it| it.first.or(it.widest)).unwrap_or(0)
    }

    pub(super) const fn id_characters(&self) -> usize {
        self.first_id
    }

    pub(in super::super) const fn marks(&self) -> Marks {
        self.marks
    }

    pub(super) const fn widest_id(&self) -> usize {
        self.widest_id
    }

    #[cfg(test)]
    pub(super) fn since(&self, name: &str) -> usize {
        self.values.get(name).map_or(usize::MAX, |it| it.since)
    }
}

/// By what the rows are chosen: the local filter, and where they are.
#[derive(Clone, Copy)]
pub(super) struct Lens<'a> {
    pub filter: &'a LocalFilter,
    pub spot: &'a Spot,
    pub this: &'a DatabaseName,
}

/// What was known where a page ended, for the way back to it (FS-044).
struct PageEnd {
    whole: usize,
    loaded: u64,
    next: Option<String>,
    more: More,
    read_time: Option<String>,
    spans_two_times: bool,
    unread: u64,
}

/// Documents that were read together, from a first page on.
#[derive(Default)]
pub(super) struct Loaded {
    pub rows: Rows,
    /// The rows that are paths without a document, as they rise.
    pub missing: List<usize>,
    pub by: Source,
    /// How many rows the first page had.
    pub first: usize,
    /// How many rows are of pages that were read whole.
    pub whole: usize,
    pub pages: usize,
    /// Where each page but the last ended.
    ends: Vec<PageEnd>,
    pub loaded: u64,
    pub next: Option<String>,
    pub more: More,
    pub first_read_time: Option<String>,
    pub read_time: Option<String>,
    pub spans_two_times: bool,
    /// How many documents of the pages that ended cannot be read by this version.
    pub unread: u64,
    /// How many of the page on its way, as far as it is shown.
    pub unread_coming: u64,
    pub confirmed: Option<LargeRead>,
    /// What FireCraft changed since the first page was read.
    pub changes: Changes,
    /// When documents of its pages that are not shown were not there last.
    pub missed: Missed<Spot>,
    /// A document was changed while these were read, and what it is now could not be read.
    pub unheard: bool,

    pub tally: Tally,
    pub sort: Vec<SortKey>,
    notes: SortNotes,
    pub ordered: Ordered,
    /// The rows that the local filter lets through, as they rise; none while nothing is
    /// filtered.
    pub passes: Option<List<usize>>,
    /// How many of those that it lets through were deleted since (FS-205).
    pub gone_passing: usize,
    /// How many of the rows that are shown are paths without a document.
    pub missing_shown: usize,
}

impl Loaded {
    pub(super) fn from(by: Source, sort: Vec<SortKey>, watched: Watched) -> Self {
        Self {
            by,
            sort,
            tally: Tally::anew(watched),
            // Until the end of a page says otherwise.
            more: More::MayExist,
            ..Self::default()
        }
    }

    /// Adds what arrived after everything there is, each with whether it is a path alone.
    pub(super) fn append(&mut self, arrived: Vec<(DataRow, bool)>, lens: Lens<'_>) {
        if arrived.is_empty() {
            return;
        }
        let from = self.rows.len();
        for (row, gone) in arrived {
            let at = self.rows.len();
            if gone {
                self.missing.push(at);
            }
            self.tally.read(at, &row, self.pages == 0);
            self.rows.push(Arc::new(row));
        }
        self.let_in(from, lens);
    }

    /// Shows those of the rows from `from` on that pass, each where it belongs.
    fn let_in(&mut self, from: usize, lens: Lens<'_>) {
        let passing = lens.filter.passing(lens.this);
        let mut passes = self.passes.take();
        // The list is changed in place: nothing else holds this one.
        let mut ordered = std::mem::take(&mut self.ordered);
        ordered.rows = self.rows.clone();
        ordered.keys.clone_from(&self.sort);
        let mut order = ordered.order.take();
        if order.is_none() && (passing.is_some() || !self.sort.is_empty()) {
            order = Some((0..from).collect());
        }
        for (at, row) in (from..).zip(self.rows.iter_from(from)) {
            self.notes.read(row, &self.sort);
            if let Some(passing) = &passing {
                if !passing.lets(row, || self.spot_of(lens.spot, row)) {
                    continue;
                }
                passes.get_or_insert_default().push(at);
                if row.is_deleted() {
                    self.gone_passing = self.gone_passing.saturating_add(1);
                }
            }
            if self.missing.contains(&at) {
                self.missing_shown = self.missing_shown.saturating_add(1);
            }
            if let Some(order) = &mut order {
                let place = if ordered.keys.is_empty() {
                    order.len()
                } else {
                    ordered.first_after(order, at)
                };
                order.insert(place, at);
            }
        }
        ordered.order = order;
        self.ordered = ordered;
        self.passes = passes.or_else(|| passing.is_some().then(List::default));
    }

    /// Orders and filters all rows anew.
    pub(super) fn reorder(&mut self, lens: Lens<'_>) {
        let passing = lens.filter.passing(lens.this);
        self.notes = SortNotes::default();
        let rows: Vec<&DataRow> = self.rows.iter().map(|row| &**row).collect();
        for row in &rows {
            self.notes.read(row, &self.sort);
        }
        let passes: Option<List<usize>> = passing.as_ref().map(|passing| {
            let all = rows.iter().enumerate();
            let there = all.filter(|(_, row)| passing.lets(row, || self.spot_of(lens.spot, row)));
            there.map(|(at, _)| at).collect()
        });
        self.gone_passing = passes.as_ref().map_or(0, |passes| {
            let gone = |at: &&usize| rows.get(**at).is_some_and(|row| row.is_deleted());
            passes.iter().filter(gone).count()
        });
        let order = if self.sort.is_empty() {
            passes.clone()
        } else {
            let (mut order, _) = sorted(&rows, &self.sort, &metadata());
            if let Some(passes) = &passes {
                order.retain(|row| passes.contains(row));
            }
            Some(order.into_iter().collect())
        };
        self.missing_shown = match &passes {
            Some(passes) => {
                let missing = self.missing.iter();
                missing.filter(|at| passes.contains(at)).count()
            }
            None => self.missing.len(),
        };
        self.ordered = Ordered {
            rows: self.rows.clone(),
            keys: self.sort.clone(),
            order,
        };
        self.passes = passes;
    }

    /// Shows `rows`, in which each keeps its place: those there were as they were, unless some
    /// `changed`, and more after them. Those that were deleted are paths without a document.
    pub(super) fn take_all(&mut self, rows: &Rows, changed: bool, lens: Lens<'_>) {
        let from = if changed { 0 } else { self.rows.len() };
        self.rows = rows.clone();
        self.whole = rows.len();
        if self.pages == 0 && !rows.is_empty() {
            self.first = rows.len();
            self.pages = 1;
        }
        if changed {
            self.missing = List::default();
        }
        for (at, row) in (from..).zip(rows.iter_from(from)) {
            if row.is_deleted() {
                self.missing.push(at);
            }
            if !changed {
                self.tally.read(at, row, at < self.first);
            }
        }
        if changed {
            self.recount();
            self.reorder(lens);
        } else {
            self.let_in(from, lens);
        }
    }

    /// The columns that the rows have. Those among `known` stay as wide as they are: the widths
    /// follow the first page (UX-201).
    pub(super) fn columns_after(&self, known: &[Column]) -> Vec<Column> {
        let known: HashMap<&ColumnKey, usize> = known
            .iter()
            .map(|column| (&column.key, column.characters))
            .collect();
        // The column of the IDs makes room for a mark: it says what became of a document.
        let is_marked = self.tally.marks() != Marks::default();
        self.tally.columns(
            |key: &ColumnKey, new: usize| match known.get(key).copied() {
                Some(known) if is_marked && *key == ColumnKey::Id => known.max(new),
                Some(known) => known,
                None => new,
            },
        )
    }

    /// Whether there is no document at the path of the row `at`.
    pub(super) fn set_missing(&mut self, at: usize, is_missing: bool) {
        let place = self.missing.partition_point(|it| *it < at);
        match (self.missing.contains(&at), is_missing) {
            (true, false) => {
                self.missing.remove(place);
            }
            (false, true) => self.missing.insert(place, at),
            _ => {}
        }
    }

    /// Finds and counts anew what the columns are made of, in all rows: one that changed or came
    /// in between may have brought a name, or have been the last with one.
    pub(super) fn recount(&mut self) {
        self.tally = Tally::anew(std::mem::take(&mut self.tally.watched));
        for (at, row) in self.rows.iter().enumerate() {
            let of_first = self.pages == 0 || at < self.first;
            self.tally.read(at, row, of_first);
        }
    }

    pub(super) const fn watched(&self) -> &Watched {
        &self.tally.watched
    }

    /// Has the columns that `watched` asks for made of all rows, and of those to come. Whether that
    /// changes anything.
    pub(super) fn watch(&mut self, watched: &Watched) -> bool {
        let (pages, first) = (self.pages, self.first);
        let rows = self.rows.iter().enumerate();
        let rows = rows.map(|(at, row)| (&**row, pages == 0 || at < first));
        self.tally.watch(watched, rows)
    }

    /// The page on its way is whole. To be called before what its answer says is taken over.
    pub(super) fn end_page(&mut self) {
        if self.pages > 0 {
            self.ends.push(PageEnd {
                whole: self.whole,
                loaded: self.loaded,
                next: self.next.clone(),
                more: self.more,
                read_time: self.read_time.clone(),
                spans_two_times: self.spans_two_times,
                unread: self.unread,
            });
        }
        self.whole = self.rows.len();
        if self.pages == 0 {
            self.first = self.whole;
        }
        self.pages = self.pages.saturating_add(1);
    }

    /// Whether there are pages before the last one, or the part of one, that is there.
    pub(super) fn has_previous(&self) -> bool {
        !self.ends.is_empty() || (self.pages > 0 && self.is_partly_read())
    }

    /// Goes back to the end of the page before the last whole one. The rows after it are the
    /// caller's to take out.
    pub(super) fn back_a_page(&mut self) {
        let Some(end) = self.ends.pop() else {
            return;
        };
        self.whole = end.whole;
        self.pages = self.pages.saturating_sub(1);
        self.loaded = end.loaded;
        self.next = end.next;
        self.more = end.more;
        self.read_time = end.read_time;
        self.spans_two_times = end.spans_two_times;
        self.unread = end.unread;
    }

    /// A row came to `new`, among those of the pages that were read whole.
    pub(super) fn made_room(&mut self, new: usize) {
        self.whole = self.whole.saturating_add(1);
        if new < self.first {
            self.first = self.first.saturating_add(1);
        }
        for end in &mut self.ends {
            // One between two pages is of the later, and comes back with it.
            if new < end.whole {
                end.whole = end.whole.saturating_add(1);
            }
        }
    }

    /// When the page that has the place `at` was read.
    pub(super) fn read_time_of(&self, at: usize) -> Option<&String> {
        let end = self.ends.iter().find(|end| at < end.whole);
        end.map_or(&self.read_time, |end| &end.read_time).as_ref()
    }

    /// Whether a part of a page is there whose end is not.
    pub(super) fn is_partly_read(&self) -> bool {
        self.rows.len() > self.whole || self.unread_coming > 0
    }

    pub(super) const fn is_listing(&self) -> bool {
        matches!(self.by, Source::Listing)
    }

    pub(super) fn query(&self) -> Option<&Query> {
        match &self.by {
            Source::Listing => None,
            Source::Query(asked) => Some(&asked.query),
        }
    }

    /// Whether the rows are of every collection with this ID, named by their paths (FS-046).
    pub(super) fn is_group(&self) -> bool {
        self.query()
            .is_some_and(|query| query.target.all_descendants)
    }

    /// Where the document of `row` is, of the collection at `spot`.
    pub(super) fn spot_of(&self, spot: &Spot, row: &DataRow) -> Spot {
        // A row of a collection group is named by its whole path (FS-046).
        if self.is_group() && row.id.contains('/') {
            return spot.at(row.id.as_str());
        }
        // What the tree has loaded below a document is of another collection, and its path says of
        // which.
        let above = spot.path().unwrap_or_default();
        let is_deeper = |path: &&str| {
            let below = path.strip_prefix(above).and_then(|it| it.strip_prefix('/'));
            let is_its = || path.rsplit('/').next() == Some(row.id.as_str());
            (self.is_group() || below.is_some_and(|below| below.contains('/'))) && is_its()
        };
        match path_of(row).filter(is_deeper) {
            Some(path) => spot.at(path),
            None => spot.below(&row.id),
        }
    }

    /// What in the order is FireCraft's own (UX-202).
    pub(super) fn sort_notes(&self) -> Vec<String> {
        self.notes.said()
    }
}

#[cfg(test)]
mod tests {
    use firecraft_model::firestore::FieldPath;
    use firecraft_testkit::covers;

    use super::*;
    use crate::data_views::layout::ColumnKey;

    /// Rows whose values come in no order: some lack a field, some are equal to others.
    fn rows() -> Vec<(DataRow, bool)> {
        let row = |at: usize| {
            let mut fields = vec![(
                "group".to_owned(),
                Value::String(["red", "green", "blue"][at % 3].to_owned()),
            )];
            if !at.is_multiple_of(7) {
                let number = i64::try_from(at.wrapping_mul(37) % 11).unwrap();
                fields.push(("number".to_owned(), Value::Integer(number)));
            }
            if at > 60 {
                fields.push(("late".to_owned(), Value::Boolean(true)));
            }
            let row = DataRow {
                mark: None,
                gone: None,
                id: format!(
                    "{}{at}",
                    if at.is_multiple_of(5) {
                        ""
                    } else {
                        "long-name-"
                    }
                ),
                fields: fields.into_iter().collect(),
                metadata: Vec::new(),
            };
            (row, at.is_multiple_of(9))
        };
        (0..150).map(row).collect()
    }

    #[test]
    fn the_names_are_those_of_all_rows_after_some_changed() {
        covers!("FS-022");
        let row = |id: &str, names: &[&str]| DataRow {
            mark: None,
            gone: None,
            id: id.to_owned(),
            fields: names
                .iter()
                .map(|name| ((*name).to_owned(), Value::Null))
                .collect(),
            metadata: Vec::new(),
        };
        let spot = Spot::database("here", "(default)").at("things");
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let filter = LocalFilter::new(spot.clone(), this.clone());
        let lens = Lens {
            filter: &filter,
            spot: &spot,
            this: &this,
        };
        let mut loaded = Loaded::from(Source::Listing, Vec::new(), Watched::default());
        let rows = [row("a", &["age", "name"]), row("c", &["name"])];
        loaded.append(rows.map(|row| (row, false)).into(), lens);
        loaded.end_page();
        loaded
            .rows
            .replace(0, Arc::new(row("a", &["name", "years"])));
        loaded.rows.insert(1, Arc::new(row("b", &["zeta"])));
        loaded.recount();
        assert_eq!(loaded.tally.discovery.names(), ["name", "years", "zeta"]);
        assert_eq!(loaded.tally.since("zeta"), 1);
    }

    fn known(loaded: &Loaded) -> impl PartialEq + std::fmt::Debug + use<> {
        let order: Vec<usize> = loaded.ordered.iter().collect();
        for (place, row) in order.iter().enumerate() {
            assert_eq!(loaded.ordered.row_at(place), Some(*row));
            assert_eq!(loaded.ordered.place_of(*row), Some(place));
        }
        let passes = loaded.passes.as_ref();
        let columns = ["group", "number", "late", "none"].map(|name| {
            let tally = &loaded.tally;
            (tally.kind(name), tally.characters(name), tally.since(name))
        });
        (
            (
                order,
                passes.map(|it| it.iter().copied().collect::<Vec<_>>()),
            ),
            (
                columns,
                loaded.tally.id_characters(),
                loaded.tally.widest_id(),
            ),
            loaded.tally.discovery.names().to_vec(),
            (loaded.missing_shown, loaded.sort_notes()),
        )
    }

    #[test]
    fn what_arrives_in_parts_is_ordered_and_filtered_as_all_of_it_at_once() {
        covers!("FS-009", "FS-022", "FS-053");
        let spot = Spot::database("here", "(default)").at("things");
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let by = |name: &str, descending| SortKey {
            column: FieldPath::of(name).map_or(ColumnKey::Id, ColumnKey::Field),
            descending,
        };
        let number = by("number", true);
        let sorts = [
            vec![],
            vec![number.clone()],
            vec![by("group", false), number],
        ];
        for text in ["", "re", "nothing has this"] {
            let mut filter = LocalFilter::new(spot.clone(), this.clone());
            filter.set_text(text);
            let lens = Lens {
                filter: &filter,
                spot: &spot,
                this: &this,
            };
            for sort in &sorts {
                let mut parts = Loaded::from(Source::Listing, sort.clone(), Watched::default());
                let mut rows = rows().into_iter();
                for size in [1, 49, 3, 47, 25, 25] {
                    parts.append(rows.by_ref().take(size).collect(), lens);
                    if parts.rows.len().is_multiple_of(50) {
                        parts.end_page();
                    }
                }
                let found = known(&parts);
                parts.reorder(lens);
                parts.recount();
                assert!(found == known(&parts), "{text} {}: {found:?}", sort.len());
                assert_eq!(parts.rows.len(), 150);
            }
        }
    }
}
