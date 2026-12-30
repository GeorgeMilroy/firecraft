//! What a menu, the list of a select and a dialog share: the order they are drawn in, and the
//! focus they give back when they close (UX-121).

use gpui::prelude::*;
use gpui::{
    App, Div, FocusHandle, Global, Pixels, WeakEntity, WeakFocusHandle, Window, WindowId, div, px,
};

use super::tooltip;
use crate::keys;
use crate::theme::Theme;

/// The editor of a cell, which a dialog opens over.
pub(crate) const CELL: usize = 5;
pub(crate) const DIALOG: usize = 10;
pub(crate) const MENU: usize = 20;
pub(crate) const TOAST: usize = 30;

/// The control that had the focus before an overlay took it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Opener(Option<FocusHandle>);

impl Opener {
    pub(crate) fn remember(window: &Window, cx: &mut App) -> Self {
        let focus = window.focused(cx);
        let here = window.window_handle().window_id();
        let last = focus.as_ref().map(|it| (here, it.downgrade()));
        cx.default_global::<Remembered>().last = last;
        Self(focus)
    }

    /// The control that was remembered last in this window, once. A press may move the focus to a
    /// control and open something over it before a frame is drawn, so that no frame shows it with
    /// the focus.
    ///
    /// Once, so that what opens later and remembers nothing is not taken for something that opened
    /// over this control. And in this window, though the application has one: a control of another
    /// is in no part of what this one draws.
    pub(crate) fn remembered_last(window: &Window, cx: &mut App) -> Option<FocusHandle> {
        let here = window.window_handle().window_id();
        let (window, _) = cx.try_global::<Remembered>()?.last.as_ref()?;
        if *window != here {
            return None;
        }
        let (_, focus) = cx.global_mut::<Remembered>().last.take()?;
        focus.upgrade()
    }

    /// Whether it is still there to take the focus.
    pub(crate) fn is_drawn(&self, window: &Window) -> bool {
        self.0
            .as_ref()
            .is_some_and(|focus| focus.is_rendered(window))
    }

    pub(crate) fn give_back(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.0.take() {
            window.focus(&focus, cx);
            // The control may be gone, and this the last hold on its focus. The toolkit tells that
            // the focus is lost only of one that is still held.
            cx.default_global::<Remembered>().given = Some(focus);
        }
    }
}

/// What the openers leave behind.
#[derive(Default)]
struct Remembered {
    /// See [`Opener::remembered_last`].
    last: Option<(WindowId, WeakFocusHandle)>,
    /// The focus that was given back last.
    given: Option<FocusHandle>,
}

impl Global for Remembered {}

/// The menu or the list of a choice that was opened last.
#[derive(Default)]
struct Opened(Option<WeakFocusHandle>);

impl Global for Opened {}

/// Remembers that a menu or a list opened, which has the focus at `focus` for as long as it is open.
pub(crate) fn opens(focus: &FocusHandle, cx: &mut App) {
    cx.set_global(Opened(Some(focus.downgrade())));
}

/// Whether a menu or the list of a choice is open.
pub(crate) fn is_open(window: &Window, cx: &App) -> bool {
    let opened = cx.try_global::<Opened>().and_then(|it| it.0.as_ref());
    let opened = opened.and_then(WeakFocusHandle::upgrade);
    opened.is_some_and(|focus| focus.is_focused(window))
}

/// Draws `view` once more after this frame: what is open beside a control was laid out at the place
/// that the control had before.
pub(crate) fn follows<T: 'static>(view: WeakEntity<T>, cx: &mut App) {
    cx.defer(move |cx| {
        // It may be closed by then.
        let _ = view.update(cx, |_, cx| cx.notify());
    });
}

/// The ground a menu or a list is drawn on.
pub(crate) fn panel(theme: &Theme) -> Div {
    div()
        .rounded(theme.radius_control)
        .bg(theme.colors.raised)
        .border(theme.hairline)
        .border_color(theme.colors.border)
        .shadow(theme.popover_shadow())
}

/// The most a list may be high in this window.
pub(crate) fn list_height(theme: &Theme, window: &Window) -> Pixels {
    room(theme, window).min(px(theme.widths.list_height))
}

/// The height the window has for what opens over it. A menu may take it all: an entry that
/// scrolled out of sight would be missed.
pub(crate) fn room(theme: &Theme, window: &Window) -> Pixels {
    let room = f32::from(window.viewport_size().height) - 2.0 * f32::from(theme.space.s);
    px(room.max(0.0))
}

/// The place in `names` that typing `typed` moves to, from `at`: the next that begins with it,
/// round and round. Typing more letters stays on the current one as long as it fits.
pub(crate) fn typeahead<'a>(
    names: impl Iterator<Item = &'a str> + Clone,
    typed: &str,
    at: Option<usize>,
) -> Option<usize> {
    let typed = typed.to_lowercase();
    let mut letters = typed.chars();
    let first = letters.next()?;
    // The same letter again and again goes through all that begin with it.
    let same = letters.clone().all(|c| c == first);
    let wanted = if same {
        first.to_string()
    } else {
        typed.clone()
    };
    let from = at.map_or(0, |at| if same { at.saturating_add(1) } else { at });
    let mut fits = names
        .enumerate()
        .filter(|(_, name)| name.to_lowercase().starts_with(&wanted))
        .map(|(place, _)| place);
    let first = fits.next()?;
    if first >= from {
        return Some(first);
    }
    fits.find(|place| *place >= from).or(Some(first))
}

/// More stops than any window has.
pub(crate) const MOST_STOPS: usize = 10_000;

/// Moves the focus to the next or the previous stop inside `focus`, round and round.
pub(crate) fn walk(focus: &FocusHandle, forward: bool, window: &mut Window, cx: &mut App) {
    let inside = |now: &FocusHandle, window: &Window| now != focus && focus.contains(now, window);
    if !walk_to(inside, forward, window, cx) {
        window.focus(focus, cx);
    }
}

/// Moves the focus to the next or the previous stop that `covered` does not contain.
pub(crate) fn walk_past(covered: &FocusHandle, forward: bool, window: &mut Window, cx: &mut App) {
    let outside = |now: &FocusHandle, window: &Window| !covered.contains(now, window);
    walk_to(outside, forward, window, cx);
}

/// Moves the focus on until it is on a stop that is `meant`. Returns whether there is one.
fn walk_to(
    meant: impl Fn(&FocusHandle, &Window) -> bool,
    forward: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    tooltip::focus_moves(cx);
    let start = window.focused(cx);
    for _ in 0..MOST_STOPS {
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        let now = window.focused(cx);
        if now.as_ref().is_some_and(|now| meant(now, window)) {
            keys::reached(start.as_ref(), window, cx);
            return true;
        }
        if now == start || now.is_none() {
            break;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::typeahead;
    use firecraft_testkit::covers;

    #[test]
    fn typing_finds_the_next_that_begins_so() {
        covers!(UI: "UX-086");
        let names = ["Copy", "Cut", "Delete", "Copy path"];
        let find = |typed: &str, at| typeahead(names.iter().copied(), typed, at);
        assert_eq!(find("c", None), Some(0));
        assert_eq!(find("c", Some(0)), Some(1));
        assert_eq!(find("cc", Some(1)), Some(3));
        assert_eq!(find("c", Some(3)), Some(0));
        assert_eq!(find("cu", Some(0)), Some(1));
        assert_eq!(find("cu", Some(1)), Some(1));
        assert_eq!(find("x", Some(1)), None);
        assert_eq!(find("", Some(1)), None);
    }
}
