//! What the data views draw values with: the font the display settings choose (UX-212, UX-346),
//! and the types' icons in the embedded font (FS-023). The words of a value, and the rest of what
//! needs no toolkit, are tested in `crates/ui-core/tests/data_values.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_testkit::covers;
use firecraft_ui::data_views::DisplaySettings;
use firecraft_ui::data_views::glyphs::DataIcon;
use firecraft_ui::data_views::settings::{DataFace as _, DataFont, DataTextSize};

#[test]
fn the_display_settings_choose_the_font_of_data() {
    covers!("UX-212");
    let mut settings = DisplaySettings::default();
    let font = settings.data_font_id();
    assert_eq!(font.family, egui::FontFamily::Monospace);
    assert!((font.size - 14.0).abs() < f32::EPSILON);

    settings.data_font = DataFont::Interface;
    settings.data_text_size = DataTextSize::Large;
    let font = settings.data_font_id();
    assert_eq!(font.family, egui::FontFamily::Proportional);
    assert!((font.size - 16.0).abs() < f32::EPSILON);
    settings.data_text_size = DataTextSize::Small;
    assert!((settings.data_font_id().size - 12.0).abs() < f32::EPSILON);
}

#[test]
fn every_icon_of_the_data_views_is_in_the_embedded_font() {
    covers!("FS-024");
    let ctx = egui::Context::default();
    firecraft_ui::install(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    ctx.fonts_mut(|fonts| {
        let font = egui::FontId::new(16.0, firecraft_ui::fonts::icons());
        for icon in DataIcon::ALL {
            assert!(
                fonts.has_glyph(&font, icon.glyph()),
                "no glyph for {icon:?}"
            );
        }
    });
}
