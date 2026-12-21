//! The overview of the active connection, in the workspace (UX-361, UX-006): its name,
//! project, tag, lock and principal, and for each service the last result of the connection
//! test with its time, and **Test again**.
//!
//! Opening a connection sends no request: the overview shows the last test the engine kept for
//! this run, or that there is none, and only **Test again** runs one (`connections.test`), with
//! a running state and a way to cancel. A connection that is not ready opens on the same
//! overview with its reason and next step in place of the results: this is the persistent
//! notice of a credential that failed, in the connection's own view (UX-006).

use egui::{RichText, Ui};
use firecraft_engine::Invocation;
use firecraft_engine::commands::connections::{Test, TestOutput, TestParams};
use firecraft_engine::connections::google::ServiceName as GrantedService;
use firecraft_engine::connections::view::{
    ConnectionState, ConnectionView, CredentialNeed, LastTest, MethodName, Outcome, RemedyReport,
    ServiceName, ServiceReport,
};
use firecraft_i18n::tr;
use firecraft_model::Category;

use super::add::{Add, Begin, Start};
use super::connections::{self, Connections};
use super::kept::ended;
use super::screens::Screens;
use super::view;
use crate::a11y;
use crate::components::Button;
use crate::components::chip::{Status, Tone, chip, environment_tag};
use crate::components::feedback::{self, ErrorReport};
use crate::components::layout::{Face, key_value_rows};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, space};
use crate::wire;

/// The colors the overview draws (UX-064).
pub const INKS: &[Ink] = &[TITLE, TEXT, DETAIL, MARK];
/// The connection's name.
const TITLE: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// A service's name and a sentence.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// What a service's answer named, and the time of the test.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
/// The lock beside a read-only connection's name.
const MARK: Ink = Ink::graphic(Token::TextSecondary, &[Token::Canvas]);

/// The overview's test, kept between frames.
#[derive(Default)]
pub(crate) struct Overview {
    /// The test running, and the connection it tests.
    testing: Option<(String, Invocation<TestOutput>)>,
    /// A test that ended without a report: why, and of which connection.
    failed: Option<(String, ErrorReport)>,
    /// The connection as its last test returned it, until the listing has caught up.
    fresh: Option<ConnectionView>,
}

impl Overview {
    /// Runs the connection test of `id` (UX-361), unless one is running for it already.
    pub(crate) fn test(&mut self, engine: &firecraft_engine::Invoker, id: &str) {
        if self
            .testing
            .as_ref()
            .is_some_and(|(testing, running)| testing == id && !running.is_ended())
        {
            return;
        }
        if let Some((_, running)) = self.testing.take() {
            running.cancel();
        }
        self.failed = None;
        self.testing = Some((
            id.to_owned(),
            engine.call::<Test>(TestParams {
                connection: id.to_owned(),
            }),
        ));
    }

    /// Whether the test of `id` is running.
    fn running(&self, id: &str) -> bool {
        self.testing
            .as_ref()
            .is_some_and(|(testing, _)| testing == id)
    }

    /// Takes in a test that has ended, and lets go of a connection the listing has caught up
    /// with.
    pub(crate) fn follow(&mut self, connections: &Connections) {
        if let Some((id, running)) = &mut self.testing
            && let Some(result) = ended(running)
        {
            let id = id.clone();
            self.testing = None;
            match result {
                Ok(output) => {
                    self.failed = None;
                    self.fresh = Some(output.connection);
                }
                Err(error) => {
                    let what = tr!("The connection test did not finish.");
                    let mut report = if error.category() == Category::Cancelled {
                        view::cancelled(&what)
                    } else {
                        view::report(&error, &what)
                    };
                    report.next_step = tr!("Choose Test again to run it again.");
                    self.failed = Some((id, report));
                }
            }
        }
        if let Some(fresh) = &self.fresh
            && let Some(listed) = connections.get(&fresh.id)
            && listed.last_test.as_ref().map(|last| last.at)
                >= fresh.last_test.as_ref().map(|last| last.at)
        {
            self.fresh = None;
        }
    }
}

/// The connection `id` as the overview shows it: as its last test returned it, until the
/// listing is as recent.
fn current<'a>(screens: &'a Screens, id: &str) -> Option<&'a ConnectionView> {
    screens
        .overview
        .fresh
        .as_ref()
        .filter(|fresh| fresh.id == id)
        .or_else(|| screens.connections.get(id))
}

/// Draws the overview of the active connection.
pub(crate) fn show(ui: &mut Ui, screens: &mut Screens) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let Some(id) = screens.active.clone() else {
        view::nothing_yet(
            ui,
            Icon::Database,
            &tr!("No connection is open"),
            &tr!("Open a project from Home to see its overview."),
        );
        return;
    };
    let Some(view) = current(screens, &id).cloned() else {
        view::loading(ui, &tr!("Reading the connection"));
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(view.name.as_str())
                .text_style(Type::Title.style())
                .color(TITLE.color(&palette)),
        );
        environment_tag(ui, connections::environment(&view));
        // The colour beside the tag, never in its place (CON-112, SEC-051).
        let _ = super::editing::colour::mark(ui, view.colour);
        super::emulators::marker(ui, &view);
        if view.read_only {
            a11y::icon_label(ui, Icon::Lock, tokens::icon::S, MARK.color(&palette));
            ui.label(
                RichText::new(tr!("Read-only"))
                    .text_style(Type::Small.style())
                    .color(DETAIL.color(&palette)),
            );
        }
        let settings = Button::new(tr!("Connection settings"))
            .icon(Icon::Settings)
            .show(ui);
        if settings.clicked() {
            screens.editing.settings.open(&view, Some(&settings));
        }
    });
    ui.add_space(space::S);
    super::editing::outcome(ui, screens);
    let project = tr!("Project");
    let account = tr!("Account");
    let principal = connections::principal(&view);
    key_value_rows(
        ui,
        [
            (project.as_str(), view.project_id.as_str(), Face::Data),
            (account.as_str(), principal.as_str(), Face::Data),
        ],
    );
    super::emulators::overview(ui, screens, &view);
    ui.add_space(space::L);
    heading(ui, &palette, &tr!("Connection test"));
    if let Some(said) = connections::said(&view) {
        // The reason and the next step, in place of the results (UX-361, UX-006).
        let action = credential_action(&view);
        if feedback::banner(
            ui,
            said.status,
            &tr!(
                "{state}. {next_step}",
                state = said.state,
                next_step = said.next_step
            ),
            action.as_deref(),
        ) && screens.adding.is_none()
        {
            let start = google_start(screens, &view)
                .unwrap_or_else(|| Start::Credential(Box::new(view.clone())));
            screens.adding = Some(Add::new(start));
        }
        ui.add_space(space::S);
        if connections::usable(&view) {
            test_controls(ui, screens, &view);
        }
        return;
    }
    if let Some((failed, report)) = &screens.overview.failed
        && *failed == id
        && !screens.overview.running(&id)
    {
        let _ = feedback::error_panel(ui, report);
        ui.add_space(space::S);
    }
    match &view.last_test {
        Some(last) if !screens.overview.running(&id) => {
            let google = (view.method == MethodName::GoogleSignIn)
                .then_some(view.credential.as_deref())
                .flatten();
            if let Some(service) = results(ui, last, &palette, google.is_some())
                && let Some(account) = google
                && screens.adding.is_none()
            {
                screens.adding = Some(Add::new(Start::Google(Begin::Grant {
                    account: account.to_owned(),
                    service: Some(granted_service(service)),
                })));
            }
        }
        Some(_) => {}
        None => {
            ui.label(
                Type::Body
                    .wrapped(tr!(
                        "Not tested in this session. Opening a connection sends nothing to its \
                         project; Test again asks each service whether it can be reached."
                    ))
                    .color(TEXT.color(&palette)),
            );
            ui.add_space(space::S);
        }
    }
    test_controls(ui, screens, &view);
}

/// The action of a state that a new credential mends, or `None`.
fn credential_action(view: &ConnectionView) -> Option<String> {
    let mended_by_credential = match &view.state {
        ConnectionState::NeedsAttention { .. } | ConnectionState::CredentialNeeded { .. } => true,
        ConnectionState::Unavailable { reason } => *reason == wire!("credential_of_another_kind"),
        ConnectionState::Ready => false,
    };
    if !mended_by_credential || view.method == MethodName::Emulator {
        return None;
    }
    if view.method == MethodName::GoogleSignIn {
        // CON-130, CON-133: the engine names the next step of a Google sign-in.
        return Some(match &view.state {
            ConnectionState::NeedsAttention { next, .. }
                if *next == Some(wire!("supply_client")) =>
            {
                tr!("Supply the client")
            }
            _ => tr!("Sign in again"),
        });
    }
    let paste = view.method == MethodName::PastedToken
        || matches!(
            view.state,
            ConnectionState::CredentialNeeded {
                reason: CredentialNeed::PasteToken
            }
        );
    Some(if paste {
        tr!("Paste token")
    } else {
        tr!("Replace credential")
    })
}

fn heading(ui: &mut Ui, palette: &Palette, text: &str) {
    ui.label(
        Type::Body
            .wrapped(text)
            .family(fonts::bold())
            .color(TEXT.color(palette)),
    );
    ui.add_space(space::XS);
}

/// **Test again**, or while the test runs, that it does and **Cancel**.
fn test_controls(ui: &mut Ui, screens: &mut Screens, view: &ConnectionView) {
    if screens.overview.running(&view.id) {
        ui.horizontal_wrapped(|ui| {
            let _ = feedback::spinner(ui, &tr!("Testing the connection"));
            if Button::new(tr!("Cancel the test")).show(ui).clicked()
                && let Some((_, running)) = &screens.overview.testing
            {
                running.cancel();
            }
        });
        return;
    }
    let reason = (!connections::usable(view))
        .then(|| tr!("It cannot be tested until it has a credential it can use."));
    ui.horizontal_wrapped(|ui| {
        if Button::new(tr!("Test again"))
            .icon(Icon::RefreshCw)
            .disabled_if(reason)
            .show(ui)
            .clicked()
        {
            let engine = screens.engine.clone();
            screens.overview.test(&engine, &view.id);
            ui.ctx().request_repaint();
        }
    });
}

/// The time of a test, in UTC, as `2026-12-21 at 14:03 UTC`.
fn tested_at(last: &LastTest) -> String {
    let civil = last.at.to_civil();
    tr!(
        "Last tested {date} at {time} UTC",
        date = civil.date().to_string(),
        time = format!("{:02}:{:02}", civil.hour, civil.minute)
    )
}

/// What a Google sign-in connection's state leads to: signing in again, or supplying its client
/// again (CON-130, CON-133); `None` for another kind of connection.
fn google_start(screens: &Screens, view: &ConnectionView) -> Option<Start> {
    let account = view.credential.clone()?;
    if view.method != MethodName::GoogleSignIn {
        return None;
    }
    let supply = matches!(
        &view.state,
        ConnectionState::NeedsAttention { next, .. } if *next == Some(wire!("supply_client"))
    );
    Some(Start::Google(match screens.accounts.account(&account) {
        Some(found) if supply => Begin::SupplyClient {
            client: found.client.id.clone(),
        },
        _ => Begin::Again { account },
    }))
}

/// The service a connection test's service needs granted to a Google sign-in (CON-105).
const fn granted_service(service: ServiceName) -> GrantedService {
    match service {
        ServiceName::Firestore => GrantedService::Firestore,
        ServiceName::Authentication => GrantedService::Authentication,
        ServiceName::CloudStorage => GrantedService::StorageBuckets,
        ServiceName::RealtimeDatabase => GrantedService::RealtimeDatabaseInstances,
    }
}

/// The last test's results, one service at a time. Returns the service whose **Grant access**
/// was chosen, offered for a Google sign-in (`grants`) whose test found it not granted.
fn results(ui: &mut Ui, last: &LastTest, palette: &Palette, grants: bool) -> Option<ServiceName> {
    ui.label(
        Type::Small
            .wrapped(tested_at(last))
            .color(DETAIL.color(palette)),
    );
    ui.add_space(space::S);
    let unanswered = !last.test.services.is_empty()
        && last.test.services.iter().all(|service| {
            service.outcome == Outcome::Failed
                && service.category == Some(Category::Network.as_str())
        });
    if unanswered {
        feedback::banner(
            ui,
            Status::Warning,
            &tr!(
                "Nothing answered: no service could be reached over the network. Check the \
                 connection to the internet, then test again."
            ),
            None,
        );
        ui.add_space(space::S);
    } else if last.test.project_unknown {
        feedback::banner(
            ui,
            Status::Danger,
            &tr!(
                "Google does not know this project: every service answered that it was not found."
            ),
            None,
        );
        ui.add_space(space::S);
    }
    let mut grant = None;
    for service in &last.test.services {
        if service_row(ui, service, palette, grants) {
            grant = Some(service.service);
        }
        ui.add_space(space::S);
    }
    grant
}

fn service_name(service: ServiceName) -> String {
    match service {
        ServiceName::Firestore => tr!("Cloud Firestore"),
        ServiceName::Authentication => tr!("Authentication"),
        ServiceName::CloudStorage => tr!("Cloud Storage"),
        ServiceName::RealtimeDatabase => tr!("Realtime Database"),
    }
}

/// One service's result, in columns at every width (CON-002, CON-103): its name; its outcome by
/// text, icon and color; and for a refusal or a failure what the answer named and what to do.
/// In the Compact class the detail goes under the outcome, in its column. Returns whether
/// **Grant access** was chosen, offered for a Google sign-in (`grants`) not granted the service.
fn service_row(ui: &mut Ui, service: &ServiceReport, palette: &Palette, grants: bool) -> bool {
    let (status, outcome) = match service.outcome {
        Outcome::Reachable => (Status::Success, tr!("Reachable")),
        Outcome::ListingWorksDataUnknown => (Status::Info, tr!("Listing works")),
        Outcome::Refused => (Status::Danger, tr!("Refused")),
        Outcome::NotGranted => (Status::Info, tr!("Not granted")),
        Outcome::Failed => (Status::Warning, tr!("Failed")),
    };
    let column = tokens::shape::KEY_COLUMN;
    let compact = ui.available_width() < crate::tokens::breakpoint::MEDIUM;
    let fixed = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        ui.allocate_ui_with_layout(
            egui::Vec2::new(column, 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(column);
                add(ui);
            },
        );
    };
    let mut granted = false;
    ui.horizontal_top(|ui| {
        fixed(ui, &mut |ui| {
            ui.label(
                Type::Body
                    .wrapped(service_name(service.service))
                    .family(fonts::bold())
                    .color(TEXT.color(palette)),
            );
        });
        if compact {
            ui.vertical(|ui| {
                let _ = chip(ui, &outcome, Some(status.icon()), Tone::Status(status));
                granted = details(ui, service, palette, grants);
            });
        } else {
            fixed(ui, &mut |ui| {
                let _ = chip(ui, &outcome, Some(status.icon()), Tone::Status(status));
            });
            ui.vertical(|ui| granted = details(ui, service, palette, grants));
        }
    });
    granted
}

/// What a service's answer named and what to do, and **Grant access** where it is offered.
fn details(ui: &mut Ui, service: &ServiceReport, palette: &Palette, grants: bool) -> bool {
    let detail = |ui: &mut Ui, text: String| {
        ui.label(Type::Small.wrapped(text).color(DETAIL.color(palette)));
    };
    if service.outcome == Outcome::ListingWorksDataUnknown {
        detail(
            ui,
            tr!(
                "Its instances can be listed; whether this credential can read their data is not known."
            ),
        );
    }
    if service.outcome == Outcome::NotGranted {
        detail(ui, connections::not_granted());
    }
    let category = service.category.and_then(connections::category_of);
    if let Some(category) = category {
        let problem = view::category_name(category);
        detail(
            ui,
            match category {
                Category::Network => tr!("{problem}: nothing answered.", problem = problem),
                _ => match service.code {
                    Some(code) => tr!("{problem}, code {code}.", problem = problem, code = code),
                    None => tr!("{problem}.", problem = problem),
                },
            },
        );
    }
    if let Some(permission) = &service.permission {
        detail(
            ui,
            tr!(
                "Missing permission: {permission}",
                permission = permission.shown.as_str()
            ),
        );
    }
    if let Some(api) = &service.api {
        detail(ui, tr!("API: {api}", api = api.shown.as_str()));
    }
    if let Some(remedy) = &service.remedy
        && let Some(sentence) = remedy_sentence(remedy, service)
    {
        detail(ui, sentence);
    }
    grants
        && service.outcome == Outcome::NotGranted
        && Button::new(tr!(
            "Grant access to {service}",
            service = service_name(service.service)
        ))
        .show(ui)
        .clicked()
}

/// What to do about a refusal, in words (CON-103). The full view of the remedy, with its links
/// and the command to copy, belongs to Add connection.
fn remedy_sentence(remedy: &RemedyReport, service: &ServiceReport) -> Option<String> {
    let kind = remedy.kind;
    Some(if kind == wire!("grant_role") {
        tr!(
            "What to do: grant the account the role {role} on this project.",
            role = remedy.role.unwrap_or_default()
        )
    } else if kind == wire!("no_known_role") {
        tr!(
            "What to do: grant the account the missing permission; no predefined role is known \
             to hold only it."
        )
    } else if kind == wire!("name_the_request") {
        tr!(
            "What to do: the answer named no permission. The request refused was {request}.",
            request = service.request.unwrap_or_default()
        )
    } else if kind == wire!("enable_service") {
        tr!("What to do: enable the API for this project.")
    } else if kind == wire!("grant_service_usage_consumer") {
        tr!(
            "What to do: grant the account the role {role} on the quota project.",
            role = remedy.role.unwrap_or_default()
        )
    } else if kind == wire!("grant_scope") {
        tr!("What to do: sign in again and grant the access this needs.")
    } else {
        return None;
    })
}
