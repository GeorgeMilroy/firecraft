//! The part of a long column that is in view: only that is built, with a little on either side,
//! and empty room stands for the rest.
//!
//! The items may differ in height. Of one that was not built yet a height is assumed, and it is
//! measured once it is; what was wrong above the view is then made up for in the offset, so that
//! what is in view stays where it is.

use std::collections::HashMap;
use std::hash::Hash;

use gpui::prelude::*;
use gpui::{App, Bounds, Div, Entity, Pixels, ScrollHandle, Window, canvas, point, px};

use firecraft_ui_core::tokens::shape::HALF;

/// A difference that is not worth another frame.
const NEAR: f32 = 0.5;

/// A part of the column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Piece {
    /// Empty room of this height.
    Room(f32),
    Item(usize),
}

/// The `count` items of a column of which those between `view`, in points from its start, are
/// built, and those of `always` wherever they are.
pub(super) fn pieces(
    count: usize,
    height: impl Fn(usize) -> f32,
    view: [f32; 2],
    always: &[usize],
) -> Vec<Piece> {
    let [from, to] = view;
    let mut pieces = Vec::new();
    let (mut at, mut room) = (0.0_f32, 0.0_f32);
    for item in 0..count {
        let high = height(item);
        let end = at + high;
        if (end >= from && at <= to) || always.contains(&item) {
            if room > 0.0 {
                pieces.push(Piece::Room(std::mem::take(&mut room)));
            }
            pieces.push(Piece::Item(item));
        } else {
            room += high;
        }
        at = end;
    }
    if room > 0.0 {
        pieces.push(Piece::Room(room));
    }
    pieces
}

/// What is known of a column from frame to frame, by the keys of its items.
pub(super) struct Column<K> {
    /// Where it starts in the content that scrolls.
    top: f32,
    heights: HashMap<K, f32>,
}

impl<K> Default for Column<K> {
    fn default() -> Self {
        Self {
            top: 0.0,
            heights: HashMap::new(),
        }
    }
}

impl<K: Clone + Eq + Hash + 'static> Column<K> {
    /// The height `key` was drawn with last.
    pub(super) fn height(&self, key: &K) -> Option<f32> {
        self.heights.get(key).copied()
    }

    /// Other items stand behind the keys now.
    pub(super) fn forget(&mut self) {
        self.heights.clear();
    }

    /// The items have other keys now: `key` gives the new one, or none for an item that went.
    pub(super) fn rename(&mut self, key: impl Fn(&K) -> Option<K>) {
        let heights = std::mem::take(&mut self.heights).into_iter();
        self.heights = heights
            .filter_map(|(old, height)| Some((key(&old)?, height)))
            .collect();
    }

    /// From where to where the column is built while `handle` scrolls it: what is in view, and
    /// half as much on either side.
    pub(super) fn view(&self, handle: &ScrollHandle, window: &Window) -> [f32; 2] {
        let high = f32::from(handle.bounds().size.height);
        // Before the first frame nothing is measured: no more than a window is in view.
        let high = if high > 0.0 {
            high
        } else {
            f32::from(window.viewport_size().height)
        };
        let from = -f32::from(handle.offset().y) - self.top;
        [from - high * HALF, from + high + high * HALF]
    }
}

/// Whether `handle` was scrolled to its end when it was drawn last.
pub(super) fn is_at_end(handle: &ScrollHandle) -> bool {
    let most = f32::from(handle.max_offset().y);
    most > 0.0 && f32::from(handle.offset().y) <= NEAR - most
}

/// Goes after the last item of a column that [is at its end](is_at_end) and keeps it there: items
/// that are built for the first time may be higher than was assumed.
pub(super) fn stay_at_end(handle: &ScrollHandle) -> impl IntoElement + use<> {
    let handle = handle.clone();
    measured(move |_, window, _| {
        let (now, most) = (handle.offset(), f32::from(handle.max_offset().y));
        if (f32::from(now.y) + most).abs() > NEAR {
            handle.set_offset(point(now.x, px(-most)));
            again(window);
        }
    })
}

/// Goes to the start of the column and says where that is.
pub(super) fn start<K: 'static>(
    column: &Entity<Column<K>>,
    handle: &ScrollHandle,
) -> impl IntoElement + use<K> {
    let (column, handle) = (column.clone(), handle.clone());
    measured(move |bounds, window, cx| {
        let top = f32::from(bounds.top())
            - f32::from(handle.bounds().top())
            - f32::from(handle.offset().y);
        column.update(cx, |column, _| {
            if (column.top - top).abs() > NEAR {
                column.top = top;
                again(window);
            }
        });
    })
}

/// Goes into the item `key`, for which the column was laid out with `assumed`, and says how high
/// it is.
pub(super) fn gauge<K: Clone + Eq + Hash + 'static>(
    column: &Entity<Column<K>>,
    handle: &ScrollHandle,
    key: K,
    assumed: f32,
) -> impl IntoElement + use<K> {
    let (column, handle) = (column.clone(), handle.clone());
    measured(move |bounds, window, cx| {
        let high = f32::from(bounds.size.height);
        let more = high - assumed;
        let known = column.update(cx, |column, _| column.heights.insert(key, high));
        if known.is_some_and(|known| (known - high).abs() <= NEAR) || more.abs() <= NEAR {
            return;
        }
        if bounds.top() < handle.bounds().top() {
            let now = handle.offset();
            handle.set_offset(point(now.x, px(f32::from(now.y) - more)));
        }
        again(window);
    })
}

fn again(window: &Window) {
    window.on_next_frame(|window, _| window.refresh());
}

fn measured(
    take: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> gpui::Canvas<()> {
    canvas(take, |_, (), _, _| ())
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// Empty room of `height`.
pub(super) fn room(height: f32) -> Div {
    gpui::div().flex_none().w_full().h(px(height))
}

#[cfg(test)]
mod tests {
    use super::{Piece, pieces};
    use firecraft_testkit::covers;

    /// Of the row, that a tree is virtualised; what it tells assistive technology is proven in the
    /// navigator.
    #[test]
    fn only_what_is_in_view_is_built_and_the_rest_keeps_its_room() {
        covers!(UI: "UX-128");
        let high = |item: usize| if item == 1 { 30.0 } else { 10.0 };
        let built = pieces(100, high, [55.0, 72.0], &[1, 90]);
        assert_eq!(
            built,
            [
                Piece::Room(10.0),
                Piece::Item(1),
                Piece::Room(10.0),
                Piece::Item(3),
                Piece::Item(4),
                Piece::Item(5),
                Piece::Room(840.0),
                Piece::Item(90),
                Piece::Room(90.0),
            ]
        );
        assert_eq!(pieces(0, high, [0.0, 100.0], &[]), []);
        let all = pieces(4, high, [f32::MIN, f32::MAX], &[]);
        assert_eq!(all.len(), 4);
    }
}
