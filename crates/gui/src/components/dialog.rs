//! Dialogs: a card over the view, which waits behind it.
//!
//! While a dialog is open Tab goes round inside it, Escape asks to close it, and nothing behind
//! it takes the pointer. After each frame the focus is looked for, and brought back when it is
//! anywhere but in the topmost dialog of the window, whatever moved it; so what a dialog opens, a
//! menu or a list, is drawn as part of its content. When it closes, the focus goes back to what had it before (UX-121). It
//! never closes by itself (UX-130), nor by a press beside it, which could lose what was entered.

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, Global, IntoElement, KeyDownEvent, Role, ScrollHandle, SharedString,
    Subscription, WeakFocusHandle, Window, WindowId, anchored, deferred, div, px,
};

use super::popup::{self, Opener};
use super::tag::Tone;
use super::{is_ringed, ring};
use crate::keys::{FocusNext, FocusPrevious};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, spoken};
use crate::theme::Theme;

/// The most tab stops looked at for the next one inside the dialog.
const MOST_STOPS: usize = 10_000;

/// The user asked to close the dialog, with Escape. The view decides: it calls
/// [`Dialog::close`] and drops the dialog, or keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dismissed;

/// The dialogs that are open, in the order they were opened.
#[derive(Default)]
struct Opened(Vec<(WindowId, WeakFocusHandle)>);

impl Global for Opened {}

impl Opened {
    /// Forgets the dialog with this focus, and those that are gone.
    fn forget(&mut self, gone: &FocusHandle) {
        self.0
            .retain(|(_, focus)| focus.upgrade().is_some_and(|focus| focus != *gone));
    }
}

/// Brings the focus back into the topmost dialog of the window when it is on something else that
/// is drawn, or on nothing. The focus of what is not drawn yet is looked at after the next frame.
fn hold_focus(window: &mut Window, cx: &mut App) {
    let here = window.window_handle().window_id();
    let top = cx
        .default_global::<Opened>()
        .0
        .iter()
        .rev()
        .find_map(|(at, focus)| {
            focus
                .upgrade()
                .filter(|focus| *at == here && focus.is_rendered(window))
        });
    let Some(top) = top else { return };
    let outside = window
        .focused(cx)
        .is_none_or(|now| now.is_rendered(window) && !top.contains(&now, window));
    if outside {
        window.focus(&top, cx);
    }
}

/// An open dialog. The view that opens it keeps it and draws [`layer`] with its content.
pub struct Dialog {
    title: SharedString,
    text: SharedString,
    tone: Tone,
    focus: FocusHandle,
    opener: Opener,
    scroll: ScrollHandle,
    _lost: Option<Subscription>,
}

impl EventEmitter<Dismissed> for Dialog {}

impl Dialog {
    /// Opens a dialog and moves the focus to it. `text` says below the title what it is about,
    /// and is read with it.
    pub fn open(
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let opener = Opener::remember(window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let opened = (window.window_handle().window_id(), focus.downgrade());
        cx.default_global::<Opened>().0.push(opened);
        // When the control that has the focus goes away, the focus stays in the dialog.
        let lost = cx.on_focus_lost(window, |this, window, cx| {
            window.focus(&this.focus, cx);
        });
        Self {
            title: title.into(),
            text: text.into(),
            tone: Tone::Neutral,
            focus,
            opener,
            scroll: ScrollHandle::new(),
            _lost: Some(lost),
        }
    }

    /// A dialog that is only shown, for the gallery: it does not take the focus. It is drawn
    /// with [`Layer::in_place`].
    pub fn specimen(
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            tone: Tone::Neutral,
            focus: cx.focus_handle(),
            opener: Opener::default(),
            scroll: ScrollHandle::new(),
            _lost: None,
        }
    }

    /// Marks what the dialog is about with an icon: [`Tone::Danger`] before something is deleted.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Gives the focus back to what had it before the dialog opened. The view drops the dialog.
    pub fn close(&mut self, window: &mut Window, cx: &mut App) {
        cx.default_global::<Opened>().forget(&self.focus);
        self.opener.give_back(window, cx);
    }

    fn walk(&self, forward: bool, window: &mut Window, cx: &mut App) {
        let start = window.focused(cx);
        for _ in 0..MOST_STOPS {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            let now = window.focused(cx);
            let inside = now
                .as_ref()
                .is_some_and(|now| *now != self.focus && self.focus.contains(now, window));
            if inside {
                return;
            }
            if now == start || now.is_none() {
                break;
            }
        }
        window.focus(&self.focus, cx);
    }
}

impl Focusable for Dialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Draws an open dialog over the whole window: its title and text, `content`, and `actions` at
/// its foot, the main one last.
pub fn layer(
    dialog: &Entity<Dialog>,
    content: Option<AnyElement>,
    actions: Vec<AnyElement>,
) -> Layer {
    Layer {
        dialog: dialog.clone(),
        content,
        actions,
        in_place: false,
    }
}

/// See [`layer`].
#[derive(IntoElement)]
pub struct Layer {
    dialog: Entity<Dialog>,
    content: Option<AnyElement>,
    actions: Vec<AnyElement>,
    in_place: bool,
}

impl Layer {
    /// Draws the card where the element is, with no backdrop, for the gallery.
    #[must_use]
    pub fn in_place(self) -> Self {
        Self {
            in_place: true,
            ..self
        }
    }
}

impl RenderOnce for Layer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if !self.in_place {
            window.defer(cx, hold_focus);
        }
        let theme = Theme::of(cx);
        let c = theme.colors;
        let state = self.dialog.read(cx);
        let ringed = is_ringed(&state.focus, super::Look::Live, window);
        let (mark, _) = state.tone.colors(&c);
        let window_size = window.viewport_size();
        let margin = f32::from(theme.space.l);
        let widest = f32::from(window_size.width) - 2.0 * margin;
        let highest = f32::from(window_size.height) - 2.0 * margin;
        let next = self.dialog.clone();
        let previous = self.dialog.clone();
        let escape = self.dialog.clone();
        let id = ElementId::from(("dialog", self.dialog.entity_id()));
        let card = div()
            .id(id.clone())
            .semantics(
                if state.tone == Tone::Danger {
                    Role::AlertDialog
                } else {
                    Role::Dialog
                },
                spoken(&state.title),
                States {
                    modal: !self.in_place,
                    ..States::default()
                },
            )
            .when(!state.text.is_empty(), |el| {
                el.described(state.text.clone())
            })
            .track_focus(&state.focus)
            .when(!self.in_place, |el| {
                el.on_action(move |_: &FocusNext, window, cx| {
                    next.update(cx, |dialog, cx| dialog.walk(true, window, cx));
                })
                .on_action(move |_: &FocusPrevious, window, cx| {
                    previous.update(cx, |dialog, cx| dialog.walk(false, window, cx));
                })
                .on_key_down(move |event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        escape.update(cx, |_, cx| cx.emit(Dismissed));
                    }
                })
            })
            .occlude()
            .relative()
            .flex()
            .flex_col()
            .w(px(theme.widths.dialog.min(widest)))
            .max_w_full()
            .max_h(px(highest))
            .rounded(theme.radius_card)
            .bg(c.raised)
            .border(theme.hairline)
            .border_color(c.border)
            .shadow(theme.dialog_shadow())
            .text_color(c.text)
            .child(
                div()
                    .id("body")
                    .flex()
                    .flex_col()
                    .gap(theme.space.l)
                    .flex_1()
                    .min_h_0()
                    .p(theme.space.xl)
                    .overflow_y_scroll()
                    .track_scroll(&state.scroll)
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(theme.space.m)
                            .children(state.tone.icon().map(|icon| {
                                div()
                                    .flex_none()
                                    .pt(theme.space.xxs)
                                    .child(icon.draw(theme.icon_l, mark))
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(theme.space.s)
                                    .child(
                                        div()
                                            .typeset(Type::Title, &theme)
                                            .child(inert_lines(&state.title)),
                                    )
                                    .when(!state.text.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .typeset(Type::Small, &theme)
                                                .text_color(c.text_secondary)
                                                .child(inert_lines(&state.text)),
                                        )
                                    }),
                            ),
                    )
                    .children(self.content),
            )
            .when(!self.actions.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(theme.space.s)
                        .px(theme.space.xl)
                        .py(theme.space.l)
                        .border_t(theme.hairline)
                        .border_color(c.border)
                        .children(self.actions),
                )
            })
            .when(ringed, |el| el.child(ring(&theme, theme.radius_card)));
        if self.in_place {
            return card.into_any_element();
        }
        deferred(
            anchored().position(gpui::Point::default()).child(
                div()
                    .size_full()
                    .w(window_size.width)
                    .h(window_size.height)
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(c.backdrop)
                    .child(card)
                    .with_animation(id, Animation::new(theme.motion_panel), |el, shown| {
                        el.opacity(shown)
                    }),
            ),
        )
        .with_priority(popup::DIALOG)
        .into_any_element()
    }
}
