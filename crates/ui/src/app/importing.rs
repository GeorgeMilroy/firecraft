//! The connections of a settings file in the import dialog of Settings → Data (LOC-040, LOC-041,
//! LOC-045, SEC-065).
//!
//! Each connection of the file is listed with its name, project, sign-in method and environment
//! tag, and one that would be added with each emulator address it names (CON-035). The user chooses what happens to each: **Add** or **Skip** for one that is not saved here,
//! **Skip**, **Replace** or **Add as a copy** for one that is. Nothing is chosen at first, and
//! the import waits until every listed connection has a choice. A replace lists each difference,
//! and each change that must be confirmed on its own (other emulator hosts, another environment
//! tag, read-only turned on or off, a dropped link to the credential) is a box to tick, in words.
//!
//! A connection comes without its credential: added or copied, it asks for it before it can send
//! a request (LOC-041).

use std::collections::{BTreeMap, BTreeSet};

use egui::Ui;
use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, ConnectionImport, ImportOutput,
};
use firecraft_engine::connections::transfer::{
    Difference, FileEmulator, FileMethod, FileQuotaProject, FileResource, FileResourceSetEntry,
    FileService, FileTag, Member,
};
use firecraft_engine::connections::view::{MethodName, Shown, Tag};
use firecraft_i18n::tr;

use super::data::{DIALOG_DATA, DIALOG_TEXT};
use super::emulators;
use crate::components::chip::{Environment, environment_tag};
use crate::components::choice::{checkbox, radio_group};
use crate::fonts::{self, Type};
use crate::tokens::color::Palette;
use crate::tokens::space;
use crate::wire;

/// What the user chose for the connections of a file, kept while the dialog is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Picks {
    /// The choice for each connection, by ID; none until the user makes one.
    choices: BTreeMap<String, Choice>,
    /// The confirmation keys of the changes the user ticked.
    confirmed: BTreeSet<String>,
}

impl Picks {
    /// The choice made for the connection `id`.
    pub(crate) fn chosen(&self, id: &str) -> Option<Choice> {
        self.choices.get(id).copied()
    }

    /// Chooses `choice` for the connection `id`.
    pub(crate) fn choose(&mut self, id: &str, choice: Choice) {
        self.choices.insert(id.to_owned(), choice);
    }

    /// Ticks or clears the confirmation `key`.
    pub(crate) fn confirm(&mut self, key: &str, on: bool) {
        if on {
            self.confirmed.insert(key.to_owned());
        } else {
            self.confirmed.remove(key);
        }
    }

    /// How many connections of `review` have no choice yet. One this platform cannot use takes
    /// none: it is left out, and says why.
    pub(crate) fn unchosen(&self, review: &ImportOutput) -> usize {
        review
            .connections
            .iter()
            .filter(|connection| {
                connection.unusable.is_none() && self.chosen(&connection.id).is_none()
            })
            .count()
    }

    /// How many changes of the connections chosen to be replaced are still to be confirmed.
    pub(crate) fn unconfirmed(&self, review: &ImportOutput) -> usize {
        self.required(review)
            .filter(|key| !self.confirmed.contains(*key))
            .count()
    }

    /// How many connections the import adds, copies or replaces.
    pub(crate) fn changes(&self, review: &ImportOutput) -> usize {
        review
            .connections
            .iter()
            .filter(|connection| {
                self.chosen(&connection.id)
                    .is_some_and(|choice| choice != Choice::Skip)
            })
            .count()
    }

    /// The choices to send, in the file's order. A copy is named so that it says it is one.
    pub(crate) fn choices(&self, review: &ImportOutput) -> Vec<ConnectionChoice> {
        review
            .connections
            .iter()
            .filter_map(|connection| {
                let choice = self.chosen(&connection.id)?;
                Some(ConnectionChoice {
                    id: connection.id.clone(),
                    choice,
                    name: (choice == Choice::Copy).then(|| copy_name(connection)),
                })
            })
            .collect()
    }

    /// The confirmations to send: those the replaces chosen need and the user ticked.
    pub(crate) fn confirmed(&self, review: &ImportOutput) -> Vec<String> {
        self.required(review)
            .filter(|key| self.confirmed.contains(*key))
            .cloned()
            .collect()
    }

    /// The confirmation keys of every connection chosen to be replaced.
    fn required<'a>(&'a self, review: &'a ImportOutput) -> impl Iterator<Item = &'a String> + 'a {
        review
            .connections
            .iter()
            .filter(|connection| self.chosen(&connection.id) == Some(Choice::Replace))
            .flat_map(required)
    }
}

/// The confirmation keys a replace of `connection` needs.
fn required(connection: &ConnectionImport) -> impl Iterator<Item = &String> {
    connection
        .differences
        .iter()
        .filter_map(|difference| difference.confirm.as_ref())
        .chain(connection.drops_credential.as_ref())
}

/// The name of a copy of `connection`.
fn copy_name(connection: &ConnectionImport) -> String {
    tr!("{name} (copy)", name = connection.name.details.as_str())
}

/// A choice, in words.
fn choice_words(choice: Choice) -> String {
    match choice {
        Choice::Add => tr!("Add"),
        Choice::Skip => tr!("Skip"),
        Choice::Replace => tr!("Replace"),
        Choice::Copy => tr!("Add as a copy"),
    }
}

/// How a connection signs in, in words.
pub(crate) fn method_words(method: MethodName) -> String {
    match method {
        MethodName::ServiceAccountKey => tr!("Service account key"),
        MethodName::Gcloud => tr!("Google Cloud CLI"),
        MethodName::PastedToken => tr!("Pasted access token"),
        MethodName::Emulator => tr!("Emulators"),
        MethodName::GoogleSignIn => tr!("Google sign-in"),
    }
}

const fn method_of(method: FileMethod) -> MethodName {
    match method {
        FileMethod::ServiceAccountKey => MethodName::ServiceAccountKey,
        FileMethod::Gcloud => MethodName::Gcloud,
        FileMethod::PastedToken => MethodName::PastedToken,
        FileMethod::Emulator => MethodName::Emulator,
        FileMethod::GoogleSignIn => MethodName::GoogleSignIn,
    }
}

const fn environment_of(tag: Tag) -> Environment {
    match tag {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

const fn file_environment(tag: FileTag) -> Environment {
    match tag {
        FileTag::Production => Environment::Production,
        FileTag::Staging => Environment::Staging,
        FileTag::Development => Environment::Development,
        FileTag::Local => Environment::Local,
    }
}

fn service_words(service: FileService) -> String {
    match service {
        FileService::Firestore => tr!("Firestore"),
        FileService::Authentication => tr!("Authentication"),
        FileService::RealtimeDatabase => tr!("Realtime Database"),
        FileService::CloudStorage => tr!("Cloud Storage"),
    }
}

/// What a connection added without its credential needs before it can send a request
/// (LOC-041).
fn needs_words(method: MethodName) -> String {
    match method {
        MethodName::ServiceAccountKey => {
            tr!("It comes without its key: give it the key file again before it can be used.")
        }
        MethodName::Gcloud => tr!(
            "It comes without the Google Cloud CLI's location: confirm the location before it \
             can be used."
        ),
        MethodName::PastedToken => {
            tr!("It comes without a token: paste one before it can be used.")
        }
        MethodName::GoogleSignIn => tr!(
            "It comes without its sign-in: supply its OAuth client and sign in before it can be \
             used."
        ),
        MethodName::Emulator => tr!("It needs no credential: emulators take none."),
    }
}

/// Why this platform cannot use a connection of the file, from the code of the check it fails
/// here, in words: it is left out.
fn unusable_words(code: &str) -> String {
    if code == wire!("clients.emulator_address_remote_desktop_only") {
        tr!(
            "This connection uses an emulator on another computer, which a web page cannot \
             reach, so it is left out. The desktop app can import it."
        )
    } else if code == wire!("egress.emulator_hosts_fixed") {
        tr!(
            "This connection uses an emulator on another computer, which this copy of FireCraft \
             does not reach, so it is left out."
        )
    } else {
        tr!(
            "This connection cannot be used here (code {code}), so it is left out.",
            code = code
        )
    }
}

/// A member of a connection, in words.
fn member_words(member: Member) -> String {
    match member {
        Member::Name => tr!("Name"),
        Member::ProjectId => tr!("Project ID"),
        Member::Method => tr!("Sign-in method"),
        Member::Environment => tr!("Environment"),
        Member::ReadOnly => tr!("Read-only"),
        Member::Principal => tr!("Account"),
        Member::PrincipalLabel => tr!("Account label"),
        Member::QuotaProject => tr!("Quota project"),
        Member::Emulators => tr!("Emulator addresses"),
        Member::Group => tr!("Group"),
        Member::Colour => tr!("Colour"),
        Member::Notes => tr!("Notes"),
        Member::DefaultDatabase => tr!("Default database"),
        Member::RequestConcurrency => tr!("Requests at once"),
        Member::ProjectNumber => tr!("Project number"),
        Member::AddedResources => tr!("Resources added by hand"),
        Member::ResourceSet => tr!("Resource set"),
        Member::ReadOnlyResources => tr!("Read-only resources"),
        Member::SkipSingleConfirmation => tr!("Skip of single confirmations"),
        Member::AutomaticCounts => tr!("Automatic counts"),
    }
}

/// One value of a difference in words: the saved one, or the file's. Text from the file is
/// shown cleaned and cut (SEC-128).
fn value_words(difference: &Difference, file: bool) -> String {
    // The saved value, or the file's, read as the member's type.
    macro_rules! read {
        ($kind:ty) => {
            if file {
                difference.file_as::<$kind>()
            } else {
                difference.saved_as::<$kind>()
            }
        };
    }
    let none = tr!("none");
    let text =
        |value: Option<String>| value.map_or_else(|| none.clone(), |raw| Shown::of(&raw).shown);
    match difference.member {
        Member::Method => {
            read!(FileMethod).map_or_else(|| none.clone(), |method| method_words(method_of(method)))
        }
        Member::Environment => {
            read!(FileTag).map_or_else(|| none.clone(), |tag| file_environment(tag).name())
        }
        Member::ReadOnly | Member::SkipSingleConfirmation | Member::AutomaticCounts => {
            match read!(bool) {
                Some(true) => tr!("Yes"),
                Some(false) => tr!("No"),
                None => none.clone(),
            }
        }
        Member::QuotaProject => match read!(FileQuotaProject) {
            Some(FileQuotaProject::ConnectionProject) => tr!("the connection's project"),
            Some(FileQuotaProject::Project { project_id }) => Shown::of(&project_id).shown,
            Some(FileQuotaProject::None) | None => none.clone(),
        },
        Member::Emulators => {
            let emulators = read!(Vec<FileEmulator>).unwrap_or_default();
            if emulators.is_empty() {
                none.clone()
            } else {
                emulators
                    .iter()
                    .map(|emulator| {
                        tr!(
                            "{service} at {address}",
                            service = service_words(emulator.service),
                            address = Shown::of(&emulator.address).shown
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
        Member::Colour | Member::RequestConcurrency => {
            read!(u64).map_or_else(|| none.clone(), |number| number.to_string())
        }
        Member::AddedResources | Member::ReadOnlyResources => {
            let resources = read!(Vec<FileResource>).unwrap_or_default();
            if resources.is_empty() {
                none.clone()
            } else {
                names(resources.iter().map(|resource| resource.name.as_str()))
            }
        }
        Member::ResourceSet => {
            let entries = read!(Vec<FileResourceSetEntry>).unwrap_or_default();
            if entries.is_empty() {
                none.clone()
            } else {
                names(entries.iter().map(|entry| entry.name.as_str()))
            }
        }
        Member::ProjectNumber
        | Member::Name
        | Member::ProjectId
        | Member::Principal
        | Member::PrincipalLabel
        | Member::Group
        | Member::Notes
        | Member::DefaultDatabase => text(read!(String)),
    }
}

/// `names`, each cleaned and cut (SEC-128), in one line.
fn names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names
        .map(|name| Shown::of(name).shown)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The words of the box that confirms the change of `difference` on its own (SEC-065).
fn confirmation_words(difference: &Difference) -> String {
    match difference.member {
        Member::Emulators => tr!(
            "Use the emulator addresses from the file: {addresses}",
            addresses = value_words(difference, true)
        ),
        Member::Environment => tr!(
            "Change its environment from {from} to {to}",
            from = value_words(difference, false),
            to = value_words(difference, true)
        ),
        Member::ReadOnly if difference.file_as::<bool>() == Some(true) => tr!("Make it read-only"),
        Member::ReadOnly => tr!("Let it make changes: it is no longer read-only"),
        _ => tr!(
            "Apply this change to {setting}",
            setting = member_words(difference.member)
        ),
    }
}

/// The import dialog's title for the file `name`: it names what the file holds that the dialog
/// can bring in, settings, connections or both (LOC-040). It follows the file, not the sections
/// ticked, so that it stays the same while the user works in the dialog.
pub(crate) fn title(review: &ImportOutput, name: &str) -> String {
    title_for(
        review.settings_in_file,
        !review.connections.is_empty(),
        name,
    )
}

/// The title for a file that holds settings, connections, both, or (said as settings, the
/// dialog's first section) neither.
fn title_for(settings: bool, connections: bool, name: &str) -> String {
    match (settings, connections) {
        (true, true) => tr!("Import settings and connections from {name}?", name = name),
        (false, true) => tr!("Import connections from {name}?", name = name),
        (_, false) => tr!("Import settings from {name}?", name = name),
    }
}

/// The section of the dialog that lists the file's connections; `on` is whether the section is
/// chosen.
pub(crate) fn section(ui: &mut Ui, review: &ImportOutput, picks: &mut Picks, on: &mut bool) {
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
fn one(ui: &mut Ui, connection: &ConnectionImport, picks: &mut Picks, palette: &Palette) {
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
fn replace(ui: &mut Ui, connection: &ConnectionImport, picks: &mut Picks, palette: &Palette) {
    if connection.differences.is_empty() {
        ui.label(
            Type::Small
                .wrapped(tr!("The saved connection already has the file's values."))
                .color(DIALOG_TEXT.color(palette)),
        );
    }
    for difference in &connection.differences {
        ui.label(
            Type::Small
                .wrapped(tr!(
                    "{setting}: {from} to {to}",
                    setting = member_words(difference.member),
                    from = value_words(difference, false),
                    to = value_words(difference, true)
                ))
                .color(DIALOG_TEXT.color(palette)),
        );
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

/// A box that confirms the change `key`, labelled `words`.
fn confirmation(ui: &mut Ui, picks: &mut Picks, key: &str, words: &str) {
    let mut on = picks.confirmed.contains(key);
    ui.push_id(key, |ui| {
        let _ = checkbox(ui, &mut on, words, false, None);
    });
    picks.confirm(key, on);
}

/// What an applied import did to the connections, in words; `None` when it touched none.
pub(crate) fn outcome(output: &ImportOutput) -> Option<String> {
    let touched = output
        .added
        .saturating_add(output.copied)
        .saturating_add(output.replaced);
    if touched == 0 && output.left_out == 0 {
        return None;
    }
    let mut parts = vec![tr!(
        one: "{count} connection added",
        other: "{count} connections added",
        count = output.added,
    )];
    parts.push(tr!(
        one: "{count} added as a copy",
        other: "{count} added as copies",
        count = output.copied,
    ));
    parts.push(tr!(
        one: "{count} replaced",
        other: "{count} replaced",
        count = output.replaced,
    ));
    parts.push(tr!(
        one: "{count} left out",
        other: "{count} left out",
        count = output.left_out,
    ));
    let mut sentence = tr!("Connections: {list}.", list = parts.join(", "));
    if output.added.saturating_add(output.copied) > 0 {
        sentence.push(' ');
        sentence.push_str(&tr!(
            "Connections added from a file need their credentials before they can be used: Home \
             says what each one needs."
        ));
    }
    Some(sentence)
}

#[cfg(test)]
mod tests {
    use super::title_for;

    #[test]
    fn the_title_names_what_the_file_holds() {
        firecraft_testkit::covers!("LOC-045");
        // The title names the sections of LOC-045 that the file holds; the dialog itself is
        // proved for LOC-040 by the interface tests of Settings, Data.
        assert_eq!(
            title_for(true, false, "laptop.json"),
            "Import settings from laptop.json?"
        );
        assert_eq!(
            title_for(false, true, "laptop.json"),
            "Import connections from laptop.json?"
        );
        assert_eq!(
            title_for(true, true, "laptop.json"),
            "Import settings and connections from laptop.json?"
        );
    }
}
