//! What the regions hold in M0: the start screen in the workspace, Settings with About, and the
//! empty navigator and inspector, which say what will appear in them. Nothing here stands in for
//! a feature that does not exist yet: a control that cannot work says so.

use egui::{RichText, Ui};
use firecraft_engine::commands::AppInfoOutput;
use firecraft_i18n::tr;
use firecraft_ports::{CapabilityReport, PlatformKind};

use super::about::Libraries;
use super::preferences::{PreferenceStore, Preferences};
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
    pub store: Box<dyn PreferenceStore>,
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

    /// What the status bar says: with no connection, only that.
    #[must_use]
    pub fn status(&self) -> String {
        tr!("No connection")
    }

    /// The Settings screen, with About among its sections.
    pub fn settings(&mut self, ui: &mut Ui) {
        super::settings::show(ui, self);
    }
}
