//! What the user does with tabs and panes (UX-020 to UX-023, UX-307 to UX-310). Where a tab goes
//! is decided in [`Workspace`](crate::app::workspace::model::Workspace); here it is joined with what a
//! tab holds, with the connection in use and with what must be asked first.

use firecraft_engine::connections::view::{ConnectionView, ResourceKindName};
use firecraft_engine::firestore::PATH_INVALID;
use firecraft_i18n::tr;
use firecraft_model::firestore::{AnyPath, DatabaseName, IdRule, PathError, PathRule};

use super::firestore::spot::Spot;
use super::firestore::words;
use super::{Action, Front};
use crate::app::connections;
use crate::app::layout::LayoutClass;
use crate::app::shell::Destination;
use crate::app::workspace::model::{Area, Direction, PaneId, Place, SplitRefusal, TabId, Visit};
use crate::data_views::value::inert;
use crate::status::Environment;

/// Why a path that was typed is refused, with the code of the refusal.
fn path_refused(error: PathError) -> String {
    let rule = match error.rule {
        PathRule::Id(IdRule::Empty) => tr!("it is empty"),
        PathRule::Id(IdRule::TooLong) => tr!("it is longer than 1,500 bytes"),
        PathRule::Id(IdRule::Dot | IdRule::DotDot) => tr!("it is one or two dots alone"),
        PathRule::Id(IdRule::Reserved) => {
            tr!("it begins and ends with two underscores, which Firestore reserves")
        }
        PathRule::Id(IdRule::Slash) | PathRule::NotDocument | PathRule::NotCollection => {
            tr!("it is not allowed there")
        }
        PathRule::NameTooLong => {
            return tr!(
                "The path makes a name longer than 6 KiB. Code {code}",
                code = PATH_INVALID.as_str()
            );
        }
        PathRule::TooDeep => {
            return tr!(
                "The path goes through more than 100 collections. Code {code}",
                code = PATH_INVALID.as_str()
            );
        }
    };
    tr!(
        "Part {number} of the path is not valid: {rule}. Code {code}",
        number = error.segment,
        rule = rule,
        code = PATH_INVALID.as_str()
    )
}

/// What is asked of the user about one tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabQuestion {
    /// The title to give it (UX-307).
    Title(TabId),
    /// The connection to change it to (UX-309).
    Connection(TabId),
}

impl TabQuestion {
    const fn tab(self) -> TabId {
        match self {
            Self::Title(tab) | Self::Connection(tab) => tab,
        }
    }
}

/// What the view is to open, which it keeps itself. It takes it once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opens {
    /// The list of the connections: there is none to open a tab for.
    Connections,
    /// The list of the databases, for a new tab of the one that is chosen.
    Databases,
    /// The path of a tab, to be typed.
    Path(TabId),
}

/// A connection that a tab can change to.
pub struct Choice<'a> {
    pub view: &'a ConnectionView,
    /// It is of the same project.
    pub same_project: bool,
}

impl Front {
    /// Tells how large the place of the panes is, in points at the interface scale.
    pub const fn set_workspace_area(&mut self, area: Area) {
        self.area = area;
    }

    /// The place of the panes, as last told.
    #[must_use]
    pub const fn workspace_area(&self) -> Area {
        self.area
    }

    /// Whether the panes are shown one at a time (UX-022): the window is too narrow or too low
    /// for them together.
    #[must_use]
    pub fn shows_one_pane(&self, class: LayoutClass) -> bool {
        self.workspace.pane_count() > 1
            && (class == LayoutClass::Compact
                || !self.workspace.fits(self.area.width, self.area.height))
    }

    /// The tab that each pane in view shows, that of the focused pane among them. Nothing else of
    /// the workspace is worked for.
    #[must_use]
    pub fn tabs_in_view(&self, class: LayoutClass) -> Vec<TabId> {
        if self.destination != Destination::Overview {
            return Vec::new();
        }
        let focused = self.workspace.focused_pane();
        let one = self.shows_one_pane(class);
        let panes = self.workspace.pane_order().into_iter();
        panes
            .filter(|pane| !one || *pane == focused)
            .filter_map(|pane| self.workspace.pane(pane)?.focused())
            .collect()
    }

    /// Why the pane of `tab` cannot be split in `direction`, or none when it can (UX-083).
    #[must_use]
    pub fn why_not_split(
        &self,
        tab: TabId,
        direction: Direction,
        class: LayoutClass,
    ) -> Option<String> {
        let refusal = self.workspace.can_split(tab, direction, self.area).err();
        if refusal != Some(SplitRefusal::TooMany) && class == LayoutClass::Compact {
            return Some(tr!("A window this narrow shows one pane at a time."));
        }
        Some(match refusal? {
            SplitRefusal::NothingToSplit => tr!("There is no tab to show in it."),
            SplitRefusal::TooMany => tr!("There are four panes, which is the most."),
            SplitRefusal::TooSmall => tr!("There is no room for another pane."),
        })
    }

    /// The connections that `tab` can change to: those of its project first, then the local ones,
    /// then the rest, each group in the saved order (UX-309).
    #[must_use]
    pub fn connections_for(&self, tab: TabId) -> Vec<Choice<'_>> {
        let Some(tab) = self.workspace.tab(tab) else {
            return Vec::new();
        };
        let current = &tab.visit().place.connection;
        let project = self.connections.get(current).map(|view| &view.project_id);
        let mut all: Vec<Choice<'_>> = self
            .connections
            .listed()
            .iter()
            .filter(|view| view.id != *current)
            .map(|view| Choice {
                view,
                same_project: Some(&view.project_id) == project,
            })
            .collect();
        all.sort_by_key(|choice| {
            let local = connections::environment(choice.view) == Environment::Local;
            (!choice.same_project, !local)
        });
        all
    }

    /// The databases that `connection` is known to have: its default one, those that were added
    /// by hand or marked, and those that were listed and open (CON-111).
    #[must_use]
    pub fn known_databases(&self, connection: &str) -> Vec<String> {
        let Some(view) = self.connections.get(connection) else {
            return Vec::new();
        };
        let mut all = vec![view.default_database.clone()];
        let resources = view.resources.iter();
        let ours = resources.filter(|it| it.kind == ResourceKindName::FirestoreDatabase);
        all.extend(ours.map(|it| it.name.clone()));
        if let Some(databases) = self.firestore.databases(connection) {
            for database in databases.all() {
                if words::shut(database).is_some() {
                    all.retain(|id| *id != database.id);
                } else {
                    all.push(database.id.clone());
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        all.retain(|id| seen.insert(id.clone()));
        all
    }

    /// The databases to offer in place of the one of `spot`, when its connection is not known to
    /// have that one; none when it is.
    #[must_use]
    pub fn other_databases(&self, spot: &Spot) -> Option<Vec<String>> {
        let known = self.known_databases(&spot.connection);
        (!known.contains(&spot.database)).then_some(known)
    }

    /// The title of `tab` that it has of itself.
    #[must_use]
    pub fn automatic_title(&self, tab: TabId) -> String {
        let Some(tab) = self.workspace.tab(tab) else {
            return String::new();
        };
        self.title_of(&tab.visit().place)
    }

    pub(super) fn title_of(&self, place: &Place) -> String {
        if let Some(spot) = Spot::of(place) {
            return inert(spot.id()).0;
        }
        self.connections
            .get(&place.connection)
            .map_or_else(|| tr!("Connection"), |view| view.name.clone())
    }

    /// The question about a tab that is open.
    #[must_use]
    pub const fn tab_question(&self) -> Option<TabQuestion> {
        self.tab_question
    }

    /// The user leaves the question about a tab.
    pub const fn leave_tab_question(&mut self) {
        self.tab_question = None;
    }

    /// What the view is to open now, once.
    pub const fn take_opens(&mut self) -> Option<Opens> {
        self.opens.take()
    }

    /// Drops the question about a tab that is not there any more.
    pub(super) fn follow_tab_question(&mut self) {
        let workspace = &self.workspace;
        self.tab_question
            .take_if(|question| workspace.tab(question.tab()).is_none());
    }

    /// The action that stands for `action` with the tabs that it is about now, so that an answer
    /// that comes later is about those and no others.
    pub(super) fn with_its_tabs(&self, action: Action) -> Action {
        match action {
            Action::CloseOtherTabs(tab) => Action::CloseTabs(self.workspace.others(tab)),
            Action::CloseTabsToTheRight(tab) => Action::CloseTabs(self.workspace.to_the_right(tab)),
            other => other,
        }
    }

    pub(super) fn perform_on_tabs(&mut self, action: Action, class: LayoutClass) {
        let workspace = &mut self.workspace;
        let _ = match action {
            Action::ShowTab(tab) => workspace.focus(tab),
            Action::MoveTabLeft(tab) => workspace.move_by(tab, true),
            Action::MoveTabRight(tab) => workspace.move_by(tab, false),
            Action::MoveTab(tab, pane, place) => workspace.move_to(tab, pane, place),
            Action::MoveTabToNextPane(tab) => workspace.move_to_next_pane(tab),
            Action::PinTab(tab) => workspace.set_pinned(tab, true),
            Action::UnpinTab(tab) => workspace.set_pinned(tab, false),
            Action::NextTab => workspace.cycle_tab(false),
            Action::PreviousTab => workspace.cycle_tab(true),
            Action::GoToTab(number) => workspace.go_to_tab(Some(number)),
            Action::GoToLastTab => workspace.go_to_tab(None),
            Action::NextPane => workspace.focus_next_pane(false),
            Action::PreviousPane => workspace.focus_next_pane(true),
            Action::ShowPane(pane) => workspace.focus_pane(pane),
            Action::ReopenTab(place) => self.reopen_tab(place),
            Action::DuplicateTab(tab) => {
                let copy = workspace.duplicate(tab);
                self.is_copy(tab, copy)
            }
            Action::Split(tab, direction) => {
                self.why_not_split(tab, direction, class).is_none() && {
                    let copy = self.workspace.split(tab, direction).ok();
                    self.is_copy(tab, copy.map(|(_, tab)| tab))
                }
            }
            Action::CloseTab(tab) => {
                self.close_tabs(vec![tab]);
                return;
            }
            Action::CloseTabs(tabs) => {
                self.close_tabs(tabs);
                return;
            }
            Action::NewTab => {
                self.ask_new_tab();
                return;
            }
            Action::NewTabAt(spot) => {
                self.open_new_tab(&spot);
                return;
            }
            Action::RenameTab(tab) => {
                let there = workspace.tab(tab).is_some();
                self.tab_question = there.then_some(TabQuestion::Title(tab));
                return;
            }
            Action::ChangeConnection(tab) => {
                let there = workspace.tab(tab).is_some();
                self.tab_question = there.then_some(TabQuestion::Connection(tab));
                return;
            }
            Action::UseAutomaticTitle(tab) => {
                let _ = workspace.rename(tab, None);
                return;
            }
            Action::SetConnection(tab, id) => self.set_connection(tab, &id),
            Action::SetDatabase(tab, database) => self.set_database(tab, &database),
            _ => return,
        };
        self.follow_tab();
    }

    /// Gives the tab of the open question the title that was typed.
    pub fn rename_tab(&mut self, title: &str) {
        if let Some(TabQuestion::Title(tab)) = self.tab_question.take() {
            let _ = self.workspace.rename(tab, Some(title));
            self.note_session();
        }
    }

    /// `copy` shows what `tab` does: it takes its query and its view (UX-021).
    fn is_copy(&mut self, tab: TabId, copy: Option<TabId>) -> bool {
        let Some(copy) = copy else {
            return false;
        };
        if let Some(spot) = self.spot_of(tab) {
            self.firestore.hand_on(tab, copy, &spot);
        }
        self.show_overview(copy);
        true
    }

    fn reopen_tab(&mut self, place: usize) -> bool {
        let closed = self.workspace.closed().get(place);
        let was = closed.map(|closed| (closed.tab, Spot::of(&closed.visit.place)));
        let Some(tab) = self.workspace.reopen(place) else {
            return false;
        };
        if let Some((was, Some(spot))) = was {
            self.firestore.hand_on(was, tab, &spot);
        }
        self.show_overview(tab);
        true
    }

    /// What `tab` shows of Firestore.
    #[must_use]
    pub fn spot_of(&self, tab: TabId) -> Option<Spot> {
        Spot::of(&self.workspace.tab(tab)?.visit().place)
    }

    /// The overview of a connection shows what is saved, so there is nothing to load.
    fn show_overview(&mut self, tab: TabId) {
        let place = self.workspace.tab(tab).map(|tab| &tab.visit().place);
        if place.is_some_and(|place| place.kind.is_overview()) {
            self.workspace.set_loaded(tab, true);
        }
    }

    // ----- a new tab ----------------------------------------------------------------------------

    /// **New tab** (UX-020): the database of the tab in front, with its path to be typed; or
    /// first the database, or the connection, where there is none.
    fn ask_new_tab(&mut self) {
        let in_front = self.destination == Destination::Overview;
        let spot = self.firestore_tab().filter(|_| in_front);
        if let Some((_, spot)) = spot {
            self.open_new_tab(&Spot::database(spot.connection, spot.database));
        } else if self.active().is_some() {
            self.destination = Destination::Overview;
            if self.workspace.is_empty() {
                self.opens = Some(Opens::Connections);
                self.leave_empty_workspace();
            } else {
                self.opens = Some(Opens::Databases);
            }
        } else {
            self.opens = Some(Opens::Connections);
        }
    }

    /// Opens a tab at `spot` that has read nothing.
    fn open_new_tab(&mut self, spot: &Spot) {
        if self.connections.get(&spot.connection).is_none() {
            return;
        }
        let (tab, _) = self.workspace.open(Visit::at(spot.place()), true);
        self.follow_tab();
        self.opens = Some(Opens::Path(tab));
    }

    /// The place that `text` names when it is typed over the path of `spot`: a path in the same
    /// database, or the database itself for an empty one. One slash at either end is taken for
    /// the user being on the way to a document.
    ///
    /// # Errors
    ///
    /// The rule that the path breaks, and where, in words (FS-007, UX-026).
    pub fn typed_place(&self, spot: &Spot, text: &str) -> Result<Spot, String> {
        // Line ends and tabs come with a paste; a space can be part of an ID.
        let text = text.trim_matches(['\r', '\n', '\t']);
        let text = text.strip_prefix('/').unwrap_or(text);
        let text = text.strip_suffix('/').unwrap_or(text);
        let root = Spot::database(&spot.connection, &spot.database);
        if text.is_empty() {
            return Ok(root);
        }
        let path = AnyPath::parse(text).map_err(path_refused)?;
        let project = self.connections.get(&spot.connection);
        let database = project.and_then(|view| DatabaseName::new(&view.project_id, &spot.database));
        if let Some(database) = database {
            path.check_limits(&database).map_err(path_refused)?;
        }
        Ok(root.at(path.format()))
    }

    // ----- another connection -------------------------------------------------------------------

    /// Shows the same place of `tab` with the connection `id` (UX-309). What was read goes at
    /// once, and nothing is asked for.
    fn set_connection(&mut self, tab: TabId, id: &str) -> bool {
        let from = self.spot_of(tab);
        let Some(project) = self.connections.get(id).map(|it| it.project_id.clone()) else {
            return false;
        };
        if !self.workspace.change_connection(tab, id) {
            return false;
        }
        self.was_moved(tab, from, &project);
        true
    }

    /// Shows the same path of `tab` in another database of its connection.
    fn set_database(&mut self, tab: TabId, database: &str) -> bool {
        let Some(from) = self.spot_of(tab) else {
            return false;
        };
        let view = self.connections.get(&from.connection);
        let Some(project) = view.map(|view| view.project_id.clone()) else {
            return false;
        };
        if !self.workspace.change_database(tab, database) {
            return false;
        }
        self.was_moved(tab, Some(from), &project);
        true
    }

    fn was_moved(&mut self, tab: TabId, from: Option<Spot>, project: &str) {
        if let (Some(from), Some(to)) = (from, self.spot_of(tab)) {
            self.firestore.moved(tab, &from, &to, project);
        }
        self.show_overview(tab);
        self.firestore.let_go(&self.workspace);
    }

    /// The shares of a split, as its splitter was moved.
    pub fn set_split(&mut self, split: crate::app::workspace::model::SplitId, ratio: f32) {
        self.workspace.set_ratio(split, ratio);
        self.note_session();
    }

    /// The pane of `tab` has the focus from now on, as the user works in it.
    pub fn focus_pane_of(&mut self, tab: TabId) -> bool {
        let there = self.workspace.locate(tab).map(|(pane, _)| pane);
        let other = there.filter(|pane| *pane != self.workspace.focused_pane());
        let Some(pane) = other else {
            return false;
        };
        self.focus_pane(pane)
    }

    fn focus_pane(&mut self, pane: PaneId) -> bool {
        let there = self.workspace.focus_pane(pane);
        if there {
            self.follow_tab();
            self.note_session();
        }
        there
    }
}
