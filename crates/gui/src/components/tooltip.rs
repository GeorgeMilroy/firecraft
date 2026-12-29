//! Tooltips: a short text beside a control, on hover after a rest, and at once on keyboard
//! focus, so that it does not need a pointer (UX-083). Escape puts away either, and leaves the
//! focus where it is. A control that a command gave the focus shows none until the user goes to it:
//! the tooltip would lie over what was asked for, and take the next Escape.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Global, IntoElement, KeyDownEvent, Render, SharedString,
    Stateful, WeakFocusHandle, Window, anchored, deferred, div, px, relative,
};

use crate::text::{Type, Typeset as _, inert_lines};
use crate::theme::Theme;

/// Above menus and dialogs.
pub(crate) const PRIORITY: usize = 40;

/// What a tooltip says: a text, and the shortcut that does the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    pub text: SharedString,
    pub shortcut: Option<SharedString>,
}

impl Tip {
    #[must_use]
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            shortcut: None,
        }
    }

    #[must_use]
    pub fn shortcut(mut self, shortcut: Option<SharedString>) -> Self {
        self.shortcut = shortcut;
        self
    }
}

/// The tooltip as it is drawn.
pub fn panel(tip: &Tip, theme: &Theme) -> Div {
    let colors = &theme.colors;
    div()
        .max_w(px(theme.widths.tooltip))
        .flex()
        .items_start()
        .gap(theme.space.s)
        .px(theme.space.s)
        .py(theme.space.xs)
        .rounded(theme.radius_row)
        .bg(colors.raised)
        .border(theme.hairline)
        .border_color(colors.border)
        .shadow(theme.popover_shadow())
        .typeset(Type::Caption, theme)
        .text_color(colors.text)
        .child(div().min_w_0().child(inert_lines(&tip.text)))
        .children(tip.shortcut.as_ref().map(|keys| {
            div()
                .flex_none()
                .typeset(Type::MonoSmall, theme)
                .text_color(colors.text_muted)
                .child(keys.clone())
        }))
}

/// What Escape has put away.
#[derive(Default)]
struct Tips {
    /// The control whose tooltip was drawn because it has the focus.
    shown: Option<WeakFocusHandle>,
    /// Whether that was before the key that is being pressed. The first key after the pointer
    /// draws the ring and the tooltip before it is acted on: Escape must not go to a tooltip
    /// nobody has seen.
    seen: bool,
    /// The control whose tooltip was put away. Its tooltip comes back with the focus.
    away: Option<WeakFocusHandle>,
    /// What had the focus when a key was pressed that does not go to another control. When another
    /// one has it afterwards, a command gave it.
    commanded: Option<Option<WeakFocusHandle>>,
    /// How often Escape was pressed: a tooltip on hover goes with the next one.
    escapes: u64,
}

impl Global for Tips {}

/// Escape was pressed. Returns whether it put away the tooltip of the control with the focus, so
/// that it does nothing else.
pub(crate) fn escape(window: &mut Window, cx: &mut App) -> bool {
    let now = window.focused(cx).map(|focus| focus.downgrade());
    let tips = cx.default_global::<Tips>();
    tips.escapes = tips.escapes.saturating_add(1);
    let open = now.is_some() && tips.shown == now && tips.seen && tips.away != now;
    if open {
        tips.away = now;
    }
    window.refresh();
    open
}

/// A key was pressed: one that goes to another control, or one that may do something that does. See
/// [`focus_moves`] for Tab.
pub(crate) fn key(event: &KeyDownEvent, window: &Window, cx: &mut App) {
    let held = event.keystroke.modifiers;
    let goes = !(held.control || held.alt || held.platform)
        && matches!(
            event.keystroke.key.as_str(),
            "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown"
        );
    let now = window.focused(cx).map(|focus| focus.downgrade());
    cx.default_global::<Tips>().commanded = (!goes).then_some(now);
}

/// The pointer was pressed.
pub(crate) fn pointer(cx: &mut App) {
    cx.default_global::<Tips>().commanded = None;
}

/// The focus moves, by Tab: what was put away comes back. Tab is bound to an action, and [`key`]
/// does not hear of it, because the toolkit tells no listener of a key that an action took.
pub(crate) fn focus_moves(cx: &mut App) {
    let tips = cx.default_global::<Tips>();
    tips.commanded = None;
    tips.shown = None;
    tips.seen = false;
    tips.away = None;
}

/// Whether the control with the focus shows its tooltip, when it has one: until Escape puts it
/// away. The control asks only when it draws the tooltip.
pub(crate) fn on_focus(window: &Window, cx: &mut App) -> bool {
    let now = window.focused(cx).map(|focus| focus.downgrade());
    let tips = cx.default_global::<Tips>();
    if tips.shown != now {
        let by_command = (tips.commanded.as_ref()).is_some_and(|before| *before != now);
        if by_command {
            tips.away.clone_from(&now);
        } else if tips.away == now {
            tips.away = None;
        }
        tips.shown.clone_from(&now);
        tips.seen = false;
        cx.defer(|cx| cx.default_global::<Tips>().seen = true);
    }
    let tips = cx.default_global::<Tips>();
    now.is_none() || tips.away != now
}

struct Hovering {
    tip: Tip,
    escapes: u64,
}

impl Render for Hovering {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let escapes = cx.try_global::<Tips>().map_or(0, |tips| tips.escapes);
        if escapes == self.escapes {
            panel(&self.tip, &Theme::of(cx))
        } else {
            div()
        }
    }
}

/// Gives `control`, which must be `relative`, the tooltip `tip`: on hover, and while `focused`.
pub(crate) fn attach(
    control: Stateful<Div>,
    tip: Option<Tip>,
    focused: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let Some(tip) = tip else {
        return control;
    };
    let hover = tip.clone();
    control
        .tooltip(move |_, cx: &mut App| {
            let escapes = cx.try_global::<Tips>().map_or(0, |tips| tips.escapes);
            let tip = hover.clone();
            cx.new(|_| Hovering { tip, escapes }).into()
        })
        .tooltip_show_delay(theme.tooltip_delay)
        .when(focused, |control| {
            control.child(below(panel(&tip, theme), PRIORITY, theme))
        })
}

/// `content` over the view, below the element it is a child of, which must be `relative`. It
/// moves back into the window when it would leave it.
pub(crate) fn below(content: impl IntoElement, priority: usize, theme: &Theme) -> AnyElement {
    let gap = px(f32::from(theme.space.xs) + f32::from(theme.ring_offset));
    div()
        .absolute()
        .left_0()
        .top(relative(1.0))
        .child(
            deferred(
                anchored()
                    .snap_to_window_with_margin(theme.space.s)
                    .child(div().pt(gap).child(content)),
            )
            .with_priority(priority),
        )
        .into_any_element()
}
