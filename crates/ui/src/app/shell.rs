//! The application shell (spec 006, section 3): top bar, rail, navigator, workspace, inspector
//! and status bar, laid out for the four layout classes of section 5.
//!
//! The shell owns the regions and their sizes; screens draw only inside them (UX-001). Each
//! region is a `Ui` with a fixed id, a role and a name, so it is found by assistive technology
//! and keeps the ids of what it holds, and so the focus, when the layout changes class
//! (UX-040).
//!
//! | Class | Rail | Navigator and inspector |
//! | --- | --- | --- |
//! | Compact | a bottom bar | pages over the workspace, with Back |
//! | Medium | beside the workspace | overlay drawers |
//! | Expanded, Wide | beside the workspace | side regions that narrow the workspace |
//!
//! The navigator and the inspector are resized by dragging their edge (or by the arrow keys on
//! it), opened and closed by shortcut and by button, and remember their width and whether they
//! are open for each class (UX-002), for the session.

use egui::accesskit::Role;
use egui::{
    Align, Area, CornerRadius, Id, Key, KeyboardShortcut, Layout, Modifiers, Order, Pos2, Rect,
    RichText, ScrollArea, Stroke, Ui, UiBuilder, Vec2,
};
use firecraft_i18n::tr;

use super::layout::{LayoutClass, PerClass};
use super::screens::Screens;
use crate::appearance::Look;
use crate::components::layout::{Split, splitter};
use crate::components::menu::{MenuItem, menu_button};
use crate::components::{Button, IconButton};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, shape, shell, space, stroke};

/// The colors the shell draws itself (UX-064).
pub const INKS: &[Ink] = &[PRODUCT, REGION_TITLE, STATUS];
/// The product's name in the top bar.
const PRODUCT: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// The title of a side region or page.
const REGION_TITLE: Ink = Ink::text(Token::Text, &[Token::Surface, Token::Raised]);
/// What the status bar says.
const STATUS: Ink = Ink::text(Token::TextSecondary, &[Token::Surface]);

/// The shell's keyboard shortcuts (spec 006, section 10). `Mod` is Command on macOS and Ctrl
/// elsewhere, on the web as well.
pub mod shortcuts {
    use egui::{Key, KeyboardShortcut, Modifiers};

    /// Opens or closes the navigator.
    pub const TOGGLE_NAVIGATOR: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND, Key::B);
    /// Opens or closes the inspector.
    pub const TOGGLE_INSPECTOR: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND, Key::I);
    /// Opens Settings.
    pub const SETTINGS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);
}

/// Where the workspace is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Destination {
    /// The start screen.
    #[default]
    Start,
    /// Settings, About among its sections (UX-164).
    Settings,
}

/// One side region: whether it is open, and how wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    pub open: bool,
    pub width: f32,
}

/// The navigator and the inspector of one layout class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sides {
    pub navigator: Side,
    pub inspector: Side,
}

impl Sides {
    const fn new(navigator: bool, inspector: bool) -> Self {
        Self {
            navigator: Side {
                open: navigator,
                width: shell::NAVIGATOR,
            },
            inspector: Side {
                open: inspector,
                width: shell::INSPECTOR,
            },
        }
    }
}

/// Which side region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Navigator,
    Inspector,
}

/// The shell's own state.
#[derive(Debug)]
pub struct Shell {
    /// The side regions of each class, as the user left them.
    pub sides: PerClass<Sides>,
    /// The class of the last frame.
    pub class: LayoutClass,
    pub destination: Destination,
    /// Where each region was drawn in the last frame.
    pub drawn: Vec<(Region, Rect)>,
    /// How wide the top bar's right-hand group was in the last frame, to place it at the end
    /// while keeping the focus order left to right.
    top_right: f32,
}

impl Default for Shell {
    fn default() -> Self {
        Self {
            // Expanded shows the navigator; Wide shows both; narrower classes show the
            // workspace alone until the user opens a side.
            sides: PerClass {
                compact: Sides::new(false, false),
                medium: Sides::new(false, false),
                expanded: Sides::new(true, false),
                wide: Sides::new(true, true),
            },
            class: LayoutClass::Expanded,
            destination: Destination::Start,
            drawn: Vec::new(),
            top_right: 0.0,
        }
    }
}

/// The ids of the regions: fixed, so that what a region holds keeps its ids, and the focus,
/// whatever class lays it out (UX-040).
fn region_id(which: Region) -> Id {
    Id::unique(match which {
        Region::TopBar => ident!("shell-top-bar"),
        Region::Rail => ident!("shell-rail"),
        Region::Navigator => ident!("shell-navigator"),
        Region::Workspace => ident!("shell-workspace"),
        Region::Inspector => ident!("shell-inspector"),
        Region::StatusBar => ident!("shell-status-bar"),
    })
}

/// The regions of spec 006, section 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    TopBar,
    Rail,
    Navigator,
    Workspace,
    Inspector,
    StatusBar,
}

impl Region {
    /// The region's accessible name.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::TopBar => tr!("Top bar"),
            Self::Rail => tr!("Rail"),
            Self::Navigator => tr!("Navigator"),
            Self::Workspace => tr!("Workspace"),
            Self::Inspector => tr!("Inspector"),
            Self::StatusBar => tr!("Status bar"),
        }
    }

    const fn role(self) -> Role {
        match self {
            Self::TopBar => Role::Banner,
            Self::Rail | Self::Navigator => Role::Navigation,
            Self::Workspace => Role::Main,
            Self::Inspector => Role::Complementary,
            Self::StatusBar => Role::ContentInfo,
        }
    }
}

impl Shell {
    /// Opens or closes a side region in the current class. In Compact and Medium only one side
    /// is open at a time, as a page or a drawer over the workspace.
    pub fn toggle(&mut self, which: Which) {
        let class = self.class;
        let sides = self.sides.get_mut(class);
        let (side, other) = match which {
            Which::Navigator => (&mut sides.navigator, &mut sides.inspector),
            Which::Inspector => (&mut sides.inspector, &mut sides.navigator),
        };
        side.open = !side.open;
        if side.open && overlays(class) {
            other.open = false;
        }
    }

    /// Goes to `destination`, closing a side page or drawer that covers the workspace.
    pub fn go(&mut self, destination: Destination) {
        self.destination = destination;
        if overlays(self.class) {
            let sides = self.sides.get_mut(self.class);
            sides.navigator.open = false;
            sides.inspector.open = false;
        }
    }

    /// Handles the shell's shortcuts, and Escape on an open page or drawer, from this frame's
    /// input.
    pub fn handle_keys(&mut self, ctx: &egui::Context) {
        let pressed =
            |shortcut: &KeyboardShortcut| ctx.input_mut(|input| input.consume_shortcut(shortcut));
        if pressed(&shortcuts::TOGGLE_NAVIGATOR) {
            self.toggle(Which::Navigator);
        }
        if pressed(&shortcuts::TOGGLE_INSPECTOR) {
            self.toggle(Which::Inspector);
        }
        if pressed(&shortcuts::SETTINGS) {
            self.go(Destination::Settings);
        }
        let covering = overlays(self.class) && {
            let sides = self.sides.get(self.class);
            sides.navigator.open || sides.inspector.open
        };
        if covering
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            let sides = self.sides.get_mut(self.class);
            sides.navigator.open = false;
            sides.inspector.open = false;
        }
    }

    /// Lays out and draws every region in `rect`, the app's whole area, at least as wide as
    /// the narrowest layout width. `layout_width` decides the class.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, layout_width: f32, screens: &mut Screens) {
        self.class = LayoutClass::of_width(layout_width);
        let class = self.class;
        let palette = *Palette::of(ui.visuals().dark_mode);
        let painter = ui.painter().clone();
        painter.rect_filled(rect, CornerRadius::ZERO, palette.canvas);
        let line = Stroke::new(stroke::HAIRLINE, palette.border);

        let (top, rest) = split_top(rect, shell::TOP_BAR);
        let (rest, status) = split_bottom(rest, shell::STATUS_BAR);
        let (middle, rail) = if class == LayoutClass::Compact {
            let (middle, bar) = split_bottom(rest, shell::BOTTOM_BAR);
            (middle, bar)
        } else {
            let (rail, middle) = split_left(rest, shell::RAIL);
            (middle, rail)
        };

        // Backgrounds first; the lines between regions after the regions, on top.
        for region in [top, status, rail] {
            painter.rect_filled(region, CornerRadius::ZERO, palette.surface);
        }
        self.drawn.clear();
        self.drawn.extend([
            (Region::TopBar, top),
            (Region::Rail, rail),
            (Region::StatusBar, status),
        ]);
        // In reading order, so that the focus follows it: the rail before the workspace when
        // it is beside it, after when it is the bottom bar.
        self.top_bar(ui, top, screens);
        if class != LayoutClass::Compact {
            self.rail(ui, rail);
        }
        self.middle(ui, middle, layout_width, screens);
        if class == LayoutClass::Compact {
            self.rail(ui, rail);
        }
        status_bar(ui, status, screens);
        let rail_edge = if class == LayoutClass::Compact {
            Edge::Top.of(rail)
        } else {
            Edge::Right.of(rail)
        };
        for edge in [Edge::Bottom.of(top), Edge::Top.of(status), rail_edge] {
            painter.line_segment(edge, line);
        }
    }

    fn middle(&mut self, ui: &mut Ui, area: Rect, layout_width: f32, screens: &mut Screens) {
        let class = self.class;
        let palette = *Palette::of(ui.visuals().dark_mode);
        let line = Stroke::new(stroke::HAIRLINE, palette.border);
        let max_side = (layout_width * shell::SIDE_MAX_SHARE).max(shell::SIDE_MIN);
        let sides = *self.sides.get(class);
        match class {
            LayoutClass::Compact => {
                // One region at a time: a side page covers the workspace, which keeps being
                // drawn beneath it so that it keeps its state and focus.
                workspace(ui, area, self.destination, screens);
                self.drawn.push((Region::Workspace, area));
                let page = if sides.navigator.open {
                    Some(Which::Navigator)
                } else if sides.inspector.open {
                    Some(Which::Inspector)
                } else {
                    None
                };
                if let Some(which) = page {
                    self.overlay(ui, area, which, screens, false);
                }
            }
            LayoutClass::Medium => {
                workspace(ui, area, self.destination, screens);
                self.drawn.push((Region::Workspace, area));
                for which in [Which::Navigator, Which::Inspector] {
                    let side = self.side(which);
                    if side.open {
                        let width = side.width.clamp(shell::SIDE_MIN, max_side);
                        let rect = match which {
                            Which::Navigator => split_left(area, width).0,
                            Which::Inspector => split_right(area, width).1,
                        };
                        self.overlay(ui, rect, which, screens, true);
                    }
                }
            }
            LayoutClass::Expanded | LayoutClass::Wide => {
                let mut work = area;
                let mut navigator = None;
                let mut inspector = None;
                if sides.navigator.open {
                    let width = sides.navigator.width.clamp(shell::SIDE_MIN, max_side);
                    let (left, right) = split_left(work, width);
                    navigator = Some(left);
                    work = right;
                }
                if sides.inspector.open {
                    let width = sides.inspector.width.clamp(shell::SIDE_MIN, max_side);
                    let (left, right) = split_right(work, width);
                    inspector = Some(right);
                    work = left;
                }
                let painter = ui.painter().clone();
                // In reading order: the navigator and its edge, the workspace, the inspector's
                // edge and the inspector, so that the focus moves from left to right.
                if let Some(rect) = navigator {
                    self.drawn.push((Region::Navigator, rect));
                    painter.rect_filled(rect, CornerRadius::ZERO, palette.surface);
                    painter.line_segment(Edge::Right.of(rect), line);
                    side_region(ui, rect, Which::Navigator, screens, None);
                    let mut width = rect.width();
                    if edge_splitter(
                        ui,
                        Which::Navigator,
                        rect.right(),
                        area,
                        &mut width,
                        max_side,
                    ) {
                        self.sides.get_mut(class).navigator.width = width;
                    }
                }
                workspace(ui, work, self.destination, screens);
                self.drawn.push((Region::Workspace, work));
                if let Some(rect) = inspector {
                    self.drawn.push((Region::Inspector, rect));
                    painter.rect_filled(rect, CornerRadius::ZERO, palette.surface);
                    painter.line_segment(Edge::Left.of(rect), line);
                    let mut width = rect.width();
                    if edge_splitter(
                        ui,
                        Which::Inspector,
                        rect.left(),
                        area,
                        &mut width,
                        max_side,
                    ) {
                        self.sides.get_mut(class).inspector.width = width;
                    }
                    side_region(ui, rect, Which::Inspector, screens, None);
                }
            }
        }
    }

    const fn side(&self, which: Which) -> Side {
        let sides = self.sides.get(self.class);
        match which {
            Which::Navigator => sides.navigator,
            Which::Inspector => sides.inspector,
        }
    }

    /// A side region over the workspace: a drawer (Medium) or a page (Compact).
    fn overlay(&mut self, ui: &Ui, rect: Rect, which: Which, screens: &mut Screens, drawer: bool) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let area_id = region_id(region_of(which)).with(ident!("overlay"));
        let class = self.class;
        let mut close = false;
        let mut width = rect.width();
        let mut resized = false;
        let max_side =
            (ui.ctx().content_rect().width() * shell::SIDE_MAX_SHARE).max(shell::SIDE_MIN);
        let _ = Area::new(area_id)
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                let fill = if drawer {
                    palette.raised
                } else {
                    palette.surface
                };
                if drawer {
                    let shadow = egui::Shadow {
                        offset: tokens::elevation::POPOVER_OFFSET,
                        blur: tokens::elevation::POPOVER_BLUR,
                        spread: tokens::elevation::SPREAD,
                        color: palette.shadow,
                    };
                    ui.painter().add(shadow.as_shape(rect, CornerRadius::ZERO));
                }
                ui.painter().rect(
                    rect,
                    CornerRadius::ZERO,
                    fill,
                    Stroke::new(stroke::HAIRLINE, palette.border),
                    egui::StrokeKind::Inside,
                );
                close = side_region(ui, rect, which, screens, Some(drawer));
                if drawer {
                    let edge = match which {
                        Which::Navigator => rect.right(),
                        Which::Inspector => rect.left(),
                    };
                    resized = edge_splitter(ui, which, edge, rect, &mut width, max_side);
                }
            });
        self.drawn.push((region_of(which), rect));
        let side = match which {
            Which::Navigator => &mut self.sides.get_mut(class).navigator,
            Which::Inspector => &mut self.sides.get_mut(class).inspector,
        };
        if resized {
            side.width = width;
        }
        if close {
            side.open = false;
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, rect: Rect, screens: &mut Screens) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let mut child = region_ui(
            ui,
            Region::TopBar,
            rect,
            Layout::left_to_right(Align::Center),
        );
        let ui = &mut child;
        let inner = rect.shrink2(Vec2::new(space::S, 0.0));
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        ui.add_space(space::S);
        let sides = *self.sides.get(self.class);
        let mut toggle = None;
        let mut go = None;
        let _ = menu_button(ui, &tr!("Menu"), Some(Icon::Menu), |ui| {
            if MenuItem::new(tr!("Home"))
                .icon(Icon::House)
                .show(ui)
                .clicked()
            {
                go = Some(Destination::Start);
                ui.close();
            }
            if MenuItem::new(tr!("Settings"))
                .icon(Icon::Settings)
                .shortcut(shortcuts::SETTINGS)
                .show(ui)
                .clicked()
            {
                go = Some(Destination::Settings);
                ui.close();
            }
            if MenuItem::new(tr!("About FireCraft"))
                .icon(Icon::Info)
                .show(ui)
                .clicked()
            {
                go = Some(Destination::Settings);
                screens.about_requested = true;
                ui.close();
            }
            ui.separator();
            if MenuItem::new(navigator_action(sides.navigator.open))
                .shortcut(shortcuts::TOGGLE_NAVIGATOR)
                .show(ui)
                .clicked()
            {
                toggle = Some(Which::Navigator);
                ui.close();
            }
            if MenuItem::new(inspector_action(sides.inspector.open))
                .shortcut(shortcuts::TOGGLE_INSPECTOR)
                .show(ui)
                .clicked()
            {
                toggle = Some(Which::Inspector);
                ui.close();
            }
        });
        if IconButton::new(Icon::Folder, navigator_action(sides.navigator.open))
            .selected(sides.navigator.open)
            .show(ui)
            .clicked()
        {
            toggle = Some(Which::Navigator);
        }
        ui.label(
            RichText::new(super::product_name())
                .text_style(Type::Heading.style())
                .color(PRODUCT.color(&palette)),
        );
        // The right-hand group, at the end of the bar, drawn after the rest so that the focus
        // moves from left to right.
        let space_left = inner.right() - ui.cursor().left() - self.top_right;
        if space_left > 0.0 {
            ui.add_space(space_left);
        }
        let before = ui.cursor().left();
        if IconButton::new(Icon::Info, inspector_action(sides.inspector.open))
            .selected(sides.inspector.open)
            .show(ui)
            .clicked()
        {
            toggle = Some(Which::Inspector);
        }
        let width = ui.min_rect().right() - before;
        if (width - self.top_right).abs() > shape::HALF {
            self.top_right = width;
            ui.ctx().request_repaint();
        }
        if let Some(which) = toggle {
            self.toggle(which);
        }
        if let Some(destination) = go {
            self.go(destination);
        }
    }

    fn rail(&mut self, ui: &mut Ui, rect: Rect) {
        let compact = self.class == LayoutClass::Compact;
        let layout = if compact {
            Layout::left_to_right(Align::Center)
        } else {
            Layout::top_down(Align::Center)
        };
        let mut child = region_ui(ui, Region::Rail, rect, layout);
        let ui = &mut child;
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        ui.add_space(space::S);
        let mut go = None;
        for (destination, icon, name) in [
            (Destination::Start, Icon::House, tr!("Home")),
            (Destination::Settings, Icon::Settings, tr!("Settings")),
        ] {
            if IconButton::new(icon, name)
                .selected(self.destination == destination)
                .show(ui)
                .clicked()
            {
                go = Some(destination);
            }
        }
        if let Some(destination) = go {
            self.go(destination);
        }
    }
}

const fn overlays(class: LayoutClass) -> bool {
    matches!(class, LayoutClass::Compact | LayoutClass::Medium)
}

const fn region_of(which: Which) -> Region {
    match which {
        Which::Navigator => Region::Navigator,
        Which::Inspector => Region::Inspector,
    }
}

fn navigator_action(open: bool) -> String {
    if open {
        tr!("Hide navigator")
    } else {
        tr!("Show navigator")
    }
}

fn inspector_action(open: bool) -> String {
    if open {
        tr!("Hide inspector")
    } else {
        tr!("Show inspector")
    }
}

/// A child `Ui` for `region` in `rect`, with the region's fixed id, role and name.
fn region_ui(ui: &mut Ui, region: Region, rect: Rect, layout: Layout) -> Ui {
    ui.new_child(
        UiBuilder::new()
            .scope_id(region_id(region))
            .max_rect(rect)
            .layout(layout)
            .accessibility_role(region.role())
            .accessibility_label(region.name()),
    )
}

/// The workspace: the destination's screen, scrolling on its own.
fn workspace(ui: &mut Ui, rect: Rect, destination: Destination, screens: &mut Screens) {
    let mut child = region_ui(ui, Region::Workspace, rect, Layout::top_down(Align::Min));
    let ui = &mut child;
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    ScrollArea::vertical()
        .id_salt(ident!("workspace-scroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            column(ui, |ui| match destination {
                Destination::Start => screens.start(ui),
                Destination::Settings => screens.settings(ui),
            });
        });
}

/// A centered column at most [`shell::COLUMN`] wide, with a margin on either side.
fn column(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let available = ui.available_width();
    let width = (available - space::L - space::L).clamp(0.0, shell::COLUMN);
    let side = ((available - width) * shape::HALF).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(side);
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            ui.add_space(space::XL);
            add(ui);
            ui.add_space(space::XL);
        });
    });
}

/// The navigator or the inspector in `rect`. `overlay` is `Some(true)` for a drawer and
/// `Some(false)` for a page, which get a button that closes them. Returns whether it was
/// pressed.
fn side_region(
    ui: &mut Ui,
    rect: Rect,
    which: Which,
    screens: &mut Screens,
    overlay: Option<bool>,
) -> bool {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let region = region_of(which);
    let mut child = region_ui(ui, region, rect, Layout::top_down(Align::Min));
    let ui = &mut child;
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    let mut close = false;
    let inner = rect.shrink(space::M);
    let mut content = ui.new_child(
        UiBuilder::new()
            .id_salt(ident!("side-content"))
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    let ui = &mut content;
    ui.horizontal(|ui| {
        if overlay == Some(false) {
            close = Button::quiet(tr!("Back"))
                .icon(Icon::ChevronLeft)
                .show(ui)
                .clicked();
        }
        ui.label(
            RichText::new(region.name())
                .text_style(Type::Heading.style())
                .color(REGION_TITLE.color(&palette)),
        );
        if overlay == Some(true) {
            let name = match which {
                Which::Navigator => tr!("Close navigator"),
                Which::Inspector => tr!("Close inspector"),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = IconButton::new(Icon::X, name).show(ui).clicked();
            });
        }
    });
    ui.add_space(space::S);
    ScrollArea::vertical()
        .id_salt(ident!("side-scroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| match which {
            Which::Navigator => screens.navigator(ui),
            Which::Inspector => screens.inspector(ui),
        });
    close
}

/// The splitter on the inner edge of a side region, at `edge` within `area`. Returns whether it
/// changed `width`.
fn edge_splitter(
    ui: &mut Ui,
    which: Which,
    edge: f32,
    area: Rect,
    width: &mut f32,
    max_side: f32,
) -> bool {
    let look = Look::of(ui.ctx());
    let grab = shape::SPLITTER_GRAB.max(look.min_target());
    let strip = Rect::from_min_max(
        Pos2::new(edge - grab * shape::HALF, area.top()),
        Pos2::new(edge + grab * shape::HALF, area.bottom()),
    );
    let name = match which {
        Which::Navigator => tr!("Navigator width"),
        Which::Inspector => tr!("Inspector width"),
    };
    let mut child = ui.new_child(
        UiBuilder::new()
            .scope_id(region_id(region_of(which)).with(ident!("edge")))
            .max_rect(strip)
            .layout(Layout::left_to_right(Align::Min)),
    );
    // The splitter's position is the size of the region before it: the navigator's width, or
    // for the inspector the space left of it.
    let span = area.width();
    let (mut position, limits) = match which {
        Which::Navigator => (*width, shell::SIDE_MIN..=max_side),
        Which::Inspector => (span - *width, (span - max_side)..=(span - shell::SIDE_MIN)),
    };
    let response = splitter(
        &mut child,
        &name,
        Split::Horizontal,
        &mut position,
        limits,
        area.height(),
    );
    if !response.changed() {
        return false;
    }
    *width = match which {
        Which::Navigator => position,
        Which::Inspector => span - position,
    };
    true
}

fn status_bar(ui: &mut Ui, rect: Rect, screens: &Screens) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut child = region_ui(
        ui,
        Region::StatusBar,
        rect,
        Layout::left_to_right(Align::Center),
    );
    let ui = &mut child;
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    ui.add_space(space::M);
    ui.label(
        RichText::new(screens.status())
            .text_style(Type::Caption.style())
            .color(STATUS.color(&palette)),
    );
}

/// One edge of a rectangle, as the two ends of a line.
#[derive(Clone, Copy)]
enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    fn of(self, rect: Rect) -> [Pos2; 2] {
        match self {
            Self::Top => [rect.left_top(), rect.right_top()],
            Self::Bottom => [rect.left_bottom(), rect.right_bottom()],
            Self::Left => [rect.left_top(), rect.left_bottom()],
            Self::Right => [rect.right_top(), rect.right_bottom()],
        }
    }
}

fn split_top(rect: Rect, height: f32) -> (Rect, Rect) {
    let y = (rect.top() + height).min(rect.bottom());
    (
        Rect::from_min_max(rect.min, Pos2::new(rect.right(), y)),
        Rect::from_min_max(Pos2::new(rect.left(), y), rect.max),
    )
}

fn split_bottom(rect: Rect, height: f32) -> (Rect, Rect) {
    let y = (rect.bottom() - height).max(rect.top());
    (
        Rect::from_min_max(rect.min, Pos2::new(rect.right(), y)),
        Rect::from_min_max(Pos2::new(rect.left(), y), rect.max),
    )
}

fn split_left(rect: Rect, width: f32) -> (Rect, Rect) {
    let x = (rect.left() + width).min(rect.right());
    (
        Rect::from_min_max(rect.min, Pos2::new(x, rect.bottom())),
        Rect::from_min_max(Pos2::new(x, rect.top()), rect.max),
    )
}

fn split_right(rect: Rect, width: f32) -> (Rect, Rect) {
    let x = (rect.right() - width).max(rect.left());
    (
        Rect::from_min_max(rect.min, Pos2::new(x, rect.bottom())),
        Rect::from_min_max(Pos2::new(x, rect.top()), rect.max),
    )
}
