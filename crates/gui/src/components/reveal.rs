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
    /// What it is a part of, which is to be seen whole with it where there is room for that.
    pub whole: Option<Bounds<Pixels>>,
    /// Of a caret, whose it is and how often it was asked for: it is brought into view again by
    /// whatever is done at it, and by nothing else. A control is brought there when it is at
    /// another place than the one before.
    pub asked: Option<(EntityId, usize)>,
    /// It lies in an area within this one, which sees to it that a caret stays in view.
    pub inner: bool,
}

/// What is to be seen of the content of an area.
#[derive(Default)]
pub(crate) struct Seen {
    /// Where the focus ring is in this frame, as far as the frame is laid out.
    pub ring: Option<Ring>,
    /// What the area shows once. It has not the focus, so that no area around this one follows it.
    pub once: Option<Bounds<Pixels>>,
    /// The rows of the carets of the texts in it that have not the focus.
    pub resting: Vec<(EntityId, Bounds<Pixels>)>,
    /// An area is being laid out, which takes what is gathered here.
    in_area: bool,
}

#[derive(Default)]
struct SeenNow(Seen);

impl Global for SeenNow {}

fn seen(cx: &mut App) -> &mut Seen {
    &mut cx.default_global::<SeenNow>().0
}

/// Goes into the ring and says where it is.
pub(crate) fn mark() -> impl IntoElement {
    canvas(
        |bounds, _, cx| {
            seen(cx).ring = Some(Ring {
                bounds,
                whole: None,
                asked: None,
                inner: false,
            });
        },
        |_, (), _, _| (),
    )
    .absolute()
    .inset_0()
}

/// Goes into something as its last part, and has it seen whole when the focus is in it.
pub(crate) fn whole() -> impl IntoElement {
    canvas(
        |bounds, _, cx| {
            if let Some(ring) = &mut seen(cx).ring
                && bounds.contains(&ring.bounds.center())
            {
                ring.whole = Some(bounds);
            }
        },
        |_, (), _, _| (),
    )
    .absolute()
    .inset_0()
}

/// Says that `bounds` is the row of the caret of `field`, which was `asked` for so many times.
pub(crate) fn at(bounds: Bounds<Pixels>, field: EntityId, asked: usize, cx: &mut App) {
    seen(cx).ring = Some(Ring {
        bounds,
        whole: None,
        asked: Some((field, asked)),
        inner: false,
    });
}

/// Says that `bounds` is the row of the caret of `field`, which has not the focus. The area that
/// the field is drawn in keeps it in view when the layout changes, if it was the last one there.
pub(crate) fn rests(bounds: Bounds<Pixels>, field: EntityId, cx: &mut App) {
    let seen = seen(cx);
    if seen.in_area {
        seen.resting.push((field, bounds));
    }
}

/// Has the area that this is drawn in show `bounds` in this frame.
pub(crate) fn once(bounds: Bounds<Pixels>, cx: &mut App) {
    seen(cx).once = Some(bounds);
}

/// What an area keeps while its content is laid out: what was seen before it.
pub(crate) fn begin(cx: &mut App) -> Seen {
    let inside = Seen {
        in_area: true,
        ..Seen::default()
    };
    std::mem::replace(seen(cx), inside)
}

/// The ring in an area as the areas around that one take it: what it is a part of is for the inner
/// area alone, which shows that whole or as much of it as it has room for.
fn passed_on(ring: Ring) -> Ring {
    Ring {
        inner: true,
        whole: None,
        ..ring
    }
}

/// What is to be seen of the area's content. `before` is what [`begin`] gave.
pub(crate) fn end(before: Seen, cx: &mut App) -> Seen {
    let inside = std::mem::take(seen(cx));
    *seen(cx) = Seen {
        ring: inside.ring.map(passed_on).or(before.ring),
        once: before.once,
        resting: before.resting,
        in_area: before.in_area,
    };
    inside
}

/// Says that the area moves the ring in it by `by`, which an area around it is to go by.
pub(crate) fn moved(by: Point<Pixels>, cx: &mut App) {
    if let Some(ring) = &mut seen(cx).ring {
        let sum = |at: Pixels, by: Pixels| px(f32::from(at) + f32::from(by));
        let at = ring.bounds.origin;
        ring.bounds.origin = point(sum(at.x, by.x), sum(at.y, by.y));
    }
}

/// How far to scroll so that `from..to` lies in `low..high`, with `margin` left around it, or
/// what there is room for.
pub(crate) fn shift(from: f32, to: f32, low: f32, high: f32, margin: f32) -> f32 {
    let left = (high - low - (to - from)) / 2.0;
    let margin = if left < 0.0 { margin } else { margin.min(left) };
    if from - margin < low || to - from + 2.0 * margin > high - low {
        low + margin - from
    } else if to + margin > high {
        high - margin - to
    } else {
        0.0
    }
}

/// The rings that a frame drew, for the tests alone, which ask whether the focus is seen.
#[cfg(feature = "probe")]
pub mod drawn {
    use gpui::prelude::*;
    use gpui::{App, Bounds, Global, IntoElement, Pixels, canvas};

    /// Where a ring was drawn, and the part of it that nothing it scrolls in cuts off.
    #[derive(Clone, Copy, Debug)]
    pub struct Drawn {
        pub ring: Bounds<Pixels>,
        pub seen: Bounds<Pixels>,
    }

    #[derive(Default)]
    struct Rings(Vec<Drawn>);

    impl Global for Rings {}

    /// The rings since the last call.
    pub fn take(cx: &mut App) -> Vec<Drawn> {
        std::mem::take(&mut cx.default_global::<Rings>().0)
    }

    /// Goes into a ring and notes that it was painted.
    pub(crate) fn note() -> impl IntoElement {
        canvas(
            |_, _, _| (),
            |ring, (), window, cx| {
                let seen = ring.intersect(&window.content_mask().bounds);
                cx.default_global::<Rings>().0.push(Drawn { ring, seen });
            },
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::{Ring, passed_on, shift};
    use firecraft_testkit::covers;
    use gpui::{Bounds, point, px, size};

    #[test]
    fn it_scrolls_no_further_than_it_must() {
        covers!(UI: "UX-085");
        let is = |found: f32, wanted: f32| assert!((found - wanted).abs() < 1e-6, "{found}");
        is(shift(20.0, 40.0, 0.0, 100.0, 8.0), 0.0);
        is(shift(90.0, 110.0, 0.0, 100.0, 8.0), -18.0);
        is(shift(-30.0, -10.0, 0.0, 100.0, 8.0), 38.0);
        // What fits is seen whole, with less around it.
        is(shift(50.0, 146.0, 0.0, 100.0, 8.0), -48.0);
        is(shift(2.0, 98.0, 0.0, 100.0, 8.0), 0.0);
        // What does not fit shows its start.
        is(shift(50.0, 250.0, 0.0, 100.0, 8.0), -42.0);
    }

    /// The whole may lie outside what the inner area shows, where the outer one would lead away
    /// from the focus.
    #[test]
    fn what_a_ring_is_a_part_of_is_for_the_area_it_lies_in_alone() {
        covers!(UI: "UX-121");
        let at = |top: f32| Bounds::new(point(px(0.0), px(top)), size(px(50.0), px(20.0)));
        let ring = passed_on(Ring {
            bounds: at(40.0),
            whole: Some(at(10.0)),
            asked: None,
            inner: false,
        });
        assert_eq!((ring.bounds, ring.whole), (at(40.0), None));
        assert!(ring.inner);
    }
}
