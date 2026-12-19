//! Buttons (spec 006: "Button: primary, secondary, quiet, danger" and "Icon button").
//!
//! A button is egui's [`egui::Button`] drawn inside a scope whose widget visuals are those of
//! its variant, so egui's own hover, press and focus handling picks the right colors. States
//! (UX-080): rest, hover, pressed, focused (the focus ring), selected, disabled (with its
//! reason, UX-083) and busy.

use egui::accesskit::Role;
use egui::{Atom, Response, RichText, Stroke, Ui, Vec2, Visuals};

use crate::a11y;
use crate::appearance::Look;
use crate::components::feedback::paint_spinner;
use crate::icons::Icon;
use crate::tokens::{self, color::Palette, color::Token, stroke};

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
}

/// A text button, optionally with a leading icon.
#[derive(Clone, Debug)]
#[must_use = "a button does nothing until shown"]
pub struct Button {
    label: String,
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

    pub fn danger(label: impl Into<String>) -> Self {
        Self::new(label).variant(Variant::Danger)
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
            crate::preview::settle(ui);
            let ink = ui.visuals().widgets.inactive.fg_stroke.color;
            let mut atoms = Vec::<Atom<'_>>::new();
            if busy {
                atoms.push(Atom::paint(Vec2::splat(size), move |ui, args| {
                    paint_spinner(ui, args.rect, args.fallback_text_color);
                }));
            } else if let Some(icon) = icon {
                atoms.push(icon.text(size, ink).into());
            }
            atoms.push(RichText::new(label.as_str()).into());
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
            node.set_label(label.as_str());
            if busy {
                // Busy and, while busy, not available; the label says what it is doing.
                node.set_busy();
            }
        });
        match disabled {
            Some(reason) => a11y::explain_disabled(ui, &response, &reason),
            None => response,
        }
    }
}

/// Sets the widget visuals of a button variant in a scope.
fn style_variant(visuals: &mut Visuals, palette: &Palette, variant: Variant) {
    let filled = |visuals: &mut Visuals, rest: Token, hover: Token, press: Token, ink: Token| {
        let ink = palette.get(ink);
        let states = [
            (&mut visuals.widgets.inactive, rest),
            (&mut visuals.widgets.hovered, hover),
            (&mut visuals.widgets.active, press),
        ];
        for (state, fill) in states {
            state.weak_bg_fill = palette.get(fill);
            state.bg_fill = palette.get(fill);
            state.bg_stroke = Stroke::new(stroke::HAIRLINE, palette.get(fill));
            state.fg_stroke = Stroke::new(stroke::HAIRLINE, ink);
        }
    };
    match variant {
        Variant::Primary => filled(
            visuals,
            Token::Accent,
            Token::AccentHover,
            Token::AccentPressed,
            Token::AccentInk,
        ),
        Variant::Danger => filled(
            visuals,
            Token::Danger,
            Token::DangerHover,
            Token::DangerPressed,
            Token::DangerInk,
        ),
        Variant::Secondary => {}
        Variant::Quiet => {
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
            None => a11y::tooltip(response, &name),
        }
    }
}
