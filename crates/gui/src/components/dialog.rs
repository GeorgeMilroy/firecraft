//! Dialogs: a card over the view, which waits behind it.
//!
//! While a dialog is open Tab goes round inside it, Escape asks to close it, and nothing behind
//! it takes the pointer. After each frame the focus is looked for, and brought back when it is
//! anywhere but in the topmost dialog of the window, whatever moved it; so what a dialog opens, a
//! menu or a list, is drawn as part of its content. When it closes, the focus goes back to what
//! had it before (UX-121). It never closes by itself (UX-130), nor by a press beside it, which
//! could lose what was entered.
//!
//! A press near where the pointer was when the dialog opened is taken only after a moment: until
//! then it is one that was meant for what was there before, such as the button of the question
//! that this one follows, or its double click. How far apart the two presses of a double click
//! can be is a setting of the system, a few points on each side, and a hand moves in between; so
//! near is a good deal more than that. A button that destroys something takes no press at all in
//! the first moment, wherever it is: nobody can have read what it says by then ([`is_new`]).
//!
//! Enter waits as long, and so does Space where it types nothing: the first focus is often in a
//! field or on a button that answers, and the second of two quick presses would send what nobody
//! has read. It is over as soon as the user types, presses another key or presses something in the
//! dialog, and begins again with the next step of one that has several. Assistive technology does
//! not wait: it presses one button by its name.
//!
//! In the Compact class it is a sheet that covers the window (UX-041), its actions at the foot.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, ElementId, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, Global, IntoElement, KeyDownEvent, MouseDownEvent,
    Pixels, Point, Role, ScrollHandle, SharedString, Subscription, WeakFocusHandle, Window,
    WindowId, anchored, canvas, deferred, div, px,
};

use super::popup::{self, Opener};
use super::scroll::ScrollArea;
use super::tag::Tone;
use super::{Elapsed, from_now, inner_ring, is_ringed, ring};
use crate::icons::Draw as _;
use crate::keys::{FocusNext, FocusPrevious, is_typing};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert_lines, spoken};
use crate::theme::Theme;
use firecraft_i18n::tr;
use firecraft_ui_core::app::layout::LayoutClass;

/// When a dialog opened, and where the pointer was then.
#[derive(Clone)]
struct Since {
    /// How long ago it opened.
    time: Elapsed,
    pointer: Point<Pixels>,
}

impl Since {
    fn now(window: &Window, cx: &App) -> Self {
        Self {
            time: from_now(cx),
            pointer: window.mouse_position(),
        }
    }

    /// Whether `press` was meant for this dialog.
    fn takes(&self, press: &MouseDownEvent, cx: &App) -> bool {
        let theme = Theme::of(cx);
        let (now, then) = (press.position, self.pointer);
        let across = f32::from(now.x) - f32::from(then.x);
        let down = f32::from(now.y) - f32::from(then.y);
        if across.abs().max(down.abs()) > theme.elsewhere {
            return true;
        }
        let waits = if press.click_count > 1 {
            theme.double_press
        } else {
            theme.dialog_settles
        };
        (self.time)(cx) >= waits
    }
}

/// The user asked to close the dialog, with Escape. The view decides: it calls
/// [`Dialog::close`] and drops the dialog, or keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dismissed;

/// The dialogs that are open, in the order they were opened.
#[derive(Default)]
struct Opened(Vec<Open>);

struct Open {
    window: WindowId,
    focus: WeakFocusHandle,
    since: Since,
    /// Where its actions begin, once it was drawn with some.
    foot: Option<Pixels>,
}

impl Global for Opened {}

impl Opened {
    /// Forgets the dialog with this focus, and those that are gone.
    fn forget(&mut self, gone: &FocusHandle) {
        self.0
            .retain(|open| open.focus.upgrade().is_some_and(|focus| focus != *gone));
    }
}

/// The topmost dialog of the window that is open.
fn topmost<'a>(window: &Window, cx: &'a App) -> Option<&'a Open> {
    let here = window.window_handle().window_id();
    let opened = &cx.try_global::<Opened>()?.0;
    let mut open = opened.iter().rev();
    open.find(|open| open.window == here && open.focus.upgrade().is_some())
}

/// Whether a dialog is open in the window.
pub(super) fn is_open(window: &Window, cx: &App) -> bool {
    topmost(window, cx).is_some()
}

/// How far down the actions of the topmost dialog of the window begin, once they were drawn.
pub(super) fn foot(window: &Window, cx: &App) -> Option<Pixels> {
    topmost(window, cx)?.foot
}

/// Keeps where the actions of the dialog with this focus begin, and draws again what goes by it.
fn place_foot(focus: &FocusHandle, top: Pixels, window: &mut Window, cx: &mut App) {
    let mut opened = cx.default_global::<Opened>().0.iter_mut();
    let open = opened.find(|open| open.focus.upgrade().as_ref() == Some(focus));
    if let Some(open) = open.filter(|open| open.foot != Some(top)) {
        open.foot = Some(top);
        window.defer(cx, |window, _| window.refresh());
    }
}

/// Whether the topmost dialog of the window opened only now, so that a press that destroys
/// something cannot be meant for it. See the module documentation.
pub fn is_new(window: &Window, cx: &App) -> bool {
    topmost(window, cx).is_some_and(|open| (open.since.time)(cx) < Theme::of(cx).dialog_settles)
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
        .find_map(|open| {
            open.focus
                .upgrade()
                .filter(|focus| open.window == here && focus.is_rendered(window))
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
    since: Option<Since>,
    /// How long ago it opened or its step began, until something was typed or pressed in it.
    untouched: Option<Elapsed>,
    /// What had the focus when it was hidden.
    left: Option<FocusHandle>,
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
        let mut dialog = Self {
            title: title.into(),
            text: text.into(),
            tone: Tone::Neutral,
            focus,
            opener,
            scroll: ScrollHandle::new(),
            since: None,
            untouched: None,
            left: None,
            _lost: None,
        };
        dialog.begin(window, cx);
        dialog
    }

    fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let since = Since::now(window, cx);
        cx.default_global::<Opened>().0.push(Open {
            window: window.window_handle().window_id(),
            focus: self.focus.downgrade(),
            since: since.clone(),
            foot: None,
        });
        // When the control that has the focus goes away, the focus stays in the dialog.
        self._lost = Some(cx.on_focus_lost(window, |this, window, cx| {
            window.focus(&this.focus, cx);
        }));
        self.untouched = Some(since.time.clone());
        self.since = Some(since);
    }

    /// Whether `event` is one of two quick presses of which the first opened this dialog. Any other
    /// press ends the wait; a key that repeats is none.
    fn is_too_soon(&mut self, event: &KeyDownEvent, window: &Window, cx: &App) -> bool {
        let Some(opened) = &self.untouched else {
            return false;
        };
        if opened(cx) >= Theme::of(cx).dialog_settles {
            self.untouched = None;
            return false;
        }
        let answers = match event.keystroke.key.as_str() {
            "enter" => true,
            "space" => !is_typing(window),
            _ => false,
        };
        if !answers && !event.is_held {
            self.untouched = None;
        }
        answers
    }

    /// Another dialog takes the place of this one until [`Dialog::show`]. The view does not draw
    /// it meanwhile, and keeps what is typed in it.
    pub fn hide(&mut self, window: &Window, cx: &mut App) {
        cx.default_global::<Opened>().forget(&self.focus);
        self._lost = None;
        self.left = window.focused(cx);
    }

    /// Goes on with a dialog that was hidden, where the focus was.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin(window, cx);
        let focus = self.left.take().unwrap_or_else(|| self.focus.clone());
        window.focus(&focus, cx);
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
            since: None,
            untouched: None,
            left: None,
            _lost: None,
        }
    }

    /// Marks what the dialog is about with an icon: [`Tone::Danger`] before something is deleted.
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Another step of it begins: its content is shown from the start, and Enter waits again.
    pub fn next_step(&mut self, cx: &App) {
        self.scroll.set_offset(gpui::Point::default());
        self.untouched = Some(from_now(cx));
    }

    /// Gives the focus back to what had it before the dialog opened. The view drops the dialog.
    pub fn close(&mut self, window: &mut Window, cx: &mut App) {
        cx.default_global::<Opened>().forget(&self.focus);
        self.opener.give_back(window, cx);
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
        width: None,
        dropped: None,
    }
}

/// See [`layer`].
#[derive(IntoElement)]
pub struct Layer {
    dialog: Entity<Dialog>,
    content: Option<AnyElement>,
    actions: Vec<AnyElement>,
    in_place: bool,
    width: Option<f32>,
    dropped: Option<Dropped>,
}

type Dropped = Rc<dyn Fn(&ExternalPaths, &mut Window, &mut App)>;

impl Layer {
    /// As wide as `width` where there is room, in place of the width of a confirmation.
    #[must_use]
    pub fn width(self, width: f32) -> Self {
        Self {
            width: Some(width),
            ..self
        }
    }

    /// Takes files dropped anywhere on the window while the dialog is open.
    #[must_use]
    pub fn on_files(
        self,
        dropped: impl Fn(&ExternalPaths, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            dropped: Some(Rc::new(dropped)),
            ..self
        }
    }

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
        let sheet = !self.in_place && theme.layout(window_size.width) == LayoutClass::Compact;
        let widest = f32::from(window_size.width) - 2.0 * margin;
        let highest = f32::from(window_size.height) - 2.0 * margin;
        let next = self.dialog.clone();
        let previous = self.dialog.clone();
        let escape = self.dialog.clone();
        let (pressed, typed) = (self.dialog.clone(), self.dialog.clone());
        let id = ElementId::from(("dialog", self.dialog.entity_id()));
        let since = state.since.clone();
        let (on_card, beside) = (self.dropped.clone(), self.dropped);
        let accent = c.accent;
        let focus = state.focus.clone();
        let card = div()
            .id(id.clone())
            .when_some(on_card, |el, dropped| {
                el.drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(accent))
                    .on_drop(move |paths, window, cx| dropped(paths, window, cx))
            })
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
            .when_some(since, |el, since| {
                el.capture_any_mouse_down(move |press, window, cx| {
                    if !since.takes(press, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    } else {
                        pressed.update(cx, |dialog, _| dialog.untouched = None);
                    }
                })
                .capture_key_down(move |event, window, cx| {
                    if typed.update(cx, |dialog, cx| dialog.is_too_soon(event, window, cx)) {
                        cx.stop_propagation();
                    }
                })
            })
            .when(!self.in_place, |el| {
                el.on_action(move |_: &FocusNext, window, cx| {
                    next.update(cx, |dialog, cx| {
                        dialog.untouched = None;
                        popup::walk(&dialog.focus, true, window, cx);
                    });
                })
                .on_action(move |_: &FocusPrevious, window, cx| {
                    previous.update(cx, |dialog, cx| {
                        dialog.untouched = None;
                        popup::walk(&dialog.focus, false, window, cx);
                    });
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
            .map(|el| {
                if sheet {
                    return el.size_full();
                }
                el.w(px(self.width.unwrap_or(theme.widths.dialog).min(widest)))
                    .max_w_full()
                    .max_h(px(highest))
                    .rounded(theme.radius_card)
                    .border(theme.hairline)
                    .border_color(c.border)
                    .shadow(theme.dialog_shadow())
            })
            .bg(c.raised)
            .text_color(c.text)
            .child(
                ScrollArea::new(
                    "body",
                    [tr!("Dialog").into(), tr!("Dialog, across").into()],
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(theme.space.l)
                        .p(if sheet { theme.space.l } else { theme.space.xl })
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
                .handle(state.scroll.clone())
                .down_only(),
            )
            .when(!self.actions.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .relative()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(theme.space.s)
                        .px(if sheet { theme.space.l } else { theme.space.xl })
                        .py(theme.space.l)
                        .border_t(theme.hairline)
                        .border_color(c.border)
                        .child(
                            canvas(
                                move |bounds, window, cx| {
                                    place_foot(&focus, bounds.top(), window, cx);
                                },
                                |_, (), _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .children(self.actions),
                )
            })
            .when(ringed, |el| {
                el.child(if sheet {
                    inner_ring(&theme, theme.radius_card)
                } else {
                    ring(&theme, theme.radius_card)
                })
            });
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
                    .when_some(beside, |el, dropped| {
                        el.on_drop(move |paths, window, cx| dropped(paths, window, cx))
                    })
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
