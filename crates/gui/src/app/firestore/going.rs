//! The panel of Go to path (UX-026, FS-007), and of going to a document by its ID (FS-200). What
//! is typed is read, and completed, by `firecraft_ui_core::app::front::going`; the panel sends
//! nothing before a place is opened.

use std::cell::RefCell;
use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_ui_core::app::connections;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::spot::{Spot, SpotKind};
use firecraft_ui_core::app::front::going::Typed;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::value::inert;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, Point, Role,
    ScrollHandle, Subscription, Window, anchored, deferred, div, px,
};

use super::super::AppView;
use super::super::parts::{caption, id_of, say, words};
use super::super::rows::{self, Rows};
use super::navigator::icon_of;
use crate::components::button::{Button, Height, Kind};
use crate::components::field::TextField;
use crate::components::popup::{self, Opener, list_height, panel, walk};
use crate::components::scroll::ScrollArea;
use crate::components::suggest::{Event, SuggestField, Suggestion};
use crate::icons::{Draw as _, Icon};
use crate::keys::{FocusNext, FocusPrevious};
use crate::semantics::{Describe as _, States};
use crate::text::Type;
use crate::theme::Theme;

/// The panel while it is open.
pub(in crate::app) struct Open {
    /// The panel as a whole, inside of which the focus stays.
    place: FocusHandle,
    opener: Opener,
    field: Entity<SuggestField>,
    text: Entity<TextField>,
    /// What completes the text, as far as it was read.
    offered: Rc<RefCell<Vec<Suggestion>>>,
    /// Enter was pressed while the names that say how the text is read were still being read.
    waits: bool,
    rows: Rows,
    scroll: ScrollHandle,
    _events: Subscription,
}

fn detail(kind: SpotKind, database: &str) -> String {
    match kind {
        SpotKind::Database => tr!("Database"),
        SpotKind::Collection => tr!("Collection in {database}", database = database),
        SpotKind::Document => tr!("Document in {database}", database = database),
    }
}

impl AppView {
    /// Opens Go to path for the database shown, or to choose a connection first.
    pub(in crate::app) fn open_going(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_covered() {
            return;
        }
        self.front.open_going();
        let opener = Opener::remember(window, cx);
        self.show_going(opener, window, cx);
    }

    /// Asks for the ID of a document in the collection that `tab` shows.
    pub(in crate::app) fn open_going_to_document(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let collection = self.front.firestore.collection(tab);
        let spot = collection.filter(|collection| !collection.is_group());
        let Some(spot) = spot.map(|collection| collection.spot().clone()) else {
            return;
        };
        if self.is_covered() {
            return;
        }
        self.front.open_going_to_document(spot);
        let opener = Opener::remember(window, cx);
        self.show_going(opener, window, cx);
    }

    fn show_going(&mut self, opener: Opener, window: &mut Window, cx: &mut Context<Self>) {
        let Some(going) = self.front.going() else {
            return;
        };
        let is_path = going.within().is_some();
        let (label, example) = if going.within().is_none() {
            (tr!("Find a connection"), String::new())
        } else if going.is_document() {
            (tr!("Document ID"), String::new())
        } else {
            (tr!("Path"), tr!("collection/document"))
        };
        let hint = if going.within().is_none() {
            tr!("The path is one of the connection you choose.")
        } else if going.is_document() {
            tr!("Used exactly as you type it, spaces included.")
        } else {
            tr!("Down lists the names seen before. The path can begin with a database ID.")
        };
        let text = cx.new(|cx| {
            let text = TextField::new(label, window, cx)
                .placeholder(example)
                .hint(hint);
            if is_path { text.mono().exact() } else { text }
        });
        let offered: Rc<RefCell<Vec<Suggestion>>> = Rc::default();
        let known = offered.clone();
        let source = move |typed: &str| {
            let known = known.borrow();
            let fits = known.iter().filter(|one| one.text.starts_with(typed));
            fits.cloned().collect()
        };
        let field = cx.new(|cx| {
            SuggestField::new(text.clone(), tr!("Names seen before"), Rc::new(source), cx)
        });
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            Event::Changed => this.type_going(cx),
            Event::Submitted => this.go(window, cx),
            Event::TooLong => this.refuse_text(tr!("The text is too long for a path."), cx),
            Event::Lines => this.refuse_text(
                tr!(
                    "What was pasted holds a line break, which a path or an ID in one line cannot \
                     show. It was not taken."
                ),
                cx,
            ),
            Event::Taken | Event::CopyRefused => {}
        });
        let focus = text.focus_handle(cx);
        window.focus(&focus, cx);
        self.going = Some(Open {
            place: cx.focus_handle(),
            opener,
            field,
            text,
            offered,
            waits: false,
            rows: Rows::default(),
            scroll: ScrollHandle::new(),
            _events: events,
        });
        self.offer_names(cx);
        cx.notify();
    }

    pub(in crate::app) fn close_going(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.front.close_going();
        if let Some(mut open) = self.going.take() {
            open.opener.give_back(window, cx);
            cx.notify();
        }
    }

    fn type_going(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &mut self.going else {
            return;
        };
        open.waits = false;
        open.text.update(cx, |text, cx| text.set_error(None, cx));
        let typed = open.text.read(cx).value().to_owned();
        self.front.type_going(&typed);
        self.offer_names(cx);
        cx.notify();
    }

    /// Says why a text was not taken into the field, which holds what it held.
    fn refuse_text(&self, why: String, cx: &mut Context<Self>) {
        if let Some(open) = &self.going {
            open.field.update(cx, SuggestField::close);
            open.text
                .update(cx, |text, cx| text.set_error(Some(why.into()), cx));
        }
    }

    /// Offers what completes the text now.
    fn offer_names(&self, cx: &mut Context<Self>) {
        let Some(open) = &self.going else {
            return;
        };
        let found = self.front.going_completions().into_iter();
        let found: Vec<Suggestion> = found
            .map(|one| Suggestion {
                detail: detail(one.kind, &one.database).into(),
                text: one.text.into(),
            })
            .collect();
        if *open.offered.borrow() != found {
            *open.offered.borrow_mut() = found;
            open.field.update(cx, SuggestField::offer_again);
        }
    }

    /// Takes in the names that were read since, and closes the panel with its connection.
    pub(in crate::app) fn sync_going(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.going else {
            return;
        };
        let waits = open.waits;
        let within = self.front.going().map(|going| going.within().cloned());
        let gone = match within {
            None => true,
            Some(None) => false,
            Some(Some(spot)) => self.front.connections.get(&spot.connection).is_none(),
        };
        if gone {
            self.close_going(window, cx);
            return;
        }
        self.offer_names(cx);
        if waits {
            self.go(window, cx);
        }
    }

    /// Opens what the text names. What breaks a rule is refused under the field.
    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asks_connection() {
            let text = self.going.as_ref().map(|open| open.text.read(cx).value());
            let found = self.front.going_connections(text.unwrap_or_default());
            if let Some(id) = found.first().map(|view| view.id.clone()) {
                self.choose_going_connection(&id, window, cx);
            }
            return;
        }
        let typed = self.front.going_to();
        let Some(open) = &mut self.going else {
            return;
        };
        open.field.update(cx, SuggestField::close);
        open.waits = typed == Typed::Waits;
        let why = match typed {
            Typed::Waits => return,
            Typed::Opens(spot) => {
                self.open_gone_to(spot, window, cx);
                return;
            }
            // The user chooses: neither is opened for them, however often they press Enter.
            Typed::Either(_) => tr!("Choose below which of the two you mean."),
            Typed::Nothing if self.front.going().is_some_and(|it| it.is_document()) => {
                tr!("Type the ID of a document.")
            }
            Typed::Nothing => tr!("Type a path."),
            Typed::Refused(why) => why,
        };
        open.text.update(cx, |text, cx| {
            text.set_error(Some(why.into()), cx);
            text.focus(window, cx);
        });
    }

    fn open_gone_to(&mut self, spot: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.close_going(window, cx);
        self.perform(Action::Firestore(Reading::Open(spot)), window, cx);
    }

    fn asks_connection(&self) -> bool {
        let going = self.front.going();
        going.is_some_and(|going| going.within().is_none())
    }

    fn choose_going_connection(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.front.choose_going_connection(id);
        if let Some(open) = self.going.take() {
            self.show_going(open.opener, window, cx);
        }
    }

    /// Where the text is read, over the field.
    fn going_within(&self) -> Option<String> {
        let going = self.front.going()?;
        let spot = going.within()?;
        let view = self.front.connections.get(&spot.connection)?;
        Some(match spot.path() {
            Some(path) => tr!(
                "In {collection} · {database} · {connection}",
                collection = inert(path).0,
                database = spot.database.as_str(),
                connection = view.name.as_str()
            ),
            None => tr!(
                "In {database} · {connection}",
                database = spot.database.as_str(),
                connection = view.name.as_str()
            ),
        })
    }

    /// The connections to choose from, or the readings of a path that can be read in two ways.
    fn going_choices(
        &self,
        open: &Open,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = theme.colors;
        open.rows.clear();
        let asks = self.asks_connection();
        let mut list = div().w_full().flex().flex_col().px(theme.space.xs);
        let two = |title: &str, detail: &str| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(words(title, Type::Small, c.text, theme).truncate())
                .child(words(detail, Type::Caption, c.text_secondary, theme).truncate())
        };
        if asks {
            let text = open.text.read(cx).value().to_owned();
            let found = self.front.going_connections(&text);
            if found.is_empty() {
                let none = tr!("No connection with Firestore matches.");
                list =
                    list.child(say(&none, Type::Small, c.text_secondary, theme).px(theme.space.s));
            }
            for view in found {
                let environment = connections::environment(view);
                let detail = format!("{} · {}", view.project_id, environment.name());
                let name = tr!(
                    "{name}, {detail}",
                    name = view.name.as_str(),
                    detail = detail
                );
                let id = view.id.clone();
                let row = rows::row(
                    id_of("going-connection", &view.id),
                    &name,
                    &open.rows,
                    theme,
                    window,
                    cx,
                );
                list = list.child(
                    row.gap(theme.space.m)
                        .px(theme.space.s)
                        .py(theme.space.xs)
                        .child(environment.icon().draw(theme.icon_s, c.text_muted))
                        .child(two(&view.name, &detail))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_going_connection(&id, window, cx);
                        })),
                );
            }
        } else {
            let Typed::Either(ways) = self.front.going_to() else {
                return None;
            };
            let both = tr!(
                "This ID is one of a database and of a collection of the database shown. Choose \
                 which you mean."
            );
            list = list.child(
                say(&both, Type::Small, c.text_secondary, theme)
                    .px(theme.space.s)
                    .pb(theme.space.xs),
            );
            for (at, spot) in ways.into_iter().enumerate() {
                let kind = spot.kind();
                let title = spot.path().unwrap_or(&spot.database).to_owned();
                let detail = detail(kind, &spot.database);
                let name = tr!("{name}, {detail}", name = title.as_str(), detail = detail);
                let row = rows::row(
                    ("going-way", at).into(),
                    &name,
                    &open.rows,
                    theme,
                    window,
                    cx,
                );
                list = list.child(
                    row.gap(theme.space.m)
                        .px(theme.space.s)
                        .py(theme.space.xs)
                        .child(icon_of(kind).draw(theme.icon_s, c.text_muted))
                        .child(two(&title, &detail))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_gone_to(spot.clone(), window, cx);
                        })),
                );
            }
        }
        let name = if asks {
            tr!("Connections")
        } else {
            tr!("Ways to read the path")
        };
        let across = tr!("{list}, across", list = name.as_str());
        Some(
            div()
                .flex()
                .flex_col()
                .max_h(list_height(theme, window))
                .child(
                    ScrollArea::new("going-scroll", [name.into(), across.into()], list)
                        .handle(open.scroll.clone())
                        .down_only(),
                )
                .into_any_element(),
        )
    }

    pub(in crate::app) fn going_panel(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.going.as_ref()?;
        let going = self.front.going()?;
        let c = theme.colors;
        let size = window.viewport_size();
        let asks = self.asks_connection();
        let title = if going.is_document() {
            tr!("Go to a document")
        } else {
            tr!("Go to path")
        };
        let choices = self.going_choices(open, theme, window, cx);
        let note = self.front.going().and_then(|going| going.note());
        let go = (!asks).then(|| {
            Button::new("go", tr!("Open"))
                .kind(Kind::Primary)
                .on_click(cx.listener(|this, _, window, cx| this.go(window, cx)))
        });
        let close = Button::icon_only("close-going", Icon::X, tr!("Close"))
            .kind(Kind::Quiet)
            .height(Height::Compact)
            .on_click(cx.listener(|this, _, window, cx| this.close_going(window, cx)));
        let within = self
            .going_within()
            .map(|within| say(&within, Type::Caption, c.text_secondary, theme));
        let (next, previous) = (open.place.clone(), open.place.clone());
        let room = f32::from(size.width) - 2.0 * f32::from(theme.space.s);
        let body = panel(theme)
            .id("going-panel")
            .semantics(
                Role::Dialog,
                title.clone(),
                States {
                    modal: true,
                    ..States::default()
                },
            )
            .track_focus(&open.place)
            .occlude()
            .w(px(theme.widths.palette.min(room)))
            .flex()
            .flex_col()
            .gap(theme.space.s)
            .py(theme.space.s)
            .text_color(c.text)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(move |_: &FocusNext, window, cx| walk(&next, true, window, cx))
            .on_action(move |_: &FocusPrevious, window, cx| walk(&previous, false, window, cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        this.close_going(window, cx);
                    }
                    "down" => {
                        let first = this.going.as_ref().and_then(|open| open.rows.first());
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
                    .child(caption(&title, theme))
                    .child(close),
            )
            .child(
                div()
                    .w_full()
                    .px(theme.space.m)
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .children(within)
                    .child(open.field.clone())
                    .children(note.map(|note| say(&note, Type::Caption, c.text_secondary, theme))),
            )
            .children(choices)
            .children(go.map(|go| {
                div()
                    .flex()
                    .justify_end()
                    .px(theme.space.m)
                    .pb(theme.space.xs)
                    .child(go)
            }));
        let layer = div()
            .id("outside-going")
            .w(size.width)
            .h(size.height)
            .occlude()
            .bg(c.backdrop)
            .flex()
            .justify_center()
            .items_start()
            .p(theme.space.s)
            .when(
                self.class != firecraft_ui_core::app::layout::LayoutClass::Compact,
                |el| el.pt(theme.space.xxxl),
            )
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_going(window, cx);
            }))
            .child(body);
        Some(
            deferred(anchored().position(Point::default()).child(layer))
                // Below the list of names, which opens over it.
                .with_priority(popup::DIALOG)
                .into_any_element(),
        )
    }
}
