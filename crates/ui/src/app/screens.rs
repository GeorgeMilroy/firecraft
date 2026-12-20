//! What the regions hold in M0: the start screen in the workspace, Settings with About, and the
//! empty navigator and inspector, which say what will appear in them. Nothing here stands in for
//! a feature that does not exist yet: a control that cannot work says so.

use std::sync::Arc;

use egui::{RichText, Ui};
use firecraft_engine::commands::AppInfoOutput;
use firecraft_engine::commands::store::{Open, OpenOutput, OpenParams};
use firecraft_engine::{Changes, Engine, Invocation, StoreState};
use firecraft_i18n::tr;
use firecraft_ports::{CapabilityReport, FilePicker, PlatformKind, Spawner};

use super::about::Libraries;
use super::data::Data;
use super::kept::EngineStore;
use super::preferences::{PreferenceStore as _, Preferences};
use super::settings::Setting;
use super::stored;
use super::view::{self, Load};
use crate::components::chip::Status;
use crate::components::feedback;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

/// The colors the start screen draws itself, on the workspace's background (UX-064).
pub const INKS: &[Ink] = &[NAME, VERSION];
/// The product's name.
const NAME: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// The version under it.
const VERSION: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);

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
    /// The engine the screens send their commands to.
    pub engine: Engine,
    /// Runs the interface's own waits off the interface thread: the file picker.
    pub spawner: Arc<dyn Spawner>,
    /// Where the user chooses files, where the platform has a picker.
    pub files: Option<Arc<dyn FilePicker>>,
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
    /// The Rust libraries compiled into the app, for About.
    pub libraries: Libraries,
    /// The text of the settings search.
    pub search: String,
    /// About was asked for (from the app menu): Settings shows it at the next frame.
    pub about_requested: bool,
    /// About was opened from the app menu in this frame, which retries what failed in it.
    pub about_opened: bool,
    /// The user pressed "Add connection", which this version cannot do yet.
    pub asked_to_add: bool,
}

impl Screens {
    /// Changes the settings and keeps them.
    pub fn set_preferences(&mut self, preferences: Preferences) {
        if self.preferences != preferences {
            self.preferences = preferences;
            self.store.save(&preferences);
        }
    }

    /// Takes in the store's `state` and what the engine says changed since the last frame.
    pub fn follow_store(&mut self, state: &StoreState, changes: &Changes) {
        let previous = self.store.state().clone();
        if let Some(preferences) = self.store.follow(state, changes) {
            self.preferences = preferences;
        }
        if self.data.follow(state, changes, &previous) {
            self.erased = true;
            self.drafts.clear();
        }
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
            && super::data::revoke_notice(ui, &page)
        {
            self.data.revoke = None;
        }
        let state = self.store.state().clone();
        let asked = stored::banner(ui, &state, !on_settings && stored::notice(&state).is_some());
        if asked.retry {
            self.try_store_again();
        }
        asked.open_data
    }

    /// The start screen: the product, its version, and the empty state that leads to adding a
    /// connection (UX-160).
    pub fn start(&mut self, ui: &mut Ui) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        ui.vertical_centered(|ui| {
            ui.add_space(space::L);
            ui.label(
                RichText::new(super::product_name())
                    .text_style(Type::Display.style())
                    .color(NAME.color(&palette)),
            );
            if let Some(info) = self.info.ready() {
                ui.label(
                    RichText::new(tr!("Version {version}", version = info.version))
                        .text_style(Type::Small.style())
                        .color(VERSION.color(&palette)),
                );
            }
        });
        ui.add_space(space::L);
        if self.platform == PlatformKind::Web {
            feedback::banner(ui, Status::Info, &super::page::accessibility_notice(), None);
            ui.add_space(space::L);
        }
        if view::empty(
            ui,
            Icon::Database,
            &tr!("No connections yet"),
            &tr!(
                "Connect to a Firebase project or to the emulators on this machine to browse \
                 and edit its data."
            ),
            &tr!("Add connection"),
        ) {
            self.asked_to_add = true;
        }
        if self.asked_to_add {
            feedback::banner(
                ui,
                Status::Info,
                &tr!("Adding a connection is not available in this preview yet."),
                None,
            );
        }
    }

    /// The navigator: the resources of the selected service, once there is a connection.
    pub fn navigator(&mut self, ui: &mut Ui) {
        view::nothing_yet(
            ui,
            Icon::Folder,
            &tr!("Nothing to browse yet"),
            &tr!(
                "The collections, users, files and data of a connection appear here once you \
                 add one."
            ),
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

    /// What the status bar says: with no connection, only that, and while the store has been
    /// opening for a moment, that it is.
    #[must_use]
    pub fn status(&self) -> String {
        if self.opening_shown {
            tr!("No connection · Opening your saved data")
        } else {
            tr!("No connection")
        }
    }

    /// The Settings screen, with About among its sections.
    pub fn settings(&mut self, ui: &mut Ui) {
        super::settings::show(ui, self);
    }
}
