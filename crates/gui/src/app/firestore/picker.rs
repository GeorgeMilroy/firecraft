//! The panel where a database is chosen (CON-114, FS-001 to FS-004): every database the listing
//! gave or the user added, with its attributes, and a field for the ID of another.

use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::databases::{DATABASE_UNSUPPORTED, DatabaseView};
use firecraft_i18n::tr;
use firecraft_ui_core::app::connections::{self, Lock};
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::app::front::firestore::{self, Reading, words};
use firecraft_ui_core::status::Status;
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, Point, Role, ScrollHandle,
    Subscription, Window, anchored, canvas, deferred, div, point, px,
};

use super::super::AppView;
use super::super::overview::copy_button;
use super::super::parts::{
    banner, caption, failure, id_of, line, loading, plus, say, words as text,
};
use super::super::rows::{self, Rows};
use crate::components::button::{Button, Height, Kind};
use crate::components::field::{Breaks, Event, TextField};
use crate::components::menu::Place;
use crate::components::popup::{self, Opener, list_height, panel, walk};
use crate::components::scroll::ScrollArea;
use crate::icons::{Draw as _, Icon};
use crate::keys::{self, FocusNext, FocusPrevious};
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The panel while it is open.
pub(in crate::app) struct Open {
    connection: String,
    /// The database that is chosen is opened in a tab of its own, which reads nothing (UX-020).
    new_tab: bool,
    focus: FocusHandle,
    opener: Opener,
    typed: Entity<TextField>,
    scroll: ScrollHandle,
    rows: Rows,
    _events: Subscription,
}

/// The part of the path that names the database shown, and goes to another.
pub(in crate::app) fn button(
    this: &AppView,
    view: &ConnectionView,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let shown = this.front.database_shown(view);
    let measured = cx.entity();
    let web = this.front.platform == firecraft_ports::PlatformKind::Web;
    let button = Button::new(
        "database",
        tr!("Database {database}", database = shown.as_str()),
    )
    .shown(shown)
    .trailing(Icon::ChevronDown)
    .kind(Kind::Quiet)
    .height(Height::Compact)
    .fits()
    .expanded(this.picker.is_some())
    .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx)));
    div()
        .relative()
        .min_w_0()
        .child(if web {
            button
        } else {
            button.shortcut(keys::shown(firecraft_ui_core::shortcuts::DATABASE_PICKER))
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), _, cx| measured.update(cx, |this, _| this.picker_at = bounds),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .into_any_element()
}

impl AppView {
    /// Whether the connection shown has databases to choose from.
    pub(in crate::app) fn has_databases(&self) -> bool {
        self.front
            .shown()
            .is_some_and(|view| firestore::is_offered(view) && connections::usable(view))
    }

    /// Opens the panel, and lists the databases when nothing did yet: the user asks for them.
    pub(in crate::app) fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picker_as(false, window, cx);
    }

    /// Opens the panel to choose the database of a new tab.
    pub(in crate::app) fn open_picker_for_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_picker_as(true, window, cx);
    }

    fn open_picker_as(&mut self, new_tab: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_databases() {
            return;
        }
        let Some(connection) = self.front.shown().map(|view| view.id.clone()) else {
            return;
        };
        let focus = cx.focus_handle();
        let typed = cx.new(|cx| {
            TextField::new(tr!("Database ID"), Breaks::of_path(), window, cx)
                .mono()
                .placeholder(words::default_id())
        });
        let events = cx.subscribe_in(&typed, window, |this, _, event, window, cx| match event {
            Event::Submitted => this.open_typed(window, cx),
            _ => cx.notify(),
        });
        let opener = Opener::remember(window, cx);
        window.focus(&focus, cx);
        self.picker = Some(Open {
            connection: connection.clone(),
            new_tab,
            focus,
            opener,
            typed,
            scroll: ScrollHandle::new(),
            rows: Rows::default(),
            _events: events,
        });
        let asked = self
            .front
            .firestore
            .databases(&connection)
            .is_some_and(|databases| databases.is_asked());
        if !asked {
            self.perform(
                Action::Firestore(Reading::ListDatabases(connection)),
                window,
                cx,
            );
        }
        cx.notify();
    }

    pub(in crate::app) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut open) = self.picker.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    /// Closes the panel with the connection whose databases it shows.
    pub(in crate::app) fn sync_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.front.shown().map(|view| view.id.as_str());
        let gone = |open: &Open| shown != Some(&open.connection) || !self.has_databases();
        if self.picker.as_ref().is_some_and(gone) {
            self.close_picker(window, cx);
        }
    }

    /// Opens the database whose ID was typed. A wrong ID is refused under the field, and
    /// nothing is sent (FS-004).
    fn open_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.picker else {
            return;
        };
        let id = open.typed.read(cx).value().trim().to_owned();
        let id = if id.is_empty() {
            words::default_id().to_owned()
        } else {
            id
        };
        if let Some(problem) = words::typed_problem(&id) {
            open.typed.update(cx, |typed, cx| {
                typed.set_error(Some(problem.into()), cx);
                typed.focus(window, cx);
            });
            return;
        }
        let spot = Spot::database(&open.connection, id);
        let action = if open.new_tab {
            Action::NewTabAt(spot)
        } else {
            Action::Firestore(Reading::OpenTyped(spot))
        };
        self.close_picker(window, cx);
        self.perform(action, window, cx);
    }

    pub(in crate::app) fn picker_panel(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.picker.as_ref()?;
        let c = theme.colors;
        let databases = self.front.firestore.databases(&open.connection);
        open.rows.clear();
        let mut list = div()
            .w_full()
            .flex()
            .flex_col()
            .px(theme.space.xs)
            .pb(theme.space.xs);
        // What is typed is the ID of a database to open, and picks from the list too (CON-114).
        let typed = open.typed.read(cx).value().trim().to_lowercase();
        let all = databases.map_or(&[][..], |databases| databases.all());
        let fits = |database: &&DatabaseView| database.id.to_lowercase().contains(&typed);
        let none_fits = !all.is_empty() && !all.iter().any(|database| fits(&database));
        list = list.when(none_fits, |el| {
            let text = tr!("No database in the list matches. Open goes to the ID as typed.");
            el.child(say(&text, Type::Caption, c.text_secondary, theme).px(theme.space.s))
        });
        for database in all.iter().filter(fits) {
            list = list.child(self.database_row(open, database, theme, window, cx));
        }
        let said = databases.map(|databases| {
            let failed = databases
                .failed()
                .map(|(report, _)| failure("not-listed", report, Vec::new(), theme));
            let note = databases.note().filter(|_| !databases.is_loading());
            let page = databases.none_there().flatten().map(|page| {
                let copy = copy_button("copy-console", tr!("Copy the address"), page);
                let text = tr!(
                    "The Firebase console's page for its databases: {page}",
                    page = page
                );
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.space.xs)
                    .child(say(&text, Type::Caption, c.text_secondary, theme))
                    .child(copy)
            });
            div()
                .flex()
                .flex_col()
                .gap(theme.space.s)
                .px(theme.space.m)
                .when(databases.is_loading(), |el| {
                    el.child(loading("listing", &tr!("Listing the databases"), theme))
                })
                .children(failed)
                .children(note.map(|note| {
                    let status = if databases.is_refused() {
                        Status::Warning
                    } else {
                        Status::Info
                    };
                    banner("database-note", status, &note, Vec::new(), theme)
                }))
                .children(page)
        });
        let id = open.connection.clone();
        let again = Button::icon_only(
            "list-again",
            Icon::RefreshCw,
            tr!("List the databases again"),
        )
        .height(Height::Compact)
        .kind(Kind::Quiet)
        .on_click(self.on(Action::Firestore(Reading::ListDatabases(id)), cx));
        let go = Button::new("open-typed", tr!("Open"))
            .height(Height::Regular)
            .on_click(cx.listener(|this, _, window, cx| this.open_typed(window, cx)));
        let room = f32::from(window.viewport_size().width) - 2.0 * f32::from(theme.space.s);
        let (next, previous) = (open.focus.clone(), open.focus.clone());
        let body = panel(theme)
            .id("picker-panel")
            .semantics(
                Role::Dialog,
                tr!("Databases"),
                States {
                    modal: true,
                    ..States::default()
                },
            )
            .track_focus(&open.focus)
            .occlude()
            .w(px(theme.widths.switcher.min(room)))
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .py(theme.space.s)
            .on_action(move |_: &FocusNext, window, cx| walk(&next, true, window, cx))
            .on_action(move |_: &FocusPrevious, window, cx| walk(&previous, false, window, cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        this.close_picker(window, cx);
                    }
                    "down" => {
                        let first = this.picker.as_ref().and_then(|open| open.rows.first());
                        if let Some(first) = first {
                            cx.stop_propagation();
                            window.focus(&first, cx);
                        }
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(theme.space.m)
                    .pr(theme.space.s)
                    .child(caption(&tr!("Databases"), theme))
                    .child(again),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .max_h(list_height(theme, window))
                    .child(
                        ScrollArea::new(
                            "picker-scroll",
                            [tr!("Databases").into(), tr!("Databases, across").into()],
                            list,
                        )
                        .handle(open.scroll.clone())
                        .beside_bar(theme.space.xs)
                        .down_only(),
                    ),
            )
            .children(said)
            .child(line(theme))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(theme.space.s)
                    .px(theme.space.m)
                    .pb(theme.space.xs)
                    .child(div().flex_1().min_w_0().child(open.typed.clone()))
                    .child(go),
            )
            .text_color(c.text);
        let under = point(
            self.picker_at.left(),
            plus(self.picker_at.bottom(), theme.space.xs),
        );
        Some(
            deferred(
                div()
                    .child(
                        anchored().position(Point::default()).child(
                            div()
                                .id("outside-picker")
                                .size(crate::theme::OUTSIDE)
                                .occlude()
                                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_picker(window, cx);
                                })),
                        ),
                    )
                    .child(
                        anchored()
                            .snap_to_window_with_margin(theme.space.s)
                            .position(under)
                            .child(body),
                    ),
            )
            .with_priority(popup::MENU)
            .into_any_element(),
        )
    }

    fn database_row(
        &self,
        open: &Open,
        database: &DatabaseView,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = theme.colors;
        let here = self
            .front
            .firestore_tab()
            .is_some_and(|(_, spot)| spot.database == database.id);
        let shut = words::shut(database);
        let mut facts = Vec::new();
        let locked = self
            .front
            .shown()
            .is_some_and(|view| connections::lock_in(view, &database.id) != Lock::None);
        facts.extend(locked.then(|| tr!("Read-only")));
        facts.extend(database.added_by_hand.then(|| tr!("Added by hand")));
        facts.extend(words::in_short(database));
        let detail = if facts.is_empty() {
            tr!("Nothing more is known of it")
        } else {
            facts.join(" · ")
        };
        let mut name = tr!(
            "{database}, {facts}",
            database = database.id.as_str(),
            facts = detail.as_str()
        );
        if let Some(why) = &shut {
            name = tr!("{name}. {reason}", name = name, reason = why.as_str());
        }
        let code = database
            .unsupported
            .as_ref()
            .map(|_| DATABASE_UNSUPPORTED.as_str());
        if let Some(code) = code {
            name = tr!("{name} Code {code}", name = name, code = code);
        }
        let ink = if shut.is_some() { c.text_muted } else { c.text };
        let spot = Spot::database(&open.connection, &database.id);
        let action = if open.new_tab {
            Action::NewTabAt(spot)
        } else {
            Action::Firestore(Reading::Open(spot))
        };
        let row = rows::row(
            id_of("database-row", &database.id),
            &name,
            &open.rows,
            theme,
            window,
            cx,
        )
        .items_start()
        .gap(theme.space.m)
        .px(theme.space.s)
        .py(theme.space.s)
        .aria_selected(here)
        .child(Icon::Database.draw(theme.icon_s, c.text_muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(text(&database.id, Type::Mono, ink, theme).truncate())
                .child(text(&detail, Type::Caption, c.text_secondary, theme))
                .children(
                    shut.as_ref()
                        .map(|why| text(why, Type::Caption, c.warning, theme)),
                )
                .children(code.map(|code| text(code, Type::MonoSmall, c.text_muted, theme))),
        )
        .when(locked, |el| {
            el.child(Icon::Lock.draw(theme.icon_s, c.text_secondary))
        })
        .when(here, |el| {
            el.child(Icon::Check.draw(theme.icon_s, c.accent))
        })
        .when(shut.is_none(), |el| {
            el.on_click(cx.listener(move |this, _, window, cx| {
                this.close_picker(window, cx);
                this.perform(action.clone(), window, cx);
            }))
        });
        let id = database.id.clone();
        let title = tr!("More for {database}", database = id.as_str());
        let more = Button::icon_only(
            id_of("database-more", &database.id),
            Icon::EllipsisVertical,
            title.clone(),
        )
        .height(Height::Compact)
        .kind(Kind::Quiet)
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            let Some(view) = this.front.shown().cloned() else {
                return;
            };
            let offers = this.mark_offers(&view, &id);
            // The menu takes the place of the panel, which would lie over it.
            this.close_picker(window, cx);
            let at = Place::At(event.position());
            this.open_menu(title.clone(), offers, at, window, cx);
        }));
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            .child(div().flex_1().min_w_0().child(row))
            .child(more)
            .into_any_element()
    }
}
