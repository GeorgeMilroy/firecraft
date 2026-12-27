//! The headless-parity table of ARC-034: every action the interface can trigger, with the engine
//! commands that perform it, or marked interface-only with the reason (ARC-030, FS-160). Each
//! table is one `match` over its enumeration without a catch-all, so that an action without a row
//! does not compile.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::collections::BTreeSet;

use firecraft_engine::{About, BuildInfo, Registry, commands};
use firecraft_ports::{CapabilityReport, PlatformKind};
use firecraft_testkit::covers;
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
enum Parity {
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
struct Table {
    name: &'static str,
    rows: &'static [(&'static str, Parity)],
}

/// A table for each enumeration. The rows become the arms of one `match`, which is what makes the
/// compiler ask for a row for each variant.
macro_rules! tables {
    ($($name:ident: $of:ident { $($($row:pat_param)|+ => $parity:expr,)+ })+) => {
        /// Every table, by the name that [`Parity::In`] gives it.
        const TABLES: &[Table] = &[$(Table {
            name: stringify!($name),
            rows: &[$((stringify!($($row)|+), $parity),)+],
        },)+];
        $(
            const fn $name(it: &$of) -> Parity {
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
/// What reads a place in a tab: a collection, a document, or the collections below either.
const PLACE: &[&str] = &[
    "firestore.documents.query",
    "firestore.documents.list",
    "firestore.documents.get",
    "firestore.collections.list",
    "firestore.queries.run_many",
];
/// What lists below a place of the navigator.
const LISTING: &[&str] = &["firestore.collections.list", "firestore.documents.list"];

tables! {
    of_actions: Action {
        Action::GoHome | Action::OpenSettings(_) | Action::ShowSetting(_) => InterfaceOnly(SHOWS),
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
        ]),
        Action::ToggleNavigator | Action::ToggleInspector => {
            InterfaceOnly("shows or hides a region of the window")
        },
        Action::OpenLink(_) => InterfaceOnly(
            "asks, and then hands an address of the user's data to the system's browser (SEC-032)",
        ),
        Action::OpenConnection(_) => InterfaceOnly("opening a connection sends nothing (UX-361)"),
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
        ]),
        Action::GiveCredential(_) => Commands(&[
            "connections.check_credential",
            "connections.set_credential",
            "connections.google_client.set",
            "connections.add_google",
        ]),
        Action::AddFoundEmulator(_) => Commands(&["connections.add_emulator"]),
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
        | Reading::Load(_)
        | Reading::Refresh(_)
        | Reading::Again(_)
        | Reading::Back(_)
        | Reading::Forward(_) => Commands(PLACE),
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
        Reading::HideTotals(_) | Reading::ShowRuns(..) => InterfaceOnly(SHOWS),
        Reading::ChooseTargets(_) => InterfaceOnly(DIALOG),
        Reading::RunOnTargets(_) | Reading::ReadTarget(..) => {
            Commands(&["firestore.queries.run_many"])
        },
        Reading::MoreOf(..) => Commands(&["firestore.documents.query"]),
        Reading::StartAfter(..) | Reading::StartAfterNamed(_) => {
            InterfaceOnly("writes a query in a tab, which nothing runs yet (FS-207)")
        },
        // The values may be those of a query that is to be counted, or run on several targets.
        Reading::Settle(_) => Commands(QUERY),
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
        Reading::OpenPeeked => Commands(&["firestore.documents.get", "firestore.queries.get"]),
    }

    of_tree: TreeDeed {
        TreeDeed::Load(_) | TreeDeed::ExpandAll(..) | TreeDeed::GoOn(true) => {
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
        // It is run by the commands of `Run`, when that is asked with it.
        LibraryDeed::OpenRun { .. } => Commands(&["firestore.history.get"]),
        LibraryDeed::OpenSaved { .. } | LibraryDeed::RunOnScope(_) => {
            Commands(&["firestore.queries.get"])
        },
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
        WriteDeed::Edit(..) | WriteDeed::Discard(_) => InterfaceOnly(
            "what is typed is held in memory until it is saved, or is let go of (UX-365)",
        ),
        WriteDeed::Review(_) | WriteDeed::Resolve(_) => Commands(&["firestore.documents.update"]),
        WriteDeed::Check(_) => Commands(&["firestore.documents.get"]),
        WriteDeed::Create(..) | WriteDeed::CreateNew(..) => {
            Commands(&["utilities.ids.generate", "firestore.documents.create"])
        },
        WriteDeed::Duplicate(..) => Commands(&["firestore.documents.duplicate"]),
        WriteDeed::Delete(..) => Commands(&[
            "firestore.documents.delete",
            "firestore.documents.delete_selected",
        ]),
        WriteDeed::ChangeMany(..) | WriteDeed::Paste(..) => {
            Commands(&["firestore.documents.update_many"])
        },
        WriteDeed::Undo(_) | WriteDeed::UndoLast(_) => Commands(&["activity.undo"]),
        WriteDeed::LookUp(_) => Commands(&["activity.look_up"]),
        // Of every question that the other rows bring up.
        WriteDeed::Answer(..) => Commands(&[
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

fn registry() -> Registry {
    commands::registry(About {
        build: BuildInfo {
            version: "9.8.7",
            commit: "0123456789abcdef0123456789abcdef01234567",
            date: "2026-12-19",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    })
    .unwrap()
}

/// The commands that the rows of `table` name.
fn named_in(table: &Table) -> impl Iterator<Item = &'static str> {
    let of = |parity: &Parity| match parity {
        Commands(ids) => *ids,
        InterfaceOnly(_) | In(_) => &[],
    };
    table
        .rows
        .iter()
        .flat_map(move |(_, parity)| of(parity))
        .copied()
}

fn table(name: &str) -> &'static Table {
    let found = TABLES.iter().find(|table| table.name == name);
    found.unwrap_or_else(|| panic!("there is no table {name}"))
}

const CLEARED: &str = "the CLI's; the interface clears the family in Settings by data.clear";
const FILES: &str = "the CLI's; the interface reads and writes a file by firestore.query_files.*";

/// The commands that no action asks for, and what runs them instead.
const NO_ACTION: &[(&str, &str)] = &[
    ("activity.clear", CLEARED),
    ("app.info", "read to be shown in About"),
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
        "connections.check_emulator_addresses",
        "checks what is typed in a dialog",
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
    ("settings.get", "read when the program starts"),
    ("usage.session.get", "read to be shown in the status bar"),
    ("vault.status", "read to be shown in Settings"),
    ("vault.unlock", "the only thing that the locked window does"),
    (
        "workspace_session.save",
        "saves the open tabs by itself (UX-024)",
    ),
];

#[test]
fn every_action_is_performed_by_registered_commands_or_is_interface_only_with_a_reason() {
    covers!("ARC-034", "ARC-030");
    let registry = registry();
    for table_of in TABLES {
        assert!(!table_of.rows.is_empty());
        for (row, parity) in table_of.rows {
            match parity {
                Commands(ids) => {
                    assert!(!ids.is_empty(), "{row}");
                    for id in *ids {
                        assert!(
                            registry.spec(id).is_some(),
                            "{row} names {id}, not registered"
                        );
                    }
                }
                InterfaceOnly(reason) => assert!(reason.len() > 10, "{row}"),
                In(name) => assert_ne!(table(name).name, table_of.name, "{row}"),
            }
        }
    }
    // A table that no row leads to would be of actions that nobody can ask for.
    for table in TABLES.iter().filter(|table| table.name != "of_actions") {
        let leads = |parity: &Parity| matches!(parity, In(name) if *name == table.name);
        let mut rows = TABLES.iter().flat_map(|it| it.rows);
        assert!(rows.any(|(_, parity)| leads(parity)), "{}", table.name);
    }
}

/// A catch-all would let an action without a row compile.
#[test]
fn no_table_has_a_catch_all() {
    covers!("ARC-034");
    for table in TABLES {
        for (row, _) in table.rows {
            for pattern in row.split('|').map(str::trim) {
                let (of, variant) = pattern.split_once("::").unwrap_or((pattern, ""));
                let starts_upper = |text: &str| text.starts_with(|it: char| it.is_uppercase());
                assert!(
                    starts_upper(of) && starts_upper(variant),
                    "{}: {row}",
                    table.name
                );
            }
        }
    }
}

#[test]
fn every_command_is_an_actions_or_says_what_else_runs_it() {
    covers!("ARC-034", "ARC-030");
    let registry = registry();
    let of_actions: BTreeSet<&str> = TABLES.iter().flat_map(named_in).collect();
    for (id, why) in NO_ACTION {
        assert!(registry.spec(id).is_some(), "{id} is not registered");
        assert!(
            !of_actions.contains(id) && !why.is_empty(),
            "{id} has an action"
        );
    }
    let others: BTreeSet<&str> = NO_ACTION.iter().map(|(id, _)| *id).collect();
    let missing: Vec<&str> = registry
        .specs()
        .map(|spec| spec.id().as_str())
        .filter(|id| !of_actions.contains(id) && !others.contains(id))
        .filter(|id| !commands::TEST_ONLY.contains(id))
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

/// The table of FS-160 as the spec has it: the commands with the stage they come from.
fn specified() -> Vec<(&'static str, &'static str)> {
    let spec = include_str!("../../../docs/specs/007-firestore.md");
    let rows = spec
        .lines()
        .filter(|line| line.starts_with("| `firestore."));
    let rows = rows.flat_map(|line| {
        let cells: Vec<&str> = line.trim_matches('|').split(" | ").map(str::trim).collect();
        let from = cells.last().copied().unwrap().trim_end_matches('|').trim();
        let ids = cells.first().copied().unwrap().split(" / ");
        ids.map(move |id| (id.trim().trim_matches('`'), from))
            .collect::<Vec<_>>()
    });
    rows.collect()
}

#[test]
fn every_firestore_action_is_a_command_of_the_specification() {
    covers!("FS-160", "ARC-034");
    let registry = registry();
    let specified = specified();
    let now: BTreeSet<&str> = specified
        .iter()
        .filter(|(_, from)| *from == "M2")
        .map(|(id, _)| *id)
        .collect();
    assert!(
        now.len() > 20 && now.len() < specified.len(),
        "{specified:?}"
    );
    for id in &now {
        assert!(registry.spec(id).is_some(), "{id} is not registered");
    }
    // Nothing is registered that the table does not have.
    let registered = registry.specs().map(|spec| spec.id().as_str());
    for id in registered.filter(|id| id.starts_with("firestore.")) {
        assert!(now.contains(id), "{id} is not in the table of FS-160");
    }
    for name in [
        "of_readings",
        "of_tree",
        "of_library",
        "of_deletions",
        "of_names",
        "of_writes",
    ] {
        for id in named_in(table(name)).filter(|id| id.starts_with("firestore.")) {
            assert!(now.contains(id), "{name} names {id}");
        }
    }
}

/// The rows are what the `match` gives for the actions themselves.
#[test]
fn an_action_has_the_row_of_its_own_variant() {
    covers!("ARC-034");
    let ids = |parity: Parity| match parity {
        Commands(ids) => ids.to_vec(),
        InterfaceOnly(_) | In(_) => Vec::new(),
    };
    assert_eq!(ids(of_actions(&Action::EraseAllData)), ["data.erase_all"]);
    assert!(matches!(of_actions(&Action::OpenActivity), Commands(_)));
    assert!(matches!(
        of_activity(&ActivityDeed::Leave),
        InterfaceOnly(_)
    ));
    assert!(matches!(
        of_actions(&Action::Firestore(Reading::ClosePeek)),
        In("of_readings")
    ));
    assert!(matches!(of_readings(&Reading::ClosePeek), InterfaceOnly(_)));
    assert_eq!(ids(of_passphrases(&Deed::Set)), ["vault.passphrase.set"]);
    assert_eq!(
        ids(of_marks(&MarkDeed::Remove)),
        ["connections.resources.remove"]
    );
    assert_eq!(ids(of_usage(&UsageDeed::ReadAgain)), ["usage.history.get"]);
    assert_eq!(ids(of_views(&ViewDeed::ReadAgain)), ["data_views.list"]);
    assert!(matches!(
        of_library(&LibraryDeed::Fold(String::new())),
        InterfaceOnly(_)
    ));
    assert_eq!(
        ids(of_deletions(&Doomed::Run(1))),
        ["firestore.history.delete"]
    );
    let copy = Naming::Copy(String::new());
    assert_eq!(ids(of_names(&copy)), ["firestore.queries.duplicate"]);
    assert_eq!(
        ids(of_writes(&WriteDeed::Check(1))),
        ["firestore.documents.get"]
    );
}
