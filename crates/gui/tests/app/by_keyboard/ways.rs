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
}

use Way::{Carries, In, Instead};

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
        Action::OpenSettings(_) => In("settings"),
        Action::ShowSetting(_) => In("settings"),
        Action::ResetSettings(_) => In("settings"),
        Action::ClearData(_) => In("settings"),
        Action::EraseAllData => In("settings"),
        Action::ExportSettings => In("settings"),
        Action::ImportSettings => In("settings"),
        Action::DismissRevoke => In("settings"),
        Action::ToggleVerboseLogging => In("settings"),
        Action::GoOnWithoutSavedData => In("start"),
        Action::AskPassphrase(_) => Carries("of_passphrases"),
        Action::LeaveFirstStart => In("start"),
        Action::AddFound(_) => In("start"),
        Action::ToggleNavigator => In("regions"),
        Action::ToggleInspector => In("regions"),
        Action::NextArea => In("regions"),
        Action::PreviousArea => In("regions"),
        Action::OpenLink(_) => In("regions"),
        Action::OpenConnection(_) => In("home"),
        Action::ShowTab(_) => In("tabs"),
        Action::CloseTab(_) => In("panes"),
        Action::CloseOtherTabs(_) => In("panes"),
        Action::CloseTabsToTheRight(_) => In("panes"),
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
        Action::MoveTabToNextPane(_) => In("panes"),
        Action::Split(..) => In("panes"),
        Action::NextPane => In("panes"),
        Action::PreviousPane => In("panes"),
        Action::ShowPane(_) => In("panes"),
        Action::PinTab(_) => In("tabs"),
        Action::UnpinTab(_) => In("tabs"),
        Action::NextTab => In("tabs"),
        Action::PreviousTab => In("tabs"),
        Action::GoToTab(_) => In("tabs"),
        Action::GoToLastTab => In("tabs"),
        Action::ReopenTab(_) => In("panes"),
        Action::ZoomIn => In("regions"),
        Action::ZoomOut => In("regions"),
        Action::ZoomReset => In("regions"),
        Action::GroupSwitcher(_) => In("home"),
        Action::HideMeter => In("regions"),
        Action::TryStoreAgain => In("start"),
        Action::TakeStoreOver => In("start"),
        Action::ReadTabsAgain => In("rest"),
        Action::TestConnection(_) => In("home"),
        Action::CancelTest(_) => In("adding"),
        Action::StopFindingEmulators => In("adding"),
        Action::CancelProjectList(_) => In("accounts"),
        Action::ConnectionSettings(_) => In("home"),
        Action::FindEmulators => In("adding"),
        Action::DuplicateConnection(_) => In("home"),
        Action::RemoveConnection(_) => In("home"),
        Action::Move(..) => In("home"),
        Action::MoveToGroup(_) => In("home"),
        Action::RenameGroup(_) => In("home"),
        Action::RemoveGroup(_) => In("home"),
        Action::RemoveCredential(_) => In("home"),
        Action::SignOut(_) => In("accounts"),
        Action::SaveKey(_) => In("rest"),
        Action::OnDatabase(_) => Carries("of_marks"),
        Action::RefreshProjects(_) => In("accounts"),
        Action::ListProjects(_) => In("accounts"),
        Action::ConfirmAccount(_) => In("accounts"),
        Action::KeepWaiting(_) => In("accounts"),
        Action::SwitchAccount(_) => In("accounts"),
        Action::AddFromAccount(..) => In("accounts"),
        Action::AddProjectWith(_) => In("adding"),
        Action::AddConnection => In("adding"),
        Action::AddWith(_) => In("adding"),
        Action::GiveCredential(_) => In("adding"),
        Action::AddFoundEmulator(_) => In("adding"),
        Action::SignInAgain(_) => In("accounts"),
        Action::SupplyClient(_) => In("accounts"),
        Action::GrantAccess(..) => In("accounts"),
        Action::Firestore(_) => Carries("of_readings"),
        Action::OpenActivity => In("regions"),
        Action::Activity(_) => Carries("of_activity"),
        Action::OpenUsage => In("regions"),
        Action::Usage(_) => Carries("of_usage"),
    }

    of_passphrases: Deed {
        Deed::Set => In("start"),
        Deed::Change => In("start"),
        Deed::Remove => In("start"),
    }

    of_marks: MarkDeed {
        MarkDeed::Mark => In("tree"),
        MarkDeed::Unmark => In("tree"),
        MarkDeed::Remove => In("tree"),
    }

    of_activity: ActivityDeed {
        ActivityDeed::Filter(_) => In("activity"),
        ActivityDeed::More => In("activity"),
        ActivityDeed::ReadAgain => In("activity"),
        ActivityDeed::Show(_) => In("activity"),
        ActivityDeed::Leave => In("activity"),
        ActivityDeed::Undo(_) => In("activity"),
        ActivityDeed::LookUp(_) => In("activity"),
        ActivityDeed::AskExport => In("activity"),
    }

    of_usage: UsageDeed {
        UsageDeed::Period(_) => In("usage"),
        UsageDeed::Connection(_) => In("usage"),
        UsageDeed::Day(_) => In("usage"),
        UsageDeed::By(_) => In("usage"),
        UsageDeed::OpenDay(_) => In("usage"),
        UsageDeed::ReadAgain => In("usage"),
        UsageDeed::Explain(_) => In("usage"),
    }

    of_readings: Reading {
        Reading::Browse(_) => In("regions"),
        Reading::ToggleService(_) => In("regions"),
        Reading::ListDatabases(_) => In("tree"),
        Reading::Open(_) => In("tree"),
        Reading::OpenInNewTab(_) => In("tree"),
        Reading::Back(_) => In("reading"),
        Reading::Forward(_) => In("reading"),
        Reading::Load(_) => In("reading"),
        Reading::Refresh(_) => In("reading"),
        Reading::Again(_) => In("reading"),
        Reading::OpenTyped(_) => In("tree"),
        Reading::SaveTyped(_) => In("rest"),
        Reading::Toggle(_) => In("tree"),
        Reading::List(..) => In("reading"),
        Reading::More(..) => In("tree"),
        Reading::ListAgain(..) => In("tree"),
        Reading::StopListing(_) => In("tree"),
        Reading::Stop(_) => In("reading"),
        Reading::StopCalculating(_) => In("query"),
        Reading::StopCounting(_) => In("reading"),
        Reading::StopPeek => In("rest"),
        Reading::ReadQueryAgain(_) => In("rest"),
        Reading::Clear(_) => In("reading"),
        Reading::MoreInTab(_) => In("reading"),
        Reading::ShowMissing(..) => In("reading"),
        Reading::Tree(..) => Carries("of_tree"),
        Reading::Panel(..) => In("panels"),
        Reading::PreviousInTab(_) => In("reading"),
        Reading::Run(_) => In("query"),
        Reading::RunFilter(_) => In("query"),
        Reading::SortOnServer(..) => In("query"),
        Reading::RunThere(_) => In("query"),
        Reading::OpenGroup(_) => In("reading"),
        Reading::Arrange(..) => In("views"),
        Reading::Views(_) => Carries("of_views"),
        Reading::Calculate(_) => In("query"),
        Reading::CalculateAgain(_) => In("query"),
        Reading::CountShown(_) => In("reading"),
        Reading::Count(_) => In("reading"),
        Reading::HideTotals(_) => In("reading"),
        Reading::ShowRuns(..) => In("query"),
        Reading::ChooseTargets(_) => In("targets"),
        Reading::RunOnTargets(_) => In("targets"),
        Reading::ReadTarget(..) => In("targets"),
        Reading::MoreOf(..) => In("targets"),
        Reading::StartAfter(..) => In("targets"),
        Reading::StartAfterNamed(_) => In("rest"),
        Reading::Settle(_) => In("rest"),
        Reading::SaveFile(_) => In("query"),
        Reading::OpenFile => In("query"),
        Reading::DocumentFile(_) => In("writes"),
        Reading::Import(_) => In("saved"),
        Reading::Library(_) => Carries("of_library"),
        Reading::Delete(_) => In("saved"),
        Reading::Save { .. } => In("saved"),
        Reading::StopSaving => In("saved"),
        Reading::Answer(..) => In("targets"),
        Reading::ResetMeter(_) => In("regions"),
        Reading::Write(_) => Carries("of_writes"),
        Reading::Peek { .. } => In("reading"),
        Reading::ReadPeek => In("rest"),
        Reading::PeekSaved(_) => In("saved"),
        Reading::ClosePeek => In("reading"),
        Reading::OpenPeeked => In("reading"),
    }

    of_tree: TreeDeed {
        TreeDeed::Load(..) => In("below"),
        TreeDeed::ExpandAll(..) => In("below"),
        TreeDeed::GoOn(_) => In("below"),
        TreeDeed::Stop => In("below"),
    }

    of_views: ViewDeed {
        ViewDeed::Apply(..) => In("views"),
        ViewDeed::Leave(_) => In("views"),
        ViewDeed::Save { .. } => In("views"),
        ViewDeed::Rename { .. } => In("views"),
        ViewDeed::Default { .. } => In("views"),
        ViewDeed::AskDelete(..) => In("views"),
        ViewDeed::Delete(_) => In("views"),
        ViewDeed::ReadAgain => In("views"),
    }

    of_library: LibraryDeed {
        LibraryDeed::ReadAgain => In("history"),
        LibraryDeed::OpenRun { .. } => In("history"),
        LibraryDeed::OpenSaved { .. } => In("saved"),
        LibraryDeed::RunOnScope(_) => In("targets"),
        LibraryDeed::Name(_) => Carries("of_names"),
        LibraryDeed::SaveNow(_) => In("saved"),
        LibraryDeed::SaveChanges(_) => In("saved"),
        LibraryDeed::Delete(_) => Carries("of_deletions"),
        LibraryDeed::SaveToFile(_) => In("saved"),
        LibraryDeed::OpenFromFile => In("saved"),
        LibraryDeed::Fold(_) => In("history"),
    }

    of_deletions: Doomed {
        Doomed::Run(_) => In("history"),
        Doomed::History(_) => In("history"),
        Doomed::Saved(_) => In("saved"),
        Doomed::Folder(_) => In("history"),
    }

    of_names: Naming {
        Naming::Written(_) => In("saved"),
        Naming::Run(_) => In("history"),
        Naming::Rename(_) => In("saved"),
        Naming::Copy(_) => In("saved"),
        Naming::Folder(_) => In("history"),
    }

    of_writes: WriteDeed {
        WriteDeed::Discard(_) => In("writes"),
        WriteDeed::Edit(..) => In("writes"),
        WriteDeed::Review(_) => In("writes"),
        WriteDeed::Resolve(_) => In("writes"),
        WriteDeed::Check(_) => In("writes"),
        WriteDeed::Create(..) => In("changes"),
        WriteDeed::CreateNew(..) => In("changes"),
        WriteDeed::Duplicate(..) => In("changes"),
        WriteDeed::Delete(..) => In("changes"),
        WriteDeed::ChangeMany(..) => In("changes"),
        WriteDeed::Paste(..) => In("changes"),
        WriteDeed::Undo(_) => In("changes"),
        WriteDeed::UndoLast(_) => In("changes"),
        WriteDeed::LookUp(_) => In("changes"),
        WriteDeed::Answer(..) => In("writes"),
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
