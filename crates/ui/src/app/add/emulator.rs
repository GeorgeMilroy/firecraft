//! The emulators method of Add connection (CON-001, CON-002, CON-030, CON-031, CON-033, CON-035,
//! CON-120, CON-122, CON-127, SEC-022, SEC-051): a project ID and one address per service,
//! prefilled with the default ports or with what discovery found, each service optional; the
//! Local tag shown and never offered as a choice; the warning of an unencrypted host before
//! anything is saved; and the test of each emulator.
//!
//! Opening the method runs discovery once (`connections.discover_emulators`), which adds
//! nothing. `connections.add_emulator` saves the connection, tagged Local by the engine whatever
//! is sent, then tests each emulator: a stopped emulator is saved too and works once it answers.

use std::net::{Ipv4Addr, Ipv6Addr};

use egui::Ui;
use firecraft_engine::Invocation;
use firecraft_engine::commands::connections::{AddEmulator, AddEmulatorOutput, AddEmulatorParams};
use firecraft_engine::connections::emulators::FoundView;
use firecraft_engine::connections::view::ServiceName;
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::PlatformKind;

use super::{SECONDARY, TEXT, fact, report, sentence, words};
use crate::app::emulators::{self, Ran, address_text, service_name, typed_address};
use crate::app::kept::ended;
use crate::app::screens::Screens;
use crate::components::chip::{Environment, Status, environment_tag};
use crate::components::choice::checkbox;
use crate::components::{Button, TextField, feedback};
use crate::fonts::{self, Type};
use crate::tokens::color::Palette;
use crate::tokens::space;
use crate::wire;

/// The services, in the order the form lists them.
const SERVICES: [ServiceName; 4] = [
    ServiceName::Firestore,
    ServiceName::Authentication,
    ServiceName::RealtimeDatabase,
    ServiceName::CloudStorage,
];

/// Each service's default address on loopback (KC-017), in the order of [`SERVICES`].
const DEFAULTS: [&str; 4] = [
    "127.0.0.1:8080",
    "127.0.0.1:9099",
    "127.0.0.1:9000",
    "127.0.0.1:9199",
];

/// What Add connection starts with when a found emulator's **Add** was chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Prefill {
    /// The services to use, each with its address as the form shows it.
    pub addresses: Vec<(ServiceName, String)>,
}

/// Why nothing can be added now, from the store's state; `None` when it can.
pub(crate) fn store_blocked(screens: &Screens) -> Option<String> {
    words::store_reason(screens.store.state(), screens.platform)
}

/// Where the method is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// The form.
    Form,
    /// The warning of an unencrypted host, before anything is saved (CON-035).
    Warn,
    /// The engine saves and tests.
    Running,
    /// What the engine answered.
    Result,
}

/// The emulators part of Add connection.
pub(crate) struct Flow {
    stage: Stage,
    /// Whether discovery was asked for when the method opened.
    looked: bool,
    project: String,
    name: String,
    read_only: bool,
    on: [bool; 4],
    addresses: [String; 4],
    adding: Option<Invocation<AddEmulatorOutput>>,
    added: Option<Box<AddEmulatorOutput>>,
    problem: Option<String>,
}

impl Flow {
    /// The form, prefilled with `prefill` or with every service at its default address.
    pub(crate) fn new(prefill: Option<Prefill>) -> Self {
        let mut flow = Self {
            stage: Stage::Form,
            looked: prefill.is_some(),
            project: String::new(),
            name: String::new(),
            read_only: false,
            on: [true; 4],
            addresses: DEFAULTS.map(str::to_owned),
            adding: None,
            added: None,
            problem: None,
        };
        if let Some(prefill) = prefill {
            flow.on = [false; 4];
            for (service, address) in prefill.addresses {
                flow.set(service, address);
            }
        }
        flow
    }

    /// Uses `service` at `address`.
    fn set(&mut self, service: ServiceName, address: String) {
        if let Some(index) = SERVICES.iter().position(|known| *known == service)
            && let (Some(on), Some(text)) = (self.on.get_mut(index), self.addresses.get_mut(index))
        {
            *on = true;
            *text = address;
        }
    }

    /// The ID of the connection saved, once the engine said so.
    pub(crate) fn saved(&self) -> Option<String> {
        self.added.as_ref().map(|added| added.connection.id.clone())
    }

    /// Stops what runs.
    pub(crate) fn end(&mut self) {
        if let Some(adding) = self.adding.take() {
            adding.cancel();
        }
    }

    /// Takes in what arrived since the last frame, and looks for emulators when the method opens
    /// (CON-030).
    pub(crate) fn follow(&mut self, screens: &mut Screens) {
        if !self.looked {
            self.looked = true;
            let engine = screens.engine.clone();
            screens.emulators.discovery.start(&engine);
        }
        if let Some(adding) = &mut self.adding
            && let Some(result) = ended(adding)
        {
            self.adding = None;
            match result {
                Ok(output) => {
                    self.added = Some(Box::new(output));
                    self.stage = Stage::Result;
                }
                Err(error) => {
                    self.stage = Stage::Form;
                    self.problem = Some(self.refusal(&error, screens));
                }
            }
        }
    }

    /// The address typed for each service chosen.
    fn chosen(&self) -> Vec<(ServiceName, String)> {
        SERVICES
            .iter()
            .zip(self.on.iter().zip(self.addresses.iter()))
            .filter(|(_, (on, _))| **on)
            .map(|(service, (_, address))| (*service, address.trim().to_owned()))
            .collect()
    }

    /// The chosen addresses that would be reached without encryption on another machine.
    fn unencrypted(&self) -> Vec<String> {
        self.chosen()
            .into_iter()
            .filter(|(_, address)| reaches_another_machine_in_clear(address))
            .map(|(_, address)| address)
            .collect()
    }

    /// Sends `connections.add_emulator`; the engine tags the connection Local (CON-033).
    fn send(&mut self, screens: &Screens) {
        let mut params = AddEmulatorParams {
            project_id: {
                let project = self.project.trim();
                (!project.is_empty()).then(|| project.to_owned())
            },
            name: {
                let name = self.name.trim();
                (!name.is_empty()).then(|| name.to_owned())
            },
            environment: None,
            read_only: self.read_only,
            ..AddEmulatorParams::default()
        };
        for (service, address) in self.chosen() {
            let slot = match service {
                ServiceName::Firestore => &mut params.firestore,
                ServiceName::Authentication => &mut params.authentication,
                ServiceName::RealtimeDatabase => &mut params.realtime_database,
                ServiceName::CloudStorage => &mut params.cloud_storage,
            };
            *slot = Some(address);
        }
        self.problem = None;
        self.adding = Some(screens.engine.call::<AddEmulator>(params));
        self.stage = Stage::Running;
    }

    /// Why the engine refused, in words (CON-120, CON-035, CON-031).
    fn refusal(&self, error: &Error, screens: &Screens) -> String {
        let code = error.code().as_str();
        if code == wire!("connections.emulator.project_differs") {
            let typed = self.project.trim().to_owned();
            return match self.found_project(screens.connections.found()) {
                Some(found) => tr!(
                    "Nothing was saved: these emulators run for the project {found}, not {typed}. \
                     Leave the project ID empty to use {found}, or start the emulators for \
                     {typed}.",
                    found = found.as_str(),
                    typed = typed.as_str()
                ),
                None => tr!(
                    "Nothing was saved: these emulators run for another project than {typed}, as \
                     the Emulator UI or a locator file names it. Leave the project ID empty to \
                     use theirs.",
                    typed = typed.as_str()
                ),
            };
        }
        if code == wire!("connections.emulator.project_needed") {
            return tr!(
                "Type the project ID: neither the Emulator UI nor a locator file names the project \
                 these emulators run for."
            );
        }
        if code == wire!("connections.emulator.none_given") {
            return tr!("Choose at least one emulator.");
        }
        if code == wire!("egress.emulator_hosts_fixed") {
            return web_hosts();
        }
        if code == wire!("connections.setting_invalid") {
            return tr!("The name cannot be blank: type a name, or leave it empty.");
        }
        if let Some(service) = error
            .fact(wire!("service"))
            .and_then(|value| value.as_text())
        {
            return tr!(
                "The address of {service} cannot be used ({failure}). Write it as host:port, such \
                 as 127.0.0.1:8080, or as https://host:port for an emulator behind a TLS proxy.",
                service = fact_service(service),
                failure = words::failure(error)
            );
        }
        tr!(
            "Nothing was saved: {failure}.",
            failure = words::failure(error)
        )
    }

    /// The project the found emulators at the chosen addresses run for, where one is named.
    fn found_project(&self, found: &[FoundView]) -> Option<String> {
        let chosen = self.chosen();
        found
            .iter()
            .filter(|emulator| {
                chosen.iter().any(|(service, address)| {
                    *service == emulator.service
                        && (*address == typed_address(&emulator.address)
                            || *address == address_text(&emulator.address))
                })
            })
            .find_map(|emulator| emulator.project.as_ref().map(|shown| shown.shown.clone()))
    }

    // ----- drawing ----------------------------------------------------------------------------

    pub(crate) fn body(&mut self, ui: &mut Ui, screens: &mut Screens) {
        if let Some(problem) = self.problem.clone() {
            feedback::banner(ui, Status::Danger, &problem, None);
            ui.add_space(space::S);
        }
        match self.stage {
            Stage::Form => self.form(ui, screens),
            Stage::Warn => {
                feedback::banner(
                    ui,
                    Status::Warning,
                    &emulators::not_encrypted_warning(&self.unencrypted().join(", ")),
                    None,
                );
                ui.add_space(space::S);
                sentence(
                    ui,
                    &tr!(
                        "Nothing is saved yet. Add without encryption saves the connection with a \
                         Not encrypted marker that it keeps wherever it is shown."
                    ),
                );
            }
            Stage::Running => {
                let _ =
                    feedback::spinner(ui, &tr!("Adding the connection and testing each emulator"));
                sentence(
                    ui,
                    &tr!(
                        "The connection is saved first, so that an emulator that is stopped can be \
                         added too; then each emulator is asked whether it runs."
                    ),
                );
            }
            Stage::Result => self.result(ui, screens),
        }
    }

    fn form(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        sentence(
            ui,
            &tr!(
                "Connects to the Firebase emulators. Choose the emulators to use and their \
                 addresses; each is optional."
            ),
        );
        ui.horizontal_wrapped(|ui| {
            let _ = environment_tag(ui, Environment::Local);
            ui.label(
                Type::Small
                    .wrapped(tr!(
                        "An emulator connection is always tagged Local, and the tag cannot be \
                         changed."
                    ))
                    .color(SECONDARY.color(&palette)),
            );
        });
        ui.add_space(space::S);
        self.found(ui, screens);
        ui.add_space(space::S);
        let _ = TextField::new(tr!("Project ID"), &mut self.project)
            .hint(tr!(
                "Leave empty to use the project the emulators run for, which the Emulator UI or a \
                 locator file names. Type it when neither does."
            ))
            .show(ui);
        ui.add_space(space::S);
        for (index, service) in SERVICES.iter().enumerate() {
            let name = service_name(*service);
            ui.push_id(index, |ui| {
                if let (Some(on), Some(address)) =
                    (self.on.get_mut(index), self.addresses.get_mut(index))
                {
                    let _ = checkbox(ui, on, &name, false, None);
                    let field =
                        TextField::new(tr!("{service} address", service = name.as_str()), address);
                    let field = if *on {
                        field
                    } else {
                        field.disabled(tr!("Choose {service} to use it.", service = name.as_str()))
                    };
                    let _ = field.show(ui);
                }
            });
            ui.add_space(space::XS);
        }
        match screens.platform {
            PlatformKind::Desktop => sentence(
                ui,
                &tr!(
                    "An address is host:port. It may name another computer or a container, and \
                     may use https://host:port for an emulator behind a TLS proxy."
                ),
            ),
            PlatformKind::Web => sentence(ui, &web_hosts()),
        }
        let _ = TextField::new(tr!("Name"), &mut self.name)
            .hint(tr!("Leave empty to use the project ID."))
            .show(ui);
        ui.add_space(space::S);
        let _ = checkbox(
            ui,
            &mut self.read_only,
            &tr!("Read-only: refuse every change to this project's data"),
            false,
            None,
        );
    }

    /// What discovery found, with **Use** for each, and **Find emulators** (CON-030, CON-127).
    fn found(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        ui.label(
            Type::Body
                .wrapped(tr!("Emulators found on this computer"))
                .family(fonts::bold())
                .color(TEXT.color(&palette)),
        );
        let engine = screens.engine.clone();
        screens
            .emulators
            .discovery
            .controls(ui, &engine, TEXT, SECONDARY);
        let found = screens.connections.found().to_vec();
        if found.is_empty() {
            if matches!(screens.emulators.discovery.last(), Some(Ran::Found(_))) {
                let (title, next) = emulators::none_found();
                feedback::banner(
                    ui,
                    Status::Info,
                    &tr!("{title}. {next}", title = title, next = next),
                    None,
                );
            }
            return;
        }
        for (index, emulator) in found.iter().enumerate() {
            let address = address_text(&emulator.address);
            let service = service_name(emulator.service);
            let project = emulator
                .project
                .as_ref()
                .map_or_else(|| tr!("project not named"), |project| project.shown.clone());
            ui.push_id(index, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        Type::Small
                            .wrapped(tr!(
                                "{service} at {address}, {project}",
                                service = service.as_str(),
                                address = address.as_str(),
                                project = project.as_str()
                            ))
                            .color(TEXT.color(&palette)),
                    );
                    if Button::quiet(tr!(
                        "Use {service} at {address}",
                        service = service.as_str(),
                        address = address.as_str()
                    ))
                    .show(ui)
                    .clicked()
                    {
                        self.set(emulator.service, typed_address(&emulator.address));
                    }
                });
            });
        }
    }

    fn result(&mut self, ui: &mut Ui, screens: &mut Screens) {
        let Some(added) = self.added.clone() else {
            return;
        };
        let palette = *Palette::of(ui.visuals().dark_mode);
        let connection = &added.connection;
        feedback::banner(
            ui,
            Status::Success,
            &tr!(
                "Connection saved: {name}. It is tagged Local.",
                name = connection.name.as_str()
            ),
            None,
        );
        ui.add_space(space::S);
        fact(ui, &tr!("Project"), &connection.project_id);
        ui.horizontal_wrapped(|ui| {
            let _ = environment_tag(ui, Environment::Local);
            emulators::marker(ui, connection);
            if connection.read_only {
                ui.label(
                    Type::Small
                        .wrapped(tr!("Read-only"))
                        .color(SECONDARY.color(&palette)),
                );
            }
        });
        if !added.not_encrypted.is_empty() {
            let addresses: Vec<String> = connection
                .emulators
                .iter()
                .filter(|emulator| emulator.address.not_encrypted)
                .map(|emulator| address_text(&emulator.address))
                .collect();
            ui.add_space(space::S);
            feedback::banner(
                ui,
                Status::Warning,
                &emulators::not_encrypted_warning(&addresses.join(", ")),
                None,
            );
        }
        ui.add_space(space::S);
        report::show(
            ui,
            &screens.links(),
            &added.test,
            &tr!("Emulator"),
            &connection.project_id,
        );
    }

    /// The actions of the method; returns whether **Done** was pressed.
    pub(crate) fn actions(&mut self, ui: &mut Ui, screens: &mut Screens) -> bool {
        let store = store_blocked(screens);
        match self.stage {
            Stage::Form => {
                let chosen = self.chosen();
                let missing = if chosen.is_empty() {
                    Some(tr!("Choose at least one emulator first."))
                } else if chosen.iter().any(|(_, address)| address.is_empty()) {
                    Some(tr!("Type an address for each emulator you chose."))
                } else {
                    None
                };
                if Button::primary(tr!("Add and test"))
                    .disabled_if(store.or(missing))
                    .show(ui)
                    .clicked()
                {
                    // An unencrypted host is added only explicitly, after its warning (CON-035);
                    // the web build refuses one whatever is sent (SEC-070).
                    if screens.platform == PlatformKind::Desktop && !self.unencrypted().is_empty() {
                        self.problem = None;
                        self.stage = Stage::Warn;
                    } else {
                        self.send(screens);
                    }
                }
            }
            Stage::Warn => {
                if Button::new(tr!("Back")).show(ui).clicked() {
                    self.stage = Stage::Form;
                }
                if Button::danger(tr!("Add without encryption"))
                    .disabled_if(store)
                    .show(ui)
                    .clicked()
                {
                    self.send(screens);
                }
            }
            Stage::Running => {}
            Stage::Result => {
                if Button::primary(tr!("Done")).show(ui).clicked() {
                    return true;
                }
            }
        }
        false
    }
}

/// Why the web build reaches emulators on this computer only (CON-035, SEC-070).
fn web_hosts() -> String {
    tr!(
        "The web version reaches emulators on this computer only, at 127.0.0.1, [::1] or \
         localhost over http: its security policy is fixed when it is built, so it cannot reach \
         another host. The desktop app can."
    )
}

/// A service as the fact `service` of a refused address names it.
fn fact_service(fact: &str) -> String {
    let service = if fact == wire!("firestore") {
        ServiceName::Firestore
    } else if fact == wire!("authentication") {
        ServiceName::Authentication
    } else if fact == wire!("realtime_database") {
        ServiceName::RealtimeDatabase
    } else if fact == wire!("cloud_storage") {
        ServiceName::CloudStorage
    } else {
        return fact.to_owned();
    };
    service_name(service)
}

/// Whether requests to the typed `address` would go in clear to another machine (CON-035,
/// SEC-022): plain HTTP to a host that is not plainly a loopback address. A host that cannot be
/// told is counted as another machine, so that the warning is never left out.
fn reaches_another_machine_in_clear(address: &str) -> bool {
    let (scheme, rest) = address
        .split_once("://")
        .map_or(("", address), |(scheme, rest)| (scheme, rest));
    if scheme.eq_ignore_ascii_case(wire!("https")) {
        return false;
    }
    let host = match rest.strip_prefix('[') {
        Some(inner) => inner.split(']').next().unwrap_or_default(),
        None => rest.rsplit_once(':').map_or(rest, |(host, _)| host),
    };
    let loopback = host.eq_ignore_ascii_case(wire!("localhost"))
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
        || host.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback());
    !loopback
}

#[cfg(test)]
mod tests {
    use super::reaches_another_machine_in_clear as clear;

    #[test]
    fn only_plain_http_to_a_host_that_is_not_plainly_loopback_is_warned_of() {
        firecraft_testkit::covers!("SEC-022");
        for loopback in [
            "127.0.0.1:8080",
            "localhost:8080",
            "http://127.0.0.1:8080",
            "[::1]:9099",
            "127.0.0.2:8080",
        ] {
            assert!(!clear(loopback), "{loopback}");
        }
        for other in [
            "emulators.example.test:8080",
            "http://192.0.2.10:8080",
            "[2001:db8::1]:8080",
            "127.example.test:8080",
        ] {
            assert!(clear(other), "{other}");
        }
        assert!(!clear("https://emulators.example.test:8443"));
    }
}
