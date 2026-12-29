//! Connecting to the Firebase emulators: which, at which addresses, and the warning before a
//! connection that is not encrypted (CON-030 to CON-036).
//!
//! Taken from `firecraft-ui`'s `app/add/emulator.rs`, without what draws.

use firecraft_engine::Invocation;
use firecraft_engine::commands::connections::{
    AddEmulator, AddEmulatorOutput, AddEmulatorParams, CheckEmulatorAddresses, CheckEmulatorOutput,
};
use firecraft_engine::connections::view::ServiceName;
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::PlatformKind;

use super::Field;
use crate::app::add::emulator::{
    DEFAULTS, Prefill, SERVICES, address_refusal, fact_service, web_hosts,
};
use crate::app::add::{Form, words};
use crate::app::emulators::address_text;
use crate::app::following::ended;
use crate::app::front::Front;
use crate::app::view::{self, ErrorReport};
use crate::wire;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Form,
    /// An address is not encrypted, which has to be accepted.
    Warn,
    Running,
    Result,
}

/// One emulator in the form.
struct Row {
    service: ServiceName,
    on: bool,
    address: String,
}

/// See the module documentation.
pub struct Flow {
    stage: Stage,
    /// Whether emulators were looked for, or came with the dialog.
    looked: bool,
    rows: Vec<Row>,
    adding: Option<Invocation<AddEmulatorOutput>>,
    added: Option<Box<AddEmulatorOutput>>,
    problem: Option<ErrorReport>,
    checking: Option<Invocation<CheckEmulatorOutput>>,
    /// What `check` is about.
    checked_for: Option<AddEmulatorParams>,
    check: Option<CheckEmulatorOutput>,
    /// Whether **Add and test** was chosen while the addresses were checked.
    add_asked: bool,
}

impl Flow {
    pub(super) fn new(prefill: Option<Prefill>) -> Self {
        let mut flow = Self {
            stage: Stage::Form,
            looked: prefill.is_some(),
            rows: SERVICES
                .into_iter()
                .zip(DEFAULTS)
                .map(|(service, address)| Row {
                    service,
                    on: prefill.is_none(),
                    address: address.to_owned(),
                })
                .collect(),
            adding: None,
            added: None,
            problem: None,
            checking: None,
            checked_for: None,
            check: None,
            add_asked: false,
        };
        for (service, address) in prefill.unwrap_or_default().addresses {
            flow.use_address(service, address);
        }
        flow
    }

    #[must_use]
    pub const fn stage(&self) -> Stage {
        self.stage
    }

    #[must_use]
    pub const fn problem(&self) -> Option<&ErrorReport> {
        self.problem.as_ref()
    }

    /// The connection that was saved, with its test.
    #[must_use]
    pub fn added(&self) -> Option<&AddEmulatorOutput> {
        self.added.as_deref()
    }

    pub(super) fn asks(&self) -> Vec<Field> {
        if self.stage != Stage::Form {
            return Vec::new();
        }
        [Field::Project, Field::Name]
            .into_iter()
            .chain(SERVICES.map(Field::Address))
            .collect()
    }

    fn row(&self, service: ServiceName) -> Option<&Row> {
        self.rows.iter().find(|row| row.service == service)
    }

    fn row_mut(&mut self, service: ServiceName) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.service == service)
    }

    #[must_use]
    pub fn is_on(&self, service: ServiceName) -> bool {
        self.row(service).is_some_and(|row| row.on)
    }

    pub fn turn(&mut self, service: ServiceName, on: bool) {
        if let Some(row) = self.row_mut(service) {
            row.on = on;
        }
    }

    pub(super) fn address(&self, service: ServiceName) -> &str {
        self.row(service).map_or("", |row| &row.address)
    }

    pub(super) fn set_address(&mut self, service: ServiceName, address: String) {
        if let Some(row) = self.row_mut(service) {
            row.address = address;
        }
    }

    /// Uses the emulator found at `address`.
    pub fn use_address(&mut self, service: ServiceName, address: String) {
        self.turn(service, true);
        self.set_address(service, address);
    }

    pub(super) fn saved(&self) -> Option<String> {
        self.added()
            .and_then(|added| added.connection.as_ref())
            .map(|connection| connection.id.clone())
    }

    pub(super) fn end(&mut self) {
        if let Some(adding) = self.adding.take() {
            adding.cancel();
        }
        if let Some(checking) = self.checking.take() {
            checking.cancel();
        }
    }

    pub(super) fn follow(&mut self, form: &Form, front: &mut Front) {
        if !self.looked {
            self.looked = true;
            // A page asks the user first: the browser may ask whether it may look.
            if front.platform == PlatformKind::Desktop {
                front.emulators.discovery.start(&front.engine);
            }
        }
        self.follow_check(form, front);
        let Some(result) = self.adding.as_mut().and_then(ended) else {
            return;
        };
        self.adding = None;
        self.stage = Stage::Form;
        match result {
            Ok(output) => match &output.not_saved {
                Some(not_saved) => {
                    self.problem = Some(view::said(tr!(
                        "Nothing was saved: these emulators run for the project {found}, not \
                         {typed}. Leave the project ID empty to use {found}, or start the \
                         emulators for {typed}.",
                        found = not_saved.project.shown.as_str(),
                        typed = form.project.trim()
                    )));
                }
                None => {
                    self.added = Some(Box::new(output));
                    self.stage = Stage::Result;
                }
            },
            Err(error) => self.problem = Some(view::stated(&error, refusal(&error))),
        }
    }

    /// Has the engine check the addresses whenever they change. It sends nothing to them.
    fn follow_check(&mut self, form: &Form, front: &Front) {
        if let Some(result) = self.checking.as_mut().and_then(ended) {
            self.checking = None;
            self.check = result.ok();
            if std::mem::take(&mut self.add_asked) && self.stage == Stage::Form {
                self.decide(form, front);
            }
        }
        let params = self.params(form);
        if self.stage != Stage::Form || self.checked_for.as_ref() == Some(&params) {
            return;
        }
        if let Some(checking) = self.checking.take() {
            checking.cancel();
        }
        self.check = None;
        self.checking = Some(front.engine.call::<CheckEmulatorAddresses>(params.clone()));
        self.checked_for = Some(params);
    }

    /// What the check says of the form as it is now.
    #[must_use]
    pub fn checked(&self, form: &Form) -> Option<&CheckEmulatorOutput> {
        let current =
            self.checking.is_none() && self.checked_for.as_ref() == Some(&self.params(form));
        self.check.as_ref().filter(|_| current)
    }

    /// Why the address of `service` cannot be used.
    #[must_use]
    pub fn address_error(&self, service: ServiceName, form: &Form) -> Option<String> {
        self.checked(form)?
            .addresses
            .iter()
            .find(|checked| checked.service == service)
            .and_then(address_refusal)
    }

    /// The addresses that are reached without encryption over a network.
    #[must_use]
    pub fn unencrypted(&self, form: &Form) -> Vec<String> {
        self.checked(form)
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

    /// Why **Add and test** cannot be used yet.
    #[must_use]
    pub fn missing(&self) -> Option<String> {
        let mut chosen = self.rows.iter().filter(|row| row.on).peekable();
        if chosen.peek().is_none() {
            Some(tr!("Choose at least one emulator first."))
        } else {
            chosen
                .any(|row| row.address.trim().is_empty())
                .then(|| tr!("Type an address for each emulator you chose."))
        }
    }

    /// Adds the connection, after the warning when an address is not encrypted.
    pub fn add(&mut self, form: &Form, front: &Front) {
        if self.stage != Stage::Form || self.missing().is_some() {
            return;
        }
        if self.checked(form).is_some() || self.checking.is_none() {
            self.decide(form, front);
        } else {
            self.add_asked = true;
        }
    }

    fn decide(&mut self, form: &Form, front: &Front) {
        self.problem = None;
        if self.unencrypted(form).is_empty() {
            self.send(form, front);
        } else {
            self.stage = Stage::Warn;
        }
    }

    /// Adds it although it is not encrypted.
    pub fn accept(&mut self, form: &Form, front: &Front) {
        if self.stage == Stage::Warn {
            self.send(form, front);
        }
    }

    pub fn back(&mut self) {
        if self.stage == Stage::Warn {
            self.stage = Stage::Form;
        }
    }

    fn send(&mut self, form: &Form, front: &Front) {
        self.adding = Some(front.engine.call::<AddEmulator>(self.params(form)));
        self.stage = Stage::Running;
    }

    fn params(&self, form: &Form) -> AddEmulatorParams {
        let mut params = AddEmulatorParams {
            project_id: form.project(),
            name: form.name(),
            environment: None,
            read_only: form.read_only,
            ..AddEmulatorParams::default()
        };
        for row in self.rows.iter().filter(|row| row.on) {
            let slot = match row.service {
                ServiceName::Firestore => &mut params.firestore,
                ServiceName::Authentication => &mut params.authentication,
                ServiceName::RealtimeDatabase => &mut params.realtime_database,
                ServiceName::CloudStorage => &mut params.cloud_storage,
            };
            *slot = Some(row.address.trim().to_owned());
        }
        params
    }
}

fn refusal(error: &Error) -> String {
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
    if code == wire!("connections.setting_invalid") && words::text_refusal(error).is_none() {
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
