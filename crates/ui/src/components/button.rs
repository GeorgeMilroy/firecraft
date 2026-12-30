//! Buttons (spec 006: "Button: primary, secondary, quiet, danger" and "Icon button"), and a
//! caution button: a secondary button marked with the warning color and its icon, for an action
//! that needs care but destroys nothing.
//!
//! A button is egui's [`egui::Button`] drawn inside a scope whose widget visuals are those of
//! its variant, so egui's own hover, press and focus handling picks the right colors. States
//! (UX-080): rest, hover, pressed, focused (the focus ring), selected, disabled (with its
//! reason, UX-083) and busy.

use egui::accesskit::Role;
use egui::{Atom, Response, RichText, Stroke, Ui, Vec2, Visuals};

use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::components::feedback::paint_spinner;
use crate::fonts::Type;
use crate::icons::{Icon, IconText as _};
use crate::tokens::contrast::{GROUNDS, Ink, SURFACES};
use crate::tokens::{self, color::Palette, color::Token, stroke};

/// The colors buttons draw (UX-064), each with the backgrounds it is drawn on. A filled
/// variant's backgrounds are its fills at rest, hovered and pressed, in that order.
pub const INKS: &[Ink] = &[PRIMARY_LABEL, DANGER_LABEL, LABEL, EDGE, MARK, CAUTION];
const PRIMARY_LABEL: Ink = Ink::text(
    Token::AccentFillInk,
    &[
        Token::AccentFill,
        Token::AccentFillHover,
        Token::AccentFillPressed,
    ],
);
const DANGER_LABEL: Ink = Ink::text(
    Token::DangerInk,
    &[
        Token::DangerFill,
        Token::DangerFillHover,
        Token::DangerFillPressed,
    ],
);
const LABEL: Ink = Ink::text(Token::Text, SURFACES);
const EDGE: Ink = Ink::graphic(Token::BorderStrong, GROUNDS);
/// The accent edge of a primary button and of a selected toggle.
const MARK: Ink = Ink::graphic(Token::Accent, GROUNDS);
/// The edge and icon of a caution button: the warning color on the panels a dialog's actions
/// sit on, as a warning's icon is.
const CAUTION: Ink = Ink::graphic(
    Token::Warning,
    &[Token::Canvas, Token::Surface, Token::Raised, Token::Hover],
);

/// What a button does, which decides how prominent it is. One primary per view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Variant {
    /// The main action of the view: filled with the accent.
    Primary,
    /// Any other action: a field-colored button with an edge.
    #[default]
    Secondary,
    /// A low-emphasis action: no frame until hovered.
    Quiet,
    /// A destructive action: filled with the danger color.
    Danger,
    /// An action that needs care but destroys nothing, such as running a program the user
    /// confirms: a secondary button with the warning color's edge and icon.
    Caution,
}

/// A text button, optionally with a leading icon.
#[derive(Clone, Debug)]
#[must_use = "a button does nothing until shown"]
pub struct Button {
    label: String,
    name: Option<String>,
    variant: Variant,
    icon: Option<Icon>,
    disabled: Option<String>,
    busy: bool,
    selected: Option<bool>,
}

impl Button {
    /// A secondary button. `label` is translated text.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            name: None,
            variant: Variant::Secondary,
            icon: None,
            disabled: None,
            busy: false,
            selected: None,
        }
    }

    pub fn primary(label: impl Into<String>) -> Self {
        Self::new(label).variant(Variant::Primary)
    }

    pub fn quiet(label: impl Into<String>) -> Self {
        Self::new(label).variant(Variant::Quiet)
    }

    /// An action that needs care, with the warning icon unless another is given. `label` is
    /// translated text.
    pub fn caution(label: impl Into<String>) -> Self {
        Self::new(label)
            .variant(Variant::Caution)
            .icon(Icon::TriangleAlert)
    }

    /// A destructive action, filled with the danger color. `label` is translated text.
    pub fn danger(label: impl Into<String>) -> Self {
        Self::new(label).variant(Variant::Danger)
    }

    /// Its name for assistive technology, which begins with the label and says more.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Disables the button and says why (UX-083). `reason` is translated text.
    pub fn disabled(mut self, reason: impl Into<String>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    /// Disables the button when `reason` is `Some`.
    pub fn disabled_if(mut self, reason: Option<String>) -> Self {
        self.disabled = reason;
        self
    }

    /// Shows that the button's action is running: a spinner, and no second click.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// A toggle button, selected or not.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let Self {
            label,
            name,
            variant,
            icon,
            disabled,
            busy,
            selected,
        } = self;
        let look = Look::of(ui.ctx());
        let palette = *Palette::of(ui.visuals().dark_mode);
        let size = tokens::icon::S;
        let response = crate::components::styled(ui, |ui| {
            style_variant(ui.visuals_mut(), &palette, variant);
            if selected == Some(true) {
                selected_edge(ui.visuals_mut(), &palette);
            }
            if busy {
                // A busy button keeps its look, with a spinner: the fade of a disabled one
                // would say it cannot be used at all.
                ui.visuals_mut().disabled_alpha = 1.0;
            }
            crate::preview::settle(ui);
            let ink = ui.visuals().widgets.inactive.fg_stroke.color;
            let mut atoms = Vec::<Atom<'_>>::new();
            if busy {
                atoms.push(Atom::paint(Vec2::splat(size), move |ui, args| {
                    paint_spinner(ui, args.rect, args.fallback_text_color);
                }));
            } else if let Some(icon) = icon {
                // A caution button's icon carries the warning color, its second cue besides the
                // edge.
                let ink = if variant == Variant::Caution {
                    CAUTION.color(&palette)
                } else {
                    ink
                };
                atoms.push(icon.text(size, ink).into());
            }
            atoms.push(
                RichText::new(label.as_str())
                    .text_style(Type::Button.style())
                    .into(),
            );
            let mut button = egui::Button::new(egui::Atoms::from(atoms))
                .min_size(Vec2::new(look.min_target(), look.control_height()));
            // In a column, a label longer than the width wraps. In a wrapping row the button
            // moves to the next line whole instead, so its label stays on one line there.
            if !ui.layout().main_wrap() {
                button = button.wrap();
            }
            if variant == Variant::Quiet
                && selected != Some(true)
                && crate::preview::forced(ui) == crate::preview::Forced::Natural
            {
                button = button.frame_when_inactive(false);
            }
            if let Some(selected) = selected {
                button = button.selected(selected);
            }
            let enabled = disabled.is_none() && !busy;
            ui.add_enabled(enabled, button)
        });
        a11y::node(&response, |node| {
            // The name is the label alone: egui would include the icon's glyph.
            node.set_label(name.as_deref().unwrap_or(&label));
            if busy {
                // Busy and, while busy, not available; the label says what it is doing.
                node.set_busy();
            }
        });
        match (disabled, busy) {
            (Some(reason), _) => a11y::explain_disabled(ui, &response, &reason),
            (None, true) => a11y::explain_busy(ui, &response),
            (None, false) => response,
        }
    }
}

/// Gives a selected toggle its second cue besides the fill: an accent edge in every state.
fn selected_edge(visuals: &mut Visuals, palette: &Palette) {
    let edge = Stroke::new(stroke::HAIRLINE, MARK.color(palette));
    let widgets = &mut visuals.widgets;
    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        state.bg_stroke = edge;
    }
}

/// Sets the widget visuals of a button variant in a scope.
pub(crate) fn style_variant(visuals: &mut Visuals, palette: &Palette, variant: Variant) {
    // A filled button: its label ink, and the fills the ink is declared on.
    let filled = |visuals: &mut Visuals, label: Ink, edge: Stroke| {
        let ink = label.color(palette);
        let states = [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
        ];
        for (state, fill) in states.into_iter().zip(label.backgrounds) {
            state.weak_bg_fill = palette.get(*fill);
            state.bg_fill = palette.get(*fill);
            state.bg_stroke = edge;
            state.fg_stroke = Stroke::new(stroke::HAIRLINE, ink);
        }
    };
    match variant {
        // The accent fill is drawn with an accent edge, which reaches 3:1 where the fill does
        // not (the light theme); in the dark theme the two are the same color.
        Variant::Primary => filled(
            visuals,
            PRIMARY_LABEL,
            Stroke::new(stroke::HAIRLINE, MARK.color(palette)),
        ),
        Variant::Danger => {
            let edge = DANGER_LABEL
                .backgrounds
                .first()
                .map_or(Stroke::NONE, |fill| {
                    Stroke::new(stroke::HAIRLINE, palette.get(*fill))
                });
            filled(visuals, DANGER_LABEL, edge);
        }
        Variant::Secondary | Variant::Caution => {
            let label = Stroke::new(stroke::HAIRLINE, LABEL.color(palette));
            let edge = if variant == Variant::Caution {
                Stroke::new(stroke::HAIRLINE, CAUTION.color(palette))
            } else {
                Stroke::new(stroke::HAIRLINE, EDGE.color(palette))
            };
            for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered] {
                state.fg_stroke = label;
                state.bg_stroke = edge;
            }
            visuals.widgets.active.fg_stroke = label;
        }
        Variant::Quiet => {
            let label = Stroke::new(stroke::HAIRLINE, LABEL.color(palette));
            for state in [
                &mut visuals.widgets.inactive,
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
            ] {
                state.fg_stroke = label;
            }
            visuals.widgets.inactive.bg_stroke = Stroke::NONE;
            visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        }
    }
}

/// An icon-only button: an action with an icon, a tooltip and an accessible name (spec 006,
/// "Icon button"). `name` is translated text; it is both the tooltip and the accessible name.
#[derive(Clone, Debug)]
#[must_use = "a button does nothing until shown"]
pub struct IconButton {
    icon: Icon,
    name: String,
    disabled: Option<String>,
    selected: Option<bool>,
}

impl IconButton {
    pub fn new(icon: Icon, name: impl Into<String>) -> Self {
        Self {
            icon,
            name: name.into(),
            disabled: None,
            selected: None,
        }
    }

    /// Disables the button and says why (UX-083).
    pub fn disabled(mut self, reason: impl Into<String>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let Self {
            icon,
            name,
            disabled,
            selected,
        } = self;
        let look = Look::of(ui.ctx());
        let side = look.control_height();
        let response = crate::components::styled(ui, |ui| {
            let palette = Palette::of(ui.visuals().dark_mode);
            style_variant(ui.visuals_mut(), palette, Variant::Quiet);
            if selected == Some(true) {
                selected_edge(ui.visuals_mut(), palette);
            }
            crate::preview::settle(ui);
            let ink = ui.visuals().widgets.inactive.fg_stroke.color;
            let mut button = egui::Button::new(icon.text(tokens::icon::S, ink))
                // A selected toggle keeps its frame, so its state shows at rest.
                .frame_when_inactive(
                    selected == Some(true)
                        || crate::preview::forced(ui) != crate::preview::Forced::Natural,
                )
                .min_size(Vec2::splat(side));
            if let Some(selected) = selected {
                button = button.selected(selected);
            }
            ui.add_enabled(disabled.is_none(), button)
        });
        // The glyph is not a name: replace it with the action's name.
        a11y::node(&response, |node| {
            node.set_role(Role::Button);
            node.set_label(name.as_str());
        });
        match disabled {
            Some(reason) => a11y::explain_disabled(ui, &response, &reason),
            None => {
                let response = a11y::tooltip(response, &name);
                // The tooltip is the name: a description would only say it twice.
                a11y::node(&response, egui::accesskit::Node::clear_description);
                response
            }
        }
    }
}
