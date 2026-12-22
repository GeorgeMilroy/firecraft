//! Tooltips: a short text beside a control, on hover after a rest, and at once on keyboard
//! focus, so that it does not need a pointer (UX-083).

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, IntoElement, Render, SharedString, Stateful, Window, anchored,
    deferred, div, px, relative,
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

struct Hovering(Tip);

impl Render for Hovering {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        panel(&self.0, &Theme::of(cx))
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
        .tooltip(move |_, cx: &mut App| cx.new(|_| Hovering(hover.clone())).into())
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
