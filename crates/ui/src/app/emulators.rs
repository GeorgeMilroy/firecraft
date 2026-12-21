//! The Firebase emulators outside Add connection (CON-030, CON-034, CON-035, CON-122, CON-123,
//! CON-127, SEC-022): the emulators discovery found, listed on Home with **Add** and **Find
//! emulators again**; each emulator of an emulator connection, running or stopped, in its
//! overview; the rows of an emulator connection's test; and the "not encrypted" marker.
//!
//! What was found is what `connections.list` gives (`found_emulators`): the desktop app's run at
//! start and every later run land there, and the engine says when it changed. A run started here
//! (`connections.discover_emulators`) can be cancelled, and adds nothing: only **Add** leads to
//! Add connection, prefilled.

use egui::{RichText, Ui};
use firecraft_engine::commands::connections::{DiscoverEmulators, DiscoverOutput, DiscoverParams};
use firecraft_engine::connections::emulators::{
    AddressView, EmulatorOutcome, EmulatorReport, EmulatorView, FoundView, NamedEmulator, Running,
};
use firecraft_engine::connections::view::{ConnectionView, MethodName, ServiceName};
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::Category;

use super::action::Action;
use super::add::{Add, Prefill, Start};
use super::kept::ended;
use super::screens::Screens;
use super::shell::Via;
use super::view;
use crate::components::chip::{Status, Tone, chip};
use crate::components::feedback::{self, ErrorReport};
use crate::components::{Button, feedback::spinner};
use crate::fonts::{self, Type};
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

/// The colors drawn here, on the workspace (UX-064).
pub const INKS: &[Ink] = &[TEXT, DETAIL];
/// A heading, a service's name, a sentence.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// An address, a project, what a state means.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);

/// A discovery run started from a screen, and how the last one ended.
#[derive(Default)]
pub(crate) struct Discovery {
    running: Option<Invocation<DiscoverOutput>>,
    last: Option<Ran>,
}

/// How a discovery run ended.
#[derive(Clone, Debug)]
pub(crate) enum Ran {
    Found(Box<DiscoverOutput>),
    Cancelled,
    Failed(ErrorReport),
}

/// What the emulator screens keep between frames.
#[derive(Default)]
pub(crate) struct Emulators {
    pub discovery: Discovery,
    /// The emulator connection whose overview was drawn, and the frame it was last drawn in: a
    /// gap means the user came back to it, and its emulators are checked again (CON-034).
    seen: Option<(String, u64)>,
}

impl Emulators {
    /// Takes in a discovery run that has ended.
    pub(crate) fn follow(&mut self) {
        if let Some(running) = &mut self.discovery.running
            && let Some(result) = ended(running)
        {
            self.discovery.running = None;
            self.discovery.last = Some(match result {
                Ok(output) => Ran::Found(Box::new(output)),
                Err(error) if error.category() == Category::Cancelled => Ran::Cancelled,
                Err(error) => Ran::Failed(view::report(
                    &error,
                    &tr!("Looking for emulators did not finish."),
                )),
            });
        }
    }
}

impl Discovery {
    /// Starts a run, unless one runs (CON-030): it asks the Emulator Hub, the locator files and
    /// the emulators' own ports, and adds nothing.
    pub(crate) fn start(&mut self, engine: &Invoker) {
        if self.running.is_some() {
            return;
        }
        self.last = None;
        self.running = Some(engine.call::<DiscoverEmulators>(DiscoverParams { at_start: false }));
    }

    /// Whether a run started here has run or runs, in this session.
    pub(crate) const fn asked(&self) -> bool {
        self.running.is_some() || self.last.is_some()
    }

    /// How the last run ended.
    pub(crate) const fn last(&self) -> Option<&Ran> {
        self.last.as_ref()
    }

    /// Stops the run that goes on, if one does.
    pub(crate) fn stop(&self) {
        if let Some(running) = &self.running {
            running.cancel();
        }
    }

    /// **Find emulators** (or, while a run goes on, that it does and **Stop looking**), and what
    /// the last run found and skipped, in words. `text` and `detail` are the inks of the surface.
    /// Returns the action asked for, which the shell performs (ARC-034).
    pub(crate) fn controls(&self, ui: &mut Ui, text: Ink, detail: Ink) -> Option<(Action, Via)> {
        let palette = *Palette::of(ui.visuals().dark_mode);
        if self.running.is_some() {
            return ui
                .horizontal_wrapped(|ui| {
                    let _ = spinner(ui, &tr!("Looking for emulators on this computer"));
                    let stop = Action::StopFindingEmulators;
                    let button = Button::new(stop.title()).show(ui);
                    button.clicked().then(|| (stop, Via::opened_by(&button)))
                })
                .inner;
        }
        let label = if self.last.is_some() {
            tr!("Find emulators again")
        } else {
            Action::FindEmulators.title()
        };
        let button = Button::new(label)
            .icon(crate::icons::Icon::RefreshCw)
            .show(ui);
        let asked = button
            .clicked()
            .then(|| (Action::FindEmulators, Via::opened_by(&button)));
        match &self.last {
            None => {}
            Some(Ran::Cancelled) => say(
                ui,
                &tr!("Looking for emulators was stopped. What was found before is still listed."),
                text.color(&palette),
            ),
            Some(Ran::Failed(report)) => {
                let _ = feedback::error_panel(ui, report);
            }
            Some(Ran::Found(output)) => {
                for line in summary(output) {
                    say(ui, &line, detail.color(&palette));
                }
            }
        }
        asked
    }
}

/// What a run found and what it skipped, one sentence each (CON-030, CON-119).
pub(crate) fn summary(output: &DiscoverOutput) -> Vec<String> {
    let mut lines = vec![tr!(
        one: "This run found {count} running emulator.",
        other: "This run found {count} running emulators.",
        count = output.emulators.len(),
    )];
    if output.probed {
        lines.push(tr!(
            "No Emulator Hub answered, so each emulator was asked at its default port."
        ));
    }
    if output.other_emulators > 0 {
        lines.push(tr!(
            one: "{count} emulator of another kind, such as Functions or Hosting, was skipped: FireCraft does not connect to it.",
            other: "{count} emulators of other kinds, such as Functions or Hosting, were skipped: FireCraft does not connect to them.",
            count = output.other_emulators,
        ));
    }
    if output.dropped_hosts > 0 {
        lines.push(tr!(
            one: "{count} address was skipped: it names another computer that you have not added, or is not of the documented form.",
            other: "{count} addresses were skipped: they name another computer that you have not added, or are not of the documented form.",
            count = output.dropped_hosts,
        ));
    }
    if output.unusable_locators > 0 {
        lines.push(tr!(
            one: "{count} locator file was skipped: its name or content is not of the documented form.",
            other: "{count} locator files were skipped: their name or content is not of the documented form.",
            count = output.unusable_locators,
        ));
    }
    if output.stale_locators > 0 {
        lines.push(tr!(
            one: "{count} locator file was skipped: no Emulator Hub answers for it, so emulators that have stopped left it behind.",
            other: "{count} locator files were skipped: no Emulator Hub answers for them, so emulators that have stopped left them behind.",
            count = output.stale_locators,
        ));
    }
    if output.locators_unread {
        lines.push(tr!(
            "The emulators' locator files could not be read, so only the Emulator Hub port was \
             asked."
        ));
    }
    lines
}

/// Whether a run reached the Firestore emulator but neither an Emulator Hub nor the Realtime
/// Database emulator (CON-030). The hub and the Realtime Database emulator do not grant the
/// private network on a preflight, and the Firestore emulator does (KC-022, KC-318), so on the
/// web a browser that requires that grant would show exactly this. Which browsers require it is
/// not known yet (KC-306), and they may as well not run: the web app says what it found and what
/// may be the cause, nothing more.
pub(crate) fn hub_and_database_unreached(output: &DiscoverOutput) -> bool {
    let found = |service: ServiceName| {
        output
            .emulators
            .iter()
            .any(|emulator| emulator.service == service)
    };
    output.hubs == 0 && found(ServiceName::Firestore) && !found(ServiceName::RealtimeDatabase)
}

/// What to do when discovery found nothing (CON-127).
pub(crate) fn none_found() -> (String, String) {
    (
        tr!("No running emulator found"),
        tr!(
            "Start the emulators in your Firebase project's folder with firebase emulators:start, then choose \
             Find emulators again. If they use other ports than the defaults, set the Emulator \
             Hub port in Settings, or type their addresses."
        ),
    )
}

// ----- words ------------------------------------------------------------------------------------

/// A service's name.
pub(crate) fn service_name(service: ServiceName) -> String {
    match service {
        ServiceName::Firestore => tr!("Cloud Firestore"),
        ServiceName::Authentication => tr!("Authentication"),
        ServiceName::CloudStorage => tr!("Cloud Storage"),
        ServiceName::RealtimeDatabase => tr!("Realtime Database"),
    }
}

/// An address as the user reads and types it: always with its scheme (CON-122).
pub(crate) fn address_text(address: &AddressView) -> String {
    format!("{}://{}:{}", address.scheme, address.host, address.port)
}

/// An address as Add connection prefills it: with its scheme only when it is `https`.
pub(crate) fn typed_address(address: &AddressView) -> String {
    if address.scheme == crate::wire!("https") {
        address_text(address)
    } else {
        format!("{}:{}", address.host, address.port)
    }
}

/// The warning of CON-035 and SEC-022, naming the addresses.
pub(crate) fn not_encrypted_warning(addresses: &str) -> String {
    tr!(
        "Not encrypted: requests to {addresses} travel over the network in clear. Anyone on that \
         network can read and change them, the emulators' admin token included. Use this only on \
         a network you trust, or put the emulators behind a TLS proxy and use https.",
        addresses = addresses
    )
}

/// Whether any emulator of `view` is reached without encryption on another machine (SEC-022).
pub(crate) fn not_encrypted(view: &ConnectionView) -> bool {
    view.emulators
        .iter()
        .any(|emulator| emulator.address.not_encrypted)
}

/// The persistent marker of a connection whose traffic is not encrypted (CON-035, SEC-022).
pub(crate) fn marker(ui: &mut Ui, view: &ConnectionView) {
    if not_encrypted(view) {
        let _ = chip(
            ui,
            &tr!("Not encrypted"),
            Some(Status::Warning.icon()),
            Tone::Status(Status::Warning),
        );
    }
}

/// Whether an emulator runs, in a word or two, and how serious it is (CON-034).
fn running_word(running: Running) -> (Status, String) {
    match running {
        Running::Running => (Status::Success, tr!("Running")),
        Running::Stopped => (Status::Warning, tr!("Stopped")),
        Running::SomethingElse => (Status::Danger, tr!("Something else answers")),
        Running::Failed => (Status::Warning, tr!("No usable answer")),
        Running::Unknown => (Status::Info, tr!("Not checked yet")),
    }
}

/// What an emulator's state means and what to do (CON-034).
fn running_sentence(emulator: &EmulatorView) -> Option<String> {
    let address = address_text(&emulator.address);
    let service = service_name(emulator.service);
    match emulator.running {
        Running::Running => None,
        Running::Stopped => Some(tr!(
            "Nothing answers at {address}. Start the emulators in your Firebase project's folder \
             with firebase emulators:start; this connection works again as soon as the emulator answers.",
            address = address
        )),
        Running::SomethingElse => Some(tr!(
            "Another program answers at {address}, not the {service} emulator. Check the port in \
             the project's firebase.json, or stop the other program.",
            address = address,
            service = service
        )),
        Running::Failed => Some(tr!(
            "The emulator at {address} gave no usable answer (code {code}). Test again once it \
             has started.",
            address = address,
            code = emulator.code.unwrap_or_default()
        )),
        Running::Unknown => Some(tr!(
            "Not checked in this session: Test again asks it whether it runs."
        )),
    }
}

/// One emulator's result in a connection test (CON-002), in a word or two.
fn outcome_word(outcome: EmulatorOutcome) -> (Status, String) {
    match outcome {
        EmulatorOutcome::Reachable => (Status::Success, tr!("Reachable")),
        EmulatorOutcome::NotRunning => (Status::Warning, tr!("Not running")),
        EmulatorOutcome::SomethingElse => (Status::Danger, tr!("Something else answers")),
        EmulatorOutcome::Failed => (Status::Warning, tr!("Failed")),
    }
}

fn say(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.label(Type::Small.wrapped(text).color(color));
}

fn data(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .text_style(Type::Mono.style())
                .color(color),
        )
        .selectable(true),
    );
}

// ----- the test's report ------------------------------------------------------------------------

/// The emulators of a connection test (CON-002): each as reachable, not running, something else
/// or failed, in words, with its address. `text` and `detail` are the inks of the surface.
pub(crate) fn report(ui: &mut Ui, emulators: &[EmulatorReport], text: Ink, detail: Ink) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    for (index, emulator) in emulators.iter().enumerate() {
        ui.add_space(space::S);
        ui.push_id(index, |ui| {
            let (status, word) = outcome_word(emulator.outcome);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    Type::Body
                        .wrapped(service_name(emulator.service))
                        .color(text.color(&palette)),
                );
                let _ = chip(ui, &word, Some(status.icon()), Tone::Status(status));
            });
            data(ui, &address_text(&emulator.address), detail.color(&palette));
            let sentence = match emulator.outcome {
                EmulatorOutcome::Reachable => None,
                EmulatorOutcome::NotRunning => Some(tr!(
                    "Nothing answers there: the emulator is not running. The connection is saved \
                     all the same, and works once you start it with firebase emulators:start."
                )),
                EmulatorOutcome::SomethingElse => Some(tr!(
                    "Another program answers there, not this emulator. Check the address."
                )),
                EmulatorOutcome::Failed => Some(tr!(
                    "No usable answer: {category}, code {code}.",
                    category = emulator
                        .category
                        .and_then(super::connections::category_of)
                        .map(view::category_name)
                        .unwrap_or_default()
                        .to_lowercase(),
                    code = emulator.code.unwrap_or_default()
                )),
            };
            if let Some(sentence) = sentence {
                say(ui, &sentence, detail.color(&palette));
            }
        });
    }
}

// ----- an emulator connection's overview ---------------------------------------------------------

/// The emulators of an emulator connection in its overview, each running or stopped (CON-034),
/// with the "not encrypted" warning (CON-035). Coming back to the connection checks them again.
pub(crate) fn overview(ui: &mut Ui, screens: &mut Screens, view: &ConnectionView) {
    if view.method != MethodName::Emulator {
        return;
    }
    let palette = *Palette::of(ui.visuals().dark_mode);
    let frame = ui.ctx().cumulative_frame_nr();
    let back = match &screens.emulators.seen {
        Some((id, last)) => *id != view.id || last.saturating_add(1) < frame,
        None => true,
    };
    screens.emulators.seen = Some((view.id.clone(), frame));
    if back && super::connections::usable(view) {
        let engine = screens.engine.clone();
        screens.overview.test(&engine, &view.id);
        ui.ctx().request_repaint();
    }
    ui.add_space(space::M);
    ui.label(
        Type::Body
            .wrapped(tr!("Emulators"))
            .family(fonts::bold())
            .color(TEXT.color(&palette)),
    );
    ui.add_space(space::XS);
    warning(ui, view.emulators.iter().map(|emulator| &emulator.address));
    for (index, emulator) in view.emulators.iter().enumerate() {
        ui.push_id(index, |ui| {
            let (status, word) = running_word(emulator.running);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    Type::Body
                        .wrapped(service_name(emulator.service))
                        .color(TEXT.color(&palette)),
                );
                let _ = chip(ui, &word, Some(status.icon()), Tone::Status(status));
            });
            data(ui, &address_text(&emulator.address), DETAIL.color(&palette));
            if let Some(sentence) = running_sentence(emulator) {
                say(ui, &sentence, DETAIL.color(&palette));
            }
            ui.add_space(space::S);
        });
    }
}

/// The warning of CON-035 and SEC-022 in a banner, naming those of `addresses` reached without
/// encryption on another machine; nothing when there is none.
fn warning<'a>(ui: &mut Ui, addresses: impl Iterator<Item = &'a AddressView>) {
    let unencrypted: Vec<String> = addresses
        .filter(|address| address.not_encrypted)
        .map(address_text)
        .collect();
    if !unencrypted.is_empty() {
        feedback::banner(
            ui,
            Status::Warning,
            &not_encrypted_warning(&unencrypted.join(", ")),
            None,
        );
        ui.add_space(space::S);
    }
}

// ----- the emulators of a connection in a settings file ----------------------------------------

/// The emulators a connection of a settings file names, before it is added (CON-035, LOC-045,
/// SEC-065): each service and its address as the overview lists them, after the warning of an
/// address reached without encryption on another machine when `warn`. `text` and `detail` are
/// the inks of the surface.
pub(crate) fn named(ui: &mut Ui, emulators: &[NamedEmulator], warn: bool, text: Ink, detail: Ink) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    if warn {
        warning(ui, emulators.iter().map(|emulator| &emulator.address));
    }
    for (index, emulator) in emulators.iter().enumerate() {
        ui.push_id(index, |ui| {
            ui.label(
                Type::Body
                    .wrapped(service_name(emulator.service))
                    .color(text.color(&palette)),
            );
            data(ui, &address_text(&emulator.address), detail.color(&palette));
        });
    }
}

// ----- the found emulators on Home -------------------------------------------------------------

/// What Add connection is prefilled with to add `found`: it and the other found emulators that
/// run for the same project.
pub(crate) fn prefill(all: &[FoundView], found: &FoundView) -> Prefill {
    let project = found.project.as_ref().map(|project| project.shown.clone());
    let mut addresses: Vec<(ServiceName, String)> = Vec::new();
    for other in all {
        let same = other.project.as_ref().map(|project| project.shown.clone()) == project;
        let taken = addresses
            .iter()
            .any(|(service, _)| *service == other.service);
        if (same && !taken) || std::ptr::eq(other, found) {
            addresses.retain(|(service, _)| *service != other.service);
            addresses.push((other.service, typed_address(&other.address)));
        }
    }
    Prefill { addresses }
}

/// The emulators found, as a list of their own after the saved connections (CON-030, CON-123).
/// It shows nothing while nothing was found and no run was asked for here, so that Home stays
/// as it was for someone who does not use the emulators.
pub(crate) fn section(ui: &mut Ui, screens: &mut Screens) {
    let found = screens.connections.found().to_vec();
    if found.is_empty() && !screens.emulators.discovery.asked() {
        return;
    }
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.add_space(space::M);
    ui.label(
        Type::Body
            .wrapped(tr!("Emulators found on this computer"))
            .family(fonts::bold())
            .color(TEXT.color(&palette)),
    );
    say(
        ui,
        &tr!("Nothing is added until you choose Add. FireCraft does not keep looking for them."),
        DETAIL.color(&palette),
    );
    ui.add_space(space::XS);
    if let Some(asked) = screens.emulators.discovery.controls(ui, TEXT, DETAIL) {
        screens.asked.push(asked);
    }
    let ran_empty = matches!(screens.emulators.discovery.last(), Some(Ran::Found(_)));
    if found.is_empty() {
        if ran_empty {
            let (title, next) = none_found();
            view::nothing_yet(ui, crate::icons::Icon::Search, &title, &next);
        }
        return;
    }
    let mut chosen = None;
    for (index, emulator) in found.iter().enumerate() {
        ui.add_space(space::S);
        ui.push_id(index, |ui| {
            if found_row(ui, screens, emulator, &palette) {
                chosen = Some(index);
            }
        });
    }
    if let Some(index) = chosen
        && let Some(emulator) = found.get(index)
        && screens.adding.is_none()
    {
        screens.adding = Some(Add::new(Start::Emulator(Some(prefill(&found, emulator)))));
    }
}

/// One found emulator; returns whether its **Add** was chosen.
fn found_row(ui: &mut Ui, screens: &Screens, emulator: &FoundView, palette: &Palette) -> bool {
    let address = address_text(&emulator.address);
    let service = service_name(emulator.service);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            Type::Body
                .wrapped(service.as_str())
                .family(fonts::bold())
                .color(TEXT.color(palette)),
        );
        data(ui, &address, DETAIL.color(palette));
    });
    let project = emulator.project.as_ref().map_or_else(
        || tr!("The project it runs for is not named."),
        |project| {
            tr!(
                "Runs for the project {project}.",
                project = project.shown.as_str()
            )
        },
    );
    say(ui, &project, DETAIL.color(palette));
    if !emulator.connections.is_empty() {
        let names: Vec<String> = emulator
            .connections
            .iter()
            .filter_map(|id| screens.connections.get(id).map(|view| view.name.clone()))
            .collect();
        say(
            ui,
            &tr!("Already reached by {names}.", names = names.join(", ")),
            DETAIL.color(palette),
        );
    }
    let blocked = super::add::store_blocked(screens);
    Button::new(tr!(
        "Add {service} at {address}",
        service = service,
        address = address
    ))
    .disabled_if(blocked)
    .show(ui)
    .clicked()
}
