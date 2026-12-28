//! The paths of many documents, each of them whole, in a list no higher than a part of the window:
//! what a question before a change of many documents is about.
//!
//! Only the paths in view are built, and the active one wherever it is. The list is one tab stop.
//! The arrow keys, Page Up, Page Down, Home and End move the active path; one that is longer than
//! the list is high is gone through before the next one.

use firecraft_i18n::tr;
use firecraft_ui_core::data_views::value;
use firecraft_ui_core::tokens::shape::HALF;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    MouseButton, Role, ScrollHandle, SharedString, Window, div, point, px,
};

use super::inview::{self, Column, Piece};
use super::popup::list_height;
use super::scroll::ScrollArea;
use super::{Look, inner_ring, is_plain, is_ringed, reveal};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_pieces};
use crate::theme::Theme;

/// How many paths a page key moves by.
const PAGE: usize = 10;

/// See the module documentation.
pub struct Paths {
    name: SharedString,
    all: Vec<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    column: Entity<Column<usize>>,
    active: usize,
}

impl Paths {
    /// The list named `name`, of `all`. Whoever makes a document chooses its ID: the hidden
    /// characters of it are marked.
    pub fn new(name: impl Into<SharedString>, all: &[String], cx: &mut Context<Self>) -> Self {
        Self {
            name: name.into(),
            all: all.iter().map(|path| value::inert(path).0).collect(),
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            column: cx.new(|_| Column::default()),
            active: 0,
        }
    }

    /// What a path is taken to be high before it was drawn: one line.
    fn assumed(theme: &Theme) -> f32 {
        f32::from(theme.control_compact)
    }

    /// Goes on in the active path, when it is higher than the list and not all of it was in view.
    /// Whether it did.
    fn goes_through(&self, forward: bool, cx: &Context<Self>) -> bool {
        let assumed = Self::assumed(&Theme::of(cx));
        let column = self.column.read(cx);
        let high = |at: usize| column.height(&at).unwrap_or(assumed);
        let view = f32::from(self.scroll.bounds().size.height);
        let from: f32 = (0..self.active).map(high).sum();
        let to = from + high(self.active);
        let now = self.scroll.offset();
        let shown = -f32::from(now.y);
        // Where it was scrolled out of view, the key moves on as from any other.
        if to - from <= view || shown + view <= from || shown >= to {
            return false;
        }
        // A line stays in view, so that the eye finds its place.
        let step = (view - assumed).max(assumed);
        let next = if forward {
            (shown + step).min(to - view)
        } else {
            (shown - step).max(from)
        };
        let moves = if forward {
            next > shown + 1.0
        } else {
            next < shown - 1.0
        };
        if moves {
            self.scroll.set_offset(point(now.x, px(-next)));
        }
        moves
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(last) = self.all.len().checked_sub(1).filter(|_| is_plain(event)) else {
            return;
        };
        let at = self.active;
        let key = event.keystroke.key.as_str();
        let forward = matches!(key, "down" | "pagedown");
        let next = match key {
            "down" => at.saturating_add(1).min(last),
            "up" => at.saturating_sub(1),
            "pagedown" => at.saturating_add(PAGE).min(last),
            "pageup" => at.saturating_sub(PAGE),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        cx.stop_propagation();
        let steps = !matches!(key, "home" | "end");
        if !(steps && self.goes_through(forward, cx)) {
            self.active = next;
        }
        cx.notify();
    }

    fn row(
        &self,
        at: usize,
        high: f32,
        ringed: bool,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let path = self.all.get(at)?;
        let active = at == self.active;
        Some(
            div()
                .id(("path", at))
                .semantics(Role::ListItem, path.clone(), States::default())
                .aria_position_in_set(at.saturating_add(1))
                .aria_size_of_set(self.all.len())
                .when(
                    active,
                    gpui::StatefulInteractiveElement::aria_active_descendant,
                )
                .relative()
                .flex_none()
                .w_full()
                .px(theme.space.s)
                .py(theme.space.xxs)
                .typeset(Type::MonoSmall, theme)
                .text_color(theme.colors.text)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.active = at;
                        cx.notify();
                    }),
                )
                .children(
                    inert_pieces(path)
                        .into_iter()
                        .map(|piece| div().w_full().child(piece)),
                )
                .when(active && ringed, |el| {
                    el.child(inner_ring(theme, theme.radius_control))
                })
                .child(inview::gauge(&self.column, &self.scroll, at, high))
                .into_any_element(),
        )
    }
}

impl Focusable for Paths {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Paths {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let ringed = is_ringed(&self.focus, Look::Live, window);
        let column = self.column.read(cx);
        let assumed = Self::assumed(&theme);
        let high = |at: usize| column.height(&at).unwrap_or(assumed);
        let total = (0..self.all.len()).map(high).sum();
        let view = column.view(&self.scroll, window, [0.0, column.shrunk(total)]);
        let pieces = inview::pieces(self.all.len(), high, view, &[self.active]);
        let rows: Vec<AnyElement> = pieces
            .into_iter()
            .filter_map(|piece| match piece {
                Piece::Room(room) => Some(inview::room(room).into_any_element()),
                Piece::Item(at) => self.row(at, high(at), ringed, &theme, cx),
            })
            .collect();
        // What stands beside the list in its dialog keeps some room in a low window.
        let most =
            list_height(&theme, window).min(px(f32::from(window.viewport_size().height) * HALF));
        div()
            .id(("paths", cx.entity_id()))
            .semantics(Role::List, self.name.clone(), States::default())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .relative()
            .w_full()
            .max_h(most)
            .flex()
            .flex_col()
            .rounded(theme.radius_control)
            .border(theme.hairline)
            .border_color(theme.colors.border)
            .child(
                ScrollArea::new(
                    "paths",
                    [tr!("Documents").into(), tr!("Documents, across").into()],
                    div()
                        .relative()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(inview::start(&self.column, &self.scroll))
                        .children(rows),
                )
                .handle(self.scroll.clone())
                .down_only(),
            )
            // The list is what is brought into view around it, and not the path that it scrolls to.
            .when(ringed, |el| el.child(reveal::mark()))
    }
}
