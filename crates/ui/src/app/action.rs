//! Every action the interface can trigger, as one enumeration (ARC-034).
//!
//! A screen, a menu, a shortcut or the command palette (UX-025) that makes something happen
//! names it here; the shell performs it in one place ([`super::shell`]). A test of the crate holds
//! the headless-parity table: every variant mapped to the engine command that performs it, or to
//! "interface-only" with the reason (ARC-030, ARC-035). That table is an exhaustive `match`, so a
//! variant added here without a row in it does not compile.
//!
//! The shell's own actions, the workspace tabs, the palette, the settings, Home's **Add
//! project**, the overview's test and settings and emulator discovery go through it. A step
//! inside one dialog or one flow (typing, choosing a file, a choice that only moves the flow on,
//! the dialog's own Cancel or Save) stays with the dialog: it acts on nothing outside it.

use egui::{Key, KeyboardShortcut, Modifiers};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use firecraft_engine::commands::data::DataFamily;

use super::settings::{Section, Setting};
use super::shell::shortcuts;
use crate::appearance::shortcuts as zoom;

/// One action of the interface, with what it acts on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    /// Shows Home, the list of projects (UX-360).
    GoHome,
    /// Shows Settings (UX-164).
    GoSettings,
    /// Shows About, in Settings.
    ShowAbout,
    /// Shows Settings, scrolled to one setting.
    ShowSetting(Setting),
    /// Opens or closes the navigator.
    ToggleNavigator,
    /// Opens or closes the inspector.
    ToggleInspector,
    /// Opens the command palette (UX-025).
    OpenPalette,
    /// Opens **Add connection** (CON-001).
    AddConnection,
    /// Opens a saved connection in a tab of its own, or shows its tab (UX-361, UX-004).
    OpenConnection(String),
    /// Shows the open tab of a connection.
    ShowTab(String),
    /// Closes the tab of a connection.
    CloseTab(String),
    /// Makes the interface one step larger (UX-068).
    ZoomIn,
    /// Makes the interface one step smaller.
    ZoomOut,
    /// Gives the interface its default scale.
    ZoomReset,
    /// Asks to reset every setting, or those of one section, to its default (LOC-051). The
    /// reset itself waits for the confirmation this opens.
    ResetSettings(Option<Section>),
    /// Turns verbose logging on or off for this session (SEC-041).
    ToggleVerboseLogging,
    /// Shows the diagnostics bundle, to copy (ARC-082).
    ShowDiagnostics,
    /// Minimizes the window: the desktop app on macOS (UX-007).
    MinimizeWindow,
    /// Closes the window: the desktop app on macOS (UX-007).
    CloseWindow,
    /// Tests a saved connection again (UX-361, CON-002).
    TestConnection(String),
    /// Stops the test of a connection that runs.
    CancelTest(String),
    /// Opens the settings of a saved connection (CON-060).
    ConnectionSettings(String),
    /// Looks for running emulators (CON-030), adding nothing.
    FindEmulators,
    /// Stops looking for emulators.
    StopFindingEmulators,
    /// Asks to clear one family of saved data (LOC-002); clearing waits for the confirmation
    /// this opens.
    ClearData(DataFamily),
    /// Asks to erase all data (LOC-050); erasing waits for the confirmation this opens.
    EraseAllData,
    /// Exports the settings to a file the user chooses (LOC-045).
    ExportSettings,
    /// Imports settings from a file the user chooses, after its review (LOC-045).
    ImportSettings,
}

/// The palette's shortcut: `Mod+K` on every platform (spec 006, section 10).
pub const PALETTE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::K);

impl Action {
    /// One of each variant, with sample values where a variant carries one: what the parity
    /// table is checked over. A new variant is added here too.
    #[must_use]
    pub fn examples() -> Vec<Self> {
        // Any connection ID: the parity of an action does not depend on what it acts on.
        let sample = String::new;
        vec![
            Self::GoHome,
            Self::GoSettings,
            Self::ShowAbout,
            Self::ShowSetting(Setting::Theme),
            Self::ToggleNavigator,
            Self::ToggleInspector,
            Self::OpenPalette,
            Self::AddConnection,
            Self::OpenConnection(sample()),
            Self::ShowTab(sample()),
            Self::CloseTab(sample()),
            Self::ZoomIn,
            Self::ZoomOut,
            Self::ZoomReset,
            Self::ResetSettings(None),
            Self::ToggleVerboseLogging,
            Self::ShowDiagnostics,
            Self::MinimizeWindow,
            Self::CloseWindow,
            Self::TestConnection(sample()),
            Self::CancelTest(sample()),
            Self::ConnectionSettings(sample()),
            Self::FindEmulators,
            Self::StopFindingEmulators,
            Self::ClearData(DataFamily::Settings),
            Self::EraseAllData,
            Self::ExportSettings,
            Self::ImportSettings,
        ]
    }

    /// What the action is called in the palette and in menus, for the actions that act on
    /// nothing chosen elsewhere. Actions on a connection or a setting are named by what they act
    /// on where they are listed.
    #[must_use]
    pub fn title(&self) -> String {
        match self {
            Self::GoHome => tr!("Go to Home"),
            Self::GoSettings => tr!("Open Settings"),
            Self::ShowAbout => tr!("About FireCraft"),
            Self::ShowSetting(setting) => setting.label(),
            Self::ToggleNavigator => tr!("Show or hide the navigator"),
            Self::ToggleInspector => tr!("Show or hide the inspector"),
            Self::OpenPalette => tr!("Command palette"),
            Self::AddConnection => tr!("Add connection"),
            Self::OpenConnection(_) => tr!("Open connection"),
            Self::ShowTab(_) => tr!("Show tab"),
            Self::CloseTab(_) => tr!("Close tab"),
            Self::ZoomIn => tr!("Larger interface"),
            Self::ZoomOut => tr!("Smaller interface"),
            Self::ZoomReset => tr!("Default interface scale"),
            Self::ResetSettings(None) => tr!("Reset all settings"),
            Self::ResetSettings(Some(section)) => {
                tr!("Reset {section} settings", section = section.title())
            }
            Self::ToggleVerboseLogging => tr!("Verbose logging for this session"),
            Self::ShowDiagnostics => tr!("Copy diagnostics"),
            Self::MinimizeWindow => tr!("Minimize window"),
            Self::CloseWindow => tr!("Close window"),
            Self::TestConnection(_) => tr!("Test again"),
            Self::CancelTest(_) => tr!("Cancel the test"),
            Self::ConnectionSettings(_) => tr!("Connection settings"),
            Self::FindEmulators => tr!("Find emulators"),
            Self::StopFindingEmulators => tr!("Stop looking"),
            Self::ClearData(family) => super::data::clear_action(*family),
            Self::EraseAllData => tr!("Erase all data"),
            Self::ExportSettings => tr!("Export settings"),
            Self::ImportSettings => tr!("Import settings"),
        }
    }

    /// The action's keyboard shortcut on `platform`, where it has one (spec 006, section 10).
    #[must_use]
    pub const fn shortcut(&self, platform: PlatformKind, mac: bool) -> Option<KeyboardShortcut> {
        match self {
            Self::GoSettings => Some(shortcuts::SETTINGS),
            Self::ToggleNavigator => Some(shortcuts::TOGGLE_NAVIGATOR),
            Self::ToggleInspector => Some(shortcuts::TOGGLE_INSPECTOR),
            Self::OpenPalette => Some(PALETTE),
            Self::ZoomIn => Some(zoom::ZOOM_IN),
            Self::ZoomOut => Some(zoom::ZOOM_OUT),
            Self::ZoomReset => Some(zoom::ZOOM_RESET),
            // Only the desktop app on macOS gives these keys to the window (UX-007).
            Self::MinimizeWindow if mac && matches!(platform, PlatformKind::Desktop) => {
                Some(shortcuts::MINIMIZE_WINDOW)
            }
            Self::CloseWindow if mac && matches!(platform, PlatformKind::Desktop) => {
                Some(shortcuts::CLOSE_WINDOW)
            }
            _ => None,
        }
    }

    /// Whether the action exists on `platform`: the window keys belong to the desktop app on
    /// macOS only.
    #[must_use]
    pub const fn applies(&self, platform: PlatformKind, mac: bool) -> bool {
        match self {
            Self::MinimizeWindow | Self::CloseWindow => {
                mac && matches!(platform, PlatformKind::Desktop)
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_examples_hold_each_variant_once() {
        firecraft_testkit::covers!("ARC-034");
        let examples = Action::examples();
        let kinds: std::collections::HashSet<_> =
            examples.iter().map(core::mem::discriminant).collect();
        assert_eq!(kinds.len(), examples.len(), "a variant is listed twice");
    }

    #[test]
    fn every_action_has_a_title() {
        firecraft_testkit::covers!("ARC-034");
        for action in Action::examples() {
            assert!(!action.title().trim().is_empty(), "{action:?}");
        }
    }
}
