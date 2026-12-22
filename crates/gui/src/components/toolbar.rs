//! The toolbar of a view, on one line: what filters it at the start, the ways to view it and its
//! main action at the end. In the Compact class the two parts are one below the other.

use gpui::prelude::*;
use gpui::{AnyElement, App, IntoElement, Role, SharedString, Window, div, px};

use crate::semantics::{Describe as _, States};
use crate::theme::Theme;
use firecraft_ui_core::app::layout::LayoutClass;

/// See the module documentation.
#[derive(IntoElement)]
pub struct Toolbar {
    name: SharedString,
    filter: AnyElement,
    end: Vec<AnyElement>,
}

impl Toolbar {
    #[must_use]
    pub fn new(name: impl Into<SharedString>, filter: impl IntoElement) -> Self {
        Self {
            name: name.into(),
            filter: filter.into_any_element(),
            end: Vec::new(),
        }
    }

    /// Adds a control at the end.
    #[must_use]
    pub fn end(mut self, control: impl IntoElement) -> Self {
        self.end.push(control.into_any_element());
        self
    }
}

impl RenderOnce for Toolbar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let narrow = theme.layout(window.viewport_size().width) == LayoutClass::Compact;
        let filter = div().min_w_0().child(self.filter);
        div()
            .id("toolbar")
            .semantics(Role::Toolbar, self.name, States::default())
            .flex_none()
            .w_full()
            .flex()
            .gap(theme.space.s)
            .p(theme.space.s)
            .bg(theme.colors.surface)
            .border_b(theme.hairline)
            .border_color(theme.colors.border)
            .map(|el| {
                if narrow {
                    el.flex_col().child(filter.w_full())
                } else {
                    el.items_center()
                        .justify_between()
                        .child(filter.w(px(theme.widths.filter)))
                }
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(theme.space.s)
                    .children(self.end),
            )
    }
}
