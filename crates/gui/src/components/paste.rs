//! Text that is pasted where there is no text field. A browser hands it over with an event of the
//! page, which reaches only what takes text at the focus.

use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, InputHandler, Pixels, Point, UTF16Selection, Window, canvas,
};

type Taken = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Takes what is pasted while `takes` says so, and nothing that is typed.
struct Taker(Taken);

impl InputHandler for Taker {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut App,
    ) -> Option<UTF16Selection> {
        None
    }

    fn marked_text_range(&mut self, _: &mut Window, _: &mut App) -> Option<Range<usize>> {
        None
    }

    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<String> {
        None
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut App) {}

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut App) {
        if let Some(text) = item.text() {
            (self.0)(text, window, cx);
        }
    }

    /// Nothing can be typed here, so a touch screen shows no keyboard. What is pasted is handed over
    /// all the same: the platform asks this about typing alone.
    fn accepts_text_input(&mut self, _: &mut Window, _: &mut App) -> bool {
        false
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }
}

/// An element without a size that gives `taken` what is pasted, whatever has the focus, while
/// `takes` says so.
pub(crate) fn taker(
    takes: impl Fn(&Window, &App) -> bool + 'static,
    taken: impl Fn(String, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let taken: Taken = Rc::new(taken);
    canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            if takes(window, cx)
                && let Some(focus) = window.focused(cx)
            {
                window.handle_input(&focus, Taker(Rc::clone(&taken)), cx);
            }
        },
    )
    .absolute()
    .size_0()
}
