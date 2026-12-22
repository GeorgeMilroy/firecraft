//! A value on screen: the words of [`firecraft_ui_core::data_views::value`], and what the fonts
//! decide about them. A character the fonts cannot draw is replaced by a visible mark
//! (UX-067).

use firecraft_model::outside::MARK;

pub use firecraft_ui_core::data_views::value::*;

use crate::fonts::Type;

/// `text` with each character that no font of `font`'s family draws replaced by the mark of
/// SEC-128, and whether any was (UX-067). Text from outside, such as a field name or a value,
/// may hold characters the embedded fonts lack; it is drawn through this. Asks the fonts only
/// for text beyond ASCII, which the embedded fonts all draw.
#[must_use]
pub fn drawable(ctx: &egui::Context, font: &egui::FontId, text: &str) -> (String, bool) {
    if text.is_ascii() {
        return (text.to_owned(), false);
    }
    ctx.fonts_mut(|fonts| {
        if fonts.has_glyphs(font, text) {
            return (text.to_owned(), false);
        }
        let mut replaced = false;
        let out = text
            .chars()
            .map(|character| {
                if character.is_control() || fonts.has_glyph(font, character) {
                    character
                } else {
                    replaced = true;
                    MARK
                }
            })
            .collect();
        (out, replaced)
    })
}

/// Draws `shown`'s text with a replacement mark for each character the fonts lack, and marks
/// it as shown approximately when there was one (UX-067, UX-066).
pub fn mark_missing_glyphs(ctx: &egui::Context, font: &egui::FontId, shown: &mut Shown) {
    let (text, replaced) = drawable(ctx, font, &shown.text);
    if replaced {
        shown.text = text;
        shown.add(Approximation::Glyph);
    }
}

/// A label of text from outside, such as a field name, drawn with a replacement mark for each
/// character the interface's fonts lack (UX-067).
pub fn outside_label(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let font = egui::FontId::proportional(Type::Body.font().size);
    let (text, _) = drawable(ui.ctx(), &font, text);
    ui.label(text)
}
