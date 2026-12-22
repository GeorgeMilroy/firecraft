//! The status and the environment a connection, a banner or a toast carries (spec 006). Its
//! meaning is in words and an icon, never in color alone (UX-123).

use firecraft_i18n::tr;

use crate::icons::Icon;
use crate::tokens::color::{Shades, Token};
use crate::tokens::contrast::Ink;

/// The environment of a connection (spec 006: `env-production` and so on). Its color never
/// follows the accent (UX-345).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Environment {
    Production,
    Staging,
    Development,
    Local,
}

impl Environment {
    pub const ALL: [Self; 4] = [
        Self::Production,
        Self::Staging,
        Self::Development,
        Self::Local,
    ];

    /// The environment's name, translated.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Production => tr!(context: "environment", "Production"),
            Self::Staging => tr!(context: "environment", "Staging"),
            Self::Development => tr!(context: "environment", "Development"),
            Self::Local => tr!(context: "environment", "Local"),
        }
    }

    #[must_use]
    pub const fn icon(self) -> Icon {
        match self {
            Self::Production => Icon::Flame,
            Self::Staging => Icon::FlaskConical,
            Self::Development => Icon::Code,
            Self::Local => Icon::Laptop,
        }
    }

    /// The status color the environment uses (spec 006: production is `danger`, staging
    /// `warning`, development `info`, local `success`).
    #[must_use]
    pub const fn status(self) -> Status {
        match self {
            Self::Production => Status::Danger,
            Self::Staging => Status::Warning,
            Self::Development => Status::Info,
            Self::Local => Status::Success,
        }
    }
}

/// A status a chip, banner or toast can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Danger,
    Warning,
    Success,
    Info,
}

impl Status {
    pub const ALL: [Self; 4] = [Self::Danger, Self::Warning, Self::Success, Self::Info];

    #[must_use]
    pub const fn icon(self) -> Icon {
        match self {
            Self::Danger => Icon::CircleAlert,
            Self::Warning => Icon::TriangleAlert,
            Self::Success => Icon::CircleCheck,
            Self::Info => Icon::Info,
        }
    }

    /// The status color as an icon or stripe: on its own tint (a chip or banner) and on the
    /// surfaces a toast or a notification row sits on.
    #[must_use]
    pub const fn ink(self) -> Ink {
        match self {
            Self::Danger => Ink::graphic(
                Token::Danger,
                &[
                    Token::DangerTint,
                    Token::Canvas,
                    Token::Surface,
                    Token::Raised,
                    Token::Hover,
                ],
            ),
            Self::Warning => Ink::graphic(
                Token::Warning,
                &[
                    Token::WarningTint,
                    Token::Canvas,
                    Token::Surface,
                    Token::Raised,
                    Token::Hover,
                ],
            ),
            Self::Success => Ink::graphic(
                Token::Success,
                &[
                    Token::SuccessTint,
                    Token::Canvas,
                    Token::Surface,
                    Token::Raised,
                    Token::Hover,
                ],
            ),
            Self::Info => Ink::graphic(
                Token::Info,
                &[
                    Token::InfoTint,
                    Token::Canvas,
                    Token::Surface,
                    Token::Raised,
                    Token::Hover,
                ],
            ),
        }
    }

    /// The status color, as [`Self::ink`] declares it.
    #[must_use]
    pub fn color<P: Shades>(self, palette: &P) -> P::Color {
        self.ink().color(palette)
    }

    /// The tinted background of a chip or banner with this status.
    #[must_use]
    pub fn tint<P: Shades>(self, palette: &P) -> P::Color {
        palette.shade(match self {
            Self::Danger => Token::DangerTint,
            Self::Warning => Token::WarningTint,
            Self::Success => Token::SuccessTint,
            Self::Info => Token::InfoTint,
        })
    }
}
