//! The application's state without a toolkit: what the engine told, what is under way and where
//! the user is. A toolkit's crate keeps one [`Front`], calls [`Front::follow`] whenever the
//! engine notifies it, draws what it finds here, and passes what the user asks as an [`Action`].
//!
//! Nothing here waits (ARC-040) and nothing is asked of the engine by reading it, so a view can
//! read it while it draws.
//!
//! The parts were moved from `firecraft-ui`'s `app`, which still holds copies of its own: they go
//! with that crate.

pub mod accounts;
pub mod adding;
pub mod editing;
pub mod firestore;
pub mod home;
pub mod overview;
pub mod settings;

use std::sync::Arc;

use firecraft_engine::commands::store::{Open, OpenOutput, OpenParams};
use firecraft_engine::connections::google::ServiceName;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::settings::SwitcherGrouping;
use firecraft_engine::{Invocation, Invoker, Notify, StoreState};
use firecraft_i18n::tr;
use firecraft_ports::{
    CapabilityReport, Clock, FilePicker, LocalTimeFormat, Opener, PlatformKind, Spawner, Url,
};

use self::accounts::Accounts;
use self::adding::Adding;
use self::editing::{CredentialRemoval, Editing, Move, Naming};
use self::firestore::spot::Spot;
use self::firestore::{Firestore, Reading};
use self::home::Home;
use self::overview::Overview;
use self::settings::Kept;
use super::add::methods::Method;
use super::capability::{Browser, NotCanonical};
use super::connections::{self, Connections};
use super::emulators::Emulators;
use super::layout::{LayoutClass, PerClass};
use super::persist::{Persist, PersistentStorage};
use super::preferences::Preferences;
use super::shell::{Destination, Sides, Which, overlays};
use super::view::Load;
use super::workspace::model::{Place, TabId, Visit, Workspace};
use crate::appearance::Appearance;
use crate::data_views::settings::DisplaySettings;
use crate::data_views::value::inert;
use crate::dates::{Formatting, SystemTime};

/// What a host gives the application, fixed for its life.
#[derive(Clone)]
pub struct Host {
    pub platform: PlatformKind,
    pub capabilities: CapabilityReport,
    /// The engine, called as who the host says calls it: a host that opens the interface names
    /// it (ARC-039).
    pub engine: Invoker,
    pub spawner: Arc<dyn Spawner>,
    pub files: Option<Arc<dyn FilePicker>>,
    pub opener: Option<Arc<dyn Opener>>,
    /// Asks the browser to keep the saved data, or `None` where nothing has to be asked.
    pub storage: Option<Arc<dyn PersistentStorage>>,
    pub clock: Arc<dyn Clock>,
    pub time_format: Arc<dyn LocalTimeFormat>,
    /// The browser, and whether the page came over a secure connection; `None` on a desktop.
    pub browser: Option<(Browser, bool)>,
    /// Why this address is not the site's own, when it is not.
    pub not_canonical: Option<NotCanonical>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.platform)
            .field(&self.capabilities)
            .finish_non_exhaustive()
    }
}

/// What the user can ask of the application. Each names the connection, the account or the tab
/// it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    GoHome,
    ToggleNavigator,
    OpenConnection(String),
    ShowTab(TabId),
    CloseTab(TabId),
    CloseOtherTabs(TabId),
    CloseTabsToTheRight(TabId),
    MoveTabLeft(TabId),
    MoveTabRight(TabId),
    PinTab(TabId),
    UnpinTab(TabId),
    NextTab,
    PreviousTab,
    /// Counted from 1.
    GoToTab(usize),
    GoToLastTab,
    /// The tab closed last, or the one at this place of the closed ones.
    ReopenTab(usize),
    ZoomIn,
    ZoomOut,
    ZoomReset,
    GroupSwitcher(SwitcherGrouping),
    TryStoreAgain,
    TestConnection(String),
    CancelTest(String),
    ConnectionSettings(String),
    FindEmulators,
    StopFindingEmulators,
    DuplicateConnection(String),
    RemoveConnection(String),
    Move(String, Move),
    MoveToGroup(String),
    RenameGroup(String),
    RemoveGroup(String),
    RemoveCredential(String),
    RefreshProjects(String),
    ConfirmAccount(String),
    KeepWaiting(String),
    SwitchAccount(String),
    ListProjects(String),
    CancelProjectList(String),
    SignOut(String),
    /// Adds a project of the account: the listed one named, or one whose ID is typed.
    AddFromAccount(String, Option<String>),
    AddConnection,
    /// Adds a connection by a method, without asking which.
    AddWith(Method),
    AddProjectWith(String),
    GiveCredential(String),
    AddFoundEmulator(usize),
    SignInAgain(String),
    SupplyClient(String),
    GrantAccess(String, ServiceName),
    Firestore(Reading),
}

/// See the module documentation.
pub struct Front {
    pub platform: PlatformKind,
    pub capabilities: CapabilityReport,
    pub engine: Invoker,
    pub spawner: Arc<dyn Spawner>,
    pub files: Option<Arc<dyn FilePicker>>,
    pub opener: Option<Arc<dyn Opener>>,
    pub browser: Option<(Browser, bool)>,
    pub not_canonical: Option<NotCanonical>,
    clock: Arc<dyn Clock>,
    system_time: SystemTime,
    state: StoreState,
    settings: Kept,
    pub persist: Persist,
    pub connections: Connections,
    pub accounts: Accounts,
    pub home: Home,
    pub editing: Editing,
    pub emulators: Emulators,
    pub overview: Overview,
    pub firestore: Firestore,
    pub workspace: Workspace,
    pub destination: Destination,
    pub sides: PerClass<Sides>,
    /// The connection in use: the one opened last.
    active: Option<String>,
    /// A connection just saved, to open once it is listed.
    pub saved: Option<String>,
    reopening: Option<Invocation<OpenOutput>>,
    /// The open **Add connection** dialog.
    pub adding: Option<Box<Adding>>,
    /// How many of these dialogs were opened.
    dialogs: u64,
    /// Wakes the view once something it waits for outside the engine is there.
    wake: Arc<dyn Notify>,
}

impl std::fmt::Debug for Front {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.platform)
            .field(&self.destination)
            .finish_non_exhaustive()
    }
}

impl Front {
    #[must_use]
    pub fn new(host: Host, wake: Arc<dyn Notify>) -> Self {
        let engine = host.engine;
        Self {
            platform: host.platform,
            capabilities: host.capabilities,
            settings: Kept::new(&engine),
            state: engine.engine().store_state(),
            engine,
            spawner: host.spawner,
            files: host.files,
            opener: host.opener,
            browser: host.browser,
            not_canonical: host.not_canonical,
            clock: host.clock,
            system_time: SystemTime::new(host.time_format),
            persist: Persist::new(host.storage),
            connections: Connections::default(),
            accounts: Accounts::default(),
            home: Home::default(),
            editing: Editing::default(),
            emulators: Emulators::default(),
            overview: Overview::default(),
            firestore: Firestore::default(),
            workspace: Workspace::new(),
            destination: Destination::Start,
            sides: PerClass {
                compact: Sides::new(false, false),
                medium: Sides::new(false, false),
                expanded: Sides::new(true, false),
                wide: Sides::new(true, false),
            },
            active: None,
            saved: None,
            reopening: None,
            adding: None,
            dialogs: 0,
            wake,
        }
    }

    /// Takes in what the engine did since the last call: events, results and changes.
    pub fn follow(&mut self) {
        self.system_time.follow(self.clock.now_utc());
        let state = self.engine.engine().store_state();
        let changes = self.engine.engine().take_changes();
        let previous = std::mem::replace(&mut self.state, state.clone());

        let shown = *self.settings.shown();
        self.settings
            .follow(&self.engine, &state, &changes, &previous);
        self.settings
            .follow_time_zone(&self.engine, &shown, self.system_time.port());
        let saved = changes.settings || !changes.connections.appeared.is_empty();
        if saved && !changes.erased && matches!(state, StoreState::Ready { .. }) {
            self.persist.saved(&self.spawner);
        }

        self.connections
            .follow(&self.engine, &state, &changes, &previous);
        self.accounts
            .follow(&self.engine, &state, &changes, &previous);
        self.home.follow();
        self.editing.follow(self.connections.listed());
        self.emulators.follow();
        self.overview.follow(&self.connections);
        self.with_adding(|_, _| {});

        let mut gone: Vec<String> = changes.connections.went.iter().cloned().collect();
        if matches!(self.connections.load(), Some(Load::Ready(_))) {
            let kept = self
                .workspace
                .tabs()
                .into_iter()
                .map(|tab| &tab.visit().place.connection)
                .chain(&self.active);
            for id in kept {
                if self.connections.get(id).is_none() && !gone.contains(id) {
                    gone.push(id.clone());
                }
            }
        }
        for id in gone {
            let _ = self.workspace.remove_connection(&id);
            if self.active.as_ref() == Some(&id) {
                self.active = None;
            }
        }
        if changes.erased {
            self.workspace = self.workspace.cleared();
            self.active = None;
        }
        if self.accounts.added.is_some() {
            self.saved = self.accounts.added.take();
        }
        self.open_saved();
        self.leave_empty_workspace();
        self.firestore
            .follow(&self.engine, &self.workspace, self.clock.now_utc());
    }

    /// The state of the saved data, as last followed.
    #[must_use]
    pub const fn store_state(&self) -> &StoreState {
        &self.state
    }

    #[must_use]
    pub const fn preferences(&self) -> &Preferences {
        self.settings.shown()
    }

    /// How dates and times are written.
    #[must_use]
    pub const fn formatting(&self) -> Formatting<'_> {
        let preferences = self.settings.shown();
        Formatting {
            time_zone: preferences.time_zone,
            clock: preferences.clock,
            system: &self.system_time,
        }
    }

    /// How the values of documents are written, and the system's time zone where they follow it.
    #[must_use]
    pub fn display(&self) -> (DisplaySettings, &SystemTime) {
        let settings = DisplaySettings {
            time_zone: self.settings.shown().time_zone,
            ..DisplaySettings::default()
        };
        (settings, &self.system_time)
    }

    #[must_use]
    pub fn now(&self) -> firecraft_model::UtcTime {
        self.clock.now_utc()
    }

    /// Opens a web address with the platform. Its text stays shown beside the button, so that the
    /// user can copy it when this fails.
    pub fn open_page(&self, page: &str) {
        if let (Some(opener), Ok(url)) = (self.opener.clone(), Url::parse(page)) {
            let _ = self.spawner.spawn(Box::pin(async move {
                let _ = opener.open_url(&url).await;
            }));
        }
    }

    /// Why nothing saved can be changed, or `None` when it can.
    #[must_use]
    pub fn blocked(&self) -> Option<String> {
        super::home::unchangeable(&self.state, self.platform)
    }

    /// The connection in use.
    #[must_use]
    pub fn active(&self) -> Option<&ConnectionView> {
        self.active
            .as_deref()
            .and_then(|id| self.connections.get(id))
    }

    /// The connection the workspace shows, which the top bar and the status bar name. Home and
    /// Settings belong to none (UX-005).
    #[must_use]
    pub fn shown(&self) -> Option<&ConnectionView> {
        self.active()
            .filter(|_| self.destination == Destination::Overview)
    }

    /// The name of the OAuth client that `view` signed in with.
    #[must_use]
    pub fn client_of(&self, view: &ConnectionView) -> Option<String> {
        self.accounts
            .account(view.credential.as_deref()?)
            .and_then(|account| account.client.name.clone())
    }

    /// The title of a tab: the user's own, the ID of what it shows, or the name of its
    /// connection.
    #[must_use]
    pub fn tab_title(&self, tab: TabId) -> String {
        let Some(tab) = self.workspace.tab(tab) else {
            return String::new();
        };
        tab.custom_title().map_or_else(
            || {
                if let Some(spot) = Spot::of(&tab.visit().place) {
                    return inert(spot.id()).0;
                }
                self.connections
                    .get(&tab.visit().place.connection)
                    .map_or_else(|| tr!("Connection"), |view| view.name.clone())
            },
            str::to_owned,
        )
    }

    fn go(&mut self, destination: Destination, class: LayoutClass) {
        self.destination = destination;
        if overlays(class) {
            self.close_sides(class);
        }
    }

    /// Closes the panels that lie over the workspace in `class`.
    pub const fn close_sides(&mut self, class: LayoutClass) {
        let sides = self.sides.get_mut(class);
        sides.navigator.open = false;
        sides.inspector.open = false;
    }

    /// Sets how wide a panel is in `class`.
    pub const fn set_side_width(&mut self, class: LayoutClass, which: Which, width: f32) {
        let sides = self.sides.get_mut(class);
        match which {
            Which::Navigator => sides.navigator.width = width,
            Which::Inspector => sides.inspector.width = width,
        }
    }

    /// Opens the overview of `id` in a tab, or shows the tab that has it, and asks an emulator
    /// connection whether its emulators run. A connection to Google is not asked anything.
    fn open(&mut self, id: &str) {
        let (tab, _) = self.workspace.open(Visit::at(Place::overview(id)), false);
        self.workspace.set_loaded(tab, true);
        self.active = Some(id.to_owned());
        self.destination = Destination::Overview;
        self.check_emulators(id);
    }

    /// Opens the connection that was just saved, once the list has it.
    fn open_saved(&mut self) {
        let listed = |id: &mut String| self.connections.get(id).is_some();
        if let Some(saved) = self.saved.take_if(listed) {
            self.open(&saved);
        }
    }

    fn check_emulators(&mut self, id: &str) {
        let is_emulator = self.connections.get(id).is_some_and(|view| {
            view.method == firecraft_engine::connections::view::MethodName::Emulator
                && connections::usable(view)
        });
        if is_emulator {
            self.overview.test(&self.engine, id);
        }
    }

    /// The tab in front has changed: its connection is the one in use.
    fn follow_tab(&mut self) {
        let shown = self
            .workspace
            .focused_tab()
            .map(|tab| tab.visit().place.connection.clone());
        if let Some(id) = shown {
            if self.active.as_ref() != Some(&id) {
                self.active = Some(id.clone());
                self.check_emulators(&id);
            }
            self.destination = Destination::Overview;
        }
        self.leave_empty_workspace();
    }

    fn leave_empty_workspace(&mut self) {
        if self.destination == Destination::Overview && self.workspace.is_empty() {
            self.destination = Destination::Start;
        }
    }

    fn close_tabs(&mut self, tabs: Vec<TabId>) {
        for tab in tabs {
            let title = self.tab_title(tab);
            let _ = self.workspace.close(tab, title);
        }
        self.firestore.let_go(&self.workspace);
        self.follow_tab();
    }

    fn zoom(&mut self, change: impl FnOnce(&mut Appearance)) {
        let mut preferences = *self.preferences();
        let mut appearance = Appearance {
            scale: preferences.scale,
            ..Appearance::default()
        };
        change(&mut appearance);
        preferences.scale = appearance.scale;
        self.set_preferences(preferences);
    }

    /// Shows `preferences` and saves them where settings are kept.
    pub fn set_preferences(&mut self, preferences: Preferences) {
        if preferences != *self.preferences() {
            self.settings.set(&self.engine, preferences);
        }
    }

    /// Does what the user asked, in a window of `class`.
    pub fn perform(&mut self, action: Action, class: LayoutClass) {
        match action {
            Action::GoHome => self.go(Destination::Start, class),
            Action::ToggleNavigator => {
                let sides = self.sides.get_mut(class);
                sides.navigator.open = !sides.navigator.open;
            }
            Action::OpenConnection(id) => {
                self.open(&id);
                self.go(Destination::Overview, class);
            }
            Action::ShowTab(_)
            | Action::CloseTab(_)
            | Action::CloseOtherTabs(_)
            | Action::CloseTabsToTheRight(_)
            | Action::MoveTabLeft(_)
            | Action::MoveTabRight(_)
            | Action::PinTab(_)
            | Action::UnpinTab(_)
            | Action::NextTab
            | Action::PreviousTab
            | Action::GoToTab(_)
            | Action::GoToLastTab
            | Action::ReopenTab(_) => self.perform_on_tabs(&action),
            Action::ZoomIn => self.zoom(Appearance::zoom_in),
            Action::ZoomOut => self.zoom(Appearance::zoom_out),
            Action::ZoomReset => self.zoom(Appearance::reset_zoom),
            Action::GroupSwitcher(grouping) => {
                let mut preferences = *self.preferences();
                preferences.switcher_grouping = grouping;
                self.set_preferences(preferences);
            }
            Action::TryStoreAgain => {
                if self.reopening.as_ref().is_none_or(Invocation::is_ended) {
                    self.reopening = Some(self.engine.call::<Open>(OpenParams {}));
                }
            }
            Action::FindEmulators => self.emulators.discovery.start(&self.engine),
            Action::StopFindingEmulators => self.emulators.discovery.stop(),
            Action::RenameGroup(group) => {
                self.editing.outcomes.clear();
                self.editing.arranging.naming = Some(Naming::Rename(group));
            }
            Action::RemoveGroup(group) => {
                self.editing.outcomes.clear();
                self.editing
                    .arranging
                    .ungroup(&self.engine, self.connections.listed(), &group);
            }
            Action::ListProjects(account) => {
                self.accounts.outcomes.clear();
                self.accounts.list(&self.engine, &account);
            }
            Action::CancelProjectList(account) => self.accounts.cancel_listing(&account),
            Action::SignOut(account) => self.accounts.ask_sign_out(&self.engine, &account),
            Action::AddFromAccount(account, project) => {
                self.accounts.ask_add(&account, project.as_deref());
            }
            Action::AddConnection
            | Action::AddWith(_)
            | Action::AddFoundEmulator(_)
            | Action::SignInAgain(_)
            | Action::SupplyClient(_)
            | Action::GrantAccess(..)
            | Action::AddProjectWith(_)
            | Action::GiveCredential(_) => self.perform_adding(action),
            Action::Firestore(reading) => self.read_firestore(reading, class),
            Action::TestConnection(id)
            | Action::CancelTest(id)
            | Action::ConnectionSettings(id)
            | Action::DuplicateConnection(id)
            | Action::RemoveConnection(id)
            | Action::Move(id, _)
            | Action::MoveToGroup(id)
            | Action::RemoveCredential(id)
            | Action::RefreshProjects(id)
            | Action::ConfirmAccount(id)
            | Action::KeepWaiting(id)
            | Action::SwitchAccount(id)
                if self.connections.get(&id).is_none() => {}
            other => self.perform_on_connection(other),
        }
    }

    fn read_firestore(&mut self, reading: Reading, class: LayoutClass) {
        let browses = matches!(reading, Reading::Browse(_));
        let leads = self.firestore.perform(
            reading,
            &self.engine,
            &mut self.workspace,
            &self.connections,
        );
        // Back and Forward leave what the tab showed.
        self.firestore.let_go(&self.workspace);
        if browses {
            self.sides.get_mut(class).navigator.open = true;
        }
        if leads {
            self.follow_tab();
            self.go(Destination::Overview, class);
        }
    }

    /// What the tab in front shows of Firestore, when it shows any.
    #[must_use]
    pub fn firestore_tab(&self) -> Option<(TabId, Spot)> {
        let tab = self.workspace.focused_tab()?;
        Some((tab.id(), Spot::of(&tab.visit().place)?))
    }

    /// The database of `view` that is shown: that of the tab in front, or else the default one.
    #[must_use]
    pub fn database_shown(&self, view: &ConnectionView) -> String {
        self.firestore_tab()
            .filter(|(_, spot)| spot.connection == view.id)
            .map_or_else(|| view.default_database.clone(), |(_, spot)| spot.database)
    }

    fn perform_on_tabs(&mut self, action: &Action) {
        let workspace = &mut self.workspace;
        let _ = match *action {
            Action::ShowTab(tab) => workspace.focus(tab),
            Action::MoveTabLeft(tab) => workspace.move_by(tab, true),
            Action::MoveTabRight(tab) => workspace.move_by(tab, false),
            Action::PinTab(tab) => workspace.set_pinned(tab, true),
            Action::UnpinTab(tab) => workspace.set_pinned(tab, false),
            Action::NextTab => workspace.cycle_tab(false),
            Action::PreviousTab => workspace.cycle_tab(true),
            Action::GoToTab(number) => workspace.go_to_tab(Some(number)),
            Action::GoToLastTab => workspace.go_to_tab(None),
            Action::ReopenTab(place) => workspace.reopen(place).is_some(),
            Action::CloseTab(tab) => {
                self.close_tabs(vec![tab]);
                return;
            }
            Action::CloseOtherTabs(tab) => {
                let tabs = workspace.others(tab);
                self.close_tabs(tabs);
                return;
            }
            Action::CloseTabsToTheRight(tab) => {
                let tabs = workspace.to_the_right(tab);
                self.close_tabs(tabs);
                return;
            }
            _ => return,
        };
        self.follow_tab();
    }

    fn perform_on_connection(&mut self, action: Action) {
        let engine = &self.engine;
        match action {
            Action::TestConnection(id) => self.overview.test(engine, &id),
            Action::CancelTest(id) => self.overview.cancel_test(&id),
            Action::RefreshProjects(id) => self.overview.refresh(engine, &id),
            Action::Move(id, change) => {
                self.editing.outcomes.clear();
                self.editing
                    .arranging
                    .apply(engine, self.connections.listed(), &id, &change);
            }
            Action::ConnectionSettings(id) => {
                if let Some(view) = self.connections.get(&id) {
                    self.editing.outcomes.clear();
                    self.editing.settings.open(view);
                }
            }
            Action::DuplicateConnection(id) => {
                if let Some(view) = self.connections.get(&id) {
                    self.home.duplicate(engine, view);
                }
            }
            Action::RemoveConnection(id) => {
                if let Some(view) = self.connections.get(&id) {
                    self.home.ask_remove(engine, view);
                }
            }
            Action::MoveToGroup(id) => {
                if let Some(view) = self.connections.get(&id) {
                    self.editing.outcomes.clear();
                    self.editing.arranging.naming = Some(Naming::Into(Box::new(view.clone())));
                }
            }
            Action::RemoveCredential(id) => {
                let Some(view) = self.connections.get(&id) else {
                    return;
                };
                self.editing.outcomes.clear();
                match (CredentialRemoval::of(view), &view.credential) {
                    (Some(CredentialRemoval::SignOut), Some(account)) => {
                        self.accounts.ask_sign_out(engine, account);
                    }
                    (Some(removal), _) => self.editing.credential.ask(engine, view, removal),
                    (None, _) => {}
                }
            }
            Action::ConfirmAccount(id) => {
                if let Some(view) = self.connections.get(&id) {
                    self.overview.confirm_account(engine, view);
                }
            }
            Action::KeepWaiting(id) => {
                let offered = self
                    .connections
                    .get(&id)
                    .and_then(|view| view.gcloud.as_ref())
                    .and_then(|gcloud| gcloud.offered_principal.as_ref())
                    .map(|offered| offered.details.clone());
                if let Some(offered) = offered {
                    self.overview.waiting.push((id, offered));
                }
            }
            Action::SwitchAccount(id) => {
                if let Some(view) = self.connections.get(&id) {
                    self.overview.ask_switch(engine, view);
                }
            }
            _ => {}
        }
    }
}
