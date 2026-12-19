//! Unit tests of the design tokens: contrast (UX-064, UX-122) and the embedded fonts and icons
//! (UX-065).

#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use egui::{Color32, FontId};
use firecraft_testkit::covers;
use firecraft_ui::fonts::{self, Type};
use firecraft_ui::icons::Icon;
use firecraft_ui::tokens::color::{DARK, LIGHT, Palette};
use firecraft_ui::tokens::contrast::{PAIRS, contrast_ratio};

#[test]
fn every_pair_of_the_contrast_table_passes_in_both_themes() {
    covers!("UX-064", "UX-122");
    let mut failures = Vec::new();
    let mut checked = 0;
    for (theme, palette) in [("dark", &DARK), ("light", &LIGHT)] {
        for pair in PAIRS {
            for background in pair.backgrounds {
                let ratio = contrast_ratio(palette.get(pair.foreground), palette.get(*background));
                checked += 1;
                if ratio < pair.usage.minimum() {
                    failures.push(format!(
                        "{theme}: {} on {} as {} is {ratio:.2}:1, below {}:1",
                        pair.foreground.name(),
                        background.name(),
                        pair.usage.name(),
                        pair.usage.minimum()
                    ));
                }
            }
        }
    }
    assert!(checked > 150, "only {checked} pairs checked");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_contrast_ratio_follows_wcag() {
    covers!("UX-064");
    assert_eq!(contrast_ratio(Color32::BLACK, Color32::WHITE), 21.0);
    assert_eq!(contrast_ratio(Color32::WHITE, Color32::BLACK), 21.0);
    assert_eq!(contrast_ratio(DARK.text, DARK.text), 1.0);
    // A known value: #777777 on white is 4.48:1.
    let grey = contrast_ratio(Color32::from_gray(0x77), Color32::WHITE);
    assert!((grey - 4.48).abs() < 0.01, "{grey}");
}

#[test]
fn the_palettes_are_opaque_where_contrast_is_measured() {
    covers!("UX-064");
    for palette in [&DARK, &LIGHT] {
        for pair in PAIRS {
            let colors = core::iter::once(pair.foreground).chain(pair.backgrounds.iter().copied());
            for token in colors {
                assert_eq!(
                    palette.get(token).a(),
                    255,
                    "{} is translucent",
                    token.name()
                );
            }
        }
    }
    assert_eq!(Palette::of(true).text, DARK.text);
    assert_eq!(Palette::of(false).text, LIGHT.text);
}

#[test]
fn fonts_and_icons_are_embedded() {
    covers!("UX-065");
    let definitions = fonts::definitions();
    assert_eq!(definitions.font_data.len(), 4);
    for (name, data) in &definitions.font_data {
        assert!((*data.font).as_ref().len() > 10_000, "{name} is empty");
    }
    // Every glyph the interface draws comes from these fonts: none is fetched or taken from
    // the system.
    let ctx = egui::Context::default();
    firecraft_ui::install(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    ctx.fonts_mut(|fonts| {
        for icon in Icon::ALL {
            let font = FontId::new(16.0, fonts::icons());
            assert!(
                fonts.has_glyph(&font, icon.glyph()),
                "no glyph for {icon:?}"
            );
        }
        for kind in Type::ALL {
            let text = "FireCraft 0123456789 äéñ “quotes” …";
            assert!(
                fonts.has_glyphs(&kind.font(), text),
                "{kind:?} lacks glyphs"
            );
        }
    });
}
