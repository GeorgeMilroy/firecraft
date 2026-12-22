//! Every action the interface can trigger, as one enumeration (ARC-034).
//!
//! A screen, a menu, a shortcut or the command palette (UX-025) that makes something happen
//! names it here; the shell performs it in one place ([`super::shell`]). A test of the crate holds
//! the headless-parity table: every variant mapped to the engine command that performs it, or to
//! "interface-only" with the reason (ARC-030, ARC-035). That table is an exhaustive `match`, so a
//! variant added here without a row in it does not compile.
//!
//! The shell's own actions, the workspace tabs, the palette, the settings, Home's **Add
//! project** and each item of a connection's menu, the overview's test, settings, refresh,
//! credential and account actions, the Google accounts' actions and emulator discovery go
//! through it: an action goes through it when it starts or cancels an engine command on a
//! connection, an account or the device, or opens a dialog of its own. A handler stays local
//! when it acts only inside the dialog or flow that draws it: a step inside one dialog or one
//! flow (typing, choosing a file, a choice that only moves the flow on, the dialog's own Cancel,
//! Save or confirmation) acts on nothing outside it.

use egui::KeyboardShortcut;
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::connections::google::ServiceName;

use super::settings::{Section, Setting};
use super::shell::shortcuts;
use super::workspace::model::{PaneId, Place, TabId, Visit};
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
    /// Opens a saved connection's overview in a tab of its own, or focuses that tab when the
    /// focused pane has it (UX-361, UX-305).
    OpenConnection(String),
    /// Focuses a tab and shows the workspace (UX-021).
    ShowTab(TabId),
    /// Closes a tab; an unsaved edit is asked about first (UX-021, UX-365).
    CloseTab(TabId),
    /// Closes every unpinned tab of a tab's pane but that one (UX-021).
    CloseOtherTabs(TabId),
    /// Closes every unpinned tab after a tab in its pane (UX-021).
    CloseTabsToTheRight(TabId),
    /// Moves a tab one place to the left (UX-021).
    MoveTabLeft(TabId),
    /// Moves a tab one place to the right (UX-021).
    MoveTabRight(TabId),
    /// Moves a tab to a place in a pane, as dragging it does (UX-021, UX-022).
    MoveTabTo(TabId, PaneId, usize),
    /// Moves a tab to the end of the next pane (UX-310).
    MoveTabToNextPane(TabId),
    /// Pins a tab (UX-021).
    PinTab(TabId),
    /// Unpins a tab.
    UnpinTab(TabId),
    /// Opens a duplicate of a tab just after it, not loaded (UX-021).
    DuplicateTab(TabId),
    /// Asks for a tab's new title (UX-307).
    RenameTab(TabId),
    /// Gives a tab its automatic title back (UX-307).
    ResetTabTitle(TabId),
    /// Asks for the connection a tab moves to (UX-309).
    ChangeConnection(TabId),
    /// Moves a tab to another connection in place (UX-309).
    SetTabConnection(TabId, String),
    /// Splits a tab's pane to the right, the new pane showing a copy of that tab (UX-022).
    SplitRight(TabId),
    /// Splits a tab's pane below.
    SplitBelow(TabId),
    /// Focuses the next pane (UX-310).
    FocusNextPane,
    /// Focuses the previous pane.
    FocusPreviousPane,
    /// Focuses the next tab of the focused pane (section 10).
    NextTab,
    /// Focuses the previous tab of the focused pane.
    PreviousTab,
    /// Focuses the tab of this number, from 1, in the focused pane.
    GoToTab(usize),
    /// Focuses the last tab of the focused pane.
    GoToLastTab,
    /// Reopens the tab closed last (UX-308).
    ReopenClosedTab,
    /// Reopens the tab at this place of **Recently closed** (UX-308).
    ReopenClosed(usize),
    /// Goes back in a tab's history (UX-023).
    Back(TabId),
    /// Goes forward in a tab's history.
    Forward(TabId),
    /// Empties the loaded results of a tab (UX-311).
    ClearResults(TabId),
    /// Loads a tab, or loads it again (UX-024).
    LoadTab(TabId),
    /// One of the actions a tab's type adds (UX-028).
    TabTypeAction(TabId, u32),
    /// Opens a resource as UX-020 says, or always in a new tab.
    Open(Box<Visit>, bool),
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
    /// Opens **Add connection** for another project with the credential of a saved connection
    /// (CON-014).
    AddProjectWith(String),
    /// Gives a saved connection its credential again (CON-101, CON-028, CON-130, SEC-126): a new
    /// key, the next pasted token, a Google sign-in again, or the Google Cloud CLI's location
    /// confirmed again, as its kind of credential calls for.
    GiveCredential(String),
    /// Duplicates a saved connection; the copy shares its credential (CON-060).
    DuplicateConnection(String),
    /// Asks to remove a saved connection; removing waits for the confirmation this opens
    /// (CON-109).
    RemoveConnection(String),
    /// Moves a saved connection one place up in the user's order (CON-061).
    MoveUp(String),
    /// Moves a saved connection one place down (CON-061).
    MoveDown(String),
    /// Moves a saved connection out of its group (CON-061).
    MoveOutOfGroup(String),
    /// Asks for the group a saved connection goes into; moving waits for the name (CON-061).
    MoveToGroup(String),
    /// Asks to remove the credential of a saved connection; removing waits for the confirmation
    /// this opens (CON-109).
    RemoveCredential(String),
    /// Reads the project list of a connection's credential again (CON-110).
    RefreshProjects(String),
    /// Makes the account a Google Cloud CLI connection's token names its account, when none was
    /// known (CON-021).
    ConfirmAccount(String),
    /// Asks to use, for a Google Cloud CLI connection, the account its token now names in place
    /// of the one confirmed before (CON-021); the switch waits for the caution this opens.
    SwitchAccount(String),
    /// Lists the projects of a Google account, or lists them again (CON-024, CON-110).
    ListProjects(String),
    /// Stops the listing of a Google account's projects.
    CancelProjectList(String),
    /// Asks to sign a Google account out; signing out waits for the confirmation this opens
    /// (CON-106).
    SignOut(String),
    /// Asks for the settings of a new connection to a project of a Google account (CON-024): the
    /// project chosen in its listing, or typed when none is given.
    AddFromAccount(String, Option<String>),
    /// Signs a Google account in again (CON-130).
    SignInAgain(String),
    /// Supplies the OAuth client of a Google account again (CON-133).
    SupplyClient(String),
    /// Grants a Google account access to one more service (CON-105).
    GrantAccess(String, ServiceName),
}

/// The palette's shortcut: `Mod+K` on every platform (spec 006, section 10).
pub const PALETTE: KeyboardShortcut =
    crate::toolkit::shortcut(firecraft_ui_core::shortcuts::PALETTE);

impl Action {
    /// One of each variant, with sample values where a variant carries one: what the parity
    /// table is checked over. A new variant is added here too.
    #[must_use]
    pub fn examples() -> Vec<Self> {
        // Any connection ID: the parity of an action does not depend on what it acts on.
        let sample = String::new;
        let tab = TabId::from_raw(1);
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
            Self::ShowTab(tab),
            Self::CloseTab(tab),
            Self::CloseOtherTabs(tab),
            Self::CloseTabsToTheRight(tab),
            Self::MoveTabLeft(tab),
            Self::MoveTabRight(tab),
            Self::MoveTabTo(tab, PaneId::from_raw(1), 0),
            Self::MoveTabToNextPane(tab),
            Self::PinTab(tab),
            Self::UnpinTab(tab),
            Self::DuplicateTab(tab),
            Self::RenameTab(tab),
            Self::ResetTabTitle(tab),
            Self::ChangeConnection(tab),
            Self::SetTabConnection(tab, sample()),
            Self::SplitRight(tab),
            Self::SplitBelow(tab),
            Self::FocusNextPane,
            Self::FocusPreviousPane,
            Self::NextTab,
            Self::PreviousTab,
            Self::GoToTab(1),
            Self::GoToLastTab,
            Self::ReopenClosedTab,
            Self::ReopenClosed(0),
            Self::Back(tab),
            Self::Forward(tab),
            Self::ClearResults(tab),
            Self::LoadTab(tab),
            Self::TabTypeAction(tab, 0),
            Self::Open(Box::new(Visit::at(Place::overview(sample()))), false),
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
            Self::AddProjectWith(sample()),
            Self::GiveCredential(sample()),
            Self::DuplicateConnection(sample()),
            Self::RemoveConnection(sample()),
            Self::MoveUp(sample()),
            Self::MoveDown(sample()),
            Self::MoveOutOfGroup(sample()),
            Self::MoveToGroup(sample()),
            Self::RemoveCredential(sample()),
            Self::RefreshProjects(sample()),
            Self::ConfirmAccount(sample()),
            Self::SwitchAccount(sample()),
            Self::ListProjects(sample()),
            Self::CancelProjectList(sample()),
            Self::SignOut(sample()),
            Self::AddFromAccount(sample(), None),
            Self::SignInAgain(sample()),
            Self::SupplyClient(sample()),
            Self::GrantAccess(sample(), ServiceName::Firestore),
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
            Self::CloseOtherTabs(_) => tr!("Close other tabs"),
            Self::CloseTabsToTheRight(_) => tr!("Close tabs to the right"),
            Self::MoveTabLeft(_) => tr!("Move tab left"),
            Self::MoveTabRight(_) => tr!("Move tab right"),
            Self::MoveTabTo(..) => tr!("Move tab"),
            Self::MoveTabToNextPane(_) => tr!("Move tab to the next pane"),
            Self::PinTab(_) => tr!("Pin tab"),
            Self::UnpinTab(_) => tr!("Unpin tab"),
            Self::DuplicateTab(_) => tr!("Duplicate tab"),
            Self::RenameTab(_) => tr!("Rename tab…"),
            Self::ResetTabTitle(_) => tr!("Use the automatic title"),
            Self::ChangeConnection(_) => tr!("Change connection…"),
            Self::SetTabConnection(..) => tr!("Change connection"),
            Self::SplitRight(_) => tr!("Split right"),
            Self::SplitBelow(_) => tr!("Split below"),
            Self::FocusNextPane => tr!("Focus next pane"),
            Self::FocusPreviousPane => tr!("Focus previous pane"),
            Self::NextTab => tr!("Next tab"),
            Self::PreviousTab => tr!("Previous tab"),
            Self::GoToTab(number) => tr!("Go to tab {number}", number = number),
            Self::GoToLastTab => tr!("Go to last tab"),
            Self::ReopenClosedTab => tr!("Reopen closed tab"),
            Self::ReopenClosed(_) => tr!("Reopen tab"),
            Self::Back(_) => tr!("Back"),
            Self::Forward(_) => tr!("Forward"),
            Self::ClearResults(_) => tr!("Clear results"),
            Self::LoadTab(_) => tr!("Load"),
            Self::TabTypeAction(..) => tr!("Tab action"),
            Self::Open(..) => tr!("Open"),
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
            Self::AddProjectWith(_) => tr!("Add another project"),
            Self::GiveCredential(_) => tr!("Replace credential"),
            Self::DuplicateConnection(_) => tr!("Duplicate"),
            Self::RemoveConnection(_) => tr!("Remove"),
            Self::MoveUp(_) => tr!("Move up"),
            Self::MoveDown(_) => tr!("Move down"),
            Self::MoveOutOfGroup(_) => tr!("Remove from group"),
            Self::MoveToGroup(_) => tr!("Move to group…"),
            Self::RemoveCredential(_) => tr!("Remove credential"),
            Self::RefreshProjects(_) => tr!("Refresh the project list"),
            Self::ConfirmAccount(_) | Self::SwitchAccount(_) => tr!("Use this account"),
            Self::ListProjects(_) => tr!("Show projects"),
            Self::CancelProjectList(_) => tr!("Cancel the listing"),
            Self::SignOut(_) => tr!("Sign out"),
            Self::AddFromAccount(..) => tr!("Add the project"),
            Self::SignInAgain(_) => tr!("Sign in again"),
            Self::SupplyClient(_) => tr!("Supply the client"),
            Self::GrantAccess(..) => tr!("Grant access"),
        }
    }

    /// The action's keyboard shortcut on `platform`, where it has one (spec 006, section 10).
    #[must_use]
    pub fn shortcut(&self, platform: PlatformKind, mac: bool) -> Option<KeyboardShortcut> {
        let web = matches!(platform, PlatformKind::Web);
        match self {
            Self::GoSettings => Some(shortcuts::SETTINGS),
            Self::ToggleNavigator => Some(shortcuts::TOGGLE_NAVIGATOR),
            Self::ToggleInspector => Some(shortcuts::TOGGLE_INSPECTOR),
            Self::OpenPalette => Some(PALETTE),
            Self::CloseTab(_) => Some(if web {
                shortcuts::CLOSE_TAB_WEB
            } else {
                shortcuts::CLOSE_TAB
            }),
            Self::NextTab => Some(if web {
                shortcuts::NEXT_TAB_WEB
            } else {
                shortcuts::NEXT_TAB
            }),
            Self::PreviousTab => Some(if web {
                shortcuts::PREVIOUS_TAB_WEB
            } else {
                shortcuts::PREVIOUS_TAB
            }),
            Self::GoToTab(number) => shortcuts::numbered_tab(*number, web),
            Self::GoToLastTab => Some(shortcuts::last_tab(web)),
            Self::ReopenClosedTab if !web => Some(shortcuts::REOPEN_CLOSED_TAB),
            // The browser keeps these keys for its own history: the toolbar and the palette
            // offer them (section 10).
            Self::Back(_) if !web => Some(if mac {
                shortcuts::BACK_MAC
            } else {
                shortcuts::BACK
            }),
            Self::Forward(_) if !web => Some(if mac {
                shortcuts::FORWARD_MAC
            } else {
                shortcuts::FORWARD
            }),
            Self::FocusNextPane => Some(shortcuts::FOCUS_NEXT_PANE),
            Self::FocusPreviousPane => Some(shortcuts::FOCUS_PREVIOUS_PANE),
            Self::MoveTabToNextPane(_) => Some(shortcuts::MOVE_TAB_TO_NEXT_PANE),
            Self::SplitRight(_) => Some(shortcuts::SPLIT),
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
