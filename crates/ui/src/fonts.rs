//! The embedded fonts (UX-065, SEC-071) and the type scale.
//!
//! The typefaces are the brand guidelines' (`brand/FireCraft-Brand.pdf`, "Type"):
//!
//! - **Space Grotesk** Bold (SIL Open Font License 1.1) for titles.
//! - **Inter** (SIL Open Font License 1.1) for interface text, as one variable font: regular
//!   text uses its default weight and bold text the same file at weight 700.
//! - **DM Mono** (SIL Open Font License 1.1) for data, paths, IDs and code.
//! - **Lucide** (ISC, with icons from Feather under MIT) for icons, as a font: see [`crate::icons`].
//!
//! The files are in `crates/ui/assets/fonts/` beside their licenses, and are compiled into the
//! binary, so nothing is loaded from the network or the disk at run time. egui's own fonts are
//! not built in (its `default_fonts` feature is off). Their licenses are listed in `NOTICE` at
//! the root of the repository.
//!
//! Space Grotesk and DM Mono have no Greek or Cyrillic and few symbols, so each falls back to
//! Inter for what it lacks. Text in scripts none of these fonts cover falls back to system fonts on desktop (UX-067, M2);
//! until then such characters are drawn as a replacement box.

use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{FontData, FontDefinitions, FontFamily, FontId, FontTweak, RichText, TextStyle};

use crate::{ident, tokens};

const INTER: &[u8] = include_bytes!("../assets/fonts/InterVariable.ttf");
const SPACE_GROTESK_BOLD: &[u8] = include_bytes!("../assets/fonts/SpaceGrotesk-Bold.ttf");
const DM_MONO: &[u8] = include_bytes!("../assets/fonts/DMMono-Regular.ttf");
const LUCIDE: &[u8] = include_bytes!("../assets/fonts/Lucide.ttf");

const INTER_REGULAR: &str = ident!("inter").as_str();
const INTER_BOLD: &str = ident!("inter-bold").as_str();
const TITLES: &str = ident!("space-grotesk-bold").as_str();
const MONO: &str = ident!("dm-mono").as_str();
const ICONS: &str = ident!("lucide").as_str();
const BOLD_FAMILY: &str = ident!("bold").as_str();
const TITLE_FAMILY: &str = ident!("title").as_str();

/// The font family of bold interface text.
#[must_use]
pub fn bold() -> FontFamily {
    FontFamily::Name(BOLD_FAMILY.into())
}

/// The font family of titles.
#[must_use]
pub fn title() -> FontFamily {
    FontFamily::Name(TITLE_FAMILY.into())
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
    let bold_tweak = FontTweak {
        coords: VariationCoords::new([(tokens::text::WEIGHT_AXIS, tokens::text::WEIGHT_BOLD)]),
        ..FontTweak::default()
    };
    for (name, data) in [
        (INTER_REGULAR, FontData::from_static(INTER)),
        (INTER_BOLD, FontData::from_static(INTER).tweak(bold_tweak)),
        (TITLES, FontData::from_static(SPACE_GROTESK_BOLD)),
        (MONO, FontData::from_static(DM_MONO)),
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
    fonts.families.insert(bold(), family(&[INTER_BOLD, ICONS]));
    fonts
        .families
        .insert(title(), family(&[TITLES, INTER_BOLD, ICONS]));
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
    /// 32, the title face: the one large title of a screen.
    Display,
    /// 20, the title face: pages and dialogs.
    Title,
    /// 16 bold.
    Heading,
    /// 16.
    Body,
    /// 14 bold: the label of a button.
    Button,
    /// 14.
    Small,
    /// 12.
    Caption,
    /// 14, monospace.
    Mono,
    /// 12, monospace.
    MonoSmall,
}

impl Type {
    pub const ALL: [Self; 9] = [
        Self::Display,
        Self::Title,
        Self::Heading,
        Self::Body,
        Self::Button,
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
            // Not egui's `Button` style, which menus, tabs and selects also draw with.
            Self::Button => TextStyle::Name(ident!("button-label").as_str().into()),
            Self::Small => TextStyle::Name(ident!("small").as_str().into()),
            Self::Caption => TextStyle::Small,
            Self::Mono => TextStyle::Monospace,
            Self::MonoSmall => TextStyle::Name(ident!("mono-small").as_str().into()),
        }
    }

    /// `text` in this step, laid out for wrapping: its lines 1.5 times the size apart (spec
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
            Self::Display => FontId::new(text::DISPLAY, title()),
            Self::Title => FontId::new(text::TITLE, title()),
            Self::Heading => FontId::new(text::HEADING, bold()),
            Self::Body => FontId::proportional(text::BODY),
            Self::Button => FontId::new(text::BUTTON, bold()),
            Self::Small => FontId::proportional(text::SMALL),
            Self::Caption => FontId::proportional(text::CAPTION),
            Self::Mono => FontId::monospace(text::MONO),
            Self::MonoSmall => FontId::monospace(text::MONO_SMALL),
        }
    }
}
