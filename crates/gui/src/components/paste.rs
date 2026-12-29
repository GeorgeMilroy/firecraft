//! Text that is pasted where there is no text field. A browser hands it over with an event of the
//! page, which reaches only what takes text at the focus.

use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ClipboardItem, InputHandler, Pixels, Point, UTF16Selection, Window, canvas,
};

type Take = dyn Fn(String, &mut Window, &mut App);

/// Takes what is pasted while `takes` says so, and nothing that is typed.
struct Taker(Rc<Take>);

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
    let taken: Rc<Take> = Rc::new(taken);
    canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            if takes(window, cx)
                && let Some(focus) = window.focused(cx)
            {
                #[cfg(feature = "probe")]
                cx.set_global(probe::Registered(Rc::downgrade(&taken)));
                window.handle_input(&focus, Taker(Rc::clone(&taken)), cx);
            }
        },
    )
    .absolute()
    .size_0()
}

/// Handing text over as a browser does, which no window of a test can. For tests alone.
#[cfg(feature = "probe")]
pub(crate) mod probe {
    use std::rc::{Rc, Weak};

    use gpui::{App, Global, Window};

    use super::Take;

    /// What the window was told last to give what is pasted. The window keeps it for as long as what
    /// it draws takes something, and no longer.
    pub(super) struct Registered(pub Weak<Take>);

    impl Global for Registered {}

    /// Gives `text` to what the window draws now, once what is being done is done; to nothing where
    /// nothing takes it.
    pub(crate) fn hand_over(text: String, window: &mut Window, cx: &mut App) {
        let taken = cx.try_global::<Registered>();
        if let Some(taken) = taken.and_then(|it| Weak::upgrade(&it.0)) {
            let taken = Rc::downgrade(&taken);
            window.defer(cx, move |window, cx| {
                if let Some(taken) = taken.upgrade() {
                    taken(text, window, cx);
                }
            });
        }
    }
}
