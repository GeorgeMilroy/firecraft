//! Scroll bars, and an area with ordinary content that has one in each direction it needs.
//!
//! A bar is a pointer's tool: the keys scroll what the bar belongs to, so it is not a tab stop.
//! Assistive technology reads its place and can move it.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, DispatchPhase, ElementId, Entity, HitboxBehavior, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Orientation, Pixels, Point, Role,
    ScrollHandle, SharedString, Window, canvas, div, point, px, relative,
};

use super::{Look, reveal};
use crate::semantics::{Describe as _, States};
use crate::text::spoken;
use crate::theme::Theme;

/// The direction a bar scrolls in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Down,
    Across,
}

impl Axis {
    fn of(self, at: Point<Pixels>) -> f64 {
        f64::from(f32::from(match self {
            Self::Down => at.y,
            Self::Across => at.x,
        }))
    }

    fn start(self, bounds: &Bounds<Pixels>) -> f64 {
        self.of(bounds.origin)
    }

    fn length(self, bounds: &Bounds<Pixels>) -> f64 {
        f64::from(f32::from(match self {
            Self::Down => bounds.size.height,
            Self::Across => bounds.size.width,
        }))
    }
}

/// How much there is, how much of it is in view, and from where, in points. The numbers are
/// `f64` because a long table is further than an `f32` counts exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extent {
    pub offset: f64,
    pub view: f64,
    pub content: f64,
}

impl Extent {
    /// The furthest `offset`.
    #[must_use]
    pub fn most(&self) -> f64 {
        (self.content - self.view).max(0.0)
    }

    #[must_use]
    pub fn overflows(&self) -> bool {
        self.most() > 0.5
    }

    /// `offset` kept to what there is.
    #[must_use]
    pub fn clamp(&self, offset: f64) -> f64 {
        offset.clamp(0.0, self.most())
    }

    /// The length of the thumb on a track of `track` points, and how far it is along it.
    fn thumb(&self, track: f64, shortest: f64) -> (f64, f64) {
        if self.content <= 0.0 || track <= 0.0 {
            return (0.0, 0.0);
        }
        let length = (track * self.view / self.content).max(shortest).min(track);
        let most = self.most();
        let along = if most > 0.0 {
            (track - length) * (self.offset / most).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (length, along)
    }

    /// The offset at which the thumb is `along` the track.
    fn offset_at(&self, along: f64, track: f64, shortest: f64) -> f64 {
        let (length, _) = self.thumb(track, shortest);
        let room = track - length;
        if room <= 0.0 {
            return 0.0;
        }
        self.clamp(along / room * self.most())
    }
}

type Scrolled = Rc<dyn Fn(f64, &mut Window, &mut App)>;

/// A scroll bar as wide or as high as the element it is in. The view keeps the offset: the
/// listener is told where to scroll to.
#[derive(IntoElement)]
pub struct ScrollBar {
    id: ElementId,
    name: SharedString,
    axis: Axis,
    extent: Extent,
    look: Look,
    scrolled: Option<Scrolled>,
}

impl ScrollBar {
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        axis: Axis,
        extent: Extent,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            axis,
            extent,
            look: Look::default(),
            scrolled: None,
        }
    }

    /// Draws a state for the gallery.
    #[must_use]
    pub fn look(self, look: Look) -> Self {
        Self { look, ..self }
    }

    #[must_use]
    pub fn on_scroll(self, scrolled: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        Self {
            scrolled: Some(Rc::new(scrolled)),
            ..self
        }
    }
}

/// Where on the thumb it was taken hold of, while it is dragged.
type Held = Entity<Option<f64>>;

/// Follows the pointer: a press on the thumb drags it, a press beside it scrolls by a page.
fn track(axis: Axis, extent: Extent, shortest: f64, held: Held, scrolled: Scrolled) -> AnyElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            let length = axis.length(&bounds);
            let start = axis.start(&bounds);
            let (thumb, along) = extent.thumb(length, shortest);
            let (press, pressed) = (held.clone(), scrolled.clone());
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                cx.stop_propagation();
                let on = axis.of(event.position) - start - along;
                if (0.0..=thumb).contains(&on) {
                    press.update(cx, |held, cx| {
                        *held = Some(on);
                        cx.notify();
                    });
                } else {
                    let page = if on < 0.0 { -extent.view } else { extent.view };
                    pressed(extent.clamp(extent.offset + page), window, cx);
                }
            });
            let moving = held.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                if let Some(on) = *moving.read(cx) {
                    if !event.dragging() {
                        moving.update(cx, |held, _| *held = None);
                        return;
                    }
                    let along = axis.of(event.position) - start - on;
                    scrolled(extent.offset_at(along, length, shortest), window, cx);
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                if held.read(cx).is_some() {
                    held.update(cx, |held, cx| {
                        *held = None;
                        cx.notify();
                    });
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

impl RenderOnce for ScrollBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let c = theme.colors;
        let [wide, thin, shortest] = theme.widths.scroll_bar;
        let held: Held = window.use_keyed_state((self.id.clone(), "held"), cx, |_, _| None);
        let dragged = held.read(cx).is_some() || self.look == Look::Pressed;
        let (axis, extent) = (self.axis, self.extent);
        let down = axis == Axis::Down;
        let most = extent.most();
        let share = |part: f64| {
            if extent.content > 0.0 {
                part / extent.content
            } else {
                0.0
            }
        };
        // The shares of the track before and after the thumb. The thumb's shortest length is
        // kept by its own minimum, and the two shares give way.
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a share of 1 needs no more"
        )]
        let (before, after) = (
            share(extent.clamp(extent.offset)) as f32,
            share(most - extent.clamp(extent.offset)) as f32,
        );
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a share of 1 needs no more"
        )]
        let length = share(extent.view).min(1.0) as f32;
        let quiet = if dragged || self.look == Look::Hovered {
            c.text_muted
        } else {
            c.border_strong
        };
        let thumb = div()
            .flex_none()
            .rounded_full()
            .bg(quiet)
            .group_hover("scroll-bar", move |style| style.bg(c.text_muted))
            .map(|el| {
                if down {
                    el.w(px(thin)).h(relative(length)).min_h(px(shortest))
                } else {
                    el.h(px(thin)).w(relative(length)).min_w(px(shortest))
                }
            });
        let gap = |share: f32| {
            let mut gap = div().min_w_0().min_h_0();
            gap.style().flex_grow = Some(share);
            gap.style().flex_shrink = Some(1.0);
            gap.style().flex_basis = Some(px(0.0).into());
            gap
        };
        let step = extent.view.max(1.0);
        let page = |by: f64| {
            let scrolled = self.scrolled.clone();
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                if let Some(scrolled) = &scrolled {
                    scrolled(extent.clamp(extent.offset + by), window, cx);
                }
            }
        };
        div()
            .id(self.id)
            .semantics(Role::ScrollBar, spoken(&self.name), States::default())
            .aria_orientation(if down {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            })
            .aria_numeric_value(extent.clamp(extent.offset))
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(most)
            .aria_numeric_value_step(step)
            .on_a11y_action(gpui::AccessibleAction::Increment, page(step))
            .on_a11y_action(gpui::AccessibleAction::Decrement, page(-step))
            .group("scroll-bar")
            .relative()
            .flex()
            // The thumb runs along the outer edge of a bar that is as wide as a pointer target.
            .items_end()
            .map(|el| {
                if down {
                    el.flex_col().pr(theme.space.xxs).w(px(wide)).h_full()
                } else {
                    el.h(px(wide)).w_full().pb(theme.space.xxs)
                }
            })
            .child(gap(before))
            .child(thumb)
            .child(gap(after))
            .children(
                self.scrolled
                    .clone()
                    .map(|scrolled| track(axis, extent, f64::from(shortest), held, scrolled)),
            )
    }
}

/// An area that scrolls `content` in both directions, with a bar over its edge in each direction
/// in which the content does not fit.
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    names: [SharedString; 2],
    handle: Option<ScrollHandle>,
    down_only: bool,
    fits: bool,
    inset: Option<Pixels>,
    content: AnyElement,
}

impl ScrollArea {
    /// `names` are those of the bar down the side and of the bar along the bottom.
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        names: [SharedString; 2],
        content: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            names,
            handle: None,
            down_only: false,
            fits: false,
            inset: None,
            content: content.into_any_element(),
        }
    }

    /// Scrolls down alone, is as high as its content while there is room, and gives the content
    /// its own width.
    #[must_use]
    pub fn down_only(self) -> Self {
        Self {
            down_only: true,
            ..self
        }
    }

    /// Whether the content is known to fit, so that nothing is cut at the edges, such as a
    /// shadow around it. For one that scrolls [down only](Self::down_only).
    #[must_use]
    pub fn fits(self, fits: bool) -> Self {
        Self { fits, ..self }
    }

    /// Where there is a bar down the side, the content ends beside it and not below it, so that what
    /// is at its edge can be pressed. `inset` is what the content itself leaves free at that edge.
    #[must_use]
    pub fn beside_bar(self, inset: Pixels) -> Self {
        Self {
            inset: Some(inset),
            ..self
        }
    }

    /// Scrolls with `handle`, so that the view can scroll too.
    #[must_use]
    pub fn handle(self, handle: ScrollHandle) -> Self {
        Self {
            handle: Some(handle),
            ..self
        }
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let kept = window.use_keyed_state((self.id.clone(), "scroll"), cx, |_, _| Kept {
            handle: ScrollHandle::new(),
            most: Point::default(),
            before: reveal::Seen::default(),
            ring: None,
            shown_at: None,
        });
        let handle = self.handle.unwrap_or_else(|| kept.read(cx).handle.clone());
        // GPUI draws the window for each turn of the wheel over what may scroll, also when there is
        // nothing to scroll through. When the content outgrows the area, one more frame is drawn,
        // see [`Kept::settle`].
        let most = kept.read(cx).most;
        let scrolls = most.x.abs().max(most.y.abs()) > px(0.0);
        let bars: Vec<AnyElement> = [Axis::Down, Axis::Across]
            .into_iter()
            .zip(self.names)
            .filter(|(axis, _)| *axis == Axis::Down || !self.down_only)
            .filter_map(|(axis, name)| bar(axis, name, &handle))
            .collect();
        // Content that is narrower because of the bar is as high or higher: the bar stays.
        let has_bar = Extent {
            view: Axis::Down.length(&handle.bounds()),
            content: Axis::Down.length(&handle.bounds()) + Axis::Down.of(handle.max_offset()).abs(),
            offset: 0.0,
        }
        .overflows();
        let content = match self.inset {
            Some(inset) => {
                let room = (theme.widths.scroll_bar[0] - f32::from(inset)).max(0.0);
                let content = div().w_full().flex_none().child(self.content);
                content
                    .when(has_bar, |el| el.pr(px(room)))
                    .into_any_element()
            }
            None => self.content,
        };
        let (begun, measured) = (kept.clone(), handle.clone());
        let margin = f32::from(theme.space.l);
        let hidden = |prepaint: Prepaint| {
            canvas(move |_, window, cx| prepaint(window, cx), |_, (), _, _| ())
                .absolute()
                .size_0()
        };
        div()
            .relative()
            .min_h_0()
            .min_w_0()
            .map(|el| {
                if self.down_only {
                    el.w_full().flex_1().flex().flex_col()
                } else {
                    el.size_full()
                }
            })
            .child(hidden(Box::new(move |_, cx| {
                let before = reveal::begin(cx);
                begun.update(cx, |kept, _| kept.before = before);
            })))
            .child(
                div()
                    .id(self.id)
                    .map(|el| {
                        if self.down_only {
                            let el = el.w_full().flex_1().min_h_0().flex().flex_col();
                            match (self.fits, scrolls) {
                                (true, _) => el,
                                (false, true) => el.overflow_y_scroll(),
                                (false, false) => el.overflow_y_hidden(),
                            }
                        } else if scrolls {
                            el.size_full().overflow_scroll()
                        } else {
                            el.size_full().overflow_hidden()
                        }
                    })
                    .track_scroll(&handle)
                    .child(content),
            )
            .child(hidden(Box::new(move |window, cx| {
                let before = kept.update(cx, |kept, _| std::mem::take(&mut kept.before));
                let seen = reveal::end(before, cx);
                let by = kept.update(cx, |kept, _| kept.settle(&seen, &measured, margin, window));
                if seen.ring.is_some() {
                    reveal::moved(by, cx);
                }
            })))
            .children(bars)
    }
}

type Prepaint = Box<dyn FnOnce(&mut Window, &mut App)>;

/// What an area keeps from frame to frame.
struct Kept {
    handle: ScrollHandle,
    /// The furthest it could scroll in the last frame.
    most: Point<Pixels>,
    /// See [`reveal::begin`].
    before: reveal::Seen,
    /// Where the focus ring was in the content, so that the area scrolls to it when it moves
    /// and not again when the user scrolls away from it. That of a caret is kept while the focus
    /// is elsewhere, so that the text is where it was when the focus comes back.
    ring: Option<reveal::Ring>,
    /// The offset at which the last frame left the ring or the caret in view. When it is out of view
    /// at the same offset, the layout has moved it and not the user.
    shown_at: Option<Point<Pixels>>,
}

impl Kept {
    /// Scrolls to a ring that has moved, or to one that the layout took out of view, and asks for
    /// one more frame when the bars, which are drawn from what the last frame measured, or the
    /// offset are not right in this one. Says how far it scrolls.
    fn settle(
        &mut self,
        seen: &reveal::Seen,
        handle: &ScrollHandle,
        margin: f32,
        window: &Window,
    ) -> Point<Pixels> {
        let now = handle.offset();
        let view = handle.bounds();
        let in_content = seen.ring.map(|ring| {
            let along = |axis: Axis| {
                let from = axis.start(&ring.bounds) - axis.start(&view);
                px(narrow(from - axis.of(now)))
            };
            let at = point(along(Axis::Across), along(Axis::Down));
            let bounds = Bounds::new(at, ring.bounds.size);
            reveal::Ring { bounds, ..ring }
        });
        let mut again = self.most != handle.max_offset();
        self.most = handle.max_offset();
        let mut to = now;
        let mut wanted = seen.once;
        let scale = window.scale_factor();
        let moved = has_moved(self.ring, in_content, scale);
        // GPUI itself scrolls back when there is less to scroll through than before.
        let most = handle.max_offset();
        // While nothing in the area has the focus, the caret that was the last one there.
        let own = match seen.ring {
            Some(ring) => (!ring.inner).then_some(ring.bounds),
            None => self.ring.and_then(|ring| ring.asked).and_then(|last| {
                let mut resting = seen.resting.iter();
                resting.find(|it| it.0 == last.0).map(|it| it.1)
            }),
        };
        let kept = self.shown_at.is_some_and(|at| {
            let within = |axis: Axis| axis.of(at).clamp(-axis.of(most).abs(), 0.0);
            [Axis::Across, Axis::Down]
                .into_iter()
                .all(|axis| (within(axis) - axis.of(now)).abs() < 0.01)
        });
        let lost = kept && own.is_some_and(|ring| is_lost(&ring, &view, margin, scale));
        if moved {
            self.ring = in_content;
        }
        if moved || lost {
            let ring = seen.ring.map(|ring| {
                let whole = ring.whole.filter(|it| it.size.height <= view.size.height);
                whole.unwrap_or(ring.bounds)
            });
            wanted = wanted.or(ring).or(own);
        }
        let shown =
            seen.once.is_none() && own.is_some_and(|ring| moved || kept || is_within(&ring, &view));
        if let Some(wanted) = wanted {
            let by = |axis: Axis| {
                let (low, from) = (axis.start(&view), axis.start(&wanted));
                let (high, to) = (low + axis.length(&view), from + axis.length(&wanted));
                let most = axis.of(handle.max_offset()).abs();
                let moved = f64::from(reveal::shift(
                    narrow(from),
                    narrow(to),
                    narrow(low),
                    narrow(high),
                    margin,
                ));
                px(narrow((axis.of(now) + moved).clamp(-most, 0.0)))
            };
            to = point(by(Axis::Across), by(Axis::Down));
            if to != now {
                handle.set_offset(to);
                again = true;
            }
        }
        self.shown_at = shown.then_some(to);
        if again {
            window.on_next_frame(|window, _| window.refresh());
        }
        let by = |axis: Axis| px(narrow(axis.of(to) - axis.of(now)));
        point(by(Axis::Across), by(Axis::Down))
    }
}

/// Whether all of `bounds` lies in `view`.
fn is_within(bounds: &Bounds<Pixels>, view: &Bounds<Pixels>) -> bool {
    bounds.left() >= view.left()
        && bounds.right() <= view.right()
        && bounds.top() >= view.top()
        && bounds.bottom() <= view.bottom()
}

/// Whether a ring that was in `view` is out of it by more than rounding makes of it. In a view
/// that is too small for the ring and the `margin`, it is enough that its start is there.
fn is_lost(ring: &Bounds<Pixels>, view: &Bounds<Pixels>, margin: f32, scale: f32) -> bool {
    let (margin, room) = (f64::from(margin), f64::from(PIXELS / scale));
    [Axis::Across, Axis::Down].into_iter().any(|axis| {
        let from = axis.start(ring) - axis.start(view);
        let over = from + axis.length(ring) - axis.length(view);
        from < -room || (over > room && from > margin + room)
    })
}

/// Where something is in the content is only known to about two pixels of the screen: the content
/// is placed at whole ones, in the area and in each area around it, and the offsets are not whole.
const PIXELS: f32 = 2.1;

/// Whether another ring is to be seen than before, or the same caret was asked for again. The
/// caret of a text in this area is still the one before when the focus has been elsewhere.
fn has_moved(before: Option<reveal::Ring>, now: Option<reveal::Ring>, scale: f32) -> bool {
    let (before, now) = match (before, now) {
        (Some(before), Some(now)) => (before, now),
        (Some(before), None) => return before.asked.is_none() || before.inner,
        (None, now) => return now.is_some(),
    };
    if before.asked.is_some() || now.asked.is_some() {
        return before.asked != now.asked;
    }
    let (before, now) = (before.bounds, now.bounds);
    let ends = [
        (before.left(), now.left()),
        (before.top(), now.top()),
        (before.right(), now.right()),
        (before.bottom(), now.bottom()),
    ];
    ends.iter()
        .any(|(before, now)| (f32::from(*before) - f32::from(*now)).abs() * scale > PIXELS)
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "a place in the window, which the toolkit counts in f32"
)]
fn narrow(number: f64) -> f32 {
    number as f32
}

fn bar(axis: Axis, name: SharedString, handle: &ScrollHandle) -> Option<AnyElement> {
    let (offset, most) = (handle.offset(), handle.max_offset());
    let view = axis.length(&handle.bounds());
    let extent = Extent {
        offset: -axis.of(offset),
        view,
        content: view + axis.of(most).abs(),
    };
    if !extent.overflows() {
        return None;
    }
    let handle = handle.clone();
    let bar = ScrollBar::new(
        match axis {
            Axis::Down => "down",
            Axis::Across => "across",
        },
        name,
        axis,
        extent,
    )
    .on_scroll(move |to, window, _| {
        let to = px(narrow(-to));
        let now = handle.offset();
        handle.set_offset(match axis {
            Axis::Down => point(now.x, to),
            Axis::Across => point(to, now.y),
        });
        window.refresh();
    });
    let place = div().absolute().right_0().bottom_0();
    Some(
        match axis {
            Axis::Down => place.top_0().child(bar),
            Axis::Across => place.left_0().child(bar),
        }
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::Extent;
    use firecraft_testkit::covers;

    #[test]
    fn the_thumb_and_the_offset_agree() {
        covers!(UI: "UX-085");
        let extent = Extent {
            offset: 300.0,
            view: 100.0,
            content: 1_000.0,
        };
        let (length, along) = extent.thumb(200.0, 28.0);
        assert!((length - 28.0).abs() < 1e-9);
        assert!((extent.offset_at(along, 200.0, 28.0) - 300.0).abs() < 1e-9);
        assert!((extent.offset_at(1e9, 200.0, 28.0) - 900.0).abs() < 1e-9);
        assert!((extent.offset_at(-5.0, 200.0, 28.0)).abs() < 1e-9);
        assert!(
            !Extent {
                offset: 0.0,
                view: 10.0,
                content: 10.0
            }
            .overflows()
        );
        assert_eq!(Extent::default().thumb(0.0, 28.0), (0.0, 0.0));
    }
}
