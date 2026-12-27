//! Selecting items under different parents in the tree (UX-218): turned on for one tree, for as long
//! as it is shown by its tab, and off at first. [`AppView::meant`] says what such a selection
//! means, and every action offered on it that it is for each selected path.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::collection::DataView;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, Window};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::panes::{Surface, Way};
use crate::components::button::{Button, Height};
use crate::components::table::Table;
use crate::icons::Icon;
use crate::keys;

impl AppView {
    /// The button that turns it on and off for the tree of `tab`.
    pub(super) fn across_button(&self, tab: TabId, cx: &mut Context<Self>) -> AnyElement {
        let on = self.pane(tab).is_some_and(|pane| pane.across);
        let compact = self.class_in(tab) == LayoutClass::Compact;
        let tip = if keys::is_mac() {
            tr!("Command-click adds items of other parents")
        } else {
            tr!("Ctrl+click adds items of other parents")
        };
        Button::new("select-across", tr!("Select across parents"))
            .tip(tip)
            .when(!compact, |button| button.icon(Icon::ListTree))
            .height(Height::Compact)
            .pressed(on)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_across(tab, !on, window, cx);
            }))
            .into_any_element()
    }

    fn select_across(&mut self, tab: TabId, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.panes.get_mut(&tab) {
            pane.across = on;
            if !on {
                // What is folded away is not beside what stays selected.
                pane.forget_folded(Way::Tree);
            }
        }
        self.settle(window, cx);
        if !on && let Some(table) = self.tree_in(tab).cloned() {
            table.update(cx, Table::narrow_selection);
        }
    }

    fn tree_in(&self, tab: TabId) -> Option<&Entity<Table>> {
        match self.pane(tab)?.surface(Way::Tree)? {
            Surface::Grid(table) => Some(table),
            Surface::Cards(_) => None,
        }
    }

    pub(super) fn is_selected_in(&self, tab: TabId, way: Way, row: usize, cx: &App) -> bool {
        match self.pane(tab).and_then(|pane| pane.surface(way)) {
            Some(Surface::Grid(table)) => table.read(cx).is_selected(row),
            _ => false,
        }
    }

    /// What the menu of `row` of the tree offers for the selection while items under different
    /// parents can be in it.
    pub(super) fn gathering_offers(&self, tab: TabId, row: usize, cx: &App) -> Vec<Offer> {
        let table = self.tree_in(tab);
        let on = self.pane(tab).is_some_and(|pane| pane.across);
        let (Some(table), Some(pointed)) =
            (table.filter(|_| on), self.pointed(tab, Way::Tree, row))
        else {
            return Vec::new();
        };
        let selected = table.read(cx).is_selected(row);
        let label = if selected {
            tr!("Take out of the selection")
        } else {
            tr!("Add to selection")
        };
        let one = Deed::does(label, None, move |this: &mut Self, window, cx| {
            if let Some(row) = this.found_again(&pointed, window, cx)
                && let Some(table) = this.tree_in(tab).cloned()
            {
                table.update(cx, |table, cx| {
                    if selected {
                        table.take_out(row, cx);
                    } else {
                        table.add(row, cx);
                    }
                });
            }
            cx.notify();
        });
        let mut offers = vec![one.into()];
        let count = table.read(cx).selected().len();
        if selected && count > 1 {
            let label = tr!(
                one: "Copy the {count} selected item",
                other: "Copy each of the {count} selected items",
                count = count
            );
            let copy = Deed::does(
                label,
                Some(Icon::Copy),
                move |this: &mut Self, window, cx| {
                    this.copy_shown(tab, false, window, cx);
                },
            );
            offers.insert(0, copy.into());
        }
        if count > 0 {
            let clear = Deed::does(
                tr!("Clear the selection"),
                Some(Icon::X),
                move |this: &mut Self, _, cx| {
                    if let Some(table) = this.tree_in(tab).cloned() {
                        table.update(cx, Table::select_none);
                    }
                    cx.notify();
                },
            );
            offers.push(clear.into());
        }
        offers
    }

    /// How many items are selected under different parents.
    pub(super) fn gathered_words(&self, tab: TabId, cx: &App) -> Option<String> {
        let collection = self.front.firestore.collection(tab)?;
        self.pane(tab).filter(|pane| pane.across)?;
        let table = self
            .tree_in(tab)
            .filter(|_| collection.looks.view == DataView::Tree)?;
        let count = table.read(cx).selected().len();
        (count > 0).then(|| {
            tr!(
                one: "{count} item selected",
                other: "{count} items selected",
                count = count
            )
        })
    }
}
