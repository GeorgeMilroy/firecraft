//! The contrast rules of UX-064 and UX-122: which foreground token may appear on which
//! background token, and the ratio each pair must reach in every theme.
//!
//! [`PAIRS`] is the one table of these pairs. The contrast test checks it, and documentation
//! that lists the design rules reads it, so that the rule and its proof cannot drift apart. A
//! component that puts a foreground on a background that is not in this table is wrong, even if
//! the colors happen to pass.

use egui::Color32;

use crate::key;

use super::color::Token::{self, *};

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
            Self::Text => key!("text"),
            Self::Graphic => key!("graphic"),
        }
    }
}

/// One rule: `foreground` may appear on each of `backgrounds` as `usage`.
#[derive(Clone, Copy, Debug)]
pub struct Pair {
    pub foreground: Token,
    pub backgrounds: &'static [Token],
    pub usage: Use,
}

/// Every surface that ordinary content sits on.
const SURFACES: &[Token] = &[Canvas, Surface, Raised, Field, Hover, Selected];
/// The surfaces of panels, cards, popovers and dialogs, where messages and labels sit.
const PANELS: &[Token] = &[Canvas, Surface, Raised];
/// The tinted backgrounds of status chips and banners.
const TINTS: &[Token] = &[DangerTint, WarningTint, SuccessTint, InfoTint];

/// The contrast table, for every theme.
pub const PAIRS: &[Pair] = &[
    // Text tokens on every surface. `text-muted` is held to the text ratio too, because it
    // carries hints and placeholders, which must be readable.
    Pair {
        foreground: Text,
        backgrounds: SURFACES,
        usage: Use::Text,
    },
    Pair {
        foreground: TextSecondary,
        backgrounds: SURFACES,
        usage: Use::Text,
    },
    Pair {
        foreground: TextMuted,
        backgrounds: SURFACES,
        usage: Use::Text,
    },
    // The accent as text (a selected tab, a link) and the danger color as text (validation
    // messages, destructive menu items, hovered or not).
    Pair {
        foreground: Accent,
        backgrounds: SURFACES,
        usage: Use::Text,
    },
    Pair {
        foreground: Danger,
        backgrounds: SURFACES,
        usage: Use::Text,
    },
    // The other status colors are text only on panels.
    Pair {
        foreground: Warning,
        backgrounds: PANELS,
        usage: Use::Text,
    },
    Pair {
        foreground: Success,
        backgrounds: PANELS,
        usage: Use::Text,
    },
    Pair {
        foreground: Info,
        backgrounds: PANELS,
        usage: Use::Text,
    },
    // Text on filled controls, in every state.
    Pair {
        foreground: AccentInk,
        backgrounds: &[Accent, AccentHover, AccentPressed],
        usage: Use::Text,
    },
    Pair {
        foreground: DangerInk,
        backgrounds: &[Danger, DangerHover, DangerPressed],
        usage: Use::Text,
    },
    // Text on status chips and banners.
    Pair {
        foreground: Text,
        backgrounds: TINTS,
        usage: Use::Text,
    },
    Pair {
        foreground: TextSecondary,
        backgrounds: TINTS,
        usage: Use::Text,
    },
    // Control edges against what surrounds the control.
    Pair {
        foreground: BorderStrong,
        backgrounds: PANELS,
        usage: Use::Graphic,
    },
    // The focus ring and accent icons, wherever a control can be.
    Pair {
        foreground: Accent,
        backgrounds: SURFACES,
        usage: Use::Graphic,
    },
    // Status icons and stripes, on surfaces and on their own tints.
    Pair {
        foreground: Danger,
        backgrounds: SURFACES,
        usage: Use::Graphic,
    },
    Pair {
        foreground: Warning,
        backgrounds: SURFACES,
        usage: Use::Graphic,
    },
    Pair {
        foreground: Success,
        backgrounds: SURFACES,
        usage: Use::Graphic,
    },
    Pair {
        foreground: Info,
        backgrounds: SURFACES,
        usage: Use::Graphic,
    },
    Pair {
        foreground: Danger,
        backgrounds: &[DangerTint],
        usage: Use::Graphic,
    },
    Pair {
        foreground: Warning,
        backgrounds: &[WarningTint],
        usage: Use::Graphic,
    },
    Pair {
        foreground: Success,
        backgrounds: &[SuccessTint],
        usage: Use::Graphic,
    },
    Pair {
        foreground: Info,
        backgrounds: &[InfoTint],
        usage: Use::Graphic,
    },
];

/// The WCAG 2.2 relative luminance of an opaque sRGB color.
#[must_use]
pub fn relative_luminance(color: Color32) -> f64 {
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
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (lighter, darker) = if la >= lb { (la, lb) } else { (lb, la) };
    (lighter + 0.05) / (darker + 0.05)
}
