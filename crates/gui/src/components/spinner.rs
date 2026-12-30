//! The mark of work under way: three dots that light up in turn, or stand still when motion is
//! reduced (UX-125). Out of view it asks for no frames (ARC-043).

use std::panic::Location;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Div, ElementId, GlobalElementId, Hsla, InspectorElementId, LayoutId,
    Pixels, Window, div, px,
};

use super::{Elapsed, from_now};
use crate::theme::Theme;

const DOTS: [f32; 3] = [0.0, 1.0, 2.0];
/// The opacity of a dot that is not lit.
const FAINT: f32 = 0.3;

/// The mark, `size` points wide, in `color`. The control that shows it says that it is busy.
pub fn spinner(id: impl Into<ElementId>, size: Pixels, color: Hsla, theme: &Theme) -> Div {
    div().flex_none().size(size).child(Turning {
        id: id.into(),
        size,
        color,
        turn: theme.spinner_turn,
    })
}

/// The three dots. The toolkit's own animation asks for the next frame wherever it is laid out;
/// this asks for it only where a part of it is in view.
struct Turning {
    id: ElementId,
    size: Pixels,
    color: Hsla,
    turn: Duration,
}

impl Turning {
    /// The dots after this part of a turn, from 0 to 1.
    fn dots(&self, turn: f32) -> Div {
        let side = px(f32::from(self.size) / 4.0);
        div()
            .flex()
            .items_center()
            .justify_between()
            .size(self.size)
            .children(DOTS.map(|place| {
                let away = (turn * 3.0 - place).rem_euclid(3.0);
                let lit = (1.0 - away.min(3.0 - away)).max(0.0);
                let dot = div().size(side).rounded_full().bg(self.color);
                dot.opacity(FAINT + (1.0 - FAINT) * lit)
            }))
    }
}

impl Element for Turning {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let since = id.map_or_else(
            || from_now(cx),
            |id| {
                window.with_element_state(id, |since: Option<Elapsed>, _| {
                    let since = since.unwrap_or_else(|| from_now(cx));
                    (since.clone(), since)
                })
            },
        );
        let turn = if cx.reduce_motion() {
            0.0
        } else {
            (since(cx).as_secs_f32() / self.turn.as_secs_f32()).fract()
        };
        let mut dots = self.dots(turn).into_any_element();
        (dots.request_layout(window, cx), dots)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        dots: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        dots.prepaint(window, cx);
        // What brings it into view draws it, and with that it turns again.
        if !cx.reduce_motion() && window.content_mask().bounds.intersects(&bounds) {
            window.request_animation_frame();
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        dots: &mut AnyElement,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        dots.paint(window, cx);
    }
}
