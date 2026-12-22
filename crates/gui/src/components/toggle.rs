//! What is on or off: the checkbox and the switch.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Div, ElementId, Hsla, IntoElement, Role, SharedString, Toggled, Window, div, px};

use super::tooltip::{self, Tip, attach};
use super::{Look, Use, focus_of, is_ringed, ring};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::Theme;

type Changed = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Whether a [`Toggle`] is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    No,
    Yes,
    /// Some of what it stands for is on. A checkbox alone shows it.
    Partly,
}

impl From<bool> for On {
    fn from(on: bool) -> Self {
        if on { Self::Yes } else { Self::No }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Box,
    Switch,
}

/// A checkbox or a switch with its label. Space and a click change it; the listener is told the
/// new state, and the view passes it back with the next frame.
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    label: SharedString,
    label_hidden: bool,
    shape: Shape,
    on: On,
    usable: Use,
    invalid: Option<SharedString>,
    look: Look,
    changed: Option<Changed>,
}

impl Toggle {
    /// For one of several things that can be chosen, or an agreement.
    #[must_use]
    pub fn checkbox(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        on: impl Into<On>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            label_hidden: false,
            shape: Shape::Box,
            on: on.into(),
            usable: Use::default(),
            invalid: None,
            look: Look::default(),
            changed: None,
        }
    }

    /// For a setting that takes effect at once.
    #[must_use]
    pub fn switch(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self {
            shape: Shape::Switch,
            ..Self::checkbox(id, label, on)
        }
    }

    /// Draws the mark alone. The label stays its name for assistive technology.
    #[must_use]
    pub fn label_hidden(self) -> Self {
        Self {
            label_hidden: true,
            ..self
        }
    }

    #[must_use]
    pub fn usable(self, usable: Use) -> Self {
        Self { usable, ..self }
    }

    /// Cannot be changed; `reason` says why, on hover and on focus.
    #[must_use]
    pub fn disabled(self, reason: impl Into<SharedString>) -> Self {
        self.usable(Use::Disabled(reason.into()))
    }

    /// Marks the state as one that cannot be accepted; `error` is shown under the label.
    #[must_use]
    pub fn invalid(self, error: impl Into<SharedString>) -> Self {
        Self {
            invalid: Some(error.into()),
            ..self
        }
    }

    /// Draws a state for the gallery.
    #[must_use]
    pub fn look(self, look: Look) -> Self {
        Self { look, ..self }
    }

    #[must_use]
    pub fn on_change(self, changed: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        Self {
            changed: Some(Rc::new(changed)),
            ..self
        }
    }
}

/// The ground, the edge and the mark's color of a box, a radio or a switch.
pub(super) struct Paint {
    pub ground: Hsla,
    pub hover: Hsla,
    pub press: Hsla,
    pub edge: Hsla,
    pub mark: Hsla,
}

impl Paint {
    pub(super) fn new(on: bool, usable: &Use, invalid: bool, theme: &Theme) -> Self {
        let c = &theme.colors;
        if matches!(usable, Use::Disabled(_)) {
            let ground = c.surface.into();
            return Self {
                ground,
                hover: ground,
                press: ground,
                edge: c.border.into(),
                mark: c.text_muted.into(),
            };
        }
        let edge = if invalid {
            c.danger
        } else if on {
            c.accent
        } else {
            c.border_strong
        };
        if on {
            Self {
                ground: c.accent_fill.into(),
                hover: c.accent_fill_hover.into(),
                press: c.accent_fill_pressed.into(),
                edge: edge.into(),
                mark: c.accent_fill_ink.into(),
            }
        } else {
            Self {
                ground: c.field.into(),
                hover: c.hover.into(),
                press: c.pressed.into(),
                edge: edge.into(),
                mark: c.border_strong.into(),
            }
        }
    }

    pub(super) fn ground(&self, look: Look) -> Hsla {
        match look {
            Look::Hovered => self.hover,
            Look::Pressed => self.press,
            Look::Live | Look::Focused => self.ground,
        }
    }
}

fn mark(shape: Shape, on: On, paint: &Paint, look: Look, theme: &Theme) -> Div {
    let widths = &theme.widths;
    let drawn = div()
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .border(theme.hairline)
        .border_color(paint.edge)
        .bg(paint.ground(look));
    match shape {
        Shape::Box => drawn
            .justify_center()
            .size(px(widths.mark))
            .rounded(theme.radius_row)
            .children(match on {
                On::No => None,
                On::Yes => Some(Icon::Check.draw(theme.icon_xs, paint.mark)),
                On::Partly => Some(
                    div()
                        .w(px(widths.mark / 2.0))
                        .h(theme.mark)
                        .rounded_full()
                        .bg(paint.mark),
                ),
            }),
        Shape::Switch => {
            let [width, height] = widths.switch;
            let gap = f32::from(theme.space.xxs) + f32::from(theme.hairline);
            let thumb = height - 2.0 * (gap + f32::from(theme.hairline));
            drawn
                .w(px(width))
                .h(px(height))
                .rounded_full()
                .px(px(gap))
                .when(on == On::Yes, Styled::justify_end)
                .child(div().size(px(thumb)).rounded_full().bg(paint.mark))
        }
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let focus = focus_of(&self.id, window, cx);
        let ringed = is_ringed(&focus, self.look, window);
        let on = self.on != On::No;
        let paint = Paint::new(on, &self.usable, self.invalid.is_some(), &theme);
        let tip = self.usable.reason().map(Tip::new);
        let description = self.invalid.clone().or_else(|| self.usable.reason());
        let disabled = matches!(self.usable, Use::Disabled(_));
        let (hover, press) = (paint.hover, paint.press);
        let group = SharedString::from(format!("{:?}", self.id));
        let ready = self.usable.is_ready();
        let radius = match self.shape {
            Shape::Box => theme.radius_row,
            Shape::Switch => px(theme.widths.switch[1] / 2.0),
        };
        let box_ = mark(self.shape, self.on, &paint, self.look, &theme)
            .id("mark")
            .when(ready && self.look == Look::Live, |el| {
                el.group_hover(group.clone(), move |style| style.bg(hover))
                    .group_active(group.clone(), move |style| style.bg(press))
            })
            .when(ringed, |el| el.child(ring(&theme, radius)));
        let control = div()
            .id(self.id)
            .semantics(
                match self.shape {
                    Shape::Box => Role::CheckBox,
                    Shape::Switch => Role::Switch,
                },
                spoken(&self.label),
                States {
                    invalid: self.invalid.is_some(),
                    ..self.usable.states()
                },
            )
            .aria_toggled(match self.on {
                On::No => Toggled::False,
                On::Yes => Toggled::True,
                On::Partly => Toggled::Mixed,
            })
            .when_some(description, |el, text| el.described(text))
            .track_focus(&focus)
            .group(group)
            .relative()
            .flex()
            .items_center()
            .gap(theme.space.s)
            .min_h(theme.target)
            .min_w(theme.target)
            .max_w_full()
            .typeset(Type::Small, &theme)
            .text_color(if disabled {
                theme.colors.text_muted
            } else {
                theme.colors.text
            })
            .child(box_)
            .when(!self.label_hidden, |el| {
                el.child(div().min_w_0().child(inert(&self.label)))
            })
            .when(ready, |el| {
                el.cursor_pointer().when_some(self.changed, |el, changed| {
                    el.on_click(move |_, window, cx| changed(!on, window, cx))
                })
            });
        let tipped =
            ringed && self.look == Look::Live && tip.is_some() && tooltip::on_focus(window, cx);
        let control = attach(control, tip, tipped, &theme);
        div()
            .flex()
            .flex_col()
            .items_start()
            .max_w_full()
            .child(control)
            .children(self.invalid.map(|error| {
                let indent = if self.shape == Shape::Box {
                    theme.widths.mark
                } else {
                    theme.widths.switch[0]
                };
                super::field::message(&error, true, &theme)
                    .pl(px(indent + f32::from(theme.space.s)))
            }))
    }
}
