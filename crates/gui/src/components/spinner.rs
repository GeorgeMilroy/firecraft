//! The mark of work under way: three dots that light up in turn, or stand still when motion is
//! reduced (UX-125).

use gpui::prelude::*;
use gpui::{Animation, AnimationExt as _, Div, ElementId, Hsla, Pixels, div, px};

use crate::theme::Theme;

const DOTS: [f32; 3] = [0.0, 1.0, 2.0];
/// The opacity of a dot that is not lit.
const FAINT: f32 = 0.3;

/// The mark, `size` points wide, in `color`. The control that shows it says that it is busy.
pub fn spinner(id: impl Into<ElementId>, size: Pixels, color: Hsla, theme: &Theme) -> Div {
    let dot = px(f32::from(size) / 4.0);
    let id: ElementId = id.into();
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .size(size)
        .children(DOTS.map(|place| {
            div().size(dot).rounded_full().bg(color).with_animation(
                ElementId::from((id.clone(), format!("dot-{place}"))),
                Animation::new(theme.spinner_turn).repeat(),
                move |dot, turn| {
                    let away = (turn * 3.0 - place).rem_euclid(3.0);
                    let lit = (1.0 - away.min(3.0 - away)).max(0.0);
                    dot.opacity(FAINT + (1.0 - FAINT) * lit)
                },
            )
        }))
}
