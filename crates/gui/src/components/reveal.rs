//! Scrolling to the focus: a control that the keyboard moves to is brought into view by every
//! [`ScrollArea`](super::scroll::ScrollArea) it lies in (UX-121).
//!
//! The focus ring says where it is drawn, and the area, which is laid out around it, reads that
//! once its content is placed.

use gpui::prelude::*;
use gpui::{App, Bounds, Global, IntoElement, Pixels, canvas};

/// What is to be kept in view: where it is, and how often that was asked for. A caret is brought
/// into view again by whatever is done at it, and one that is scrolled away from is not.
pub(crate) type Ring = (Bounds<Pixels>, usize);

/// Where the focus ring is in this frame, as far as the frame is laid out.
#[derive(Default)]
struct RingAt(Option<Ring>);

impl Global for RingAt {}

fn swap(new: Option<Ring>, cx: &mut App) -> Option<Ring> {
    std::mem::replace(&mut cx.default_global::<RingAt>().0, new)
}

/// Goes into the ring and says where it is.
pub(crate) fn mark() -> impl IntoElement {
    canvas(
        |bounds, _, cx| {
            swap(Some((bounds, 0)), cx);
        },
        |_, (), _, _| (),
    )
    .absolute()
    .inset_0()
}

/// Says that `bounds` is what is to be kept in view, as the row of a caret is. It is
/// brought there again when `asked` is another number than before.
pub(crate) fn at(bounds: Bounds<Pixels>, asked: usize, cx: &mut App) {
    swap(Some((bounds, asked)), cx);
}

/// What an area keeps while its content is laid out: the ring drawn before it.
pub(crate) fn begin(cx: &mut App) -> Option<Ring> {
    swap(None, cx)
}

/// The ring in the area's content, if it is there. `before` is what [`begin`] gave.
pub(crate) fn end(before: Option<Ring>, cx: &mut App) -> Option<Ring> {
    let inside = swap(None, cx);
    swap(inside.or(before), cx);
    inside
}

/// How far to scroll so that `from..to` lies in `low..high`, with `margin` left around it.
pub(crate) fn shift(from: f32, to: f32, low: f32, high: f32, margin: f32) -> f32 {
    if from - margin < low || to - from + 2.0 * margin > high - low {
        low + margin - from
    } else if to + margin > high {
        high - margin - to
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::shift;
    use firecraft_testkit::covers;

    #[test]
    fn it_scrolls_no_further_than_it_must() {
        covers!(UI: "UX-085");
        let is = |found: f32, wanted: f32| assert!((found - wanted).abs() < 1e-6, "{found}");
        is(shift(20.0, 40.0, 0.0, 100.0, 8.0), 0.0);
        is(shift(90.0, 110.0, 0.0, 100.0, 8.0), -18.0);
        is(shift(-30.0, -10.0, 0.0, 100.0, 8.0), 38.0);
        // What does not fit shows its start.
        is(shift(50.0, 250.0, 0.0, 100.0, 8.0), -42.0);
    }
}
