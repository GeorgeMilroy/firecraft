//! The color tokens (`firecraft_ui_core::tokens::color`) in egui's color type, so that what draws
//! takes them as they are.

use egui::Color32;

use crate::toolkit;

use firecraft_ui_core::tokens::color as core;
pub use firecraft_ui_core::tokens::color::{Shades, Token};

/// Every color token of one theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub canvas: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub field: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_fill: Color32,
    pub accent_fill_ink: Color32,
    pub danger: Color32,
    pub danger_fill: Color32,
    pub danger_ink: Color32,
    pub warning: Color32,
    pub success: Color32,
    pub info: Color32,
    pub shadow: Color32,
    pub backdrop: Color32,
    source: &'static core::Palette,
}

/// No color at all: a fill or edge that is not drawn.
pub const CLEAR: Color32 = toolkit::color(core::CLEAR);

/// The dark theme.
pub const DARK: Palette = Palette::new(&core::DARK);

/// The light theme.
pub const LIGHT: Palette = Palette::new(&core::LIGHT);

impl Palette {
    const fn new(source: &'static core::Palette) -> Self {
        Self {
            canvas: toolkit::color(source.canvas),
            surface: toolkit::color(source.surface),
            raised: toolkit::color(source.raised),
            field: toolkit::color(source.field),
            hover: toolkit::color(source.hover),
            selected: toolkit::color(source.selected),
            border: toolkit::color(source.border),
            border_strong: toolkit::color(source.border_strong),
            text: toolkit::color(source.text),
            text_secondary: toolkit::color(source.text_secondary),
            text_muted: toolkit::color(source.text_muted),
            accent: toolkit::color(source.accent),
            accent_fill: toolkit::color(source.accent_fill),
            accent_fill_ink: toolkit::color(source.accent_fill_ink),
            danger: toolkit::color(source.danger),
            danger_fill: toolkit::color(source.danger_fill),
            danger_ink: toolkit::color(source.danger_ink),
            warning: toolkit::color(source.warning),
            success: toolkit::color(source.success),
            info: toolkit::color(source.info),
            shadow: toolkit::color(source.shadow),
            backdrop: toolkit::color(source.backdrop),
            source,
        }
    }

    /// The color of a token in this palette.
    #[must_use]
    pub const fn get(&self, token: Token) -> Color32 {
        toolkit::color(self.source.get(token))
    }

    /// The palette of a theme.
    #[must_use]
    pub const fn of(dark: bool) -> &'static Self {
        if dark { &DARK } else { &LIGHT }
    }
}

impl Shades for Palette {
    type Color = Color32;

    fn shade(&self, token: Token) -> Color32 {
        self.get(token)
    }
}
