//! The rows of a table as cards, one below the other, for a window too narrow for columns
//! (UX-043). As in the table, only the cards in view are built, and the whole list is one tab
//! stop: the arrow keys, Home, End, Page Up and Page Down move the active card, and Enter or a
//! press opens it.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton,
    Pixels, Point, Role, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div,
    uniform_list,
};

use super::choice::asks_for_menu;
use super::table::{Cell, Finds, Rows, frame_around, to_f64, whole};
use super::tooltip::{Tip, attach};
use super::{Look, drawn_if, inner_ring, is_ringed};
use firecraft_i18n::tr;
use firecraft_ui_core::data_views::search::Found;
use firecraft_ui_core::data_views::value::approximately_label;

use crate::icons::draw_glyph;
use crate::keys;
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::Theme;
use firecraft_ui_core::shortcuts;

/// How many cards a page key moves by.
const PAGE: usize = 5;

/// What the user asked of a card.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Opened(usize),
    /// Shift+Space on a card, or a press on it with Alt (Option on macOS): show it over the view.
    Peek(usize),
    /// The menu of a card, at the pointer or, without one, wherever the view puts it.
    Menu(usize, Option<Point<Pixels>>),
}

/// A line of a card: the column with this id, under this label.
#[derive(Clone, Debug)]
pub struct Line {
    pub id: SharedString,
    pub label: SharedString,
}

/// See the module documentation.
pub struct Cards {
    name: SharedString,
    description: SharedString,
    /// The column whose cell is the title of a card.
    title: SharedString,
    lines: Vec<Line>,
    rows: Rc<dyn Rows>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    active: usize,
    /// The user put the active card there, or acted on it.
    pointed: bool,
    found: Option<Rc<dyn Finds>>,
}

impl EventEmitter<Event> for Cards {}

impl Cards {
    /// The cards named `name`, whose titles are the cells of the column `title`.
    pub fn new(
        name: impl Into<SharedString>,
        title: impl Into<SharedString>,
        lines: Vec<Line>,
        rows: Rc<dyn Rows>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            name: name.into(),
            description: SharedString::default(),
            title: title.into(),
            lines,
            rows,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            active: 0,
            pointed: false,
            found: None,
        }
    }

    /// Says whether more cards may exist, and how many there are (UX-128).
    pub fn set_description(
        &mut self,
        description: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let description = description.into();
        if self.description != description {
            self.description = description;
            cx.notify();
        }
    }

    /// The row of the active card.
    #[must_use]
    pub const fn active(&self) -> usize {
        self.active
    }

    /// The row of the card that the user points at: the active one, while it is where the user put
    /// it, and not where the cards begin.
    #[must_use]
    pub fn pointed(&self) -> Option<usize> {
        (self.pointed && self.active < self.rows.count()).then_some(self.active)
    }

    /// Other rows, among which the active one is at `active` now, and `pointed` at as before.
    pub fn set(
        &mut self,
        lines: Vec<Line>,
        rows: Rc<dyn Rows>,
        (active, pointed): (usize, bool),
        cx: &mut Context<Self>,
    ) {
        self.active = active.min(rows.count().saturating_sub(1));
        self.pointed = pointed;
        self.lines = lines;
        self.rows = rows;
        cx.notify();
    }

    /// Frames what Find found, or nothing any more.
    pub fn set_found(&mut self, found: Option<Rc<dyn Finds>>, cx: &mut Context<Self>) {
        self.found = found;
        cx.notify();
    }

    /// Makes the card of `row` active and brings it into view.
    pub fn go_to(&mut self, row: usize, cx: &mut Context<Self>) {
        let row = row.min(self.rows.count().saturating_sub(1));
        self.pointed &= self.active == row;
        self.active = row;
        self.follow();
        cx.notify();
    }

    /// Brings the active card into view, from its title on where there is no room for all of it.
    fn follow(&self) {
        let strategy = if self.is_cut() {
            ScrollStrategy::Top
        } else {
            ScrollStrategy::Nearest
        };
        self.scroll.scroll_to_item(self.active, strategy);
    }

    /// Whether the list, as it was laid out last, is lower than one card.
    fn is_cut(&self) -> bool {
        let state = self.scroll.0.borrow();
        let room = state.last_item_size.map(|size| size.item.height);
        let room = room.map(|room| f64::from(f32::from(room)));
        room.zip(self.height())
            .is_some_and(|(room, height)| room < height)
    }

    fn height(&self) -> Option<f64> {
        let state = self.scroll.0.borrow();
        let height = f32::from(state.last_item_size?.contents.height);
        let count = self.rows.count();
        (count > 0 && height > 0.0).then(|| f64::from(height) / to_f64(count))
    }

    /// How many cards are above the view, the part of one included.
    #[must_use]
    pub fn scrolled(&self) -> f64 {
        let above = -f64::from(f32::from(self.scroll.0.borrow().base_handle.offset().y));
        self.height()
            .map_or(0.0, |height| (above / height).max(0.0))
    }

    /// Scrolls to where [`Self::scrolled`] was `down`, or as far as there are cards once they are
    /// drawn.
    pub fn scroll_back(&mut self, down: f64, cx: &mut Context<Self>) {
        let last = self.rows.count().saturating_sub(1);
        self.scroll
            .scroll_to_item_strict(whole(down).min(last), ScrollStrategy::Top);
        cx.notify();
    }

    fn found(&self, row: usize, column: &str) -> Found {
        let finds = self.found.as_ref();
        finds.map_or(Found::No, |finds| finds.cell(row, column))
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.rows.count().checked_sub(1) else {
            return;
        };
        let at = self.active;
        if asks_for_menu(event) {
            cx.stop_propagation();
            self.pointed = true;
            cx.emit(Event::Menu(at, None));
            return;
        }
        if !super::is_plain(event) {
            return;
        }
        if keys::is(shortcuts::PEEK, event) {
            cx.stop_propagation();
            cx.emit(Event::Peek(at));
            return;
        }
        self.active = match event.keystroke.key.as_str() {
            "down" => at.saturating_add(1).min(last),
            "up" => at.saturating_sub(1),
            "pagedown" => at.saturating_add(PAGE).min(last),
            "pageup" => at.saturating_sub(PAGE),
            "home" => 0,
            "end" => last,
            "enter" | "space" => {
                cx.stop_propagation();
                // One press opens it once.
                if event.is_held {
                    return;
                }
                self.pointed = true;
                cx.emit(Event::Opened(at));
                return;
            }
            _ => return,
        };
        self.pointed = true;
        cx.stop_propagation();
        self.follow();
        cx.notify();
    }

    fn card(
        &self,
        row: usize,
        (focused, ringed): (bool, bool),
        theme: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let c = theme.colors;
        let title = self.rows.cell(row, &self.title);
        let mut lines = self.lines.clone();
        let current = self.found.as_ref().and_then(|finds| finds.current(row));
        if let Some(id) = current.filter(|id| *id != self.title)
            && !lines.iter().any(|line| line.id == id)
            && let Some(last) = lines.last_mut()
        {
            // The field with the match is shown, though cards have no room for it: every card
            // is as high as the others, so that it takes the place of the last one.
            let label = self.rows.label(&id);
            *last = Line { id, label };
        }
        let cells: Vec<(SharedString, Cell, Found)> = lines
            .iter()
            .map(|line| {
                let cell = self.rows.cell(row, &line.id);
                (line.label.clone(), cell, self.found(row, &line.id))
            })
            .collect();
        let titled = self.found(row, &self.title);
        let is_current =
            titled == Found::Current || cells.iter().any(|(_, _, found)| *found == Found::Current);
        let mut name = title.said().to_string();
        for (label, cell, _) in &cells {
            name.push_str(", ");
            name.push_str(label);
            name.push_str(": ");
            name.push_str(&cell.said());
            if cell.marking().is_some() {
                name.push_str(", ");
                name.push_str(&approximately_label());
            }
        }
        let marked = |cell: &Cell| {
            let mark = cell.marking();
            mark.map(|mark| draw_glyph(mark, theme.icon_xs, c.warning))
        };
        let active = row == self.active;
        div().w_full().px(theme.space.s).pb(theme.space.s).child(
            div()
                .id(("card", row))
                .semantics(Role::ListItem, spoken(&name), States::default())
                .when(is_current, |el| el.described(tr!("Current match")))
                .aria_position_in_set(row.saturating_add(1))
                .aria_size_of_set(self.rows.count())
                .when(
                    active && focused,
                    gpui::StatefulInteractiveElement::aria_active_descendant,
                )
                .relative()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space.xxs)
                .p(theme.space.m)
                .rounded(theme.radius_card)
                .border(theme.hairline)
                .border_color(c.border)
                .bg(c.surface)
                .cursor_pointer()
                .hover(move |style| style.bg(c.hover))
                .active(move |style| style.bg(c.pressed))
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        if event.modifiers().alt {
                            cx.emit(Event::Peek(row));
                            return;
                        }
                        this.active = row;
                        this.pointed = true;
                        cx.emit(Event::Opened(row));
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.active = row;
                        this.pointed = true;
                        cx.emit(Event::Menu(row, Some(event.position)));
                        cx.notify();
                    }),
                )
                .child(
                    attach(
                        div().id("title").relative(),
                        title.about().map(Tip::new),
                        false,
                        theme,
                    )
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space.s)
                    .children(frame_around(titled, theme))
                    .child(
                        div()
                            .relative()
                            .min_w_0()
                            .truncate()
                            .typeset(Type::Data, theme)
                            .text_color(c.text)
                            .child(inert(&title.clone().shown())),
                    )
                    .children(marked(&title)),
                )
                .children(
                    cells
                        .into_iter()
                        .enumerate()
                        .map(|(at, (label, cell, found))| {
                            let tip = cell.about().map(Tip::new);
                            attach(div().id(("line", at)).relative(), tip, false, theme)
                                .children(frame_around(found, theme))
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(theme.space.s)
                                .child(
                                    div()
                                        .flex_none()
                                        .w(gpui::px(theme.widths.key_column * 0.7))
                                        .truncate()
                                        .typeset(Type::Caption, theme)
                                        .text_color(c.text_secondary)
                                        .child(inert(&label)),
                                )
                                .children(
                                    cell.glyph().map(|glyph| {
                                        draw_glyph(glyph, theme.icon_xs, c.text_muted)
                                    }),
                                )
                                .child(
                                    div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .typeset(Type::Data, theme)
                                .text_color(cell.ink(theme))
                                // An empty line keeps its height, so that all cards have one.
                                .child(cell.edged(
                                    inert(if cell.is_blank() { "–" } else { cell.text() })
                                        .into_any_element(),
                                    theme,
                                )),
                                )
                                .children(marked(&cell))
                        }),
                )
                .when(active && ringed, |el| {
                    el.child(inner_ring(theme, theme.radius_card))
                }),
        )
    }
}

impl Focusable for Cards {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Cards {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let ringed = is_ringed(&self.focus, Look::Live, window);
        div()
            .id("cards")
            .semantics(Role::List, spoken(&self.name), States::default())
            .when(!self.description.is_empty(), |el| {
                el.described(self.description.clone())
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .pt(theme.space.s)
            .child(
                uniform_list(
                    "cards-in-view",
                    self.rows.count(),
                    cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                        let theme = Theme::of(cx);
                        // Another list can be in view beside this one.
                        let ringed = ringed && !this.is_cut();
                        let focus = (this.focus.is_focused(window), ringed);
                        range
                            .map(|row| this.card(row, focus, &theme, cx).into_any_element())
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
            // Around a card that is higher than the list no ring could be seen whole.
            .when(ringed, |el| {
                let cards = cx.entity();
                el.relative().child(drawn_if(
                    move |cx| cards.read(cx).is_cut(),
                    inner_ring(&theme, theme.radius_card),
                ))
            })
    }
}
