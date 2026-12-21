//! The emulators method of Add connection (CON-001, CON-002, CON-030, CON-031, CON-033, CON-035,
//! CON-120, CON-122, CON-127, SEC-022, SEC-051): a project ID and one address per service,
//! prefilled with the default ports or with what discovery found, each service optional; the
//! Local tag shown and never offered as a choice; the warning of an unencrypted host before
//! anything is saved; and the test of each emulator.
//!
//! Opening the method runs discovery once on desktop (`connections.discover_emulators`), which
//! adds nothing; on the web it runs when the user asks, after the page has said that the browser
//! may ask for a permission, and not at all where the browser cannot reach this computer
//! (CON-030). `connections.add_emulator` saves the connection, tagged Local by the engine
//! whatever is sent, then tests each emulator: a stopped emulator is saved too and works once it
//! answers. A project that differs from the one the emulators run for saves nothing, and the
//! answer names it (CON-120).
//!
//! What the user types is read by the engine as it is typed
//! (`connections.check_emulator_addresses`), exactly as adding would read it: the form shows the
//! refusal of an address, the addresses that would not be encrypted, and the project the
//! emulators run for. The interface decides none of it itself (CON-035, CON-122, SEC-022).

use egui::Ui;
use firecraft_engine::Invocation;
use firecraft_engine::commands::connections::{
    AddEmulator, AddEmulatorOutput, AddEmulatorParams, AddressCheck, CheckEmulatorAddresses,
    CheckEmulatorOutput,
};
use firecraft_engine::connections::view::ServiceName;
use firecraft_i18n::tr;
use firecraft_model::{Category, Error};
use firecraft_ports::PlatformKind;

use super::{SECONDARY, TEXT, fact, report, sentence, words};
use crate::app::capability;
use crate::app::emulators::{self, Ran, address_text, service_name, typed_address};
use crate::app::kept::ended;
use crate::app::screens::Screens;
use crate::app::view;
use crate::components::chip::{Environment, Status, environment_tag};
use crate::components::choice::checkbox;
use crate::components::feedback::ErrorReport;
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
    problem: Option<ErrorReport>,
    /// The engine's reading of what is typed, on its way.
    checking: Option<Invocation<CheckEmulatorOutput>>,
    /// The parameters last sent to be read.
    checked_for: Option<AddEmulatorParams>,
    /// The engine's reading of `checked_for`, once it answered.
    check: Option<CheckEmulatorOutput>,
    /// **Add and test** was pressed while the reading was on its way: it goes on once it ends.
    add_asked: bool,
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
            checking: None,
            checked_for: None,
            check: None,
            add_asked: false,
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
        self.added
            .as_ref()
            .and_then(|added| added.connection.as_ref())
            .map(|connection| connection.id.clone())
    }

    /// Stops what runs.
    pub(crate) fn end(&mut self) {
        if let Some(adding) = self.adding.take() {
            adding.cancel();
        }
        if let Some(checking) = self.checking.take() {
            checking.cancel();
        }
    }

    /// Takes in what arrived since the last frame, has what is typed read, and on desktop looks
    /// for emulators when the method opens (CON-030).
    pub(crate) fn follow(&mut self, screens: &mut Screens) {
        if !self.looked {
            self.looked = true;
            // The web looks only when asked: the browser may ask for a permission first, which
            // the page says before (CON-030).
            if screens.platform == PlatformKind::Desktop {
                let engine = screens.engine.clone();
                screens.emulators.discovery.start(&engine);
            }
        }
        self.follow_check(screens);
        if let Some(adding) = &mut self.adding
            && let Some(result) = ended(adding)
        {
            self.adding = None;
            match result {
                Ok(output) => match &output.not_saved {
                    // Nothing was saved: the emulators run for another project (CON-120).
                    Some(not_saved) => {
                        self.stage = Stage::Form;
                        self.problem = Some(view::said(self.differs(&not_saved.project.shown)));
                    }
                    None => {
                        self.added = Some(Box::new(output));
                        self.stage = Stage::Result;
                    }
                },
                Err(error) => {
                    self.stage = Stage::Form;
                    self.problem = Some(view::stated(&error, self.refusal(&error)));
                }
            }
        }
    }

    /// Has the engine read what is typed whenever it changed, one reading at a time: the last
    /// one typed (CON-035, CON-122). The reading saves and sends nothing.
    fn follow_check(&mut self, screens: &Screens) {
        if let Some(checking) = &mut self.checking
            && let Some(result) = ended(checking)
        {
            self.checking = None;
            // A reading that failed leaves nothing to show: adding reads the same and says why.
            self.check = result.ok();
            if core::mem::take(&mut self.add_asked) && self.stage == Stage::Form {
                self.decide(screens);
            }
        }
        if self.stage != Stage::Form {
            return;
        }
        let params = self.params();
        if self.checked_for.as_ref() == Some(&params) {
            return;
        }
        if let Some(checking) = self.checking.take() {
            checking.cancel();
        }
        self.check = None;
        self.checking = Some(
            screens
                .engine
                .call::<CheckEmulatorAddresses>(params.clone()),
        );
        self.checked_for = Some(params);
    }

    /// The engine's reading of what is typed now, once it answered.
    fn current(&self) -> Option<&CheckEmulatorOutput> {
        (self.checking.is_none() && self.checked_for.as_ref() == Some(&self.params()))
            .then_some(self.check.as_ref())
            .flatten()
    }

    /// What **Add and test** does once the engine has read what is typed: the warning first
    /// when an address would not be encrypted (CON-035), adding otherwise.
    fn decide(&mut self, screens: &Screens) {
        if self.unencrypted().is_empty() {
            self.send(screens);
        } else {
            self.problem = None;
            self.stage = Stage::Warn;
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

    /// The chosen addresses the engine read as reached without encryption on another machine
    /// (CON-035, SEC-022), as the engine writes them.
    fn unencrypted(&self) -> Vec<String> {
        self.current()
            .map(|check| {
                check
                    .addresses
                    .iter()
                    .filter_map(|checked| checked.address.as_ref())
                    .filter(|address| address.not_encrypted)
                    .map(address_text)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The parameters of what is typed, as both the reading and adding take them.
    fn params(&self) -> AddEmulatorParams {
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
        params
    }

    /// Sends `connections.add_emulator`; the engine tags the connection Local (CON-033).
    fn send(&mut self, screens: &Screens) {
        let params = self.params();
        self.problem = None;
        self.adding = Some(screens.engine.call::<AddEmulator>(params));
        self.stage = Stage::Running;
    }

    /// That nothing was saved because the emulators run for the project `found` (CON-120).
    fn differs(&self, found: &str) -> String {
        tr!(
            "Nothing was saved: these emulators run for the project {found}, not {typed}. Leave \
             the project ID empty to use {found}, or start the emulators for {typed}.",
            found = found,
            typed = self.project.trim()
        )
    }

    /// Why the engine refused, in words (CON-120, CON-035, CON-031).
    fn refusal(&self, error: &Error) -> String {
        let code = error.code().as_str();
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

    // ----- drawing ----------------------------------------------------------------------------

    pub(crate) fn body(&mut self, ui: &mut Ui, screens: &mut Screens) {
        if let Some(problem) = &self.problem {
            view::banner(ui, Status::Danger, problem);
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
        // Why the engine refuses each address typed, in the order of the services.
        let refused: Vec<Option<String>> = SERVICES
            .iter()
            .map(|service| {
                self.current().and_then(|check| {
                    check
                        .addresses
                        .iter()
                        .find(|checked| checked.service == *service)
                        .and_then(address_refusal)
                })
            })
            .collect();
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
                        field.error(refused.get(index).cloned().flatten())
                    } else {
                        field.disabled(tr!("Choose {service} to use it.", service = name.as_str()))
                    };
                    let _ = field.show(ui);
                }
            });
            ui.add_space(space::XS);
        }
        // What the engine read: the addresses that would not be encrypted, and the project the
        // emulators run for (CON-035, CON-120, SEC-022).
        let unencrypted = self.unencrypted();
        if !unencrypted.is_empty() {
            feedback::banner(
                ui,
                Status::Warning,
                &emulators::not_encrypted_warning(&unencrypted.join(", ")),
                None,
            );
            ui.add_space(space::S);
        }
        if let Some(found) = self.current().and_then(|check| check.project.clone()) {
            let differs = self.current().is_some_and(|check| check.project_differs);
            if differs {
                feedback::banner(
                    ui,
                    Status::Warning,
                    &tr!(
                        "These emulators run for the project {found}, not {typed}: adding saves \
                         nothing. Leave the project ID empty to use {found}, or start the \
                         emulators for {typed}.",
                        found = found.shown.as_str(),
                        typed = self.project.trim()
                    ),
                    None,
                );
            } else {
                fact(ui, &tr!("The emulators run for the project"), &found.shown);
            }
            ui.add_space(space::S);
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
        if screens.platform == PlatformKind::Web {
            // A browser that cannot reach this computer from this page is not asked to (CON-030).
            let reaches = screens
                .browser
                .is_none_or(|(browser, secure)| capability::can_reach_loopback(browser, secure));
            if !reaches {
                feedback::banner(
                    ui,
                    Status::Info,
                    &capability::loopback_blocked_notice(),
                    None,
                );
                return;
            }
            // Before the first run, what the browser may ask (CON-030).
            if !screens.emulators.discovery.asked() {
                feedback::banner(ui, Status::Info, &capability::local_network_notice(), None);
                ui.add_space(space::XS);
            }
        }
        if let Some(asked) = screens.emulators.discovery.controls(ui, TEXT, SECONDARY) {
            screens.asked.push(asked);
        }
        // On the web, the emulators that do not grant the private network on a preflight may
        // be out of this page's reach while the Firestore emulator is not (CON-030, KC-318).
        if screens.platform == PlatformKind::Web
            && let Some(Ran::Found(output)) = screens.emulators.discovery.last()
            && emulators::hub_and_database_unreached(output)
        {
            ui.add_space(space::XS);
            feedback::banner(
                ui,
                Status::Info,
                &capability::hub_and_database_unreached_notice(),
                None,
            );
            ui.add_space(space::XS);
        }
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
        let (Some(connection), Some(test)) = (&added.connection, &added.test) else {
            return;
        };
        let palette = *Palette::of(ui.visuals().dark_mode);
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
            test,
            &tr!("Emulator"),
            &connection.project_id,
            crate::app::overview::formatting(screens),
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
                    // An unencrypted host is added only explicitly, after its warning (CON-035),
                    // as the engine reads the addresses; while it reads them, adding waits.
                    if self.current().is_some() || self.checking.is_none() {
                        self.decide(screens);
                    } else {
                        self.add_asked = true;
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

/// Why the engine refuses the address of `checked`, in words, or `None` when it reads it
/// (CON-031, CON-035, CON-122).
fn address_refusal(checked: &AddressCheck) -> Option<String> {
    let refused = checked.refused.as_ref()?;
    if refused.code == wire!("egress.emulator_hosts_fixed") {
        return Some(web_hosts());
    }
    let category = Category::ALL
        .into_iter()
        .find(|category| category.as_str() == refused.category)
        .unwrap_or(Category::InvalidInput);
    let reason = tr!(
        "The address of {service} cannot be used ({failure}). Write it as host:port, such as \
         127.0.0.1:8080, or as https://host:port for an emulator behind a TLS proxy.",
        service = service_name(checked.service),
        failure = tr!(
            "{problem}, code {code}",
            problem = view::category_name(category).to_lowercase(),
            code = refused.code
        )
    );
    Some(match refused.column {
        Some(column) => tr!(
            "{reason} The problem is at character {column}.",
            reason = reason,
            column = column
        ),
        None => reason,
    })
}
