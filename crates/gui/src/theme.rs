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
use firecraft_ui_core::data_views::settings::{DataFont, DataTextSize};
use firecraft_ui_core::status::Environment;
use firecraft_ui_core::tokens::color::{self, Color, DataInks, Palette, Token};
use firecraft_ui_core::tokens::contrast::{EDGES, MUTED, Use, first_seen};
use firecraft_ui_core::tokens::workbench::{self, control, home, icon, palette, radius, row, text};
use firecraft_ui_core::tokens::{
    self, breakpoint, data, elevation, focus, motion, part, shape, shell, space, stroke, target,
};
use gpui::{App, BoxShadow, Global, Hsla, Pixels, Rgba, px};

pub use firecraft_ui_core::appearance::{Appearance, Density, Pointer};

use crate::text::{MONO, SANS};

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
    /// The widest a page of grouped settings and facts grows in the workspace.
    pub list: f32,
    /// The search field of a list's toolbar.
    pub filter: f32,
    /// A dialog whose content is a form of several rows.
    pub form: f32,
    /// What is peeked at over a tab.
    pub peek: f32,
    /// The label column of a form.
    pub label: f32,
    /// The columns of a project's row on Home: its ID, last use and environment.
    pub project: [f32; 3],
    /// The panel Home starts with.
    pub start: f32,
    pub start_mark: f32,
    /// The panel with the details of a row.
    pub details: f32,
    pub palette: f32,
    pub query: Query,
}

/// The query of a collection's tab and the editors of typed values, in points at the scale in
/// force.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Query {
    /// The column with the names of the query's parts.
    pub label: f32,
    pub operator: f32,
    /// The list of a value's types.
    pub kind: f32,
    /// The narrowest and the widest the field of a path grows.
    pub path: [f32; 2],
    /// The widest the editor of a value grows.
    pub value: f32,
    /// A field for a number of documents.
    pub number: f32,
    /// The most of the tab's height that the builder takes.
    pub share: f32,
    pub refusal: f32,
}

/// The shell's regions, in points at the scale in force (spec 006, section 3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shell {
    pub top_bar: f32,
    pub status_bar: f32,
    pub side_min: f32,
    /// How far each level of the sidebar's tree is indented.
    pub indent: f32,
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
    /// The edge of a primary button: none in the dark theme, where its fill stands out.
    pub accent_fill_edge: Rgba,
    pub danger: Rgba,
    pub danger_fill: Rgba,
    pub danger_fill_hover: Rgba,
    pub danger_fill_pressed: Rgba,
    pub danger_ink: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
    /// Success as text, which may lie on a hovered or selected row.
    pub success_text: Rgba,
    pub info: Rgba,
    pub danger_tint: Rgba,
    pub warning_tint: Rgba,
    pub success_tint: Rgba,
    pub info_tint: Rgba,
    pub connection: [Rgba; 8],
    /// The top bar while a connection is open, tinted by its environment.
    bars: [Bar; 4],
    /// The top bar while none is.
    plain_bar: Bar,
    /// The colors of data values by their type.
    pub data: Data,
    /// The wash behind selected text.
    pub wash: Rgba,
    pub shadow: Hsla,
    pub backdrop: Hsla,
    /// No color at all.
    pub clear: Hsla,
}

/// The top bar, and what is drawn on it in a color that has to be seen on that ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub ground: Rgba,
    pub muted: Rgba,
    /// The edge of a control.
    pub edge: Rgba,
}

/// The colors of data values, drawn beside the name or the icon of their type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Data {
    pub string: Rgba,
    pub number: Rgba,
    pub boolean: Rgba,
    pub time: Rgba,
    pub reference: Rgba,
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
    pub label: Pixels,
    pub mono: Pixels,
    pub mono_small: Pixels,
}

/// How values of data are drawn (UX-346).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DataText {
    pub family: &'static str,
    pub size: Pixels,
    /// How wide a character is, as a part of the size.
    pub advance: f32,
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
    pub data: DataText,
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
    /// The height of a row of the sidebar's tree.
    pub row_side: Pixels,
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
    /// How long a dialog takes no press where the pointer was when it opened, and a button that
    /// stops something none at all.
    pub dialog_settles: Duration,
    /// The slowest double click there is.
    pub double_press: Duration,
    /// How far the pointer has to go to be somewhere else: the distance within which a system
    /// takes two presses for a double click, which is at most a few points, with a margin.
    pub elsewhere: f32,
    /// How far apart two quick presses are at most to be two on the same place, less than from the
    /// middle of the smallest button to the next one.
    pub same_place: f32,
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

impl DataText {
    fn of(font: DataFont, size: DataTextSize, scale: f32) -> Self {
        let (family, advance) = match font {
            DataFont::Monospace => (MONO, part::MONO_ADVANCE),
            DataFont::Interface => (SANS, part::SANS_ADVANCE),
        };
        Self {
            family,
            size: px(f32::from(size.points()) * scale),
            advance,
        }
    }
}

impl Theme {
    /// The theme `mode` with `appearance` applied.
    #[must_use]
    pub fn new(mode: Mode, appearance: &Appearance) -> Self {
        let by = appearance.clamped_scale();
        let look = appearance.look();
        let long = |points: f32| px(points * by);
        let wide = |points: f32| points * by;
        let least = look.min_target();
        let [regular, large, line, side] = match look.density {
            Density::Comfortable => [
                control::REGULAR,
                control::LARGE,
                row::COMFORTABLE,
                row::SIDE,
            ],
            Density::Compact => [
                control::COMPACT,
                control::REGULAR,
                row::COMPACT,
                row::COMPACT,
            ],
        };
        Self {
            mode,
            density: look.density,
            pointer: look.pointer,
            scale: by,
            colors: Colors::new(mode),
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
                label: long(text::LABEL),
                mono: long(text::MONO),
                mono_small: long(text::MONO_SMALL),
            },
            data: DataText::of(DataFont::default(), DataTextSize::default(), by),
            line_height: tokens::text::LINE_HEIGHT,
            radius_row: long(radius::ROW),
            radius_control: long(radius::CONTROL),
            radius_card: long(radius::CARD),
            control_compact: long(control::COMPACT.max(least)),
            control: long(regular.max(least)),
            control_large: long(large.max(least)),
            row: long(line.max(least)),
            row_side: long(side.max(least)),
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
            dialog_settles: Duration::from_millis(600),
            double_press: Duration::from_millis(1_000),
            elsewhere: 24.0,
            same_place: 12.0,
            ring: long(focus::WIDTH),
            ring_offset: long(focus::OFFSET),
            hairline: px(stroke::HAIRLINE),
            mark: long(stroke::MARK),
            stripe: long(stroke::STRIPE),
            widths: Widths {
                field: wide(tokens::text::FIELD_WIDTH),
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
                list: wide(part::LIST_COLUMN),
                filter: wide(workbench::shell::FILTER),
                form: wide(workbench::shell::FORM),
                peek: wide(firecraft_ui_core::tokens::shape::PEEK_MAX_WIDTH),
                label: wide(workbench::shell::LABEL),
                project: home::COLUMNS.map(wide),
                start: wide(home::START),
                start_mark: wide(home::MARK),
                details: wide(workbench::shell::DETAILS),
                palette: wide(palette::WIDTH),
                query: Query {
                    label: wide(workbench::query::LABEL),
                    operator: wide(workbench::query::OPERATOR),
                    kind: wide(workbench::query::KIND),
                    path: workbench::query::PATH.map(wide),
                    value: wide(workbench::query::VALUE),
                    number: wide(workbench::query::NUMBER),
                    share: workbench::query::SHARE,
                    refusal: workbench::query::REFUSAL,
                },
            },
            shell: Shell {
                top_bar: wide(workbench::shell::TOP_BAR.max(least + space::S)),
                status_bar: wide(workbench::shell::STATUS_BAR),
                side_min: wide(shell::SIDE_MIN),
                indent: wide(workbench::shell::INDENT),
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

    /// The same theme with values of data in the face and the size the user chose (UX-346).
    #[must_use]
    pub fn with_data(self, font: DataFont, size: DataTextSize) -> Self {
        Self {
            data: DataText::of(font, size, self.scale),
            ..self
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

    /// Whether a window `height` high is too low at this scale for the bars of a tab (UX-042).
    #[must_use]
    pub fn is_low(&self, height: Pixels) -> bool {
        f32::from(height) < breakpoint::LOW * self.scale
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
    fn new(mode: Mode) -> Self {
        let palette = mode.palette();
        let data = DataInks::of(mode == Mode::Dark);
        let of = |token: Token| solid(palette.get(token));
        let bar = |ground: Color| {
            let ink = |inks: &[Token], usage: Use| {
                of(first_seen(palette, inks, ground, usage).unwrap_or(Token::Text))
            };
            Bar {
                ground: solid(ground),
                muted: ink(&MUTED, Use::Text),
                edge: ink(&EDGES, Use::Graphic),
            }
        };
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
            accent_fill_edge: of(Token::AccentFillEdge),
            danger: of(Token::Danger),
            danger_fill: of(Token::DangerFill),
            danger_fill_hover: of(Token::DangerFillHover),
            danger_fill_pressed: of(Token::DangerFillPressed),
            danger_ink: of(Token::DangerInk),
            warning: of(Token::Warning),
            success: of(Token::Success),
            success_text: of(Token::SuccessText),
            info: of(Token::Info),
            danger_tint: of(Token::DangerTint),
            warning_tint: of(Token::WarningTint),
            success_tint: of(Token::SuccessTint),
            info_tint: of(Token::InfoTint),
            connection: Token::CONNECTION.map(of),
            bars: core::array::from_fn(|at| {
                let share = workbench::BAR_TINT.get(at).copied().unwrap_or_default();
                let tint = Environment::ALL
                    .get(at)
                    .map_or(palette.surface, |of| of.status().color(palette));
                bar(color::mix(tint, palette.surface, share))
            }),
            plain_bar: bar(palette.surface),
            data: Data {
                string: solid(data.string),
                number: solid(data.number),
                boolean: solid(data.boolean),
                time: solid(data.time),
                reference: solid(data.reference),
            },
            wash: alpha(of(Token::AccentFill), part::WASH),
            shadow: black(share(palette.shadow.a())),
            backdrop: black(share(palette.backdrop.a())),
            clear: black(0.0),
        }
    }

    /// The top bar while a connection to `environment` is open, or none is. The bar says the
    /// environment in words and with its icon as well (UX-123).
    #[must_use]
    pub fn bar(&self, environment: Option<Environment>) -> Bar {
        let [production, staging, development, local] = self.bars;
        match environment {
            Some(Environment::Production) => production,
            Some(Environment::Staging) => staging,
            Some(Environment::Development) => development,
            Some(Environment::Local) => local,
            None => self.plain_bar,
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
        a: share(color.a()),
    }
}

fn alpha(color: Rgba, a: f32) -> Rgba {
    Rgba { a, ..color }
}

#[cfg(test)]
mod tests {
    use super::{Appearance, Bar, Density, Mode, Pointer, Theme, px};
    use firecraft_testkit::covers;
    use firecraft_ui_core::tokens::color::Color;
    use firecraft_ui_core::tokens::contrast::contrast_ratio;
    use gpui::Rgba;

    /// The ratio by the formula of the interface core, of the colors a screen is given.
    fn contrast(a: Rgba, b: Rgba) -> f64 {
        let [a, b] = [a, b].map(|color| {
            assert!(color.a >= 1.0, "{color:?} is translucent");
            // The cast saturates.
            let [r, g, b] = [color.r, color.g, color.b].map(|share| (share * 255.0).round() as u8);
            Color::rgb(r, g, b)
        });
        contrast_ratio(a, b)
    }

    /// The pairs the components draw: text at 4.5:1, edges, icons and rings at 3:1.
    #[test]
    fn every_pair_the_components_draw_has_enough_contrast() {
        covers!("UX-064", "UX-122");
        for mode in [Mode::Dark, Mode::Light] {
            let c = Theme::standard(mode, Density::default()).colors;
            let grounds = [c.canvas, c.surface, c.raised, c.field, c.hover, c.selected];
            let tints = [c.danger_tint, c.warning_tint, c.success_tint, c.info_tint];
            let mut pairs = Vec::new();
            for ground in grounds {
                for text in [c.text, c.text_secondary, c.text_muted, c.accent, c.danger] {
                    pairs.push((text, ground, 4.5));
                }
                // An added line, and one that was changed.
                for text in [c.success_text, c.warning] {
                    pairs.push((text, ground, 4.5));
                }
                // A primary button is seen by its fill or by the edge around it.
                for fill in [c.accent_fill, c.accent_fill_hover, c.accent_fill_pressed] {
                    let is_edged = c.accent_fill_edge.a > 0.0;
                    let seen = if is_edged { c.accent_fill_edge } else { fill };
                    pairs.push((seen, ground, 3.0));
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
            for bar in c.bars.into_iter().chain([c.plain_bar]) {
                let Bar {
                    ground: bar,
                    muted,
                    edge,
                } = bar;
                for text in [c.text, c.text_secondary, muted] {
                    pairs.push((text, bar, 4.5));
                }
                for mark in [c.accent, c.danger, c.warning, c.success, c.info, edge] {
                    pairs.push((mark, bar, 3.0));
                }
            }
            let data = c.data;
            for ink in [
                data.string,
                data.number,
                data.boolean,
                data.time,
                data.reference,
            ] {
                for ground in [c.canvas, c.surface, c.raised, c.hover, c.selected] {
                    pairs.push((ink, ground, 4.5));
                }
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
        covers!(UI: "UX-063");
        let wide = Theme::standard(Mode::Dark, Density::Comfortable);
        let dense = Theme::standard(Mode::Dark, Density::Compact);
        assert!(dense.row < wide.row && dense.control < wide.control);
        let same = Theme {
            density: wide.density,
            row: wide.row,
            row_side: wide.row_side,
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
                theme.row_side,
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
        assert_eq!(at(2.0).text.body, px(26.0));
        assert_eq!(at(0.8).space.l, px(16.0 * 0.8));
        // Out of the range is the end of the range.
        assert_eq!(at(9.0), at(2.0));
        let width = px(1_440.0);
        assert_ne!(at(1.0).layout(width), at(2.0).layout(width));
    }
}
