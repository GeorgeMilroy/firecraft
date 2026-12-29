//! The tables of a tab: that of the documents it shows, and in the panel view one of each
//! collection that is loaded below them (UX-214). Each has its own order and selection. The
//! columns are those that are remembered for the path of its collection, as in a tab of its own.
//!
//! The table of a deeper collection belongs to the documents it is of and goes with them, so that
//! it can name them by their places. The order alone is known by the path: it is there again when
//! the documents are read anew, as that of the tab is.

use std::collections::BTreeSet;
use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Direction, is_document_name};

use super::super::columns::pattern;
use super::super::many::Among;
use super::super::query::local::LocalFilter;
use super::super::spot::Spot;
use super::arranged::{Arranged, Arranges, Ids, Laid};
use super::loaded::{Lens, Loaded, Ordered, Rows};
use super::{Collection, Column, DataView, not_all};
use crate::data_views::find::matches;
use crate::data_views::layout::{ColumnKey, ColumnLayout};
use crate::data_views::list::List;
use crate::data_views::rows::{MAX_SORT_KEYS, More, SortKey};

/// The rows that are selected in a table.
#[derive(Clone, Default)]
struct Selection {
    rows: Arc<BTreeSet<usize>>,
    /// They were not picked but selected all at once.
    all: bool,
}

/// The table of a collection below a document.
pub(in super::super) struct Sheet {
    spot: Spot,
    this: DatabaseName,
    /// Lets everything through. A panel is filtered by names, when it is shown.
    filter: LocalFilter,
    shown: Loaded,
    columns: Arc<Vec<Column>>,
    arranged: Arranged,
    /// The order that was there before, until the layout says which columns there are.
    due: Option<Vec<SortKey>>,
    selected: Selection,
    /// The state since which rows only came after those there were, and the state now.
    base: u64,
    revision: u64,
}

/// A table of a tab, as it is shown now.
#[derive(Clone, Copy)]
pub struct TableView<'a> {
    spot: &'a Spot,
    shown: &'a Loaded,
    laid: Laid<'a>,
    selected: &'a Arc<BTreeSet<usize>>,
    all: bool,
    /// What the IDs of the rows hold that are shown.
    named: &'a str,
    since: (u64, u64, u64),
}

/// How a user orders the loaded rows, by the name of a column.
#[derive(Clone, Copy, Debug)]
pub enum Sort<'a> {
    /// By this column alone, and whether downwards; none leaves them as they were read (UX-103).
    By(Option<(&'a str, bool)>),
    /// By this column after those that order them already, or in its place among them; without a
    /// direction it is taken out of the order (UX-202).
    Too(&'a str, Option<bool>),
}

impl Sort<'_> {
    /// What orders the rows with it, which `sort` orders now; none when nothing changes.
    pub(super) fn after(self, sort: &[SortKey], columns: &[Column]) -> Option<Vec<SortKey>> {
        let key_of = |name: &str| {
            let column = columns.iter().find(|column| column.name() == name)?;
            Some(column.key.clone())
        };
        match self {
            Self::By(by) => {
                let by = by.and_then(|(name, descending)| Some((key_of(name)?, descending)));
                let key = by.map(|(column, descending)| SortKey { column, descending });
                Some(key.into_iter().collect())
            }
            Self::Too(name, descending) => {
                let column = key_of(name)?;
                let mut sort = sort.to_vec();
                let is_full = sort.len() >= MAX_SORT_KEYS;
                match (sort.iter_mut().find(|key| key.column == column), descending) {
                    (Some(key), Some(descending)) => key.descending = descending,
                    (Some(_), None) => sort.retain(|key| key.column != column),
                    (None, Some(descending)) if !is_full => {
                        sort.push(SortKey { column, descending });
                    }
                    (None, _) => return None,
                }
                Some(sort)
            }
        }
    }
}

impl Sheet {
    pub(super) fn new(spot: Spot, this: DatabaseName, sort: Vec<SortKey>) -> Self {
        let mut sheet = Self {
            filter: LocalFilter::new(spot.clone(), this.clone()),
            spot,
            this,
            shown: Loaded::default(),
            columns: Arc::default(),
            arranged: Arranged::default(),
            due: Some(sort.clone()),
            selected: Selection::default(),
            base: 0,
            revision: 0,
        };
        sheet.shown.sort = sheet.known(sort);
        sheet
    }

    /// Shows `rows`: more than there were, or some of them `changed`.
    pub(super) fn follow(&mut self, rows: &Rows, changed: bool) {
        let lens = Lens {
            filter: &self.filter,
            spot: &self.spot,
            this: &self.this,
        };
        let is_there =
            |shown: &Loaded, at: &usize| shown.rows.get(*at).is_some_and(|row| !row.is_deleted());
        let mut there: Vec<usize> = Vec::new();
        if changed {
            let selected = self.selected.rows.iter().copied();
            there = selected.filter(|at| is_there(&self.shown, at)).collect();
        }
        self.shown.take_all(rows, changed, lens);
        // One that was deleted since is not selected any more, as in the table of the tab.
        there.retain(|at| !is_there(&self.shown, at));
        if !there.is_empty() {
            let selected = Arc::make_mut(&mut self.selected.rows);
            selected.retain(|at| !there.contains(at));
        }
        self.name_columns();
        self.moved(changed);
    }

    /// The rows are others, or in another order, or more came after them.
    const fn moved(&mut self, anew: bool) {
        self.revision = self.revision.wrapping_add(1);
        if anew {
            self.base = self.revision;
        }
    }

    fn name_columns(&mut self) {
        let columns = self.shown.columns_after(&self.columns);
        if columns != *self.columns {
            self.columns = Arc::new(columns);
            self.arranged.arrange(&self.columns);
        }
    }

    /// `sort` without the columns that the layout does not bring.
    fn known(&self, mut sort: Vec<SortKey>) -> Vec<SortKey> {
        let watched = self.arranged.watched();
        sort.retain(|key| !watched.lacks(&key.column));
        sort
    }

    fn sort_by(&mut self, sort: Vec<SortKey>) {
        self.shown.sort = sort;
        let lens = Lens {
            filter: &self.filter,
            spot: &self.spot,
            this: &self.this,
        };
        self.shown.reorder(lens);
        self.moved(true);
    }

    fn table<'a>(&'a self, named: &'a str, (loads, filtered): (u64, u64)) -> TableView<'a> {
        TableView {
            spot: &self.spot,
            shown: &self.shown,
            laid: Arranges::laid(self),
            selected: &self.selected.rows,
            all: self.selected.all,
            named,
            since: (loads, self.base, filtered),
        }
    }

    /// Counts what changed of it.
    pub(super) fn state(&self) -> u64 {
        let arrangement = Arranges::laid(self).arrangement();
        self.revision.wrapping_add(arrangement)
    }

    pub(super) const fn rows(&self) -> &Rows {
        &self.shown.rows
    }

    /// The documents in the order they are shown in.
    pub(super) const fn order(&self) -> &Ordered {
        &self.shown.ordered
    }
}

impl Arranges for Sheet {
    fn pattern(&self) -> Option<String> {
        Some(pattern(self.spot.path()?, false))
    }

    fn laid(&self) -> Laid<'_> {
        let tally = &self.shown.tally;
        Laid::new(&self.columns, &self.arranged, tally, Ids::Short, false)
    }

    fn arranged(&mut self) -> &mut Arranged {
        &mut self.arranged
    }

    fn lay(&mut self, layout: Option<ColumnLayout>) {
        self.arranged.set(layout);
        if self.shown.watch(&self.arranged.watched()) {
            self.name_columns();
        }
        self.arranged.arrange(&self.columns);
        let due = self.due.take();
        let sort = self.known(due.unwrap_or_else(|| self.shown.sort.clone()));
        if sort != self.shown.sort {
            self.sort_by(sort);
        }
    }
}

impl<'a> TableView<'a> {
    /// The collection it is of.
    #[must_use]
    pub const fn spot(self) -> &'a Spot {
        self.spot
    }

    #[must_use]
    pub const fn laid(self) -> Laid<'a> {
        self.laid
    }

    /// The loaded documents, in the order they were read.
    #[must_use]
    pub const fn rows(self) -> &'a Rows {
        &self.shown.rows
    }

    /// The rows in the order they are shown, as places in [`TableView::rows`], without those that the
    /// filter of its panel holds back.
    #[must_use]
    pub fn order(self) -> Ordered {
        self.shown.ordered.named(self.named)
    }

    /// The most characters an ID has.
    #[must_use]
    pub const fn widest_id(self) -> usize {
        self.shown.tally.widest_id()
    }

    /// The rows that are paths without a document.
    #[must_use]
    pub const fn missing(self) -> &'a List<usize> {
        &self.shown.missing
    }

    /// What stays the same while nothing happens to the rows, their order and what is filtered but
    /// that rows come after those there are: the load, the state of the rows, and the filters.
    #[must_use]
    pub const fn since(self) -> (u64, u64, u64) {
        self.since
    }

    /// The first row that has a value in the column `key`.
    #[must_use]
    pub fn first_with(self, key: &ColumnKey) -> usize {
        let path = key.field();
        path.map_or(0, |path| self.shown.tally.since_path(path))
    }

    /// The columns that the loaded rows are sorted by here, first the one that counts most, and
    /// whether downwards (UX-202).
    #[must_use]
    pub fn sort(self) -> Vec<(String, bool)> {
        let keys = self.shown.sort.iter().filter_map(|key| {
            let mut columns = self.laid.columns().iter();
            let column = columns.find(|column| column.key == key.column)?;
            Some((column.name(), key.descending))
        });
        keys.collect()
    }

    /// The columns that the server ordered the rows by, and whether downwards; none while they are
    /// in an order of FireCraft's own.
    #[must_use]
    pub fn server_sort(self) -> Vec<(String, bool)> {
        if !self.shown.sort.is_empty() {
            return Vec::new();
        }
        let orders = self.shown.query().map(|query| query.orders.as_slice());
        let orders = orders.unwrap_or_default().iter();
        let named = orders.filter_map(|order| {
            let key = if is_document_name(&order.field) {
                ColumnKey::Id
            } else {
                ColumnKey::Field(order.field.clone())
            };
            let mut columns = self.laid.columns().iter();
            let column = columns.find(|column| column.key == key)?;
            Some((column.name(), order.direction == Direction::Descending))
        });
        named.collect()
    }

    /// What in the order is FireCraft's own (UX-202).
    #[must_use]
    pub fn sort_notes(self) -> Vec<String> {
        self.shown.sort_notes()
    }

    /// Why no further column can be added to the order of the loaded rows.
    #[must_use]
    pub fn why_not_sorted_too(self) -> Option<String> {
        (self.shown.sort.len() >= MAX_SORT_KEYS).then(|| {
            tr!(
                one: "Rows are sorted by at most {count} column.",
                other: "Rows are sorted by at most {count} columns.",
                count = MAX_SORT_KEYS
            )
        })
    }

    /// The selected rows, as places in [`TableView::rows`].
    #[must_use]
    pub const fn selected(self) -> &'a Arc<BTreeSet<usize>> {
        self.selected
    }

    /// Whether the selected rows were selected all at once, not picked.
    #[must_use]
    pub fn is_all_selected(self) -> bool {
        self.all && !self.selected.is_empty()
    }

    /// The documents that are shown, those `among` the rows alone where it is given, in the order
    /// they are shown and without the paths at which there is none; and how many of these there are.
    #[must_use]
    pub fn documents(self, among: Option<&BTreeSet<usize>>) -> (Vec<Spot>, usize) {
        let order = self.order();
        let (mut places, all): (Vec<_>, Option<_>) = match among {
            // They are looked for one by one: most often they are few.
            Some(among) => {
                let places = among
                    .iter()
                    .filter_map(|at| Some((order.place_of(*at)?, *at)));
                (places.collect(), None)
            }
            None => (Vec::new(), Some(order.iter())),
        };
        places.sort_unstable();
        let places = places.into_iter().map(|(_, at)| at);
        let mut without: usize = 0;
        let there = places.chain(all.into_iter().flatten()).filter(|at| {
            let missing = self.missing().contains(at);
            without = without.saturating_add(usize::from(missing));
            !missing
        });
        let spots = there.filter_map(|at| {
            let row = self.shown.rows.get(at)?;
            Some(self.shown.spot_of(self.spot, row))
        });
        (spots.collect(), without)
    }
}

impl Collection {
    /// The table of the documents that the tab shows.
    #[must_use]
    pub fn own_table(&self) -> TableView<'_> {
        let of_panels = self.looks.view == DataView::Panels;
        TableView {
            spot: &self.spot,
            shown: &self.shown,
            laid: self.laid(),
            selected: &self.selected,
            all: self.selected_all,
            named: if of_panels { self.panels.filter(0) } else { "" },
            since: (self.loads, self.base, self.panels.filtered()),
        }
    }

    /// The table of the collection at `spot`: what the tab shows, or what is loaded below it.
    #[must_use]
    pub fn table_of(&self, spot: &Spot) -> Option<TableView<'_>> {
        if *spot == self.spot {
            return Some(self.own_table());
        }
        let sheet = self.below.sheet(self.path_here(spot)?)?;
        let named = self.level_of(spot).map_or("", |at| self.panels.filter(at));
        Some(sheet.table(named, (self.loads, self.panels.filtered())))
    }

    /// The table that is in use: that of the panel in use, and in another view that of the tab.
    /// None while the panel holds no documents.
    #[must_use]
    pub fn table_in_use(&self) -> Option<TableView<'_>> {
        self.table_of(&self.place_in_use()?)
    }

    /// The collection whose documents are in use: that of the panel in use, and in another view that
    /// of the tab. None while the panel in use holds no documents.
    #[must_use]
    pub fn place_in_use(&self) -> Option<Spot> {
        match self.looks.view {
            DataView::Panels => self.panel_place(self.focused_panel()),
            _ => Some(self.spot.clone()),
        }
    }

    /// Orders the loaded rows of the table of `spot`. Reads nothing (UX-103).
    pub fn sort_in(&mut self, spot: &Spot, by: Sort<'_>) {
        let Some(table) = self.table_of(spot) else {
            return;
        };
        let Some(sort) = by.after(&table.shown.sort, table.laid.columns()) else {
            return;
        };
        if *spot == self.spot {
            self.sort_by(sort);
        } else if let Some(path) = self.path_here(spot).map(str::to_owned)
            && let Some(sheet) = self.below.sheet_mut(&path)
        {
            sheet.due = None;
            sheet.sort_by(sort.clone());
            self.panels.keep_order(path, sort);
            self.redraw_tree();
        }
    }

    /// Selects `rows` in the table of `spot`, as places in [`TableView::rows`]; `all` says that they
    /// were not picked but selected all at once, and `current` which one the details show.
    pub fn select_in(
        &mut self,
        spot: &Spot,
        rows: Arc<BTreeSet<usize>>,
        current: Option<usize>,
        all: bool,
    ) {
        if *spot == self.spot {
            self.select_rows(rows, current, all);
        } else if let Some(path) = self.path_here(spot).map(str::to_owned)
            && let Some(sheet) = self.below.sheet_mut(&path)
        {
            let current = current.and_then(|at| Some(spot.below(&sheet.rows().get(at)?.id)));
            sheet.selected = Selection { rows, all };
            if let Some(level) = self.level_of(spot) {
                self.point_in_panel(level, current);
            }
        }
    }

    /// Leaves selected in the table of `spot` what its panel still shows, as a local filter does
    /// (FS-053).
    pub(super) fn select_shown(&mut self, spot: &Spot) {
        let Some(table) = self.table_of(spot) else {
            return;
        };
        let (rows, named) = (table.rows(), table.named);
        let shown = |at: &usize| {
            let row = rows.get(*at);
            row.is_some_and(|row| matches(&row.id, named, false))
        };
        if named.is_empty() || table.selected.iter().all(shown) {
            return;
        }
        let stays: BTreeSet<usize> = table.selected.iter().copied().filter(shown).collect();
        let (all, stays) = (table.all, Arc::new(stays));
        let current = if *spot == self.spot {
            self.current
        } else {
            let current = self.level_of(spot).and_then(|level| self.current_in(level));
            current.and_then(|current| rows.iter().position(|row| spot.below(&row.id) == *current))
        };
        let current = current.filter(|at| stays.contains(at));
        self.select_in(spot, stays, current, all);
    }

    /// How many documents of the collection at `spot` arrived that cannot be read (SEC-061).
    pub(super) fn unread_in(&self, spot: &Spot) -> u64 {
        if *spot == self.spot {
            // The tree shows what is below the documents as well.
            let deeper = match self.looks.view {
                DataView::Tree => self.below.unread(),
                DataView::Table | DataView::Json | DataView::Panels => 0,
            };
            return self.unread().saturating_add(deeper);
        }
        let path = self.path_here(spot).unwrap_or_default();
        let (_, _, unread) = self.below.standing(path);
        unread
    }

    /// Why nothing is done with everything that is loaded of the collection at `spot`, as
    /// [`Collection::why_not_all`].
    #[must_use]
    pub fn why_not_all_in(&self, spot: &Spot) -> Option<String> {
        not_all(self.unread_in(spot))
    }

    /// The same for documents that were chosen as `among` says of what is at `spot`, the collection or
    /// the document of a panel. None where they stand for no more than themselves.
    #[must_use]
    pub fn why_not_among(&self, among: Among, spot: &Spot) -> Option<String> {
        match among {
            Among::Picked => None,
            Among::AllSelected | Among::Loaded => self.why_not_all_in(spot),
            Among::AllAcross => not_all(self.unread_with_below(spot)),
        }
    }

    /// Whether every document of the collection at `spot` is loaded and was read, so that the rows
    /// are all of it.
    #[must_use]
    pub fn is_whole_in(&self, spot: &Spot) -> bool {
        if *spot == self.spot {
            return self.shown.more == More::None && self.unread() == 0;
        }
        let path = self.path_here(spot).unwrap_or_default();
        let (_, _, unread) = self.below.standing(path);
        self.below.is_whole(path) && unread == 0
    }

    /// How the documents at `spots` were chosen in the table of `spot`, as [`Collection::among`].
    #[must_use]
    pub fn among_in(&self, spot: &Spot, spots: &[Spot]) -> Among {
        let all = self.table_of(spot).is_some_and(|table| {
            let selected = || table.documents(Some(table.selected)).0;
            table.is_all_selected() && (spots.len() > 1 || selected() == spots)
        });
        if all {
            Among::AllSelected
        } else {
            Among::Picked
        }
    }

    /// Has a table for each panel of documents.
    pub(in super::super) fn open_sheets(&mut self) {
        if self.looks.view != DataView::Panels || !self.panels.look(self.panels_seen()) {
            return;
        }
        let mut opened = false;
        for spot in self.collections_shown() {
            let path = spot.path().unwrap_or_default().to_owned();
            let new = || Sheet::new(spot, self.this.clone(), self.panels.order_of(&path));
            opened |= self.below.open_sheet(&path, new);
        }
        if opened {
            self.redraw_tree();
        }
    }

    /// Does `with` to its table and to each of those below the documents.
    pub(in super::super) fn each_table(&mut self, mut with: impl FnMut(&mut dyn Arranges)) {
        with(self);
        let before = self.below.sheet_state();
        self.below.each_sheet(|sheet| with(sheet));
        if self.below.sheet_state() != before {
            self.redraw_tree();
        }
    }

    pub(in super::super) fn sheet_mut(&mut self, path: &str) -> Option<&mut Sheet> {
        self.below.sheet_mut(path)
    }
}
