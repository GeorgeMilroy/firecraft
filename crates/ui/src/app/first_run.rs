//! First run (UX-165): what the app shows in place of Home the first time it starts with nothing
//! saved. It says in short what leaves the device, with the whole privacy statement a press
//! away ([`super::privacy`]); that FireCraft does not look for new versions by itself; and how
//! to begin, with the emulators first, as the way to try the app without touching a real
//! project, then **Add project**. It follows the system theme as every screen does, until the
//! user chooses another.
//!
//! It shows while the store, as far as the app can tell, holds nothing: no connection, no
//! signed-in account, and first run not left yet. Whether it was left is the device-local setting
//! `behavior.first_run_completed` of the engine, kept with the other settings so that it lasts
//! across starts, is neither exported nor imported (another device's first run says nothing
//! about this one), and goes with **Erase all data**, which brings first run back (SEC-092).
//! Where nothing can be saved (a copy without a store, the web app until it keeps data, a store
//! that can only be read), leaving lasts for the session.
//!
//! First run is left by any of its actions, by **Skip** and by Escape, and always ends on Home,
//! whose empty state offers the same ways to begin (UX-362). The notices of the store's state
//! stay above it, as they stay above every screen.

use egui::{Align, Key, Layout, Modifiers, Ui};
use firecraft_engine::StoreState;
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::add::{Add, Start};
use super::screens::Screens;
use super::view::Load;
use crate::components::chip::Status;
use crate::components::layout::card;
use crate::components::{Button, feedback};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

/// The colors of first run (UX-064): its title and introduction on the canvas, its sentences on
/// the surface of a card.
pub const INKS: &[Ink] = &[TITLE, INTRODUCTION, TEXT, NOTE];
const TITLE: Ink = Ink::text(Token::Text, &[Token::Canvas]);
const INTRODUCTION: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
const TEXT: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// What a card says further: what an action needs.
const NOTE: Ink = Ink::text(Token::TextSecondary, &[Token::Surface]);

/// What first run keeps between frames.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FirstRun {
    /// First run was left in this session. The setting says so too where it can be saved.
    left: bool,
    /// First run was left by **Skip** or Escape: Home's **Add project** takes the focus.
    focus_home: bool,
    /// The sign-ins on this device were looked for when first run was shown (CON-126).
    looked: bool,
}

impl FirstRun {
    /// First run as it is once left: for a host that shows the app for another purpose.
    pub(crate) const fn left() -> Self {
        Self {
            left: true,
            focus_home: false,
            looked: false,
        }
    }
}

/// How first run was left.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Leave {
    /// **Skip** or Escape: on to Home.
    Skip,
    /// Add connection at its method chooser.
    Add,
    /// Add connection at the emulators method.
    Emulators,
    /// Add connection at the method of a sign-in found on this device (CON-126).
    Suggested(super::suggest::Chosen),
}

/// Whether first run shows now: on Home's place, with nothing saved that the app can see, while
/// it was not left.
pub(crate) fn due(screens: &Screens) -> bool {
    if screens.first_run.left
        || screens.preferences.first_run_completed
        || !screens.store.settled()
        || !screens.accounts.listed().is_empty()
    {
        return false;
    }
    match screens.store.state() {
        // Nothing is saved, or can be: every start is a first one until first run is left.
        StoreState::Absent => true,
        // Only once the store has said what it holds, so that first run never flashes over a
        // list of connections that is still being read.
        StoreState::Ready { .. } | StoreState::ReadOnly { .. } => {
            matches!(
                screens.connections.load(),
                Some(Load::Ready(listed)) if listed.connections.is_empty() && listed.unreadable == 0
            ) && screens.accounts.read()
        }
        // The store is not open: what it holds is not known, and Home says why.
        _ => false,
    }
}

/// The start screen: first run while it is due, Home otherwise.
pub(crate) fn start(ui: &mut Ui, screens: &mut Screens) {
    if due(screens) {
        if let Some(how) = show(ui, screens) {
            leave(screens, how);
            // Home is drawn from the next frame on, where its controls have the places, and so
            // the identities, they keep.
            ui.ctx().request_repaint();
        }
        return;
    }
    super::home::show(ui, screens);
    if core::mem::take(&mut screens.first_run.focus_home)
        && let Some(button) = screens.home.add_button()
    {
        crate::focus::give_back(ui.ctx(), button);
    }
}

/// Leaves first run: it is not shown again, on this device where the setting can be saved.
fn leave(screens: &mut Screens, how: Leave) {
    screens.first_run.left = true;
    screens.first_run.focus_home = matches!(how, Leave::Skip);
    let mut preferences = screens.preferences.clone();
    preferences.first_run_completed = true;
    screens.set_preferences(preferences);
    let start = match how {
        Leave::Skip => return,
        Leave::Add => Start::Methods,
        Leave::Emulators => Start::Emulator(None),
        Leave::Suggested(chosen) => Start::Suggested(chosen),
    };
    if screens.adding.is_none() {
        screens.adding = Some(Add::new(start));
    }
}

/// Draws first run. Returns how it was left in this frame, if it was.
fn show(ui: &mut Ui, screens: &mut Screens) -> Option<Leave> {
    let palette = *Palette::of(ui.visuals().dark_mode);
    // The sign-ins on this device are looked for once, as first run shows (CON-126): by path
    // only, nothing is run or read.
    if !screens.first_run.looked {
        screens.first_run.looked = true;
        let offered = super::suggest::offered(screens);
        screens.suggestions.look(&screens.engine, offered);
    }
    let mut left = None;
    // Escape leaves at once, unless something over first run takes it: a menu, or Add
    // connection, which opens only as first run is left.
    let escaped = screens.adding.is_none()
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    if escaped {
        left = Some(Leave::Skip);
    }
    let blocked = super::home::unchangeable(screens.store.state(), screens.platform);

    // What this web version cannot do, and why nothing can be saved now, stay above first run
    // as the store's notices do.
    if screens.platform == PlatformKind::Web {
        feedback::banner(ui, Status::Info, &super::page::accessibility_notice(), None);
        ui.add_space(space::M);
    }
    if let Some(reason) = &blocked {
        feedback::banner(ui, Status::Info, reason, None);
        ui.add_space(space::M);
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            Type::Title
                .wrapped(tr!("Welcome to FireCraft"))
                .color(TITLE.color(&palette)),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if Button::new(tr!("Skip")).show(ui).clicked() {
                left = Some(Leave::Skip);
            }
        });
    });
    ui.add_space(space::XS);
    ui.label(
        Type::Body
            .wrapped(tr!(
                "FireCraft lets you browse and edit the data of your Firebase projects. Before \
                 you begin, here is what it sends, and the safest way to try it."
            ))
            .color(INTRODUCTION.color(&palette)),
    );
    ui.add_space(space::M);

    card(ui, Some(&tr!("Your privacy")), |ui| {
        ui.set_width(ui.available_width());
        for sentence in super::privacy::short_statement() {
            ui.label(Type::Body.wrapped(sentence).color(TEXT.color(&palette)));
            ui.add_space(space::XS);
        }
        ui.label(
            Type::Body
                .wrapped(super::privacy::release_check_sentence())
                .color(TEXT.color(&palette)),
        );
        ui.add_space(space::S);
        // The whole statement opens here, without leaving first run.
        egui::CollapsingHeader::new(tr!("Read the whole privacy statement"))
            .id_salt(ident!("first-run-privacy-statement"))
            .icon(feedback::disclosure_icon)
            .show(ui, super::privacy::whole);
    });
    ui.add_space(space::M);

    // On the web, before the ways to begin, where production credentials are safer (SEC-074).
    if super::capability::safer_choice_notice(ui, screens.platform) {
        ui.add_space(space::M);
    }
    card(ui, Some(&tr!("Try it with the emulators")), |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            Type::Body
                .wrapped(tr!(
                    "The Firebase emulators run on this computer with data of their own, so \
                     nothing you do in them can change a real project. It is the risk-free way \
                     to try FireCraft."
                ))
                .color(TEXT.color(&palette)),
        );
        ui.add_space(space::XS);
        ui.label(
            Type::Small
                .wrapped(tr!(
                    "To have them, install the Firebase CLI, then start them in a Firebase \
                     project folder with the command firebase emulators:start."
                ))
                .color(NOTE.color(&palette)),
        );
        ui.add_space(space::S);
        let emulators = Button::primary(tr!("Connect to the emulators"))
            .icon(Icon::Database)
            .disabled_if(blocked.clone())
            .show(ui);
        if emulators.clicked() {
            left = Some(Leave::Emulators);
        }
    });
    ui.add_space(space::M);

    // The sign-ins found on this device (CON-126), on desktop, as Add connection offers them.
    card(ui, Some(&tr!("Connect a real project")), |ui| {
        ui.set_width(ui.available_width());
        if let Some(chosen) = super::suggest::show(ui, &screens.suggestions, blocked.as_ref()) {
            left = Some(Leave::Suggested(chosen));
        }
        ui.label(
            Type::Body
                .wrapped(tr!(
                    "Add a Firebase project you work on, with a service account key or another \
                     method that this platform offers."
                ))
                .color(TEXT.color(&palette)),
        );
        ui.add_space(space::S);
        let add = Button::new(tr!("Add project"))
            .icon(Icon::Plus)
            .disabled_if(blocked.clone())
            .show(ui);
        if add.clicked() {
            left = Some(Leave::Add);
        }
    });
    ui.add_space(space::M);
    ui.label(
        Type::Small
            .wrapped(tr!(
                "Skip, or press Escape, to go to Projects, which offers the same ways to begin. \
                 Settings, Privacy holds the whole privacy statement."
            ))
            .color(INTRODUCTION.color(&palette)),
    );
    left
}
