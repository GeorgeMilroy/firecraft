//! The keys every view shares: Tab and Shift+Tab move the focus (UX-121).

use gpui::prelude::*;
use gpui::{AnyElement, App, ElementId, IntoElement, KeyBinding, Window, actions, div};

use crate::components::kept_focus;

actions!(firecraft, [FocusNext, FocusPrevious]);

/// Binds the keys. Called once, by [`crate::install`].
pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrevious, None),
    ]);
}

/// The outermost element of a window: `content`, with Tab and Shift+Tab moving the focus through
/// the tab stops, round and round. While nothing has the focus it holds it itself, because keys
/// reach only what lies on the way to the focus.
pub fn root(content: impl IntoElement) -> Root {
    Root {
        content: content.into_any_element(),
    }
}

/// See [`root`].
#[derive(IntoElement)]
pub struct Root {
    content: AnyElement,
}

impl RenderOnce for Root {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = kept_focus(&ElementId::from("root"), false, window, cx);
        if window.focused(cx).is_none() {
            window.focus(&focus, cx);
        }
        div()
            .size_full()
            .track_focus(&focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .child(self.content)
    }
}
