//! Color tokens (spec 006, "Color tokens") for the dark and light themes.
//!
//! The colors are those of the brand guidelines (`brand/FireCraft-Brand.pdf`, "Color"): Coal,
//! Slate, Snow, Mist, Gold, Orange and Coral, and for the light theme their counterparts on
//! white. The contrast test (UX-064) has the last word, and the spec's table holds the same
//! values. Where a token is not simply the guidelines' color, this is why:
//!
//! | Token | Theme | Guidelines | Here | Why |
//! | --- | --- | --- | --- | --- |
//! | `danger` | dark | Coral `#FF5359` | `#FF7B80` | as text, Coral is 3.98:1 on `hover` and 3.64:1 on `selected`; it stays the fill of a destructive button, `danger-fill` |
//! | `warning` | dark | none | Orange `#FF801F` | an amber is too close to the Gold of the accent to tell apart |
//! | `warning` | light | none | `#7A5C00` | a brown orange is too close to the accent, `#964000` |
//! | `raised`, `hover`, `border`, `border-strong`, `text-muted`, `success`, `info` | both | none | below | steps between the guidelines' colors, each as far apart as the test asks |
//!
//! The accent has two jobs, which need different colors in the light theme, and in the dark
//! theme so has the danger color:
//!
//! - `accent` is the color of accent text, icons, links, the focus ring and thin marks such as
//!   a selected tab's underline. It reaches 4.5:1 on every surface, so in the light theme it is
//!   the guidelines' link color, a burnt orange (`#964000`).
//! - `accent-fill` fills the primary button, a switch that is on, and other filled accent
//!   controls, with `accent-fill-ink` on it: Gold with Coal text in both themes. Gold reaches
//!   only 1.43:1 on white, so filled accent controls draw their edge in `accent`; in the dark
//!   theme the fill is `accent` itself and the edge disappears into it. A primary button takes
//!   the edge from `accent-fill-edge`, which is `accent` in the light theme and none in the dark
//!   one, so that no line shows around its fill there while it is hovered or pressed.
//! - `danger` is the color of error text, of status icons and of a destructive menu item.
//! - `danger-fill` fills the destructive button, with `danger-ink` on it.
//!
//! Two more tokens differ from the one they are named after in the light theme alone, where that one
//! is too weak on some ground: `success-text` is success as text on a hovered or selected row, and
//! `border-stronger` a control edge on the top bar of a production connection.
//!
//! `shadow` and `backdrop` are the shadow of the two elevation levels and the dimming behind a
//! dialog.
//!
//! `connection-1` to `connection-8` are the palette a connection's optional colour is chosen
//! from (CON-112). They are drawn as a mark beside the environment tag, never in its place, so
//! each one reaches 3:1 on every surface such a mark sits on (the contrast test). Their hues
//! keep away from the four environment colors (red, orange, blue, green) and from the gold of
//! the accent, and they differ in lightness as well as hue, so that they stay apart for people
//! with the common forms of color blindness as far as eight colors can: cyan, violet, magenta,
//! pink, lime, teal, sand and grey. Each has a name, which is what the interface says; the
//! color is never the only way to tell them apart.
//!
//! Hover and pressed fills of filled controls, and the tinted backgrounds of status chips and
//! banners, are derived from these tokens by [`Palette::get`], so they follow any correction. A
//! hover mixes 12% of `text` into the fill (lighter in the dark theme, darker in the light one);
//! a press mixes 12% of black into it, so a pressed control is always darker than one at rest
//! or hovered.

use super::shape;
use crate::ident;

/// A color of the design system, as plain numbers: red, green and blue in sRGB, not multiplied by
/// the opacity. Each interface toolkit turns it into its own color type in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

impl Color {
    /// No color at all.
    pub const TRANSPARENT: Self = Self::black_alpha(0);
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    /// Opaque white.
    pub const WHITE: Self = Self::rgb(u8::MAX, u8::MAX, u8::MAX);

    /// An opaque color.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            r,
            g,
            b,
            a: u8::MAX,
        }
    }

    /// Black at the opacity `a`, from 0 to 255.
    #[must_use]
    pub const fn black_alpha(a: u8) -> Self {
        Self {
            r: 0,
            g: 0,
            b: 0,
            a,
        }
    }

    /// The red channel.
    #[must_use]
    pub const fn r(self) -> u8 {
        self.r
    }

    /// The green channel.
    #[must_use]
    pub const fn g(self) -> u8 {
        self.g
    }

    /// The blue channel.
    #[must_use]
    pub const fn b(self) -> u8 {
        self.b
    }

    /// The opacity, 255 when opaque.
    #[must_use]
    pub const fn a(self) -> u8 {
        self.a
    }
}

/// A theme that gives a color for every token: [`Palette`] itself, and what each interface
/// toolkit makes of it in its own color type. An [`Ink`](super::contrast::Ink) takes its color
/// from either, so that a component of any toolkit draws only declared colors (UX-064).
pub trait Shades {
    /// The color type.
    type Color;
    /// The color of `token`.
    fn shade(&self, token: Token) -> Self::Color;
}

impl Shades for Palette {
    type Color = Color;

    fn shade(&self, token: Token) -> Color {
        self.get(token)
    }
}

/// Every color token of one theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub canvas: Color,
    pub surface: Color,
    pub raised: Color,
    pub field: Color,
    pub hover: Color,
    pub selected: Color,
    pub border: Color,
    pub border_strong: Color,
    /// A control edge on a ground that `border-strong` is too weak on.
    pub border_stronger: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_fill: Color,
    pub accent_fill_ink: Color,
    /// The edge of a primary button, where its fill does not stand out by itself.
    pub accent_fill_edge: Color,
    pub danger: Color,
    pub danger_fill: Color,
    pub danger_ink: Color,
    pub warning: Color,
    pub success: Color,
    /// Success as text on any surface.
    pub success_text: Color,
    pub info: Color,
    pub shadow: Color,
    pub backdrop: Color,
    /// The connection colours `connection-1` to `connection-8` (CON-112).
    pub connection: [Color; 8],
}

/// `top` laid over `bottom` with opacity `share`, in gamma space, as an interface toolkit blends. `const`,
/// so that a palette can hold mixed colors.
#[must_use]
pub const fn mix(top: Color, bottom: Color, share: f32) -> Color {
    Color::rgb(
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

const fn hex(rgb: u32) -> Color {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color::rgb(r, g, b)
}

/// The colors the guidelines name.
const COAL: Color = hex(0x0010_1116);
const SLATE: Color = hex(0x1D_20_29);
const MIST: Color = hex(0xB6_BD_CB);
const SNOW: Color = hex(0xF6_F7_FA);
const GOLD: Color = hex(0xFF_D3_4D);
const ORANGE: Color = hex(0xFF_80_1F);
const CORAL: Color = hex(0xFF_53_59);
const WHITE: Color = hex(0xFF_FF_FF);
/// The guidelines' secondary text, links and destructive actions on white.
const ON_WHITE_SECONDARY: Color = hex(0x52_59_68);
const ON_WHITE_LINK: Color = hex(0x96_40_00);
const ON_WHITE_DANGER: Color = hex(0x00B5_1E32);
/// No color at all: a fill or edge that is not drawn.
pub const CLEAR: Color = Color::TRANSPARENT;

/// What a press darkens a fill toward.
const PRESS_SHADE: Color = Color::BLACK;

/// The dark theme: Slate panels on Coal. A field is Coal too, so it reads as cut into its panel.
pub const DARK: Palette = Palette {
    canvas: COAL,
    surface: SLATE,
    raised: hex(0x26_2A_36),
    field: COAL,
    hover: hex(0x2E_33_42),
    selected: mix(GOLD, SLATE, shape::SELECTED_MIX_DARK),
    border: hex(0x36_3C_4C),
    border_strong: hex(0x7C_84_97),
    border_stronger: hex(0x7C_84_97),
    text: SNOW,
    text_secondary: MIST,
    text_muted: hex(0xA0_A8_B8),
    accent: GOLD,
    accent_fill: GOLD,
    accent_fill_ink: COAL,
    accent_fill_edge: CLEAR,
    danger: hex(0xFF_7B_80),
    danger_fill: CORAL,
    danger_ink: COAL,
    warning: ORANGE,
    success: hex(0x3F_BF_7F),
    success_text: hex(0x3F_BF_7F),
    info: hex(0x4D_A3_FF),
    shadow: Color::black_alpha(110),
    backdrop: Color::black_alpha(shape::BACKDROP_ALPHA),
    connection: [
        hex(0x3F_C8_E0),
        hex(0xAE_94_FF),
        hex(0xE2_7B_EA),
        hex(0xFF_8A_B8),
        hex(0xA6_D8_4A),
        hex(0x2F_C4_A8),
        hex(0xD2_A8_77),
        hex(0xB8_BC_C6),
    ],
};

/// The light theme: Snow panels on white.
pub const LIGHT: Palette = Palette {
    canvas: WHITE,
    surface: SNOW,
    raised: WHITE,
    field: WHITE,
    hover: hex(0xE9_EB_F1),
    selected: mix(GOLD, SNOW, shape::SELECTED_MIX_LIGHT),
    border: hex(0xDA_DD_E6),
    border_strong: hex(0x73_7A_8B),
    border_stronger: hex(0x6B_72_83),
    text: COAL,
    text_secondary: ON_WHITE_SECONDARY,
    text_muted: hex(0x5E_65_75),
    accent: ON_WHITE_LINK,
    accent_fill: GOLD,
    accent_fill_ink: COAL,
    accent_fill_edge: ON_WHITE_LINK,
    danger: ON_WHITE_DANGER,
    danger_fill: ON_WHITE_DANGER,
    danger_ink: WHITE,
    warning: hex(0x7A_5C_00),
    success: hex(0x1E_7F_4F),
    success_text: hex(0x1B_74_4A),
    info: hex(0x1C_6D_D0),
    shadow: Color::black_alpha(46),
    backdrop: Color::black_alpha(shape::BACKDROP_ALPHA),
    connection: [
        hex(0x00_71_8A),
        hex(0x6A_4B_D6),
        hex(0x9A_2F_A6),
        hex(0xB0_30_6E),
        hex(0x4F_7A_00),
        hex(0x00_79_6A),
        hex(0x8A_5A_2B),
        hex(0x5C_61_70),
    ],
};

/// The colors of data values by their type, which only data views draw and always beside the
/// type's name or icon (spec 006, "Color tokens"). Each reaches 4.5:1 as text on the grounds a
/// data view has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataInks {
    pub string: Color,
    pub number: Color,
    pub boolean: Color,
    pub time: Color,
    pub reference: Color,
}

impl DataInks {
    /// The colors of a theme.
    #[must_use]
    pub const fn of(dark: bool) -> Self {
        if dark {
            Self {
                string: hex(0x9A_D6_A4),
                number: hex(0x8C_C8_FF),
                boolean: hex(0xE4_AE_F2),
                time: hex(0xF2_BC_88),
                reference: hex(0x7C_DC_D2),
            }
        } else {
            Self {
                string: hex(0x1B_68_3C),
                number: hex(0x15_55_A6),
                boolean: hex(0x7A_2F_A0),
                time: hex(0x84_41_00),
                reference: hex(0x00_62_5C),
            }
        }
    }
}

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
    /// A control edge on a ground that `border-strong` is too weak on.
    BorderStronger,
    Text,
    TextSecondary,
    TextMuted,
    Accent,
    /// The fill of a primary button and other filled accent controls.
    AccentFill,
    /// Text and marks on `accent-fill`.
    AccentFillInk,
    /// The edge of a primary button; none in the dark theme.
    AccentFillEdge,
    /// A filled accent control under the pointer.
    AccentFillHover,
    /// A filled accent control being pressed.
    AccentFillPressed,
    Danger,
    /// The fill of a destructive button.
    DangerFill,
    /// Text on `danger-fill`.
    DangerInk,
    /// A destructive button under the pointer.
    DangerFillHover,
    /// A destructive button being pressed.
    DangerFillPressed,
    Warning,
    Success,
    /// Success as text on any surface.
    SuccessText,
    Info,
    /// The background of a chip or banner that carries a status.
    DangerTint,
    WarningTint,
    SuccessTint,
    InfoTint,
    /// The connection colours (CON-112), drawn as a mark beside a connection's tag.
    Connection1,
    Connection2,
    Connection3,
    Connection4,
    Connection5,
    Connection6,
    Connection7,
    Connection8,
}

impl Token {
    /// The connection colours, `connection-1` to `connection-8`, in their order (CON-112).
    /// They are not in [`Self::ALL`], which holds the tokens every screen is built from.
    pub const CONNECTION: [Self; 8] = [
        Self::Connection1,
        Self::Connection2,
        Self::Connection3,
        Self::Connection4,
        Self::Connection5,
        Self::Connection6,
        Self::Connection7,
        Self::Connection8,
    ];

    /// The tokens every screen is built from, in declaration order. Not here either are those that
    /// take the place of one of these on some grounds: `border-stronger`, `accent-fill-edge` and
    /// `success-text`.
    pub const ALL: [Self; 28] = [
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
        Self::DangerFill,
        Self::DangerInk,
        Self::DangerFillHover,
        Self::DangerFillPressed,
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
            Self::BorderStronger => ident!("border-stronger").as_str(),
            Self::Text => ident!("text").as_str(),
            Self::TextSecondary => ident!("text-secondary").as_str(),
            Self::TextMuted => ident!("text-muted").as_str(),
            Self::Accent => ident!("accent").as_str(),
            Self::AccentFill => ident!("accent-fill").as_str(),
            Self::AccentFillInk => ident!("accent-fill-ink").as_str(),
            Self::AccentFillEdge => ident!("accent-fill-edge").as_str(),
            Self::AccentFillHover => ident!("accent-fill-hover").as_str(),
            Self::AccentFillPressed => ident!("accent-fill-pressed").as_str(),
            Self::Danger => ident!("danger").as_str(),
            Self::DangerFill => ident!("danger-fill").as_str(),
            Self::DangerInk => ident!("danger-ink").as_str(),
            Self::DangerFillHover => ident!("danger-fill-hover").as_str(),
            Self::DangerFillPressed => ident!("danger-fill-pressed").as_str(),
            Self::Warning => ident!("warning").as_str(),
            Self::Success => ident!("success").as_str(),
            Self::SuccessText => ident!("success-text").as_str(),
            Self::Info => ident!("info").as_str(),
            Self::DangerTint => ident!("danger-tint").as_str(),
            Self::WarningTint => ident!("warning-tint").as_str(),
            Self::SuccessTint => ident!("success-tint").as_str(),
            Self::InfoTint => ident!("info-tint").as_str(),
            Self::Connection1 => ident!("connection-1").as_str(),
            Self::Connection2 => ident!("connection-2").as_str(),
            Self::Connection3 => ident!("connection-3").as_str(),
            Self::Connection4 => ident!("connection-4").as_str(),
            Self::Connection5 => ident!("connection-5").as_str(),
            Self::Connection6 => ident!("connection-6").as_str(),
            Self::Connection7 => ident!("connection-7").as_str(),
            Self::Connection8 => ident!("connection-8").as_str(),
        }
    }
}

impl Palette {
    /// The color of a token in this palette.
    #[must_use]
    pub const fn get(&self, token: Token) -> Color {
        match token {
            Token::Canvas => self.canvas,
            Token::Surface => self.surface,
            Token::Raised => self.raised,
            Token::Field => self.field,
            Token::Hover => self.hover,
            Token::Selected => self.selected,
            Token::Border => self.border,
            Token::BorderStrong => self.border_strong,
            Token::BorderStronger => self.border_stronger,
            Token::Text => self.text,
            Token::TextSecondary => self.text_secondary,
            Token::TextMuted => self.text_muted,
            Token::Accent => self.accent,
            Token::AccentFill => self.accent_fill,
            Token::AccentFillInk => self.accent_fill_ink,
            Token::AccentFillEdge => self.accent_fill_edge,
            Token::AccentFillHover => mix(self.text, self.accent_fill, shape::HOVER_MIX),
            Token::AccentFillPressed => mix(PRESS_SHADE, self.accent_fill, shape::PRESS_MIX),
            Token::Danger => self.danger,
            Token::DangerFill => self.danger_fill,
            Token::DangerInk => self.danger_ink,
            Token::DangerFillHover => mix(self.text, self.danger_fill, shape::HOVER_MIX),
            Token::DangerFillPressed => mix(PRESS_SHADE, self.danger_fill, shape::PRESS_MIX),
            Token::Warning => self.warning,
            Token::Success => self.success,
            Token::SuccessText => self.success_text,
            Token::Info => self.info,
            Token::DangerTint => mix(self.danger, self.surface, shape::STATUS_TINT),
            Token::WarningTint => mix(self.warning, self.surface, shape::STATUS_TINT),
            Token::SuccessTint => mix(self.success, self.surface, shape::STATUS_TINT),
            Token::InfoTint => mix(self.info, self.surface, shape::STATUS_TINT),
            Token::Connection1 => self.connection[0],
            Token::Connection2 => self.connection[1],
            Token::Connection3 => self.connection[2],
            Token::Connection4 => self.connection[3],
            Token::Connection5 => self.connection[4],
            Token::Connection6 => self.connection[5],
            Token::Connection7 => self.connection[6],
            Token::Connection8 => self.connection[7],
        }
    }

    /// The palette of a theme.
    #[must_use]
    pub const fn of(dark: bool) -> &'static Self {
        if dark { &DARK } else { &LIGHT }
    }
}
