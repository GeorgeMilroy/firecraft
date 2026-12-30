//! Selecting items under different parents in a tree (UX-218), that of the tab or of a panel: turned
//! on for one tree, for as long as it is shown there, and off at first. [`AppView::meant`] says what
//! such a selection means, and every action offered on it that it is for each selected path. In a
//! panel it names what the panel is of, and none is done once another panel is in use.

use std::collections::BTreeSet;

use firecraft_i18n::tr;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, Window};

use super::super::AppView;
use super::super::offers::{Deed, Offer};
use super::panes::{Pointed, Way};
use crate::components::button::{Button, Height};
use crate::components::table::Table;
use crate::icons::Icon;
use crate::keys;

impl AppView {
    /// The button that turns it on and off for the tree of `tab`.
    pub(super) fn across_button(&self, tab: TabId, cx: &mut Context<Self>) -> AnyElement {
        let compact = self.class_in(tab) == LayoutClass::Compact;
        let tip = if keys::is_mac() {
            tr!("Command-click adds items of other parents")
        } else {
            tr!("Ctrl+click adds items of other parents")
        };
        let button = Button::new("select-across", tr!("Select across parents"))
            .tip(tip)
            .when(!compact, |button| button.icon(Icon::ListTree));
        self.turns_across(button, tab, Way::Tree, cx)
            .into_any_element()
    }

    /// The same for the panel `way`, whose head has room for an icon; none where it is no tree.
    pub(super) fn across_in_panel(
        &self,
        tab: TabId,
        way: Way,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        self.nodes_in(tab, way)?;
        let name = self.panel_name(tab, way)?;
        let name = tr!("Select across parents in {name}", name = name);
        let tip = if keys::is_mac() {
            tr!("Select across parents: Command-click adds items of other parents")
        } else {
            tr!("Select across parents: Ctrl+click adds items of other parents")
        };
        // Its view is a tree, and the button of that beside it has the sign of one.
        let button = Button::icon_only("select-across-in-panel", Icon::CircleCheck, name).tip(tip);
        Some(self.turns_across(button, tab, way, cx))
    }

    fn turns_across(&self, button: Button, tab: TabId, way: Way, cx: &mut Context<Self>) -> Button {
        let on = self.gathers(tab, way);
        button
            .height(Height::Compact)
            .pressed(on)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_across(tab, way, !on, window, cx);
            }))
    }

    /// The same in the menu of the tab, where the bar has no room for the button.
    pub(super) fn across_offer(&self, tab: TabId) -> Offer {
        let on = self.gathers(tab, Way::Tree);
        let label = if on {
            tr!("Select under one parent")
        } else {
            tr!("Select across parents")
        };
        Deed::does(label, Some(Icon::ListTree), move |this, window, cx| {
            this.select_across(tab, Way::Tree, !on, window, cx);
        })
        .into()
    }

    /// Whether items under different parents are selected together in the tree `way`.
    pub(super) fn gathers(&self, tab: TabId, way: Way) -> bool {
        self.pane(tab).is_some_and(|pane| match way {
            Way::Tree => pane.across,
            Way::Panel(level) => pane.panels.gathers(level),
            _ => false,
        })
    }

    fn select_across(
        &mut self,
        tab: TabId,
        way: Way,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Way::Panel(level) = way {
            self.use_panel(tab, level, window, cx);
        }
        if let Some(pane) = self.panes.get_mut(&tab) {
            match way {
                Way::Panel(level) => pane.panels.gather(level, on),
                _ => pane.across = on,
            }
            if !on {
                // What is folded away is not beside what stays selected.
                pane.forget_folded(way);
            }
        }
        self.settle(window, cx);
        if !on && let Some(table) = self.tree_in(tab, way).cloned() {
            table.update(cx, Table::narrow_selection);
        }
    }

    fn tree_in(&self, tab: TabId, way: Way) -> Option<&Entity<Table>> {
        self.nodes_in(tab, way)?;
        self.table_of(tab, way)
    }

    /// The tree that `pointed` was opened over, while that is still the one in use; else that is
    /// said, and nothing is done with what another one shows.
    fn tree_again(
        &self,
        pointed: &Pointed,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Table>> {
        let (tab, way) = (pointed.tab, pointed.way);
        let same = self.current_way(tab) == Some(way) && self.panel_of(tab, way) == pointed.of;
        let table = self.tree_in(tab, way).filter(|_| same).cloned();
        if table.is_none() {
            self.say_not_shown(window, cx);
        }
        table
    }

    /// What the menu of `row` of the tree `way` offers for the selection while items under different
    /// parents can be in it.
    pub(super) fn gathering_offers(
        &self,
        tab: TabId,
        way: Way,
        row: usize,
        cx: &App,
    ) -> Vec<Offer> {
        let table = self.tree_in(tab, way).filter(|_| self.gathers(tab, way));
        let (Some(table), Some(pointed)) = (table, self.pointed(tab, way, row)) else {
            return Vec::new();
        };
        let rows = table.read(cx).selected().clone();
        let selected = rows.contains(&row);
        let label = if selected {
            tr!("Take out of the selection")
        } else {
            tr!("Add to selection")
        };
        let at = pointed.clone();
        let one = Deed::does(label, None, move |this: &mut Self, window, cx| {
            if let Some(row) = this.found_again(&at, window, cx)
                && let Some(table) = this.tree_in(tab, way).cloned()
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
        let count = rows.len();
        if selected && count > 1 {
            let label = match self.gathered_in(tab, way) {
                Some(place) => tr!(
                    one: "Copy the {count} selected item in {place}",
                    other: "Copy each of the {count} selected items in {place}",
                    count = count,
                    place = place
                ),
                None => tr!(
                    one: "Copy the {count} selected item",
                    other: "Copy each of the {count} selected items",
                    count = count
                ),
            };
            let at = pointed.clone();
            let copy = Deed::does(
                label,
                Some(Icon::Copy),
                move |this: &mut Self, window, cx| {
                    let Some(table) = this.tree_again(&at, window, cx) else {
                        return;
                    };
                    // Those that the entry counted, and not what was selected since.
                    let there = this.places_now(&at, &rows).map(BTreeSet::from_iter);
                    if there.as_ref() == Some(&**table.read(cx).selected()) {
                        this.copy_shown(tab, false, window, cx);
                    } else {
                        let said =
                            tr!("Not all of these rows are shown any more, so nothing was copied.");
                        this.say_briefly(said, window, cx);
                    }
                },
            );
            let refused = self.why_not_copied(tab, way, cx);
            offers.insert(0, copy.unless(refused).into());
        }
        if count > 0 {
            let clear = Deed::does(
                tr!("Clear the selection"),
                Some(Icon::X),
                move |this: &mut Self, window, cx| {
                    if let Some(table) = this.tree_again(&pointed, window, cx) {
                        table.update(cx, Table::select_none);
                    }
                    cx.notify();
                },
            );
            offers.push(clear.into());
        }
        offers
    }

    /// What the panel `way` is of, by its path, as the actions on its selection name it: others have
    /// a selection too. None in the tree of the tab, which has the only one.
    pub(super) fn gathered_in(&self, tab: TabId, way: Way) -> Option<String> {
        let place = self.place_in_panel(tab, way)?;
        self.chosen_in(tab, Some(&place))
    }

    /// How many items are selected in the tree `way` while those of different parents can be.
    pub(super) fn gathered_words(&self, tab: TabId, way: Way, cx: &App) -> Option<String> {
        let table = self.tree_in(tab, way).filter(|_| self.gathers(tab, way))?;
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
