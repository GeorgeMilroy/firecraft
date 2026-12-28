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

use firecraft_ui_core::data_views::list::touch;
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
    touch(count);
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

/// The heights of the items of a long column that stays the same for many frames. Which of them
/// are in view is found without a look at the others: each entry of `sums` holds a run of items
/// before it, how many of them were measured and how high those are together.
pub(super) struct Heights {
    known: Vec<Option<f32>>,
    sums: Vec<(u32, f64)>,
}

impl Heights {
    /// Of items of which these are measured.
    pub(super) fn new(known: impl Iterator<Item = Option<f32>>) -> Self {
        let known: Vec<Option<f32>> = known.collect();
        let mut sums: Vec<(u32, f64)> = known
            .iter()
            .map(|high| high.map_or((0, 0.0), |high| (1, f64::from(high))))
            .collect();
        for at in 0..sums.len() {
            let sum = sums.get(at).copied().unwrap_or_default();
            if let Some(more) = sums.get_mut(at | at.saturating_add(1)) {
                *more = (more.0.saturating_add(sum.0), more.1 + sum.1);
            }
        }
        Self { known, sums }
    }

    /// The item `at` is measured now.
    pub(super) fn set(&mut self, at: usize, high: f32) {
        let Some(known) = self.known.get_mut(at) else {
            return;
        };
        let old = known.replace(high);
        if old == Some(high) {
            return;
        }
        let more = f64::from(high) - old.map_or(0.0, f64::from);
        let mut at = at;
        while let Some(sum) = self.sums.get_mut(at) {
            *sum = (sum.0.saturating_add(u32::from(old.is_none())), sum.1 + more);
            at |= at.saturating_add(1);
        }
    }

    /// How high the first `count` items are, with `assumed` for each that was not measured.
    fn before(&self, count: usize, assumed: f32) -> f64 {
        let (mut left, mut measured, mut high) = (count, 0_u32, 0.0_f64);
        while let Some(sum) = left.checked_sub(1).and_then(|last| self.sums.get(last)) {
            measured = measured.saturating_add(sum.0);
            high += sum.1;
            left &= left.saturating_sub(1);
        }
        let others = u32::try_from(count).unwrap_or(u32::MAX);
        high + f64::from(others.saturating_sub(measured)) * f64::from(assumed)
    }

    /// How high all items are.
    pub(super) fn total(&self, assumed: f32) -> f32 {
        self.before(self.known.len(), assumed) as f32
    }

    /// The first item that ends at `from` or behind it.
    fn first(&self, from: f64, assumed: f32) -> usize {
        let (mut low, mut high) = (0_usize, self.known.len());
        while low < high {
            let middle = low.midpoint(high);
            if self.before(middle.saturating_add(1), assumed) >= from {
                high = middle;
            } else {
                low = middle.saturating_add(1);
            }
        }
        low
    }

    /// What [`pieces`] gives, each with its height, for items that are `assumed` high until they
    /// are measured.
    pub(super) fn pieces(
        &self,
        assumed: f32,
        view: [f32; 2],
        always: &[usize],
    ) -> Vec<(Piece, f32)> {
        let [from, to] = view.map(f64::from);
        let count = self.known.len();
        let high = |item: usize| self.known.get(item).copied().flatten().unwrap_or(assumed);
        let mut item = self.first(from, assumed);
        let mut at = self.before(item, assumed);
        let mut built = Vec::new();
        while item < count && at <= to {
            built.push(item);
            at += f64::from(high(item));
            item = item.saturating_add(1);
        }
        built.extend(always.iter().filter(|item| **item < count));
        built.sort_unstable();
        built.dedup();
        touch(built.len());
        let mut pieces = Vec::new();
        let mut done = 0_usize;
        for next in built.into_iter().map(Some).chain([None]) {
            let end = next.unwrap_or(count);
            if end > done {
                let room = (self.before(end, assumed) - self.before(done, assumed)) as f32;
                if room > 0.0 {
                    pieces.push((Piece::Room(room), room));
                }
            }
            if let Some(item) = next {
                pieces.push((Piece::Item(item), high(item)));
                done = item.saturating_add(1);
            }
        }
        pieces
    }
}

/// What is known of a column from frame to frame, by the keys of its items.
pub(super) struct Column<K> {
    /// Where it starts in the content that scrolls.
    top: f32,
    /// How high it was laid out last.
    high: f32,
    heights: HashMap<K, f32>,
}

impl<K> Default for Column<K> {
    fn default() -> Self {
        Self {
            top: 0.0,
            high: 0.0,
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

    /// Where it started and where it ended when it was laid out last.
    pub(super) fn laid(&self) -> [f32; 2] {
        [self.top, self.top + self.high]
    }

    /// The [`view`] of a column that scrolls alone and is `high` now.
    pub(super) fn view(&self, handle: &ScrollHandle, window: &Window, high: f32) -> [f32; 2] {
        view(handle, window, self.top, self.high - high)
    }
}

/// Where each of some columns that stand one below the other starts, now that they are `high`, and
/// how much less there is of all of them than when they were [`laid`](Column::laid) out last: less
/// than nothing where there is more. What stands between two that are new is not known before
/// they are laid out, and is taken for nothing.
pub(super) fn stacked(laid: &[[f32; 2]], high: &[f32]) -> (Vec<f32>, f32) {
    let mut starts = Vec::with_capacity(high.len());
    let first = laid.first().map_or(0.0, |[start, _]| *start);
    let (mut end, mut between) = (first, 0.0_f32);
    for (place, high) in high.iter().enumerate() {
        if let Some([[_, before], [start, _]]) = place
            .checked_sub(1)
            .and_then(|before| laid.get(before..=place))
        {
            between = start - before;
        }
        let start = if place == 0 { first } else { end + between };
        starts.push(start);
        end = start + high;
    }
    let less = laid.last().map_or(0.0, |[_, last]| last - end);
    (starts, less)
}

/// From where to where a column that starts at `top` is built while `handle` scrolls it: what is in
/// view, and half as much on either side. All that is scrolled takes `less` room than in the last
/// frame.
pub(super) fn view(handle: &ScrollHandle, window: &Window, top: f32, less: f32) -> [f32; 2] {
    let high = f32::from(handle.bounds().size.height);
    // Before the first frame nothing is measured: no more than a window is in view.
    let high = if high > 0.0 {
        high
    } else {
        f32::from(window.viewport_size().height)
    };
    // A turn of the wheel can go beyond either end, and so does the offset when there is less to
    // scroll through than before. Only when the area is laid out does it go back, which may
    // be the last frame for a while: what is built is what will be in view then.
    let most = f32::from(handle.max_offset().y) - less;
    let down = (-f32::from(handle.offset().y)).min(most).max(0.0);
    let from = down - top;
    [from - high * HALF, from + high + high * HALF]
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

/// Goes to the start of the column, over all of it, and says where that is and how high it is.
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
            column.high = f32::from(bounds.size.height);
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
    use super::{Heights, Piece, pieces, stacked};
    use firecraft_testkit::covers;
    use firecraft_testkit::property::config;
    use firecraft_testkit::property::proptest::prelude::*;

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

    #[test]
    fn columns_that_change_start_where_those_above_them_end() {
        covers!(UI: "UX-128");
        // Labels of 20 stand above both, and 10 between the first and the label of the second.
        let laid = [[20.0, 120.0], [150.0, 550.0]];
        assert_eq!(stacked(&laid, &[100.0, 400.0]), (vec![20.0, 150.0], 0.0));
        assert_eq!(stacked(&laid, &[100.0]), (vec![20.0], 430.0));
        assert_eq!(stacked(&laid, &[5.0, 700.0]), (vec![20.0, 55.0], -205.0));
        let three = stacked(&laid, &[100.0, 50.0, 10.0]);
        assert_eq!(three, (vec![20.0, 150.0, 230.0], 310.0));
        assert_eq!(stacked(&laid, &[]), (vec![], 530.0));
        // Nothing was laid out yet.
        assert_eq!(stacked(&[], &[100.0, 50.0]), (vec![0.0, 100.0], 0.0));
    }

    proptest! {
        #![proptest_config(config(256))]

        // What is found without a look at every item is what a walk through all of them finds,
        // however many are measured, and also after some are measured again. Quarters of a point
        // are added up exactly.
        #[test]
        fn what_is_in_view_is_found_as_by_a_walk(
            mut known in prop::collection::vec(prop::option::of(0_u8..200), 0..120),
            again in prop::collection::vec((0_usize..130, 0_u8..200), 0..20),
            (from, high) in (-200_i16..6_000, 0_i16..900),
            always in prop::collection::vec(0_usize..120, 0..5),
        ) {
            covers!(P: "FS-084");
            let quarters = |high: u8| f32::from(high) / 4.0;
            let mut heights = Heights::new(known.iter().map(|high| high.map(quarters)));
            for (at, high) in again {
                heights.set(at, quarters(high));
                if let Some(known) = known.get_mut(at) {
                    *known = Some(high);
                }
            }
            let high_of = |at: usize| known.get(at).copied().flatten().map_or(36.0, quarters);
            let from = f32::from(from);
            let view = [from, from + f32::from(high)];
            let found = heights.pieces(36.0, view, &always);
            for (piece, high) in &found {
                let is = match piece {
                    Piece::Item(at) => high_of(*at),
                    Piece::Room(room) => *room,
                };
                prop_assert_eq!(*high, is);
            }
            let found: Vec<Piece> = found.into_iter().map(|(piece, _)| piece).collect();
            prop_assert_eq!(found, pieces(known.len(), high_of, view, &always));
        }
    }
}
