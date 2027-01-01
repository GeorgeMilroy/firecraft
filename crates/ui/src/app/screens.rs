//! What the regions hold: Home or the active connection's overview in the workspace, Settings
//! with About, and the empty navigator and inspector, which say what will appear in them.
//! Nothing here stands in for a feature that does not exist yet: a control that cannot work says
//! so.

use std::sync::Arc;

use egui::Ui;
use firecraft_engine::commands::AppInfoOutput;
use firecraft_engine::commands::store::{Open, OpenOutput, OpenParams};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{Changes, Invocation, Invoker, Notify, StoreState};
use firecraft_i18n::tr;
use firecraft_ports::{CapabilityReport, FilePicker, Opener, PlatformKind, Spawner};

use super::about::Libraries;
use super::add::{Add, Links};
use super::connections::Connections;
use super::data::Data;
use super::home::Home;
use super::kept::EngineStore;
use super::overview::Overview;
use super::preferences::{PreferenceStore as _, Preferences};
use super::settings::Setting;
use super::stored;
use super::view::{self, Load};
use crate::icons::Icon;

/// Everything the screens show and change, apart from the shell's own state.
pub(crate) struct Screens {
    pub platform: PlatformKind,
    pub capabilities: CapabilityReport,
    /// What the platform reported with this frame.
    pub system: super::System,
    /// What `app.info` answered.
    pub info: Load<AppInfoOutput>,
    /// The settings as the user chose them; written through `store` on every change.
    pub preferences: Preferences,
    /// Where the settings are kept: the engine.
    pub store: EngineStore,
    /// The engine the screens send their commands to, as the interface calls it.
    pub engine: Invoker,
    /// Runs the interface's own waits off the interface thread: the file picker.
    pub spawner: Arc<dyn Spawner>,
    /// Where the user chooses files, where the platform has a picker.
    pub files: Option<Arc<dyn FilePicker>>,
    /// Opens a web address in the system browser, where the platform can (CON-100).
    pub opener: Option<Arc<dyn Opener>>,
    /// The browser's persistent storage (SEC-077).
    pub persist: super::persist::Persist,
    /// The browser's clipboard, which says whether a write was done (SEC-033); `None` on
    /// desktop, where the toolkit writes the system clipboard.
    pub clipboard: Option<std::sync::Arc<dyn super::clipboard::ClipboardWriter>>,
    /// Settings → Data.
    pub data: Data,
    /// What the user typed in a number setting that is not applied yet.
    pub drafts: Vec<(Setting, String)>,
    /// All data was erased: the shell goes back to where a first run starts.
    pub erased: bool,
    /// The store has been opening for longer than a moment: the status bar says so.
    pub opening_shown: bool,
    /// The `store.open` that **Try again** sent, kept until the next one replaces it.
    pub reopening: Option<Invocation<OpenOutput>>,
    /// The user asked, from the notice above the workspace, to see Settings → Data.
    pub data_asked: bool,
    /// Add connection, while it is open (CON-001).
    pub adding: Option<Add>,
    /// The connection Add connection saved in this frame; Home opens it (UX-361).
    pub saved: Option<String>,
    /// The saved connections (UX-360).
    pub connections: Connections,
    /// The signed-in Google accounts and their listings (UX-363).
    pub accounts: super::google::Accounts,
    /// What Home keeps between frames.
    pub home: Home,
    /// Changing saved connections: settings, groups and order, credentials.
    pub editing: super::editing::Editing,
    /// Emulator discovery, and the emulator connection last shown (CON-030, CON-034).
    pub emulators: super::emulators::Emulators,
    /// What first run keeps between frames (UX-165).
    pub first_run: super::first_run::FirstRun,
    /// The active connection's ID (UX-361): the switcher, the rail and the status bar show it.
    pub active: Option<String>,
    /// The overview's connection test.
    pub overview: Overview,
    /// A connection was opened in this frame: the workspace shows its overview.
    pub opened: bool,
    /// The text of the switcher's search.
    pub switcher_search: String,
    /// The Rust libraries compiled into the app, for About.
    pub libraries: Libraries,
    /// The text of the settings search.
    pub search: String,
    /// About was asked for (from the app menu): Settings shows it at the next frame.
    pub about_requested: bool,
    /// About was opened from the app menu in this frame, which retries what failed in it.
    pub about_opened: bool,
    /// The workspace: its panes and tabs (spec 006, section 4).
    pub workspace: super::workspace::Tabs,
    /// Resetting settings to their defaults (LOC-051).
    pub resetting: super::settings::Resetting,
    /// The confirmation of a change of a setting that the engine wants confirmed (SEC-131).
    pub changing: crate::components::overlay::Overlay,
    /// The diagnostics bundle of About (ARC-082).
    pub diagnostics: super::diagnostics::Diagnostics,
    /// What draws the window, as the host reports it (ARC-082).
    pub renderer: Option<String>,
    /// The origin the web app was served from, as the browser host reports it (SEC-073).
    pub origin: Option<String>,
    /// The actions the screens asked for in this frame, which the shell performs once they are
    /// drawn (ARC-034).
    pub asked: Vec<(super::action::Action, super::shell::Via)>,
    /// The sign-ins found on this device, offered by Add connection and first run (CON-126).
    pub suggestions: super::suggest::Suggestions,
    /// The engine's clock, for how long ago something happened (SEC-009).
    pub clock: std::sync::Arc<dyn firecraft_ports::Clock>,
    /// The system's time zone and clock, as the host's port reports them (ARC-072).
    pub system_time: crate::dates::SystemTime,
    /// The browser the web app runs in and whether its page is HTTPS, as the browser host says
    /// (CON-030); `None` on desktop, or when the host does not say.
    pub browser: Option<(super::capability::Browser, bool)>,
    /// Why the web app keeps nothing at this address, when that is the reason (REL-034).
    pub not_canonical: Option<super::capability::NotCanonical>,
}

impl Screens {
    /// What showing and opening a web address needs.
    pub fn links(&self) -> Links {
        Links {
            opener: self.opener.clone(),
            spawner: Arc::clone(&self.spawner),
        }
    }

    /// Changes the settings and keeps them.
    pub fn set_preferences(&mut self, preferences: Preferences) {
        if self.preferences != preferences {
            self.show_preferences(preferences.clone());
            self.store.save(&preferences);
        }
    }

    /// Takes `preferences` as the ones shown. When their time zone is another one, the engine is
    /// told again how the system shows times, by which it counts the days of the usage history
    /// (PRD-051, ARC-072).
    fn show_preferences(&mut self, preferences: Preferences) {
        if self.preferences.time_zone != preferences.time_zone {
            self.engine
                .engine()
                .set_time_format(self.system_time.port());
        }
        self.preferences = preferences;
    }

    /// Takes in the store's `state` and what the engine says changed since the last frame. `wake`
    /// draws the app again when the browser answers what it is asked here.
    pub fn follow_store(&mut self, state: &StoreState, changes: &Changes, wake: &Arc<dyn Notify>) {
        let previous = self.store.state().clone();
        if let Some(preferences) = self.store.follow(state, changes) {
            self.show_preferences(preferences);
        }
        if self.data.follow(state, changes, &previous) {
            self.erased = true;
            self.drafts.clear();
        }
        // The first save in this page asks the browser to keep the data (SEC-077).
        let saved = changes.settings || !changes.connections.appeared.is_empty();
        if saved && !changes.erased && matches!(state, StoreState::Ready { .. }) {
            self.persist.saved(&self.spawner, wake);
        }
        self.connections
            .follow(&self.engine, state, changes, &previous);
        self.accounts
            .follow(&self.engine, state, changes, &previous);
        self.home.follow();
        self.emulators.follow();
        self.suggestions.follow();
        self.overview.follow(&self.connections);
        // The active connection goes when it is removed, and when a listing no longer has it.
        let gone = self.active.as_ref().is_some_and(|id| {
            changes.connections.went.contains(id)
                || (matches!(self.connections.load(), Some(Load::Ready(_)))
                    && self.connections.get(id).is_none())
        });
        if gone || changes.erased {
            self.active = None;
        }
        // A connection that went takes its tabs with it (CON-136).
        let listed = matches!(self.connections.load(), Some(Load::Ready(_)));
        if changes.erased {
            super::workspace::clear(self);
        }
        let mut gone: Vec<String> = changes.connections.went.iter().cloned().collect();
        if listed {
            for tab in self.workspace.model.tabs() {
                let connection = &tab.visit().place.connection;
                if self.connections.get(connection).is_none() && !gone.contains(connection) {
                    gone.push(connection.clone());
                }
            }
        }
        for connection in gone {
            super::workspace::remove_connection(self, &connection);
        }
        // A connection that Add connection saved opens at once (UX-361).
        if let Some(saved) = self.saved.take() {
            self.open(&saved);
        }
    }

    /// Makes `id` the active connection and shows its overview (UX-361), in its tab (UX-305,
    /// UX-020). Opening sends no request.
    pub fn open(&mut self, id: &str) {
        super::workspace::open_overview(self, id);
        self.active = Some(id.to_owned());
        self.opened = true;
    }

    /// Opens **Add connection** with its method chooser, unless it is open already (CON-001).
    pub fn add_connection(&mut self) {
        if self.adding.is_none() {
            self.adding = Some(Add::new(super::add::Start::Methods));
        }
    }

    /// Changes the interface scale by one step, or back to its default, as the zoom shortcuts
    /// and the scale setting's buttons do (UX-068).
    pub fn zoom(&mut self, action: &super::action::Action) {
        use super::action::Action;
        let mut appearance = crate::appearance::Appearance {
            scale: self.preferences.scale,
            ..crate::appearance::Appearance::default()
        };
        match action {
            Action::ZoomIn => appearance.zoom_in(),
            Action::ZoomOut => appearance.zoom_out(),
            Action::ZoomReset => appearance.reset_zoom(),
            _ => return,
        }
        let mut preferences = self.preferences.clone();
        preferences.scale = appearance.scale;
        self.set_preferences(preferences);
    }

    /// The active connection, as last listed.
    #[must_use]
    pub fn active_view(&self) -> Option<&ConnectionView> {
        self.active
            .as_deref()
            .and_then(|id| self.connections.get(id))
    }

    /// Opens the store again after it could not be opened (LOC-016): the one place **Try
    /// again** leads to. It is the command `store.open`, the same one the CLI runs, and the
    /// engine's state says how it ended. A second press while the first is still opening sends
    /// nothing.
    pub fn try_store_again(&mut self) {
        if self.reopening.as_ref().is_some_and(|open| !open.is_ended()) {
            return;
        }
        self.reopening = Some(self.engine.call::<Open>(OpenParams {}));
    }

    /// The notices above the workspace: the store's state (LOC-016, LOC-023, ARC-045), and
    /// after an erasure where to revoke Google sign-ins. Returns whether the user asked to see
    /// Settings → Data.
    pub fn notices(&mut self, ui: &mut Ui, on_settings: bool) -> bool {
        if let Some(page) = self.data.revoke.clone()
            && super::data::revoke_notice(ui, &self.links(), &page)
        {
            self.data.revoke = None;
        }
        let state = self.store.state().clone();
        let points = !on_settings && stored::notice(&state, self.platform).is_some();
        let asked = stored::banner(ui, &state, self.platform, points);
        if asked.retry {
            self.try_store_again();
        }
        asked.open_data
    }

    /// Home, the list of projects (UX-360), or first run in its place (UX-165).
    pub fn start(&mut self, ui: &mut Ui) {
        super::first_run::start(ui, self);
    }

    /// The navigator: the resources of the selected service, once there is a connection. Its
    /// sentence follows the state: no connection, connections but none open, or one open.
    pub fn navigator(&mut self, ui: &mut Ui) {
        let explanation = match (self.active_view(), self.connections.listed().is_empty()) {
            (Some(view), _) => tr!(
                "Browsing the collections, users, files and data of {name} comes in a later \
                 version of FireCraft.",
                name = view.name.as_str()
            ),
            (None, false) => tr!(
                "Open a project from Home: its collections, users, files and data will be \
                 browsed here."
            ),
            (None, true) => tr!(
                "The collections, users, files and data of a connection appear here once you \
                 add one."
            ),
        };
        view::nothing_yet(
            ui,
            Icon::Folder,
            &tr!("Nothing to browse yet"),
            &explanation,
        );
    }

    /// The inspector: details of the current selection.
    pub fn inspector(&mut self, ui: &mut Ui) {
        view::nothing_yet(
            ui,
            Icon::Info,
            &tr!("Nothing selected"),
            &tr!("Select an item to see its details here."),
        );
    }

    /// What the status bar says: the active connection with its tag and lock (UX-361), or
    /// that there is none, and while the store has been opening for a moment, that it is.
    #[must_use]
    pub fn status(&self) -> String {
        let connection = self
            .active_view()
            .map_or_else(|| tr!("No connection"), super::connections::short_name);
        if self.opening_shown {
            tr!(
                "{connection} · Opening your saved data",
                connection = connection
            )
        } else {
            connection
        }
    }

    /// The Settings screen, with About among its sections.
    pub fn settings(&mut self, ui: &mut Ui) {
        super::settings::show(ui, self);
    }
}
