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
    Align, Area, CornerRadius, Id, Key, KeyboardShortcut, LayerId, Layout, Modifiers, Order, Pos2,
    Rect, RichText, ScrollArea, Stroke, Ui, UiBuilder, Vec2, ViewportCommand,
};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::action::Action;
use super::add::{Add, Start as AddStart};
use super::editing::arrange::{self, Move};
use super::layout::{LayoutClass, PerClass};
use super::palette;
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
    /// Minimizes the window: the desktop app on macOS only (UX-007).
    pub const MINIMIZE_WINDOW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::M);
    /// Closes the window, which ends the app: the desktop app on macOS only (UX-007), while no
    /// tab claims the key first.
    pub const CLOSE_WINDOW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);

    /// Closes the focused tab (UX-021); on the web, where the browser keeps `Mod+W`, `Alt+W`.
    pub const CLOSE_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
    pub const CLOSE_TAB_WEB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::W);
    /// The next and the previous tab of the focused pane: Ctrl, also on macOS, as the system's
    /// own tab bars have it; on the web `Alt+]` and `Alt+[`.
    pub const NEXT_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::CTRL, Key::Tab);
    pub const PREVIOUS_TAB: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::CTRL.plus(Modifiers::SHIFT), Key::Tab);
    pub const NEXT_TAB_WEB: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::ALT, Key::CloseBracket);
    pub const PREVIOUS_TAB_WEB: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::ALT, Key::OpenBracket);
    /// Reopens the tab closed last (UX-308); no default on the web.
    pub const REOPEN_CLOSED_TAB: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::T);
    /// Back and forward in a tab (UX-023): `Alt+Left` and `Alt+Right` on Windows and Linux,
    /// `Cmd+[` and `Cmd+]` on macOS; no default on the web.
    pub const BACK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft);
    pub const FORWARD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight);
    pub const BACK_MAC: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND, Key::OpenBracket);
    pub const FORWARD_MAC: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND, Key::CloseBracket);
    /// Focus the next and the previous pane, and move the focused tab to the next pane
    /// (UX-310), the same on the web.
    pub const FOCUS_NEXT_PANE: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::ALT), Key::CloseBracket);
    pub const FOCUS_PREVIOUS_PANE: KeyboardShortcut =
        KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::ALT), Key::OpenBracket);
    pub const MOVE_TAB_TO_NEXT_PANE: KeyboardShortcut = KeyboardShortcut::new(
        Modifiers::COMMAND
            .plus(Modifiers::ALT)
            .plus(Modifiers::SHIFT),
        Key::CloseBracket,
    );
    /// Splits the focused pane to the right (UX-022), the same on the web.
    pub const SPLIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Backslash);

    /// The keys of the numbered tabs, `1` to `8` (section 10).
    const NUMBERS: [Key; crate::tokens::workspace::NUMBERED_TABS] = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
    ];

    /// The modifiers of the tab shortcuts: `Mod` on desktop, `Alt` on the web, where the
    /// browser keeps `Mod` with these keys for its own tabs.
    const fn tab_modifiers(web: bool) -> Modifiers {
        if web {
            Modifiers::ALT
        } else {
            Modifiers::COMMAND
        }
    }

    /// Goes to the tab `number`, from 1 to 8, of the focused pane.
    #[must_use]
    pub fn numbered_tab(number: usize, web: bool) -> Option<KeyboardShortcut> {
        let key = number.checked_sub(1).and_then(|at| NUMBERS.get(at))?;
        Some(KeyboardShortcut::new(tab_modifiers(web), *key))
    }

    /// Goes to the last tab of the focused pane.
    #[must_use]
    pub const fn last_tab(web: bool) -> KeyboardShortcut {
        KeyboardShortcut::new(tab_modifiers(web), Key::Num9)
    }
}

/// The window shortcuts of a Mac app (UX-007): Command-M minimizes the window and Command-W
/// closes it, as the items of a Window menu do. The menu bar the desktop host gets from its
/// toolkit has only the application menu (About, Hide, Hide Others, Show All, Quit), so nothing
/// else gives these keys their meaning, and a Command key that no menu item claims reaches the
/// app as an ordinary key press.
///
/// Only the desktop app on macOS acts on them. On Windows and Linux Ctrl+M and Ctrl+W mean
/// nothing for a window (Alt+F4 closes it, and the system handles that), and in a browser they
/// belong to the browser, whatever system it runs on.
///
/// The shortcuts are read after everything else in the frame has had its chance to consume the
/// key, so that a later owner of `Mod+W` (closing a tab, from M2) claims it first and the window
/// closes only when nothing did. A text field being edited needs no exception: a key pressed with
/// Command never types.
pub(crate) fn handle_window_keys(ctx: &egui::Context, platform: PlatformKind) {
    if platform != PlatformKind::Desktop || ctx.os() != egui::os::OperatingSystem::Mac {
        return;
    }
    for action in [Action::MinimizeWindow, Action::CloseWindow] {
        if let Some(shortcut) = action.shortcut(platform, true)
            && consume_exact(ctx, &shortcut)
        {
            window_action(ctx, &action);
        }
    }
}

/// Performs an action on the window: the window keys of a Mac app (UX-007).
fn window_action(ctx: &egui::Context, action: &Action) {
    match action {
        Action::MinimizeWindow => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
        Action::CloseWindow => ctx.send_viewport_cmd(ViewportCommand::Close),
        _ => {}
    }
}

/// Moves the connection `id` in the user's order (CON-061).
fn move_connection(screens: &mut Screens, id: &str, change: &Move) {
    if let Some(view) = screens.connections.get(id).cloned() {
        screens.editing.outcome = None;
        arrange::apply(screens, &view, change);
    }
}

/// How an action was asked for: the control that asked, which gets the focus back when what it
/// opens closes, and whether it was used from the keyboard (or by assistive technology).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Via {
    pub opener: Option<Id>,
    pub keyboard: bool,
}

impl Via {
    /// Asked for by the control of `response`, which gets the focus back.
    pub(crate) fn opened_by(response: &egui::Response) -> Self {
        Self {
            opener: Some(response.id),
            keyboard: !response.clicked_by(egui::PointerButton::Primary),
        }
    }
}

/// Consumes every press of `shortcut` made with its modifiers and no other, and returns whether
/// one of them was a first press. egui's own matching ignores an extra Shift or Option, and
/// Control held with Command, so Command-Shift-W would close the window and Ctrl+Shift+I, which
/// opens a browser's developer tools, would toggle the inspector. Here Command and Control held
/// together on a Mac are not Command alone. The modifiers compared are Ctrl or Command, Shift,
/// and Alt or Option: egui reports no Windows or Super key outside macOS.
///
/// A key held down repeats; the shortcuts toggle and act on the window, so a repeat must not act
/// again, or a held Command-B would open and close the navigator at the key-repeat rate. A
/// repeat is still consumed, so that it reaches nothing else in the frame either.
fn consume_exact(ctx: &egui::Context, shortcut: &KeyboardShortcut) -> bool {
    let wanted = shortcut.modifiers;
    let exact = |pressed: &Modifiers| {
        let same = pressed.alt == wanted.alt && pressed.shift == wanted.shift;
        // Ctrl named as such (`Ctrl+Tab`) is Ctrl on every system, the Control key on a Mac,
        // and not Command.
        let control = if wanted.command {
            pressed.command && !(pressed.mac_cmd && pressed.ctrl)
        } else if wanted.ctrl {
            pressed.ctrl && !pressed.mac_cmd
        } else {
            !(pressed.command || pressed.ctrl || pressed.mac_cmd)
        };
        same && control
    };
    ctx.input_mut(|input| {
        let mut first_press = false;
        input.events.retain(|event| match event {
            egui::Event::Key {
                key,
                modifiers,
                pressed: true,
                repeat,
                ..
            } if *key == shortcut.logical_key && exact(modifiers) => {
                first_press |= !*repeat;
                false
            }
            _ => true,
        });
        first_press
    })
}

/// Where the workspace is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Destination {
    /// Home, the list of projects, where the app starts (UX-360).
    #[default]
    Start,
    /// The overview of the active connection (UX-361).
    Overview,
    /// Settings, About among its sections (UX-164).
    Settings,
}

/// One side region: whether it is open, and how wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// Whether it is shown.
    pub open: bool,
    /// Its width in layout points, as the user left it.
    pub width: f32,
}

/// The navigator and the inspector of one layout class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sides {
    pub(crate) navigator: Side,
    pub(crate) inspector: Side,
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

/// A value for each side region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct BySide<T> {
    navigator: T,
    inspector: T,
}

impl<T> BySide<T> {
    const fn get(&self, which: Which) -> &T {
        match which {
            Which::Navigator => &self.navigator,
            Which::Inspector => &self.inspector,
        }
    }

    const fn get_mut(&mut self, which: Which) -> &mut T {
        match which {
            Which::Navigator => &mut self.navigator,
            Which::Inspector => &mut self.inspector,
        }
    }
}

/// The shell's own state.
#[derive(Debug)]
pub(crate) struct Shell {
    /// The side regions of each class, as the user left them.
    pub(crate) sides: PerClass<Sides>,
    /// The class of the last frame.
    pub(crate) class: LayoutClass,
    pub(crate) destination: Destination,
    /// Where each region was drawn in the last frame.
    pub(crate) drawn: Vec<(Region, Rect)>,
    /// How wide the top bar's right-hand group was in the last frame, to place it at the end
    /// while keeping the focus order left to right.
    top_right: f32,
    /// The control that opened each side region, which gets the focus back when the region
    /// closes while it holds the focus (UX-121).
    openers: BySide<Option<Id>>,
    /// The buttons in the top bar that show and hide each side region, as last drawn: the focus
    /// goes there when a side region that holds it closes and its opener is not shown (UX-040).
    toggles: BySide<Option<Id>>,
    /// The side region that held the focus at the end of the last frame, until this frame is
    /// drawn: whether the control that has the focus now is shown is known only then.
    held: Option<Which>,
    /// The region that held the keyboard focus at the end of the last frame.
    focus_in: Option<Region>,
    /// The control of a region that had the keyboard focus at the end of the last frame, which
    /// gets it back after an Escape (UX-121).
    last_focused: Option<Id>,
    /// A page or drawer whose first control takes the focus when it is next drawn.
    focus_into: Option<Which>,
    /// Whether the rail's button of the place shown takes the focus when it is next drawn: the
    /// last tab was closed from the keyboard, and with it the control that held the focus
    /// (UX-121).
    focus_rail: bool,
    /// The layer the regions are drawn on; pages and drawers have layers of their own.
    layer: Option<LayerId>,
    /// The command palette (UX-025).
    palette: palette::Palette,
    /// The actions the regions asked for while they were drawn, performed once all are.
    queued: Vec<(Action, Via)>,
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
            openers: BySide::default(),
            toggles: BySide::default(),
            held: None,
            focus_in: None,
            last_focused: None,
            focus_into: None,
            focus_rail: false,
            layer: None,
            palette: palette::Palette::default(),
            queued: Vec::new(),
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
    /// Opens or closes a side region in the current class, opened by `opener` when it opens.
    /// In Compact and Medium only one side is open at a time, as a page or a drawer over the
    /// workspace. Returns whether it is now open.
    fn toggle(&mut self, which: Which, opener: Option<Id>) -> bool {
        let class = self.class;
        let sides = self.sides.get_mut(class);
        let (side, other) = match which {
            Which::Navigator => (&mut sides.navigator, &mut sides.inspector),
            Which::Inspector => (&mut sides.inspector, &mut sides.navigator),
        };
        side.open = !side.open;
        let opened = side.open;
        if opened && overlays(class) {
            other.open = false;
        }
        if opened {
            *self.openers.get_mut(which) = opener;
        }
        opened
    }

    /// Goes to `destination`, closing a side page or drawer that covers the workspace.
    pub(crate) fn go(&mut self, destination: Destination) {
        self.destination = destination;
        if overlays(self.class) {
            let sides = self.sides.get_mut(self.class);
            sides.navigator.open = false;
            sides.inspector.open = false;
        }
    }

    /// Handles the shell's shortcuts, and Escape on an open page or drawer, from this frame's
    /// input. Each shortcut has the Command or Ctrl modifier, so typing never triggers one, and
    /// acts only with its own modifiers.
    pub(crate) fn handle_keys(&mut self, ctx: &egui::Context, screens: &mut Screens) {
        self.keep_focus_after_escape(ctx);
        // What has the focus in a region now opens a side region by shortcut, and gets the
        // focus back.
        let opener = ctx
            .memory(|memory| memory.focused())
            .filter(|_| self.focus_in.is_some());
        let via = Via {
            opener,
            keyboard: true,
        };
        // The shell's shortcuts, each the shortcut of its action (ARC-034). The window keys
        // come last in the frame ([`handle_window_keys`]), and the zoom keys with the app's
        // appearance.
        for action in [
            Action::ToggleNavigator,
            Action::ToggleInspector,
            Action::GoSettings,
            Action::OpenPalette,
        ] {
            if let Some(shortcut) = action.shortcut(screens.platform, false)
                && consume_exact(ctx, &shortcut)
            {
                self.perform(ctx, action, screens, via);
            }
        }
        self.workspace_keys(ctx, screens, via);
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

    /// The workspace's shortcuts (section 10), while the workspace shows its tabs and no dialog
    /// or menu is open: each acts on the focused pane and its focused tab. `Mod+W` closes a tab
    /// here before the window keys see it (UX-007).
    fn workspace_keys(&mut self, ctx: &egui::Context, screens: &mut Screens, via: Via) {
        if self.destination != Destination::Overview
            || egui::Popup::is_any_open(ctx)
            || self.palette.is_open()
            || screens.workspace.model.is_empty()
            || screens.workspace.rename.is_open()
            || screens.workspace.chooser.is_open()
            || screens.workspace.guard.is_open()
        {
            return;
        }
        let mac = ctx.os() == egui::os::OperatingSystem::Mac;
        let focused = screens.workspace.model.focused_tab().map(|tab| tab.id());
        let mut actions = vec![
            Action::NextTab,
            Action::PreviousTab,
            Action::GoToLastTab,
            Action::ReopenClosedTab,
            Action::FocusNextPane,
            Action::FocusPreviousPane,
        ];
        actions.extend((1..=tokens::workspace::NUMBERED_TABS).map(Action::GoToTab));
        if let Some(tab) = focused {
            actions.extend([
                Action::SplitRight(tab),
                Action::CloseTab(tab),
                Action::Back(tab),
                Action::Forward(tab),
                Action::MoveTabToNextPane(tab),
            ]);
        }
        for action in actions {
            if let Some(shortcut) = action.shortcut(screens.platform, mac)
                && consume_exact(ctx, &shortcut)
            {
                self.perform(ctx, action, screens, via);
            }
        }
    }

    /// Performs `action`, asked for as `via` says: the one place the shell's actions, its
    /// shortcuts, the tabs and the command palette lead to (ARC-034).
    pub(crate) fn perform(
        &mut self,
        ctx: &egui::Context,
        action: Action,
        screens: &mut Screens,
        via: Via,
    ) {
        match action {
            Action::GoHome => self.go(Destination::Start),
            Action::GoSettings => self.go(Destination::Settings),
            Action::ShowAbout => {
                self.go(Destination::Settings);
                screens.about_requested = true;
                screens.about_opened = true;
            }
            Action::ShowSetting(setting) => {
                self.go(Destination::Settings);
                screens.search = setting.label();
            }
            Action::ToggleNavigator | Action::ToggleInspector => {
                let which = if action == Action::ToggleNavigator {
                    Which::Navigator
                } else {
                    Which::Inspector
                };
                // Opened from the keyboard, a page or drawer takes the focus: it covers the
                // workspace, and the keyboard goes on inside it. A side region beside the
                // workspace leaves the focus where it is, as a button that shows and hides a
                // panel does. The pointer never moves the focus.
                if self.toggle(which, via.opener) && via.keyboard && overlays(self.class) {
                    self.focus_into = Some(which);
                }
            }
            Action::OpenPalette => self.palette.open(via.opener),
            Action::AddConnection => screens.add_connection(),
            Action::OpenConnection(id) => screens.open(&id),
            Action::ShowTab(_)
            | Action::CloseTab(_)
            | Action::CloseOtherTabs(_)
            | Action::CloseTabsToTheRight(_)
            | Action::MoveTabLeft(_)
            | Action::MoveTabRight(_)
            | Action::MoveTabTo(..)
            | Action::MoveTabToNextPane(_)
            | Action::PinTab(_)
            | Action::UnpinTab(_)
            | Action::DuplicateTab(_)
            | Action::RenameTab(_)
            | Action::ResetTabTitle(_)
            | Action::ChangeConnection(_)
            | Action::SetTabConnection(..)
            | Action::SplitRight(_)
            | Action::SplitBelow(_)
            | Action::FocusNextPane
            | Action::FocusPreviousPane
            | Action::NextTab
            | Action::PreviousTab
            | Action::GoToTab(_)
            | Action::GoToLastTab
            | Action::ReopenClosedTab
            | Action::ReopenClosed(_)
            | Action::Back(_)
            | Action::Forward(_)
            | Action::ClearResults(_)
            | Action::LoadTab(_)
            | Action::TabTypeAction(..)
            | Action::Open(..) => {
                let was_empty = screens.workspace.model.is_empty();
                let went = super::workspace::perform(ctx, action, screens, via);
                // The last tab closed from the keyboard took the focus with it: the rail's
                // button of the place now shown takes it, never nothing (UX-121).
                if via.keyboard && !was_empty && screens.workspace.model.is_empty() {
                    self.focus_rail = true;
                }
                match went {
                    // Closing the last tab goes back to Home; with none open, nothing else
                    // moves the workspace.
                    Some(Destination::Start)
                        if was_empty || self.destination != Destination::Overview => {}
                    Some(destination) => self.go(destination),
                    None => {}
                }
            }
            Action::ZoomIn | Action::ZoomOut | Action::ZoomReset => screens.zoom(&action),
            Action::ResetSettings(section) => {
                self.go(Destination::Settings);
                screens.resetting.ask(section, via.opener);
            }
            Action::ToggleVerboseLogging => {
                let logger = screens.engine.engine().logger();
                logger.set_verbose(!logger.is_verbose());
            }
            Action::ShowDiagnostics => {
                self.go(Destination::Settings);
                screens.diagnostics.shown = true;
                screens.about_requested = true;
                screens.about_opened = true;
            }
            Action::MinimizeWindow | Action::CloseWindow => window_action(ctx, &action),
            Action::TestConnection(id) => {
                let engine = screens.engine.clone();
                screens.overview.test(&engine, &id);
                ctx.request_repaint();
            }
            Action::CancelTest(id) => screens.overview.cancel_test(&id),
            Action::ConnectionSettings(id) => {
                if let Some(view) = screens.connections.get(&id).cloned() {
                    screens.editing.settings.open_for(&view, via.opener);
                }
            }
            Action::FindEmulators => {
                let engine = screens.engine.clone();
                screens.emulators.discovery.start(&engine);
                ctx.request_repaint();
            }
            Action::StopFindingEmulators => screens.emulators.discovery.stop(),
            Action::ClearData(family) => super::data::ask_clear(screens, family, via.opener),
            Action::EraseAllData => super::data::ask_erase(screens, via.opener),
            Action::ExportSettings => super::data::start_export(screens, ctx),
            Action::ImportSettings => super::data::ask_import(screens, ctx, via.opener),
            Action::AddProjectWith(id) => {
                if let Some(view) = screens.connections.get(&id).cloned()
                    && screens.adding.is_none()
                {
                    screens.adding = Some(Add::new(AddStart::Project(Box::new(view))));
                }
            }
            Action::GiveCredential(id) => {
                if let Some(view) = screens.connections.get(&id).cloned()
                    && screens.adding.is_none()
                {
                    let start = super::overview::credential_start(screens, &view);
                    screens.adding = Some(Add::new(start));
                }
            }
            Action::DuplicateConnection(id) => {
                if let Some(view) = screens.connections.get(&id).cloned() {
                    super::home::duplicate(screens, &view);
                }
            }
            Action::RemoveConnection(id) => {
                if let Some(view) = screens.connections.get(&id).cloned() {
                    super::home::ask_remove(screens, &view, via.opener);
                }
            }
            Action::MoveUp(id) => move_connection(screens, &id, &Move::Up),
            Action::MoveDown(id) => move_connection(screens, &id, &Move::Down),
            Action::MoveOutOfGroup(id) => move_connection(screens, &id, &Move::Out),
            Action::MoveToGroup(id) => {
                if let Some(view) = screens.connections.get(&id).cloned() {
                    screens.editing.outcome = None;
                    arrange::ask_group(screens, &view, via.opener);
                }
            }
            Action::RemoveCredential(id) => {
                if let Some(view) = screens.connections.get(&id).cloned() {
                    screens.editing.outcome = None;
                    super::editing::credential::start(ctx, screens, &view, via.opener);
                }
            }
            Action::RefreshProjects(id) => {
                let engine = screens.engine.clone();
                screens.overview.refresh(&engine, &id);
            }
            Action::ConfirmAccount(id) => {
                if let Some(view) = screens.connections.get(&id).cloned() {
                    let engine = screens.engine.clone();
                    screens.overview.confirm_account(&engine, &view);
                }
            }
            Action::SwitchAccount(id) => {
                if let Some(view) = screens.connections.get(&id).cloned() {
                    let engine = screens.engine.clone();
                    screens.overview.ask_switch(&engine, &view, via.opener);
                }
            }
            Action::ListProjects(account) => super::google::list_projects(screens, &account),
            Action::CancelProjectList(account) => super::google::cancel_listing(screens, &account),
            Action::SignOut(account) => super::google::sign_out(screens, &account, via.opener),
            Action::AddFromAccount(account, project) => {
                super::google::ask_add(screens, &account, project.as_deref());
            }
            Action::SignInAgain(account) => super::google::begin(screens, &account, None, false),
            Action::SupplyClient(account) => super::google::begin(screens, &account, None, true),
            Action::GrantAccess(account, service) => {
                super::google::begin(screens, &account, Some(service), false);
            }
        }
        ctx.request_repaint();
    }

    /// The dialogs the shell owns, over everything else: the command palette (UX-025). What
    /// is chosen in it is performed at once.
    pub(crate) fn dialogs(&mut self, ctx: &egui::Context, screens: &mut Screens) {
        // The palette gives the focus back to what opened it as it closes; what it runs
        // moves the focus no further.
        if let Some(action) = palette::show(ctx, &mut self.palette, screens) {
            self.perform(ctx, action, screens, Via::default());
        }
        // What the screens' dialogs asked for.
        self.perform_asked(ctx, screens);
    }

    /// Escape never leaves the focus on nothing (UX-121). egui drops the focus on Escape before
    /// the frame starts, wherever it is; this gives it back to the control of a region that had
    /// it at the end of the last frame. When that control is in a page or drawer that this
    /// Escape closes, [`Shell::keep_focus`] then moves the focus on to what opened it, as for
    /// any other way of closing it; anywhere else the control is still drawn, and keeps the
    /// focus. A control in a menu or a dialog belongs to no region, and those give the focus
    /// back themselves. A code field is left alone: there Escape, then Tab, is the way out.
    fn keep_focus_after_escape(&self, ctx: &egui::Context) {
        let escaped = ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key { key: Key::Escape, pressed: true, modifiers, .. }
                        if !modifiers.any()
                )
            })
        });
        if escaped
            && ctx.memory(|memory| memory.focused()).is_none()
            && let Some(last) = self.last_focused
            && !crate::focus::keeps_tab(ctx, last)
        {
            ctx.memory_mut(|memory| memory.request_focus(last));
        }
    }

    /// The side region shown as a page over the workspace, in Compact.
    const fn page(&self) -> Option<Which> {
        if !matches!(self.class, LayoutClass::Compact) {
            return None;
        }
        let sides = self.sides.get(self.class);
        if sides.navigator.open {
            Some(Which::Navigator)
        } else if sides.inspector.open {
            Some(Which::Inspector)
        } else {
            None
        }
    }

    /// Whether `region` is drawn, and reachable, in the current state.
    const fn shows(&self, region: Region) -> bool {
        match region {
            Region::TopBar | Region::Rail | Region::StatusBar => true,
            Region::Workspace => self.page().is_none(),
            Region::Navigator => self.side(Which::Navigator).open,
            Region::Inspector => self.side(Which::Inspector).open,
        }
    }

    /// Keeps the keyboard focus somewhere defined when what held it is no longer shown
    /// (UX-040, UX-121): a side region that held it has closed, by any way (Escape, Back, its
    /// close button, its toggle, its shortcut, another destination or a class of its own), or a
    /// page now covers the workspace that held it.
    ///
    /// A closed side region gives the focus to the control that opened it, or, when nothing
    /// did, to its toggle in the top bar. A page that covers the focus takes it, on its first
    /// control: nothing under a page is reachable. `class_changed` says whether this frame has
    /// another layout class than the last. Whether the control that has the focus then is drawn
    /// is checked once the frame is drawn, by [`Shell::confirm_focus`].
    fn keep_focus(&mut self, ctx: &egui::Context, class_changed: bool) {
        let held = match self.focus_in {
            Some(Region::Navigator) => Some(Which::Navigator),
            Some(Region::Inspector) => Some(Which::Inspector),
            _ => None,
        };
        // After a change of class, what a side region holds may be drawn differently, or not
        // at all: a drawer's or a page's own controls (Back, Close) are not drawn beside the
        // workspace.
        self.held = held.filter(|_| class_changed);
        let Some(region) = self.focus_in else {
            return;
        };
        if self.shows(region) {
            return;
        }
        let closed = match region {
            Region::Navigator => Which::Navigator,
            Region::Inspector => Which::Inspector,
            Region::Workspace => {
                self.focus_into = self.page();
                return;
            }
            Region::TopBar | Region::Rail | Region::StatusBar => return,
        };
        let opener = self.openers.get_mut(closed).take();
        if let Some(target) = opener.or(*self.toggles.get(closed)) {
            ctx.memory_mut(|memory| memory.request_focus(target));
        }
        self.held = Some(closed);
        self.focus_in = None;
    }

    /// Once every region is drawn, when the side region that held the focus has closed or the
    /// class has changed: if no control that takes the focus was drawn in this frame where the
    /// focus is now, or the focus is on nothing, gives it to that region's toggle, so that it is
    /// never on a control that is not shown, nor on nothing (UX-040, UX-121).
    ///
    /// This is the case when the opener that [`Shell::keep_focus`] gave the focus back to is a
    /// drawer's or a page's own control (Back, Close) and the class has changed, or when the
    /// focus was on such a control and the new class shows the same region beside the
    /// workspace, which has neither. Whether a region is shown does not tell; whether the
    /// control was drawn does. A control drawn in its place with the same id but that takes no
    /// focus (a label) makes egui drop the focus, hence the check for nothing. The toggles are
    /// drawn in every frame, in the top bar, before this runs.
    fn confirm_focus(&mut self, ctx: &egui::Context) {
        let Some(held) = self.held.take() else {
            return;
        };
        let shown = ctx
            .memory(|memory| memory.focused())
            .is_some_and(|focused| {
                ctx.viewport(|viewport| {
                    viewport
                        .this_pass
                        .widgets
                        .get(focused)
                        .is_some_and(|widget| widget.sense.is_focusable())
                })
            });
        if !shown && let Some(toggle) = *self.toggles.get(held) {
            ctx.memory_mut(|memory| memory.request_focus(toggle));
        }
    }

    /// Notes which region holds the keyboard focus at the end of the frame.
    fn note_focus(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|memory| memory.focused());
        self.focus_in = focused
            .and_then(|id| ctx.read_response(id))
            .and_then(|response| self.region_holding(&response));
        self.last_focused = focused.filter(|_| self.focus_in.is_some());
    }

    /// The region that holds the control of `response`, if a region does (a menu does not).
    fn region_holding(&self, response: &egui::Response) -> Option<Region> {
        for which in [Which::Navigator, Which::Inspector] {
            if response.layer_id == overlay_layer(which) {
                return Some(region_of(which));
            }
        }
        if Some(response.layer_id) != self.layer {
            return None;
        }
        let rect_of = |region: Region| {
            self.drawn
                .iter()
                .find(|(drawn, _)| *drawn == region)
                .map(|(_, rect)| *rect)
        };
        const MIDDLE: [Region; 3] = [Region::Navigator, Region::Inspector, Region::Workspace];
        if response.interact_rect.is_positive() {
            // The side regions first: a splitter sits on the line between a side region and
            // the workspace, and belongs to the side region.
            let center = response.interact_rect.center();
            MIDDLE
                .into_iter()
                .chain([Region::TopBar, Region::Rail, Region::StatusBar])
                .find(|region| rect_of(*region).is_some_and(|rect| rect.contains(center)))
        } else {
            // Scrolled out of its region's view: the column it is in says which region.
            let x = response.rect.center().x;
            MIDDLE
                .into_iter()
                .find(|region| rect_of(*region).is_some_and(|rect| rect.x_range().contains(x)))
        }
    }

    /// Lays out and draws every region in `rect`, the app's whole area, at least as wide as
    /// the narrowest layout width. `layout_width` decides the class.
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        layout_width: f32,
        screens: &mut Screens,
    ) {
        let previous = self.class;
        self.class = LayoutClass::of_width(layout_width);
        self.layer = Some(ui.layer_id());
        self.keep_focus(ui.ctx(), self.class != previous);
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
            self.rail(ui, rail, screens);
        }
        self.middle(ui, middle, layout_width, screens);
        if class == LayoutClass::Compact {
            self.rail(ui, rail, screens);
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
        self.confirm_focus(ui.ctx());
        self.note_focus(ui.ctx());
        self.perform_asked(ui.ctx(), screens);
    }

    /// Performs what the regions and the screens asked for while they were drawn.
    fn perform_asked(&mut self, ctx: &egui::Context, screens: &mut Screens) {
        let asked = core::mem::take(&mut self.queued)
            .into_iter()
            .chain(core::mem::take(&mut screens.asked));
        for (action, via) in asked.collect::<Vec<_>>() {
            self.perform(ctx, action, screens, via);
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
                // One region at a time. Under a page the workspace is not drawn, so nothing
                // in it can be reached or read; its state lives in the screens and in egui's
                // memory, and is there again when the page closes.
                if let Some(which) = self.page() {
                    self.overlay(ui, area, which, screens, false);
                } else {
                    workspace(ui, area, self.destination, screens, &mut self.queued, class);
                    self.drawn.push((Region::Workspace, area));
                }
            }
            LayoutClass::Medium => {
                workspace(ui, area, self.destination, screens, &mut self.queued, class);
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
                    let _ = side_region(ui, rect, Which::Navigator, screens, None, false);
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
                workspace(ui, work, self.destination, screens, &mut self.queued, class);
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
                    let _ = side_region(ui, rect, Which::Inspector, screens, None, false);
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
        let class = self.class;
        let mut close = false;
        let mut width = rect.width();
        let mut resized = false;
        let max_side =
            (ui.ctx().content_rect().width() * shell::SIDE_MAX_SHARE).max(shell::SIDE_MIN);
        let focus_first = self.focus_into.take_if(|into| *into == which).is_some();
        let _ = Area::new(overlay_layer(which).id)
            .order(Order::Foreground)
            .fixed_pos(rect.min)
            .constrain(false)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(rect.size());
                ui.set_max_size(rect.size());
                if drawer {
                    let shadow = egui::Shadow {
                        offset: tokens::elevation::POPOVER_OFFSET,
                        blur: tokens::elevation::POPOVER_BLUR,
                        spread: tokens::elevation::SPREAD,
                        color: palette.shadow,
                    };
                    ui.painter().add(shadow.as_shape(rect, CornerRadius::ZERO));
                    ui.painter().rect(
                        rect,
                        CornerRadius::ZERO,
                        palette.raised,
                        Stroke::new(stroke::HAIRLINE, palette.border),
                        egui::StrokeKind::Inside,
                    );
                } else {
                    // A page fills the space between the bars, which draw the lines at its
                    // edges: it has no border of its own against the window.
                    ui.painter()
                        .rect_filled(rect, CornerRadius::ZERO, palette.surface);
                }
                close = side_region(ui, rect, which, screens, Some(drawer), focus_first);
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
        // The action asked for, and how (ARC-034).
        let mut asked: Option<(Action, Via)> = None;
        let mut from_menu = false;
        // Whether the control that asked was used from the keyboard (or by assistive
        // technology), not with the pointer.
        let not_pointer =
            |response: &egui::Response| !response.clicked_by(egui::PointerButton::Primary);
        let platform = screens.platform;
        let menu = menu_button(ui, &tr!("Menu"), Some(Icon::Menu), |ui| {
            let items = [
                (Action::GoHome, tr!("Home"), Some(Icon::House)),
                (Action::GoSettings, tr!("Settings"), Some(Icon::Settings)),
                (Action::ShowAbout, tr!("About FireCraft"), Some(Icon::Info)),
                (
                    Action::OpenPalette,
                    tr!("Command palette"),
                    Some(Icon::Search),
                ),
            ];
            for (action, name, icon) in items {
                let mut item = MenuItem::new(name);
                if let Some(icon) = icon {
                    item = item.icon(icon);
                }
                if let Some(shortcut) = action.shortcut(platform, false) {
                    item = item.shortcut(shortcut);
                }
                let item = item.show(ui);
                if item.clicked() {
                    asked = Some((
                        action,
                        Via {
                            opener: None,
                            keyboard: not_pointer(&item),
                        },
                    ));
                    from_menu = true;
                    ui.close();
                }
            }
            // Recently closed (UX-308): here too, so that it is reached when no tab is open.
            if let Some(action) = super::workspace::bar::recently_closed_menu(ui, screens) {
                asked = Some((action, Via::default()));
                from_menu = true;
                ui.close();
            }
            ui.separator();
            for (action, name) in [
                (
                    Action::ToggleNavigator,
                    navigator_action(sides.navigator.open),
                ),
                (
                    Action::ToggleInspector,
                    inspector_action(sides.inspector.open),
                ),
            ] {
                let mut item = MenuItem::new(name);
                if let Some(shortcut) = action.shortcut(platform, false) {
                    item = item.shortcut(shortcut);
                }
                let item = item.show(ui);
                if item.clicked() {
                    asked = Some((
                        action,
                        Via {
                            opener: None,
                            keyboard: not_pointer(&item),
                        },
                    ));
                    from_menu = true;
                    ui.close();
                }
            }
        });
        if from_menu && let Some((_, via)) = &mut asked {
            via.opener = Some(menu.response.id);
        }
        let navigator = IconButton::new(Icon::Folder, navigator_action(sides.navigator.open))
            .selected(sides.navigator.open)
            .show(ui);
        self.toggles.navigator = Some(navigator.id);
        if navigator.clicked() {
            asked = Some((
                Action::ToggleNavigator,
                Via {
                    opener: Some(navigator.id),
                    keyboard: not_pointer(&navigator),
                },
            ));
        }
        // In Compact the switcher takes the product name's place, so that both fit the bar.
        if self.class != LayoutClass::Compact || screens.connections.listed().is_empty() {
            ui.label(
                RichText::new(super::product_name())
                    .text_style(Type::Heading.style())
                    .color(PRODUCT.color(&palette)),
            );
        }
        // The switcher takes the room left before the right-hand group, and no more.
        let room =
            (inner.right() - ui.cursor().left() - self.top_right - ui.spacing().item_spacing.x)
                .max(0.0);
        let chosen = ui
            .allocate_ui(egui::Vec2::new(room, ui.available_height()), |ui| {
                super::switcher::show(ui, screens)
            })
            .inner;
        if let Some(chosen) = chosen {
            asked = Some((Action::OpenConnection(chosen), Via::default()));
        }
        // The right-hand group, at the end of the bar, drawn after the rest so that the focus
        // moves from left to right.
        let space_left = inner.right() - ui.cursor().left() - self.top_right;
        if space_left > 0.0 {
            ui.add_space(space_left);
        }
        let before = ui.cursor().left();
        let inspector = IconButton::new(Icon::PanelRight, inspector_action(sides.inspector.open))
            .selected(sides.inspector.open)
            .show(ui);
        self.toggles.inspector = Some(inspector.id);
        if inspector.clicked() {
            asked = Some((
                Action::ToggleInspector,
                Via {
                    opener: Some(inspector.id),
                    keyboard: not_pointer(&inspector),
                },
            ));
        }
        let width = ui.min_rect().right() - before;
        if (width - self.top_right).abs() > shape::HALF {
            self.top_right = width;
            ui.ctx().request_repaint();
        }
        // Performed at once: a toggle changes what this frame draws below the bar.
        if let Some((action, via)) = asked {
            self.perform(ui.ctx(), action, screens, via);
        }
    }

    fn rail(&mut self, ui: &mut Ui, rect: Rect, screens: &mut Screens) {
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
        let mut go: Option<Action> = None;
        // The active connection between Home and Settings, by its tag's icon, its name, tag and
        // lock (UX-361).
        let active = screens.active_view().map(|view| {
            (
                Destination::Overview,
                Action::OpenConnection(view.id.clone()),
                super::connections::environment(view).icon(),
                tr!(
                    "Overview of {connection}",
                    connection = super::connections::short_name(view)
                ),
            )
        });
        for (destination, action, icon, name) in [Some((
            Destination::Start,
            Action::GoHome,
            Icon::House,
            tr!("Home"),
        ))]
        .into_iter()
        .chain([active])
        .chain([Some((
            Destination::Settings,
            Action::GoSettings,
            Icon::Settings,
            tr!("Settings"),
        ))])
        .flatten()
        {
            let button = IconButton::new(icon, name)
                .selected(self.destination == destination)
                .show(ui);
            if self.focus_rail && self.destination == destination {
                self.focus_rail = false;
                button.request_focus();
            }
            if button.clicked() {
                go = Some(action);
            }
        }
        if let Some(action) = go {
            self.perform(ui.ctx(), action, screens, Via::default());
        }
    }
}

const fn overlays(class: LayoutClass) -> bool {
    matches!(class, LayoutClass::Compact | LayoutClass::Medium)
}

/// The layer of the page or drawer that shows `which`.
fn overlay_layer(which: Which) -> LayerId {
    LayerId::new(
        Order::Foreground,
        region_id(region_of(which)).with(ident!("overlay")),
    )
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

/// The workspace: the panes of the open tabs while it shows them, or else every open tab in one
/// bar above Home or Settings, scrolling on its own. What the tabs ask for is added to `queued`.
fn workspace(
    ui: &mut Ui,
    rect: Rect,
    destination: Destination,
    screens: &mut Screens,
    queued: &mut Vec<(Action, Via)>,
    class: LayoutClass,
) {
    let mut child = region_ui(ui, Region::Workspace, rect, Layout::top_down(Align::Min));
    let ui = &mut child;
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    if destination == Destination::Overview && !screens.workspace.model.is_empty() {
        super::workspace::bar::panes(ui, rect, screens, queued, class);
        return;
    }
    super::workspace::bar::strip(ui, screens, queued);
    ScrollArea::vertical()
        .id_salt(ident!("workspace-scroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            column(ui, |ui| {
                // The store's state, above the content of every destination (LOC-016).
                if screens.notices(ui, destination == Destination::Settings) {
                    screens.data_asked = true;
                }
                // On the web, Home says where production credentials are safer (SEC-074);
                // first run, in Home's place, says it above the ways to begin.
                if destination == Destination::Start
                    && !super::first_run::due(screens)
                    && super::capability::safer_choice_notice(ui, screens.platform)
                {
                    ui.add_space(space::S);
                }
                match destination {
                    Destination::Start => screens.start(ui),
                    Destination::Overview => super::overview::none_open(ui),
                    Destination::Settings => screens.settings(ui),
                }
            });
        });
}

/// A centered column at most [`shell::COLUMN`] wide, with a margin on either side.
pub(crate) fn column(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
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
/// `Some(false)` for a page, which get a button that closes them, first in their focus order;
/// with `focus_first` that button takes the focus. Returns whether it was pressed.
fn side_region(
    ui: &mut Ui,
    rect: Rect,
    which: Which,
    screens: &mut Screens,
    overlay: Option<bool>,
    focus_first: bool,
) -> bool {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let region = region_of(which);
    let mut child = region_ui(ui, region, rect, Layout::top_down(Align::Min));
    let ui = &mut child;
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    let mut close = None;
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
            close = Some(Button::quiet(tr!("Back")).icon(Icon::ChevronLeft).show(ui));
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
                close = Some(IconButton::new(Icon::X, name).show(ui));
            });
        }
    });
    if focus_first && let Some(button) = &close {
        button.request_focus();
    }
    ui.add_space(space::S);
    ScrollArea::vertical()
        .id_salt(ident!("side-scroll"))
        .auto_shrink([false, false])
        .show(ui, |ui| match which {
            Which::Navigator => screens.navigator(ui),
            Which::Inspector => screens.inspector(ui),
        });
    close.is_some_and(|button| button.clicked())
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
    // While verbose logging is on, the status bar says so first (SEC-041).
    if screens.engine.engine().logger().is_verbose() {
        let warning = crate::components::chip::Status::Warning;
        let _ = crate::components::chip::chip(
            ui,
            &super::diagnostics::verbose_indicator(),
            Some(warning.icon()),
            crate::components::chip::Tone::Status(warning),
        );
    }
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
