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
pub mod activity;
pub mod adding;
pub mod capturing;
pub mod data;
pub mod editing;
mod elsewhere;
pub mod firestore;
pub mod going;
pub mod home;
pub mod ids;
pub mod leaving;
pub mod links;
pub mod marking;
pub mod overview;
pub mod palette;
pub mod panels;
pub mod saving;
pub mod session;
pub mod settings;
pub mod tabs;
pub mod usage;
pub mod vault;

use std::collections::BTreeSet;
use std::sync::Arc;

use firecraft_engine::commands::data::DataFamily;
use firecraft_engine::commands::store::{Open, OpenOutput, OpenParams};
use firecraft_engine::commands::{AppInfo, AppInfoOutput, AppInfoParams};
use firecraft_engine::connections::google::ServiceName;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::settings::SwitcherGrouping;
use firecraft_engine::{Changes, Invocation, Invoker, Notify, StoreState};
use firecraft_i18n::tr;
use firecraft_ports::{
    CapabilityReport, Clock, FilePicker, LocalTimeFormat, Opener, PlatformKind, Spawner, Url,
};

use self::accounts::Accounts;
use self::activity::{Activity, ActivityDeed};
use self::adding::Adding;
use self::capturing::Capturing;
use self::data::{Data, Reach};
use self::editing::{CredentialRemoval, Editing, Move, Naming};
use self::firestore::away::nothing_done;
use self::firestore::library::LibraryDeed;
use self::firestore::logged::why_not_read;
use self::firestore::spot::Spot;
use self::firestore::{Firestore, Reading};
use self::going::Going;
use self::home::Home;
use self::leaving::Leaving;
use self::links::Links;
use self::overview::Overview;
use self::palette::Palette;
use self::session::Keeper;
use self::settings::{Resetting, Scope};
use self::tabs::{Opens, TabQuestion};
use self::usage::{Usage, UsageDeed};
use self::vault::Vault;
use super::add::methods::Method;
use super::capability::{Browser, NotCanonical};
use super::confirming::Said;
use super::connections::{self, Connections, Mixed};
use super::emulators::Emulators;
use super::following::ended;
use super::kept::EngineStore;
use super::layout::{LayoutClass, PerClass};
use super::persist::{Persist, PersistentStorage};
use super::preferences::{PreferenceStore as _, Preferences};
use super::settings::{Section, Setting};
use super::shell::{Destination, Sides, Which, overlays};
use super::suggest::{Chosen, Suggestions};
use super::view::{self, Load};
use super::workspace::model::{Area, Direction, PaneId, Place, TabId, Visit, Workspace};
use crate::appearance::Appearance;
use crate::data_views::settings::DisplaySettings;
use crate::data_views::value::inert;
use crate::dates::{self, Formatting, SystemTime};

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
    /// The origin a page was served from (SEC-073).
    pub origin: Option<String>,
    /// Opens the saved data again and takes it from the tab that has it (ARC-045): called when the
    /// user asks for that and never otherwise. `None` where no one can be made to let go of it.
    pub take_over: Option<Arc<dyn Notify>>,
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
    /// Opens Settings, at a section when one is named.
    OpenSettings(Option<Section>),
    /// Opens Settings and shows this setting there.
    ShowSetting(Setting),
    ResetSettings(Scope),
    ClearData(DataFamily),
    EraseAllData,
    ExportSettings,
    ImportSettings,
    /// The page where Google sign-ins are revoked was seen.
    DismissRevoke,
    ToggleVerboseLogging,
    /// Goes on for the session, while the saved data is locked.
    GoOnWithoutSavedData,
    AskPassphrase(vault::Deed),
    /// Leaves the first start for Home.
    LeaveFirstStart,
    /// Adds the sign-in found on this device.
    AddFound(Chosen),
    ToggleNavigator,
    /// The details of the table in front. The view does it: which documents are meant is its.
    ToggleInspector,
    /// Moves the focus to the next area of the window (UX-390), which the view does as well.
    NextArea,
    PreviousArea,
    OpenConnection(String),
    ShowTab(TabId),
    CloseTab(TabId),
    CloseOtherTabs(TabId),
    CloseTabsToTheRight(TabId),
    /// What [`Action::CloseOtherTabs`] and [`Action::CloseTabsToTheRight`] become once their tabs
    /// are counted, so that an answer that comes later is about those tabs and no others. No
    /// control asks for it.
    CloseTabs(Vec<TabId>),
    /// Opens a tab for the database in front, which reads nothing.
    NewTab,
    NewTabAt(Spot),
    DuplicateTab(TabId),
    /// Asks for the title of a tab.
    RenameTab(TabId),
    UseAutomaticTitle(TabId),
    /// Asks which connection a tab is to show.
    ChangeConnection(TabId),
    /// Asks how many documents a tab is to read at once.
    AskPageSize(TabId),
    SetConnection(TabId, String),
    SetDatabase(TabId, String),
    MoveTabLeft(TabId),
    MoveTabRight(TabId),
    /// Moves a tab before the one at this place of a pane.
    MoveTab(TabId, PaneId, usize),
    MoveTabToNextPane(TabId),
    /// Shows a duplicate of a tab in a new pane beside its own.
    Split(TabId, Direction),
    NextPane,
    PreviousPane,
    ShowPane(PaneId),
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
    /// Takes the saved data from the other tab that has it.
    TakeStoreOver,
    /// Reads the tabs of the last time once more, after they could not be read.
    ReadTabsAgain,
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
    /// Asks for the key of a connection once more, to save it in the browser.
    SaveKey(String),
    /// Marks a database read-only, unmarks it, or takes it off the list.
    OnDatabase(marking::OnDatabase),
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
    OpenActivity,
    Activity(ActivityDeed),
    /// Shows the usage history (PRD-051).
    OpenUsage,
    Usage(UsageDeed),
    /// Takes the meter out of the status bar (PRD-055); Settings brings it back.
    HideMeter,
    /// Asks whether to open this web address, which was found in data (SEC-032).
    OpenLink(String),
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
    browser_offline: bool,
    pub not_canonical: Option<NotCanonical>,
    pub origin: Option<String>,
    clock: Arc<dyn Clock>,
    system_time: SystemTime,
    state: StoreState,
    pub settings: EngineStore,
    pub resetting: Resetting,
    /// What becomes of the undo snapshots once no more are kept.
    pub capturing: Capturing,
    pub data: Data,
    pub vault: Vault,
    /// The version and the build, for About.
    info: Option<Load<AppInfoOutput>>,
    asking_info: Option<Invocation<AppInfoOutput>>,
    /// The section Settings was opened at, until the view has shown it.
    pub section: Option<Section>,
    /// The setting it was opened for, likewise.
    pub setting: Option<Setting>,
    pub palette: Palette,
    /// The ID that is generated, while its dialog is open.
    ids: Option<ids::Generating>,
    /// Go to path, while it is open.
    going: Option<Going>,
    /// The first start was left in this session; the setting says so where it can be saved.
    left_first_start: bool,
    pub suggestions: Suggestions,
    /// What waits for the saved data to be read once: the search for emulators at start, and
    /// that for sign-ins at the first start.
    started: bool,
    looked: bool,
    pub persist: Persist,
    pub connections: Connections,
    pub accounts: Accounts,
    pub home: Home,
    pub editing: Editing,
    /// The read-only marks of databases, and those added by hand.
    pub marking: marking::Marking,
    /// The saved connections as the open questions about a removal were asked of them.
    said: Option<Said>,
    /// How often an open question about a connection was asked anew, since the connection is not
    /// what it showed: the interface then puts the question again from its beginning.
    pub asked_anew: u64,
    /// Saving the key of a connection in the browser.
    pub saving: saving::Saving,
    pub emulators: Emulators,
    pub overview: Overview,
    pub firestore: Firestore,
    pub activity: Activity,
    pub usage: Usage,
    pub workspace: Workspace,
    /// The open tabs as they are saved.
    pub session: Keeper,
    /// How large the place of the panes is.
    area: Area,
    tab_question: Option<TabQuestion>,
    opens: Option<Opens>,
    pub destination: Destination,
    /// Everything that was asked for, for the tests alone, which compare it with what was sent.
    #[cfg(any(test, feature = "probe"))]
    performed: std::sync::Mutex<Vec<Action>>,
    pub sides: PerClass<Sides>,
    /// The connection in use: the one opened last.
    active: Option<String>,
    /// A connection just saved, to open once it is listed.
    pub saved: Option<String>,
    reopening: Option<Invocation<OpenOutput>>,
    take_over: Option<Arc<dyn Notify>>,
    /// The web address the user is asked about.
    pub links: Links,
    /// The open **Add connection** dialog.
    pub adding: Option<Box<Adding>>,
    /// What is asked before documents with unsaved changes are left.
    leaving: Option<Leaving>,
    /// The application is to close.
    quits: bool,
    /// It was asked to close and only waits for the open tabs to be saved, with the changes on
    /// their way that the user does not wait for.
    ending: Option<Vec<u64>>,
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
            settings: EngineStore::new(engine.clone()),
            #[cfg(any(test, feature = "probe"))]
            performed: std::sync::Mutex::default(),
            resetting: Resetting::default(),
            capturing: Capturing::default(),
            data: Data::default(),
            vault: Vault::default(),
            info: None,
            asking_info: None,
            section: None,
            setting: None,
            palette: Palette::default(),
            ids: None,
            going: None,
            left_first_start: false,
            suggestions: Suggestions::default(),
            started: false,
            looked: false,
            state: engine.engine().store_state(),
            engine,
            spawner: host.spawner,
            files: host.files,
            opener: host.opener,
            browser: host.browser,
            browser_offline: false,
            not_canonical: host.not_canonical,
            origin: host.origin,
            clock: host.clock,
            system_time: SystemTime::new(host.time_format),
            persist: Persist::new(host.storage),
            connections: Connections::default(),
            accounts: Accounts::default(),
            home: Home::default(),
            editing: Editing::default(),
            marking: marking::Marking::default(),
            said: None,
            asked_anew: 0,
            saving: saving::Saving::default(),
            emulators: Emulators::default(),
            overview: Overview::default(),
            firestore: Firestore::default(),
            activity: Activity::default(),
            usage: Usage::default(),
            workspace: Workspace::new(),
            session: Keeper::default(),
            area: Area::new(0.0, 0.0, 0.0, 0.0),
            tab_question: None,
            opens: None,
            destination: Destination::Start,
            sides: panels::sides_of(&firecraft_engine::settings::Panels::default()),
            active: None,
            saved: None,
            reopening: None,
            take_over: host.take_over,
            links: Links::default(),
            adding: None,
            leaving: None,
            quits: false,
            ending: None,
            dialogs: 0,
            wake,
        }
    }

    /// Takes in what the engine did since the last call: events, results and changes.
    pub fn follow(&mut self) {
        self.system_time.follow(self.clock.now_utc());
        self.links.follow();
        let state = self.engine.engine().store_state();
        let removing = self.data.removes_tabs();
        let changes = self.engine.engine().take_changes();
        let previous = std::mem::replace(&mut self.state, state.clone());

        let (zone, panels) = (self.preferences().time_zone, self.preferences().panels);
        let _ = self.settings.follow(&state, &changes);
        self.follow_time_zone(zone);
        self.follow_panels(&panels);
        self.resetting.follow(&self.engine, &self.settings);
        self.capturing
            .follow(&self.engine, &self.settings, &mut self.data);
        self.follow_info();
        let in_settings = self.destination == Destination::Settings;
        let erased = self
            .data
            .follow(&self.engine, &state, &changes, &previous, in_settings);
        if std::mem::take(&mut self.data.brought_queries) {
            self.firestore.library.read_again();
        }
        let has_vault = self.platform == PlatformKind::Web && state != StoreState::Absent;
        self.vault.follow(
            &self.engine,
            &state,
            &changes,
            &previous,
            has_vault && (in_settings || self.tells_what_is_saved()),
        );
        if erased {
            // The app is where a first start begins, without a restart (SEC-092).
            self.left_first_start = false;
            self.looked = false;
            self.destination = Destination::Start;
        }
        let saved = changes.settings || !changes.connections.appeared.is_empty();
        if saved && !changes.erased && matches!(state, StoreState::Ready { .. }) {
            self.persist.saved(&self.spawner, &self.wake);
        }

        self.connections
            .follow(&self.engine, &state, &changes, &previous);
        self.accounts
            .follow(&self.engine, &state, &changes, &previous);
        self.accounts.follow_going(&self.connections);
        self.home.follow();
        if let Some(ids) = &mut self.ids {
            ids.follow();
        }
        self.editing.follow(self.connections.listed());
        for removed in self.marking.follow() {
            self.firestore
                .forget_added(&removed.connection, &removed.database);
        }
        self.saving.follow(&self.engine, &self.connections);
        self.emulators.follow();
        self.overview.follow(&self.connections);
        self.with_adding(|_, _| {});
        self.follow_questions();

        self.follow_withheld();
        let mut gone = changes.connections.went.clone();
        // One that is only not to be read now may come back: its tabs, and what was typed there,
        // stay (LOC-015).
        if matches!(self.connections.load(), Some(Load::Ready(_)))
            && !self.connections.has_unreadable()
        {
            let held = self.workspace.connections().into_iter();
            let held = held.chain(self.active.as_deref());
            let missing =
                held.filter(|id| self.connections.get(id).is_none() && !self.session.withholds(id));
            gone.extend(missing.map(str::to_owned));
        }
        for id in gone {
            self.firestore.connection_went(&id);
            self.marking.asked.take_if(|on| on.connection == id);
            self.firestore
                .rehome_results(&id, &mut self.workspace, &self.connections);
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
        if self.active.is_none() && self.destination == Destination::Overview {
            // What is in front may be of another connection than before.
            self.follow_tab();
        }
        self.leave_empty_workspace();
        if changes.activity || changes.retention || changes.erased || !changes.cleared.is_empty() {
            self.firestore.writing.log_changed();
        }
        self.firestore.follow(
            &self.engine,
            &self.workspace,
            &self.connections,
            activity::Timing {
                clock: &self.clock,
                spawner: &self.spawner,
                wake: &self.wake,
            },
        );
        let size = self.preferences().page_size;
        self.firestore.ask_results_anew(&self.connections, size);
        let opened = self.firestore.follow_library(
            &self.engine,
            &mut self.workspace,
            &self.connections,
            (&state, &changes),
        );
        let (settings, system) = self.display();
        let display = (settings, system.port());
        self.firestore
            .follow_views(&self.engine, (&state, &changes), display);
        if opened {
            self.follow_tab();
        }
        self.activity.follow(
            &self.engine,
            (&state, &changes),
            &self.connections,
            activity::Timing {
                clock: &self.clock,
                spawner: &self.spawner,
                wake: &self.wake,
            },
            self.destination == Destination::Activity,
        );
        let shown = self.destination == Destination::Usage;
        self.usage.follow(&self.engine, &changes, shown);
        self.palette.follow(&self.engine);
        self.follow_going();
        self.follow_leaving();
        self.mark_unsaved();
        self.follow_removing(removing);
        self.follow_session(&state, &changes);
        self.follow_tab_question();
        self.begin();
        if self.firestore.is_behind() {
            self.wake.notify();
        }
    }

    /// The palette opens: the names it goes to are read on this device.
    pub fn open_palette(&mut self) {
        self.palette.open(&self.engine, self.connections.listed());
    }

    /// The ID that is generated for the user (UX-317).
    #[must_use]
    pub const fn ids(&self) -> Option<&ids::Generating> {
        self.ids.as_ref()
    }

    /// Generates one of `kind`, in the dialog that is open or in a new one.
    pub fn generate_id(&mut self, kind: firecraft_engine::commands::utilities::Kind) {
        match &mut self.ids {
            Some(ids) => ids.choose(&self.engine, kind),
            None => self.ids = Some(ids::Generating::new(&self.engine, kind)),
        }
    }

    /// Generates another one, or one of the range that was typed.
    pub fn generate_another_id(&mut self) {
        if let Some(ids) = &mut self.ids {
            ids.generate(&self.engine);
        }
    }

    /// The lowest integer to draw was typed, or with `at` 1 the highest.
    pub fn set_id_range(&mut self, at: usize, text: String) {
        if let Some(ids) = &mut self.ids {
            ids.set_range(at, text);
        }
    }

    pub fn close_ids(&mut self) {
        self.ids = None;
    }

    /// `query` was typed in the palette.
    pub fn search_palette(&mut self, query: &str) {
        self.palette.search(&self.engine, query);
    }

    /// What is done once, when the saved data has been read: the search for emulators at start
    /// (CON-117), and at the first start that for the sign-ins on this device (CON-126).
    fn begin(&mut self) {
        self.suggestions.follow();
        let read = self.settings.settled() && self.state != StoreState::Closed;
        let desktop = self.platform == PlatformKind::Desktop;
        if read && !self.started {
            self.started = true;
            if desktop && self.preferences().find_emulators_at_start {
                super::emulators::find_at_start(&self.engine);
            }
        }
        if !self.looked && self.is_first_start() {
            self.looked = true;
            let runs = self
                .capabilities
                .support(firecraft_ports::PortKind::Process, None)
                == Some(firecraft_ports::Support::Supported);
            self.suggestions.look(&self.engine, desktop && runs);
        }
    }

    /// Whether Home gives its place to the first start (UX-165): nothing is saved that the app
    /// can see, and it was not left. While that is not known it is not shown, so that it never
    /// flashes over a list that is being read.
    #[must_use]
    pub fn is_first_start(&self) -> bool {
        if self.left_first_start
            || self.preferences().first_run_completed
            || !self.settings.settled()
            || !self.accounts.listed().is_empty()
        {
            return false;
        }
        match &self.state {
            StoreState::Absent => true,
            StoreState::Ready { .. } | StoreState::ReadOnly { .. } => {
                matches!(
                    self.connections.load(),
                    Some(Load::Ready(listed))
                        if listed.connections.is_empty() && listed.unreadable == 0
                ) && self.accounts.read()
            }
            _ => false,
        }
    }

    fn leave_first_start(&mut self) {
        self.left_first_start = true;
        let mut preferences = self.preferences().clone();
        preferences.first_run_completed = true;
        self.set_preferences(preferences);
    }

    /// Whether the tab shows the unlock screen and nothing else (SEC-129).
    #[must_use]
    pub fn is_locked(&self) -> bool {
        vault::is_locked(&self.engine, &self.state)
    }

    /// Gives the passphrase of the locked saved data.
    pub fn unlock(&mut self, passphrase: &firecraft_model::SecretBytes) {
        self.vault.unlock(&self.engine, passphrase);
    }

    /// Whether the user went on without the locked saved data, for as long as the tab is open.
    #[must_use]
    pub fn is_going_without(&self) -> bool {
        self.state == StoreState::Absent
            && self.engine.engine().vault_state() == Some(firecraft_engine::VaultState::Locked)
    }

    /// The vault's state, where there is one: on the web (SEC-129).
    #[must_use]
    pub fn vault_state(&self) -> Option<firecraft_engine::VaultState> {
        let web = self.platform == PlatformKind::Web;
        web.then(|| self.engine.engine().vault_state()).flatten()
    }

    /// Whether something outside Settings shows whether a credential can be saved: adding a
    /// project, and the overview of one (SEC-076).
    fn tells_what_is_saved(&self) -> bool {
        self.adding.is_some() || self.destination == Destination::Overview
    }

    /// The browser tells whether it has a network. A desktop is not told, and says what its
    /// requests came to.
    pub const fn set_browser_offline(&mut self, offline: bool) {
        self.browser_offline = offline;
    }

    /// Whether the web app is without a network (PRD-017).
    #[must_use]
    pub fn is_browser_offline(&self) -> bool {
        self.platform == PlatformKind::Web && self.browser_offline
    }

    /// The version and the build, once asked for.
    #[must_use]
    pub const fn info(&self) -> Option<&Load<AppInfoOutput>> {
        self.info.as_ref()
    }

    fn ask_info(&mut self) {
        if self.asking_info.is_none()
            && self.info.as_ref().is_none_or(|info| info.ready().is_none())
        {
            self.info = Some(Load::Loading);
            self.asking_info = Some(self.engine.call::<AppInfo>(AppInfoParams {}));
        }
    }

    fn follow_info(&mut self) {
        if let Some(asking) = &mut self.asking_info
            && let Some(result) = ended(asking)
        {
            self.asking_info = None;
            self.info = Some(match result {
                Ok(info) => Load::Ready(info),
                Err(error) => {
                    Load::Failed(view::report(&error, &tr!("The version could not be read.")))
                }
            });
        }
    }

    /// Whether more detail is kept in the log for this session (SEC-041).
    #[must_use]
    pub fn is_verbose(&self) -> bool {
        self.engine.engine().logger().is_verbose()
    }

    /// The time zone of the system now, as minutes from UTC, when it tells.
    #[must_use]
    pub fn system_offset(&self) -> Option<i32> {
        self.system_time.offset_minutes(self.now())
    }

    /// Tells the engine how times are written once more after the time zone changed: it counts
    /// the days of the usage history by it (PRD-051, ARC-072).
    fn follow_time_zone(&self, before: firecraft_engine::settings::TimeZone) {
        if before != self.preferences().time_zone {
            self.engine
                .engine()
                .set_time_format(self.system_time.port());
        }
    }

    /// Whether the saved data can be taken from the tab that has it now (ARC-045).
    #[must_use]
    pub fn takes_over(&self) -> bool {
        self.take_over.is_some() && self.state == StoreState::HeldElsewhere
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
        let shown = self.settings.shown();
        let settings = DisplaySettings::of(&shown.display, shown.time_zone);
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

    /// The connection in use. While it cannot be read, as it was last known: its tag stays
    /// (UX-004), and whatever changes something asks [`Connections::view`].
    #[must_use]
    pub fn active(&self) -> Option<&ConnectionView> {
        self.active
            .as_deref()
            .and_then(|id| self.connections.known(id))
    }

    /// Whether the workspace shows a connection that cannot be read and was not listed in this
    /// session, so that its environment is not known.
    #[must_use]
    pub fn shows_unknown(&self) -> bool {
        let unknown = |id: &str| {
            self.connections.known(id).is_none() && self.connections.unread(id).is_some()
        };
        self.destination == Destination::Overview && self.active.as_deref().is_some_and(unknown)
    }

    /// Why the connection of `tab`, or that of one of its targets, cannot be read now (LOC-015).
    #[must_use]
    pub fn unread(&self, tab: TabId) -> Option<String> {
        let of = self.connections_of(tab).into_iter();
        of.into_iter().find_map(|id| self.connections.unread(id))
    }

    /// The names of the connections that `tab` is of and that cannot be read now (LOC-015), as they
    /// were last known; none of one that was not listed in this session. Once each.
    #[must_use]
    pub fn unread_names(&self, tab: TabId) -> Vec<Option<String>> {
        let mut seen = BTreeSet::new();
        let unread = self.connections_of(tab).into_iter();
        let unread = unread.filter(|id| seen.insert(*id) && self.connections.unread(id).is_some());
        let named = |id| self.connections.known(id).map(connections::short_name);
        unread.map(named).collect()
    }

    /// The connection of `tab`, and those of its targets.
    fn connections_of(&self, tab: TabId) -> Vec<&str> {
        let own = self.workspace.tab(tab);
        let own = own.map(|tab| tab.visit().place.connection.as_str());
        let lines = self.firestore.several(tab).map(|several| several.lines());
        let targets = lines.into_iter().flatten();
        let targets = targets.map(|line| line.goal.connection.as_str());
        own.into_iter().chain(targets).collect()
    }

    /// The saved data is not open, until the list is read again. For tests alone.
    #[cfg(feature = "probe")]
    pub fn close_connections(&mut self) {
        self.connections.close();
    }

    /// From now on the connection `id` cannot be read. For tests alone.
    #[cfg(feature = "probe")]
    pub fn lose_connection(&mut self, id: &str) {
        self.connections.lose_one(id);
    }

    /// From now on the saved connections cannot be read. For tests alone.
    #[cfg(feature = "probe")]
    pub fn lose_connections(&mut self, whole: bool) {
        self.connections.lose(whole);
    }

    /// What was asked for since the last call. For tests alone, which compare it with the commands
    /// that were sent (ARC-034).
    #[cfg(any(test, feature = "probe"))]
    pub fn take_performed(&self) -> Vec<Action> {
        let mut performed = self
            .performed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *performed)
    }

    /// The connection the workspace shows, which the top bar and the status bar name. Home and
    /// Settings belong to none (UX-005).
    #[must_use]
    pub fn shown(&self) -> Option<&ConnectionView> {
        self.active()
            .filter(|_| self.destination == Destination::Overview)
    }

    /// The connections of the targets of the result in `tab`, when those are of several (UX-004).
    #[must_use]
    pub fn mixed(&self, tab: TabId) -> Option<Mixed<'_>> {
        let mut ids: Vec<&str> = Vec::new();
        for line in self.firestore.several(tab)?.lines() {
            // One that was removed is said with its target, and is none of them any more.
            let id = line.goal.connection.as_str();
            if !line.gone && !ids.contains(&id) {
                ids.push(id);
            }
        }
        Mixed::of(&ids, &self.connections)
    }

    /// The same of what the workspace shows, which the top bar and the status bar name.
    #[must_use]
    pub fn mixed_shown(&self) -> Option<Mixed<'_>> {
        let _ = self.shown()?;
        self.mixed(self.workspace.focused_tab()?.id())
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
        tab.custom_title()
            .map_or_else(|| self.title_of(&tab.visit().place), |title| inert(title).0)
    }

    fn go(&mut self, destination: Destination, class: LayoutClass) {
        self.destination = destination;
        if overlays(class) {
            self.close_sides(class);
        }
    }

    /// Closes the panel that lies over the workspace in `class`.
    pub const fn close_sides(&mut self, class: LayoutClass) {
        self.sides.get_mut(class).navigator.open = false;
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
            .map(|tab| (tab.visit().place.connection.clone(), tab.loaded()));
        if let Some((id, loaded)) = shown {
            // Emulators start and stop while the user is elsewhere in the application (CON-034).
            let comes_back = self.destination != Destination::Overview;
            if comes_back || self.active.as_ref() != Some(&id) {
                self.active = Some(id.clone());
                // A tab that is not loaded asks nothing of anybody (UX-024).
                if loaded {
                    self.check_emulators(&id);
                }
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
        let mut preferences = self.preferences().clone();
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
            let zone = self.preferences().time_zone;
            self.settings.save(&preferences);
            self.follow_time_zone(zone);
        }
    }

    /// Does what the user asked, in a window of `class`.
    pub fn perform(&mut self, action: Action, class: LayoutClass) {
        #[cfg(any(test, feature = "probe"))]
        self.performed
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(action.clone());
        let action = self.with_its_tabs(action);
        if self.asks_first(&action, class) {
            return;
        }
        let before = self.destination;
        self.firestore.writing.keeps_none = self.settings.keeps_no_versions();
        self.act(action, class);
        self.mark_unsaved();
        self.note_session();
        if self.destination != before {
            // What was said stays until the user goes on. What ends later is said where they are.
            self.data.forget_outcomes();
            self.resetting.outcomes.clear();
            self.vault.outcomes.clear();
            self.saving.outcomes.clear();
        }
    }

    fn act(&mut self, action: Action, class: LayoutClass) {
        if let Some(id) = self.needs(&action).map(str::to_owned)
            && self.says_why_away(&id)
        {
            return;
        }
        match action {
            Action::GoHome => self.go(Destination::Start, class),
            Action::OpenSettings(_)
            | Action::ShowSetting(_)
            | Action::ResetSettings(_)
            | Action::ClearData(_)
            | Action::EraseAllData
            | Action::ExportSettings
            | Action::ImportSettings
            | Action::DismissRevoke
            | Action::ToggleVerboseLogging
            | Action::GoOnWithoutSavedData
            | Action::AskPassphrase(_)
            | Action::LeaveFirstStart => self.perform_on_app(action, class),
            Action::ToggleNavigator => {
                let sides = self.sides.get_mut(class);
                sides.navigator.open = !sides.navigator.open;
            }
            // The view did it before.
            Action::ToggleInspector | Action::NextArea | Action::PreviousArea => {}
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
            | Action::ReopenTab(_)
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
            | Action::MoveTab(..)
            | Action::MoveTabToNextPane(_)
            | Action::Split(..)
            | Action::NextPane
            | Action::PreviousPane
            | Action::ShowPane(_) => self.perform_on_tabs(action, class),
            Action::ZoomIn => self.zoom(Appearance::zoom_in),
            Action::ZoomOut => self.zoom(Appearance::zoom_out),
            Action::ZoomReset => self.zoom(Appearance::reset_zoom),
            Action::HideMeter => {
                let mut preferences = self.preferences().clone();
                preferences.cost_meter = false;
                self.set_preferences(preferences);
            }
            Action::GroupSwitcher(grouping) => {
                let mut preferences = self.preferences().clone();
                preferences.switcher_grouping = grouping;
                self.set_preferences(preferences);
            }
            Action::TakeStoreOver => {
                if self.takes_over()
                    && let Some(take_over) = &self.take_over
                {
                    take_over.notify();
                }
            }
            Action::TryStoreAgain => {
                if self.reopening.as_ref().is_none_or(Invocation::is_ended) {
                    self.reopening = Some(self.engine.call::<Open>(OpenParams {}));
                }
            }
            Action::ReadTabsAgain => {
                self.read_session_again();
                self.wake.notify();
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
            Action::SignOut(account) => {
                self.accounts.ask_sign_out(&self.engine, &account);
            }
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
            | Action::AddFound(_)
            | Action::GiveCredential(_) => {
                if self.is_first_start() {
                    self.leave_first_start();
                }
                self.perform_adding(action);
            }
            Action::Firestore(reading) => self.read_firestore(reading, class),
            Action::OpenActivity => {
                self.go(Destination::Activity, class);
                self.follow_activity();
            }
            Action::Activity(deed) => self.perform_on_activity(deed),
            Action::OpenLink(address) => self.ask_link(&address),
            Action::OpenUsage => {
                self.go(Destination::Usage, class);
                self.usage.follow(&self.engine, &Changes::default(), true);
            }
            Action::Usage(deed) => {
                self.usage.perform(deed);
                let shown = self.destination == Destination::Usage;
                self.usage.follow(&self.engine, &Changes::default(), shown);
            }
            other => self.perform_on_connection(other),
        }
    }

    /// The connection that has to be there for `action`; none when it needs none, or when what
    /// does it says itself that one is missing.
    fn needs<'a>(&'a self, action: &'a Action) -> Option<&'a str> {
        Some(match action {
            Action::TestConnection(id)
            | Action::ConnectionSettings(id)
            | Action::DuplicateConnection(id)
            | Action::RemoveConnection(id)
            | Action::Move(id, _)
            | Action::MoveToGroup(id)
            | Action::RemoveCredential(id)
            | Action::SaveKey(id)
            | Action::RefreshProjects(id)
            | Action::ConfirmAccount(id)
            | Action::KeepWaiting(id)
            | Action::SwitchAccount(id)
            | Action::AddProjectWith(id)
            | Action::GiveCredential(id)
            | Action::SetConnection(_, id) => id,
            Action::OnDatabase(on) => &on.connection,
            Action::NewTabAt(spot) => &spot.connection,
            Action::SetDatabase(tab, _) => &self.workspace.tab(*tab)?.visit().place.connection,
            Action::Activity(ActivityDeed::Undo(logged) | ActivityDeed::LookUp(logged)) => {
                &logged.connection
            }
            _ => return None,
        })
    }

    /// Says why nothing is done through the connection `id`, when it is not there (LOC-015). Whether
    /// that is so.
    pub fn says_why_away(&mut self, id: &str) -> bool {
        let why = self.connections.view(id).err();
        self.firestore.refuses(why.as_deref().map(nothing_done))
    }

    /// Settings → Data opens, also by its name inside Settings: whether the browser keeps what is
    /// saved is read again (SEC-077).
    pub fn data_opens(&self) {
        self.persist.read_again(&self.spawner, &self.wake);
    }

    fn perform_on_app(&mut self, action: Action, class: LayoutClass) {
        match action {
            Action::OpenSettings(section) => {
                self.section = section;
                self.go(Destination::Settings, class);
                if section == Some(Section::Data) {
                    self.data_opens();
                }
                self.vault.read_again(&self.engine);
                self.ask_info();
            }
            Action::ShowSetting(setting) => {
                self.perform_on_app(Action::OpenSettings(Some(Section::of(setting))), class);
                self.setting = Some(setting);
            }
            Action::ResetSettings(scope) => {
                self.resetting.outcomes.clear();
                self.resetting.ask(&self.engine, &self.settings, scope);
            }
            Action::ClearData(family) => self.data.ask_clear(&self.engine, family),
            Action::EraseAllData => self.data.ask_erase(&self.engine),
            Action::ExportSettings => self.data.ask_export(),
            Action::ImportSettings => {
                let reach = Reach {
                    engine: &self.engine,
                    spawner: &self.spawner,
                    files: self.files.as_ref(),
                    wake: &self.wake,
                };
                self.data.start_import(&reach);
            }
            Action::DismissRevoke => self.data.revoke = None,
            Action::ToggleVerboseLogging => {
                let logger = self.engine.engine().logger();
                logger.set_verbose(!logger.is_verbose());
            }
            Action::GoOnWithoutSavedData => {
                self.vault.problem = vault::go_on_without(&self.engine, &self.spawner);
            }
            Action::AskPassphrase(deed) => self.vault.ask(&self.engine, deed),
            Action::LeaveFirstStart => self.leave_first_start(),
            _ => {}
        }
    }

    /// Reads what the Activity view shows, when that is not here yet.
    fn follow_activity(&mut self) {
        self.activity.follow(
            &self.engine,
            (&self.state, &Changes::default()),
            &self.connections,
            activity::Timing {
                clock: &self.clock,
                spawner: &self.spawner,
                wake: &self.wake,
            },
            self.destination == Destination::Activity,
        );
    }

    fn perform_on_activity(&mut self, deed: ActivityDeed) {
        match deed {
            ActivityDeed::Filter(filters) => self.activity.filter(filters),
            ActivityDeed::More => {
                let now = self.clock.now_utc();
                self.activity.read_more(&self.engine, now);
            }
            ActivityDeed::ReadAgain => self.activity.read_again(),
            ActivityDeed::Show(entry) => self.activity.show(&self.engine, entry),
            ActivityDeed::Leave => self.activity.leave(),
            // Only what is shown is undone: another change of the same entry is shown first.
            ActivityDeed::Undo(logged) => {
                if logged.undoable && self.activity.holds(&self.connections, &logged) {
                    self.firestore
                        .undo_logged(&self.engine, &self.connections, &logged);
                } else {
                    self.firestore.writing.is_another(logged.way);
                }
            }
            ActivityDeed::LookUp(logged) => {
                let view = self.connections.view(&logged.connection);
                if self.activity.holds(&self.connections, &logged)
                    && why_not_read(view, &logged).is_none()
                {
                    self.firestore.look_up_logged(&self.engine, logged);
                }
            }
            ActivityDeed::AskExport => self.data.ask_log_export(),
        }
        self.follow_activity();
    }

    /// The user chose what the settings file is to hold.
    pub fn export_settings(&mut self) {
        let reach = Reach {
            engine: &self.engine,
            spawner: &self.spawner,
            files: self.files.as_ref(),
            wake: &self.wake,
        };
        self.data.start_export(&reach);
    }

    /// Changes what is chosen of the settings file under review.
    pub fn change_review(&mut self, how: impl FnOnce(&mut data::Review)) {
        self.data.change_review(&self.engine, how);
    }

    /// Changes what is chosen of the file of saved queries that is asked about.
    pub fn change_import(
        &mut self,
        how: impl FnOnce(&mut firestore::filing::bringing::QueryPicks),
    ) {
        self.firestore.change_import(&self.engine, how);
    }

    /// The user chose what the file of the log is to hold.
    pub fn export_log(&mut self) {
        let reach = Reach {
            engine: &self.engine,
            spawner: &self.spawner,
            files: self.files.as_ref(),
            wake: &self.wake,
        };
        self.data.start_log_export(&reach);
    }

    /// The user confirmed the changes of settings that `shown` says, line by line: they are sent
    /// when they are still what is asked about, and nothing is missing to send them.
    pub fn confirm_change(&mut self, shown: &[String]) {
        let Some(statement) = self
            .settings
            .asked()
            .filter(|statement| statement.lines() == shown)
        else {
            return;
        };
        if self.settings.asks_to_keep_none() && !self.capturing.agree(&self.data) {
            return;
        }
        self.settings.asked_with(&statement, false);
        self.settings.asked_with(&statement, true);
    }

    /// The user leaves the settings that were asked about as they are.
    pub fn cancel_change(&mut self) {
        self.settings.cancel_asked();
        self.capturing.forget();
    }

    /// The user confirmed the reset asked about.
    pub fn confirm_reset(&mut self) {
        if self.settings.keeps() {
            self.resetting.send(&self.engine, &self.settings);
            return;
        }
        // The settings last for this session: they are reset here, as the engine would.
        let Some(scope) = self.resetting.asked else {
            return;
        };
        let mut preferences = self.preferences().clone();
        for setting in scope.map_or(&super::settings::Setting::ALL[..], Section::settings) {
            // What the engine goes by is the saved value, which stays.
            if super::stored::why_fixed(*setting, self.settings.state()).is_none() {
                setting.reset(&mut preferences);
            }
        }
        self.set_preferences(preferences);
        self.resetting.was_done();
    }

    fn read_firestore(&mut self, reading: Reading, class: LayoutClass) {
        if matches!(
            reading,
            Reading::SaveFile(_)
                | Reading::OpenFile
                | Reading::DocumentFile(_)
                | Reading::Library(LibraryDeed::SaveToFile(_) | LibraryDeed::OpenFromFile)
        ) {
            let reach = Reach {
                engine: &self.engine,
                spawner: &self.spawner,
                files: self.files.as_ref(),
                wake: &self.wake,
            };
            match reading {
                Reading::DocumentFile(deed) => {
                    self.firestore
                        .file_document(&reach, &deed, self.clock.now_utc());
                }
                Reading::SaveFile(tab) => self.firestore.save_file(&reach, tab),
                Reading::Library(LibraryDeed::SaveToFile(which)) => {
                    self.firestore.save_queries(&reach, which);
                }
                Reading::Library(LibraryDeed::OpenFromFile) => self.firestore.open_queries(&reach),
                _ => self.firestore.open_file(&reach, &self.workspace),
            }
            return;
        }
        let browses = matches!(reading, Reading::Browse(_));
        if reading.opens_kept() && overlays(class) {
            self.close_sides(class);
        }
        if matches!(reading, Reading::Library(LibraryDeed::SaveNow(_))) {
            self.firestore.library.now = dates::second(self.now(), &self.system_time);
        }
        let leads = self.firestore.perform(
            reading,
            &self.engine,
            &mut self.workspace,
            &self.connections,
        );
        // Back and Forward leave what the tab showed.
        self.firestore.let_go(&self.workspace);
        self.firestore.read_library(&self.engine, &self.state);
        self.firestore.read_views(&self.engine, &self.state);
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
            Action::SaveKey(id) => self.ask_to_save(&id),
            Action::OnDatabase(on) => {
                if let Some(view) = self.connections.get(&on.connection) {
                    self.marking.begin(engine, view, on);
                }
            }
            Action::DuplicateConnection(id) => {
                if let Some(view) = self.connections.get(&id) {
                    self.home.duplicate(engine, view);
                }
            }
            Action::RemoveConnection(id) => {
                if let Some(view) = self.connections.get(&id) {
                    // What the last one said of a key that stays may be over with this one.
                    self.editing.outcomes.clear();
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
                self.home.outcomes.clear();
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use firecraft_engine::commands::settings::{Set, SetParams};
    use firecraft_engine::commands::store::{Open, OpenParams};
    use firecraft_engine::{
        About, BuildInfo, Caller, Command, CredentialHome, Engine, Fencing, Ports, StorePorts,
        StoreSource, commands,
    };
    use firecraft_model::Error;
    use firecraft_ports::fakes::{
        FakeClock, FakeInstanceLock, FakeKeyProtector, FakeKvStore, FakeLogSink, FakeRandom,
        FakeSpawner, FakeTimeFormat, block_on,
    };
    use firecraft_ports::{
        BoxFuture, CapabilityReport, InstanceGuard, InstanceLock as _, KeyProtector, KvStore,
        Logger, PlatformKind,
    };
    use firecraft_testkit::covers;

    use super::{Front, Host};
    use crate::app::persist::{Persistence, PersistentStorage};

    struct Source(FakeKvStore, FakeKeyProtector);

    impl StoreSource for Source {
        fn lock(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
            Box::pin(async { FakeInstanceLock::new().try_acquire().await })
        }

        fn open_kv(&self) -> BoxFuture<'_, Result<Arc<dyn KvStore>, Error>> {
            let kv: Arc<dyn KvStore> = Arc::new(self.0.clone());
            Box::pin(async move { Ok(kv) })
        }

        fn key_protector(&self) -> Result<Arc<dyn KeyProtector>, Error> {
            Ok(Arc::new(self.1.clone()))
        }
    }

    /// A browser that agrees to everything.
    struct Agreeing;

    impl PersistentStorage for Agreeing {
        fn request(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
            Box::pin(async { Ok(Persistence::Granted) })
        }

        fn state(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
            Box::pin(async { Ok(Persistence::Granted) })
        }

        fn deletes_after_seven_days(&self) -> bool {
            false
        }
    }

    /// Runs a command on `engine`, whose tasks are `tasks`', to its end.
    fn call<C: Command>(engine: &Engine, tasks: &FakeSpawner, params: C::Params) -> C::Output {
        let mut running = engine.by(Caller::Interface).call::<C>(params);
        tasks.run_until_stalled();
        block_on(running.outcome()).unwrap().unwrap()
    }

    /// What the host gave to wake the view with is called when the browser answered: to the read
    /// of Settings → Data and to the request of the first save. Nothing else draws the answer, as
    /// the engine knows nothing of it.
    #[test]
    fn the_browsers_answers_wake_the_view_by_what_the_host_gave() {
        covers!("SEC-077", "ARC-040");
        let clock = Arc::new(FakeClock::default());
        // The tasks of the engine, and those of the interface, which wait for the browser.
        let (engines, own) = (FakeSpawner::new(), FakeSpawner::new());
        let engine = Engine::with_store(
            commands::registry(About {
                build: BuildInfo {
                    version: "9.8.7",
                    commit: "0123456789abcdef0123456789abcdef01234567",
                    date: "2026-12-19",
                },
                platform: PlatformKind::Web,
                capabilities: CapabilityReport::new(),
            })
            .unwrap(),
            Ports {
                spawner: Arc::new(engines.clone()),
                clock: clock.clone(),
                logger: Logger::new(Arc::new(FakeLogSink::new()), clock.clone()),
            },
            Some(StorePorts {
                source: Arc::new(Source(
                    FakeKvStore::new(),
                    FakeKeyProtector::new().deriving(),
                )),
                random: Arc::new(FakeRandom::with_seed(3)),
                clock: clock.clone(),
                fencing: Fencing::Exclusive,
                credentials: CredentialHome::Vault,
            }),
            None,
        );
        let wakes = Arc::new(AtomicUsize::new(0));
        let woken = || wakes.load(Ordering::SeqCst);
        let counted = Arc::clone(&wakes);
        let mut front = Front::new(
            Host {
                platform: PlatformKind::Web,
                capabilities: CapabilityReport::new(),
                engine: engine.by(Caller::Interface),
                spawner: Arc::new(own.clone()),
                files: None,
                opener: None,
                storage: Some(Arc::new(Agreeing)),
                clock,
                time_format: Arc::new(FakeTimeFormat::default()),
                browser: None,
                not_canonical: None,
                origin: None,
                take_over: None,
            },
            Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }),
        );
        call::<Open>(&engine, &engines, OpenParams {});
        front.follow();
        engines.run_until_stalled();
        front.follow();
        own.run_until_stalled();
        assert_eq!(woken(), 0, "nothing was asked of the browser");

        front.data_opens();
        assert_eq!(woken(), 0);
        own.run_until_stalled();
        assert_eq!(woken(), 1, "the state was read");

        let params = SetParams {
            key: String::from("appearance.theme"),
            value: "dark".into(),
        };
        call::<Set>(&engine, &engines, params);
        front.follow();
        assert_eq!(front.persist.answer(), None);
        assert_eq!(woken(), 1);
        own.run_until_stalled();
        assert!(front.persist.answer().is_some());
        assert_eq!(woken(), 2, "the request was answered");
    }
}
