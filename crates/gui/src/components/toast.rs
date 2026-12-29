//! Toasts: what happened away from the focus, in the corner of the window, announced to
//! assistive technology (UX-127).
//!
//! A toast goes by itself after a while unless it says that something went wrong or offers an
//! action: those stay until the user dismisses them (UX-130). None goes while the pointer is
//! over them or the focus is in them. The user chooses the corner, the while, and whether a
//! success that offers nothing to do is said at all ([`Manner`], UX-353).
//!
//! While a dialog is open no toast covers its answers. What went wrong is said at the top of the
//! window, in a narrow one just above the actions of the dialog, and offers nothing to do until
//! the dialog closed, since that would lead away from its question. The others wait, and their time
//! runs only while they are shown: one that a dialog hides has the rest of it afterwards, and one
//! that came meanwhile all of it.
//!
//! The pointer uses a toast without moving the focus, which stays on what the user works with: a
//! toast lies above an open dialog, and a press on it must not take the focus out of the dialog
//! (UX-121). Tab reaches its buttons when no dialog is open.
//!
//! At the bottom of the window a toast stands above the lines at the foot of what is shown, which
//! are marked with [`clear_of_toasts`]: one that offers Undo stays until it is dismissed, and what
//! it lies on takes no press until then (UX-353). Where there is no room for all of them they
//! scroll, the newest in view first.

use std::rc::Rc;
use std::time::Duration;

use firecraft_engine::settings::ToastPosition;
use firecraft_i18n::tr;
use gpui::accesskit::Live;
use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, App, Bounds, Context, EventEmitter, FocusHandle, Global,
    IntoElement, Pixels, Role, ScrollHandle, SharedString, Task, Window, anchored, canvas,
    deferred, div, px,
};

use super::button::{Button, Height};
use super::scroll::ScrollArea;
use super::tag::Tone;
use super::{dialog, popup};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, spoken};
use crate::theme::Theme;

/// The most toasts shown at once; older ones that would have gone by themselves make room. While
/// none of the older ones would, there are more.
const MOST: usize = 4;

/// The share of the window that toasts have at least, however high the lines at the foot are.
const LEAST: f32 = 1.0 / 3.0;

/// Where the lines at the foot of what is shown are in the frame that is laid out now.
#[derive(Default)]
struct Feet {
    lines: Vec<Bounds<Pixels>>,
    /// Where the status bar begins, on which those at the bottom stand.
    ground: Option<Pixels>,
}

impl Global for Feet {}

impl Feet {
    /// How far down the lines begin that stand one on another on the status bar, or at the edge of
    /// a window of this height. Those of a pane above another one are not at the bottom.
    fn top(mut self, height: Pixels) -> Option<Pixels> {
        let ground = self.ground.unwrap_or(height);
        self.lines
            .sort_by_key(|line| std::cmp::Reverse(line.bottom()));
        let top = self.lines.into_iter().fold(ground, |top, line| {
            // Two of them share the edge between them.
            if px(f32::from(line.bottom()) + 1.0) >= top {
                top.min(line.top())
            } else {
                top
            }
        });
        (top < ground).then_some(top)
    }
}

/// Marks the line that it is put in, at the foot of what is shown: no toast covers it.
pub fn clear_of_toasts() -> impl IntoElement {
    marking(|feet, bounds| feet.lines.push(bounds))
}

/// Marks the status bar, on which the lines stand that are at the bottom of the window.
pub fn ground_of_toasts() -> impl IntoElement {
    marking(|feet, bounds| feet.ground = Some(bounds.top()))
}

fn marking(mark: impl FnOnce(&mut Feet, Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| mark(cx.default_global::<Feet>(), bounds),
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

/// What a toast says.
#[derive(Clone, Debug)]
pub struct Toast {
    tone: Tone,
    text: SharedString,
    action: Option<SharedString>,
}

impl Toast {
    #[must_use]
    pub fn new(tone: Tone, text: impl Into<SharedString>) -> Self {
        Self {
            tone,
            text: text.into(),
            action: None,
        }
    }

    /// Offers something to do about it, such as **Undo**.
    #[must_use]
    pub fn action(mut self, label: impl Into<SharedString>) -> Self {
        self.action = Some(label.into());
        self
    }

    fn stays(&self) -> bool {
        self.action.is_some() || self.tone == Tone::Danger
    }
}

/// How toasts are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manner {
    pub corner: ToastPosition,
    /// Whether they are at the bottom over the whole width instead, as in a narrow window.
    pub narrow: bool,
    /// How long one stays that offers no action.
    pub stays: Duration,
    /// Whether a success is said that offers no action.
    pub successes: bool,
}

/// Names a toast, in the order they were shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToastId(u64);

/// The action of this toast was used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Acted(pub ToastId);

/// How long ago something was.
type Age = Rc<dyn Fn(&App) -> Duration>;

/// How long ago now is, whenever it is asked.
fn age(cx: &App) -> Age {
    let now = cx.background_executor().now();
    Rc::new(move |cx: &App| {
        let later = cx.background_executor().now();
        later.saturating_duration_since(now)
    })
}

/// Whether `toast` is shown while a dialog is open or not: what went wrong always is.
fn is_drawn(toast: &Toast, over_dialog: bool) -> bool {
    !over_dialog || toast.tone == Tone::Danger
}

/// A toast that is there.
struct Shown {
    id: ToastId,
    toast: Toast,
    /// Since when it is drawn; none while it waits for a dialog to close.
    since: Option<Age>,
    /// How long it was drawn before that.
    spent: Duration,
    /// Takes it away once its time is over. None while it is not drawn, and for one that stays.
    timer: Option<Task<()>>,
}

/// The toasts of a window. The view keeps one and draws it last.
pub struct Toasts {
    dismiss: SharedString,
    shown: Vec<Shown>,
    next: u64,
    /// The one under the pointer.
    hovered: Option<ToastId>,
    in_place: bool,
    manner: Manner,
    /// Where the lines at the foot of what is shown began when they were last drawn.
    foot: Option<Pixels>,
    /// How high all of them were together when they were last drawn.
    tall: Pixels,
    /// How far they are scrolled, and how far those are that a dialog leaves in view.
    scroll: ScrollHandle,
    over_dialog: ScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<Acted> for Toasts {}

impl Toasts {
    /// `dismiss` names the button that takes a toast away.
    pub fn new(dismiss: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            dismiss: dismiss.into(),
            shown: Vec::new(),
            next: 0,
            hovered: None,
            in_place: false,
            manner: Manner {
                corner: ToastPosition::default(),
                narrow: false,
                stays: Theme::of(cx).toast_stays,
                successes: true,
            },
            foot: None,
            tall: Pixels::ZERO,
            scroll: ScrollHandle::new(),
            over_dialog: ScrollHandle::new(),
            focus: cx.focus_handle(),
        }
    }

    /// Draws the toasts where the element is, for the gallery.
    #[must_use]
    pub fn in_place(mut self) -> Self {
        self.in_place = true;
        self
    }

    pub fn set_manner(&mut self, manner: Manner, cx: &mut Context<Self>) {
        if self.manner != manner {
            self.manner = manner;
            cx.notify();
        }
    }

    /// Shows `toast`, unless it tells a success the user does not want told.
    pub fn show(&mut self, toast: Toast, window: &Window, cx: &mut Context<Self>) -> ToastId {
        let id = ToastId(self.next);
        self.next = self.next.saturating_add(1);
        if !self.manner.successes && toast.tone == Tone::Success && toast.action.is_none() {
            return id;
        }
        self.shown.push(Shown {
            id,
            toast,
            since: None,
            spent: Duration::ZERO,
            timer: None,
        });
        if self.shown.len() > MOST
            && let Some(oldest) = self
                .shown
                .iter()
                .position(|shown| shown.since.is_some() && !shown.toast.stays())
        {
            self.shown.remove(oldest);
        }
        self.count(self.waits(window, cx), window, cx);
        // One who went back to an earlier one, and uses it, keeps it in view.
        if self.hovered.is_none() && !self.focus.contains_focused(window, cx) {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
        id
    }

    /// How much of the time of `id` is left.
    fn left(&self, id: ToastId, cx: &Context<Self>) -> Duration {
        let shown = self.shown.iter().find(|shown| shown.id == id);
        shown.map_or(Duration::ZERO, |shown| {
            let now = shown.since.as_ref().map(|since| since(cx));
            let seen = shown.spent.saturating_add(now.unwrap_or_default());
            self.manner.stays.saturating_sub(seen)
        })
    }

    /// Whether a dialog is open, for which most of them wait.
    fn waits(&self, window: &Window, cx: &App) -> bool {
        !self.in_place && dialog::is_open(window, cx)
    }

    /// Counts the time of those that are drawn now, and stops that of those that are not.
    fn count(&mut self, over_dialog: bool, window: &Window, cx: &mut Context<Self>) {
        let mut begun = Vec::new();
        for shown in &mut self.shown {
            let drawn = is_drawn(&shown.toast, over_dialog);
            if drawn && shown.since.is_none() {
                shown.since = Some(age(cx));
                begun.extend((!shown.toast.stays()).then_some(shown.id));
            } else if !drawn && let Some(since) = shown.since.take() {
                shown.spent = shown.spent.saturating_add(since(cx));
                shown.timer = None;
            }
        }
        for id in begun {
            self.wait(id, self.left(id, cx), window, cx);
        }
    }

    /// Takes `id` away after `time`, unless it is used then: it has all its time again after that.
    fn wait(&mut self, id: ToastId, time: Duration, window: &Window, cx: &mut Context<Self>) {
        let timer = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(time).await;
            // The window may have closed in the meantime.
            let _ = this.update_in(cx, |this, window, cx| {
                let used = this.hovered.is_some() || this.focus.contains_focused(window, cx);
                if used && let Some(shown) = this.shown.iter_mut().find(|it| it.id == id) {
                    shown.spent = Duration::ZERO;
                    shown.since = Some(age(cx));
                }
                let left = this.left(id, cx);
                if left > Duration::ZERO {
                    this.wait(id, left, window, cx);
                } else {
                    this.dismiss(id, cx);
                }
            });
        });
        if let Some(shown) = self.shown.iter_mut().find(|shown| shown.id == id) {
            shown.timer = Some(timer);
        }
    }

    pub fn dismiss(&mut self, id: ToastId, cx: &mut Context<Self>) {
        self.shown.retain(|shown| shown.id != id);
        if self.hovered == Some(id) {
            self.hovered = None;
        }
        cx.notify();
    }

    /// Takes in where the lines at the foot are, once those of this frame are laid out.
    fn stand_clear(cx: &Context<Self>) -> impl IntoElement + use<> {
        let toasts = cx.weak_entity();
        canvas(
            move |_, window, cx| {
                let feet = std::mem::take(cx.default_global::<Feet>());
                let foot = feet.top(window.viewport_size().height);
                let _ = toasts.update(cx, |toasts, cx| {
                    if toasts.foot != foot {
                        toasts.foot = foot;
                        // Only a toast that is there has to be drawn again.
                        if !toasts.shown.is_empty() {
                            window.defer(cx, |window, _| window.refresh());
                        }
                    }
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
    }

    /// Takes in how high all toasts are together, whatever room they have.
    fn measure(cx: &Context<Self>) -> impl IntoElement + use<> {
        let toasts = cx.weak_entity();
        canvas(
            move |bounds, window, cx| {
                let tall = bounds.size.height;
                let _ = toasts.update(cx, |toasts, cx| {
                    if toasts.tall != tall {
                        toasts.tall = tall;
                        window.defer(cx, |window, _| window.refresh());
                    }
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// Whether the newest one is in view, or was when they were last drawn.
    fn is_at_end(&self) -> bool {
        let most = f32::from(self.scroll.max_offset().y);
        f32::from(self.scroll.offset().y) <= 1.0 - most
    }

    fn card(
        &self,
        id: ToastId,
        toast: &Toast,
        over_dialog: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = theme.colors;
        let (mark, _) = toast.tone.colors(&c);
        let urgent = toast.tone == Tone::Danger;
        let icon = toast.tone.icon().unwrap_or(Icon::Bell);
        div()
            .id(("toast", id.0))
            .semantics(
                if urgent { Role::Alert } else { Role::Status },
                spoken(&toast.text),
                States {
                    live: Some(if urgent {
                        Live::Assertive
                    } else {
                        Live::Polite
                    }),
                    ..States::default()
                },
            )
            // The wheel over a card scrolls the toasts that it is one of.
            .block_mouse_except_scroll()
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .on_hover(cx.listener(move |this, over: &bool, _, _| {
                if *over {
                    this.hovered = Some(id);
                } else if this.hovered == Some(id) {
                    this.hovered = None;
                }
            }))
            .w_full()
            .when(!self.manner.narrow, |el| el.max_w(px(theme.widths.toast)))
            .flex()
            .items_start()
            .gap(theme.space.m)
            .p(theme.space.m)
            .rounded(theme.radius_card)
            .bg(c.raised)
            .border(theme.hairline)
            .border_color(c.border)
            .shadow(theme.popover_shadow())
            .child(
                div()
                    .pt(theme.space.xs)
                    .child(icon.draw(theme.icon_s, mark)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(theme.space.s)
                    .child(
                        div()
                            .w_full()
                            .pt(theme.space.xxs)
                            .typeset(Type::Small, theme)
                            .text_color(c.text)
                            .child(inert_lines(&toast.text)),
                    )
                    .children(toast.action.clone().filter(|_| !over_dialog).map(|label| {
                        Button::new("action", label)
                            .height(Height::Compact)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dismiss(id, cx);
                                cx.emit(Acted(id));
                            }))
                    })),
            )
            .child(
                Button::icon_only("dismiss", Icon::X, self.dismiss.clone())
                    .repeats()
                    .height(Height::Compact)
                    .on_click(cx.listener(move |this, _, _, cx| this.dismiss(id, cx))),
            )
            .with_animation(
                ("toast-shown", id.0),
                Animation::new(theme.motion_panel),
                gpui::Styled::opacity,
            )
    }
}

impl Render for Toasts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        let over_dialog = self.waits(window, cx);
        self.count(over_dialog, window, cx);
        let is_drawn = |toast: &Toast| is_drawn(toast, over_dialog);
        // What is not drawn is not told that the pointer left it.
        let hides = |shown: &Shown| Some(shown.id) == self.hovered && !is_drawn(&shown.toast);
        if self.shown.iter().any(hides) {
            self.hovered = None;
        }
        let cards: Vec<_> = self
            .shown
            .iter()
            .filter(|shown| is_drawn(&shown.toast))
            .map(|shown| self.card(shown.id, &shown.toast, over_dialog, &theme, cx))
            .collect();
        if cards.is_empty() {
            return Self::stand_clear(cx).into_any_element();
        }
        let mut stack = div()
            .id("toasts")
            .track_focus(&self.focus)
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .items_end()
            .gap(theme.space.s)
            .children(cards)
            .child(Self::measure(cx));
        if self.in_place {
            return stack.w_full().into_any_element();
        }
        let size = window.viewport_size();
        let (narrow, corner) = (self.manner.narrow, self.manner.corner);
        let left = matches!(corner, ToastPosition::TopLeft | ToastPosition::BottomLeft);
        let at_top = matches!(corner, ToastPosition::TopLeft | ToastPosition::TopRight);
        let top = (at_top || over_dialog) && !narrow;
        // Until the dialog was drawn, its actions are at least below the upper third.
        let third = f32::from(size.height) / 3.0;
        let foot = dialog::foot(window, cx).map_or(third, f32::from);
        let margins = f32::from(theme.space.l) + f32::from(theme.space.s);
        let highest = px((foot - margins).max(0.0));
        let below = f32::from(size.height) - foot + f32::from(theme.space.s);
        let lines = self.foot.filter(|_| !top && !over_dialog);
        let edge = f32::from(theme.space.l);
        let lines = lines.map_or(edge, |foot| {
            let above = f32::from(size.height) - f32::from(foot) + f32::from(theme.space.s);
            let most = f32::from(size.height) * (1.0 - LEAST) - edge;
            above.min(most).max(edge)
        });
        let highest = if over_dialog {
            highest
        } else {
            px((f32::from(size.height) - edge - lines).max(0.0))
        };
        let scroll = if over_dialog {
            &self.over_dialog
        } else {
            &self.scroll
        };
        // The bar lies beside the cards, and not on what takes them away.
        if self.tall > highest {
            stack = stack.pr(px(theme.widths.scroll_bar[0]));
        }
        if !over_dialog && self.is_at_end() {
            scroll.scroll_to_bottom();
        }
        let layer = deferred(
            anchored().position(gpui::Point::default()).child(
                div()
                    .w(size.width)
                    .h(size.height)
                    .flex()
                    .map(|el| {
                        if top {
                            el.items_start()
                        } else {
                            el.items_end()
                        }
                    })
                    .map(|el| {
                        if left || narrow {
                            el.justify_start()
                        } else {
                            el.justify_end()
                        }
                    })
                    .p(theme.space.l)
                    // In a narrow window a dialog takes all of it: its question is at the top.
                    .when(over_dialog && !top, |el| el.pb(px(below)))
                    .when(!over_dialog, |el| el.pb(px(lines)))
                    .child(
                        div()
                            .id("room-for-toasts")
                            .w_full()
                            .when(!narrow, |el| el.max_w(px(theme.widths.toast)))
                            .max_h(highest)
                            .flex()
                            .flex_col()
                            // What lies behind is not scrolled from here.
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(
                                ScrollArea::new(
                                    "scrolled-toasts",
                                    [tr!("Notices").into(), tr!("Notices, across").into()],
                                    stack.w_full(),
                                )
                                .handle(scroll.clone())
                                .fits(!over_dialog && self.tall <= highest)
                                .down_only(),
                            ),
                    ),
            ),
        )
        .with_priority(popup::TOAST);
        div()
            .absolute()
            .child(Self::stand_clear(cx))
            .child(layer)
            .into_any_element()
    }
}

#[cfg(test)]
mod toasts_at_the_bottom {
    use firecraft_testkit::covers;
    use gpui::{point, size};

    use super::*;

    /// Lines that are as wide as a pane, from `top` to `bottom`.
    fn feet(lines: &[(f32, f32)]) -> Feet {
        let wide = 100.0;
        let line = |(top, bottom): &(f32, f32)| {
            Bounds::new(point(px(0.0), px(*top)), size(px(wide), px(bottom - top)))
        };
        let ground = 772.0;
        Feet {
            lines: lines.iter().map(line).collect(),
            ground: Some(px(ground)),
        }
    }

    #[test]
    fn stand_above_the_lines_that_are_together_at_the_foot() {
        covers!(UI: "UX-353");
        let high = 800.0;
        let top = |lines: &[(f32, f32)]| feet(lines).top(px(high)).map(f32::from);
        assert_eq!(top(&[]), None);
        assert_eq!(top(&[(740.0, 772.0)]), Some(740.0));
        // One stands on another; in two panes side by side the higher one counts.
        assert_eq!(top(&[(710.0, 740.0), (740.0, 772.0)]), Some(710.0));
        assert_eq!(top(&[(740.0, 772.0), (700.0, 772.0)]), Some(700.0));
        // That of the pane above is not at the bottom, whether the one below has a foot or not.
        assert_eq!(top(&[(420.0, 450.0), (740.0, 772.0)]), Some(740.0));
        assert_eq!(top(&[(600.0, 632.0)]), None);
    }
}
