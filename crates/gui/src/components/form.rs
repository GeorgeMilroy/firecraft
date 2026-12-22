//! Rows of a form: a label, and beside it, or below it where there is no room, its control.

use gpui::prelude::*;
use gpui::{Div, SharedString, Stateful, Window, div, px};

use super::field;
use crate::text::{Type, Typeset as _, inert};
use crate::theme::Theme;
use firecraft_ui_core::app::layout::LayoutClass;

/// Where the label of a control is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Label {
    #[default]
    Above,
    /// Beside the control, in the label column of a form. In the Compact class it is above.
    Beside,
    /// Nowhere: something else says it. It stays the control's name.
    Hidden,
}

impl Label {
    /// Where the label is drawn in `window`.
    pub(crate) fn within(self, theme: &Theme, window: &Window) -> Self {
        let narrow = theme.layout(window.viewport_size().width) == LayoutClass::Compact;
        match self {
            Self::Beside if narrow => Self::Above,
            place => place,
        }
    }

    /// Puts the label `text` and `control`, with what stands below it, into `el`.
    pub(crate) fn place(
        self,
        el: Stateful<Div>,
        text: &SharedString,
        control: Div,
        theme: &Theme,
    ) -> Stateful<Div> {
        let control = control.flex().flex_col().min_w_0();
        let el = el.w_full().flex();
        match self {
            Self::Above => el
                .flex_col()
                .child(field::label(text, theme))
                .child(control.w_full()),
            Self::Hidden => el.child(control.w_full()),
            Self::Beside => el
                .items_start()
                .gap(theme.space.m)
                .child(beside(text, theme))
                .child(control.flex_1()),
        }
    }
}

/// A label in the label column of a form.
pub(crate) fn beside(text: &str, theme: &Theme) -> Div {
    div()
        .flex_none()
        .w(px(theme.widths.label))
        .min_h(theme.control)
        .flex()
        .items_center()
        .typeset(Type::Small, theme)
        .text_color(theme.colors.text)
        .child(div().min_w_0().child(inert(text)))
}
