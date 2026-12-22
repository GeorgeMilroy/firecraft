//! What a menu, the list of a select and a dialog share: the order they are drawn in, and the
//! focus they give back when they close (UX-121).

use gpui::prelude::*;
use gpui::{App, Div, FocusHandle, Pixels, Window, div, px};

use crate::theme::Theme;

pub(crate) const DIALOG: usize = 10;
pub(crate) const MENU: usize = 20;
pub(crate) const TOAST: usize = 30;

/// The control that had the focus before an overlay took it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Opener(Option<FocusHandle>);

impl Opener {
    pub(crate) fn remember(window: &Window, cx: &App) -> Self {
        Self(window.focused(cx))
    }

    pub(crate) fn give_back(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.0.take() {
            window.focus(&focus, cx);
        }
    }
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
    let room = f32::from(window.viewport_size().height) - 2.0 * f32::from(theme.space.s);
    px(room.min(theme.widths.list_height).max(0.0))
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

#[cfg(test)]
mod tests {
    use super::typeahead;

    #[test]
    fn typing_finds_the_next_that_begins_so() {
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
