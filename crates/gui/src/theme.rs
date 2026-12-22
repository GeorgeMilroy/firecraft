//! The design tokens (spec 006, section 6) as this toolkit takes them.
//!
//! The numbers are those of `firecraft_ui_core::tokens`, the one table of colors, sizes,
//! spacings, radii, durations and type sizes (UX-062); this module turns them into the toolkit's
//! types and holds none of its own. `tests/source_rules.rs` fails on a literal elsewhere in the
//! crate.
//!
//! [`Theme::new`] applies the [`Appearance`]: the density (UX-063), the interface scale, by
//! which every length is multiplied (UX-068), and the pointer, which sets the least size of
//! what is pressed (UX-044).

use core::time::Duration;

use firecraft_ui_core::app::layout::LayoutClass;
use firecraft_ui_core::appearance::{Look, ThemeChoice};
use firecraft_ui_core::tokens::color::{self, Color, Palette, Token};
use firecraft_ui_core::tokens::{
    self, control, data, elevation, focus, icon, motion, part, radius, shape, shell, space, stroke,
    target, text,
};
use gpui::{App, BoxShadow, Global, Hsla, Pixels, Rgba, px};

pub use firecraft_ui_core::appearance::{Appearance, Density, Pointer};

/// Which of the two themes a [`Theme`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Dark,
    Light,
}

impl Mode {
    /// The theme `choice` asks for, on a system whose own is `system` (UX-060).
    #[must_use]
    pub const fn of(choice: ThemeChoice, system: Self) -> Self {
        match choice {
            ThemeChoice::Light => Self::Light,
            ThemeChoice::Dark => Self::Dark,
            ThemeChoice::System => system,
        }
    }

    const fn palette(self) -> &'static Palette {
        Palette::of(matches!(self, Self::Dark))
    }
}

/// Widths and heights of particular components, in points at the scale in force.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widths {
    /// A field or select with no better width from its context.
    pub field: f32,
    pub menu: f32,
    pub tooltip: f32,
    pub toast: f32,
    pub dialog: f32,
    /// The connection switcher's menu.
    pub switcher: f32,
    /// The tallest a list that opens over the view grows before it scrolls.
    pub list_height: f32,
    /// The narrowest and the widest a tab is drawn.
    pub tab: [f32; 2],
    /// The narrowest and the widest a table's column is.
    pub column: [f32; 2],
    /// The width of the grip at a column's edge.
    pub grip: f32,
    /// The scroll bar's width, its thumb's, and the shortest its thumb gets.
    pub scroll_bar: [f32; 3],
    /// The switch's track.
    pub switch: [f32; 2],
    /// The box of a checkbox or radio.
    pub mark: f32,
    /// The dot in a radio, and the dot of a tag.
    pub dot: [f32; 2],
    /// The height of a tag.
    pub tag: f32,
    /// The label column of a list of facts.
    pub key_column: f32,
    /// The tile with a project's mark.
    pub tile: f32,
    pub brand: f32,
    /// The widest a column of reading text, and the widest a list, grows in the workspace.
    pub reading: f32,
    pub list: f32,
}

/// The shell's regions, in points at the scale in force (spec 006, section 3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shell {
    pub top_bar: f32,
    pub status_bar: f32,
    pub rail: f32,
    pub bottom_bar: f32,
    pub side_min: f32,
    pub splitter: f32,
}

/// Wider and higher than any window: the side of the sheet under an open menu or list that takes
/// the presses outside it.
pub(crate) const OUTSIDE: Pixels = px(100_000.0);

/// The colors a view draws with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub canvas: Rgba,
    pub surface: Rgba,
    pub raised: Rgba,
    pub field: Rgba,
    pub hover: Rgba,
    /// A quiet control or row being pressed.
    pub pressed: Rgba,
    pub selected: Rgba,
    pub border: Rgba,
    pub border_strong: Rgba,
    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_fill: Rgba,
    pub accent_fill_hover: Rgba,
    pub accent_fill_pressed: Rgba,
    pub accent_fill_ink: Rgba,
    pub danger: Rgba,
    pub danger_fill: Rgba,
    pub danger_fill_hover: Rgba,
    pub danger_fill_pressed: Rgba,
    pub danger_ink: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
    pub info: Rgba,
    pub danger_tint: Rgba,
    pub warning_tint: Rgba,
    pub success_tint: Rgba,
    pub info_tint: Rgba,
    pub connection: [Rgba; 8],
    /// The wash behind selected text.
    pub wash: Rgba,
    pub shadow: Hsla,
    pub backdrop: Hsla,
    /// No color at all.
    pub clear: Hsla,
}

/// The spacing scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub xxs: Pixels,
    pub xs: Pixels,
    pub s: Pixels,
    pub m: Pixels,
    pub l: Pixels,
    pub xl: Pixels,
    pub xxl: Pixels,
    pub xxxl: Pixels,
}

/// The size, face and weight of each step of the type scale are in [`crate::text::Type`]; these
/// are the sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSizes {
    pub display: Pixels,
    pub title: Pixels,
    pub heading: Pixels,
    pub body: Pixels,
    pub button: Pixels,
    pub small: Pixels,
    pub caption: Pixels,
    pub mono: Pixels,
    pub mono_small: Pixels,
}

/// Every token of the design system, light or dark, at one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub mode: Mode,
    pub density: Density,
    pub pointer: Pointer,
    /// The interface scale every length here is multiplied by.
    pub scale: f32,
    pub colors: Colors,
    pub space: Space,
    pub text: TextSizes,
    pub line_height: f32,
    pub radius_row: Pixels,
    pub radius_control: Pixels,
    pub radius_card: Pixels,
    /// The height of a control inside a row or a dense bar.
    pub control_compact: Pixels,
    /// The height of a control at this density.
    pub control: Pixels,
    pub control_large: Pixels,
    /// The height of a row at this density.
    pub row: Pixels,
    pub icon_xs: Pixels,
    pub icon_s: Pixels,
    pub icon_m: Pixels,
    pub icon_l: Pixels,
    /// The least size of what the pointer in use presses (UX-126, UX-044).
    pub target: Pixels,
    pub motion: Duration,
    pub motion_panel: Duration,
    pub spinner_turn: Duration,
    pub tooltip_delay: Duration,
    pub toast_stays: Duration,
    pub ring: Pixels,
    pub ring_offset: Pixels,
    pub hairline: Pixels,
    pub mark: Pixels,
    pub stripe: Pixels,
    pub widths: Widths,
    pub shell: Shell,
    elevation: [[f32; 2]; 2],
}

impl Global for Theme {}

impl Theme {
    /// The theme `mode` with `appearance` applied.
    #[must_use]
    pub fn new(mode: Mode, appearance: &Appearance) -> Self {
        let by = appearance.clamped_scale();
        let look = appearance.look();
        let long = |points: f32| px(points * by);
        let wide = |points: f32| points * by;
        let least = look.min_target();
        let compact = look.density == Density::Compact;
        let large = if compact {
            control::REGULAR
        } else {
            control::LARGE
        };
        Self {
            mode,
            density: look.density,
            pointer: look.pointer,
            scale: by,
            colors: Colors::new(mode.palette()),
            space: Space {
                xxs: long(space::XXS),
                xs: long(space::XS),
                s: long(space::S),
                m: long(space::M),
                l: long(space::L),
                xl: long(space::XL),
                xxl: long(space::XXL),
                xxxl: long(space::XXXL),
            },
            text: TextSizes {
                display: long(text::DISPLAY),
                title: long(text::TITLE),
                heading: long(text::HEADING),
                body: long(text::BODY),
                button: long(text::BUTTON),
                small: long(text::SMALL),
                caption: long(text::CAPTION),
                mono: long(text::MONO),
                mono_small: long(text::MONO_SMALL),
            },
            line_height: text::LINE_HEIGHT,
            radius_row: long(f32::from(radius::ROW)),
            radius_control: long(f32::from(radius::CONTROL)),
            radius_card: long(f32::from(radius::CARD)),
            control_compact: long(control::COMPACT.max(least)),
            control: long(look.control_height()),
            control_large: long(large.max(least)),
            row: long(look.row_height()),
            icon_xs: long(icon::XS),
            icon_s: long(icon::S),
            icon_m: long(icon::M),
            icon_l: long(icon::L),
            target: long(least),
            motion: motion::STANDARD,
            motion_panel: motion::PANEL,
            spinner_turn: motion::SPINNER_TURN,
            tooltip_delay: Duration::from_secs_f32(tokens::TOOLTIP_DELAY),
            toast_stays: tokens::TOAST_DURATION,
            ring: long(focus::WIDTH),
            ring_offset: long(focus::OFFSET),
            hairline: px(stroke::HAIRLINE),
            mark: long(stroke::MARK),
            stripe: long(stroke::STRIPE),
            widths: Widths {
                field: wide(text::FIELD_WIDTH),
                menu: wide(shape::MENU_WIDTH),
                tooltip: wide(part::TOOLTIP),
                toast: wide(part::TOAST),
                dialog: wide(shape::DIALOG_MAX_WIDTH),
                switcher: wide(shape::SWITCHER_WIDTH),
                list_height: wide(part::LIST_HEIGHT),
                tab: part::TAB.map(wide),
                column: [data::COLUMN_MIN, data::COLUMN_MAX].map(wide),
                grip: wide(part::GRIP),
                scroll_bar: [
                    wide(target::FINE),
                    wide(part::SCROLL_THUMB[0]),
                    wide(part::SCROLL_THUMB[1]),
                ],
                switch: part::SWITCH.map(wide),
                mark: wide(part::MARK),
                dot: part::DOT.map(wide),
                tag: wide(part::TAG),
                key_column: wide(shape::KEY_COLUMN),
                tile: wide(part::TILE),
                brand: wide(part::BRAND),
                reading: wide(shell::COLUMN),
                list: wide(part::LIST_COLUMN),
            },
            shell: Shell {
                top_bar: wide(shell::TOP_BAR.max(least + space::S)),
                status_bar: wide(shell::STATUS_BAR),
                rail: wide(shell::RAIL),
                bottom_bar: wide(shell::BOTTOM_BAR),
                side_min: wide(shell::SIDE_MIN),
                splitter: wide(shape::SPLITTER_GRAB.max(match look.pointer {
                    Pointer::Fine => 0.0,
                    Pointer::Coarse => target::FINE,
                })),
            },
            elevation: [
                [
                    wide(f32::from(elevation::POPOVER_OFFSET[1])),
                    wide(f32::from(elevation::POPOVER_BLUR)),
                ],
                [
                    wide(f32::from(elevation::DIALOG_OFFSET[1])),
                    wide(f32::from(elevation::DIALOG_BLUR)),
                ],
            ],
        }
    }

    /// The theme of spec 006 for `mode`, at 100% and with a fine pointer.
    #[must_use]
    pub fn standard(mode: Mode, density: Density) -> Self {
        Self::new(
            mode,
            &Appearance {
                density,
                ..Appearance::default()
            },
        )
    }

    /// The theme in force. Before the app sets one, the dark theme.
    #[must_use]
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Self>()
            .copied()
            .unwrap_or_else(|| Self::standard(Mode::Dark, Density::Comfortable))
    }

    /// The layout class of something `width` wide at this scale (UX-040).
    #[must_use]
    pub fn layout(&self, width: Pixels) -> LayoutClass {
        LayoutClass::of_window(f32::from(width), self.scale)
    }

    /// The facts about the appearance that the interface core sizes things by.
    #[must_use]
    pub fn look(&self) -> Look {
        Look {
            density: self.density,
            pointer: self.pointer,
            ..Look::default()
        }
    }

    /// The shadow of a menu, a tooltip or a toast.
    #[must_use]
    pub fn popover_shadow(&self) -> Vec<BoxShadow> {
        self.shadow(0)
    }

    /// The shadow of a dialog.
    #[must_use]
    pub fn dialog_shadow(&self) -> Vec<BoxShadow> {
        self.shadow(1)
    }

    /// A soft shadow for depth, and a tight faint one that keeps the edge crisp.
    fn shadow(&self, level: usize) -> Vec<BoxShadow> {
        let [down, blur] = self.elevation.get(level).copied().unwrap_or_default();
        let tight = Hsla {
            a: self.colors.shadow.a * shape::HALF,
            ..self.colors.shadow
        };
        vec![
            BoxShadow::new(px(0.0), px(down), self.colors.shadow).blur_radius(px(blur)),
            BoxShadow::new(px(0.0), self.hairline, tight).blur_radius(self.space.xxs),
        ]
    }
}

impl Colors {
    fn new(palette: &Palette) -> Self {
        let of = |token: Token| solid(palette.get(token));
        let black = |share: f32| Hsla::from(alpha(solid(Color::BLACK), share));
        Self {
            canvas: of(Token::Canvas),
            surface: of(Token::Surface),
            raised: of(Token::Raised),
            field: of(Token::Field),
            hover: of(Token::Hover),
            pressed: solid(color::mix(
                Color::BLACK,
                palette.hover,
                part::QUIET_PRESS_MIX,
            )),
            selected: of(Token::Selected),
            border: of(Token::Border),
            border_strong: of(Token::BorderStrong),
            text: of(Token::Text),
            text_secondary: of(Token::TextSecondary),
            text_muted: of(Token::TextMuted),
            accent: of(Token::Accent),
            accent_fill: of(Token::AccentFill),
            accent_fill_hover: of(Token::AccentFillHover),
            accent_fill_pressed: of(Token::AccentFillPressed),
            accent_fill_ink: of(Token::AccentFillInk),
            danger: of(Token::Danger),
            danger_fill: of(Token::DangerFill),
            danger_fill_hover: of(Token::DangerFillHover),
            danger_fill_pressed: of(Token::DangerFillPressed),
            danger_ink: of(Token::DangerInk),
            warning: of(Token::Warning),
            success: of(Token::Success),
            info: of(Token::Info),
            danger_tint: of(Token::DangerTint),
            warning_tint: of(Token::WarningTint),
            success_tint: of(Token::SuccessTint),
            info_tint: of(Token::InfoTint),
            connection: Token::CONNECTION.map(of),
            wash: alpha(of(Token::AccentFill), part::WASH),
            shadow: black(share(palette.shadow.a())),
            backdrop: black(share(palette.backdrop.a())),
            clear: black(0.0),
        }
    }
}

/// A channel of the table, 0 to 255, as the toolkit counts it, 0 to 1.
fn share(channel: u8) -> f32 {
    f32::from(channel) / f32::from(u8::MAX)
}

fn solid(color: Color) -> Rgba {
    Rgba {
        r: share(color.r()),
        g: share(color.g()),
        b: share(color.b()),
        a: 1.0,
    }
}

fn alpha(color: Rgba, a: f32) -> Rgba {
    Rgba { a, ..color }
}

#[cfg(test)]
mod tests {
    use super::{Appearance, Density, Mode, Pointer, Theme, px};
    use firecraft_testkit::covers;
    use gpui::Rgba;

    fn luminance(color: Rgba) -> f64 {
        let channel = |value: f32| {
            let value = f64::from(value);
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
    }

    fn contrast(a: Rgba, b: Rgba) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The pairs the components draw: text at 4.5:1, edges, icons and rings at 3:1.
    #[test]
    fn every_pair_the_components_draw_has_enough_contrast() {
        for mode in [Mode::Dark, Mode::Light] {
            let c = Theme::standard(mode, Density::default()).colors;
            let grounds = [c.canvas, c.surface, c.raised, c.field, c.hover, c.selected];
            let tints = [c.danger_tint, c.warning_tint, c.success_tint, c.info_tint];
            let mut pairs = Vec::new();
            for ground in grounds {
                for text in [c.text, c.text_secondary, c.text_muted, c.accent, c.danger] {
                    pairs.push((text, ground, 4.5));
                }
                for mark in [c.border_strong, c.warning, c.success, c.info, c.danger_fill] {
                    pairs.push((mark, ground, 3.0));
                }
                for mark in c.connection {
                    pairs.push((mark, ground, 3.0));
                }
            }
            for ground in tints {
                for text in [c.text, c.text_secondary] {
                    pairs.push((text, ground, 4.5));
                }
                pairs.push((c.accent, ground, 3.0));
            }
            for (mark, ground) in [
                (c.danger, c.danger_tint),
                (c.warning, c.warning_tint),
                (c.success, c.success_tint),
                (c.info, c.info_tint),
            ] {
                pairs.push((mark, ground, 3.0));
            }
            for fill in [c.accent_fill, c.accent_fill_hover, c.accent_fill_pressed] {
                pairs.push((c.accent_fill_ink, fill, 4.5));
            }
            for fill in [c.danger_fill, c.danger_fill_hover, c.danger_fill_pressed] {
                pairs.push((c.danger_ink, fill, 4.5));
            }
            for text in [c.text, c.danger] {
                pairs.push((text, c.pressed, 4.5));
            }
            for (ink, ground, least) in pairs {
                let ratio = contrast(ink, ground);
                assert!(
                    ratio >= least,
                    "{:?}: {ink:?} on {ground:?} is {ratio:.2}",
                    mode
                );
            }
        }
    }

    #[test]
    fn density_changes_the_heights_and_nothing_else() {
        let wide = Theme::standard(Mode::Dark, Density::Comfortable);
        let dense = Theme::standard(Mode::Dark, Density::Compact);
        assert!(dense.row < wide.row && dense.control < wide.control);
        let same = Theme {
            density: wide.density,
            row: wide.row,
            control: wide.control,
            control_large: wide.control_large,
            ..dense
        };
        assert_eq!(same, wide);
    }

    #[test]
    fn a_coarse_pointer_gets_targets_of_44_points_at_every_density() {
        covers!(UI: "UX-044");
        for density in [Density::Comfortable, Density::Compact] {
            let theme = Theme::new(
                Mode::Dark,
                &Appearance {
                    density,
                    pointer: Pointer::Coarse,
                    ..Appearance::default()
                },
            );
            for size in [
                theme.target,
                theme.control_compact,
                theme.control,
                theme.control_large,
                theme.row,
            ] {
                assert!(size >= px(44.0), "{size:?}");
            }
        }
    }

    #[test]
    fn the_scale_multiplies_lengths_and_moves_the_layout_classes() {
        covers!(UI: "UX-068");
        let at = |scale: f32| {
            Theme::new(
                Mode::Light,
                &Appearance {
                    scale,
                    ..Appearance::default()
                },
            )
        };
        assert_eq!(at(2.0).text.body, px(32.0));
        assert_eq!(at(0.8).space.l, px(16.0 * 0.8));
        // Out of the range is the end of the range.
        assert_eq!(at(9.0), at(2.0));
        let width = px(1_440.0);
        assert_ne!(at(1.0).layout(width), at(2.0).layout(width));
    }
}
