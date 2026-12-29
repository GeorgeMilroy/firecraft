//! The contrast rules of UX-064 and UX-122: which foreground token may appear on which
//! background token, and the ratio each pair must reach in every theme.
//!
//! Two lists hold the pairs, and the contrast test checks both in every theme:
//!
//! - [`PAIRS`], the general rules: every text token on every surface it may appear on, the
//!   status colors, control edges and the focus ring.
//! - The inks the components declare (the `INKS` of `firecraft-ui`): every color a component
//!   draws as text or as a meaningful graphic, with the backgrounds it draws it on. A component
//!   takes each such color from its declared [`Ink`] (`ink.color(palette)`), and the source
//!   scan refuses a foreground color read any other way, so a component cannot draw a pair the
//!   test does not check.

use crate::ident;

use super::color::{
    Color, Palette, Shades,
    Token::{self, *},
};

/// What a foreground is, which decides the ratio it needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// Text, at any size the type scale has: 4.5:1 (WCAG 1.4.3).
    Text,
    /// A control edge, an icon that carries meaning, or the focus ring: 3:1 (WCAG 1.4.11).
    Graphic,
}

impl Use {
    /// The lowest contrast ratio this use accepts.
    #[must_use]
    pub const fn minimum(self) -> f64 {
        match self {
            Self::Text => 4.5,
            Self::Graphic => 3.0,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Text => ident!("text").as_str(),
            Self::Graphic => ident!("graphic").as_str(),
        }
    }
}

/// One rule: `foreground` may appear on each of `backgrounds` as `usage`.
#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub foreground: Token,
    pub backgrounds: &'static [Token],
    pub usage: Use,
}

impl Ink {
    /// `foreground` as text on each of `backgrounds`.
    #[must_use]
    pub const fn text(foreground: Token, backgrounds: &'static [Token]) -> Self {
        Self {
            foreground,
            backgrounds,
            usage: Use::Text,
        }
    }

    /// `foreground` as a control edge, a meaningful icon or mark, or a focus ring on each of
    /// `backgrounds`.
    #[must_use]
    pub const fn graphic(foreground: Token, backgrounds: &'static [Token]) -> Self {
        Self {
            foreground,
            backgrounds,
            usage: Use::Graphic,
        }
    }

    /// The foreground's color in `palette`: how a component takes the color it draws.
    #[must_use]
    pub fn color<P: Shades>(self, palette: &P) -> P::Color {
        palette.shade(self.foreground)
    }
}

/// Every surface that ordinary content sits on.
pub const SURFACES: &[Token] = &[Canvas, Surface, Raised, Field, Hover, Selected];
/// The surfaces of panels, cards, popovers and dialogs, where messages and labels sit.
pub const PANELS: &[Token] = &[Canvas, Surface, Raised];
/// The tinted backgrounds of status chips and banners.
pub const TINTS: &[Token] = &[DangerTint, WarningTint, SuccessTint, InfoTint];
/// Everything a control can be placed on: panels, the tints of banners and toasts, and the
/// hovered or selected row it may sit in.
pub const GROUNDS: &[Token] = &[
    Canvas,
    Surface,
    Raised,
    Hover,
    Selected,
    DangerTint,
    WarningTint,
    SuccessTint,
    InfoTint,
];

/// The general contrast rules, for every theme.
pub const PAIRS: &[Ink] = &[
    // Text tokens on every surface. `text-muted` is held to the text ratio too, because it
    // carries hints and placeholders, which must be readable.
    Ink::text(Text, SURFACES),
    Ink::text(TextSecondary, SURFACES),
    Ink::text(TextMuted, SURFACES),
    // The accent as text (a selected tab, a link) and the danger color as text (validation
    // messages, destructive menu items, hovered or not).
    Ink::text(Accent, SURFACES),
    Ink::text(Danger, SURFACES),
    // The other status colors are text only on panels.
    Ink::text(Warning, PANELS),
    Ink::text(Success, PANELS),
    Ink::text(Info, PANELS),
    // Success as text where a row may be hovered or selected, such as an added line.
    Ink::text(SuccessText, SURFACES),
    // Text on filled controls, in every state.
    Ink::text(
        AccentFillInk,
        &[AccentFill, AccentFillHover, AccentFillPressed],
    ),
    Ink::text(DangerInk, &[DangerFill, DangerFillHover, DangerFillPressed]),
    // Text on status chips and banners.
    Ink::text(Text, TINTS),
    Ink::text(TextSecondary, TINTS),
    // Control edges against whatever a control can sit on.
    Ink::graphic(BorderStrong, GROUNDS),
    Ink::graphic(BorderStronger, GROUNDS),
    // The focus ring, accent marks and the edge of filled accent controls, wherever a control
    // can be.
    Ink::graphic(Accent, SURFACES),
    Ink::graphic(Accent, TINTS),
    // A destructive button has no edge of another color, so its fill has to stand out itself.
    Ink::graphic(DangerFill, GROUNDS),
    // Status icons and stripes, on surfaces and on their own tints.
    Ink::graphic(Danger, SURFACES),
    Ink::graphic(Warning, SURFACES),
    Ink::graphic(Success, SURFACES),
    Ink::graphic(Info, SURFACES),
    Ink::graphic(Danger, &[DangerTint]),
    Ink::graphic(Warning, &[WarningTint]),
    Ink::graphic(Success, &[SuccessTint]),
    Ink::graphic(Info, &[InfoTint]),
];

/// The WCAG 2.2 relative luminance of an opaque sRGB color.
#[must_use]
pub fn relative_luminance(color: Color) -> f64 {
    let channel = |value: u8| -> f64 {
        let value = f64::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

/// The WCAG 2.2 contrast ratio of two opaque colors, from 1 to 21.
#[must_use]
pub fn contrast_ratio(a: Color, b: Color) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (lighter, darker) = if la >= lb { (la, lb) } else { (lb, la) };
    (lighter + 0.05) / (darker + 0.05)
}

/// Muted text on a ground of any color: the weakest of the text tokens that can be read there.
pub const MUTED: [Token; 3] = [TextMuted, TextSecondary, Text];
/// A control edge on a ground of any color: the weakest that can be seen there.
pub const EDGES: [Token; 2] = [BorderStrong, BorderStronger];

/// The first of `inks`, which go from weak to strong, that is strong enough as `usage` on
/// `ground`; the last one if none is.
#[must_use]
pub fn first_seen(palette: &Palette, inks: &[Token], ground: Color, usage: Use) -> Option<Token> {
    let is_seen = |ink: &&Token| contrast_ratio(palette.get(**ink), ground) >= usage.minimum();
    inks.iter().find(is_seen).or(inks.last()).copied()
}

#[cfg(test)]
mod tests {
    use super::super::color::{Color, DARK, LIGHT, Palette, Token};
    use super::{EDGES, MUTED, PAIRS, Use, contrast_ratio, first_seen};
    use firecraft_testkit::covers;

    #[test]
    fn every_pair_of_the_rules_passes_in_both_themes() {
        covers!("UX-064", "UX-122");
        let mut faults = Vec::new();
        let mut checked = 0_usize;
        for (theme, palette) in [("dark", &DARK), ("light", &LIGHT)] {
            for ink in PAIRS {
                assert!(!ink.backgrounds.is_empty(), "{:?} on nothing", ink);
                for ground in ink.backgrounds {
                    checked = checked.saturating_add(1);
                    let ratio = contrast_ratio(palette.get(ink.foreground), palette.get(*ground));
                    if ratio < ink.usage.minimum() {
                        faults.push(format!(
                            "{theme}: {} on {} as {} is {ratio:.2}:1",
                            ink.foreground.name(),
                            ground.name(),
                            ink.usage.name()
                        ));
                    }
                }
            }
        }
        assert!(checked > 150, "only {checked} pairs checked");
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }

    #[test]
    fn the_contrast_ratio_follows_wcag() {
        covers!("UX-064");
        let close = |a: Color, b: Color, wanted: f64| {
            let ratio = contrast_ratio(a, b);
            assert!((ratio - wanted).abs() < 0.005, "{ratio}, not {wanted}");
        };
        close(Color::BLACK, Color::WHITE, 21.0);
        close(Color::WHITE, Color::BLACK, 21.0);
        close(DARK.text, DARK.text, 1.0);
        // A known value.
        close(Color::rgb(0x77, 0x77, 0x77), Color::WHITE, 4.478);
    }

    #[test]
    fn an_ink_on_any_ground_is_the_weakest_that_is_seen_there() {
        covers!("UX-064");
        let on = |ground: Color| {
            [
                first_seen(&LIGHT, &MUTED, ground, Use::Text),
                first_seen(&LIGHT, &EDGES, ground, Use::Graphic),
            ]
        };
        let weakest = [Some(Token::TextMuted), Some(Token::BorderStrong)];
        assert_eq!(on(LIGHT.surface), weakest);
        // The top bar of a production connection.
        let stronger = [Some(Token::TextSecondary), Some(Token::BorderStronger)];
        assert_eq!(on(Color::rgb(0xE9, 0xCC, 0xD2)), stronger);
        // Where none is seen it is the strongest.
        let strongest = [Some(Token::Text), Some(Token::BorderStronger)];
        assert_eq!(on(Color::rgb(0x40, 0x40, 0x40)), strongest);
    }

    /// The ratio is that of opaque colors: a translucent one would be measured as another color
    /// than the one that is seen.
    #[test]
    fn the_palettes_are_opaque_where_contrast_is_measured() {
        covers!("UX-064");
        for palette in [&DARK, &LIGHT] {
            for ink in PAIRS {
                let grounds = ink.backgrounds.iter().copied();
                for token in core::iter::once(ink.foreground).chain(grounds) {
                    let alpha = palette.get(token).a();
                    assert_eq!(alpha, u8::MAX, "{} is translucent", token.name());
                }
            }
        }
        assert_eq!(Palette::of(true).text, DARK.text);
        assert_eq!(Palette::of(false).text, LIGHT.text);
    }
}
