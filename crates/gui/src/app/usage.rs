//! The usage history (PRD-051 to PRD-053): what FireCraft counted of its own requests, by day,
//! database, source and path, with what each counter counts.
//!
//! What is read, and how it is said, is `firecraft_ui_core::app::front::usage`'s.

use std::rc::Rc;

use firecraft_engine::StoreState;
use firecraft_engine::commands::data::DataFamily;
use firecraft_i18n::tr;
use firecraft_ui_core::app::data::clear_action;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::meter::{notes, words as counted};
use firecraft_ui_core::app::front::usage::{
    Asked, By, PERIODS, Row, UsageDeed, explanations, period_name, whose_words,
};
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::shell::Destination;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, SharedString, Subscription, Window, div, px};

use super::AppView;
use super::firestore::tab::{middle, strip};
use super::home::guarded;
use super::parts::{banner, empty, facts, failure, heading, loading, say, told};
use crate::components::button::{Button, Height};
use crate::components::choice::{Choice as Segments, Item};
use crate::components::select::{Choice, Chosen, Select};
use crate::components::table::{Cell, Column, Event, Manner, Rows, Table};
use crate::components::value::Value;
use crate::icons::Icon;
use crate::text::Type;
use crate::theme::Theme;

/// What the table was filled with: it is filled again when any of it is another.
type Drawn = (u64, By, LayoutClass);

/// The names of the connections, by ID, and the days, as the selects offer them after "all".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Offered {
    asked: Asked,
    connections: Vec<(String, String)>,
    days: Vec<String>,
}

/// What the view keeps itself while it is shown.
pub(super) struct Pane {
    /// Those of the period, the day and the connection.
    selects: [Entity<Select>; 3],
    offered: Option<Offered>,
    table: Entity<Table>,
    drawn: Option<Drawn>,
    /// The day of each row, where the rows are days.
    days: Vec<String>,
    _events: Vec<Subscription>,
}

struct Listing(Vec<Row>);

const COUNTS: [&str; 5] = ["reads", "writes", "deletes", "failed", "unknown"];

impl Rows for Listing {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn cell(&self, at: usize, column: &str) -> Cell {
        let Some(row) = self.0.get(at) else {
            return Cell::default();
        };
        let count = COUNTS.iter().position(|it| *it == column);
        if let Some((shown, said)) = count.and_then(|at| row.counts().into_iter().nth(at)) {
            let cell = Cell::new(shown).spoken(said);
            let cell = cell.manner(Manner::Data(Value::Number));
            let parts = row.reads_in_parts().filter(|_| column == "reads");
            return parts.into_iter().fold(cell, Cell::tip);
        }
        match column {
            "day" => Cell::new(row.day.clone()).manner(Manner::Strong),
            "path" => Cell::new(row.path.clone()).manner(Manner::Strong),
            "source" => Cell::new(row.source.clone()),
            "connection" => Cell::new(row.connection.clone()),
            "database" => Cell::new(row.database.clone()),
            _ => Cell::new(row.whose()).manner(Manner::Quiet),
        }
    }
}

fn columns(by: By, class: LayoutClass, theme: &Theme) -> Vec<Column> {
    let widths = theme.widths;
    let [wide, short, state] = widths.project;
    let day = || Column::new("day", tr!("Day"), short);
    // The name and the reads fit in the narrowest window.
    let name = if class == LayoutClass::Compact {
        short
    } else {
        widths.filter
    };
    let path = || Column::new("path", tr!("Path"), name);
    let source = || Column::new("source", tr!("Source"), name);
    let connection = || Column::new("connection", tr!("Connection"), wide);
    let database = || Column::new("database", tr!("Database"), short);
    let names = [
        tr!("Reads"),
        tr!("Writes"),
        tr!("Deletes"),
        tr!("Failed"),
        tr!("Unknown"),
    ];
    let counts = COUNTS.into_iter().zip(names);
    let counts = counts.map(|(id, name)| Column::new(id, name, state));
    let whose = Column::new("whose", tr!("Requests to"), wide).fills();
    let (before, after) = match by {
        By::Day => (vec![day()], Vec::new()),
        By::Database => (vec![connection(), database()], Vec::new()),
        By::Source => (vec![source()], vec![connection(), database()]),
        By::Path => (vec![path()], vec![connection(), database(), source()]),
    };
    let all = before.into_iter().chain(counts).chain(after);
    all.chain([whose]).collect()
}

fn deed(deed: UsageDeed) -> Action {
    Action::Usage(deed)
}

impl AppView {
    /// Opens and closes what the view keeps, and brings it in line with what was read.
    pub(super) fn sync_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.front.destination != Destination::Usage {
            self.usage = None;
            return;
        }
        let mut pane = match self.usage.take() {
            Some(pane) => pane,
            None => self.usage_pane(window, cx),
        };
        self.sync_usage_selects(&mut pane, window, cx);
        self.sync_counts(&mut pane, cx);
        self.usage = Some(pane);
    }

    fn usage_pane(&self, window: &mut Window, cx: &mut Context<Self>) -> Pane {
        let mut events = Vec::new();
        let selects = [tr!("Period"), tr!("Day"), tr!("Connection")].map(|name| {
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
                    this.choose_usage(which, chosen.0, window, cx);
                },
            ));
        }
        let theme = Theme::of(cx);
        let columns = columns(self.front.usage.asked().by, self.class, &theme);
        let table = cx.new(|cx| {
            Table::new(
                tr!("Usage history"),
                [
                    tr!("Usage history, down").into(),
                    tr!("Usage history, across").into(),
                ],
                columns,
                Rc::new(Listing(Vec::new())),
                cx,
            )
        });
        events.push(
            cx.subscribe_in(&table, window, |this, _, event, window, cx| {
                let Event::Opened { row, .. } = event else {
                    return;
                };
                let day = this.usage.as_ref().and_then(|pane| pane.days.get(*row));
                if let Some(day) = day.cloned() {
                    this.perform(deed(UsageDeed::OpenDay(day)), window, cx);
                }
            }),
        );
        Pane {
            selects,
            offered: None,
            table,
            drawn: None,
            days: Vec::new(),
            _events: events,
        }
    }

    fn choose_usage(
        &mut self,
        which: usize,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offered = self.usage.as_ref().and_then(|pane| pane.offered.as_ref());
        let Some(offered) = offered else { return };
        // The first choice of the day and of the connection is all of them.
        let one = at.checked_sub(1);
        let chosen = match which {
            0 => match PERIODS.get(at) {
                Some(period) => UsageDeed::Period(*period),
                None => return,
            },
            1 => UsageDeed::Day(one.and_then(|at| offered.days.get(at).cloned())),
            _ => {
                let of = one.and_then(|at| offered.connections.get(at));
                UsageDeed::Connection(of.map(|(id, _)| id.clone()))
            }
        };
        self.perform(deed(chosen), window, cx);
    }

    fn sync_usage_selects(&self, pane: &mut Pane, window: &mut Window, cx: &mut Context<Self>) {
        let usage = &self.front.usage;
        let days = usage.list().and_then(Load::ready).map(|output| {
            let days = output.days.iter().map(|day| day.day.clone());
            days.collect::<Vec<_>>()
        });
        let days = days.or_else(|| pane.offered.as_ref().map(|it| it.days.clone()));
        let listed = self.front.connections.listed().iter();
        let mut connections: Vec<(String, String)> = listed
            .map(|view| (view.id.clone(), view.name.clone()))
            .collect();
        // What is chosen is named, also while its connection cannot be read (LOC-015).
        if let Some(chosen) = &usage.asked().connection
            && self.front.connections.unread(chosen).is_some()
        {
            connections.push((chosen.clone(), self.connection_called(chosen)));
        }
        let offered = Offered {
            asked: usage.asked().clone(),
            connections,
            days: days.unwrap_or_default(),
        };
        if pane.offered.as_ref() == Some(&offered) {
            return;
        }
        let after = |at: Option<usize>| Some(at.map_or(0, |at| at.saturating_add(1)));
        let named = |all: String, names: Vec<String>| -> Vec<Choice> {
            std::iter::once(all).chain(names).map(Choice::new).collect()
        };
        let asked = &offered.asked;
        let day = offered.days.iter();
        let day = day.clone().position(|it| Some(it) == asked.day.as_ref());
        let mut of = offered.connections.iter();
        let of = of.position(|(id, _)| Some(id) == asked.connection.as_ref());
        let names = offered.connections.iter().map(|(_, name)| name.clone());
        let options = [
            (
                PERIODS.map(|it| Choice::new(period_name(it))).to_vec(),
                PERIODS.iter().position(|it| *it == asked.period),
            ),
            (named(tr!("Every day"), offered.days.clone()), after(day)),
            (named(tr!("All connections"), names.collect()), after(of)),
        ];
        for (select, (options, chosen)) in pane.selects.iter().zip(options) {
            select.update(cx, |select, cx| select.set(options, chosen, window, cx));
        }
        pane.offered = Some(offered);
    }

    fn sync_counts(&self, pane: &mut Pane, cx: &mut Context<Self>) {
        let usage = &self.front.usage;
        let by = usage.asked().by;
        let drawn = (usage.revision(), by, self.class);
        if pane.drawn == Some(drawn) {
            return;
        }
        let rows = usage.rows(&self.front.connections, &self.front.firestore);
        let days = rows.iter().filter(|_| by == By::Day);
        pane.days = days.map(|row| row.day.clone()).collect();
        let columns = columns(by, self.class, &Theme::of(cx));
        let again = pane.drawn.map(|(_, by, class)| (by, class)) != Some((by, self.class));
        pane.table.update(cx, |table, cx| {
            if again {
                table.set_columns(columns, cx);
            }
            table.set_rows(Rc::new(Listing(rows)), cx);
        });
        pane.drawn = Some(drawn);
    }

    // ----- drawing ------------------------------------------------------------------------------

    pub(super) fn usage_view(
        &self,
        pane: &Pane,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let explained = self.front.usage.explained;
        let view = div()
            .id("usage-view")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .bg(theme.colors.canvas)
            .child(self.usage_bar(theme, cx));
        if explained {
            let stacked = self.class == LayoutClass::Compact;
            let said = explanations(self.is_web()).into_iter();
            let said: Vec<_> = said.map(|(name, text)| (name, text, Type::Small)).collect();
            let said = div()
                .max_w(px(theme.widths.list))
                .child(facts(&said, stacked, theme));
            return view
                .child(middle("usage-explained", said, theme))
                .child(self.usage_foot(theme))
                .into_any_element();
        }
        view.child(self.usage_filters(pane, theme, cx))
            .children(self.usage_body(pane, theme, cx))
            .child(self.usage_foot(theme))
            .into_any_element()
    }

    fn usage_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let usage = &self.front.usage;
        let explained = usage.explained;
        let explain = Button::new("explain-usage", tr!("What is counted"))
            .icon(Icon::CircleHelp)
            .height(Height::Compact)
            .pressed(explained)
            .on_click(self.on(deed(UsageDeed::Explain(!explained)), cx));
        let again = Button::icon_only(
            "read-usage-again",
            Icon::RefreshCw,
            tr!("Read the counts again"),
        )
        .height(Height::Compact)
        .on_click(self.on(deed(UsageDeed::ReadAgain), cx));
        let clearing = self.front.data.is_clearing(DataFamily::UsageHistory);
        let closed = if clearing {
            Some(tr!("It is being cleared."))
        } else {
            let open = matches!(self.front.store_state(), StoreState::Ready { .. });
            (!open)
                .then(|| tr!("Your saved data cannot be changed now; the notice above says why."))
        };
        let clear = Button::new("clear-usage", tr!("Clear…"))
            .icon(Icon::Trash)
            .height(Height::Compact)
            .tip(clear_action(DataFamily::UsageHistory))
            .on_click(self.on(Action::ClearData(DataFamily::UsageHistory), cx));
        strip("usage-bar", theme)
            .child(heading(&tr!("Usage history"), Type::Heading, theme))
            .child(div().flex_1())
            .child(explain)
            .child(again)
            .child(guarded(clear, closed.as_deref()))
    }

    fn usage_filters(
        &self,
        pane: &Pane,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let compact = self.class == LayoutClass::Compact;
        let by = self.front.usage.asked().by;
        let at = By::ALL.iter().position(|it| *it == by).unwrap_or(0);
        let ways = ["day", "database", "source", "path"]
            .into_iter()
            .zip(By::ALL);
        let ways = ways.map(|(id, by)| Item::new(id, by.label())).collect();
        let ways = Segments::segments("usage-by", tr!("Counts by"), ways, at).on_choose(
            cx.processor(|this: &mut Self, at: usize, window, cx| {
                if let Some(by) = By::ALL.get(at) {
                    this.perform(deed(UsageDeed::By(*by)), window, cx);
                }
            }),
        );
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
        strip("usage-filters", theme)
            .border_b(theme.hairline)
            .children(selects)
            .child(ways)
    }

    /// The counts, or what stands in their place.
    fn usage_body(&self, pane: &Pane, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let usage = &self.front.usage;
        let output = match usage.list() {
            Some(Load::Ready(output)) => output,
            Some(Load::Failed(report)) => {
                let again = Button::new("usage-again", tr!("Try again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(deed(UsageDeed::ReadAgain), cx));
                let again = vec![again.into_any_element()];
                let failed = failure("usage-failed", report, again, theme);
                return vec![middle("usage-middle", failed, theme)];
            }
            _ => {
                let reading = loading("usage-loading", &tr!("Reading the usage history"), theme);
                return vec![middle("usage-middle", reading, theme)];
            }
        };
        let mut parts: Vec<AnyElement> = usage
            .notes()
            .into_iter()
            .map(|said| {
                let id = SharedString::from(said.clone());
                let banner = banner(id, Status::Info, &said, Vec::new(), theme);
                let place = div().flex_none().p(theme.space.s).child(banner);
                place.into_any_element()
            })
            .collect();
        if output.connections.is_empty() && usage.asked().by != By::Day {
            let said = tr!(
                "FireCraft counts what it asks of Firestore from now on. Looking at this view asks \
                 for nothing."
            );
            let title = tr!("Nothing was counted in this time");
            let none = empty(Icon::Hash, &title, &said, None, theme);
            parts.push(middle("usage-middle", none, theme));
            return parts;
        }
        let table = div().flex_1().min_h_0().w_full();
        parts.push(table.child(pane.table.clone()).into_any_element());
        parts.push(self.usage_sums(theme));
        parts
    }

    /// The counts of all rows together: those of emulators stand apart (FS-144).
    fn usage_sums(&self, theme: &Theme) -> AnyElement {
        let [billed, emulators] = self.front.usage.sums(&self.front.firestore);
        let mut said = Vec::new();
        if let Some((figures, edition)) = &billed {
            let all = counted(figures, *edition);
            said.push((
                tr!("{figures}.", figures = all.shown),
                tr!("{figures}.", figures = all.said),
            ));
            let notes = notes(figures, *edition).into_iter();
            said.extend(notes.map(|note| (note.clone(), note)));
        }
        if let Some((figures, edition)) = &emulators {
            let all = counted(figures, *edition);
            let line = |figures: String| {
                tr!(
                    "Emulator requests, not billed: {figures}.",
                    figures = figures
                )
            };
            said.push((line(all.shown), line(all.said)));
        }
        if said.is_empty() {
            let none = tr!("Nothing was counted in this time.");
            said.push((none.clone(), none));
        }
        let (shown, said): (Vec<_>, Vec<_>) = said.into_iter().unzip();
        let ink = (Type::Small, theme.colors.text);
        let line = told("usage-sums", &shown.join(" "), &said.join(" "), ink, theme);
        strip("usage-end", theme)
            .border_t(theme.hairline)
            .child(line.w_full())
            .into_any_element()
    }

    /// Whose counts these are: never Google's.
    fn usage_foot(&self, theme: &Theme) -> impl IntoElement {
        let ink = theme.colors.text_secondary;
        strip("usage-foot", theme)
            .border_t(theme.hairline)
            .child(say(&whose_words(), Type::Caption, ink, theme).w_full())
    }
}
