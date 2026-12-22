//! Icons from Lucide (ISC), drawn as glyphs of the embedded Lucide font (UX-065). The icons and
//! their code points are [`Icon`]'s; adding one means adding its name and code point there.
//!
//! An icon never carries meaning alone (UX-123): components pair it with text or give it an
//! accessible name and a tooltip.

use egui::{Color32, RichText};

pub use firecraft_ui_core::icons::Icon;

/// An icon as egui draws it: a glyph of the Lucide font.
pub trait IconText {
    /// The icon as text of the given size and color.
    #[must_use]
    fn text(self, size: f32, color: Color32) -> RichText;
}

/// `glyph` of the Lucide font as text of the given size and color.
fn text_of(glyph: char, size: f32, color: Color32) -> RichText {
    RichText::new(glyph.to_string())
        .size(size)
        .family(crate::fonts::icons())
        .color(color)
}

impl IconText for Icon {
    fn text(self, size: f32, color: Color32) -> RichText {
        text_of(self.glyph(), size, color)
    }
}

impl IconText for crate::data_views::glyphs::DataIcon {
    fn text(self, size: f32, color: Color32) -> RichText {
        text_of(self.glyph(), size, color)
    }
}
