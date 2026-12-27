//! Scrolling to the focus: a control that the keyboard moves to is brought into view by every
//! [`ScrollArea`](super::scroll::ScrollArea) it lies in (UX-121).
//!
//! The focus ring says where it is drawn, and the area, which is laid out around it, reads that
//! once its content is placed.

use gpui::prelude::*;
use gpui::{App, Bounds, EntityId, Global, IntoElement, Pixels, Point, canvas, point, px};

/// What is to be kept in view.
#[derive(Clone, Copy)]
pub(crate) struct Ring {
    pub bounds: Bounds<Pixels>,
    /// Of a caret, whose it is and how often it was asked for: it is brought into view again by
    /// whatever is done at it, and by nothing else. A control is brought there when it is at
    /// another place than the one before.
    pub asked: Option<(EntityId, usize)>,
}

/// Where the focus ring is in this frame, as far as the frame is laid out.
#[derive(Default)]
struct SeenNow(Option<Ring>);

impl Global for SeenNow {}

fn seen(cx: &mut App) -> &mut Option<Ring> {
    &mut cx.default_global::<SeenNow>().0
}

/// Goes into the ring and says where it is.
pub(crate) fn mark() -> impl IntoElement {
    canvas(
        |bounds, _, cx| {
            let asked = None;
            *seen(cx) = Some(Ring { bounds, asked });
        },
        |_, (), _, _| (),
    )
    .absolute()
    .inset_0()
}

/// Says that `bounds` is the row of the caret of `field`, which was `asked` for so many times.
pub(crate) fn at(bounds: Bounds<Pixels>, field: EntityId, asked: usize, cx: &mut App) {
    let asked = Some((field, asked));
    *seen(cx) = Some(Ring { bounds, asked });
}

/// What an area keeps while its content is laid out: the ring drawn before it.
pub(crate) fn begin(cx: &mut App) -> Option<Ring> {
    seen(cx).take()
}

/// The ring in the area's content, if it is there. `before` is what [`begin`] gave.
pub(crate) fn end(before: Option<Ring>, cx: &mut App) -> Option<Ring> {
    let inside = seen(cx).take();
    *seen(cx) = inside.or(before);
    inside
}

/// Says that the area moves the ring in it by `by`, which an area around it is to go by.
pub(crate) fn moved(by: Point<Pixels>, cx: &mut App) {
    if let Some(ring) = seen(cx) {
        let at = ring.bounds.origin;
        let sum = |at: Pixels, by: Pixels| px(f32::from(at) + f32::from(by));
        ring.bounds.origin = point(sum(at.x, by.x), sum(at.y, by.y));
    }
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
