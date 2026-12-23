//! The Activity view (JOB-121): the log of the changes made to remote data, with what narrows it
//! down, and an entry in full beside it, or in its place where there is no room for both.
//!
//! What is listed and what is open is `firecraft_ui_core::app::front::activity`'s.

mod detail;

use std::collections::BTreeSet;
use std::rc::Rc;

use firecraft_engine::StoreState;
use firecraft_engine::commands::activity::{EntryView, ExportParams};
use firecraft_engine::commands::data::DataFamily;
use firecraft_i18n::tr;
use firecraft_ui_core::app::data::clear_action;
use firecraft_ui_core::app::exporting_log::left_out;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::activity::{
    ActivityDeed, Filters, OUTCOMES, Period, SERVICES, documents, environment, outcome_name,
    outcome_status, place, service_name, time_of, title, undo_name,
};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::preferences::Preferences;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates::date_time;
use firecraft_ui_core::status::Status;
use firecraft_ui_core::tokens::data::ACTIVITY_SEARCH;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, Focusable as _, KeyDownEvent, SharedString,
    Subscription, Window, div, px,
};

use super::AppView;
use super::firestore::tab::{middle, strip};
use super::home::guarded;
use super::parts::{banner, empty, failure, heading, loading, say};
use crate::components::button::{Button, Height, Kind};
use crate::components::field::{self, TextField};
use crate::components::select::{Choice, Chosen, Select};
use crate::components::table::{Cell, Column, Event, Manner, Rows, Table};
use crate::components::toggle::Toggle;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// What the table was filled with: it is filled again when any of it is another.
type Drawn = (u64, Preferences, LayoutClass);

/// What the view keeps itself while it is shown.
pub(super) struct Pane {
    search: Entity<TextField>,
    /// Those of the connection, the service, the outcome and the time.
    selects: [Entity<Select>; 4],
    /// The connections that can be chosen, by ID and name, in their order after "all".
    connections: Vec<(String, String)>,
    /// The filters that the controls show.
    shown: Filters,
    table: Entity<Table>,
    drawn: Option<Drawn>,
    /// The number of each row's entry.
    entries: Vec<u64>,
    /// What was compared for the entry that is open.
    detail: Option<detail::Documents>,
    /// Leaves the open entry; it has the focus when an entry takes the place of the list.
    back: FocusHandle,
    _events: Vec<Subscription>,
}

struct Listing {
    entries: Vec<EntryView>,
    times: Vec<SharedString>,
}

impl Rows for Listing {
    fn count(&self) -> usize {
        self.entries.len()
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        let Some((entry, time)) = self.entries.get(row).zip(self.times.get(row)) else {
            return Cell::default();
        };
        match column {
            "time" => Cell::new(time.clone()),
            "change" => Cell::new(title(entry)).manner(Manner::Strong),
            "documents" => Cell::new(documents(entry)),
            "connection" => {
                let environment = environment(entry);
                let place = place(entry);
                let said = tr!(
                    "{connection}, {environment}",
                    connection = place.as_str(),
                    environment = environment.name()
                );
                Cell::new(place).icon(environment.icon()).spoken(said)
            }
            "outcome" => {
                Cell::new(outcome_name(entry.outcome)).icon(outcome_status(entry.outcome).icon())
            }
            _ => Cell::new(undo_name(entry)).manner(Manner::Quiet),
        }
    }
}

fn columns(class: LayoutClass, theme: &Theme) -> Vec<Column> {
    let widths = theme.widths;
    let [_, short, state] = widths.project;
    let time = Column::new("time", tr!("Time"), widths.project[0]);
    let change = Column::new("change", tr!("Change"), widths.project[0]);
    let outcome = Column::new("outcome", tr!("Outcome"), state);
    let documents = Column::new("documents", tr!("Documents"), widths.filter);
    let connection = Column::new("connection", tr!("Connection"), widths.project[0]);
    let undo = Column::new("undo", tr!("Undo"), short);
    if class == LayoutClass::Compact {
        // What there is no room for is across.
        vec![change, outcome, time, documents, connection, undo]
    } else {
        vec![change, time, documents, connection, outcome, undo.fills()]
    }
}

/// Whether an entry is shown beside the list in `class`.
const fn is_beside(class: LayoutClass) -> bool {
    matches!(class, LayoutClass::Expanded | LayoutClass::Wide)
}

fn deed(deed: ActivityDeed) -> Action {
    Action::Activity(deed)
}

impl AppView {
    /// Opens and closes what the view keeps, and brings it in line with what was read.
    pub(super) fn sync_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.front.destination != Destination::Activity {
            self.activity = None;
            return;
        }
        let mut pane = match self.activity.take() {
            Some(pane) => pane,
            None => self.activity_pane(window, cx),
        };
        self.sync_filters(&mut pane, window, cx);
        self.sync_entries(&mut pane, cx);
        self.sync_detail(&mut pane, cx);
        self.activity = Some(pane);
    }

    fn activity_pane(&self, window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let mut events = Vec::new();
        let filters = self.front.activity.filters().clone();
        let search = cx.new(|cx| {
            TextField::new(tr!("Search by document path"), window, cx)
                .label_hidden()
                .compact()
                .placeholder(tr!("Part of a document's path"))
                .search()
                .limit(ACTIVITY_SEARCH)
                .text(filters.search.clone())
        });
        events.push(
            cx.subscribe_in(&search, window, |this, search, event, window, cx| {
                if *event == field::Event::Changed {
                    let text = search.read(cx).value().to_owned();
                    this.filter_activity(|filters| filters.search = text, window, cx);
                }
            }),
        );
        let names = [
            tr!("Connection"),
            tr!("Service"),
            tr!("Outcome"),
            tr!("Time"),
        ];
        let selects = names.map(|name| {
            cx.new(|cx| {
                Select::new(name, Vec::new(), None, cx)
                    .label_hidden()
                    .compact()
            })
        });
        for (which, select) in selects.iter().enumerate() {
            events.push(cx.subscribe_in(
                select,
                window,
                move |this, _, chosen: &Chosen, window, cx| {
                    this.choose_filter(which, chosen.0, window, cx);
                },
            ));
        }
        let theme = Theme::of(cx);
        let nothing = Rc::new(Listing {
            entries: Vec::new(),
            times: Vec::new(),
        });
        let table = cx.new(|cx| {
            Table::new(
                tr!("Activity"),
                [tr!("Activity, down").into(), tr!("Activity, across").into()],
                columns(self.class, &theme),
                nothing,
                cx,
            )
        });
        events.push(cx.subscribe_in(&table, window, Self::on_entries));
        let mut pane = Pane {
            search,
            selects,
            connections: Vec::new(),
            shown: filters,
            table,
            drawn: None,
            entries: Vec::new(),
            detail: None,
            back: cx.focus_handle().tab_stop(true),
            _events: events,
        };
        self.fill_filters(&mut pane, window, cx);
        pane
    }

    fn filter_activity(
        &mut self,
        change: impl FnOnce(&mut Filters),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut filters = self.front.activity.filters().clone();
        change(&mut filters);
        self.perform(deed(ActivityDeed::Filter(filters)), window, cx);
    }

    /// The choice `at` of the select `which`; the first is that of everything.
    fn choose_filter(
        &mut self,
        which: usize,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = at.checked_sub(1);
        let connection = at.and_then(|at| {
            let pane = self.activity.as_ref()?;
            Some(pane.connections.get(at)?.0.clone())
        });
        self.filter_activity(
            |filters| match which {
                0 => filters.connection = connection,
                1 => filters.service = at.and_then(|at| SERVICES.get(at).copied()),
                2 => filters.outcome = at.and_then(|at| OUTCOMES.get(at).copied()),
                _ => {
                    let period = at.and_then(|at| Period::ALL.get(at.saturating_add(1)));
                    filters.period = period.copied().unwrap_or_default();
                }
            },
            window,
            cx,
        );
    }

    /// The connections that entries can be of: those that are saved, then those that are gone.
    fn activity_connections(&self) -> Vec<(String, String)> {
        let saved = self.front.connections.listed().iter();
        let saved = saved.map(|view| (view.id.clone(), view.name.clone()));
        let gone = self.front.activity.gone();
        let gone = gone.map(|(id, name)| {
            let name = tr!("{connection} (removed)", connection = inert(name).0);
            (id.to_owned(), name)
        });
        saved.chain(gone).collect()
    }

    fn sync_filters(&self, pane: &mut Pane, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.front.activity.filters();
        if pane.connections != self.activity_connections() || pane.shown != *filters {
            self.fill_filters(pane, window, cx);
        }
    }

    fn fill_filters(&self, pane: &mut Pane, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.front.activity.filters().clone();
        let connections = self.activity_connections();
        let after = |at: Option<usize>| Some(at.map_or(0, |at| at.saturating_add(1)));
        let named = |all: String, names: Vec<String>| -> Vec<Choice> {
            std::iter::once(all).chain(names).map(Choice::new).collect()
        };
        let connection = filters.connection.as_ref();
        let options = [
            (
                named(
                    tr!("All connections"),
                    connections.iter().map(|(_, name)| name.clone()).collect(),
                ),
                after(connection.and_then(|id| connections.iter().position(|(it, _)| it == id))),
            ),
            (
                named(
                    tr!("All services"),
                    SERVICES.into_iter().map(service_name).collect(),
                ),
                after(
                    filters
                        .service
                        .and_then(|service| SERVICES.iter().position(|it| *it == service)),
                ),
            ),
            (
                named(
                    tr!("All outcomes"),
                    OUTCOMES.into_iter().map(outcome_name).collect(),
                ),
                after(
                    filters
                        .outcome
                        .and_then(|outcome| OUTCOMES.iter().position(|it| *it == outcome)),
                ),
            ),
            (
                Period::ALL
                    .into_iter()
                    .map(|period| Choice::new(period.label()))
                    .collect(),
                Period::ALL.iter().position(|it| *it == filters.period),
            ),
        ];
        for (select, (options, chosen)) in pane.selects.iter().zip(options) {
            select.update(cx, |select, cx| select.set(options, chosen, window, cx));
        }
        pane.search.update(cx, |search, cx| {
            if search.value() != filters.search {
                search.set(filters.search.clone(), cx);
            }
        });
        pane.connections = connections;
        pane.shown = filters;
    }

    fn sync_entries(&self, pane: &mut Pane, cx: &mut Context<Self>) {
        let activity = &self.front.activity;
        let drawn = (activity.revision(), *self.front.preferences(), self.class);
        let theme = Theme::of(cx);
        let listed = activity.list().and_then(Load::ready);
        let opened = activity.opened().map(|opened| opened.entry);
        if pane.drawn != Some(drawn) {
            let entries = listed.map_or_else(Vec::new, |listed| listed.entries.clone());
            let formatting = self.front.formatting();
            let times = entries.iter().map(|entry| {
                let time = time_of(entry).map(|time| date_time(time, formatting));
                time.unwrap_or_default().into()
            });
            let listing = Listing {
                times: times.collect(),
                entries,
            };
            pane.entries = listing.entries.iter().map(|entry| entry.entry).collect();
            let columns = (pane.drawn.map(|(_, _, class)| class) != Some(self.class))
                .then(|| columns(self.class, &theme));
            pane.table.update(cx, |table, cx| {
                if let Some(columns) = columns {
                    table.set_columns(columns, cx);
                }
                table.set_rows(Rc::new(listing), cx);
            });
            pane.drawn = Some(drawn);
        }
        let row = opened.and_then(|entry| pane.entries.iter().position(|it| *it == entry));
        let row: BTreeSet<usize> = row.into_iter().collect();
        let said = self.activity_count().unwrap_or_default();
        pane.table.update(cx, |table, cx| {
            table.set_selection(row, false, cx);
            table.set_description(said, cx);
        });
    }

    fn on_entries(
        &mut self,
        table: &Entity<Table>,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entry = |this: &Self, row: usize| {
            let pane = this.activity.as_ref()?;
            pane.entries.get(row).copied()
        };
        match event {
            Event::Opened { row, .. } => {
                if let Some(entry) = entry(self, *row) {
                    self.show_entry(entry, true, window, cx);
                }
            }
            Event::Selected => {
                let selected = table.read(cx).selected();
                let only = selected.first().filter(|_| selected.len() == 1).copied();
                if let Some(entry) = only.and_then(|row| entry(self, row)) {
                    let into = !is_beside(self.class);
                    self.show_entry(entry, into, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Shows an entry in full, and gives it the focus when it takes the place of the list or was
    /// opened with a key.
    fn show_entry(&mut self, entry: u64, into: bool, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.front.activity.opened().map(|opened| opened.entry);
        if open == Some(entry) && !into {
            return;
        }
        self.perform(deed(ActivityDeed::Show(entry)), window, cx);
        if into && let Some(pane) = &self.activity {
            window.focus(&pane.back, cx);
        }
    }

    fn leave_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.perform(deed(ActivityDeed::Leave), window, cx);
        if let Some(pane) = &self.activity {
            window.focus(&pane.table.focus_handle(cx), cx);
        }
    }

    // ----- drawing ------------------------------------------------------------------------------

    /// How many entries are listed, and how many there are.
    fn activity_count(&self) -> Option<String> {
        let activity = &self.front.activity;
        let listed = activity.list()?.ready()?;
        let shown = listed.entries.len();
        if shown == 0 {
            return None;
        }
        Some(if listed.has_more() {
            match listed.total {
                Some(total) => tr!(
                    "The newest {shown} of {total} changes",
                    shown = shown,
                    total = total
                ),
                None => tr!(
                    "The newest {shown} changes, and there are more",
                    shown = shown
                ),
            }
        } else {
            tr!(one: "{count} change", other: "{count} changes", count = shown)
        })
    }

    /// Why the log cannot be written to a file now.
    fn log_not_exported(&self) -> Option<String> {
        let [files, _] = self.files_blocked();
        files.or_else(|| {
            let busy = self.front.data.is_exporting_log();
            busy.then(|| tr!("The log is being written to a file."))
        })
    }

    pub(super) fn activity_view(
        &self,
        pane: &Pane,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let opened = self.front.activity.opened();
        let beside = is_beside(self.class);
        let detail = opened.map(|opened| self.entry_view(pane, opened, beside, theme, cx));
        let list = (beside || opened.is_none()).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(self.activity_bar(theme, cx))
                .child(self.activity_filters(pane, theme))
                .children(self.activity_body(pane, theme, cx))
        });
        div()
            .id("activity-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .bg(c.canvas)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let plain = !event.keystroke.modifiers.modified();
                let opened = this.front.activity.opened().is_some();
                if event.keystroke.key == "escape" && plain && opened {
                    cx.stop_propagation();
                    this.leave_entry(window, cx);
                }
            }))
            .children(list)
            .children(detail.map(|detail| {
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(beside, |el| {
                        el.border_l(theme.hairline).border_color(c.border)
                    })
                    .child(detail)
            }))
            .into_any_element()
    }

    fn activity_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let activity = &self.front.activity;
        let count = self.activity_count();
        let export = Button::new("export-log", tr!("Export…"))
            .height(Height::Compact)
            .on_click(self.on(deed(ActivityDeed::AskExport), cx));
        let store = self.front.store_state();
        let clearing = self.front.data.is_clearing(DataFamily::Activity);
        let empty = activity.list().and_then(Load::ready).is_some_and(|listed| {
            activity.filters().is_none()
                && listed.entries.is_empty()
                && !listed.has_more()
                && listed.unreadable == 0
        });
        let closed = if clearing {
            Some(tr!("It is being cleared."))
        } else if !matches!(store, StoreState::Ready { .. }) {
            Some(tr!(
                "Your saved data cannot be changed now; the notice above says why."
            ))
        } else {
            empty.then(|| tr!("The log is empty."))
        };
        let clear = Button::new("clear-log", tr!("Clear…"))
            .icon(Icon::Trash)
            .height(Height::Compact)
            .tip(clear_action(DataFamily::Activity))
            .on_click(self.on(Action::ClearData(DataFamily::Activity), cx));
        let again = Button::icon_only("read-log-again", Icon::RefreshCw, tr!("Read the log again"))
            .height(Height::Compact)
            .on_click(self.on(deed(ActivityDeed::ReadAgain), cx));
        strip("activity-bar", theme)
            .child(heading(&tr!("Activity"), Type::Heading, theme))
            .child(div().flex_1().min_w_0().children(
                count.map(|count| say(&count, Type::Caption, theme.colors.text_secondary, theme)),
            ))
            .child(again)
            .child(guarded(export, self.log_not_exported().as_deref()))
            .child(guarded(clear, closed.as_deref()))
    }

    fn activity_filters(&self, pane: &Pane, theme: &Theme) -> impl IntoElement {
        let compact = self.class == LayoutClass::Compact;
        let search = div()
            .map(|el| {
                if compact {
                    el.w_full()
                } else {
                    el.w(px(theme.widths.filter))
                }
            })
            .child(pane.search.clone());
        let selects = pane.selects.iter().map(|select| {
            div()
                .map(|el| {
                    if compact {
                        // Two in a line.
                        el.flex_1().min_w(px(theme.widths.project[1]))
                    } else {
                        el.w(px(theme.widths.label))
                    }
                })
                .child(select.clone())
        });
        strip("activity-filters", theme)
            .border_b(theme.hairline)
            .child(search)
            .children(selects)
    }

    /// The entries, or what stands in their place.
    fn activity_body(&self, pane: &Pane, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let activity = &self.front.activity;
        let again = |cx: &mut Context<Self>| {
            Button::new("log-again", tr!("Try again"))
                .icon(Icon::RefreshCw)
                .height(Height::Compact)
                .on_click(self.on(deed(ActivityDeed::ReadAgain), cx))
                .into_any_element()
        };
        let listed = match activity.list() {
            Some(Load::Ready(listed)) => listed,
            Some(Load::Failed(report)) => {
                let failed = failure("log-failed", report, vec![again(cx)], theme);
                return vec![middle("activity-middle", failed, theme)];
            }
            other => {
                let opening = matches!(
                    self.front.store_state(),
                    StoreState::Opening | StoreState::Closed
                );
                let content = if other.is_some() || opening || self.front.store_state().is_open() {
                    loading("log-loading", &tr!("Reading the activity log"), theme)
                        .into_any_element()
                } else {
                    let said = tr!(
                        "The log is part of your saved data, which is not open. It is listed here \
                         as soon as that is."
                    );
                    empty(
                        Icon::FileText,
                        &tr!("The activity log cannot be read now"),
                        &said,
                        None,
                        theme,
                    )
                    .into_any_element()
                };
                return vec![middle("activity-middle", content, theme)];
            }
        };
        let mut parts = Vec::new();
        if listed.unreadable > 0 {
            let said = tr!(
                one: "{count} entry of the log cannot be read, and is not listed. It is kept as \
                      it is until the log is cleared.",
                other: "{count} entries of the log cannot be read, and are not listed. They are \
                        kept as they are until the log is cleared.",
                count = listed.unreadable
            );
            let banner = banner("unreadable", Status::Warning, &said, Vec::new(), theme);
            parts.push(
                div()
                    .flex_none()
                    .p(theme.space.s)
                    .child(banner)
                    .into_any_element(),
            );
        }
        if listed.entries.is_empty() {
            let content = if activity.filters().is_none() {
                let said = tr!(
                    "Every change that FireCraft makes to a project is listed here, with what it \
                     did and whether it can be undone. The log stays on this device."
                );
                empty(
                    Icon::FileText,
                    &tr!("Nothing was changed yet"),
                    &said,
                    None,
                    theme,
                )
            } else {
                let clear = Button::new("clear-filters", tr!("Show all changes"))
                    .on_click(self.on(deed(ActivityDeed::Filter(Filters::default())), cx));
                empty(
                    Icon::Search,
                    &tr!("No change fits"),
                    &tr!("No entry of the log is what the search and the filters ask for."),
                    Some(clear.into_any_element()),
                    theme,
                )
            };
            parts.push(middle("activity-middle", content, theme));
            return parts;
        }
        parts.push(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(pane.table.clone())
                .into_any_element(),
        );
        parts.extend(self.activity_end(listed.has_more(), theme, cx));
        parts
    }

    /// What reads on, under the entries.
    fn activity_end(
        &self,
        has_more: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let activity = &self.front.activity;
        let filtered = !activity.filters().is_none();
        if !has_more && !filtered {
            return None;
        }
        let more = has_more.then(|| {
            let more = Button::new("more-entries", tr!("Show older changes"))
                .height(Height::Compact)
                .on_click(self.on(deed(ActivityDeed::More), cx));
            guarded(
                more,
                activity
                    .is_reading()
                    .then(|| tr!("The log is being read."))
                    .as_deref(),
            )
        });
        let clear = filtered.then(|| {
            Button::new("clear-filters", tr!("Show all changes"))
                .kind(Kind::Quiet)
                .height(Height::Compact)
                .on_click(self.on(deed(ActivityDeed::Filter(Filters::default())), cx))
        });
        let failed = activity.more_failed.as_ref();
        let failed = failed.map(|report| failure("more-failed", report, Vec::new(), theme));
        Some(
            strip("activity-end", theme)
                .border_t(theme.hairline)
                .children(failed)
                .children(more)
                .children(clear)
                .into_any_element(),
        )
    }

    // ----- the file -----------------------------------------------------------------------------

    /// The title of the question about the file, and what is said under it.
    pub(super) fn export_words() -> (String, String, crate::components::tag::Tone) {
        (
            tr!("Export the activity log?"),
            tr!(
                "Every entry of the log is written to a file that you choose, one JSON object in a \
                 line, whatever is searched for now. It names projects, connections, accounts and \
                 the paths of documents."
            ),
            crate::components::tag::Tone::Neutral,
        )
    }

    pub(super) fn export_body(
        &self,
        body: Div,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> (Div, Button) {
        let asked = self.front.data.log.unwrap_or_default();
        let choose = |id: &'static str,
                      label: String,
                      on: bool,
                      set: fn(&mut ExportParams, bool),
                      cx: &mut Context<Self>| {
            Toggle::checkbox(id, label, on).on_change(cx.processor(
                move |this: &mut Self, on: bool, _, cx| {
                    if let Some(asked) = &mut this.front.data.log {
                        set(asked, on);
                    }
                    cx.notify();
                },
            ))
        };
        let values = choose(
            "export-values",
            tr!("Include the values that were written"),
            asked.values,
            |asked, on| asked.values = on,
            cx,
        );
        let before = choose(
            "export-before",
            tr!("Include the earlier versions of the documents"),
            asked.before_images,
            |asked, on| asked.before_images = on,
            cx,
        );
        let left_out =
            left_out(asked).map(|said| say(&said, Type::Small, theme.colors.text, theme));
        let warns = (asked.values || asked.before_images).then(|| {
            let said = tr!(
                "The file then holds data of your projects, and is not encrypted. Whoever can \
                 open it can read it."
            );
            banner("export-warns", Status::Warning, &said, Vec::new(), theme)
        });
        (
            body.child(values)
                .child(before)
                .children(left_out)
                .children(warns),
            Button::new("confirm", tr!("Choose the file…")).kind(Kind::Primary),
        )
    }
}
