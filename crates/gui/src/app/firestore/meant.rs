//! Which documents something is offered for: those that are selected in the view that is shown,
//! or the one that is pointed at there. Every menu, the command palette and the headers ask here,
//! so that none of them acts on what the user does not see marked. What is selected in another
//! view of the tab counts for nothing until that view is shown again.

use firecraft_ui_core::app::front::firestore::many::Among;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::workspace::model::TabId;
use gpui::App;

use super::super::AppView;
use super::super::parts::{short, short_name};
use super::panes::{Surface, Way};

/// The documents that a view means. There is always one at least.
#[derive(Clone)]
pub(super) struct Meant {
    /// The one that is pointed at, or the only one: it alone is edited and duplicated.
    pub one: Option<Spot>,
    /// All of them, in the order they are shown.
    pub all: Vec<Spot>,
    pub among: Among,
}

impl Meant {
    /// The document that the user pointed at.
    pub(super) fn one(spot: Spot) -> Self {
        Self {
            one: Some(spot.clone()),
            all: vec![spot],
            among: Among::Picked,
        }
    }

    pub(super) fn are_several(&self) -> bool {
        self.all.len() > 1
    }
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
        let (row, is_in, all_at_once, selected) = match pane.surface(way)? {
            Surface::Cards(cards) => (row.or(cards.read(cx).pointed()), true, false, Vec::new()),
            Surface::Grid(table) => {
                let table = table.read(cx);
                let row = row.or(table.pointed());
                let selected = if way == Way::Table {
                    self.selected_spots(tab)
                } else {
                    let documents = held.documents_among(table.selected()).into_iter();
                    documents.map(|row| collection.spot_of_row(row)).collect()
                };
                let is_in = row.is_none_or(|row| table.is_selected(row));
                (row, is_in, table.is_all_selected(), selected)
            }
        };
        let pointed = row
            .and_then(|row| held.document(row))
            .filter(|(_, there)| *there)
            .map(|(row, _)| collection.spot_of_row(row));
        let several = selected.len() > 1 && !of_menu;
        let (all, all_at_once) = if !selected.is_empty() && (is_in || several) {
            (selected, all_at_once)
        } else {
            (vec![pointed.clone()?], all_at_once && is_in)
        };
        // Those that were selected all at once stand for everything (SEC-061). Cards show the rows
        // of the table without what is selected there.
        let among = match way {
            Way::Table | Way::Cards => collection.among(&all),
            Way::Tree | Way::Json if all_at_once => Among::AllSelected,
            Way::Tree | Way::Json => Among::Picked,
        };
        let one = match all.as_slice() {
            [one] => Some(one.clone()),
            _ => pointed.filter(|spot| all.contains(spot)).or_else(|| {
                // The one whose fields stand beside the table.
                let (at, _) = collection.current().filter(|_| way == Way::Table)?;
                collection.spot_of(at).filter(|spot| all.contains(spot))
            }),
        };
        Some(Meant { one, all, among })
    }

    /// The name of the document at `spot` where an entry stands away from it: with its path where
    /// the rows of `tab` are of several collections, in which IDs may be the same.
    pub(super) fn name_away(&self, tab: TabId, spot: &Spot) -> String {
        let collection = self.front.firestore.collection(tab);
        match spot
            .path()
            .filter(|_| self.is_result(tab) || collection.is_some_and(|it| it.is_group()))
        {
            Some(path) => short_name(path),
            None => short(spot.id()),
        }
    }
}
