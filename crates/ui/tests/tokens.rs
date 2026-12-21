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
use firecraft_ui::components::INKS;
use firecraft_ui::fonts::{self, Type};
use firecraft_ui::icons::Icon;
use firecraft_ui::tokens::color::Token;
use firecraft_ui::tokens::color::{DARK, LIGHT, Palette};
use firecraft_ui::tokens::contrast::{Ink, PAIRS, Use, contrast_ratio};

/// Every rule: the general table, then every ink a component declares and draws with.
fn every_ink() -> impl Iterator<Item = &'static Ink> {
    PAIRS.iter().chain(INKS.iter().flat_map(|list| list.iter()))
}

/// The distinct (foreground, background, use) pairs of every rule.
fn distinct_pairs() -> Vec<(Token, Token, Use)> {
    let mut pairs = Vec::new();
    for ink in every_ink() {
        for background in ink.backgrounds {
            let pair = (ink.foreground, *background, ink.usage);
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    }
    pairs
}

#[test]
fn every_pair_drawn_passes_in_both_themes() {
    covers!("UX-064", "UX-122");
    let pairs = distinct_pairs();
    let mut failures = Vec::new();
    let mut summary = Vec::new();
    for (theme, palette) in [("dark", &DARK), ("light", &LIGHT)] {
        let mut lowest: Vec<(Use, f64, String)> = Vec::new();
        for (foreground, background, usage) in &pairs {
            let ratio = contrast_ratio(palette.get(*foreground), palette.get(*background));
            let what = format!("{} on {}", foreground.name(), background.name());
            match lowest.iter_mut().find(|(kind, ..)| kind == usage) {
                Some(entry) if ratio < entry.1 => *entry = (*usage, ratio, what.clone()),
                Some(_) => {}
                None => lowest.push((*usage, ratio, what.clone())),
            }
            if ratio < usage.minimum() {
                failures.push(format!(
                    "{theme}: {what} as {} is {ratio:.2}:1, below {}:1",
                    usage.name(),
                    usage.minimum()
                ));
            }
        }
        let lowest = lowest
            .iter()
            .map(|(usage, ratio, what)| format!("{} {ratio:.2}:1 ({what})", usage.name()))
            .collect::<Vec<_>>()
            .join(", ");
        summary.push(format!("{theme}: {} pairs; lowest {lowest}", pairs.len()));
    }
    #[allow(clippy::print_stderr, reason = "the summary is the test's report")]
    {
        eprintln!("{}", summary.join("\n"));
    }
    assert!(pairs.len() > 100, "only {} pairs checked", pairs.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each component's inks are checked, and every component draws from some.
#[test]
fn every_component_declares_the_colors_it_draws() {
    covers!("UX-064");
    assert!(INKS.len() >= 12, "only {} ink lists", INKS.len());
    for list in INKS {
        assert!(!list.is_empty(), "an empty ink list");
        for ink in *list {
            assert!(
                !ink.backgrounds.is_empty(),
                "{} on nothing",
                ink.foreground.name()
            );
        }
    }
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
        for pair in every_ink() {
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
    covers!("UX-065", "SEC-128");
    let definitions = fonts::definitions();
    assert_eq!(definitions.font_data.len(), 5);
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
            // Space Grotesk and DM Mono lack the Greek and the Cyrillic: Inter stands in.
            let text = "FireCraft 0123456789 äéñ “quotes” … Αθήνα Київ";
            assert!(
                fonts.has_glyphs(&kind.font(), text),
                "{kind:?} lacks glyphs"
            );
            // What stands for a character that is not shown, and what follows a cut value
            // (SEC-128): a mark the fonts could not draw would not be a visible one.
            for mark in [
                firecraft_model::outside::MARK,
                firecraft_model::outside::ELLIPSIS,
            ] {
                assert!(
                    fonts.has_glyph(&kind.font(), mark),
                    "{kind:?} lacks U+{:04X}",
                    u32::from(mark)
                );
            }
        }
    });
}
