//! The embedded fonts (UX-065, SEC-071) and the type scale.
//!
//! - **Inter** (SIL Open Font License 1.1) for interface text, as one variable font: regular
//!   text uses its default weight and semibold text the same file at weight 600.
//! - **JetBrains Mono** (SIL Open Font License 1.1) for data, paths, IDs and code.
//! - **Lucide** (ISC, with icons from Feather under MIT) for icons, as a font: see [`crate::icons`].
//!
//! The files are in `crates/ui/assets/fonts/` beside their licenses, and are compiled into the
//! binary, so nothing is loaded from the network or the disk at run time. egui's own fonts are
//! not built in (its `default_fonts` feature is off). Their licenses are listed in `NOTICE` at
//! the root of the repository.
//!
//! Text in scripts these fonts do not cover falls back to system fonts on desktop (UX-067, M2);
//! until then such characters are drawn as a replacement box.

use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{FontData, FontDefinitions, FontFamily, FontId, FontTweak, RichText, TextStyle};

use crate::{ident, tokens};

const INTER: &[u8] = include_bytes!("../assets/fonts/InterVariable.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../assets/fonts/JetBrainsMonoVariable.ttf");
const LUCIDE: &[u8] = include_bytes!("../assets/fonts/Lucide.ttf");

const INTER_REGULAR: &str = ident!("inter").as_str();
const INTER_SEMIBOLD: &str = ident!("inter-semibold").as_str();
const MONO: &str = ident!("jetbrains-mono").as_str();
const ICONS: &str = ident!("lucide").as_str();
const SEMIBOLD_FAMILY: &str = ident!("semibold").as_str();

/// The font family of semibold interface text.
#[must_use]
pub fn semibold() -> FontFamily {
    FontFamily::Name(SEMIBOLD_FAMILY.into())
}

/// The font family of icons: Lucide alone. Inter also has glyphs in the private use area where
/// Lucide puts its icons, so icons must not fall back through the text families.
#[must_use]
pub fn icons() -> FontFamily {
    FontFamily::Name(ICONS.into())
}

/// The font definitions FireCraft uses: only the embedded fonts.
#[must_use]
pub fn definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::empty();
    let semibold_tweak = FontTweak {
        coords: VariationCoords::new([(tokens::text::WEIGHT_AXIS, tokens::text::WEIGHT_SEMIBOLD)]),
        ..FontTweak::default()
    };
    for (name, data) in [
        (INTER_REGULAR, FontData::from_static(INTER)),
        (
            INTER_SEMIBOLD,
            FontData::from_static(INTER).tweak(semibold_tweak),
        ),
        (MONO, FontData::from_static(JETBRAINS_MONO)),
        (ICONS, FontData::from_static(LUCIDE)),
    ] {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
    }
    let family = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    fonts
        .families
        .insert(FontFamily::Proportional, family(&[INTER_REGULAR, ICONS]));
    fonts
        .families
        .insert(FontFamily::Monospace, family(&[MONO, INTER_REGULAR, ICONS]));
    fonts
        .families
        .insert(semibold(), family(&[INTER_SEMIBOLD, ICONS]));
    fonts.families.insert(icons(), family(&[ICONS]));
    fonts
}

/// Installs the embedded fonts. egui compares the definitions with the installed ones byte by
/// byte, so call this once, not every frame.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
}

/// A step of the type scale (spec 006: "Type (points)").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// 24 semibold.
    Display,
    /// 18 semibold.
    Title,
    /// 15 semibold.
    Heading,
    /// 14.
    Body,
    /// 13.
    Small,
    /// 12.
    Caption,
    /// 13, monospace.
    Mono,
    /// 12, monospace.
    MonoSmall,
}

impl Type {
    pub const ALL: [Self; 8] = [
        Self::Display,
        Self::Title,
        Self::Heading,
        Self::Body,
        Self::Small,
        Self::Caption,
        Self::Mono,
        Self::MonoSmall,
    ];

    /// The egui text style this step is registered as.
    #[must_use]
    pub fn style(self) -> TextStyle {
        match self {
            Self::Display => TextStyle::Name(ident!("display").as_str().into()),
            Self::Title => TextStyle::Name(ident!("title").as_str().into()),
            Self::Heading => TextStyle::Heading,
            Self::Body => TextStyle::Body,
            Self::Small => TextStyle::Name(ident!("small").as_str().into()),
            Self::Caption => TextStyle::Small,
            Self::Mono => TextStyle::Monospace,
            Self::MonoSmall => TextStyle::Name(ident!("mono-small").as_str().into()),
        }
    }

    /// `text` in this step, laid out for wrapping: its lines 1.45 times the size apart (spec
    /// 006, "Line height"). Single-line text in controls keeps egui's tighter line, which the
    /// controls center.
    #[must_use]
    pub fn wrapped(self, text: impl Into<String>) -> RichText {
        let size = self.font().size;
        RichText::new(text)
            .text_style(self.style())
            .line_height(Some(size * tokens::text::LINE_HEIGHT))
    }

    /// The font of this step.
    #[must_use]
    pub fn font(self) -> FontId {
        use tokens::text;
        match self {
            Self::Display => FontId::new(text::DISPLAY, semibold()),
            Self::Title => FontId::new(text::TITLE, semibold()),
            Self::Heading => FontId::new(text::HEADING, semibold()),
            Self::Body => FontId::proportional(text::BODY),
            Self::Small => FontId::proportional(text::SMALL),
            Self::Caption => FontId::proportional(text::CAPTION),
            Self::Mono => FontId::monospace(text::MONO),
            Self::MonoSmall => FontId::monospace(text::MONO_SMALL),
        }
    }
}
