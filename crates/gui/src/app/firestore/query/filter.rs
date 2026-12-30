//! The local filter over the documents that are loaded (FS-053): it stands beside them, sends
//! nothing, and says what it searches. A query is written above it and run.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::query::check::At;
use firecraft_ui_core::app::front::firestore::query::local::LocalFilter;
use firecraft_ui_core::app::workspace::model::TabId;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Focusable as _, Role, Window, div, px, relative};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::super::parts::say;
use super::super::tab::{read, strip};
use super::Drawn;
use super::inputs::{Over, Text, Which};
use crate::components::button::{Button, Height, Kind};
use crate::components::scroll::ScrollArea;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

impl AppView {
    /// The button that unfolds the filter.
    pub(in crate::app::firestore) fn filter_button(
        tab: TabId,
        filter: &LocalFilter,
        of: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = filter.open;
        // Beside other lists it says what it is of.
        let button = match of {
            Some(of) => {
                Button::new("filter", tr!("Filter loaded rows of {name}", name = of)).fits()
            }
            None => Button::new("filter", tr!("Filter loaded rows")).shown(tr!("Filter loaded")),
        };
        button
            .tip(tr!("Shows some of the loaded rows only. Nothing is sent."))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .expanded(open)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.unfold_filter(tab, !open, window, cx);
            }))
            .into_any_element()
    }

    /// The same in the menu of the tab, where the line under the rows has no room for the button.
    pub(in crate::app::firestore) fn unfold_filter_offer(
        tab: TabId,
        filter: &LocalFilter,
        of: Option<&str>,
    ) -> Offer {
        let open = filter.open;
        let label = match (open, of) {
            (false, None) => tr!("Filter loaded rows"),
            (true, None) => tr!("Fold the filter"),
            (false, Some(name)) => tr!("Filter loaded rows of {name}", name = name),
            (true, Some(name)) => tr!("Fold the filter of {name}", name = name),
        };
        Deed::does(label, Some(Icon::Search), move |this, window, cx| {
            this.unfold_filter(tab, !open, window, cx);
        })
        .into()
    }

    fn unfold_filter(
        &mut self,
        tab: TabId,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_filter(tab, |filter| filter.open = open, window, cx);
        if open
            && let Some((Some(inputs), _)) = self.filter_inputs(tab)
            && let Some(search) = inputs.text(Text::Search)
        {
            let focus = search.focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    pub(in crate::app::firestore) fn clear_filter(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_filter(tab, |filter| filter.clear(), window, cx);
        // What had the focus may be gone.
        if let Some(bar) = self.filter_inputs(tab).map(|(_, bar)| bar.clone()) {
            window.focus(&bar, cx);
        }
    }

    pub(in crate::app::firestore) fn clear_filter_button(
        tab: TabId,
        filter: &LocalFilter,
        cx: &mut Context<Self>,
    ) -> Button {
        let clear = Button::new("clear-filter", tr!("Clear the filter"))
            .shown(tr!("Clear"))
            .kind(Kind::Quiet)
            .height(Height::Compact);
        if filter.is_empty() {
            clear.disabled(tr!("Nothing is filtered."))
        } else {
            clear.on_click(cx.listener(move |this, _, window, cx| {
                this.clear_filter(tab, window, cx);
            }))
        }
    }

    /// The filter over the rows, or while it is folded that they are filtered.
    pub(in crate::app::firestore) fn filter_panel(
        &self,
        tab: TabId,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = theme.colors;
        let over = self.over(tab)?;
        let filter = over.filter();
        let count = over.filtered();
        let clear = Self::clear_filter_button(tab, filter, cx);
        if !filter.open {
            let mut said = tr!("Loaded rows only: {shown}", shown = count?);
            if let Some(unread) = over.unread_beside() {
                said = format!("{said} · {unread}");
            }
            return Some(
                strip("filter-line", theme)
                    .border_b(theme.hairline)
                    .child(say(&said, Type::Caption, c.text, theme).flex_1().min_w_0())
                    .child(
                        Button::new("edit-filter", tr!("Edit the filter"))
                            .shown(tr!("Edit"))
                            .kind(Kind::Quiet)
                            .height(Height::Compact)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.unfold_filter(tab, true, window, cx);
                            })),
                    )
                    .child(clear)
                    .into_any_element(),
            );
        }
        let edition = self.front.firestore.edition_in(tab);
        let (inputs, bar) = self.filter_inputs(tab)?;
        let inputs = inputs?;
        let checked = filter.conditions().checked(edition);
        let drawn = Drawn {
            tab,
            which: Which::Filter(tab),
            form: filter.conditions().form(),
            checked: &checked,
            inputs,
            theme,
        };
        // A result is of a query that ran, and has none to add conditions to.
        let collection = match over {
            Over::Collection(collection) => Some(collection),
            Over::Several(..) => None,
        };
        let on_server = collection.map(|collection| {
            let on_server = Button::new("run-filter", tr!("Run on server"))
                .tip(tr!("Adds the conditions to the query and runs it"))
                .height(Height::Compact);
            match collection.with_filter(edition) {
                Ok(_) => on_server.on_click(self.on(read(Reading::RunFilter(tab)), cx)),
                Err(reason) => on_server.disabled(reason),
            }
        });
        let count = count.unwrap_or_else(|| tr!("All loaded rows"));
        // Under a query that is unfolded too, some rows stay in view.
        let share = if collection.is_none_or(|collection| collection.builder.open) {
            theme.widths.query.refusal
        } else {
            theme.widths.query.share
        };
        // In a low and narrow window all of it scrolls, and a condition takes the room of the rows.
        let tight = self.is_tight(tab);
        let grows = tight && !drawn.form.conditions().is_empty();
        let around = self.pane(tab).map(|pane| &pane.filtering);
        let about = if filter.is_unfinished() {
            tr!("Loaded rows only. The conditions apply once each of them is complete.")
        } else {
            tr!("Loaded rows only. Nothing is sent, and the server's result may differ.")
        };
        // Neither the conditions nor the search can say anything of them.
        let unread = over.unread_beside();
        let unread = unread.map(|words| say(&words, Type::Caption, c.warning, theme));
        let missed = over.filter_misses();
        let missed = (!missed.is_empty()).then(|| {
            let words = tr!(
                "The query did not ask for {fields}: no loaded row meets a condition on it.",
                fields = missed.join(", ")
            );
            say(&words, Type::Caption, c.warning, theme)
        });
        let search = inputs.text(Text::Search).map(|field| {
            div()
                .flex_1()
                .min_w(px(theme.widths.query.path[0]))
                .max_w(px(theme.widths.query.value))
                .child(field)
        });
        let bar = strip("filter-bar", theme)
            .track_focus(bar)
            .children(search)
            .child(say(&count, Type::Caption, c.text, theme))
            .child(div().flex_1())
            .child(clear)
            .children(on_server);
        let about = say(&about, Type::Caption, c.text_secondary, theme);
        let notes = div()
            .flex_none()
            .px(theme.space.m)
            .pb(theme.space.xs)
            .child(about)
            .children(unread)
            .children(missed);
        let conditions = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .px(theme.space.m)
            .py(theme.space.xs)
            .child(self.conditions_of(&drawn, drawn.form.root(), true, cx))
            .children(drawn.said(At::Whole, |_| false));
        let head = [bar.into_any_element(), notes.into_any_element()];
        let (head, body) = if tight {
            (None, div().w_full().children(head).child(conditions))
        } else {
            (Some(head), conditions)
        };
        Some(
            div()
                .id("local-filter")
                .when_some(around, |el, around| el.track_focus(around))
                .semantics(
                    Role::Form,
                    tr!("Filter of the loaded rows"),
                    States::default(),
                )
                .w_full()
                .map(|el| {
                    if grows {
                        el.min_h_0()
                    } else {
                        el.flex_none().max_h(relative(share))
                    }
                })
                .flex()
                .flex_col()
                .bg(c.surface)
                .border_b(theme.hairline)
                .border_color(c.border)
                .children(head.into_iter().flatten())
                .child(
                    ScrollArea::new(
                        "filter-parts",
                        [tr!("Filter").into(), tr!("Filter, across").into()],
                        body,
                    )
                    .beside_bar(theme.space.m)
                    .down_only(),
                )
                .into_any_element(),
        )
    }
}
