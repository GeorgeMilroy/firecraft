//! Draws the connections of a settings file in the import dialog of Settings → Data (LOC-040,
//! LOC-041, LOC-045, SEC-065). What the user chose and every sentence are
//! [`firecraft_ui_core::app::importing`]'s.

use egui::Ui;
use firecraft_engine::commands::settings::{Choice, ConnectionImport, ImportOutput};
use firecraft_engine::connections::view::Shown;
use firecraft_i18n::tr;

use super::data::{DIALOG_DATA, DIALOG_TEXT};
use super::emulators;
use crate::components::button::Button;
use crate::components::chip::environment_tag;
use crate::components::choice::{checkbox, radio_group};
use crate::fonts::{self, Type};
use crate::tokens::color::Palette;
use crate::tokens::space;

pub(crate) use firecraft_ui_core::app::importing::*;

/// The section of the dialog that lists the file's connections; `on` is whether the section is
/// chosen.
pub fn section(ui: &mut Ui, review: &ImportOutput, picks: &mut Picks, on: &mut bool) {
    if review.connections.is_empty() {
        return;
    }
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.add_space(space::S);
    let _ = checkbox(
        ui,
        on,
        &tr!(
            one: "Connections: {count} in the file",
            other: "Connections: {count} in the file",
            count = review.connections.len(),
        ),
        false,
        None,
    );
    if !*on {
        return;
    }
    ui.label(
        Type::Small
            .wrapped(tr!(
                "Connections come without their credentials. Choose what to do with each one."
            ))
            .color(DIALOG_DATA.color(&palette)),
    );
    for connection in &review.connections {
        ui.push_id(connection.id.as_str(), |ui| {
            ui.add_space(space::M);
            one(ui, connection, picks, &palette);
        });
    }
}

/// One connection of the file: what it is, the choices it takes, and what the choice made does.
pub fn one(ui: &mut Ui, connection: &ConnectionImport, picks: &mut Picks, palette: &Palette) {
    let name = connection.name.shown.as_str();
    ui.label(
        Type::Body
            .wrapped(name)
            .family(fonts::bold())
            .color(DIALOG_TEXT.color(palette)),
    );
    ui.horizontal_wrapped(|ui| {
        let _ = environment_tag(ui, environment_of(connection.environment));
        ui.label(
            Type::Small
                .wrapped(tr!(
                    "Project {project}, {method}",
                    project = Shown::of(&connection.project_id).shown,
                    method = method_words(connection.method)
                ))
                .color(DIALOG_DATA.color(palette)),
        );
    });
    if let Some(saved) = &connection.saved_name {
        ui.label(
            Type::Small
                .wrapped(tr!(
                    "Already saved here, as {name}.",
                    name = saved.shown.as_str()
                ))
                .color(DIALOG_DATA.color(palette)),
        );
    }
    // A connection not saved here would be added with the file's emulator addresses, which then
    // become emulator hosts the user added (CON-035): each is shown before the choice, with the
    // warning of one reached without encryption. One this platform cannot use is shown too, with
    // why it is left out (SEC-065).
    if connection.saved_name.is_none() {
        emulators::named(
            ui,
            &connection.emulators,
            connection.unusable.is_none(),
            DIALOG_TEXT,
            DIALOG_DATA,
        );
    }
    // A connection this platform cannot use offers no choice: the reason stands where the
    // choices would be, and it is left out (LOC-040).
    if let Some(code) = &connection.unusable {
        ui.label(
            Type::Small
                .wrapped(unusable_words(code))
                .color(DIALOG_TEXT.color(palette)),
        );
        return;
    }
    if let Some(why) = not_replaced(connection) {
        ui.label(Type::Small.wrapped(why).color(DIALOG_TEXT.color(palette)));
    }
    let options: Vec<String> = connection
        .offered
        .iter()
        .copied()
        .map(choice_words)
        .collect();
    let mut selected = picks
        .chosen(&connection.id)
        .and_then(|chosen| {
            connection
                .offered
                .iter()
                .position(|offered| *offered == chosen)
        })
        .unwrap_or(usize::MAX);
    let _ = radio_group(
        ui,
        &tr!("What to do with {name}", name = name),
        &mut selected,
        &options,
        None,
    );
    if let Some(choice) = connection.offered.get(selected).copied() {
        picks.choose(&connection.id, choice);
    }
    let note = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(DIALOG_TEXT.color(palette)));
    };
    match picks.chosen(&connection.id) {
        Some(Choice::Add) => note(ui, needs_words(connection.method)),
        Some(Choice::Copy) => {
            note(
                ui,
                tr!(
                    "The copy gets a new ID and the name {name}.",
                    name = Shown::of(&copy_name(connection)).shown
                ),
            );
            emulators::named(ui, &connection.emulators, true, DIALOG_TEXT, DIALOG_DATA);
            note(ui, needs_words(connection.method));
        }
        Some(Choice::Replace) => replace(ui, connection, picks, palette),
        Some(Choice::Skip) | None => {}
    }
}

/// What a replace changes, difference by difference, with a box to tick under each change that
/// must be confirmed on its own (SEC-065).
pub fn replace(ui: &mut Ui, connection: &ConnectionImport, picks: &mut Picks, palette: &Palette) {
    if connection.differences.is_empty() {
        ui.label(
            Type::Small
                .wrapped(tr!("The saved connection already has the file's values."))
                .color(DIALOG_TEXT.color(palette)),
        );
    }
    for difference in &connection.differences {
        for line in difference_lines(&connection.id, &connection.name.shown, difference) {
            ui.label(
                Type::Small
                    .wrapped(line.words)
                    .color(DIALOG_TEXT.color(palette)),
            );
            if let Some(names) = line.names {
                all_names(ui, &names, picks, palette);
            }
        }
        if let Some(key) = &difference.confirm {
            confirmation(ui, picks, key, &confirmation_words(difference));
        }
    }
    if let Some(key) = &connection.drops_credential {
        confirmation(
            ui,
            picks,
            key,
            &tr!(
                "Drop its link to its credential: the method, project or account changes, so it \
                 asks for its credential again. The credential stays saved."
            ),
        );
    }
}

/// The names that a line has no room for, as far as the user had them shown, and the button that
/// shows more of them (SEC-065).
fn all_names(ui: &mut Ui, names: &Names, picks: &mut Picks, palette: &Palette) {
    for name in names.first(picks.listed(names)) {
        ui.label(Type::Small.wrapped(name).color(DIALOG_DATA.color(palette)));
    }
    ui.push_id(names.key.as_str(), |ui| {
        let more = Button::quiet(picks.list_words(names)).named(picks.list_name(names));
        if ui.horizontal_wrapped(|ui| more.show(ui)).inner.clicked() {
            picks.list_more(&names.key, names.count());
        }
    });
}

/// A box that confirms the change `key`, labelled `words`.
pub fn confirmation(ui: &mut Ui, picks: &mut Picks, key: &str, words: &str) {
    let mut on = picks.is_confirmed(key);
    ui.push_id(key, |ui| {
        let _ = checkbox(ui, &mut on, words, false, None);
    });
    picks.confirm(key, on);
}
