//! Rows that are pressed as a whole: the entries of Home and of the switcher.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Div, ElementId, FocusHandle, KeyDownEvent, MouseButton, Pixels, Role, Stateful,
    Window, canvas, div,
};

use crate::components::button::{self, Pressing};
use crate::components::{Look, focus_of, inner_ring, is_plain, is_ringed};
use crate::semantics::{Describe as _, States};
use crate::text::spoken;
use crate::theme::Theme;

/// The rows of a list, in the order they are drawn, and where the one with the focus is.
#[derive(Clone, Default)]
pub(super) struct Rows {
    handles: Rc<RefCell<Vec<FocusHandle>>>,
    pub(super) at: Rc<Cell<Bounds<Pixels>>>,
}

impl Rows {
    /// Starts the list again, before it is drawn.
    pub(super) fn clear(&self) {
        self.handles.borrow_mut().clear();
    }

    pub(super) fn first(&self) -> Option<FocusHandle> {
        self.handles.borrow().first().cloned()
    }

    fn push(&self, focus: FocusHandle) -> usize {
        let mut handles = self.handles.borrow_mut();
        handles.push(focus);
        handles.len().saturating_sub(1)
    }
}

/// A row called `name`, one of `rows`: the arrow keys, Home and End move among them. The caller
/// gives it its content, which the name has to say in full.
///
/// Of two quick presses it takes the first alone, so that it opens or asks for something once, and
/// so that nothing is opened by a press on what stood in its place before.
pub(super) fn row(
    id: ElementId,
    name: &str,
    rows: &Rows,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let c = theme.colors;
    let focus = focus_of(&id, window, cx);
    let ringed = is_ringed(&focus, Look::Live, window);
    let at = rows.push(focus.clone());
    let (all, held) = (rows.handles.clone(), rows.at.clone());
    div()
        .id(id)
        .semantics(Role::Button, spoken(name), States::default())
        .track_focus(&focus)
        .relative()
        .w_full()
        .flex()
        .items_center()
        .rounded(theme.radius_control)
        .cursor_pointer()
        .hover(move |style| style.bg(c.hover))
        .active(move |style| style.bg(c.pressed))
        .capture_any_mouse_down(|event, window, cx| {
            let press = Pressing::Pointer(event.position);
            if event.button == MouseButton::Left && button::is_second(&press, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
        })
        .capture_key_down(|event, _, cx| {
            if button::is_press(event) && button::is_second(&Pressing::Key, cx) {
                cx.stop_propagation();
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if !is_plain(event) {
                return;
            }
            let rows = all.borrow();
            let next = match event.keystroke.key.as_str() {
                "down" => rows.get(at.saturating_add(1)),
                "up" => at.checked_sub(1).and_then(|before| rows.get(before)),
                "home" => rows.first(),
                "end" => rows.last(),
                _ => return,
            }
            .cloned();
            drop(rows);
            cx.stop_propagation();
            if let Some(next) = next {
                window.focus(&next, cx);
            }
        })
        .when(focus.is_focused(window), |el| {
            el.child(
                canvas(|_, _, _| (), move |bounds, (), _, _| held.set(bounds))
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
        })
        .when(ringed, |el| {
            el.child(inner_ring(theme, theme.radius_control))
        })
}
