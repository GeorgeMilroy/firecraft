//! A text field that offers what completes its text, in a list below it.
//!
//! The focus stays in the field. Down opens the list and moves in it, Enter takes the entry that
//! is marked, Escape closes the list and leaves the text as it is. What is offered comes from the
//! view that owns the field, which has it already: nothing is asked of anything.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, Pixels, Role, ScrollHandle, SharedString, Subscription, Window, anchored, canvas,
    deferred, div, point, px,
};

use super::field::{self, TextField};
use super::popup::{self, list_height};
use super::{entry_ring, step};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::Theme;

/// One entry of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What the field holds once it is taken.
    pub text: SharedString,
    /// What it is, beside it.
    pub detail: SharedString,
}

/// Gives what completes a text.
pub type Source = Rc<dyn Fn(&str) -> Vec<Suggestion>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The text changed, by typing or by taking an entry.
    Changed,
    /// An entry was taken: the text is that entry.
    Taken,
    /// Enter was pressed with no entry marked.
    Submitted,
    /// A paste was longer than the field takes.
    TooLong,
    CopyRefused,
}

struct Open {
    found: Vec<Suggestion>,
    current: Option<usize>,
    scroll: ScrollHandle,
}

/// See the module documentation.
pub struct SuggestField {
    field: Entity<TextField>,
    /// The name of the list.
    list: SharedString,
    source: Source,
    open: Option<Open>,
    /// Whether the user typed, or asked for the list, and did not close it since.
    wanted: bool,
    bounds: Bounds<Pixels>,
    _events: Subscription,
}

impl EventEmitter<Event> for SuggestField {}

impl SuggestField {
    /// `list` names what is offered.
    pub fn new(
        field: Entity<TextField>,
        list: impl Into<SharedString>,
        source: Source,
        cx: &mut Context<Self>,
    ) -> Self {
        let events = cx.subscribe(&field, |this: &mut Self, _, event, cx| match event {
            field::Event::Changed => {
                this.offer(cx);
                cx.emit(Event::Changed);
            }
            field::Event::Submitted => cx.emit(Event::Submitted),
            field::Event::Blurred => {
                this.open = None;
                this.wanted = false;
                cx.notify();
            }
            field::Event::TooLong => cx.emit(Event::TooLong),
            // The field says why, where the list lies.
            field::Event::Lines => this.close(cx),
            field::Event::CopyRefused => cx.emit(Event::CopyRefused),
        });
        Self {
            field,
            list: list.into(),
            source,
            open: None,
            wanted: false,
            bounds: Bounds::default(),
            _events: events,
        }
    }

    #[must_use]
    pub const fn field(&self) -> &Entity<TextField> {
        &self.field
    }

    /// Offers from `source` from now on.
    pub fn set_source(&mut self, source: Source) {
        self.source = source;
    }

    /// Closes the list, as Escape does: what the owner says of the text is not to lie under it.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        self.wanted = false;
        cx.notify();
    }

    /// The source has other entries by now: they are offered where a list was asked for, and what
    /// is marked stays marked.
    pub fn offer_again(&mut self, cx: &mut Context<Self>) {
        if !self.wanted {
            return;
        }
        let marked = self.open.take().and_then(|open| {
            let suggestion = open.found.into_iter().nth(open.current?)?;
            Some(suggestion.text)
        });
        self.offer(cx);
        if let (Some(open), Some(marked)) = (&mut self.open, marked) {
            open.current = open.found.iter().position(|one| one.text == marked);
        }
    }

    fn offer(&mut self, cx: &mut Context<Self>) {
        self.wanted = true;
        let found = (self.source)(self.field.read(cx).value());
        self.open = (!found.is_empty()).then(|| Open {
            found,
            current: None,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    fn take(&mut self, at: usize, cx: &mut Context<Self>) {
        self.wanted = false;
        let taken = self.open.take().and_then(|open| {
            let suggestion = open.found.into_iter().nth(at)?;
            Some(suggestion.text)
        });
        if let Some(text) = taken {
            self.field
                .update(cx, |field, cx| field.set(text.to_string(), cx));
            cx.emit(Event::Changed);
            cx.emit(Event::Taken);
        }
        cx.notify();
    }

    fn keys(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if !super::is_plain(event) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let Some(open) = &mut self.open else {
            if key == "down" {
                self.offer(cx);
                self.wanted = self.open.is_some();
                if self.open.is_some() {
                    cx.stop_propagation();
                }
            }
            return;
        };
        match key {
            "down" | "up" => {
                let count = open.found.len();
                open.current = match open.current {
                    None if key == "down" => Some(0),
                    None => count.checked_sub(1),
                    Some(at) => step(key, at, count, Some(false)),
                };
                if let Some(at) = open.current {
                    open.scroll.scroll_to_item(at);
                }
                cx.notify();
            }
            "enter" => match open.current {
                // One press takes one, and not what is offered after it.
                Some(at) if !event.is_held => self.take(at, cx),
                Some(_) => {}
                None => return,
            },
            "escape" => {
                self.open = None;
                self.wanted = false;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn list(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let c = theme.colors;
        let focus = self.field.focus_handle(cx);
        let open = self.open.as_ref().filter(|_| focus.is_focused(window))?;
        let count = open.found.len();
        let rows = open.found.iter().enumerate().map(|(at, suggestion)| {
            let current = open.current == Some(at);
            div()
                .id(("suggestion", at))
                .semantics(
                    Role::ListBoxOption,
                    spoken(&suggestion.text),
                    States::default(),
                )
                .aria_selected(current)
                .aria_position_in_set(at.saturating_add(1))
                .aria_size_of_set(count)
                .when(!suggestion.detail.is_empty(), |el| {
                    el.described(suggestion.detail.clone())
                })
                .relative()
                .when(current, |el| {
                    el.aria_active_descendant()
                        .bg(c.hover)
                        .children(entry_ring(theme, theme.radius_row, window))
                })
                .flex()
                .items_center()
                .justify_between()
                .gap(theme.space.m)
                .min_h(theme.control_compact)
                .px(theme.space.s)
                .rounded(theme.radius_row)
                .cursor_pointer()
                .hover(move |style| style.bg(c.hover))
                // The focus stays in the field.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| this.take(at, cx)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .typeset(Type::MonoSmall, theme)
                        .text_color(c.text)
                        .child(inert(&suggestion.text)),
                )
                .child(
                    div()
                        .flex_none()
                        .typeset(Type::Caption, theme)
                        .text_color(c.text_muted)
                        .child(inert(&suggestion.detail)),
                )
        });
        let panel = popup::panel(theme)
            .id("suggestions")
            .semantics(Role::ListBox, self.list.clone(), States::default())
            .occlude()
            .min_w(self.bounds.size.width)
            .max_w(px(theme.widths.menu.max(theme.widths.query.value)))
            .child(
                div()
                    .id("entries")
                    .flex()
                    .flex_col()
                    .p(theme.space.xs)
                    .max_h(list_height(theme, window))
                    .overflow_y_scroll()
                    .track_scroll(&open.scroll)
                    .children(rows),
            );
        Some(
            deferred(
                anchored()
                    .attach(self.bounds, Anchor::BottomLeft)
                    .offset(point(px(0.0), theme.space.xs))
                    .snap_to_window_with_margin(theme.space.s)
                    .child(panel),
            )
            .with_priority(popup::MENU),
        )
    }
}

impl Focusable for SuggestField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl Render for SuggestField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let measured = cx.entity();
        div()
            .id("suggest")
            .relative()
            .w_full()
            .capture_key_down(cx.listener(|this, event, _, cx| this.keys(event, cx)))
            .child(self.field.clone())
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), _, cx| {
                        let moved = measured.update(cx, |field, _| {
                            let before = std::mem::replace(&mut field.bounds, bounds);
                            field.open.is_some() && before != bounds
                        });
                        if moved {
                            popup::follows(measured.downgrade(), cx);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .children(self.list(&theme, window, cx))
    }
}
