//! The way by keyboard of every action that the interface can be asked for (PRD-010), one row for
//! each variant. Each table is one `match` without a catch-all, so that an action without a row
//! does not compile.
//!
//! Whoever adds an action adds its row here: `In` the scene of `by_keyboard/mod.rs` where a user
//! would do it, and there one step that does it with keys.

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

/// How an action is done with the keyboard alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// By a step of the scene with this name.
    In(&'static str),
    /// It carries another enumeration, which has the table of this name.
    Carries(&'static str),
    /// It has no way of its own: the actions that do the same, each of which has one, and why.
    Instead(&'static [&'static str], &'static str),
    /// No step does it yet.
    Later,
}

use Way::{Carries, In, Instead, Later};

const CLOSES: Way = Instead(
    &["Action::CloseOtherTabs", "Action::CloseTabsToTheRight"],
    "is what these two become once the tabs that they are about are counted, before anything is \
     asked; nothing else asks for it",
);
const DRAGGED: Way = Instead(
    &[
        "Action::MoveTabLeft",
        "Action::MoveTabRight",
        "Action::MoveTabToNextPane",
    ],
    "is the drag of a tab",
);

/// A table: its name, and each row by its variant.
pub type Table = (&'static str, &'static [(&'static str, Way)]);

macro_rules! ways {
    ($($name:ident: $of:ident { $($row:pat_param => $way:expr,)+ })+) => {
        const TABLES: &[Table] = &[$((stringify!($name), &[$((stringify!($row), $way),)+]),)+];
        $(
            const fn $name(it: &$of) -> &'static str {
                match it { $($row => stringify!($row),)+ }
            }
        )+
    };
}

// A new action: its row here, `In` a scene, and one step in that scene that does it with keys.
ways! {
    of_actions: Action {
        Action::GoHome => In("home"),
        Action::OpenSettings(_) => Later,
        Action::ShowSetting(_) => Later,
        Action::ResetSettings(_) => Later,
        Action::ClearData(_) => Later,
        Action::EraseAllData => Later,
        Action::ExportSettings => Later,
        Action::ImportSettings => Later,
        Action::DismissRevoke => Later,
        Action::ToggleVerboseLogging => Later,
        Action::GoOnWithoutSavedData => Later,
        Action::AskPassphrase(_) => Carries("of_passphrases"),
        Action::LeaveFirstStart => Later,
        Action::AddFound(_) => Later,
        Action::ToggleNavigator => Later,
        Action::ToggleInspector => Later,
        Action::OpenLink(_) => Later,
        Action::OpenConnection(_) => In("home"),
        Action::ShowTab(_) => In("tabs"),
        Action::CloseTab(_) => In("tabs"),
        Action::CloseOtherTabs(_) => In("tabs"),
        Action::CloseTabsToTheRight(_) => In("tabs"),
        Action::CloseTabs(_) => CLOSES,
        Action::NewTab => In("tabs"),
        Action::NewTabAt(_) => In("tabs"),
        Action::DuplicateTab(_) => In("tabs"),
        Action::RenameTab(_) => In("tabs"),
        Action::UseAutomaticTitle(_) => In("tabs"),
        Action::ChangeConnection(_) => In("tabs"),
        Action::AskPageSize(_) => In("tabs"),
        Action::SetConnection(..) => In("tabs"),
        Action::SetDatabase(..) => In("tabs"),
        Action::MoveTabLeft(_) => In("tabs"),
        Action::MoveTabRight(_) => In("tabs"),
        Action::MoveTab(..) => DRAGGED,
        Action::MoveTabToNextPane(_) => In("tabs"),
        Action::Split(..) => In("tabs"),
        Action::NextPane => In("tabs"),
        Action::PreviousPane => In("tabs"),
        Action::ShowPane(_) => In("tabs"),
        Action::PinTab(_) => In("tabs"),
        Action::UnpinTab(_) => In("tabs"),
        Action::NextTab => In("tabs"),
        Action::PreviousTab => In("tabs"),
        Action::GoToTab(_) => In("tabs"),
        Action::GoToLastTab => In("tabs"),
        Action::ReopenTab(_) => In("tabs"),
        Action::ZoomIn => Later,
        Action::ZoomOut => Later,
        Action::ZoomReset => Later,
        Action::GroupSwitcher(_) => In("home"),
        Action::HideMeter => Later,
        Action::TryStoreAgain => Later,
        Action::TakeStoreOver => Later,
        Action::ReadTabsAgain => Later,
        Action::TestConnection(_) => In("home"),
        Action::CancelTest(_) => Later,
        Action::StopFindingEmulators => Later,
        Action::CancelProjectList(_) => Later,
        Action::ConnectionSettings(_) => In("home"),
        Action::FindEmulators => Later,
        Action::DuplicateConnection(_) => In("home"),
        Action::RemoveConnection(_) => In("home"),
        Action::Move(..) => In("home"),
        Action::MoveToGroup(_) => In("home"),
        Action::RenameGroup(_) => In("home"),
        Action::RemoveGroup(_) => In("home"),
        Action::RemoveCredential(_) => In("home"),
        Action::SignOut(_) => Later,
        Action::SaveKey(_) => Later,
        Action::OnDatabase(_) => Carries("of_marks"),
        Action::RefreshProjects(_) => Later,
        Action::ListProjects(_) => Later,
        Action::ConfirmAccount(_) => Later,
        Action::KeepWaiting(_) => Later,
        Action::SwitchAccount(_) => Later,
        Action::AddFromAccount(..) => Later,
        Action::AddProjectWith(_) => Later,
        Action::AddConnection => Later,
        Action::AddWith(_) => Later,
        Action::GiveCredential(_) => Later,
        Action::AddFoundEmulator(_) => Later,
        Action::SignInAgain(_) => Later,
        Action::SupplyClient(_) => Later,
        Action::GrantAccess(..) => Later,
        Action::Firestore(_) => Carries("of_readings"),
        Action::OpenActivity => Later,
        Action::Activity(_) => Carries("of_activity"),
        Action::OpenUsage => Later,
        Action::Usage(_) => Carries("of_usage"),
    }

    of_passphrases: Deed {
        Deed::Set => Later,
        Deed::Change => Later,
        Deed::Remove => Later,
    }

    of_marks: MarkDeed {
        MarkDeed::Mark => Later,
        MarkDeed::Unmark => Later,
        MarkDeed::Remove => Later,
    }

    of_activity: ActivityDeed {
        ActivityDeed::Filter(_) => Later,
        ActivityDeed::More => Later,
        ActivityDeed::ReadAgain => Later,
        ActivityDeed::Show(_) => Later,
        ActivityDeed::Leave => Later,
        ActivityDeed::Undo(_) => Later,
        ActivityDeed::LookUp(_) => Later,
        ActivityDeed::AskExport => Later,
    }

    of_usage: UsageDeed {
        UsageDeed::Period(_) => Later,
        UsageDeed::Connection(_) => Later,
        UsageDeed::Day(_) => Later,
        UsageDeed::By(_) => Later,
        UsageDeed::OpenDay(_) => Later,
        UsageDeed::ReadAgain => Later,
        UsageDeed::Explain(_) => Later,
    }

    of_readings: Reading {
        Reading::Browse(_) => Later,
        Reading::ToggleService(_) => Later,
        Reading::ListDatabases(_) => Later,
        Reading::Open(_) => Later,
        Reading::OpenInNewTab(_) => Later,
        Reading::Back(_) => Later,
        Reading::Forward(_) => Later,
        Reading::Load(_) => Later,
        Reading::Refresh(_) => Later,
        Reading::Again(_) => Later,
        Reading::OpenTyped(_) => Later,
        Reading::SaveTyped(_) => Later,
        Reading::Toggle(_) => Later,
        Reading::List(..) => Later,
        Reading::More(..) => Later,
        Reading::ListAgain(..) => Later,
        Reading::StopListing(_) => Later,
        Reading::Stop(_) => Later,
        Reading::StopCalculating(_) => Later,
        Reading::StopCounting(_) => Later,
        Reading::StopPeek => Later,
        Reading::ReadQueryAgain(_) => Later,
        Reading::Clear(_) => Later,
        Reading::MoreInTab(_) => Later,
        Reading::ShowMissing(..) => Later,
        Reading::Tree(..) => Carries("of_tree"),
        Reading::PreviousInTab(_) => Later,
        Reading::Run(_) => Later,
        Reading::RunFilter(_) => Later,
        Reading::SortOnServer(..) => Later,
        Reading::RunThere(_) => Later,
        Reading::OpenGroup(_) => Later,
        Reading::Arrange(..) => Later,
        Reading::Views(_) => Carries("of_views"),
        Reading::Calculate(_) => Later,
        Reading::CalculateAgain(_) => Later,
        Reading::CountShown(_) => Later,
        Reading::Count(_) => Later,
        Reading::HideTotals(_) => Later,
        Reading::ShowRuns(..) => Later,
        Reading::ChooseTargets(_) => Later,
        Reading::RunOnTargets(_) => Later,
        Reading::ReadTarget(..) => Later,
        Reading::MoreOf(..) => Later,
        Reading::StartAfter(..) => Later,
        Reading::StartAfterNamed(_) => Later,
        Reading::Settle(_) => Later,
        Reading::SaveFile(_) => Later,
        Reading::OpenFile => Later,
        Reading::DocumentFile(_) => Later,
        Reading::Import(_) => Later,
        Reading::Library(_) => Carries("of_library"),
        Reading::Delete(_) => Later,
        Reading::Save { .. } => Later,
        Reading::StopSaving => Later,
        Reading::Answer(..) => Later,
        Reading::ResetMeter(_) => Later,
        Reading::Write(_) => Carries("of_writes"),
        Reading::Peek { .. } => Later,
        Reading::ReadPeek => Later,
        Reading::PeekSaved(_) => Later,
        Reading::ClosePeek => Later,
        Reading::OpenPeeked => Later,
    }

    of_tree: TreeDeed {
        TreeDeed::Load(_) => Later,
        TreeDeed::ExpandAll(..) => Later,
        TreeDeed::GoOn(_) => Later,
        TreeDeed::Stop => Later,
    }

    of_views: ViewDeed {
        ViewDeed::Apply(..) => Later,
        ViewDeed::Leave(_) => Later,
        ViewDeed::Save { .. } => Later,
        ViewDeed::Rename { .. } => Later,
        ViewDeed::Default { .. } => Later,
        ViewDeed::AskDelete(..) => Later,
        ViewDeed::Delete(_) => Later,
        ViewDeed::ReadAgain => Later,
    }

    of_library: LibraryDeed {
        LibraryDeed::ReadAgain => Later,
        LibraryDeed::OpenRun { .. } => Later,
        LibraryDeed::OpenSaved { .. } => Later,
        LibraryDeed::RunOnScope(_) => Later,
        LibraryDeed::Name(_) => Carries("of_names"),
        LibraryDeed::SaveNow(_) => Later,
        LibraryDeed::SaveChanges(_) => Later,
        LibraryDeed::Delete(_) => Carries("of_deletions"),
        LibraryDeed::SaveToFile(_) => Later,
        LibraryDeed::OpenFromFile => Later,
        LibraryDeed::Fold(_) => Later,
    }

    of_deletions: Doomed {
        Doomed::Run(_) => Later,
        Doomed::History(_) => Later,
        Doomed::Saved(_) => Later,
        Doomed::Folder(_) => Later,
    }

    of_names: Naming {
        Naming::Written(_) => Later,
        Naming::Run(_) => Later,
        Naming::Rename(_) => Later,
        Naming::Copy(_) => Later,
        Naming::Folder(_) => Later,
    }

    of_writes: WriteDeed {
        WriteDeed::Discard(_) => Later,
        WriteDeed::Edit(..) => Later,
        WriteDeed::Review(_) => Later,
        WriteDeed::Resolve(_) => Later,
        WriteDeed::Check(_) => Later,
        WriteDeed::Create(..) => Later,
        WriteDeed::CreateNew(..) => Later,
        WriteDeed::Duplicate(..) => Later,
        WriteDeed::Delete(..) => Later,
        WriteDeed::ChangeMany(..) => Later,
        WriteDeed::Paste(..) => Later,
        WriteDeed::Undo(_) => Later,
        WriteDeed::UndoLast(_) => Later,
        WriteDeed::LookUp(_) => Later,
        WriteDeed::Answer(..) => Later,
    }
}

/// The variant of a row or of an action, without what it holds.
fn variant(row: &'static str) -> &'static str {
    let end = row.find(|c: char| !c.is_alphanumeric() && c != ':');
    row.get(..end.unwrap_or(row.len())).unwrap_or(row)
}

/// Every row: the variant, and its way.
pub fn rows() -> impl Iterator<Item = (&'static str, Way)> {
    let rows = TABLES.iter().flat_map(|(_, rows)| rows.iter());
    rows.map(|(row, way)| (variant(row), *way))
}

pub fn tables() -> impl Iterator<Item = &'static str> {
    TABLES.iter().map(|(name, _)| *name)
}

/// The variant of `action`, and those of what it carries.
pub fn variants(action: &Action) -> Vec<&'static str> {
    let mut all = vec![of_actions(action)];
    match action {
        Action::AskPassphrase(deed) => all.push(of_passphrases(deed)),
        Action::OnDatabase(on) => all.push(of_marks(&on.deed)),
        Action::Activity(deed) => all.push(of_activity(deed)),
        Action::Usage(deed) => all.push(of_usage(deed)),
        Action::Firestore(reading) => {
            all.push(of_readings(reading));
            match reading {
                Reading::Tree(_, deed) => all.push(of_tree(deed)),
                Reading::Views(deed) => all.push(of_views(deed)),
                Reading::Write(deed) => all.push(of_writes(deed)),
                Reading::Library(deed) => {
                    all.push(of_library(deed));
                    match deed {
                        LibraryDeed::Delete(doomed) => all.push(of_deletions(doomed)),
                        LibraryDeed::Name(naming) => all.push(of_names(naming)),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    all.into_iter().map(variant).collect()
}
