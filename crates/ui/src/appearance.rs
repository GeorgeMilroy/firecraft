//! The appearance settings and how they reach egui: theme (UX-060), density (UX-063), interface
//! scale (UX-068), pointer (UX-044) and motion (UX-125).
//!
//! [`Appearance`] is a small value that the shell owns, with the rest of the settings
//! (`firecraft_ui_core::appearance`). Nothing here is global: [`Apply::apply`] writes the styles of both themes into one egui context
//! and chooses between them, and records the few facts components need that egui's style has
//! no place for ([`Look`]) in that context's memory. Applying takes effect on the next frame,
//! without a restart, and touches no other state (UX-061).

use egui::{
    Color32, Context, CornerRadius, Id, KeyboardShortcut, Margin, Shadow, Stroke, Style, TextStyle,
    Theme, ThemePreference, Vec2, Visuals, style::ScrollAnimation,
};

use crate::fonts::Type;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{GROUNDS, Ink, PANELS, SURFACES};
use crate::tokens::{self, elevation, radius, space, stroke};

/// The colors the egui style draws for every widget that a component does not restyle
/// (UX-064): text, weak text and placeholders, links, warning and error text, control edges,
/// the accent edge of a pressed or focused control, and the text cursor.
pub const INKS: &[Ink] = &[TEXT, WEAK, LINK, WARNING, ERROR, EDGE, ACCENT_EDGE, CURSOR];
const TEXT: Ink = Ink::text(Token::Text, SURFACES);
const WEAK: Ink = Ink::text(Token::TextMuted, SURFACES);
const LINK: Ink = Ink::text(Token::Accent, SURFACES);
const WARNING: Ink = Ink::text(Token::Warning, PANELS);
const ERROR: Ink = Ink::text(Token::Danger, SURFACES);
const EDGE: Ink = Ink::graphic(Token::BorderStrong, GROUNDS);
const ACCENT_EDGE: Ink = Ink::graphic(Token::Accent, GROUNDS);
const CURSOR: Ink = Ink::graphic(Token::Text, &[Token::Field]);

pub use firecraft_ui_core::appearance::{Appearance, Density, Look, Motion, Pointer, ThemeChoice};

/// The keyboard shortcuts of the interface scale (spec 006, section 10: "Zoom in / out /
/// reset"). `Mod` is Command on macOS and Ctrl elsewhere.
pub mod shortcuts {
    use firecraft_ui_core::shortcuts as core;

    use crate::toolkit::shortcut;

    pub const ZOOM_IN: egui::KeyboardShortcut = shortcut(core::ZOOM_IN);
    pub const ZOOM_IN_SECONDARY: egui::KeyboardShortcut = shortcut(core::ZOOM_IN_SECONDARY);
    pub const ZOOM_OUT: egui::KeyboardShortcut = shortcut(core::ZOOM_OUT);
    pub const ZOOM_RESET: egui::KeyboardShortcut = shortcut(core::ZOOM_RESET);
}

/// How an [`Appearance`] reaches egui.
pub trait Apply {
    /// Writes this appearance into `ctx`, for the next frame and every one after it.
    ///
    /// It replaces the style of both themes, chooses the theme, sets the interface scale and
    /// records the [`Look`]. It does not touch fonts, so it is cheap enough to call whenever a
    /// setting changes.
    fn apply(&self, ctx: &Context);

    /// Consumes the zoom shortcuts of this frame's input and changes the scale. Returns whether
    /// it changed, so that the caller can apply and save the setting.
    fn handle_shortcuts(&mut self, ctx: &Context) -> bool;
}

impl Apply for Appearance {
    fn apply(&self, ctx: &Context) {
        let look = self.look();
        ctx.set_style_of(Theme::Dark, style(&tokens::color::DARK, true, look));
        ctx.set_style_of(Theme::Light, style(&tokens::color::LIGHT, false, look));
        // egui reads the system theme from each frame's input, which the desktop and browser
        // frames fill in, so `System` follows it live.
        ctx.set_theme(match self.theme {
            ThemeChoice::Light => ThemePreference::Light,
            ThemeChoice::Dark => ThemePreference::Dark,
            ThemeChoice::System => ThemePreference::System,
        });
        // The scale belongs to these settings, so egui's own zoom shortcuts would change it
        // behind the settings' back. `handle_shortcuts` takes their place.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        ctx.set_zoom_factor(self.clamped_scale());
        ctx.data_mut(|data| data.insert_temp(look_id(), look));
    }

    fn handle_shortcuts(&mut self, ctx: &Context) -> bool {
        let pressed =
            |shortcut: &KeyboardShortcut| ctx.input_mut(|input| input.consume_shortcut(shortcut));
        let before = self.clamped_scale();
        if pressed(&shortcuts::ZOOM_RESET) {
            self.reset_zoom();
        } else if pressed(&shortcuts::ZOOM_IN) || pressed(&shortcuts::ZOOM_IN_SECONDARY) {
            self.zoom_in();
        } else if pressed(&shortcuts::ZOOM_OUT) {
            self.zoom_out();
        }
        let changed = (self.clamped_scale() - before).abs() > f32::EPSILON;
        if changed {
            self.apply(ctx);
        }
        changed
    }
}

/// The [`Look`] of an egui context: what components read about the appearance that egui's style
/// does not hold.
pub trait LookOf {
    /// The look last applied to `ctx`, or the default one.
    #[must_use]
    fn of(ctx: &Context) -> Self;
}

impl LookOf for Look {
    fn of(ctx: &Context) -> Self {
        ctx.data(|data| data.get_temp(look_id()))
            .unwrap_or_default()
    }
}

fn look_id() -> Id {
    Id::unique(ident!("firecraft-look"))
}

/// The egui style of one theme, built from its palette and the look.
#[must_use]
pub fn style(palette: &Palette, dark: bool, look: Look) -> Style {
    let mut style = Style::default();
    for step in Type::ALL {
        style.text_styles.insert(step.style(), step.font());
    }
    style
        .text_styles
        .insert(TextStyle::Button, Type::Body.font());
    style.drag_value_text_style = TextStyle::Body;

    let control = look.control_height();
    let spacing = &mut style.spacing;
    spacing.item_spacing = match look.density {
        Density::Comfortable => Vec2::new(space::S, space::S),
        Density::Compact => Vec2::new(space::S, space::XS),
    };
    // A body line is 17 points tall, so compact controls (24 points) leave room for less.
    spacing.button_padding = match look.density {
        Density::Comfortable => Vec2::new(space::M, space::XS),
        Density::Compact => Vec2::new(space::M, space::XXS),
    };
    spacing.interact_size = Vec2::new(look.min_target(), control);
    spacing.icon_width = tokens::icon::S;
    spacing.icon_width_inner = tokens::icon::S * tokens::shape::HALF;
    spacing.icon_spacing = space::S;
    spacing.indent = space::L;
    spacing.window_margin = Margin::same(crate::tokens::margin(space::L));
    spacing.menu_margin = Margin::same(crate::tokens::margin(space::XS));
    spacing.text_edit_width = tokens::text::FIELD_WIDTH;
    spacing.combo_width = tokens::text::FIELD_WIDTH;
    spacing.tooltip_width = tokens::text::MEASURE;
    spacing.menu_width = tokens::shape::MENU_WIDTH;
    spacing.combo_height = tokens::text::MEASURE;

    style.interaction.tooltip_delay = tokens::TOOLTIP_DELAY;
    style.visuals = visuals(palette, dark);
    if look.animates() {
        style.animation_time = tokens::motion::STANDARD.as_secs_f32();
    } else {
        style.animation_time = 0.0;
        style.scroll_animation = ScrollAnimation::none();
    }
    style
}

fn visuals(palette: &Palette, dark: bool) -> Visuals {
    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let hairline = |color: Color32| Stroke::new(stroke::HAIRLINE, color);
    let control_radius = CornerRadius::same(radius::CONTROL);

    visuals.override_text_color = None;
    visuals.weak_text_color = Some(WEAK.color(palette));
    visuals.hyperlink_color = LINK.color(palette);
    visuals.faint_bg_color = palette.surface;
    visuals.extreme_bg_color = palette.field;
    visuals.text_edit_bg_color = Some(palette.field);
    visuals.warn_fg_color = WARNING.color(palette);
    visuals.error_fg_color = ERROR.color(palette);
    visuals.panel_fill = palette.canvas;
    visuals.window_fill = palette.raised;
    visuals.window_stroke = hairline(palette.border);
    visuals.window_corner_radius = CornerRadius::same(radius::CARD);
    visuals.menu_corner_radius = control_radius;
    visuals.window_shadow = Shadow {
        offset: elevation::DIALOG_OFFSET,
        blur: elevation::DIALOG_BLUR,
        spread: elevation::SPREAD,
        color: palette.shadow,
    };
    visuals.popup_shadow = Shadow {
        offset: elevation::POPOVER_OFFSET,
        blur: elevation::POPOVER_BLUR,
        spread: elevation::SPREAD,
        color: palette.shadow,
    };
    visuals.text_cursor.stroke = Stroke::new(stroke::MARK, CURSOR.color(palette));
    visuals.selection.bg_fill = palette.selected;
    // A selected button's text, and the outline of a focused text field.
    visuals.selection.stroke = hairline(ACCENT_EDGE.color(palette));
    let text = TEXT.color(palette);

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = palette.surface;
    widgets.noninteractive.weak_bg_fill = palette.surface;
    widgets.noninteractive.bg_stroke = hairline(palette.border);
    widgets.noninteractive.fg_stroke = hairline(text);
    widgets.noninteractive.corner_radius = CornerRadius::same(radius::ROW);

    // Resting controls: their edges reach 3:1 (`border-strong`, UX-064).
    widgets.inactive.bg_fill = palette.field;
    widgets.inactive.weak_bg_fill = palette.field;
    widgets.inactive.bg_stroke = hairline(EDGE.color(palette));
    widgets.inactive.fg_stroke = hairline(text);

    widgets.hovered.bg_fill = palette.hover;
    widgets.hovered.weak_bg_fill = palette.hover;
    widgets.hovered.bg_stroke = hairline(EDGE.color(palette));
    widgets.hovered.fg_stroke = hairline(text);

    // Pressed, and in egui also focused: the hover fill with an accent edge. The focus ring
    // (`crate::focus`) is drawn outside it.
    widgets.active.bg_fill = palette.hover;
    widgets.active.weak_bg_fill = palette.hover;
    widgets.active.bg_stroke = hairline(ACCENT_EDGE.color(palette));
    widgets.active.fg_stroke = hairline(text);

    widgets.open.bg_fill = palette.hover;
    widgets.open.weak_bg_fill = palette.hover;
    widgets.open.bg_stroke = hairline(ACCENT_EDGE.color(palette));
    widgets.open.fg_stroke = hairline(text);

    for state in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        state.corner_radius = control_radius;
        state.expansion = 0.0;
    }
    visuals
}
