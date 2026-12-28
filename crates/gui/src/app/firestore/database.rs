//! The tab of a database: its attributes (FS-001) and its root collections, which it shares with
//! the sidebar.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::{Reading, words};
use firecraft_ui_core::app::front::marking::is_added;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::workspace::model::TabId;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div, px};

use super::super::AppView;
use super::super::parts::{empty, facts, id_of, loading, titled, words as text};
use super::super::rows;
use super::tab::{middle_scrolled, read};
use crate::components::button::{Button, Height};
use crate::icons::{Draw as _, Icon};
use crate::text::Type;
use crate::theme::Theme;

impl AppView {
    pub(super) fn database_body(
        &self,
        tab: TabId,
        spot: &Spot,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = theme.colors;
        let state = &self.front.firestore;
        let bar = self.tab_bar(tab, spot, Vec::new(), theme, cx);
        let mut content = div()
            .w_full()
            .max_w(px(theme.widths.list))
            .flex()
            .flex_col()
            .gap(theme.space.xl);
        if let Some(report) = state.unsaved(spot) {
            let again = Reading::SaveTyped(spot.clone());
            content = content.child(self.refused_with(report, again, theme, cx));
        }
        let view = self.front.connections.known(&spot.connection);
        let none = view
            .filter(|view| !is_added(view, &spot.database))
            .and_then(|view| self.no_database(view, theme, cx));
        let is_there = none.is_none();
        if let Some(none) = none {
            content = content.child(none);
        } else if let Some(listed) = state.listed(spot) {
            let notes = [
                (
                    "not-refreshed",
                    listed.not_refreshed(),
                    Reading::List(spot.clone(), Some(tab)),
                ),
                (
                    "halted",
                    listed.halted(),
                    Reading::ListAgain(spot.clone(), Some(tab)),
                ),
            ];
            for (id, halted, again) in notes {
                content = content.children(halted.map(|halted| {
                    div()
                        .id(id)
                        .child(self.halted(halted, spot, again, theme, cx))
                }));
            }
            let list = &self.rows;
            let entries: Vec<AnyElement> = listed
                .entries()
                .iter()
                .map(|entry| {
                    let name = tr!("Collection {id}", id = entry.spot.id());
                    rows::row(
                        id_of("collection-row", entry.spot.id()),
                        &name,
                        list,
                        theme,
                        window,
                        cx,
                    )
                    .gap(theme.space.m)
                    .px(theme.space.m)
                    .min_h(theme.row)
                    .child(Icon::Folder.draw(theme.icon_s, c.text_muted))
                    .child(
                        text(entry.spot.id(), Type::Mono, c.text, theme)
                            .flex_1()
                            .truncate(),
                    )
                    .child(Icon::ChevronRight.draw(theme.icon_xs, c.text_muted))
                    .on_click(self.opens(&entry.spot, cx))
                    .map(|row| self.with_menu(row, &entry.spot, cx))
                    .w_full()
                    .into_any_element()
                })
                .collect();
            if listed.is_read() && entries.is_empty() && !listed.is_loading() {
                content = content.child(empty(
                    Icon::Inbox,
                    &tr!("No collections"),
                    &tr!(
                        "The database holds no documents yet. A collection is there as soon as a \
                         document is stored in it."
                    ),
                    None,
                    theme,
                ));
            } else if !entries.is_empty() {
                let card = super::super::parts::card(theme)
                    .p(theme.space.xs)
                    .children(entries);
                content = content.child(titled(&tr!("Collections"), card, theme));
            }
            if listed.is_loading() {
                content = content.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(theme.space.m)
                        .child(loading("listing", &tr!("Listing the collections"), theme))
                        .child(
                            // It has the ID of the one below, so that the focus goes from one to
                            // the other.
                            Button::new("more-collections", tr!("Stop"))
                                .stops()
                                .height(Height::Compact)
                                .on_click(self.on(read(Reading::StopListing(spot.clone())), cx)),
                        ),
                );
            } else if listed.offers_more() {
                content = content.child(
                    div().flex().child(
                        Button::new("more-collections", tr!("Load more"))
                            .begins()
                            .on_click(self.on(read(Reading::More(spot.clone(), Some(tab))), cx)),
                    ),
                );
            }
        } else {
            // Nothing asked for the listing yet.
            content = content.child(
                div().flex().child(
                    Button::new("more-collections", tr!("List the collections"))
                        .begins()
                        .icon(Icon::RefreshCw)
                        .on_click(self.on(read(Reading::List(spot.clone(), Some(tab))), cx)),
                ),
            );
        }
        let known = state
            .databases(&spot.connection)
            .and_then(|databases| databases.get(&spot.database));
        if let Some(database) = known {
            let mut said: Vec<_> = words::attributes(database)
                .into_iter()
                .map(|(name, value)| (name, value, Type::Small))
                .collect();
            if database.added_by_hand {
                said.push((tr!("In the list"), tr!("Added by hand"), Type::Small));
            }
            let stacked = self.class_in(tab) == LayoutClass::Compact;
            content = content.child(titled(
                &tr!("About the database"),
                facts(&said, stacked, theme),
                theme,
            ));
        }
        if let Some(view) = view.filter(|_| is_there) {
            content = content.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(theme.space.s)
                    .children(self.mark_buttons(view, &spot.database, cx)),
            );
        }
        let handle = self.pane(tab).map(|pane| pane.scroll.clone());
        vec![bar, middle_scrolled("database", content, handle, theme)]
    }
}
