//! Tags: a short word about a thing, such as its environment, status or type. The tone is never
//! told by color alone (UX-123): the text says it, and an icon or a dot marks it.

use gpui::prelude::*;
use gpui::{App, ClickEvent, ElementId, IntoElement, Rgba, Role, SharedString, Window, div, px};

use super::button::{Button, Height};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::{Colors, Theme};

/// What a message or a mark is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Neutral,
    Info,
    Success,
    Warning,
    Danger,
    /// The color a connection has, 0 to 7 (CON-112).
    Connection(usize),
}

impl Tone {
    /// The color of the mark, and of the ground behind the text.
    #[must_use]
    pub fn colors(self, colors: &Colors) -> (Rgba, Rgba) {
        match self {
            Self::Neutral => (colors.text_muted, colors.hover),
            Self::Info => (colors.info, colors.info_tint),
            Self::Success => (colors.success, colors.success_tint),
            Self::Warning => (colors.warning, colors.warning_tint),
            Self::Danger => (colors.danger, colors.danger_tint),
            Self::Connection(place) => (
                colors
                    .connection
                    .get(place)
                    .copied()
                    .unwrap_or(colors.text_muted),
                colors.hover,
            ),
        }
    }

    #[must_use]
    pub const fn icon(self) -> Option<Icon> {
        match self {
            Self::Info => Some(Icon::Info),
            Self::Success => Some(Icon::CircleCheck),
            Self::Warning => Some(Icon::TriangleAlert),
            Self::Danger => Some(Icon::CircleAlert),
            Self::Neutral | Self::Connection(_) => None,
        }
    }
}

type Removed = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A tag.
#[derive(IntoElement)]
pub struct Tag {
    id: ElementId,
    text: SharedString,
    tone: Tone,
    icon: Option<Icon>,
    removed: Option<(SharedString, Removed)>,
}

impl Tag {
    #[must_use]
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            tone: Tone::default(),
            icon: None,
            removed: None,
        }
    }

    #[must_use]
    pub fn tone(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }

    /// An icon in place of the tone's own.
    #[must_use]
    pub fn icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    /// Adds a button that takes the tag away, named `name`.
    #[must_use]
    pub fn on_remove(
        self,
        name: impl Into<SharedString>,
        removed: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            removed: Some((name.into(), Box::new(removed))),
            ..self
        }
    }
}

impl RenderOnce for Tag {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let (mark, ground) = self.tone.colors(&theme.colors);
        let removable = self.removed.is_some();
        div()
            .id(self.id)
            .semantics(Role::Label, spoken(&self.text), States::default())
            .flex_none()
            .flex()
            .items_center()
            .gap(theme.space.xs)
            // Its button lies wholly on it.
            .h(if removable {
                theme.control_compact
            } else {
                px(theme.widths.tag)
            })
            .max_w_full()
            .pl(theme.space.s)
            .when(!removable, |el| el.pr(theme.space.s))
            .rounded(theme.radius_row)
            .bg(ground)
            .typeset(Type::Caption, &theme)
            .text_color(theme.colors.text)
            .map(|el| match self.icon.or(self.tone.icon()) {
                Some(icon) => el.child(icon.draw(theme.icon_xs, mark)),
                None => el.child(
                    div()
                        .flex_none()
                        .size(px(theme.widths.dot[1]))
                        .rounded_full()
                        .bg(mark),
                ),
            })
            .child(div().min_w_0().truncate().child(inert(&self.text)))
            .children(self.removed.map(|(name, removed)| {
                Button::icon_only("remove", Icon::X, name)
                    .height(Height::Compact)
                    .on_click(removed)
            }))
    }
}
