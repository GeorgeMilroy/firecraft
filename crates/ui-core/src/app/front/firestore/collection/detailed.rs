//! The document whose details stand beside the panels (UX-002, FS-027). Each panel has a current one
//! of its own; the details are of that of the panel in use. Nothing is read for them: what the
//! panels did not load is said to be not loaded.

use std::sync::Arc;

use super::super::spot::Spot;
use super::panels::{Item, Panel, PanelItem, PanelOf, PanelView};
use super::{Collection, DataView, PanelsSeen};
use crate::data_views::find::matches;
use crate::data_views::rows::DataRow;

/// What the details beside the panels are of.
#[derive(Clone, Default)]
pub enum Detailed {
    /// Nothing is chosen in the panel in use, or its filter holds that back.
    #[default]
    Nothing,
    There {
        spot: Spot,
        row: Arc<DataRow>,
        /// Not all of its fields were asked for.
        partial: bool,
    },
    /// There is no document at this path, and when it is `gone` there was one.
    Missing { spot: Spot, gone: bool },
    /// It is not among what the panels have loaded.
    NotLoaded(Spot),
}

impl Detailed {
    /// The document, where there is one to show.
    #[must_use]
    pub const fn there(&self) -> Option<&Spot> {
        match self {
            Self::There { spot, .. } => Some(spot),
            _ => None,
        }
    }

    fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Nothing, Self::Nothing) => true,
            (
                Self::There { spot, row, partial },
                Self::There {
                    spot: was,
                    row: before,
                    partial: then,
                },
            ) => spot == was && Arc::ptr_eq(row, before) && partial == then,
            (
                Self::Missing { spot, gone },
                Self::Missing {
                    spot: was,
                    gone: then,
                },
            ) => spot == was && gone == then,
            (Self::NotLoaded(spot), Self::NotLoaded(was)) => spot == was,
            _ => false,
        }
    }
}

/// The current documents of the panels, and what the details show of them.
#[derive(Clone, Default)]
pub(super) struct Currents {
    /// By the level of the panel. A list has the document that is chosen in it.
    spots: Vec<Option<Spot>>,
    /// Counts the changes of these.
    changed: u64,
    detailed: Detailed,
    /// What that was looked up in.
    of: Option<(PanelsSeen, u64)>,
    /// Counts the changes of it.
    revision: u64,
}

impl Currents {
    fn at(&self, level: usize) -> Option<&Spot> {
        self.spots.get(level)?.as_ref()
    }

    pub(super) fn point(&mut self, level: usize, spot: Option<Spot>) {
        if self.at(level) == spot.as_ref() {
            return;
        }
        if self.spots.len() <= level {
            self.spots.resize(level.saturating_add(1), None);
        }
        if let Some(there) = self.spots.get_mut(level) {
            *there = spot;
        }
        self.changed = self.changed.wrapping_add(1);
    }

    /// Leaves nothing of the panels after the one at `level`.
    pub(super) fn end_at(&mut self, level: usize) {
        self.spots.truncate(level.saturating_add(1));
        self.changed = self.changed.wrapping_add(1);
    }

    pub(super) fn clear(&mut self) {
        self.spots.clear();
        self.changed = self.changed.wrapping_add(1);
    }
}

impl Collection {
    /// What the details beside the panels are of, as it was looked up last.
    #[must_use]
    pub const fn detailed(&self) -> &Detailed {
        &self.panels.currents.detailed
    }

    /// What the details beside the table are of while it is at the place `row` of its order. One
    /// that was deleted is not selected, and still said to be gone.
    #[must_use]
    pub fn detailed_in_table(&self, row: Option<usize>) -> Detailed {
        let row = row.and_then(|row| self.rows().get(self.order().row_at(row)?));
        let row = row.filter(|row| row.is_deleted());
        row.map_or(Detailed::Nothing, |row| {
            self.details_of(self.spot_of_row(row))
        })
    }

    /// Counts the changes of [`Self::detailed`].
    #[must_use]
    pub const fn detailed_revision(&self) -> u64 {
        self.panels.currents.revision
    }

    /// The document that is the current one of the panel at `level`.
    pub(super) fn current_in(&self, level: usize) -> Option<&Spot> {
        self.panels.currents.at(level)
    }

    /// The document at `spot` is the current one of the panel at `level`, or none is.
    pub fn point_in_panel(&mut self, level: usize, spot: Option<Spot>) {
        self.panels.currents.point(level, spot);
    }

    /// Looks up what the details beside the panels are of, when something changed since that was
    /// done last.
    pub fn look_up_detailed(&mut self) {
        if self.looks.view != DataView::Panels {
            return;
        }
        let of = Some((self.panels_seen(), self.panels.currents.changed));
        if self.panels.currents.of == of {
            return;
        }
        let now = self.details_in_use();
        let currents = &mut self.panels.currents;
        currents.of = of;
        if !currents.detailed.is_same(&now) {
            currents.detailed = now;
            currents.revision = currents.revision.wrapping_add(1);
        }
    }

    fn details_in_use(&self) -> Detailed {
        let last = self.places().len().saturating_sub(1);
        let level = self.focused_panel().min(last);
        let path = self.panel_path();
        let view = path.view(level);
        let current = self.current_in(level);
        let chosen = |at: usize| path.chosen(at);
        if let None | Some(Item::Collection(_)) = level.checked_sub(1).and_then(chosen) {
            // It lists documents.
            let spot = match (view, chosen(level)) {
                // What is marked in a list is what is chosen there.
                (PanelView::List, Some(Item::Document(_))) => {
                    self.place_at(level.saturating_add(1))
                }
                (PanelView::List, _) => None,
                _ => current.cloned(),
            };
            let spot = spot.filter(|spot| self.is_seen_in(level, spot));
            return spot.map_or(Detailed::Nothing, |spot| self.details_of(spot));
        }
        // It is of a document or of something in one, also when that is not there any more. Its tree
        // can go on to the documents of the collections in it.
        if let Some(spot) = current.filter(|_| view == PanelView::Tree) {
            return self.details_of(spot.clone());
        }
        let is_document = |at: &usize| matches!(chosen(*at), Some(Item::Document(_)));
        let above = (0..level).rev().find(is_document);
        let spot = above.and_then(|above| self.place_at(above.saturating_add(1)));
        spot.map_or(Detailed::Nothing, |spot| self.details_of(spot))
    }

    /// The place among the documents that the tab holds of the one at `spot`.
    fn at_top(&self, spot: &Spot) -> Option<usize> {
        let path = spot.path()?;
        let id = spot.id();
        self.rows().iter().position(|row| {
            // Most are told apart by this, without a path being written.
            (row.id == id || row.id == path) && self.spot_of_row(row) == *spot
        })
    }

    /// What is known here of the document at `spot`.
    fn details_of(&self, spot: Spot) -> Detailed {
        let (row, there, partial) = if let Some(at) = self.at_top(&spot) {
            let there = !self.missing().contains(&at);
            (self.rows().get(at), there, self.is_partial())
        } else {
            let row = self
                .path_here(&spot)
                .and_then(|path| self.below.found(path));
            (row, row.is_some_and(|row| !row.is_deleted()), false)
        };
        match row {
            Some(row) if there => Detailed::There {
                row: Arc::clone(row),
                spot,
                partial,
            },
            Some(row) => Detailed::Missing {
                gone: row.is_deleted(),
                spot,
            },
            None => Detailed::NotLoaded(spot),
        }
    }

    /// Whether the panel at `level`, which lists documents, still shows the one at `spot` or the one
    /// that this is below. What a filter holds back is not the current row of a panel, and a table
    /// has no row for what is deeper.
    fn is_seen_in(&self, level: usize, spot: &Spot) -> bool {
        let filter = self.panels.filter(level);
        let is_named = |id: &str| filter.is_empty() || matches(id, filter, false);
        if level == 0 && self.is_group() {
            let Some(at) = self.at_top(spot) else {
                return true;
            };
            return self.order().place_of(at).is_some()
                && self.rows().get(at).is_some_and(|row| is_named(&row.id));
        }
        let (Some(place), Some(path)) = (self.panel_place(level), spot.path()) else {
            return false;
        };
        let above = place.path().unwrap_or_default();
        let below = path.strip_prefix(above).and_then(|it| it.strip_prefix('/'));
        let Some(below) = below else {
            return false;
        };
        let (id, is_deeper) = below
            .split_once('/')
            .map_or((below, false), |(id, _)| (id, true));
        if is_deeper && self.panel_path().view(level) == PanelView::Table {
            return false;
        }
        let at = (level == 0)
            .then(|| self.at_top(&place.below(id)))
            .flatten();
        is_named(id) && at.is_none_or(|at| self.order().place_of(at).is_some())
    }

    /// Goes to a panel that shows the document at `spot`, with the details of it: the panel in use
    /// where that does. Nothing is read, and nothing else is chosen. With the panel, where its table
    /// has the row; none when no panel shows the document.
    pub fn show_in_panels(&mut self, spot: &Spot) -> Option<(usize, Option<usize>)> {
        if self.looks.view != DataView::Panels {
            return None;
        }
        self.look_up_detailed();
        let shown = self.shown_panels();
        let in_use = shown.focused;
        if self.detailed().there() == Some(spot) {
            return Some((in_use, None));
        }
        let mut levels: Vec<usize> = (0..shown.panels.len()).collect();
        // One that is of the document itself leaves what is selected in the others as it is.
        levels.sort_by_key(|level| {
            let panel = shown.panels.get(*level);
            let lists = panel.is_some_and(|it| matches!(it.of, PanelOf::Documents(_)));
            (*level != in_use, lists)
        });
        for level in levels {
            let panel = shown.panels.get(level)?;
            match &panel.of {
                PanelOf::Document {
                    spot: of,
                    there: true,
                    ..
                }
                | PanelOf::Value { spot: of, .. }
                    if of == spot =>
                {
                    self.focus_panel(level);
                    self.look_up_detailed();
                    return Some((level, None));
                }
                PanelOf::Documents(place) if panel.view != PanelView::List => {
                    let place = place.clone();
                    let Some(id) = self.listed_as(panel, &place, spot) else {
                        continue;
                    };
                    self.focus_panel(level);
                    self.point_in_panel(level, Some(spot.clone()));
                    self.look_up_detailed();
                    let is_table = panel.view == PanelView::Table;
                    let row = is_table.then(|| self.select_one(&place, &id)).flatten();
                    return Some((level, row));
                }
                _ => {}
            }
        }
        None
    }

    /// Selects the document `id` alone in the table of `place`. Where that has it.
    fn select_one(&mut self, place: &Spot, id: &str) -> Option<usize> {
        let table = self.table_of(place)?;
        let at = table.rows().iter().position(|row| row.id == id)?;
        let row = table.order().place_of(at)?;
        self.select_in(place, Arc::new([at].into()), Some(at), false);
        Some(row)
    }

    /// The ID by which `panel`, of the documents of `place`, lists the document at `spot`.
    fn listed_as(&self, panel: &Panel, place: &Spot, spot: &Spot) -> Option<String> {
        let is_it = |row: &DataRow| {
            if *place == self.spot {
                self.spot_of_row(row) == *spot
            } else {
                place.below(&row.id) == *spot
            }
        };
        panel.items.iter().find_map(|item| match item {
            PanelItem::Document { row, there: true } if is_it(row) => Some(row.id.clone()),
            _ => None,
        })
    }
}
