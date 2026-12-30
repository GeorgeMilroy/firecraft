//! The components (spec 006, section 7).
//!
//! Small controls ([`button`], [`toggle`], [`choice`], [`tag`]) are built where they are drawn
//! and keep nothing but their focus. Those with a state of their own ([`field`], [`select`],
//! [`menu`], [`dialog`], [`toast`], [`table`], [`cards`], [`details`], [`diff`], [`fields`], [`palette`], [`paths`]) are entities that a view creates once and that
//! emit events.
//!
//! Every control has an id that is unique among its siblings, a name for assistive technology,
//! and one tab stop. A disabled control keeps its tab stop, because it says there why it is
//! disabled (UX-083).

pub mod button;
pub mod cards;
pub mod choice;
pub mod compared;
pub mod details;
pub mod dialog;
pub mod diff;
pub mod editor;
pub mod field;
pub mod fields;
pub mod form;
mod inview;
pub mod menu;
pub mod palette;
pub(crate) mod paste;
pub mod paths;
pub(crate) mod popup;
mod reveal;
#[cfg(feature = "probe")]
pub use reveal::drawn;
pub(crate) use reveal::whole;
pub mod scroll;
pub mod select;
pub mod selectable;
pub mod spinner;
pub mod suggest;
pub mod table;
pub mod tag;
pub mod toast;
pub mod toggle;
pub mod toolbar;
pub mod tooltip;
pub mod tree;
pub mod value;

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Div, ElementId, FocusHandle, KeyDownEvent, Pixels, SharedString, Window, canvas, div,
};

use crate::theme::Theme;

/// How a control is drawn regardless of the pointer and the focus: for the gallery, which shows
/// every state side by side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// As the pointer and the focus have it.
    #[default]
    Live,
    Hovered,
    Pressed,
    Focused,
}

/// Whether a control can be used, and if not, why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Use {
    #[default]
    Ready,
    /// It waits for work it started.
    Busy,
    /// It cannot be used; the text says why (UX-083).
    Disabled(SharedString),
}

impl Use {
    #[must_use]
    pub fn is_ready(&self) -> bool {
        *self == Self::Ready
    }

    #[must_use]
    pub fn reason(&self) -> Option<SharedString> {
        match self {
            Self::Disabled(reason) => Some(reason.clone()),
            Self::Ready | Self::Busy => None,
        }
    }

    pub(crate) fn states(&self) -> crate::semantics::States {
        crate::semantics::States {
            disabled: matches!(self, Self::Disabled(_)),
            busy: *self == Self::Busy,
            ..crate::semantics::States::default()
        }
    }
}

/// The focus of the control `id`, kept from frame to frame. It is a tab stop.
pub(crate) fn focus_of(id: &ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
    kept_focus(id, true, window, cx)
}

/// As [`focus_of`], for an item of a group in which only the current item is a tab stop.
pub(crate) fn kept_focus(
    id: &ElementId,
    stop: bool,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone()
        .tab_stop(stop)
}

/// How long ago something was, by the clock that a test can move.
pub(crate) type Elapsed = Rc<dyn Fn(&App) -> Duration>;

/// Counts from now.
pub(crate) fn from_now(cx: &App) -> Elapsed {
    let then = cx.background_executor().now();
    Rc::new(move |cx| {
        let now = cx.background_executor().now();
        now.saturating_duration_since(then)
    })
}

/// Whether the focus is on `handle` and came by keyboard, so that its ring is drawn (UX-121).
pub(crate) fn is_ringed(handle: &FocusHandle, look: Look, window: &Window) -> bool {
    look == Look::Focused || (handle.is_focused(window) && window.last_input_was_keyboard())
}

/// The focus ring: around the element it is a child of, which must be `relative`, with a gap.
pub(crate) fn ring(theme: &Theme, radius: Pixels) -> Div {
    outer_ring(theme, radius).child(reveal::mark())
}

fn outer_ring(theme: &Theme, radius: Pixels) -> Div {
    let out = f32::from(theme.ring) + f32::from(theme.ring_offset);
    inset_ring(theme, -out, f32::from(radius) + out)
}

/// A ring that is brought into view by what it is around.
pub(crate) fn still_ring(theme: &Theme, radius: Pixels) -> Div {
    outer_ring(theme, radius)
}

/// A ring drawn on the inside of the edge, where something outside would cut it off.
pub(crate) fn inner_ring(theme: &Theme, radius: Pixels) -> Div {
    inset_ring(theme, 0.0, f32::from(radius)).child(reveal::mark())
}

/// Goes over all of an element that is `relative`, as its last part, and shows `part` there if
/// `wanted` says so, which is asked once what comes before it in the element is laid out.
pub(crate) fn drawn_if(wanted: impl FnOnce(&App) -> bool + 'static, part: Div) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            wanted(cx).then(|| {
                let mut part = div().relative().size_full().child(part).into_any_element();
                part.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
                part
            })
        },
        |_, part, window, cx| {
            if let Some(mut part) = part {
                part.paint(window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// The ring of the entry of an open list or menu that the keys act on, which the list brings into
/// view itself. Its ground alone is 1.1:1 against that of the others, and what shows the focus has
/// to be 3:1 (UX-064, UX-121). None while the pointer is used, which shows where it is.
pub(crate) fn entry_ring(theme: &Theme, radius: Pixels, window: &Window) -> Option<Div> {
    window
        .last_input_was_keyboard()
        .then(|| inset_ring(theme, 0.0, f32::from(radius)))
}

fn inset_ring(theme: &Theme, inset: f32, radius: f32) -> Div {
    let inset = gpui::px(inset);
    let ring = div();
    #[cfg(feature = "probe")]
    let ring = ring.child(reveal::drawn::note());
    ring.absolute()
        .top(inset)
        .right(inset)
        .bottom(inset)
        .left(inset)
        .rounded(gpui::px(radius))
        .border(theme.ring)
        .border_color(theme.colors.accent)
}

/// Whether a key press has no modifier that would make it a shortcut.
pub(crate) fn is_plain(event: &KeyDownEvent) -> bool {
    let held = event.keystroke.modifiers;
    !(held.control || held.alt || held.platform || held.function)
}

/// The place an arrow key, Home or End moves to in a round of `count` items, from `at`.
/// `Some(true)` for `sideways` answers to Left and Right alone, `Some(false)` to Up and Down
/// alone, and `None` to both.
pub(crate) fn step(key: &str, at: usize, count: usize, sideways: Option<bool>) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let next = if at >= last { 0 } else { at.saturating_add(1) };
    let previous = if at == 0 { last } else { at.saturating_sub(1) };
    match key {
        "home" => Some(0),
        "end" => Some(last),
        "right" if sideways != Some(false) => Some(next),
        "left" if sideways != Some(false) => Some(previous),
        "down" if sideways != Some(true) => Some(next),
        "up" if sideways != Some(true) => Some(previous),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::step;
    use firecraft_testkit::covers;

    #[test]
    fn arrow_keys_go_round_and_only_in_their_direction() {
        covers!(UI: "UX-121");
        assert_eq!(step("right", 2, 3, Some(true)), Some(0));
        assert_eq!(step("left", 0, 3, Some(true)), Some(2));
        assert_eq!(step("down", 0, 3, Some(true)), None);
        assert_eq!(step("down", 0, 3, Some(false)), Some(1));
        assert_eq!(step("up", 0, 3, None), Some(2));
        assert_eq!(step("home", 2, 3, None), Some(0));
        assert_eq!(step("end", 0, 3, None), Some(2));
        assert_eq!(step("end", 0, 0, None), None);
        assert_eq!(step("a", 0, 3, None), None);
    }
}
