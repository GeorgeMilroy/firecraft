//! The workspace (spec 006, sections 3 and 4): tabs of several types in up to four panes, each
//! tab with its history, as the explorer of each service uses it.
//!
//! - [`model`] holds the workspace as a value and every rule of where a tab goes, with no
//!   toolkit type; it gives and takes back the session (UX-024), which another part of the
//!   app stores.
//! - [`TabType`] and [`TabContent`] are what a package implements to add a type of tab; the
//!   connection overview is the first ([`overview_tab`]).
//! - This module performs the workspace's actions ([`perform`]), each of which goes through the
//!   one confirmation of unsaved edits when it would leave one (UX-365), and keeps each tab's
//!   content beside the model.
//! - [`bar`] draws the panes, their tab bars, splitters and toolbars, and the "Not loaded"
//!   state; [`dialogs`] draws renaming a tab, changing its connection and the confirmation.
//!
//! Every action here is interface-only (UX-359): nothing is stored and no request is sent by
//! the workspace itself; a tab type's content sends what **Load** says it will.

pub(crate) mod bar;
pub(crate) mod dialogs;
mod kind;
pub(crate) mod overview_tab;

pub use firecraft_ui_core::app::workspace::model;

use std::collections::BTreeMap;
use std::rc::Rc;

use egui::Context;
use firecraft_i18n::tr;

pub use kind::{Names, Saving, TabAction, TabContent, TabCx, TabType};
use model::{Area, Direction, KindId, SplitRefusal, Tab, TabId, Target, Visit, Workspace};

use super::action::Action;
use super::layout::LayoutClass;
use super::screens::Screens;
use super::shell::{Destination, Via};
use crate::icons::Icon;
use crate::tokens::color::Token;
use crate::tokens::contrast::{GROUNDS, Ink};

/// The colors the workspace draws itself (UX-064).
pub const INKS: &[Ink] = &[FOCUSED_PANE, NOT_LOADED_TITLE, NOT_LOADED_TEXT];
/// The edge that marks the focused pane when there are several.
pub(crate) const FOCUSED_PANE: Ink = Ink::graphic(Token::Accent, GROUNDS);
/// "Not loaded" and what **Load** will request (UX-024).
pub(crate) const NOT_LOADED_TITLE: Ink = Ink::text(Token::Text, &[Token::Canvas]);
pub(crate) const NOT_LOADED_TEXT: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);

/// The workspace as the screens keep it: the model, each tab's content, the registered tab
/// types and the dialogs.
pub(crate) struct Tabs {
    pub(crate) model: Workspace,
    contents: BTreeMap<TabId, Box<dyn TabContent>>,
    types: Vec<Rc<dyn TabType>>,
    pub(crate) rename: dialogs::Rename,
    pub(crate) chooser: dialogs::Chooser,
    pub(crate) guard: dialogs::Guard,
    /// Where the panes were drawn in the last frame, and in which class: splits are measured
    /// there (UX-022).
    pub(crate) area: Option<Area>,
    pub(crate) class: LayoutClass,
    /// A tab whose button takes the keyboard focus when it is next drawn: a tab reached by a
    /// shortcut, so that the keyboard goes on from it.
    pub(crate) focus_tab: Option<TabId>,
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            model: Workspace::new(),
            contents: BTreeMap::new(),
            types: vec![Rc::new(overview_tab::OverviewType)],
            rename: dialogs::Rename::default(),
            chooser: dialogs::Chooser::default(),
            guard: dialogs::Guard::default(),
            area: None,
            class: LayoutClass::Expanded,
            focus_tab: None,
        }
    }
}

impl Tabs {
    /// Adds a type of tab; one registered again under the same kind replaces it.
    pub(crate) fn register(&mut self, tab_type: Rc<dyn TabType>) {
        let kind = tab_type.kind();
        self.types.retain(|kept| kept.kind() != kind);
        self.types.push(tab_type);
    }

    /// The type of the kind `kind`, if it is registered.
    pub(crate) fn type_of(&self, kind: &KindId) -> Option<Rc<dyn TabType>> {
        self.types.iter().find(|kept| kept.kind() == *kind).cloned()
    }

    /// The content of `tab`, made by its type when it has none yet.
    fn content_mut(&mut self, tab: TabId) -> Option<&mut Box<dyn TabContent>> {
        if !self.contents.contains_key(&tab) {
            let visit = self.model.tab(tab)?.visit().clone();
            let content = self.fresh_content(&visit);
            self.contents.insert(tab, content);
        }
        self.contents.get_mut(&tab)
    }

    fn fresh_content(&self, visit: &Visit) -> Box<dyn TabContent> {
        self.type_of(&visit.place.kind).map_or_else(
            || Box::new(dialogs::Unknown) as Box<dyn TabContent>,
            |tab_type| tab_type.content(visit),
        )
    }

    /// Gives `tab` a new content for the resource it shows now, not loaded: what it held
    /// before, results and edits, is dropped (UX-023, UX-309).
    fn renew(&mut self, tab: TabId) {
        if let Some(visit) = self.model.tab(tab).map(|kept| kept.visit().clone()) {
            let content = self.fresh_content(&visit);
            self.contents.insert(tab, content);
            self.model.set_loaded(tab, false);
        }
    }

    /// Notes in the model the query and view `tab`'s content holds now, so that the history,
    /// a duplicate, **Recently closed** and the session keep them.
    fn keep_detail(&mut self, tab: TabId) {
        if let Some(detail) = self.contents.get(&tab).map(|content| content.detail()) {
            self.model.set_detail(tab, detail);
        }
    }

    /// The documents of `tab` that hold an unsaved edit.
    pub(crate) fn unsaved(&self, tab: TabId) -> Vec<String> {
        self.contents
            .get(&tab)
            .map(|content| content.unsaved())
            .unwrap_or_default()
    }

    /// Whether any tab holds an unsaved edit: quitting asks first (UX-365).
    pub(crate) fn any_unsaved(&self) -> bool {
        self.contents
            .values()
            .any(|content| !content.unsaved().is_empty())
    }

    /// The tabs that hold an unsaved edit, in the order shown.
    pub(crate) fn all_unsaved(&self) -> Vec<TabId> {
        self.model
            .tabs()
            .into_iter()
            .map(Tab::id)
            .filter(|tab| !self.unsaved(*tab).is_empty())
            .collect()
    }

    /// The type's actions on `tab`.
    pub(crate) fn type_actions(&self, tab: TabId) -> Vec<TabAction> {
        self.contents
            .get(&tab)
            .map(|content| content.actions())
            .unwrap_or_default()
    }

    /// Whether `tab` holds results that **Clear results** would empty.
    pub(crate) fn has_results(&self, tab: TabId) -> bool {
        self.model.tab(tab).is_some_and(Tab::loaded)
            && self
                .contents
                .get(&tab)
                .is_some_and(|content| content.has_results())
    }

    /// Whether the type of `tab` moves from resource to resource, with a toolbar.
    pub(crate) fn navigates(&self, tab: &Tab) -> bool {
        self.type_of(&tab.visit().place.kind)
            .is_none_or(|tab_type| tab_type.navigates())
    }

    /// What **Load** will request for `tab`, or `None` when showing it requests nothing.
    pub(crate) fn load_request(&self, tab: &Tab) -> Option<String> {
        let visit = tab.visit();
        match self.type_of(&visit.place.kind) {
            Some(tab_type) => tab_type.load_request(visit),
            None => Some(tr!("Nothing: this type of tab is not part of this version")),
        }
    }

    /// Puts `model` in place of the workspace, whole (UX-024): the contents, the dialogs and
    /// the question about unsaved edits of the tabs it replaces are dropped with them, and no
    /// tab is waiting for the keyboard focus. `model` numbers its tabs after the old ones
    /// ([`Workspace::from_session`]), so nothing kept under an old number reaches a new tab.
    pub(crate) fn replace(&mut self, model: Workspace) {
        self.model = model;
        self.contents.clear();
        self.rename = dialogs::Rename::default();
        self.chooser = dialogs::Chooser::default();
        let quit = self.guard.quit;
        self.guard = dialogs::Guard::default();
        self.guard.quit = quit;
        self.focus_tab = None;
    }

    /// Why the pane of `tab` cannot be split in `direction` now, in a sentence, or `None` when
    /// it can (UX-022, UX-083).
    pub(crate) fn split_refusal(&self, tab: TabId, direction: Direction) -> Option<String> {
        if matches!(self.class, LayoutClass::Compact) {
            return Some(tr!(
                "The window is too narrow for panes side by side: make it wider to split"
            ));
        }
        let area = self.area?;
        self.model
            .can_split(tab, direction, area)
            .err()
            .map(|refusal| match refusal {
                SplitRefusal::NothingToSplit => {
                    tr!("Open a tab first: a new pane shows a copy of it")
                }
                SplitRefusal::TooMany => tr!("The window holds four panes, the most it can"),
                SplitRefusal::TooSmall => match direction {
                    Direction::Right => {
                        tr!("This pane is too narrow to split: each pane needs at least 240 points")
                    }
                    Direction::Below => {
                        tr!("This pane is too low to split: each pane needs at least 160 points")
                    }
                },
            })
    }
}

/// The title `tab` shows: its custom title, or its type's automatic one (UX-307), made inert
/// (SEC-030, SEC-128). Every place a title is shown takes it from here or from
/// [`automatic_title`]: the tab and its accessible name, its close button's name, **All tabs**,
/// **Recently closed**, the palette and the rename dialog's sentence. Only the rename field
/// edits the custom title as it was typed.
pub(crate) fn title(screens: &Screens, tab: &Tab) -> String {
    match tab.custom_title() {
        Some(title) => inert(title),
        None => automatic_title(screens, tab.visit()),
    }
}

/// The automatic title of a tab showing `visit` (UX-307), made inert: a title is made from a
/// path or a name that came from a project, which may hold control and format characters
/// (SEC-030), so each of them is shown as the visible mark of SEC-128.
pub(crate) fn automatic_title(screens: &Screens, visit: &Visit) -> String {
    let names = Names { screens };
    let title = match screens.workspace.type_of(&visit.place.kind) {
        Some(tab_type) => tab_type.title(visit, &names),
        None => visit
            .place
            .path
            .clone()
            .unwrap_or_else(|| visit.place.kind.as_str().to_owned()),
    };
    inert(&title)
}

/// `text` with every control and format character replaced by the visible mark, as the data
/// views draw outside text (SEC-030).
fn inert(text: &str) -> String {
    crate::data_views::value::inert(text).0
}

/// The name of `tab`'s type, for its accessible description (UX-306).
pub(crate) fn type_name(screens: &Screens, tab: &Tab) -> String {
    screens
        .workspace
        .type_of(&tab.visit().place.kind)
        .map_or_else(|| tr!("Unknown type of tab"), |tab_type| tab_type.name())
}

/// The icon of `tab`'s type (UX-306).
pub(crate) fn type_icon(screens: &Screens, tab: &Tab) -> Icon {
    screens
        .workspace
        .type_of(&tab.visit().place.kind)
        .map_or(Icon::File, |tab_type| tab_type.icon())
}

/// The accessible description of `tab`: its connection and that connection's environment tag
/// (UX-004), its type (UX-306), and whether it is pinned (UX-021) or holds unsaved changes
/// (UX-365).
pub(crate) fn description(screens: &Screens, tab: &Tab) -> String {
    let connection = &tab.visit().place.connection;
    let view = screens.connections.get(connection);
    let mut description = match view {
        Some(view) => tr!(
            "{connection}, {tag}, {kind}",
            connection = view.name.as_str(),
            tag = super::connections::environment(view).name(),
            kind = type_name(screens, tab)
        ),
        None => tr!(
            "Connection no longer saved, {kind}",
            kind = type_name(screens, tab)
        ),
    };
    if tab.pinned() {
        description = tr!("{description}, pinned", description = description);
    }
    if tab.unsaved() {
        description = tr!("{description}, unsaved changes", description = description);
    }
    description
}

/// Opens the overview of the connection `id` (UX-361): its tab is focused when the focused
/// pane has it already (UX-305), and is otherwise a new tab after the focused one.
pub(crate) fn open_overview(screens: &mut Screens, id: &str) {
    let visit = Visit::at(model::Place::overview(id));
    let (tab, target) = screens.workspace.model.open(visit, false);
    if target != Target::Focus(tab) {
        screens.workspace.renew(tab);
        load(screens, tab);
    }
    follow(screens);
}

/// Loads `tab`: its content asks for what **Load** said (UX-024).
fn load(screens: &mut Screens, tab: TabId) {
    let Some(visit) = screens
        .workspace
        .model
        .tab(tab)
        .map(|kept| kept.visit().clone())
    else {
        return;
    };
    with_content(screens, tab, visit, |content, cx| content.load(cx));
    screens.workspace.model.set_loaded(tab, true);
}

/// Runs `act` on `tab`'s content with the rest of the app at hand.
pub(crate) fn with_content<R>(
    screens: &mut Screens,
    tab: TabId,
    visit: Visit,
    act: impl FnOnce(&mut Box<dyn TabContent>, &mut TabCx<'_>) -> R,
) -> Option<R> {
    screens.workspace.content_mut(tab)?;
    let mut content = screens.workspace.contents.remove(&tab)?;
    let result = {
        let mut cx = TabCx {
            screens,
            tab,
            visit,
            focused_pane: false,
        };
        act(&mut content, &mut cx)
    };
    // A content that closed its own tab while it acted is not put back.
    if screens.workspace.model.tab(tab).is_some() {
        screens.workspace.contents.insert(tab, content);
    }
    Some(result)
}

/// Brings what the app shows of the workspace up to date with its tabs, once a frame and after
/// each action: each tab's unsaved mark and query and view, and the active connection, which
/// is the focused tab's (UX-361).
pub(crate) fn follow(screens: &mut Screens) {
    let ids: Vec<TabId> = screens
        .workspace
        .model
        .tabs()
        .into_iter()
        .map(Tab::id)
        .collect();
    screens
        .workspace
        .contents
        .retain(|tab, _| ids.contains(tab));
    for tab in ids {
        if screens.workspace.content_mut(tab).is_none() {
            continue;
        }
        let unsaved = !screens.workspace.unsaved(tab).is_empty();
        screens.workspace.model.set_unsaved(tab, unsaved);
        screens.workspace.keep_detail(tab);
    }
    screens.active = screens
        .workspace
        .model
        .focused_tab()
        .map(|tab| tab.visit().place.connection.clone());
}

/// Closes every tab of the connection `id`, which is no longer saved.
pub(crate) fn remove_connection(screens: &mut Screens, id: &str) {
    for tab in screens.workspace.model.remove_connection(id) {
        screens.workspace.contents.remove(&tab);
    }
    follow(screens);
}

/// Closes every tab, after all data was erased.
pub(crate) fn clear(screens: &mut Screens) {
    let model = screens.workspace.model.cleared();
    screens.workspace.replace(model);
    follow(screens);
}

/// What an action that leaves a tab's resource concerns: the tabs whose unsaved edits it would
/// drop (UX-365).
fn concerned(screens: &Screens, action: &Action) -> Vec<TabId> {
    let tabs = &screens.workspace;
    let model = &tabs.model;
    let candidates = match action {
        Action::CloseTab(tab) | Action::SetTabConnection(tab, _) | Action::ClearResults(tab) => {
            vec![*tab]
        }
        // Back and Forward with nowhere to go leave nothing, so they ask nothing (UX-023).
        Action::Back(tab) if model.tab(*tab).is_some_and(Tab::can_go_back) => vec![*tab],
        Action::Forward(tab) if model.tab(*tab).is_some_and(Tab::can_go_forward) => vec![*tab],
        Action::LoadTab(tab) if model.tab(*tab).is_some_and(Tab::loaded) => vec![*tab],
        Action::CloseOtherTabs(tab) => model.others(*tab),
        Action::CloseTabsToTheRight(tab) => model.to_the_right(*tab),
        Action::Open(visit, new_tab) => match model.target(&visit.place, *new_tab) {
            Target::Replace(tab) => vec![tab],
            Target::Focus(_) | Target::Add => Vec::new(),
        },
        _ => Vec::new(),
    };
    candidates
        .into_iter()
        .filter(|tab| !tabs.unsaved(*tab).is_empty())
        .collect()
}

/// Performs a workspace action asked for as `via` says. An action that would leave an unsaved
/// edit asks first, in one confirmation, and is performed once it is answered (UX-365).
/// Returns where the workspace goes, when the action moves it.
pub(crate) fn perform(
    ctx: &Context,
    action: Action,
    screens: &mut Screens,
    via: Via,
) -> Option<Destination> {
    let confirmed = screens
        .workspace
        .guard
        .passed
        .take_if(|passed| *passed == action)
        .is_some();
    if !confirmed {
        let concerned = concerned(screens, &action);
        if !concerned.is_empty() {
            screens
                .workspace
                .guard
                .ask(dialogs::After::Action(action), concerned, via.opener);
            return None;
        }
    }
    let go = act(ctx, action, screens, via);
    follow(screens);
    if screens.workspace.model.is_empty() {
        return Some(Destination::Start);
    }
    go
}

/// Performs `action`, past the confirmation.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per action of the workspace, each a line or two, read as one table"
)]
fn act(ctx: &Context, action: Action, screens: &mut Screens, via: Via) -> Option<Destination> {
    ctx.request_repaint();
    let shown = Some(Destination::Overview);
    let keyboard = via.keyboard;
    let tabs = &mut screens.workspace;
    match action {
        Action::ShowTab(tab) => {
            tabs.model.focus(tab);
            if keyboard {
                tabs.focus_tab = Some(tab);
            }
            shown
        }
        Action::Open(visit, new_tab) => {
            let target = tabs.model.target(&visit.place, new_tab);
            if let Target::Replace(tab) = target {
                tabs.keep_detail(tab);
            }
            let (tab, target) = tabs.model.open(*visit, new_tab);
            if target != Target::Focus(tab) {
                tabs.renew(tab);
                load(screens, tab);
            }
            shown
        }
        Action::CloseTab(tab) => {
            let pane = tabs.model.locate(tab).map(|(pane, _)| pane);
            close(screens, &[tab]);
            // The closed tab held the focus: it goes to the tab that takes its place (UX-121).
            if keyboard {
                screens.workspace.focus_tab = taking_the_place(&screens.workspace.model, pane);
            }
            None
        }
        Action::CloseOtherTabs(tab) => {
            let others = tabs.model.others(tab);
            close(screens, &others);
            screens.workspace.focus_tab = keyboard.then_some(tab);
            None
        }
        Action::CloseTabsToTheRight(tab) => {
            let right = tabs.model.to_the_right(tab);
            close(screens, &right);
            screens.workspace.focus_tab = keyboard.then_some(tab);
            None
        }
        Action::MoveTabLeft(tab) | Action::MoveTabRight(tab) => {
            tabs.model
                .move_by(tab, matches!(action, Action::MoveTabLeft(_)));
            tabs.focus_tab = keyboard.then_some(tab);
            None
        }
        Action::MoveTabTo(tab, pane, index) => {
            tabs.model.move_to(tab, pane, index);
            shown
        }
        Action::MoveTabToNextPane(tab) => {
            tabs.model.move_to_next_pane(tab);
            tabs.focus_tab = keyboard.then_some(tab);
            shown
        }
        Action::PinTab(tab) | Action::UnpinTab(tab) => {
            tabs.model
                .set_pinned(tab, matches!(action, Action::PinTab(_)));
            tabs.focus_tab = keyboard.then_some(tab);
            None
        }
        Action::DuplicateTab(tab) => {
            tabs.keep_detail(tab);
            if let Some(copy) = tabs.model.duplicate(tab) {
                tabs.renew(copy);
                tabs.focus_tab = keyboard.then_some(copy);
            }
            shown
        }
        Action::RenameTab(tab) => {
            let current = tabs.model.tab(tab).cloned();
            if let Some(current) = current {
                let text = current.custom_title().map(str::to_owned);
                let automatic = automatic_title(screens, current.visit());
                screens
                    .workspace
                    .rename
                    .open(tab, text, automatic, via.opener);
            }
            None
        }
        Action::ResetTabTitle(tab) => {
            tabs.model.rename(tab, None);
            None
        }
        Action::ChangeConnection(tab) => {
            tabs.chooser.open(tab, via.opener);
            None
        }
        Action::SetTabConnection(tab, connection) => {
            tabs.keep_detail(tab);
            if tabs.model.change_connection(tab, &connection) {
                tabs.renew(tab);
            }
            shown
        }
        Action::SplitRight(tab) | Action::SplitBelow(tab) => {
            let direction = if matches!(action, Action::SplitRight(_)) {
                Direction::Right
            } else {
                Direction::Below
            };
            if tabs.split_refusal(tab, direction).is_none() {
                tabs.keep_detail(tab);
                if let Ok((_, copy)) = tabs.model.split(tab, direction) {
                    tabs.renew(copy);
                    tabs.focus_tab = keyboard.then_some(copy);
                }
            }
            shown
        }
        Action::FocusNextPane | Action::FocusPreviousPane => {
            tabs.model
                .focus_next_pane(action == Action::FocusPreviousPane);
            tabs.focus_tab = tabs.model.focused_tab().map(Tab::id).filter(|_| keyboard);
            shown
        }
        Action::NextTab | Action::PreviousTab => {
            tabs.model.cycle_tab(action == Action::PreviousTab);
            tabs.focus_tab = tabs.model.focused_tab().map(Tab::id).filter(|_| keyboard);
            shown
        }
        Action::GoToTab(number) => {
            tabs.model.go_to_tab(Some(number));
            tabs.focus_tab = tabs.model.focused_tab().map(Tab::id).filter(|_| keyboard);
            shown
        }
        Action::GoToLastTab => {
            tabs.model.go_to_tab(None);
            tabs.focus_tab = tabs.model.focused_tab().map(Tab::id).filter(|_| keyboard);
            shown
        }
        Action::ReopenClosedTab | Action::ReopenClosed(_) => {
            let index = match action {
                Action::ReopenClosed(index) => index,
                _ => 0,
            };
            match tabs.model.reopen(index) {
                Some(tab) => {
                    tabs.renew(tab);
                    tabs.focus_tab = keyboard.then_some(tab);
                    shown
                }
                None => None,
            }
        }
        Action::Back(tab) | Action::Forward(tab) => {
            tabs.keep_detail(tab);
            let moved = if matches!(action, Action::Back(_)) {
                tabs.model.back(tab)
            } else {
                tabs.model.forward(tab)
            };
            if moved {
                tabs.renew(tab);
            }
            None
        }
        Action::ClearResults(tab) => {
            if let Some(content) = tabs.contents.get_mut(&tab) {
                content.clear();
            }
            tabs.keep_detail(tab);
            tabs.model.set_loaded(tab, false);
            None
        }
        Action::LoadTab(tab) => {
            if tabs.model.tab(tab).is_some_and(Tab::loaded) {
                tabs.keep_detail(tab);
                tabs.renew(tab);
            }
            load(screens, tab);
            None
        }
        Action::TabTypeAction(tab, key) => {
            if let Some(visit) = tabs.model.tab(tab).map(|kept| kept.visit().clone()) {
                with_content(screens, tab, visit, |content, cx| content.perform(key, cx));
            }
            None
        }
        _ => None,
    }
}

/// The tab that takes the place of a tab closed in `pane`: the one that pane shows now, or,
/// when the pane closed with it, the focused tab. `None` when no tab is left.
fn taking_the_place(model: &Workspace, pane: Option<model::PaneId>) -> Option<TabId> {
    pane.and_then(|pane| model.pane(pane))
        .and_then(model::Pane::focused)
        .or_else(|| model.focused_tab().map(Tab::id))
}

/// Closes `tabs`, each joining **Recently closed** with the title it shows (UX-308).
fn close(screens: &mut Screens, tabs: &[TabId]) {
    for tab in tabs {
        let Some(kept) = screens.workspace.model.tab(*tab).cloned() else {
            continue;
        };
        screens.workspace.keep_detail(*tab);
        let shown = title(screens, &kept);
        screens.workspace.model.close(*tab, shown);
        screens.workspace.contents.remove(tab);
    }
}

/// The workspace's actions the command palette offers now (UX-028): those on the focused tab
/// and pane that can be done, each also in a tab's context menu or the toolbar.
pub(crate) fn commands(screens: &Screens) -> Vec<Action> {
    let tabs = &screens.workspace;
    let model = &tabs.model;
    let mut commands = Vec::new();
    if let Some(tab) = model.focused_tab() {
        let id = tab.id();
        commands.push(Action::CloseTab(id));
        if !model.others(id).is_empty() {
            commands.push(Action::CloseOtherTabs(id));
        }
        if !model.to_the_right(id).is_empty() {
            commands.push(Action::CloseTabsToTheRight(id));
        }
        if model.can_move(id, true) {
            commands.push(Action::MoveTabLeft(id));
        }
        if model.can_move(id, false) {
            commands.push(Action::MoveTabRight(id));
        }
        if model.pane_count() > 1 {
            commands.push(Action::MoveTabToNextPane(id));
            commands.push(Action::FocusNextPane);
            commands.push(Action::FocusPreviousPane);
        }
        commands.push(if tab.pinned() {
            Action::UnpinTab(id)
        } else {
            Action::PinTab(id)
        });
        commands.push(Action::DuplicateTab(id));
        commands.push(Action::RenameTab(id));
        if tab.custom_title().is_some() {
            commands.push(Action::ResetTabTitle(id));
        }
        if screens.connections.listed().len() > 1 {
            commands.push(Action::ChangeConnection(id));
        }
        if tabs.split_refusal(id, Direction::Right).is_none() {
            commands.push(Action::SplitRight(id));
        }
        if tabs.split_refusal(id, Direction::Below).is_none() {
            commands.push(Action::SplitBelow(id));
        }
        // These act within the focused pane: offered only where they would move the focus
        // (UX-025, "available in the current context").
        let in_pane = model
            .pane(model.focused_pane())
            .map_or(&[][..], model::Pane::tabs);
        if in_pane.len() > 1 {
            commands.push(Action::NextTab);
            commands.push(Action::PreviousTab);
        }
        if in_pane.last().is_some_and(|last| last.id() != id) {
            commands.push(Action::GoToLastTab);
        }
        if tabs.navigates(tab) {
            if tab.can_go_back() {
                commands.push(Action::Back(id));
            }
            if tab.can_go_forward() {
                commands.push(Action::Forward(id));
            }
            if tabs.has_results(id) {
                commands.push(Action::ClearResults(id));
            }
        }
        if tabs.load_request(tab).is_some() {
            commands.push(Action::LoadTab(id));
        }
    }
    if !model.closed().is_empty() {
        commands.push(Action::ReopenClosedTab);
    }
    commands
}
