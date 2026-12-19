//! Chips and tags (spec 006: "Chip and tag": environment, status, type; removable filter
//! chips).
//!
//! A chip carries its meaning in text and in an icon, never in color alone (UX-123): the color
//! is a stripe and a tint beside them.

use egui::{Color32, CornerRadius, Frame, Margin, Response, RichText, Ui};

use crate::components::IconButton;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::{self, color::Palette, color::Token, radius, space, stroke};
use firecraft_i18n::tr;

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

    #[must_use]
    pub const fn color(self, palette: &Palette) -> Color32 {
        palette.get(match self {
            Self::Danger => Token::Danger,
            Self::Warning => Token::Warning,
            Self::Success => Token::Success,
            Self::Info => Token::Info,
        })
    }

    /// The tinted background of a chip or banner with this status.
    #[must_use]
    pub const fn tint(self, palette: &Palette) -> Color32 {
        palette.get(match self {
            Self::Danger => Token::DangerTint,
            Self::Warning => Token::WarningTint,
            Self::Success => Token::SuccessTint,
            Self::Info => Token::InfoTint,
        })
    }
}

/// What a chip looks like: neutral, or carrying a status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Neutral,
    Status(Status),
}

/// A chip: a short label, with an optional icon, on a tinted background with a colored stripe.
pub fn chip(ui: &mut Ui, label: &str, icon: Option<Icon>, tone: Tone) -> Response {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let (fill, accent) = match tone {
        Tone::Neutral => (palette.hover, palette.text_secondary),
        Tone::Status(status) => (status.tint(&palette), status.color(&palette)),
    };
    let inner = crate::components::layout::wrap_item(ui, |ui| {
        Frame::new()
            .fill(fill)
            .corner_radius(CornerRadius::same(radius::ROW))
            .inner_margin(Margin::symmetric(
                crate::tokens::margin(space::S),
                crate::tokens::margin(space::XXS),
            ))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XS;
                    if let Some(icon) = icon {
                        ui.label(icon.text(tokens::icon::XS, accent));
                    }
                    ui.label(
                        RichText::new(label)
                            .text_style(Type::Caption.style())
                            .color(palette.text),
                    )
                })
                .inner
            })
    });
    let rect = inner.response.rect;
    let stripe = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(rect.left() + stroke::STRIPE, rect.bottom()),
    );
    ui.painter().rect_filled(
        stripe,
        CornerRadius {
            nw: radius::ROW,
            sw: radius::ROW,
            ne: 0,
            se: 0,
        },
        accent,
    );
    inner.inner
}

/// The environment tag of a connection: its name and icon, in its color.
pub fn environment_tag(ui: &mut Ui, environment: Environment) -> Response {
    chip(
        ui,
        &environment.name(),
        Some(environment.icon()),
        Tone::Status(environment.status()),
    )
}

/// What happened to a filter chip this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FilterChip {
    pub removed: bool,
}

/// A removable filter chip: the filter as text and a button that removes it, named after it.
pub fn filter_chip(ui: &mut Ui, label: &str) -> FilterChip {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let removed = crate::components::layout::wrap_item(ui, |ui| {
        Frame::new()
            .fill(palette.selected)
            .corner_radius(CornerRadius::same(radius::ROW))
            .inner_margin(Margin {
                left: crate::tokens::margin(space::S),
                right: 0,
                top: 0,
                bottom: 0,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XXS;
                    ui.label(
                        RichText::new(label)
                            .text_style(Type::Caption.style())
                            .color(palette.text),
                    );
                    IconButton::new(Icon::X, tr!("Remove filter {filter}", filter = label))
                        .show(ui)
                        .clicked()
                })
                .inner
            })
            .inner
    });
    FilterChip { removed }
}
