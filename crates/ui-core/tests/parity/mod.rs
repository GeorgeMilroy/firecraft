//! The rows of the headless-parity table (ARC-034), and what is to be compared with them.

#![allow(
    dead_code,
    clippy::panic,
    reason = "a part of several tests, each of which uses some of it"
)]

use std::collections::BTreeSet;

use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::activity::ActivityDeed;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::collection::TreeDeed;
use firecraft_ui_core::app::front::firestore::library::{Doomed, LibraryDeed, Naming};
use firecraft_ui_core::app::front::firestore::views::ViewDeed;
use firecraft_ui_core::app::front::firestore::writing::WriteDeed;
use firecraft_ui_core::app::front::marking::MarkDeed;
use firecraft_ui_core::app::front::usage::UsageDeed;
use firecraft_ui_core::app::front::vault::Deed;

/// What performs an action.
#[derive(Clone, Copy, Debug)]
pub enum Parity {
    /// These engine commands, which the CLI runs too (ARC-035): the one, or one after the other, or
    /// the one that what the action is about calls for.
    Commands(&'static [&'static str]),
    /// Nothing outside the interface: the reason it needs no command.
    InterfaceOnly(&'static str),
    /// It carries another enumeration, which has the table of this name.
    In(&'static str),
}

use Parity::{Commands, In, InterfaceOnly};

/// One table: its name, and its rows with the patterns as they are written.
pub struct Table {
    pub name: &'static str,
    pub rows: &'static [(&'static str, Parity)],
}

/// A table for each enumeration. The rows become the arms of one `match`, which is what makes the
/// compiler ask for a row for each variant.
macro_rules! tables {
    ($($name:ident: $of:ident { $($($row:pat_param)|+ => $parity:expr,)+ })+) => {
        /// Every table, by the name that [`Parity::In`] gives it.
        pub const TABLES: &[Table] = &[$(Table {
            name: stringify!($name),
            rows: &[$((stringify!($($row)|+), $parity),)+],
        },)+];
        $(
            pub const fn $name(it: &$of) -> Parity {
                match it { $($($row)|+ => $parity,)+ }
            }
        )+
    };
}

const CANCELS: &str =
    "cancels a command that the interface started; the CLI stops one by ending it";
const DIALOG: &str = "opens a dialog; what is confirmed there has a row of its own";
const FILE: &str = "reads or writes a file that the user chose, and nothing else";
const SHOWS: &str = "changes only what is shown";
const TABS: &str = "arranges the tabs and panes, and sends nothing";

/// What a query that is run in a tab goes through: its documents, and its totals.
const QUERY: &[&str] = &["firestore.documents.query", "firestore.documents.aggregate"];
/// What reads a place in a tab: a collection, a document, or the collections below either, which
/// are counted where the user turned that on.
const PLACE: &[&str] = &[
    "firestore.documents.query",
    "firestore.documents.list",
    "firestore.documents.get",
    "firestore.collections.list",
    "firestore.queries.run_many",
    "firestore.documents.aggregate",
];
/// The same where the place may be a result of several targets that was opened again: its query is
/// read from the history then.
const PLACE_AGAIN: &[&str] = &[
    "firestore.documents.query",
    "firestore.documents.list",
    "firestore.documents.get",
    "firestore.collections.list",
    "firestore.queries.run_many",
    "firestore.documents.aggregate",
    "firestore.history.get",
];
/// What lists below a place of the navigator.
const LISTING: &[&str] = &[
    "firestore.collections.list",
    "firestore.documents.list",
    "firestore.documents.aggregate",
];

tables! {
    of_actions: Action {
        Action::GoHome => InterfaceOnly(SHOWS),
        // What Settings and About show is read anew.
        Action::OpenSettings(_) | Action::ShowSetting(_) => {
            Commands(&["vault.status", "app.info", "settings.get"])
        },
        Action::ResetSettings(_) => Commands(&["settings.reset"]),
        Action::ClearData(_) => Commands(&["data.clear"]),
        Action::EraseAllData => Commands(&["data.erase_all"]),
        Action::ExportSettings => Commands(&["settings.export"]),
        Action::ImportSettings => Commands(&["settings.import"]),
        Action::DismissRevoke => InterfaceOnly(SHOWS),
        Action::ToggleVerboseLogging => InterfaceOnly(
            "lasts for the session and saves nothing: the engine's logger is switched in memory",
        ),
        Action::GoOnWithoutSavedData => InterfaceOnly(
            "leaves the saved data closed for this session, and changes nothing in it",
        ),
        Action::AskPassphrase(_) => In("of_passphrases"),
        // What was shown once is a setting.
        Action::LeaveFirstStart => Commands(&["settings.set"]),
        Action::AddFound(_) => Commands(&[
            "connections.add_gcloud",
            "connections.add_service_account",
            "settings.set",
        ]),
        // Which regions are shown is kept for the next start.
        Action::ToggleNavigator | Action::ToggleInspector => Commands(&["settings.set"]),
        Action::NextArea | Action::PreviousArea => InterfaceOnly("moves the keyboard focus"),
        Action::OpenLink(_) => InterfaceOnly(
            "asks, and then hands an address of the user's data to the system's browser (SEC-032)",
        ),
        // Emulators are asked whether they run (CON-034); a project is asked nothing (UX-361).
        Action::OpenConnection(_) => Commands(&["connections.test"]),
        Action::ShowTab(_)
        | Action::CloseTab(_)
        | Action::CloseOtherTabs(_)
        | Action::CloseTabsToTheRight(_)
        | Action::CloseTabs(_)
        | Action::NewTab
        | Action::NewTabAt(_)
        | Action::DuplicateTab(_)
        | Action::RenameTab(_)
        | Action::UseAutomaticTitle(_)
        | Action::ChangeConnection(_)
        | Action::AskPageSize(_)
        | Action::SetConnection(..)
        | Action::SetDatabase(..)
        | Action::MoveTabLeft(_)
        | Action::MoveTabRight(_)
        | Action::MoveTab(..)
        | Action::MoveTabToNextPane(_)
        | Action::Split(..)
        | Action::NextPane
        | Action::PreviousPane
        | Action::ShowPane(_)
        | Action::PinTab(_)
        | Action::UnpinTab(_)
        | Action::NextTab
        | Action::PreviousTab
        | Action::GoToTab(_)
        | Action::GoToLastTab
        | Action::ReopenTab(_) => InterfaceOnly(TABS),
        Action::ZoomIn | Action::ZoomOut | Action::ZoomReset => Commands(&["settings.set"]),
        Action::GroupSwitcher(_) | Action::HideMeter => Commands(&["settings.set"]),
        Action::TryStoreAgain => Commands(&["store.open"]),
        Action::TakeStoreOver => InterfaceOnly(
            "asks the other tab of the browser to let go of the saved data, which the program that \
             hosts the interface then opens (ARC-030)",
        ),
        Action::ReadTabsAgain => Commands(&["workspace_session.get"]),
        Action::TestConnection(_) => Commands(&["connections.test"]),
        Action::CancelTest(_)
        | Action::StopFindingEmulators
        | Action::CancelProjectList(_) => InterfaceOnly(CANCELS),
        Action::ConnectionSettings(_) => Commands(&["connections.update"]),
        Action::FindEmulators => Commands(&["connections.discover_emulators"]),
        Action::DuplicateConnection(_) => Commands(&["connections.duplicate"]),
        Action::RemoveConnection(_) => Commands(&["connections.remove"]),
        Action::Move(..)
        | Action::MoveToGroup(_)
        | Action::RenameGroup(_)
        | Action::RemoveGroup(_) => Commands(&["connections.arrange"]),
        Action::RemoveCredential(_) | Action::SignOut(_) => Commands(&[
            "connections.credential_users",
            "connections.remove_credential",
        ]),
        Action::SaveKey(_) => Commands(&["connections.save_credential"]),
        Action::OnDatabase(_) => In("of_marks"),
        Action::RefreshProjects(_) | Action::ListProjects(_) => Commands(&["projects.list"]),
        Action::ConfirmAccount(_) => Commands(&["connections.confirm_principal"]),
        Action::KeepWaiting(_) => InterfaceOnly("puts a question aside for this session"),
        Action::SwitchAccount(_) => Commands(&["connections.switch_principal"]),
        Action::AddFromAccount(..) | Action::AddProjectWith(_) => {
            Commands(&["connections.add_project"])
        },
        Action::AddConnection | Action::AddWith(_) => Commands(&[
            "connections.add_service_account",
            "connections.add_access_token",
            "connections.add_google",
            "connections.add_gcloud",
            "connections.add_emulator",
            // The steps on the way there, and that the first start is over.
            "connections.check_emulator_addresses",
            "connections.discover_emulators",
            "settings.set",
        ]),
        // Another account can sign in there first, and the location of the Google Cloud CLI is
        // looked at before it is confirmed again (LOC-041).
        Action::GiveCredential(_) => Commands(&[
            "connections.add_gcloud",
            "connections.credential_users",
            "connections.check_credential",
            "connections.set_credential",
            "connections.google_client.set",
            "connections.add_google",
            // The location of the Google Cloud CLI is confirmed there (CON-125).
            "connections.add_gcloud",
        ]),
        Action::AddFoundEmulator(_) => Commands(&[
            "connections.check_emulator_addresses",
            "connections.add_emulator",
        ]),
        Action::SignInAgain(_) => Commands(&["connections.add_google"]),
        Action::SupplyClient(_) => Commands(&["connections.google_client.set"]),
        Action::GrantAccess(..) => Commands(&["connections.grant_scopes"]),
        Action::Firestore(_) => In("of_readings"),
        Action::OpenActivity => Commands(&["activity.list"]),
        Action::Activity(_) => In("of_activity"),
        Action::OpenUsage => Commands(&["usage.history.get"]),
        Action::Usage(_) => In("of_usage"),
    }

    of_passphrases: Deed {
        Deed::Set => Commands(&["vault.passphrase.set"]),
        Deed::Change => Commands(&["vault.passphrase.change"]),
        Deed::Remove => Commands(&["vault.passphrase.remove"]),
    }

    of_marks: MarkDeed {
        MarkDeed::Mark | MarkDeed::Unmark => Commands(&["connections.read_only_marks.set"]),
        MarkDeed::Remove => Commands(&["connections.resources.remove"]),
    }

    of_activity: ActivityDeed {
        ActivityDeed::Filter(_) | ActivityDeed::More | ActivityDeed::ReadAgain => {
            Commands(&["activity.list"])
        },
        ActivityDeed::Show(_) => Commands(&["activity.get"]),
        ActivityDeed::Leave => InterfaceOnly(SHOWS),
        ActivityDeed::Undo(_) => Commands(&["activity.undo"]),
        ActivityDeed::LookUp(_) => Commands(&["activity.look_up"]),
        ActivityDeed::AskExport => Commands(&["activity.export"]),
    }

    of_usage: UsageDeed {
        UsageDeed::Period(_)
        | UsageDeed::Connection(_)
        | UsageDeed::Day(_)
        | UsageDeed::By(_)
        | UsageDeed::OpenDay(_)
        | UsageDeed::ReadAgain => Commands(&["usage.history.get"]),
        UsageDeed::Explain(_) => InterfaceOnly(SHOWS),
    }

    of_readings: Reading {
        Reading::Browse(_) | Reading::ToggleService(_) | Reading::ListDatabases(_) => {
            Commands(&["firestore.databases.list"])
        },
        Reading::Open(_)
        | Reading::OpenInNewTab(_)
        | Reading::Back(_)
        | Reading::Forward(_) => Commands(PLACE),
        Reading::Load(_) | Reading::Refresh(_) | Reading::Again(_) => Commands(PLACE_AGAIN),
        // The ID that was typed is saved once the database answered.
        Reading::OpenTyped(_) => Commands(&[
            "firestore.collections.list",
            "connections.resources.add",
        ]),
        Reading::SaveTyped(_) => Commands(&["connections.resources.add"]),
        Reading::Toggle(_) | Reading::List(..) | Reading::More(..) | Reading::ListAgain(..) => {
            Commands(LISTING)
        },
        Reading::StopListing(_)
        | Reading::Stop(_)
        | Reading::StopCalculating(_)
        | Reading::StopCounting(_)
        | Reading::StopPeek => InterfaceOnly(CANCELS),
        Reading::ReadQueryAgain(_) => Commands(&["firestore.history.get"]),
        Reading::Clear(_) => InterfaceOnly("lets go of what was read, and saves nothing"),
        Reading::MoreInTab(_) | Reading::ShowMissing(..) => Commands(&[
            "firestore.documents.query",
            "firestore.documents.list",
        ]),
        Reading::Tree(..) => In("of_tree"),
        // The first panel goes on with the documents of the tab.
        Reading::Panel(..) => Commands(&[
            "firestore.collections.list",
            "firestore.documents.list",
            "firestore.documents.query",
        ]),
        Reading::PreviousInTab(_) => InterfaceOnly(SHOWS),
        Reading::Run(_)
        | Reading::RunFilter(_)
        | Reading::SortOnServer(..)
        | Reading::RunThere(_)
        | Reading::OpenGroup(_) => Commands(QUERY),
        Reading::Arrange(..) => Commands(&["data_views.layouts.save"]),
        Reading::Views(_) => In("of_views"),
        Reading::Calculate(_)
        | Reading::CalculateAgain(_)
        | Reading::CountShown(_)
        | Reading::Count(_) => Commands(&["firestore.documents.aggregate"]),
        Reading::HideTotals(_) => InterfaceOnly(SHOWS),
        Reading::ShowRuns(..) => Commands(&["firestore.history.list"]),
        Reading::ChooseTargets(_) => InterfaceOnly(DIALOG),
        Reading::RunOnTargets(_) | Reading::ReadTarget(..) => {
            Commands(&["firestore.queries.run_many"])
        },
        // A target that has to begin anew is read as at first.
        Reading::MoreOf(..) => Commands(&[
            "firestore.documents.query",
            "firestore.queries.run_many",
        ]),
        Reading::StartAfter(..) | Reading::StartAfterNamed(_) => {
            InterfaceOnly("writes a query in a tab, which nothing runs yet (FS-207)")
        },
        // The values may be those of a query that is to be counted, or run on several targets.
        Reading::Settle(_) => Commands(&[
            "firestore.documents.query",
            "firestore.documents.aggregate",
            "firestore.queries.run_many",
        ]),
        Reading::SaveFile(_) | Reading::OpenFile | Reading::DocumentFile(_) => {
            InterfaceOnly(FILE)
        },
        Reading::Import(_) => Commands(&["firestore.query_files.import"]),
        Reading::Library(_) => In("of_library"),
        Reading::Delete(_) => In("of_deletions"),
        Reading::Save { .. } => In("of_names"),
        Reading::StopSaving => InterfaceOnly("closes a dialog, and saves nothing"),
        Reading::Answer(..) => Commands(PLACE),
        Reading::ResetMeter(_) => Commands(&["usage.session.reset"]),
        Reading::Write(_) => In("of_writes"),
        Reading::Peek { .. } | Reading::ReadPeek => Commands(&["firestore.documents.get"]),
        Reading::PeekSaved(_) => Commands(&["firestore.queries.get"]),
        Reading::ClosePeek => InterfaceOnly(SHOWS),
        Reading::OpenPeeked => Commands(&[
            "firestore.documents.get",
            "firestore.collections.list",
            "firestore.queries.get",
        ]),
    }

    of_tree: TreeDeed {
        TreeDeed::Load(..) | TreeDeed::ExpandAll(..) | TreeDeed::GoOn(true) => {
            Commands(&["firestore.collections.list", "firestore.documents.list"])
        },
        TreeDeed::GoOn(false) | TreeDeed::Stop => InterfaceOnly(CANCELS),
    }

    of_views: ViewDeed {
        ViewDeed::Apply(..) => InterfaceOnly("arranges what was read, as a view that was read says"),
        ViewDeed::Leave(_) => Commands(&["data_views.layouts.get"]),
        ViewDeed::Save { .. } | ViewDeed::Rename { .. } | ViewDeed::Default { .. } => {
            Commands(&["data_views.save"])
        },
        ViewDeed::AskDelete(..) | ViewDeed::Delete(_) => Commands(&["data_views.delete"]),
        ViewDeed::ReadAgain => Commands(&["data_views.list"]),
    }

    of_library: LibraryDeed {
        LibraryDeed::ReadAgain => Commands(&["firestore.history.list", "firestore.queries.list"]),
        // What is opened is run too where that was asked with it.
        LibraryDeed::OpenRun { .. } => Commands(&[
            "firestore.history.get",
            "firestore.documents.query",
            "firestore.documents.aggregate",
            "firestore.queries.run_many",
        ]),
        LibraryDeed::OpenSaved { .. } | LibraryDeed::RunOnScope(_) => Commands(&[
            "firestore.queries.get",
            "firestore.documents.query",
            "firestore.documents.aggregate",
            "firestore.queries.run_many",
        ]),
        LibraryDeed::Name(_) => InterfaceOnly(DIALOG),
        LibraryDeed::SaveNow(_) | LibraryDeed::SaveChanges(_) => {
            Commands(&["firestore.queries.save"])
        },
        LibraryDeed::Delete(_) => In("of_deletions"),
        LibraryDeed::SaveToFile(_) => Commands(&["firestore.query_files.export"]),
        LibraryDeed::OpenFromFile => Commands(&["firestore.query_files.import"]),
        LibraryDeed::Fold(_) => InterfaceOnly(SHOWS),
    }

    of_deletions: Doomed {
        Doomed::Run(_) => Commands(&["firestore.history.delete"]),
        Doomed::History(_) => Commands(&["firestore.history.clear"]),
        Doomed::Saved(_) => Commands(&["firestore.queries.delete"]),
        Doomed::Folder(_) => Commands(&["firestore.query_folders.delete"]),
    }

    of_names: Naming {
        Naming::Written(_) | Naming::Run(_) | Naming::Rename(_) => {
            Commands(&["firestore.queries.save"])
        },
        Naming::Copy(_) => Commands(&["firestore.queries.duplicate"]),
        Naming::Folder(_) => Commands(&["firestore.query_folders.move"]),
    }

    of_writes: WriteDeed {
        WriteDeed::Discard(_) => InterfaceOnly("lets go of what is typed, which was in memory alone"),
        // What is typed is held in memory (UX-365). The whole document is read first where the
        // table has a part of it.
        WriteDeed::Edit(..) => Commands(&["firestore.documents.get"]),
        WriteDeed::Review(_) | WriteDeed::Resolve(_) => Commands(&["firestore.documents.update"]),
        WriteDeed::Check(_) => Commands(&["firestore.documents.get", "activity.look_up"]),
        WriteDeed::Create(..) | WriteDeed::CreateNew(..) => {
            Commands(&["utilities.ids.generate", "firestore.documents.create"])
        },
        WriteDeed::Duplicate(..) => {
            Commands(&["utilities.ids.generate", "firestore.documents.duplicate"])
        },
        WriteDeed::Delete(..) => Commands(&[
            "firestore.documents.delete",
            "firestore.documents.delete_selected",
        ]),
        WriteDeed::ChangeMany(..) | WriteDeed::Paste(..) => {
            Commands(&["firestore.documents.update_many"])
        },
        // What was undone is read again.
        WriteDeed::Undo(_) | WriteDeed::UndoLast(_) => {
            Commands(&["activity.undo", "firestore.documents.get"])
        },
        WriteDeed::LookUp(_) => Commands(&["activity.look_up"]),
        // Of every question that the other rows bring up.
        WriteDeed::Answer(..) => Commands(&[
            "utilities.ids.generate",
            "firestore.documents.create",
            "firestore.documents.update",
            "firestore.documents.duplicate",
            "firestore.documents.delete",
            "firestore.documents.delete_selected",
            "firestore.documents.update_many",
            "firestore.documents.get",
            "activity.undo",
            "activity.look_up",
        ]),
    }
}

pub fn table(name: &str) -> &'static Table {
    let found = TABLES.iter().find(|table| table.name == name);
    found.unwrap_or_else(|| panic!("there is no table {name}"))
}

/// The commands that the row of `action` names. Where the action does not say which of a table it
/// is about, those of the whole table.
pub fn commands_of(action: &Action) -> Vec<&'static str> {
    let row = of_actions(action);
    let row = match (row, action) {
        (In(_), Action::AskPassphrase(deed)) => of_passphrases(deed),
        (In(_), Action::OnDatabase(on)) => of_marks(&on.deed),
        (In(_), Action::Activity(deed)) => of_activity(deed),
        (In(_), Action::Usage(deed)) => of_usage(deed),
        (In(_), Action::Firestore(reading)) => match (of_readings(reading), reading) {
            (In(_), Reading::Tree(_, deed)) => of_tree(deed),
            (In(_), Reading::Views(deed)) => of_views(deed),
            (In(_), Reading::Library(deed)) => of_library(deed),
            (In(_), Reading::Write(deed)) => of_writes(deed),
            (row, _) => row,
        },
        _ => row,
    };
    match row {
        Commands(ids) => ids.to_vec(),
        InterfaceOnly(_) => Vec::new(),
        In(name) => (table(name).rows.iter())
            .flat_map(|(_, parity)| match parity {
                Commands(ids) => *ids,
                InterfaceOnly(_) | In(_) => &[],
            })
            .copied()
            .collect(),
    }
}

/// What is sent before an action where the user chooses to save what is typed first (UX-365).
const SAVES_FIRST: &[&str] = &["firestore.documents.update", "firestore.documents.create"];

/// Whether `action` lets go of what a tab shows, so that the question about edits that are not
/// saved comes before it.
const fn leaves_what_is_typed(action: &Action) -> bool {
    matches!(
        action,
        Action::CloseTab(_)
            | Action::CloseTabs(_)
            | Action::CloseOtherTabs(_)
            | Action::CloseTabsToTheRight(_)
            | Action::SetConnection(..)
            | Action::SetDatabase(..)
            | Action::RemoveConnection(_)
            | Action::EraseAllData
            | Action::Firestore(
                Reading::Open(_)
                    | Reading::OpenTyped(_)
                    | Reading::Back(_)
                    | Reading::Forward(_)
                    | Reading::Load(_)
                    | Reading::Refresh(_)
                    | Reading::Again(_)
                    | Reading::Clear(_)
                    | Reading::ShowMissing(..)
                    | Reading::Run(_)
                    | Reading::RunFilter(_)
                    | Reading::SortOnServer(..)
            )
    )
}

/// Those of the commands `sent` that no row of `actions` names, and that the interface does not
/// send by itself either.
pub fn unnamed<'a>(actions: &[Action], sent: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let named: BTreeSet<&str> = actions.iter().flat_map(commands_of).collect();
    let saves_first = actions.iter().any(leaves_what_is_typed);
    let named: BTreeSet<&str> = (named.into_iter())
        .chain(SAVES_FIRST.iter().copied().filter(|_| saves_first))
        .collect();
    let by_itself: BTreeSet<&str> = BY_ITSELF.iter().map(|(id, _)| *id).collect();
    let follows = |id: &str| actions.iter().any(|action| may_follow(id, action));
    sent.into_iter()
        .filter(|id| !named.contains(id) && !(by_itself.contains(id) && follows(id)))
        .collect()
}

/// Whether `reading` may bring a tab of another connection in front, at once or with the answer to
/// it.
const fn leads_to_a_tab(reading: &Reading) -> bool {
    matches!(
        reading,
        Reading::Open(_)
            | Reading::OpenInNewTab(_)
            | Reading::OpenTyped(_)
            | Reading::OpenGroup(_)
            | Reading::OpenPeeked
            | Reading::Back(_)
            | Reading::Forward(_)
            | Reading::RunOnTargets(true)
            | Reading::StartAfter(..)
            | Reading::StartAfterNamed(_)
            // The query that is opened, or run, is of a connection that is not in front.
            | Reading::Settle(true)
            | Reading::OpenFile
            | Reading::Import(true)
            | Reading::Library(
                LibraryDeed::OpenRun { .. }
                    | LibraryDeed::OpenSaved { .. }
                    | LibraryDeed::OpenFromFile
            )
    )
}

/// Whether the interface may send `id` by itself after `action`. What only reads what is saved may
/// follow any; a command that starts a program or asks a server follows only what it is there for.
fn may_follow(id: &str, action: &Action) -> bool {
    match id {
        // Another connection comes in front with a tab, or with one that was added.
        "connections.test" => {
            matches!(of_actions(action), InterfaceOnly(TABS))
                || matches!(
                    action,
                    Action::RemoveConnection(_)
                        | Action::AddConnection
                        | Action::AddWith(_)
                        | Action::AddFoundEmulator(_)
                )
                || matches!(action, Action::Firestore(reading) if leads_to_a_tab(reading))
        }
        // The saved data opened and holds nothing, or a connection is added.
        "connections.detect_gcloud" => matches!(
            action,
            Action::AddConnection
                | Action::AddWith(_)
                | Action::AddFound(_)
                | Action::TryStoreAgain
                | Action::TakeStoreOver
        ),
        _ => true,
    }
}

/// What the interface sends without being asked for it. Most of it reads what is saved on this
/// device, whatever the user does meanwhile, and does no more. Three do more:
///
/// - `connections.test` and `connections.detect_gcloud` are let through only after the actions that
///   [`may_follow`] names. One that is sent wrongly after one of these is not noticed.
/// - `workspace_session.save` comes a moment after any change of the tabs, so also after whatever
///   the user does next. One that is sent wrongly is not noticed here.
pub const BY_ITSELF: &[(&str, &str)] = &[
    (
        "activity.get",
        "the entry that is shown, once the log changed",
    ),
    ("activity.list", "the log, once it changed"),
    (
        "connections.google_account.list",
        "the accounts, once they changed",
    ),
    ("connections.list", "the connections, once they changed"),
    (
        "connections.test",
        "whether the emulators of the connection that comes in front run (CON-034)",
    ),
    (
        "connections.detect_gcloud",
        "looks once at the first start for a sign-in on this device",
    ),
    ("data.summary", "how much is saved, while Settings shows it"),
    (
        "data_views.layouts.get",
        "the columns of a collection, before it is shown",
    ),
    (
        "data_views.list",
        "the views of a collection, once they changed",
    ),
    (
        "firestore.history.get",
        "the queries of the tabs of the last time, once at the start",
    ),
    (
        "firestore.history.list",
        "the runs, while they are shown and changed",
    ),
    (
        "firestore.queries.list",
        "the saved queries, once they changed",
    ),
    ("known_names.list", "names to offer where one is typed"),
    ("settings.get", "the settings, once they changed"),
    ("usage.session.get", "the meter in the status bar"),
    (
        "vault.status",
        "whether the saved keys are open, once that changed",
    ),
    (
        "workspace_session.get",
        "the tabs of the last time, once at the start",
    ),
    (
        "workspace_session.save",
        "saves the open tabs, a moment after a change (UX-024)",
    ),
];

const CLEARED: &str = "the CLI's; the interface clears the family in Settings by data.clear";
const FILES: &str = "the CLI's; the interface reads and writes a file by firestore.query_files.*";

/// The commands that no action asks for, and what runs them instead.
pub const NO_ACTION: &[(&str, &str)] = &[
    ("activity.clear", CLEARED),
    ("firestore.queries.export", FILES),
    ("firestore.queries.import", FILES),
    (
        "firestore.queries.run",
        "the CLI's; the interface opens a saved query and runs what is shown",
    ),
    ("usage.history.clear", CLEARED),
    (
        "connections.answer_gcloud",
        "a step in the dialog that adds a connection",
    ),
    (
        "connections.answer_sign_in",
        "a step in the dialog of a sign-in",
    ),
    (
        "connections.confirm_gcloud_location",
        "a step in the dialog that adds a connection",
    ),
    (
        "connections.detect_gcloud",
        "looks once at the first start for a sign-in on this device",
    ),
    (
        "connections.google_account.list",
        "read to be shown on Home",
    ),
    (
        "connections.google_client.check",
        "checks what is typed in a dialog",
    ),
    (
        "connections.google_client.list",
        "read to be shown in a dialog",
    ),
    ("connections.google_client.remove", "the CLI's"),
    ("connections.list", "read to be shown on Home"),
    ("data.summary", "read to be shown in Settings"),
    (
        "known_names.list",
        "read to be offered where a name is typed",
    ),
    ("usage.session.get", "read to be shown in the status bar"),
    ("vault.unlock", "the only thing that the locked window does"),
    (
        "workspace_session.save",
        "saves the open tabs by itself (UX-024)",
    ),
];
