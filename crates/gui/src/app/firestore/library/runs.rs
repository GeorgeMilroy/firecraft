//! The query history of a tab (FS-055), in place of the query that is written: the runs of its
//! collection or of the whole database, the newest first.

use firecraft_engine::StoreState;
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{Query, write_query};
use firecraft_model::json::Style;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::asking::ids_in;
use firecraft_ui_core::app::front::firestore::collection::Collection;
use firecraft_ui_core::app::front::firestore::library::{
    Doomed, LibraryDeed, Naming, Run, Runs, session_words,
};
use firecraft_ui_core::app::front::firestore::query::words::in_words;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::app::view::Load;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use firecraft_ui_core::dates::{self, SystemTime};
use firecraft_ui_core::tokens::workspace::RUNS_LISTED;
use gpui::prelude::*;
use gpui::{AnyElement, Context, KeyDownEvent, MouseButton, MouseDownEvent, Role, Window, div};
use gpui::{px, relative};

use super::super::super::AppView;
use super::super::super::offers::{Deed, Offer};
use super::super::super::parts::{failure, loading, plus, say, words};
use super::super::super::rows::row;
use super::super::copy::copy_text;
use super::super::panes::Pane;
use super::super::tab::{read, strip};
use crate::components::button::{Button, Height, Kind};
use crate::components::choice::{Choice, Item, asks_for_menu};
use crate::components::kept_focus;
use crate::components::menu::Place;
use crate::components::scroll::ScrollArea;
use crate::icons::Icon;
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

fn kept(deed: LibraryDeed) -> firecraft_ui_core::app::front::Action {
    read(Reading::Library(deed))
}

const fn is_open(store: &StoreState) -> bool {
    matches!(
        store,
        StoreState::Ready { .. } | StoreState::ReadOnly { .. }
    )
}

/// Whether `run` read the collection at `spot`.
fn is_of(run: &Run, spot: &Spot) -> bool {
    match &run.query {
        Some(query) => ids_in(query, spot).is_some(),
        None => !run.group && spot.path() == Some(&*run.path),
    }
}

impl AppView {
    /// What `query` asks, in a line.
    pub(in crate::app) fn told(&self, query: &Query, spot: &Spot) -> String {
        let (settings, system) = self.front.display();
        let Some(view) = self.front.connections.known(&spot.connection) else {
            // Its values cannot be told without its project.
            let why = self.front.connections.view(&spot.connection).err();
            return why.unwrap_or_default();
        };
        firecraft_model::firestore::DatabaseName::new(&view.project_id, &spot.database)
            .and_then(|this| {
                let system = SystemTime::new(system.port());
                in_words(query, &this, (settings, &system))
            })
            .unwrap_or_else(|| tr!("The whole collection"))
    }

    /// What `run` asked, or why that cannot be told.
    pub(in crate::app) fn told_run(&self, run: &Run) -> String {
        match &run.query {
            Some(query) => self.told(query, &Spot::database(&run.connection, &run.database)),
            None if run.unreadable => tr!("This version of FireCraft cannot read this run"),
            None => tr!("A long query"),
        }
    }

    /// The runs, in place of the query.
    pub(in crate::app::firestore) fn runs_panel(
        &self,
        tab: TabId,
        collection: &Collection,
        pane: &Pane,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spot = collection.spot();
        let note = |text: &str| say(text, Type::Small, theme.colors.text_secondary, theme);
        let library = &self.front.firestore.library;
        let content = match library.runs(&spot.connection, &spot.database) {
            None if !is_open(self.front.store_state()) => vec![
                note(&tr!(
                    "Your saved data is not open, so no history can be shown."
                ))
                .into_any_element(),
            ],
            None | Some(Load::Loading) => {
                vec![loading("runs", &tr!("Reading the history"), theme).into_any_element()]
            }
            Some(Load::Failed(report)) => {
                let again = Button::new("runs-again", tr!("Try again"))
                    .icon(Icon::RefreshCw)
                    .height(Height::Compact)
                    .on_click(self.on(kept(LibraryDeed::ReadAgain), cx))
                    .into_any_element();
                vec![failure("runs", report, vec![again], theme).into_any_element()]
            }
            Some(Load::Ready(runs)) => self.runs_listed(tab, collection, runs, theme, window, cx),
        };
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space.xxs)
            .px(theme.space.s)
            .py(theme.space.s)
            .children(content);
        div()
            // As the query itself, in whose place it is, so that the focus stays on the ways.
            .id("query-builder")
            .track_focus(&pane.builder)
            .semantics(Role::Group, tr!("Query history"), States::default())
            .flex_none()
            .w_full()
            .max_h(relative(theme.widths.query.share))
            .flex()
            .flex_col()
            .bg(theme.colors.surface)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .child(
                self.runs_bar(tab, collection, theme, cx)
                    .track_focus(&pane.written),
            )
            .child(
                ScrollArea::new(
                    "runs-scroll",
                    [
                        tr!("Query history").into(),
                        tr!("Query history, across").into(),
                    ],
                    body,
                )
                .beside_bar(theme.space.s)
                .down_only(),
            )
            .into_any_element()
    }

    fn runs_bar(
        &self,
        tab: TabId,
        collection: &Collection,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let all = collection.looks.all_runs;
        let of = vec![
            Item::new("collection", tr!("This collection")),
            Item::new("database", tr!("This database")),
        ];
        let of = Choice::segments("runs-of", tr!("Runs of"), of, usize::from(all))
            .compact()
            .on_choose(cx.processor(move |this: &mut Self, at: usize, window, cx| {
                if let Some(collection) = this.front.firestore.collection_mut(tab) {
                    collection.looks.all_runs = at == 1;
                    collection.looks.more_runs = 0;
                }
                this.settle(window, cx);
            }));
        let connection = collection.spot().connection.clone();
        strip("query-bar", theme)
            .semantics(Role::Toolbar, tr!("History actions"), States::default())
            .border_b(theme.hairline)
            .child(self.written_ways(tab, collection, cx))
            .child(div().flex_1())
            .child(of)
            .child(
                Button::icon_only("runs-menu", Icon::Trash, tr!("Clear the history"))
                    .height(Height::Compact)
                    .on_click(self.opens_menu(
                        tr!("Clear the history").into(),
                        move |this| this.clear_offers(&connection),
                        cx,
                    )),
            )
    }

    fn clear_offers(&self, connection: &str) -> Vec<Offer> {
        let name = self.connection_called(connection);
        let clear = |label, of| {
            let deed = vec![kept(LibraryDeed::Delete(Doomed::History(of)))];
            Deed::new(label, Some(Icon::Trash), deed).danger().into()
        };
        vec![
            clear(
                tr!("Clear the history of {name}", name = name),
                Some(connection.to_owned()),
            ),
            clear(tr!("Clear the history of every connection"), None),
        ]
    }

    fn runs_listed(
        &self,
        tab: TabId,
        collection: &Collection,
        runs: &Runs,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let note = |text: &str| {
            say(text, Type::Caption, theme.colors.text_secondary, theme)
                .px(theme.space.s)
                .into_any_element()
        };
        let all = collection.looks.all_runs;
        let spot = collection.spot();
        let fits = |run: &&Run| all || is_of(run, spot);
        let count = runs.runs.iter().filter(fits).count();
        let most = RUNS_LISTED.saturating_mul(collection.looks.more_runs.saturating_add(1));
        let mut parts = Vec::new();
        if runs.session_only {
            parts.push(note(&session_words()));
        }
        if count == 0 {
            parts.push(note(&if all || runs.runs.is_empty() {
                tr!("No query was run on this database yet.")
            } else {
                tr!("No query was run on this collection yet. Others were on this database.")
            }));
        }
        for run in runs.runs.iter().filter(fits).take(most) {
            parts.push(self.run_row(run, all, theme, window, cx));
        }
        if count > most {
            parts.push(
                div()
                    .flex()
                    .child(
                        Button::new("more-runs", tr!("Show more"))
                            .kind(Kind::Quiet)
                            .height(Height::Compact)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(it) = this.front.firestore.collection_mut(tab) {
                                    it.looks.more_runs = it.looks.more_runs.saturating_add(1);
                                }
                                this.settle(window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        if runs.unreadable > 0 {
            parts.push(note(&tr!(
                one: "{count} run cannot be read by this version of FireCraft.",
                other: "{count} runs cannot be read by this version of FireCraft.",
                count = runs.unreadable,
            )));
        }
        parts
    }

    fn run_row(
        &self,
        run: &Run,
        names_place: bool,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let (entry, compact) = (run.entry, self.drawn_class() == LayoutClass::Compact);
        let told = self.told_run(run);
        let ago = run.time.map(|at| dates::ago(at, self.front.now()));
        let at = (run.time).map(|at| dates::date_time(at, self.front.formatting()));
        let place = names_place.then(|| {
            let path = inert(&run.path).0;
            if run.group {
                tr!("Every {id}", id = path)
            } else {
                path
            }
        });
        let name: Vec<String> = [Some(told.clone()), place.clone(), ago.clone(), at]
            .into_iter()
            .flatten()
            .collect();
        let name = name.join(", ");
        let title = tr!("Actions for {name}", name = told.as_str());
        let (by_pointer, by_key) = (title.clone(), title.clone());
        let ran = |step| words(&ago.clone().unwrap_or_default(), step, c.text_muted, theme);
        let query = words(&told, Type::MonoSmall, c.text, theme).truncate();
        let place = place.map(|it| words(&it, Type::MonoSmall, c.text_secondary, theme).truncate());
        let content = if compact {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(query)
                .children(place)
                .child(ran(Type::Caption))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(theme.space.m)
                .children(place.map(|it| it.flex_none().w(px(theme.widths.query.path[1]))))
                .child(query.flex_1())
                .child(ran(Type::Caption).flex_none())
        };
        let held = self.held.rows.at.clone();
        // The run itself, or a button beside it.
        let line = kept_focus(&("run-line-focus", entry).into(), false, window, cx);
        if line.contains_focused(window, cx) {
            self.held.run.set(Some(entry));
        }
        let pressed = row(
            ("run", entry).into(),
            &name,
            &self.held.rows,
            theme,
            window,
            cx,
        )
        .flex_1()
        .min_w_0()
        .min_h(theme.control_compact)
        .px(theme.space.s)
        .child(content)
        .on_click(cx.listener(move |this, _, window, cx| {
            this.open_kept(LibraryDeed::OpenRun { entry, run: false }, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let offers = this.run_offers(entry);
                let at = Place::At(event.position);
                this.open_menu(by_pointer.clone(), offers, at, window, cx);
            }),
        )
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if asks_for_menu(event) {
                cx.stop_propagation();
                let row = held.get();
                let at = gpui::point(row.left(), plus(row.top(), row.size.height));
                let offers = this.run_offers(entry);
                this.open_menu(by_key.clone(), offers, Place::At(at), window, cx);
            }
        }));
        let again = tr!("Run {name}", name = told.as_str());
        let again = Button::new(("run-again", entry), again)
            .shown(tr!("Run"))
            .height(Height::Compact);
        let again = if run.unreadable {
            again.disabled(tr!("This version of FireCraft cannot read this run"))
        } else {
            again.on_click(cx.listener(move |this, _, window, cx| {
                this.open_kept(LibraryDeed::OpenRun { entry, run: true }, window, cx);
            }))
        };
        div()
            .id(("run-line", entry))
            .track_focus(&line)
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .child(pressed)
            .child(again)
            .child(self.menu_button(
                ("run-menu", entry),
                title,
                move |this| this.run_offers(entry),
                cx,
            ))
            .into_any_element()
    }

    /// What can be done with the run `entry` of the database in front.
    pub(in crate::app) fn run_offers(&self, entry: u64) -> Vec<Offer> {
        let library = &self.front.firestore.library;
        let spot = self.front.firestore_tab().map(|(_, spot)| spot);
        let runs = spot
            .as_ref()
            .and_then(|spot| library.runs(&spot.connection, &spot.database)?.ready());
        let run = runs.and_then(|runs| runs.runs.iter().find(|run| run.entry == entry));
        let Some(run) = run else {
            return Vec::new();
        };
        let unread = || {
            run.unreadable
                .then(|| tr!("This version of FireCraft cannot read this run"))
        };
        let open = |run: bool| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.open_kept(LibraryDeed::OpenRun { entry, run }, window, cx);
            }
        };
        let copy = tr!("Copy the query as JSON");
        let copy = match &run.query {
            Some(query) => copy_text(copy, write_query(query, Style::Indented)),
            None => Deed::new(copy, Some(Icon::Copy), Vec::new())
                .unless(Some(tr!("Open it first: it is not listed whole.")))
                .into(),
        };
        vec![
            Deed::does(tr!("Run"), None, open(true))
                .unless(unread())
                .into(),
            Deed::does(tr!("Open in the builder"), Some(Icon::Pencil), open(false))
                .unless(unread())
                .into(),
            Deed::new(
                tr!("Save as a query"),
                Some(Icon::Star),
                vec![kept(LibraryDeed::Name(Naming::Run(entry)))],
            )
            .unless(unread())
            .into(),
            copy,
            Offer::Line,
            Deed::new(
                tr!("Delete from the history"),
                Some(Icon::Trash),
                vec![kept(LibraryDeed::Delete(Doomed::Run(entry)))],
            )
            .danger()
            .into(),
        ]
    }
}
