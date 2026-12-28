//! What is asked through a connection that is not there now, since the saved data or this part of it
//! cannot be read (LOC-015). Nothing is sent for it and nothing of what is shown goes: the reason is
//! said in the place of doing nothing.

use firecraft_i18n::tr;

use super::collection::TreeDeed;
use super::library::LibraryDeed;
use super::{Asker, Firestore, Reading};
use crate::app::connections::Connections;
use crate::app::workspace::model::{TabId, Workspace};

/// That nothing was done, since `why`.
pub(in crate::app::front) fn nothing_done(why: &str) -> String {
    tr!("Nothing was done. {why}", why = why)
}

impl Firestore {
    /// Why `reading` is not asked for: the connection that it goes through is not there. None when
    /// it is, or when nothing goes through one.
    pub(super) fn why_away(
        &self,
        reading: &Reading,
        workspace: &Workspace,
        connections: &Connections,
    ) -> Option<String> {
        let id = match reading {
            Reading::Browse(id) | Reading::ListDatabases(id) => id,
            // What is unfolded folds, whatever becomes of its connection.
            Reading::ToggleService(id) if !self.services.contains(id) => id,
            Reading::Toggle(spot)
                if !self.open.contains(spot) && !self.listed.contains_key(spot) =>
            {
                &spot.connection
            }
            Reading::Open(spot)
            | Reading::OpenInNewTab(spot)
            | Reading::OpenTyped(spot)
            | Reading::OpenGroup(spot)
            | Reading::StartAfterNamed(spot)
            | Reading::List(spot, _)
            | Reading::More(spot, _)
            | Reading::ListAgain(spot, _)
            | Reading::Count(spot)
            | Reading::SaveTyped(spot)
            | Reading::Answer(Asker::Listing(spot), true) => &spot.connection,
            Reading::Peek { spot, line, .. } => {
                let tab = workspace.focused_tab().map(|tab| tab.id());
                // What the tab has loaded is shown without asking.
                if tab.is_some_and(|tab| self.known_in(tab, *line, spot).is_some()) {
                    return None;
                }
                &spot.connection
            }
            Reading::ReadPeek | Reading::OpenPeeked => {
                &self.peek.as_ref()?.shown_document()?.spot().connection
            }
            Reading::Settle(true) => &self.asking.as_ref()?.at.connection,
            Reading::RunOnTargets(true) => {
                let mut chosen = self.choosing.as_ref()?.databases.chosen();
                return chosen.find_map(|pick| connections.view(&pick.connection).err());
            }
            Reading::Tree(tab, TreeDeed::ExpandAll(place, node, _)) => {
                // What is loaded is expanded all the same.
                let needs = self
                    .collection(*tab)?
                    .expanding_needs(place.as_ref(), node)?;
                if needs == 0 {
                    return None;
                }
                return self.why_tab_away(*tab, workspace, connections);
            }
            Reading::MoreOf(tab, line)
            | Reading::ReadTarget(tab, line)
            | Reading::StartAfter(tab, line, _) => {
                &self.results.get(tab)?.lines().get(*line)?.goal.connection
            }
            Reading::Answer(Asker::Tab(tab), true) => {
                let asks = self.results.get(tab).and_then(|result| result.asking());
                match asks {
                    Some(line) => &line.goal.connection,
                    None => return self.why_tab_away(*tab, workspace, connections),
                }
            }
            Reading::Again(tab) => {
                let result = self.results.get(tab);
                match result.and_then(|result| result.said_of()) {
                    Some(line) => &line.goal.connection,
                    None => return self.why_tab_away(*tab, workspace, connections),
                }
            }
            Reading::Load(tab)
            | Reading::Refresh(tab)
            | Reading::MoreInTab(tab)
            | Reading::Tree(tab, TreeDeed::Load(..) | TreeDeed::GoOn(true))
            | Reading::Panel(tab, _)
            | Reading::ShowMissing(tab, _)
            | Reading::Run(tab)
            | Reading::RunFilter(tab)
            | Reading::RunThere(tab)
            | Reading::SortOnServer(tab, _)
            | Reading::Calculate(tab)
            | Reading::CalculateAgain(tab)
            | Reading::CountShown(tab)
            | Reading::ChooseTargets(tab)
            | Reading::Library(LibraryDeed::SaveNow(tab)) => {
                return self.why_tab_away(*tab, workspace, connections);
            }
            _ => return None,
        };
        connections.view(id).err()
    }

    /// Why nothing that `tab` shows can be read: its connection is not there, or in a result of
    /// several targets that of none of them.
    fn why_tab_away(
        &self,
        tab: TabId,
        workspace: &Workspace,
        connections: &Connections,
    ) -> Option<String> {
        if let Some(result) = self.results.get(&tab) {
            return result.why_not_asked(connections);
        }
        let place = &workspace.tab(tab)?.visit().place;
        connections.view(&place.connection).err()
    }
}
