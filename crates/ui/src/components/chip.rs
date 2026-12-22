//! Chips and tags (spec 006: "Chip and tag": environment, status, type; removable filter
//! chips).
//!
//! A chip carries its meaning in text and in an icon, never in color alone (UX-123): the color
//! is a stripe and a tint beside them.

use egui::{CornerRadius, Frame, Margin, Response, RichText, Ui};

use crate::a11y;
use crate::components::IconButton;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, radius, space, stroke};
use firecraft_i18n::tr;

pub use firecraft_ui_core::status::{Environment, Status};

/// The colors chips draw (UX-064): the label on a neutral, status or filter chip, the neutral
/// chip's icon and stripe, and each status color (see [`Status::ink`]).
pub const INKS: &[Ink] = &[
    LABEL,
    NEUTRAL_MARK,
    Status::Danger.ink(),
    Status::Warning.ink(),
    Status::Success.ink(),
    Status::Info.ink(),
];
const LABEL: Ink = Ink::text(
    Token::Text,
    &[
        Token::Hover,
        Token::Selected,
        Token::DangerTint,
        Token::WarningTint,
        Token::SuccessTint,
        Token::InfoTint,
    ],
);
const NEUTRAL_MARK: Ink = Ink::graphic(Token::TextSecondary, &[Token::Hover]);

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
        Tone::Neutral => (palette.hover, NEUTRAL_MARK.color(&palette)),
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
                        a11y::icon_label(ui, icon, tokens::icon::XS, accent);
                    }
                    ui.label(
                        RichText::new(label)
                            .text_style(Type::Caption.style())
                            .color(LABEL.color(&palette)),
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
                            .color(LABEL.color(&palette)),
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
