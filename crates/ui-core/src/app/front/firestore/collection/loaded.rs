//! The documents that were read together, and what is known of all of them: their columns, their
//! order and which of them pass the local filter. A document that arrives is added to each of
//! these, and nothing is worked out anew for the ones before it.

use std::collections::HashMap;
use std::sync::Arc;

use firecraft_model::firestore::query::Query;
use firecraft_model::firestore::{DatabaseName, Kind, Value};

use super::super::query::local::LocalFilter;
use super::super::rows::metadata;
use super::super::running::LargeRead;
use super::super::spot::Spot;
use super::Source;
use crate::data_views::layout::Discovery;
use crate::data_views::list::List;
use crate::data_views::rows::{DataRow, More, SortKey, SortNotes, compared, sorted};
use crate::tokens::data::{
    GEOPOINT_CHARACTERS, MEASURED_CHARACTERS, NUMBER_CHARACTERS, TIMESTAMP_CHARACTERS,
    WIDE_CHARACTERS,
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

    /// Whether what is read next is shown after everything there is.
    #[must_use]
    pub fn grows_at_its_end(&self) -> bool {
        self.keys.is_empty()
    }
}

/// What the values of a field at the top of the documents are.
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
    /// The most characters an ID has, on the first page and on all.
    first_id: usize,
    widest_id: usize,
}

impl Tally {
    pub(in super::super) fn read(&mut self, at: usize, row: &DataRow, of_first: bool) {
        self.discovery.read(&row.fields);
        let id = row.id.chars().count();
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
    }

    pub(in super::super) fn kind(&self, name: &str) -> Option<Kind> {
        self.values.get(name).map_or(Some(Kind::Null), Values::kind)
    }

    /// The most characters a value of the first page shows, or of a later one when it has none.
    pub(in super::super) fn characters(&self, name: &str) -> usize {
        let of = self.values.get(name);
        of.and_then(|it| it.first.or(it.widest)).unwrap_or(0)
    }

    pub(in super::super) const fn id_characters(&self) -> usize {
        self.first_id
    }

    pub(in super::super) const fn widest_id(&self) -> usize {
        self.widest_id
    }

    pub(in super::super) fn since(&self, name: &str) -> usize {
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

    pub tally: Tally,
    pub sort: Vec<SortKey>,
    notes: SortNotes,
    pub ordered: Ordered,
    /// The rows that the local filter lets through, as they rise; none while nothing is
    /// filtered.
    pub passes: Option<List<usize>>,
    /// How many of the rows that are shown are paths without a document.
    pub missing_shown: usize,
}

impl Loaded {
    pub(super) fn from(by: Source, sort: Vec<SortKey>) -> Self {
        Self {
            by,
            sort,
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

    /// Finds and counts anew what the columns are made of, in all rows: one that changed or came
    /// in between may have brought a name, or have been the last with one.
    pub(super) fn recount(&mut self) {
        self.tally = Tally::default();
        for (at, row) in self.rows.iter().enumerate() {
            let of_first = self.pages == 0 || at < self.first;
            self.tally.read(at, row, of_first);
        }
    }

    pub(super) fn end_page(&mut self) {
        self.whole = self.rows.len();
        if self.pages == 0 {
            self.first = self.whole;
        }
        self.pages = self.pages.saturating_add(1);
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
        if self.is_group() {
            spot.at(row.id.as_str())
        } else {
            spot.below(&row.id)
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
        let mut loaded = Loaded::from(Source::Listing, Vec::new());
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
                let mut parts = Loaded::from(Source::Listing, sort.clone());
                let mut rows = rows().into_iter();
                for size in [1, 49, 3, 47, 25, 25] {
                    parts.append(rows.by_ref().take(size).collect(), lens);
                    if parts.rows.len() % 50 == 0 {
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
