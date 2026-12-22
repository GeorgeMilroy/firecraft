//! Icons from Lucide (ISC), drawn as characters of the embedded Lucide font (UX-065).
//!
//! The icons and their characters are [`Icon`]'s, in the interface core; adding one means adding
//! it there. An icon never carries meaning alone (UX-123): a component pairs it with text or
//! gives the control a name and a tooltip.

use gpui::prelude::*;
use gpui::{Div, Hsla, Pixels, SharedString, div};

pub use firecraft_ui_core::data_views::glyphs::DataIcon;
pub use firecraft_ui_core::icons::Icon;

use crate::text::ICONS;

/// An icon as this toolkit draws it.
pub trait Draw {
    /// The icon drawn `size` points square, in `color`.
    #[must_use]
    fn draw(self, size: Pixels, color: impl Into<Hsla>) -> Div;
}

impl Draw for Icon {
    fn draw(self, size: Pixels, color: impl Into<Hsla>) -> Div {
        draw_glyph(self.glyph(), size, color)
    }
}

impl Draw for DataIcon {
    fn draw(self, size: Pixels, color: impl Into<Hsla>) -> Div {
        draw_glyph(self.glyph(), size, color)
    }
}

/// The icon whose character is `glyph`.
pub(crate) fn draw_glyph(glyph: char, size: Pixels, color: impl Into<Hsla>) -> Div {
    div()
        .flex_none()
        .size(size)
        .font_family(ICONS)
        .text_size(size)
        .line_height(size)
        .text_color(color.into())
        .child(SharedString::from(String::from(glyph)))
}
