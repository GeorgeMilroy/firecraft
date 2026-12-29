//! Which documents something is offered for: those that are selected in the view that is shown,
//! or the one that is pointed at there. Every menu, the command palette and the headers ask here,
//! so that none of them acts on what the user does not see marked. What is selected in another
//! view of the tab counts for nothing until that view is shown again.

use std::collections::{BTreeSet, HashSet};

use firecraft_engine::LeadsTo;
use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::many::Among;
use firecraft_ui_core::app::front::firestore::pasting::{Below, PastedAt, elsewhere};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::rows::DataRow;
use firecraft_ui_core::data_views::tree_nodes::NodePath;
use firecraft_ui_core::tokens::data::PASTE_CELLS;
use gpui::App;

use super::super::AppView;
use super::super::parts::{short, short_name};
use super::panes::{Held, Pointed, Surface, Way};
use crate::components::table::Rows;

/// The documents that a view means. There is always one at least, but for a selection of items under
/// different parents that holds none.
#[derive(Clone)]
pub(super) struct Meant {
    /// The one that is pointed at, or the only one: it alone is edited and duplicated.
    pub one: Option<Spot>,
    /// All of them, in the order they are shown.
    pub all: Vec<Spot>,
    pub among: Among,
    /// How many are selected besides at which there is no document: what changes these says so.
    pub left_out: usize,
    /// They are of a selection of items under different parents (UX-218): what is offered says that
    /// it is for each of them.
    pub across: Option<Across>,
    /// The collection of the table that they were chosen in; none where they are of no table. Of
    /// those under different parents in a panel, what the panel is of.
    pub of: Option<Spot>,
}

/// A selection of items under different parents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Across {
    /// How many items it has.
    pub items: usize,
    /// None of them is anything else than a document, so that those that are there can be changed
    /// together. One that was deleted, or was never there, is left out of [`Meant::all`].
    pub documents: bool,
}

impl Meant {
    /// The document that the user pointed at.
    pub(super) fn one(spot: Spot) -> Self {
        Self {
            one: Some(spot.clone()),
            all: vec![spot],
            among: Among::Picked,
            left_out: 0,
            across: None,
            of: None,
        }
    }

    pub(super) fn are_several(&self) -> bool {
        self.all.len() > 1
    }
}

/// The cell from which is pasted, with its place, as they were when the user asked for that.
#[derive(Clone)]
pub(super) struct Begins {
    pub pointed: Pointed,
    pub at: PastedAt,
    pub row: usize,
    pub column: String,
}

/// Where the documents of `rows` are. In the tree of a collection group one can be selected at
/// each of its nodes, and is still one document.
fn each_once(collection: &Collection, rows: Vec<&DataRow>) -> Vec<Spot> {
    let mut spots: Vec<Spot> = rows
        .into_iter()
        .map(|row| collection.spot_of_row(row))
        .collect();
    if collection.is_group() {
        let mut seen = HashSet::new();
        spots.retain(|spot| seen.insert(spot.clone()));
    }
    spots
}

impl AppView {
    /// The documents that the view shown in `tab` means: for the menu of `row` the selected ones
    /// when it is one of them, and else its own; without a row the selected ones, or where one at
    /// most is selected, the one pointed at. None when the view points at none, and none for a
    /// path without a document.
    pub(super) fn meant(&self, tab: TabId, row: Option<usize>, cx: &App) -> Option<Meant> {
        if self.is_result(tab) {
            return self.meant_in_result(tab, row, cx);
        }
        let state = &self.front.firestore;
        let Some(collection) = state.collection(tab) else {
            let document = state.document(tab)?;
            return document.row().map(|_| Meant::one(document.spot().clone()));
        };
        let way = self.way_of(tab, collection);
        let pane = self.pane(tab)?;
        let held = pane.held(way)?;
        let of_menu = row.is_some();
        let (row, is_in, all_at_once, selected, left_out) = match pane.surface(way)? {
            Surface::Cards(cards) => (row.or(cards.read(cx).pointed()), true, false, Vec::new(), 0),
            Surface::Grid(table) => {
                let table = table.read(cx);
                let row = row.or(table.pointed());
                let place = self.table_place(tab, way);
                let shown = place.and_then(|place| collection.table_of(&place));
                let (selected, left_out) = if let Some(shown) = shown {
                    // The state says which: a table that is not in front still shows the rows as
                    // they were when it was.
                    shown.documents(Some(shown.selected()))
                } else {
                    let there = held.documents_among(table.selected());
                    let gone = held.missing_among(table.selected());
                    (
                        each_once(collection, there),
                        each_once(collection, gone).len(),
                    )
                };
                let is_in = row.is_none_or(|row| table.is_selected(row));
                (row, is_in, table.is_all_selected(), selected, left_out)
            }
        };
        let pointed = row
            .and_then(|row| held.document(row))
            .filter(|(_, there)| *there)
            .map(|(row, _)| collection.spot_of_row(row));
        let several = selected.len() > 1 && !of_menu;
        let across = self.across_in(tab, way, cx);
        if let Some(across) = across.filter(|_| is_in || !of_menu) {
            return Some(Meant {
                one: None,
                across: Some(across),
                of: self.place_in_panel(tab, way),
                all: selected,
                left_out,
                among: if all_at_once {
                    Among::AllAcross
                } else {
                    Among::Picked
                },
            });
        }
        let takes = !selected.is_empty() && (is_in || several);
        let of = self.table_place(tab, way);
        let of = of.or_else(|| self.chosen_from_panel(tab, way, cx).filter(|_| takes));
        let (all, all_at_once, left_out) = if takes {
            (selected, all_at_once, left_out)
        } else {
            // In a panel what is selected all at once can be the fields of one document.
            let of_panel = matches!(way, Way::Panel(_));
            (vec![pointed.clone()?], all_at_once && is_in && !of_panel, 0)
        };
        // Those that were selected all at once stand for everything (SEC-061). Cards show the rows
        // of the table without what is selected there.
        let among = match way {
            Way::Table | Way::Cards => collection.among(&all),
            Way::Panel(_) if self.table_place(tab, way).is_some() => of
                .as_ref()
                .map_or(Among::Picked, |place| collection.among_in(place, &all)),
            Way::Tree | Way::Json | Way::Panel(_) if all_at_once => Among::AllSelected,
            Way::Tree | Way::Json | Way::Panel(_) => Among::Picked,
        };
        let one = match all.as_slice() {
            [one] => Some(one.clone()),
            _ => pointed.filter(|spot| all.contains(spot)).or_else(|| {
                // The one whose fields stand beside the table.
                if matches!(way, Way::Panel(_)) {
                    let spot = collection.detailed().there();
                    return spot.filter(|spot| all.contains(spot)).cloned();
                }
                let (at, _) = collection.current().filter(|_| way == Way::Table)?;
                collection.spot_of(at).filter(|spot| all.contains(spot))
            }),
        };
        Some(Meant {
            one,
            all,
            among,
            left_out,
            across: None,
            of,
        })
    }

    /// The collection of the documents that are selected in the panel `way`, where it is no table:
    /// that of the panel, or in a tree also one below its documents.
    fn chosen_from_panel(&self, tab: TabId, way: Way, cx: &App) -> Option<Spot> {
        let place = self.place_in_panel(tab, way)?;
        let Some(nodes) = self.nodes_in(tab, way) else {
            return self.lines_in(tab, way).is_some().then_some(place);
        };
        let first = *self.table_of(tab, way)?.read(cx).selected().first()?;
        let above = nodes.path(first)?.parent().to_vec();
        if above.is_empty() {
            return Some(place);
        }
        let collection = self.front.firestore.collection(tab)?;
        collection.spot_of_node(Some(&place), &NodePath(above))
    }

    /// Why what is selected in the view `way` of `tab` is not copied: it stands for everything, and not
    /// everything could be read (SEC-061). In the tree of a panel it stands for what a deletion of it
    /// would, which is no more than the collection it is of while one parent is meant.
    pub(super) fn why_not_copied(&self, tab: TabId, way: Way, cx: &App) -> Option<String> {
        if !self.shows_all_selected(tab, way, cx) {
            return None;
        }
        let state = &self.front.firestore;
        if let Some(several) = state.several(tab) {
            return several.why_not_all();
        }
        let collection = state.collection(tab)?;
        if !matches!(way, Way::Panel(_)) || self.nodes_in(tab, way).is_none() {
            return collection.why_not_all();
        }
        let (among, of) = if self.gathers(tab, way) {
            (Among::AllAcross, self.place_in_panel(tab, way))
        } else {
            (Among::AllSelected, self.chosen_from_panel(tab, way, cx))
        };
        // Fields and collections beside each other leave no document out.
        collection.why_not_among(among, &of?)
    }

    /// What is selected in the tree `way` of `tab`, when it is of items under different parents. What
    /// was selected all at once in a panel is, whatever is there: documents that cannot be read may
    /// stand under another parent (SEC-061).
    fn across_in(&self, tab: TabId, way: Way, cx: &App) -> Option<Across> {
        let nodes = self.nodes_in(tab, way).filter(|_| self.gathers(tab, way))?;
        let table = self.table_of(tab, way)?.read(cx);
        let selected = table.selected();
        let first = *selected.first()?;
        let everything = matches!(way, Way::Panel(_)) && table.is_all_selected();
        let apart = everything || selected.iter().any(|row| !nodes.are_siblings(first, *row));
        apart.then_some(Across {
            items: selected.len(),
            documents: selected.iter().all(|row| nodes.is_document(*row)),
        })
    }

    /// The cell of the table that `tab` shows from which a paste begins: the first of the block that
    /// is taken, or the one that the user points at.
    pub(super) fn begins_at(&self, tab: TabId, cx: &App) -> Option<Begins> {
        if let Some((_, cells)) = self.block_in(tab, cx) {
            let row = cells.rows.first().copied()?;
            return self.begins_in(tab, row, cells.columns.first()?.clone());
        }
        let table = self.table_shown(tab)?.read(cx);
        self.begins_in(tab, table.pointed()?, table.active_column_id().to_string())
    }

    /// The cell of `column` in `row` of the table that `tab` shows, with where that is now.
    pub(super) fn begins_in(&self, tab: TabId, row: usize, column: String) -> Option<Begins> {
        let way = self.current_way(tab)?;
        Some(Begins {
            pointed: self.pointed(tab, way, row)?,
            at: self.pasted_at(tab, way)?,
            row,
            column,
        })
    }

    /// The place whose documents `way` shows as a table; none in another view.
    fn pasted_at(&self, tab: TabId, way: Way) -> Option<PastedAt> {
        let collection = self.table_place(tab, way).filter(|_| way != Way::Cards)?;
        let leads = self.leads_of(&collection)?;
        Some(PastedAt { collection, leads })
    }

    /// Where the connection of `spot` leads now.
    fn leads_of(&self, spot: &Spot) -> Option<LeadsTo> {
        let view = self.front.connections.view(&spot.connection).ok()?;
        Some(LeadsTo::of(view))
    }

    /// The documents that a paste from the cell `begins` can fall on, and its columns: just what
    /// the table shows from there on, in its order (UX-206).
    ///
    /// # Errors
    ///
    /// Why nothing is pasted: that cell is not shown any more, or not there. What took its place is
    /// not meant.
    pub(super) fn pasted_over(&self, begins: &Begins, cx: &App) -> Result<Below, String> {
        let (tab, way) = (begins.pointed.tab, begins.pointed.way);
        let collection = self.front.firestore.collection(tab);
        let collection = collection.filter(|it| {
            self.current_way(tab) == Some(way)
                && it.place_in_use().as_ref() == Some(&begins.at.collection)
                // The core decides this by the place that the change was prepared for. Here it is
                // only said early, before anything is read from the clipboard.
                && self.leads_of(&begins.at.collection).as_ref() == Some(&begins.at.leads)
        });
        let (collection, pane) = collection.zip(self.pane(tab)).ok_or_else(elsewhere)?;
        // The place is the same, and shown in another way or not read again yet.
        let (Some(Surface::Grid(table)), Some(Held::Documents(held))) =
            (pane.surface(way), pane.held(way))
        else {
            return Err(tr!(
                "The table is not shown there any more, so nothing was pasted."
            ));
        };
        let places = self.places_now(&begins.pointed, &BTreeSet::from([begins.row]));
        let row = places.and_then(|places| places.first().copied());
        let row =
            row.ok_or_else(|| tr!("The row is not shown any more, so nothing was pasted."))?;
        let columns = table.read(cx).columns();
        let first = columns.iter().position(|it| it.name() == begins.column);
        let columns = first.and_then(|first| columns.get(first..));
        let columns = columns
            .ok_or_else(|| tr!("The column is not shown any more, so nothing was pasted."))?;
        let documents = (row..).map_while(|place| {
            let (at, shown) = held.row(place)?;
            let there = !held.is_missing(at) && !shown.is_deleted();
            Some((collection.spot_of_row(shown), there))
        });
        Ok(Below {
            at: begins.at.clone(),
            documents: documents.take(PASTE_CELLS).collect(),
            rows: Rows::count(held.as_ref()).saturating_sub(row),
            columns: columns
                .iter()
                .map(|it| held.key(it.name()).and_then(ColumnKey::field).cloned())
                .collect(),
        })
    }

    /// The name of the document at `spot` where an entry stands away from it: with its path where
    /// the rows of `tab` are of several collections, in which IDs may be the same,
    /// and where it is not of the collection that `tab` shows.
    pub(super) fn name_away(&self, tab: TabId, spot: &Spot) -> String {
        let collection = self.front.firestore.collection(tab);
        // The tree shows documents of collections below its own too.
        let elsewhere = |it: &Collection| {
            let above = spot.path().and_then(|path| path.rsplit_once('/'));
            it.is_group() || above.map(|(above, _)| above) != it.spot().path()
        };
        match spot
            .path()
            .filter(|_| self.is_result(tab) || collection.is_some_and(elsewhere))
        {
            Some(path) => short_name(path),
            None => short(spot.id()),
        }
    }
}
