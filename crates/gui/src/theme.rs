//! The design tokens (spec 006, section 6) as plain values: the one place in this crate that
//! holds a literal color, size, spacing, radius, duration or type size (UX-062). Everything else
//! reads them from the [`Theme`], and `tests/source_rules.rs` fails on a literal elsewhere.
//!
//! A [`Theme`] is built by [`Theme::new`] alone, from two tables of numbers: a [`ColorTable`]
//! with the colors as `0x00RR_GGBB`, and a [`Scale`] with the sizes in points and the durations in
//! milliseconds. Neither knows the toolkit, so the tables can come from elsewhere later.
//!
//! Colors that follow from others (hover and pressed fills, tints) are computed here, so that
//! they follow a correction of the color they come from.

use core::time::Duration;

use gpui::{App, BoxShadow, Global, Hsla, Pixels, Rgba, px, rgb};

/// Which of the two themes a [`Theme`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    Dark,
    Light,
}

/// How tall rows and controls are (UX-063).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

/// The colors of one theme, as `0x00RR_GGBB`, with the shares and opacities derived colors use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorTable {
    pub mode: Mode,
    pub canvas: u32,
    pub surface: u32,
    pub raised: u32,
    pub field: u32,
    pub hover: u32,
    /// The share of `accent_fill` laid over `surface` to give `selected`.
    pub selected_share: f32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_secondary: u32,
    pub text_muted: u32,
    pub accent: u32,
    pub accent_fill: u32,
    pub accent_fill_ink: u32,
    pub danger: u32,
    pub danger_fill: u32,
    pub danger_ink: u32,
    pub warning: u32,
    pub success: u32,
    pub info: u32,
    /// The connection colors 1 to 8 (CON-112).
    pub connection: [u32; 8],
    /// The opacity of black in the shadow of the two elevation levels.
    pub shadow_opacity: f32,
    /// The opacity of black behind a dialog.
    pub backdrop_opacity: f32,
}

/// Slate panels on Coal.
pub const DARK: ColorTable = ColorTable {
    mode: Mode::Dark,
    canvas: 0x0010_1116,
    surface: 0x001D_2029,
    raised: 0x0026_2A36,
    field: 0x0010_1116,
    hover: 0x002E_3342,
    selected_share: 0.14,
    border: 0x0036_3C4C,
    border_strong: 0x007C_8497,
    text: 0x00F6_F7FA,
    text_secondary: 0x00B6_BDCB,
    text_muted: 0x00A0_A8B8,
    accent: 0x00FF_D34D,
    accent_fill: 0x00FF_D34D,
    accent_fill_ink: 0x0010_1116,
    danger: 0x00FF_7B80,
    danger_fill: 0x00FF_5359,
    danger_ink: 0x0010_1116,
    warning: 0x00FF_801F,
    success: 0x003F_BF7F,
    info: 0x004D_A3FF,
    connection: [
        0x003F_C8E0,
        0x00AE_94FF,
        0x00E2_7BEA,
        0x00FF_8AB8,
        0x00A6_D84A,
        0x002F_C4A8,
        0x00D2_A877,
        0x00B8_BCC6,
    ],
    shadow_opacity: 0.43,
    backdrop_opacity: 0.55,
};

/// Snow panels on white.
pub const LIGHT: ColorTable = ColorTable {
    mode: Mode::Light,
    canvas: 0x00FF_FFFF,
    surface: 0x00F6_F7FA,
    raised: 0x00FF_FFFF,
    field: 0x00FF_FFFF,
    hover: 0x00E9_EBF1,
    selected_share: 0.30,
    border: 0x00DA_DDE6,
    border_strong: 0x0073_7A8B,
    text: 0x0010_1116,
    text_secondary: 0x0052_5968,
    text_muted: 0x005E_6575,
    accent: 0x0096_4000,
    accent_fill: 0x00FF_D34D,
    accent_fill_ink: 0x0010_1116,
    danger: 0x00B5_1E32,
    danger_fill: 0x00B5_1E32,
    danger_ink: 0x00FF_FFFF,
    warning: 0x007A_5C00,
    success: 0x001E_7F4F,
    info: 0x001C_6DD0,
    connection: [
        0x0000_718A,
        0x006A_4BD6,
        0x009A_2FA6,
        0x00B0_306E,
        0x004F_7A00,
        0x0000_796A,
        0x008A_5A2B,
        0x005C_6170,
    ],
    shadow_opacity: 0.18,
    backdrop_opacity: 0.55,
};

/// The sizes both themes share, in points, and the durations, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    pub space: [f32; 8],
    /// Rows and chips, controls, cards and dialogs.
    pub radius: [f32; 3],
    /// Compact, regular, large.
    pub control: [f32; 3],
    /// Compact, comfortable.
    pub row: [f32; 2],
    pub icon: [f32; 4],
    /// The smallest pointer target, fine and coarse (UX-126, UX-044).
    pub target: [f32; 2],
    /// Display, title, heading, body, button, small, caption, mono, mono small.
    pub text: [f32; 9],
    /// The line height of wrapped text, as a multiple of its size.
    pub line_height: f32,
    /// Standard transitions, panels and dialogs, one turn of the spinner.
    pub motion: [u64; 3],
    /// How long the pointer rests before a tooltip shows, and how long a toast stays.
    pub waits: [u64; 2],
    /// The focus ring's width and its distance from the control.
    pub ring: [f32; 2],
    /// Edges, marks, the stripe of a status.
    pub stroke: [f32; 3],
    /// Offset down and blur of the popover's and the dialog's shadow.
    pub elevation: [[f32; 2]; 2],
    pub widths: Widths,
}

/// Widths and heights of particular components, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widths {
    /// A field or select with no better width from its context.
    pub field: f32,
    pub menu: f32,
    pub tooltip: f32,
    pub toast: f32,
    pub dialog: f32,
    /// The tallest a list that opens over the view grows before it scrolls.
    pub list_height: f32,
    /// The narrowest and the widest a tab is drawn.
    pub tab: [f32; 2],
    /// The narrowest and the widest a table's column is.
    pub column: [f32; 2],
    /// The width of the grip at a column's edge.
    pub grip: f32,
    /// The scroll bar's track, its thumb at rest, and the shortest its thumb gets.
    pub scroll_bar: [f32; 3],
    /// The switch's track.
    pub switch: [f32; 2],
    /// The box of a checkbox or radio.
    pub mark: f32,
    /// The dot in a radio, and the dot of a tag.
    pub dot: [f32; 2],
    /// Below this layout width a view is laid out as Compact (spec 006, section 5).
    pub compact_below: f32,
}

/// The scale of spec 006.
pub const SCALE: Scale = Scale {
    space: [2.0, 4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0],
    radius: [4.0, 8.0, 12.0],
    control: [24.0, 32.0, 40.0],
    row: [24.0, 32.0],
    icon: [14.0, 16.0, 20.0, 24.0],
    target: [24.0, 44.0],
    text: [32.0, 20.0, 16.0, 16.0, 14.0, 14.0, 12.0, 14.0, 12.0],
    line_height: 1.5,
    motion: [120, 200, 900],
    waits: [500, 6_000],
    ring: [2.0, 2.0],
    stroke: [1.0, 2.0, 3.0],
    elevation: [[4.0, 12.0], [8.0, 24.0]],
    widths: Widths {
        field: 240.0,
        menu: 240.0,
        tooltip: 280.0,
        toast: 360.0,
        dialog: 480.0,
        list_height: 320.0,
        tab: [96.0, 220.0],
        column: [64.0, 480.0],
        grip: 8.0,
        scroll_bar: [12.0, 6.0, 28.0],
        switch: [36.0, 20.0],
        mark: 18.0,
        dot: [8.0, 6.0],
        compact_below: 640.0,
    },
};

/// The share of `text` a hover mixes into a filled control, and of black a press mixes in.
const HOVER_SHARE: f32 = 0.07;
const PRESS_SHARE: f32 = 0.14;
/// The same for a quiet control, whose ink may be the danger color.
const QUIET_PRESS_SHARE: f32 = 0.06;
/// The share of a status color in the ground behind it.
const TINT_SHARE: f32 = 0.14;
/// The opacity of the wash behind selected text.
const WASH_OPACITY: f32 = 0.35;
const BLACK: u32 = 0;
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

/// Every token of the design system, light or dark, at one density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub mode: Mode,
    pub density: Density,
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
    pub target: Pixels,
    pub target_coarse: Pixels,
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
    elevation: [[f32; 2]; 2],
}

impl Global for Theme {}

impl Theme {
    /// A theme from a table of colors and a scale, at `density`.
    #[must_use]
    pub fn new(table: &ColorTable, scale: &Scale, density: Density) -> Self {
        let [xxs, xs, s, m, l, xl, xxl, xxxl] = scale.space.map(px);
        let [
            display,
            title,
            heading,
            body,
            button,
            small,
            caption,
            mono,
            mono_small,
        ] = scale.text.map(px);
        let [radius_row, radius_control, radius_card] = scale.radius.map(px);
        let [control_compact, control_regular, control_large] = scale.control.map(px);
        let [row_compact, row_comfortable] = scale.row.map(px);
        let [icon_xs, icon_s, icon_m, icon_l] = scale.icon.map(px);
        let [target, target_coarse] = scale.target.map(px);
        let [motion, motion_panel, spinner_turn] = scale.motion.map(Duration::from_millis);
        let [tooltip_delay, toast_stays] = scale.waits.map(Duration::from_millis);
        let [ring, ring_offset] = scale.ring.map(px);
        let [hairline, mark, stripe] = scale.stroke.map(px);
        let compact = density == Density::Compact;
        Self {
            mode: table.mode,
            density,
            colors: Colors::new(table),
            space: Space {
                xxs,
                xs,
                s,
                m,
                l,
                xl,
                xxl,
                xxxl,
            },
            text: TextSizes {
                display,
                title,
                heading,
                body,
                button,
                small,
                caption,
                mono,
                mono_small,
            },
            line_height: scale.line_height,
            radius_row,
            radius_control,
            radius_card,
            control_compact,
            control: if compact {
                control_compact
            } else {
                control_regular
            },
            control_large: if compact {
                control_regular
            } else {
                control_large
            },
            row: if compact {
                row_compact
            } else {
                row_comfortable
            },
            icon_xs,
            icon_s,
            icon_m,
            icon_l,
            target,
            target_coarse,
            motion,
            motion_panel,
            spinner_turn,
            tooltip_delay,
            toast_stays,
            ring,
            ring_offset,
            hairline,
            mark,
            stripe,
            widths: scale.widths,
            elevation: scale.elevation,
        }
    }

    /// The theme of spec 006 for `mode`.
    #[must_use]
    pub fn standard(mode: Mode, density: Density) -> Self {
        let table = match mode {
            Mode::Dark => &DARK,
            Mode::Light => &LIGHT,
        };
        Self::new(table, &SCALE, density)
    }

    /// The theme in force. Before the app sets one, the dark theme.
    #[must_use]
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Self>()
            .copied()
            .unwrap_or_else(|| Self::standard(Mode::Dark, Density::Comfortable))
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
            a: self.colors.shadow.a * 0.5,
            ..self.colors.shadow
        };
        vec![
            BoxShadow::new(px(0.0), px(down), self.colors.shadow).blur_radius(px(blur)),
            BoxShadow::new(px(0.0), px(1.0), tight).blur_radius(px(2.0)),
        ]
    }
}

impl Colors {
    fn new(table: &ColorTable) -> Self {
        let black = |opacity: f32| Hsla::from(alpha(rgb(BLACK), opacity));
        let surface = rgb(table.surface);
        let text = rgb(table.text);
        let hover = rgb(table.hover);
        let accent_fill = rgb(table.accent_fill);
        let danger_fill = rgb(table.danger_fill);
        let tint = |color: u32| mix(rgb(color), surface, TINT_SHARE);
        let hovered = |fill: Rgba| mix(text, fill, HOVER_SHARE);
        let pressed = |fill: Rgba| mix(rgb(BLACK), fill, PRESS_SHARE);
        Self {
            canvas: rgb(table.canvas),
            surface,
            raised: rgb(table.raised),
            field: rgb(table.field),
            hover,
            pressed: mix(rgb(BLACK), hover, QUIET_PRESS_SHARE),
            selected: mix(accent_fill, surface, table.selected_share),
            border: rgb(table.border),
            border_strong: rgb(table.border_strong),
            text,
            text_secondary: rgb(table.text_secondary),
            text_muted: rgb(table.text_muted),
            accent: rgb(table.accent),
            accent_fill,
            accent_fill_hover: hovered(accent_fill),
            accent_fill_pressed: pressed(accent_fill),
            accent_fill_ink: rgb(table.accent_fill_ink),
            danger: rgb(table.danger),
            danger_fill,
            danger_fill_hover: hovered(danger_fill),
            danger_fill_pressed: pressed(danger_fill),
            danger_ink: rgb(table.danger_ink),
            warning: rgb(table.warning),
            success: rgb(table.success),
            info: rgb(table.info),
            danger_tint: tint(table.danger),
            warning_tint: tint(table.warning),
            success_tint: tint(table.success),
            info_tint: tint(table.info),
            connection: table.connection.map(rgb),
            wash: alpha(accent_fill, WASH_OPACITY),
            shadow: black(table.shadow_opacity),
            backdrop: black(table.backdrop_opacity),
            clear: black(0.0),
        }
    }
}

/// `top` laid over `bottom` with opacity `share`.
fn mix(top: Rgba, bottom: Rgba, share: f32) -> Rgba {
    let channel = |top: f32, bottom: f32| top * share + bottom * (1.0 - share);
    Rgba {
        r: channel(top.r, bottom.r),
        g: channel(top.g, bottom.g),
        b: channel(top.b, bottom.b),
        a: 1.0,
    }
}

fn alpha(color: Rgba, a: f32) -> Rgba {
    Rgba { a, ..color }
}

#[cfg(test)]
mod tests {
    use super::{Colors, DARK, Density, LIGHT, Mode, SCALE, Theme};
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
        for table in [&DARK, &LIGHT] {
            let c = Colors::new(table);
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
                    table.mode
                );
            }
        }
    }

    #[test]
    fn density_changes_the_heights_and_nothing_else() {
        let wide = Theme::new(&DARK, &SCALE, Density::Comfortable);
        let dense = Theme::new(&DARK, &SCALE, Density::Compact);
        assert!(dense.row < wide.row && dense.control < wide.control);
        let same = Theme {
            density: wide.density,
            row: wide.row,
            control: wide.control,
            control_large: wide.control_large,
            ..dense
        };
        assert_eq!(same, wide);
        assert_eq!(Theme::standard(Mode::Dark, Density::Comfortable), wide);
    }
}
