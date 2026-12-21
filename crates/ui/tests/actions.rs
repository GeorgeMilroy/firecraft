//! The headless-parity table of ARC-034: every action the interface can trigger, mapped to the
//! engine command that performs it, or marked interface-only with the reason (ARC-030). The
//! table is an exhaustive `match` with no catch-all, so an action added to the enumeration
//! without a row here does not compile.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_engine::{About, BuildInfo, commands};
use firecraft_ports::{CapabilityReport, PlatformKind};
use firecraft_testkit::covers;
use firecraft_ui::app::action::Action;

/// What performs an action.
#[derive(Debug)]
enum Parity {
    /// The engine command of this ID, which the CLI runs too (ARC-035).
    Command(&'static str),
    /// Nothing outside the interface: the reason it needs no command.
    InterfaceOnly(&'static str),
}

use Parity::{Command, InterfaceOnly};

/// The table. No arm may be `_`: a new action must be given its row.
fn parity(action: &Action) -> Parity {
    match action {
        Action::GoHome | Action::GoSettings | Action::ShowAbout | Action::ShowSetting(_) => {
            InterfaceOnly("changes only what the workspace shows")
        }
        Action::ToggleNavigator | Action::ToggleInspector => {
            InterfaceOnly("shows or hides a region of the window")
        }
        Action::OpenPalette => InterfaceOnly("opens a list of the other actions"),
        Action::AddConnection => InterfaceOnly(
            "opens a dialog; each way of adding a connection there is its own command",
        ),
        Action::OpenConnection(_) | Action::ShowTab(_) => {
            InterfaceOnly("opening a connection sends no request (UX-361)")
        }
        Action::CloseTab(_) => InterfaceOnly("closes a view; nothing saved changes"),
        Action::CloseOtherTabs(_)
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
        | Action::Open(..) => InterfaceOnly(
            "arranges the workspace's tabs and panes in memory (UX-359); nothing is stored and \
             no request is sent",
        ),
        Action::LoadTab(_) | Action::TabTypeAction(..) => InterfaceOnly(
            "hands over to the tab's type, whose content runs its own commands, each with its \
             own row where that type is built",
        ),
        Action::ZoomIn | Action::ZoomOut | Action::ZoomReset => Command("settings.set"),
        Action::ResetSettings(_) => Command("settings.reset"),
        Action::ToggleVerboseLogging => InterfaceOnly(
            "lasts for the session and saves nothing: the engine's logger is switched in memory",
        ),
        Action::ShowDiagnostics => {
            InterfaceOnly("shows text made from what the interface already holds, to copy")
        }
        Action::MinimizeWindow | Action::CloseWindow => InterfaceOnly("acts on the window"),
        Action::TestConnection(_) => Command("connections.test"),
        Action::CancelTest(_) | Action::StopFindingEmulators | Action::CancelProjectList(_) => {
            InterfaceOnly("cancels a command the interface started; the CLI stops one by ending it")
        }
        Action::ConnectionSettings(_) => {
            InterfaceOnly("opens a dialog; saving there is the command connections.update")
        }
        Action::FindEmulators => Command("connections.discover_emulators"),
        Action::ClearData(_) => Command("data.clear"),
        Action::EraseAllData => Command("data.erase_all"),
        Action::ExportSettings => Command("settings.export"),
        Action::ImportSettings => Command("settings.import"),
        Action::AddProjectWith(_) => Command("connections.add_project"),
        Action::GiveCredential(_) => Command("connections.set_credential"),
        Action::DuplicateConnection(_) => Command("connections.duplicate"),
        Action::RemoveConnection(_) => Command("connections.remove"),
        Action::MoveUp(_)
        | Action::MoveDown(_)
        | Action::MoveOutOfGroup(_)
        | Action::MoveToGroup(_) => Command("connections.arrange"),
        Action::RemoveCredential(_) | Action::SignOut(_) => {
            Command("connections.remove_credential")
        }
        Action::RefreshProjects(_) | Action::ListProjects(_) => Command("projects.list"),
        Action::ConfirmAccount(_) => Command("connections.confirm_principal"),
        Action::SwitchAccount(_) => Command("connections.switch_principal"),
        Action::AddFromAccount(..) => Command("connections.add_project"),
        Action::SignInAgain(_) => Command("connections.add_google"),
        Action::GrantAccess(..) => Command("connections.grant_scopes"),
        Action::SupplyClient(_) => Command("connections.google_client.set"),
    }
}

#[test]
fn every_action_is_performed_by_a_registered_command_or_is_interface_only_with_a_reason() {
    covers!("ARC-034", "ARC-030");
    let registry = commands::registry(About {
        build: BuildInfo {
            version: "9.8.7",
            commit: "0123456789abcdef0123456789abcdef01234567",
            date: "2026-12-19",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    })
    .unwrap();
    let examples = Action::examples();
    assert!(!examples.is_empty());
    for action in examples {
        match parity(&action) {
            Command(id) => assert!(
                registry.spec(id).is_some(),
                "{action:?} names {id}, which the engine does not register"
            ),
            InterfaceOnly(reason) => assert!(!reason.is_empty(), "{action:?}"),
        }
    }
}
