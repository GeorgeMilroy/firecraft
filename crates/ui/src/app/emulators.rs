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
use firecraft_engine::connections::emulators::{
    AddressView, EmulatorOutcome, EmulatorReport, FoundView, NamedEmulator,
};
use firecraft_engine::connections::view::{ConnectionView, MethodName, ServiceName};
use firecraft_i18n::tr;

use super::action::Action;
use super::add::{Add, Prefill, Start};
use super::connections;
use super::screens::Screens;
use super::shell::Via;
use super::view;
use crate::components::chip::{Status, Tone, chip};
use crate::components::feedback::{self};
use crate::components::{Button, feedback::spinner};
use crate::fonts::{self, Type};
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

pub(crate) use firecraft_ui_core::app::emulators::*;

/// The colors drawn here, on the workspace (UX-064).
pub const INKS: &[Ink] = &[TEXT, DETAIL];
/// A heading, a service's name, a sentence.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// An address, a project, what a state means.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);

// ----- words ------------------------------------------------------------------------------------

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
    if let Some(asked) = controls(&screens.emulators.discovery, ui, TEXT, DETAIL) {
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
            &tr!(
                "Already reached by {names}.",
                names = connections::some_of(&names)
            ),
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

/// **Find emulators** (or, while a run goes on, that it does and **Stop looking**), and what
/// the last run found and skipped, in words. `text` and `detail` are the inks of the surface.
/// Returns the action asked for, which the shell performs (ARC-034).
pub fn controls(
    discovery: &Discovery,
    ui: &mut Ui,
    text: Ink,
    detail: Ink,
) -> Option<(Action, Via)> {
    let palette = *Palette::of(ui.visuals().dark_mode);
    if discovery.is_running() {
        return ui
            .horizontal_wrapped(|ui| {
                let _ = spinner(ui, &tr!("Looking for emulators on this computer"));
                let stop = Action::StopFindingEmulators;
                let button = Button::new(stop.title()).show(ui);
                button.clicked().then(|| (stop, Via::opened_by(&button)))
            })
            .inner;
    }
    let label = if discovery.last().is_some() {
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
    match discovery.last() {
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
