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
//! the dialog closed,
//! since that would lead away from its question. The others wait. The time of a toast runs from
//! when it was first seen, so one that came while a dialog was open is there for all of it.
//!
//! The pointer uses a toast without moving the focus, which stays on what the user works with: a
//! toast lies above an open dialog, and a press on it must not take the focus out of the dialog
//! (UX-121). Tab reaches its buttons when no dialog is open.

use std::rc::Rc;
use std::time::Duration;

use firecraft_engine::settings::ToastPosition;
use gpui::accesskit::Live;
use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, App, Context, EventEmitter, FocusHandle, IntoElement, Role,
    SharedString, Window, anchored, deferred, div, px,
};

use super::button::{Button, Height};
use super::tag::Tone;
use super::{dialog, popup};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, spoken};
use crate::theme::Theme;

/// The most toasts shown at once; older ones that would have gone by themselves make room. While
/// none of the older ones would, there are more.
const MOST: usize = 4;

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

/// A toast that is there.
struct Shown {
    id: ToastId,
    toast: Toast,
    /// How long ago it was first drawn; none while it waits for a dialog to close.
    seen: Option<Age>,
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
        let stays = toast.stays();
        self.shown.push(Shown {
            id,
            toast,
            seen: None,
        });
        if self.shown.len() > MOST
            && let Some(oldest) = self
                .shown
                .iter()
                .position(|shown| shown.seen.is_some() && !shown.toast.stays())
        {
            self.shown.remove(oldest);
        }
        if !stays {
            self.wait(id, self.manner.stays, window, cx);
        }
        cx.notify();
        id
    }

    /// How much of the time of `id` is left.
    fn left(&self, id: ToastId, cx: &Context<Self>) -> Duration {
        let shown = self.shown.iter().find(|shown| shown.id == id);
        shown.map_or(Duration::ZERO, |shown| {
            let gone = shown.seen.as_ref().map(|seen| seen(cx));
            self.manner.stays.saturating_sub(gone.unwrap_or_default())
        })
    }

    fn wait(&self, id: ToastId, time: Duration, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(time).await;
            // The window may have closed in the meantime.
            let _ = this.update_in(cx, |this, window, cx| {
                let used = this.hovered.is_some() || this.focus.contains_focused(window, cx);
                let left = this.left(id, cx);
                if used {
                    this.wait(id, this.manner.stays, window, cx);
                } else if left > Duration::ZERO {
                    this.wait(id, left, window, cx);
                } else {
                    this.dismiss(id, cx);
                }
            });
        })
        .detach();
    }

    pub fn dismiss(&mut self, id: ToastId, cx: &mut Context<Self>) {
        self.shown.retain(|shown| shown.id != id);
        if self.hovered == Some(id) {
            self.hovered = None;
        }
        cx.notify();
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
            .occlude()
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
        let over_dialog = !self.in_place && dialog::is_open(window, cx);
        let now = cx.background_executor().now();
        let is_drawn = |toast: &Toast| !over_dialog || toast.tone == Tone::Danger;
        for shown in self.shown.iter_mut().filter(|it| is_drawn(&it.toast)) {
            shown.seen.get_or_insert_with(|| {
                Rc::new(move |cx: &App| {
                    let later = cx.background_executor().now();
                    later.saturating_duration_since(now)
                })
            });
        }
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
            return div().into_any_element();
        }
        let stack = div()
            .id("toasts")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .items_end()
            .gap(theme.space.s)
            .children(cards);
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
        deferred(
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
                    .child(
                        stack
                            .w_full()
                            .when(!narrow, |el| el.max_w(px(theme.widths.toast)))
                            .when(over_dialog, |el| el.max_h(highest).overflow_y_scroll()),
                    ),
            ),
        )
        .with_priority(popup::TOAST)
        .into_any_element()
    }
}
