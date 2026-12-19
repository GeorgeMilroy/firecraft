//! Color tokens (spec 006, "Color tokens") for the dark and light themes.
//!
//! The contrast test (UX-064) is the authority for these values, and the spec's table holds the
//! same ones. These differ from the first design, each because the test failed it:
//!
//! | Token | Theme | First design | Now | Why |
//! | --- | --- | --- | --- | --- |
//! | `text-muted` | dark | `#8A929C` | `#98A0AA` | 3.99:1 on `hover`, 4.01:1 on `selected` |
//! | `border-strong` | dark | `#5A6472` | `#6E7886` | 2.88:1 on `surface`, 2.63:1 on `raised` |
//! | `danger` | dark | `#F0524F` | `#FF7370` | 4.09:1 on `field`, 3.61:1 on `hover` as text |
//! | `text-muted` | light | `#6B717A` | `#60666F` | 4.20:1 on `hover`, 4.17:1 on `selected` |
//! | `accent` | light | `#D9480F` | `#BC3F0B` | `accent-ink` on it 4.30:1 |
//! | `warning` | light | `#A66A00` | `#966000` | 4.48:1 on `surface` as text |
//! | `border-strong` | light | `#8E8B84` | `#85827B` | 2.72:1 on `danger-tint`, 2.90:1 on `hover` |
//! | `border-strong` | dark | `#6E7886` | `#757E8B` | 2.89:1 on `warning-tint`, 2.81:1 on `hover` |
//!
//! The two `border-strong` corrections came when the contrast test began to check the pairs the
//! components really draw: a secondary button's edge sits on a banner's tint.
//!
//! The accent has two jobs, which need different colors in the light theme:
//!
//! - `accent` is the color of accent text, icons, links, the focus ring and thin marks such as
//!   a selected tab's underline. It reaches 4.5:1 on every surface, so in the light theme it is
//!   a dark ember (`#BC3F0B`).
//! - `accent-fill` fills the primary button, a switch that is on, and other filled accent
//!   controls, with `accent-fill-ink` on it. In the light theme it is the same vivid orange as
//!   the dark theme's accent, with dark ink, so that a primary button never looks like a danger
//!   button (`#C92A2A`, 1.00:1 against the old light accent). That orange reaches only 2.15:1 on
//!   the light canvas, so filled accent controls draw their edge in `accent`; in the dark theme
//!   the fill is `accent` itself and the edge disappears into it.
//!
//! Tokens that joined the first design because a component needs them:
//!
//! - `danger-ink`: text on a `danger` fill (the danger button).
//! - `accent-fill` and `accent-fill-ink`, above. They replace `accent-ink`.
//! - `shadow` and `backdrop`: the shadow of the two elevation levels and the dimming behind a
//!   dialog.
//!
//! Hover and pressed fills of filled controls, and the tinted backgrounds of status chips and
//! banners, are derived from these tokens by [`Palette::get`], so they follow any correction. A
//! hover mixes 12% of `text` into the fill (lighter in the dark theme, darker in the light one);
//! a press mixes 16% of black into it, so a pressed control is always darker than one at rest
//! or hovered.

use egui::Color32;

use super::shape;
use crate::ident;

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
    pub danger_ink: Color32,
    pub warning: Color32,
    pub success: Color32,
    pub info: Color32,
    pub shadow: Color32,
    pub backdrop: Color32,
}

/// `top` laid over `bottom` with opacity `share`, in the gamma space egui blends in. `const`,
/// so that a palette can hold mixed colors.
#[must_use]
pub const fn mix(top: Color32, bottom: Color32, share: f32) -> Color32 {
    Color32::from_rgb(
        mix_channel(top.r(), bottom.r(), share),
        mix_channel(top.g(), bottom.g(), share),
        mix_channel(top.b(), bottom.b(), share),
    )
}

const fn mix_channel(top: u8, bottom: u8, share: f32) -> u8 {
    let value = top as f32 * share + bottom as f32 * (1.0 - share);
    // Rounds to the nearest value; the cast saturates, so no overflow is possible.
    (value + shape::HALF) as u8
}

const fn hex(rgb: u32) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

const DARK_SURFACE: Color32 = hex(0x18_1B_1F);
const DARK_ACCENT: Color32 = hex(0xFF_8A_3D);
const LIGHT_SURFACE: Color32 = hex(0xFF_FF_FF);
const LIGHT_ACCENT: Color32 = hex(0xBC_3F_0B);
/// The ink of a filled accent control, and of a danger fill in the dark theme.
const EMBER_INK: Color32 = hex(0x1A_0F_06);
/// No color at all: a fill or edge that is not drawn.
pub const CLEAR: Color32 = Color32::TRANSPARENT;

/// What a press darkens a fill toward.
const PRESS_SHADE: Color32 = Color32::BLACK;

/// The dark theme: neutral graphite surfaces.
pub const DARK: Palette = Palette {
    canvas: hex(0x11_13_15),
    surface: DARK_SURFACE,
    raised: hex(0x1F_23_28),
    field: hex(0x26_2B_31),
    hover: hex(0x2E_34_3B),
    selected: mix(DARK_ACCENT, DARK_SURFACE, shape::SELECTED_MIX_DARK),
    border: hex(0x32_38_41),
    border_strong: hex(0x75_7E_8B),
    text: hex(0xE8_EA_ED),
    text_secondary: hex(0xB4_BA_C2),
    text_muted: hex(0x98_A0_AA),
    accent: DARK_ACCENT,
    accent_fill: DARK_ACCENT,
    accent_fill_ink: EMBER_INK,
    danger: hex(0xFF_73_70),
    danger_ink: EMBER_INK,
    warning: hex(0xF2_B6_3C),
    success: hex(0x3F_BF_7F),
    info: hex(0x4D_A3_FF),
    shadow: Color32::from_black_alpha(110),
    backdrop: Color32::from_black_alpha(shape::BACKDROP_ALPHA),
};

/// The light theme: warm paper surfaces.
pub const LIGHT: Palette = Palette {
    canvas: hex(0xF6_F5_F2),
    surface: LIGHT_SURFACE,
    raised: hex(0xFF_FF_FF),
    field: hex(0xFF_FF_FF),
    hover: hex(0xEE_ED_E9),
    selected: mix(LIGHT_ACCENT, LIGHT_SURFACE, shape::SELECTED_MIX_LIGHT),
    border: hex(0xDE_DC_D6),
    border_strong: hex(0x85_82_7B),
    text: hex(0x1B_1D_21),
    text_secondary: hex(0x4A_4F_57),
    text_muted: hex(0x60_66_6F),
    accent: LIGHT_ACCENT,
    accent_fill: DARK_ACCENT,
    accent_fill_ink: EMBER_INK,
    danger: hex(0xC9_2A_2A),
    danger_ink: hex(0xFF_FF_FF),
    warning: hex(0x96_60_00),
    success: hex(0x1E_7F_4F),
    info: hex(0x1C_6D_D0),
    shadow: Color32::from_black_alpha(46),
    backdrop: Color32::from_black_alpha(shape::BACKDROP_ALPHA),
};

/// A color token by name, including the colors derived from the named ones. The contrast
/// table refers to colors this way, so that the test and the documentation read the same
/// names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    Canvas,
    Surface,
    Raised,
    Field,
    Hover,
    Selected,
    Border,
    BorderStrong,
    Text,
    TextSecondary,
    TextMuted,
    Accent,
    /// The fill of a primary button and other filled accent controls.
    AccentFill,
    /// Text and marks on `accent-fill`.
    AccentFillInk,
    /// A filled accent control under the pointer.
    AccentFillHover,
    /// A filled accent control being pressed.
    AccentFillPressed,
    Danger,
    DangerInk,
    DangerHover,
    DangerPressed,
    Warning,
    Success,
    Info,
    /// The background of a chip or banner that carries a status.
    DangerTint,
    WarningTint,
    SuccessTint,
    InfoTint,
}

impl Token {
    /// Every token, in declaration order.
    pub const ALL: [Self; 27] = [
        Self::Canvas,
        Self::Surface,
        Self::Raised,
        Self::Field,
        Self::Hover,
        Self::Selected,
        Self::Border,
        Self::BorderStrong,
        Self::Text,
        Self::TextSecondary,
        Self::TextMuted,
        Self::Accent,
        Self::AccentFill,
        Self::AccentFillInk,
        Self::AccentFillHover,
        Self::AccentFillPressed,
        Self::Danger,
        Self::DangerInk,
        Self::DangerHover,
        Self::DangerPressed,
        Self::Warning,
        Self::Success,
        Self::Info,
        Self::DangerTint,
        Self::WarningTint,
        Self::SuccessTint,
        Self::InfoTint,
    ];

    /// The token's name as spec 006 writes it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Canvas => ident!("canvas").as_str(),
            Self::Surface => ident!("surface").as_str(),
            Self::Raised => ident!("raised").as_str(),
            Self::Field => ident!("field").as_str(),
            Self::Hover => ident!("hover").as_str(),
            Self::Selected => ident!("selected").as_str(),
            Self::Border => ident!("border").as_str(),
            Self::BorderStrong => ident!("border-strong").as_str(),
            Self::Text => ident!("text").as_str(),
            Self::TextSecondary => ident!("text-secondary").as_str(),
            Self::TextMuted => ident!("text-muted").as_str(),
            Self::Accent => ident!("accent").as_str(),
            Self::AccentFill => ident!("accent-fill").as_str(),
            Self::AccentFillInk => ident!("accent-fill-ink").as_str(),
            Self::AccentFillHover => ident!("accent-fill-hover").as_str(),
            Self::AccentFillPressed => ident!("accent-fill-pressed").as_str(),
            Self::Danger => ident!("danger").as_str(),
            Self::DangerInk => ident!("danger-ink").as_str(),
            Self::DangerHover => ident!("danger-hover").as_str(),
            Self::DangerPressed => ident!("danger-pressed").as_str(),
            Self::Warning => ident!("warning").as_str(),
            Self::Success => ident!("success").as_str(),
            Self::Info => ident!("info").as_str(),
            Self::DangerTint => ident!("danger-tint").as_str(),
            Self::WarningTint => ident!("warning-tint").as_str(),
            Self::SuccessTint => ident!("success-tint").as_str(),
            Self::InfoTint => ident!("info-tint").as_str(),
        }
    }
}

impl Palette {
    /// The color of a token in this palette.
    #[must_use]
    pub const fn get(&self, token: Token) -> Color32 {
        match token {
            Token::Canvas => self.canvas,
            Token::Surface => self.surface,
            Token::Raised => self.raised,
            Token::Field => self.field,
            Token::Hover => self.hover,
            Token::Selected => self.selected,
            Token::Border => self.border,
            Token::BorderStrong => self.border_strong,
            Token::Text => self.text,
            Token::TextSecondary => self.text_secondary,
            Token::TextMuted => self.text_muted,
            Token::Accent => self.accent,
            Token::AccentFill => self.accent_fill,
            Token::AccentFillInk => self.accent_fill_ink,
            Token::AccentFillHover => mix(self.text, self.accent_fill, shape::HOVER_MIX),
            Token::AccentFillPressed => mix(PRESS_SHADE, self.accent_fill, shape::PRESS_MIX),
            Token::Danger => self.danger,
            Token::DangerInk => self.danger_ink,
            Token::DangerHover => mix(self.text, self.danger, shape::HOVER_MIX),
            Token::DangerPressed => mix(PRESS_SHADE, self.danger, shape::PRESS_MIX),
            Token::Warning => self.warning,
            Token::Success => self.success,
            Token::Info => self.info,
            Token::DangerTint => mix(self.danger, self.surface, shape::STATUS_TINT),
            Token::WarningTint => mix(self.warning, self.surface, shape::STATUS_TINT),
            Token::SuccessTint => mix(self.success, self.surface, shape::STATUS_TINT),
            Token::InfoTint => mix(self.info, self.surface, shape::STATUS_TINT),
        }
    }

    /// The palette of a theme.
    #[must_use]
    pub const fn of(dark: bool) -> &'static Self {
        if dark { &DARK } else { &LIGHT }
    }
}
