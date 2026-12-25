//! Counts, sums and averages of a query (FS-047): written as a part of the builder, calculated
//! when the user asks, and shown over the documents.

use firecraft_i18n::tr;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::query::check::At;
use firecraft_ui_core::app::front::firestore::query::form::{AggregationForm, Function};
use firecraft_ui_core::app::front::firestore::query::totals::Calculated;
use firecraft_ui_core::app::workspace::model::TabId;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Role, div, px};

use super::super::super::AppView;
use super::super::super::parts::{loading, polite, say, words};
use super::super::tab::{read, strip};
use super::Drawn;
use crate::components::button::{Button, Height, Kind};
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The most that one request calculates (KC-460).
const MOST: usize = 5;

impl AppView {
    pub(super) fn totals_row(
        &self,
        drawn: &Drawn<'_>,
        collection: &Collection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, tab) = (drawn.theme, drawn.tab);
        let all = &drawn.form.aggregations;
        let rows = all.iter().enumerate();
        let rows: Vec<AnyElement> = rows
            .map(|(at, aggregation)| Self::total_row(drawn, aggregation, at, cx))
            .collect();
        let add = Button::new("add-total", tr!("Add total"))
            .tip(tr!(
                "A count, a sum or an average that the server calculates"
            ))
            .icon(Icon::Plus)
            .kind(Kind::Quiet)
            .height(Height::Compact);
        let add = if all.len() >= MOST {
            add.disabled(tr!("At most five are calculated at once."))
        } else {
            add.on_click(cx.listener(move |this, _, window, cx| {
                this.change_parts(tab, |form| Some(form.add_aggregation()), window, cx);
            }))
        };
        let calculate = (!all.is_empty()).then(|| {
            let button = Button::new("calculate", tr!("Calculate")).height(Height::Compact);
            match drawn.checked.refusal() {
                Some(problem) => button.disabled(problem.message.clone()),
                None if collection.totals().is_running() => {
                    button.disabled(tr!("The totals are being calculated."))
                }
                None => button.on_click(self.on(read(Reading::Calculate(tab)), cx)),
            }
        });
        let content = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xs)
            .children(rows)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .child(add)
                    .children(calculate),
            );
        self.row(&tr!("Totals"), content, theme)
    }

    fn total_row(
        drawn: &Drawn<'_>,
        aggregation: &AggregationForm,
        at: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (theme, tab, id) = (drawn.theme, drawn.tab, aggregation.field.id);
        let sizes = theme.widths.query;
        let number = at.saturating_add(1).to_string();
        let function = drawn.inputs.functions.get(&id);
        let field = drawn.inputs.paths.get(&id);
        let counts = aggregation.function == Function::Count;
        let field = field.filter(|_| !counts);
        let up_to = aggregation.up_to.filter(|_| counts);
        div()
            .id(("total", id))
            .semantics(
                Role::Group,
                tr!("Total {number}", number = number),
                States::default(),
            )
            .w_full()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(theme.space.xs)
            .child(
                div()
                    .flex_none()
                    .w(px(sizes.kind))
                    .children(function.map(|it| it.function.clone())),
            )
            .children(field.map(|path| {
                div()
                    .flex_1()
                    .min_w(px(sizes.path[0]))
                    .max_w(px(sizes.path[1]))
                    .child(path.field.clone())
            }))
            .child(
                Button::icon_only(("remove", id), Icon::X, tr!("Remove the total"))
                    .height(Height::Compact)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.change_parts(tab, |form| form.remove_field(id), window, cx);
                    })),
            )
            .children(up_to.map(|most| {
                let words = tr!(
                    "up to {most}",
                    most = firecraft_ui_core::dates::number(most)
                );
                div()
                    .h(theme.control_compact)
                    .flex()
                    .items_center()
                    .child(say(
                        &words,
                        Type::Caption,
                        theme.colors.text_secondary,
                        theme,
                    ))
            }))
            .children(drawn.said(At::Field(id), |_| false))
            .into_any_element()
    }

    /// What was calculated, is being calculated or was refused, over the documents.
    pub(in crate::app::firestore) fn totals(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let totals = collection.totals();
        let line = || {
            strip("totals", theme)
                .semantics(Role::Group, tr!("Totals"), States::default())
                .border_b(theme.hairline)
        };
        if totals.is_running() {
            let stop = Button::new("stop-totals", tr!("Stop calculating"))
                .shown(tr!("Stop"))
                .height(Height::Compact)
                .on_click(self.on(read(Reading::StopCalculating(tab)), cx));
            return Some(
                line()
                    .child(loading(
                        "calculating",
                        &tr!("Calculating the totals"),
                        theme,
                    ))
                    .child(stop)
                    .into_any_element(),
            );
        }
        let hide = Button::icon_only("hide-totals", Icon::X, tr!("Hide the totals"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(self.on(read(Reading::HideTotals(tab)), cx));
        if let Some(halted) = totals.halted() {
            let again = Reading::CalculateAgain(tab);
            let spot = collection.spot();
            let hide = Some(hide.into_any_element());
            return Some(self.halted_over(("totals", hide), halted, spot, again, theme, cx));
        }
        let shown = totals.shown()?;
        let mut more = Vec::new();
        if !collection.totals_are_of_the_rows() {
            more.push(tr!("Not of the query whose documents are shown"));
        } else if collection.unread() > 0 {
            more.push(with_unread());
        }
        Some(
            line()
                .flex_nowrap()
                .items_start()
                .child(self.calculated(shown, more, polite(), theme))
                .child(hide)
                .into_any_element(),
        )
    }

    /// What was calculated, and of what: `more` says how that stands to the rows, and `states`
    /// whether it is announced here (UX-127).
    pub(in crate::app::firestore) fn calculated(
        &self,
        shown: &Calculated,
        more: Vec<String>,
        states: States,
        theme: &Theme,
    ) -> AnyElement {
        let c = theme.colors;
        let all = shown.results.iter();
        let all: Vec<String> = all.map(|(name, value)| format!("{name} {value}")).collect();
        let results = shown.results.iter().enumerate().map(|(at, (name, value))| {
            div()
                .id(("result", at))
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.space.xs)
                .child(words(name, Type::Caption, c.text_secondary, theme))
                .child(words(value, Type::Mono, c.text, theme))
        });
        let of = match &shown.of {
            Some(query) => tr!("Of the query: {summary}", summary = query),
            None => tr!("Of the whole collection"),
        };
        let mut notes = vec![of];
        notes.extend(more);
        if !shown.covers.is_empty() {
            let fields = shown.covers.join(", ");
            notes.push(tr!("Only documents that hold {fields}", fields = fields));
        }
        if let Some(time) = &shown.read_time {
            notes.push(tr!("As of {time}", time = self.read_at(time)));
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.space.xxs)
            .child(
                div()
                    .id("results")
                    .semantics(Role::Status, all.join(", "), states)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.m)
                    .children(results),
            )
            .child(say(
                &notes.join(" · "),
                Type::Caption,
                c.text_secondary,
                theme,
            ))
            .into_any_element()
    }
}

/// That totals hold documents that the rows do not: the server knows them (SEC-061).
pub(in crate::app::firestore) fn with_unread() -> String {
    tr!("With the documents that cannot be read here")
}
