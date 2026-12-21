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
use firecraft_engine::commands::gcloud::{
    ConfirmPrincipal, ConfirmPrincipalOutput, ConfirmPrincipalParams, SwitchPrincipal,
    SwitchPrincipalOutput, SwitchPrincipalParams,
};
use firecraft_engine::commands::projects::{List, ListOutput, ListParams};
use firecraft_engine::connections::gcloud::NO_SWITCH_OFFERED;
use firecraft_engine::connections::google::ServiceName as GrantedService;
use firecraft_engine::connections::view::{
    ConnectionState, ConnectionView, CredentialNeed, LastTest, MethodName, Outcome, RemedyReport,
    ServiceName, ServiceReport, Shown,
};
use firecraft_i18n::tr;
use firecraft_model::Category;

use super::action::Action;
use super::add::{Begin, Start};
use super::connections::{self, Connections};
use super::kept::ended;
use super::screens::Screens;
use super::shell::Via;
use super::view;
use crate::a11y;
use crate::components::Button;
use crate::components::chip::{Status, Tone, chip, environment_tag};
use crate::components::feedback::{self, ErrorReport};
use crate::components::layout::{Face, key_value_rows};
use crate::components::overlay::{self, Overlay};
use crate::dates;
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, space};
use crate::wire;

/// The colors the overview draws (UX-064).
pub const INKS: &[Ink] = &[TITLE, TEXT, DETAIL, MARK, DIALOG_TEXT];
/// The connection's name.
const TITLE: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// A service's name and a sentence.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Canvas]);
/// What a service's answer named, and the time of the test.
const DETAIL: Ink = Ink::text(Token::TextSecondary, &[Token::Canvas]);
/// The lock beside a read-only connection's name.
const MARK: Ink = Ink::graphic(Token::TextSecondary, &[Token::Canvas]);
/// A sentence of the overview's dialogs, on their raised surface.
const DIALOG_TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);

/// The overview's test, kept between frames.
#[derive(Default)]
pub(crate) struct Overview {
    /// The test running, and the connection it tests.
    testing: Option<(String, Invocation<TestOutput>)>,
    /// A test that ended without a report: why, and of which connection.
    failed: Option<(String, ErrorReport)>,
    /// The connection as its last test returned it, until the listing has caught up.
    fresh: Option<ConnectionView>,
    /// A Google Cloud CLI connection whose offered account is being confirmed as its principal
    /// (CON-021): the connection, and `connections.confirm_principal`.
    confirming: Option<(String, Invocation<ConfirmPrincipalOutput>)>,
    /// The offers the user chose to keep waiting on, in this session: the connection and the
    /// address offered. A new address is offered again.
    waiting: Vec<(String, String)>,
    /// Why confirming an account did not work, for the connection named.
    principal_problem: Option<(String, String)>,
    /// The project list of a connection's credential being read again (CON-110): the
    /// connection, and `projects.list`.
    refreshing: Option<(String, Invocation<ListOutput>)>,
    /// What the last refresh found, for the connection named: how it is said, and the sentence.
    refreshed: Option<(String, Status, String)>,
    /// The switch of a Google Cloud CLI connection to the account its token now names
    /// (CON-021), from the reading of both accounts to the answer of the confirmed switch.
    switch: Option<Switch>,
    /// What the last switch did, for the connection named.
    switched: Option<(String, String)>,
}

/// A switch of a Google Cloud CLI connection's account (CON-021).
struct Switch {
    /// The connection, and its name as the overview showed it.
    connection: String,
    name: String,
    overlay: Overlay,
    step: SwitchStep,
}

/// Where a switch is.
enum SwitchStep {
    /// `connections.switch_principal` without the accounts: it names both and saves nothing.
    Reading(Invocation<SwitchPrincipalOutput>),
    /// Both accounts, as the engine named them, for the user to confirm.
    Confirm { principal: Shown, account: Shown },
    /// `connections.switch_principal` with both accounts: the switch itself.
    Saving(Invocation<SwitchPrincipalOutput>),
    /// It ended: the dialog closes at its next frame.
    Ended,
}

impl Overview {
    /// Stops the test of `id`, if it runs.
    pub(crate) fn cancel_test(&self, id: &str) {
        if let Some((testing, running)) = &self.testing
            && testing == id
        {
            running.cancel();
        }
    }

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
        if let Some((id, confirming)) = &mut self.confirming
            && let Some(result) = ended(confirming)
        {
            let id = id.clone();
            self.confirming = None;
            match result {
                Ok(output) => {
                    self.principal_problem = None;
                    self.fresh = Some(output.connection);
                }
                Err(error) => {
                    self.principal_problem = Some((
                        id,
                        tr!(
                            "The account was not confirmed: {failure}. Test the connection again \
                             to see what the Google Cloud CLI names now.",
                            failure = super::add::failure_words(&error)
                        ),
                    ));
                }
            }
        }
        if let Some((id, refreshing)) = &mut self.refreshing
            && let Some(result) = ended(refreshing)
        {
            let id = id.clone();
            self.refreshing = None;
            self.refreshed = Some(match result {
                Ok(output) => {
                    let (status, sentence) = refreshed(&output);
                    (id, status, sentence)
                }
                Err(error) => (
                    id,
                    Status::Danger,
                    tr!(
                        "The project list was not read: {failure}.",
                        failure = super::add::failure_words(&error)
                    ),
                ),
            });
        }
        self.follow_switch();
        if let Some(fresh) = &self.fresh
            && let Some(listed) = connections.get(&fresh.id)
            && listed.last_test.as_ref().map(|last| last.at)
                >= fresh.last_test.as_ref().map(|last| last.at)
        {
            self.fresh = None;
        }
    }
}

impl Overview {
    /// Reads the project list of the credential of `id` again (CON-110), in place of a reading
    /// still on its way.
    pub(crate) fn refresh(&mut self, engine: &firecraft_engine::Invoker, id: &str) {
        self.refreshed = None;
        if let Some((_, earlier)) = self.refreshing.take() {
            earlier.cancel();
        }
        self.refreshing = Some((
            id.to_owned(),
            engine.call::<List>(ListParams {
                connection: Some(id.to_owned()),
                account: None,
                decision: None,
            }),
        ));
    }

    /// Makes the account the token of the Google Cloud CLI connection `view` names its account,
    /// when none was known (CON-021).
    pub(crate) fn confirm_account(
        &mut self,
        engine: &firecraft_engine::Invoker,
        view: &ConnectionView,
    ) {
        let Some(offered) = view
            .gcloud
            .as_ref()
            .and_then(|gcloud| gcloud.offered_principal.as_ref())
        else {
            return;
        };
        if view.principal.is_some() || self.confirming.is_some() {
            return;
        }
        let invocation = engine.call::<ConfirmPrincipal>(ConfirmPrincipalParams {
            connection: view.id.clone(),
            address: offered.details.clone(),
        });
        self.principal_problem = None;
        self.confirming = Some((view.id.clone(), invocation));
    }

    /// Reads both accounts of the Google Cloud CLI connection `id` (CON-021) and opens the
    /// caution that names them; nothing is saved until the user confirms.
    pub(crate) fn ask_switch(
        &mut self,
        engine: &firecraft_engine::Invoker,
        view: &ConnectionView,
        opener: Option<egui::Id>,
    ) {
        if let Some(switch) = self.switch.take() {
            switch.cancel();
        }
        self.principal_problem = None;
        self.switched = None;
        let mut overlay = Overlay::default();
        overlay.open_for(opener);
        self.switch = Some(Switch {
            connection: view.id.clone(),
            name: view.name.clone(),
            overlay,
            step: SwitchStep::Reading(engine.call::<SwitchPrincipal>(SwitchPrincipalParams {
                connection: view.id.clone(),
                address: None,
                replaces: None,
            })),
        });
    }

    /// Takes in the answers of a switch.
    fn follow_switch(&mut self) {
        let Some(switch) = &mut self.switch else {
            return;
        };
        let result = match &mut switch.step {
            SwitchStep::Reading(invocation) | SwitchStep::Saving(invocation) => ended(invocation),
            SwitchStep::Confirm { .. } | SwitchStep::Ended => None,
        };
        let Some(result) = result else {
            return;
        };
        let saving = matches!(switch.step, SwitchStep::Saving(_));
        let id = switch.connection.clone();
        switch.step = SwitchStep::Ended;
        match result {
            Ok(SwitchPrincipalOutput::ConfirmNeeded { principal, account }) if !saving => {
                switch.step = SwitchStep::Confirm { principal, account };
            }
            Ok(SwitchPrincipalOutput::ConfirmNeeded { .. }) => {
                self.principal_problem = Some((id, changed_meanwhile()));
            }
            Ok(SwitchPrincipalOutput::Switched { connection, .. }) => {
                let account = connections::principal(&connection);
                self.switched = Some((
                    id,
                    tr!(
                        "{name} now uses the account {account}.",
                        name = connection.name.as_str(),
                        account = account
                    ),
                ));
                self.fresh = Some(*connection);
            }
            // The accounts are not what the dialog showed any more (CON-021).
            Err(error) if error.code() == NO_SWITCH_OFFERED => {
                self.principal_problem = Some((id, changed_meanwhile()));
            }
            Err(error) if error.category() == Category::Cancelled => {}
            Err(error) => {
                self.principal_problem = Some((
                    id,
                    tr!(
                        "The account was not switched: {failure}.",
                        failure = super::add::failure_words(&error)
                    ),
                ));
            }
        }
    }
}

impl Switch {
    fn cancel(&self) {
        match &self.step {
            SwitchStep::Reading(invocation) | SwitchStep::Saving(invocation) => {
                invocation.cancel();
            }
            SwitchStep::Confirm { .. } | SwitchStep::Ended => {}
        }
    }
}

/// Why a switch did not happen when the accounts changed while the dialog was open.
fn changed_meanwhile() -> String {
    tr!(
        "The accounts changed meanwhile, so the account was not switched. Test the connection \
         again to see which account the Google Cloud CLI names now."
    )
}

/// The dialogs of the overview, drawn every frame whatever the workspace shows: the caution of a
/// switch of account (CON-021).
pub(crate) fn dialogs(ctx: &egui::Context, screens: &mut Screens) {
    switch_dialog(ctx, screens);
}

/// The caution of **Use this account** (CON-021): it names the account the connection was
/// confirmed for and the account the Google Cloud CLI is signed in to, both as the engine named
/// them, and what changes; Cancel has the first focus, and the switch sends those two accounts
/// back.
fn switch_dialog(ctx: &egui::Context, screens: &mut Screens) {
    let Some(switch) = &mut screens.overview.switch else {
        return;
    };
    if matches!(switch.step, SwitchStep::Ended) {
        switch.overlay.close(ctx);
        screens.overview.switch = None;
        return;
    }
    let name = switch.name.clone();
    let accounts = match &switch.step {
        SwitchStep::Confirm { principal, account } => Some((principal.clone(), account.clone())),
        _ => None,
    };
    let saving = matches!(switch.step, SwitchStep::Saving(_));
    let answer = overlay::decision(
        ctx,
        egui::Id::unique(crate::ident!("overview-switch-account")),
        &tr!("Use this account for {name}?", name = name.as_str()),
        &mut switch.overlay,
        |ui| {
            let palette = *Palette::of(ui.visuals().dark_mode);
            let say = |ui: &mut Ui, text: &str| {
                ui.label(Type::Body.wrapped(text).color(DIALOG_TEXT.color(&palette)));
                ui.add_space(space::S);
            };
            match &accounts {
                None if saving => view::loading(ui, &tr!("Switching the account")),
                None => view::loading(ui, &tr!("Reading both accounts")),
                Some((principal, account)) => {
                    say(
                        ui,
                        &tr!(
                            "{name} was confirmed for the account {principal}, and the Google \
                             Cloud CLI is now signed in to {account}.",
                            name = name.as_str(),
                            principal = principal.shown.as_str(),
                            account = account.shown.as_str()
                        ),
                    );
                    key_value_rows(
                        ui,
                        [
                            (
                                tr!("Connection's account").as_str(),
                                principal.details.as_str(),
                                Face::Data,
                            ),
                            (
                                tr!("Google Cloud CLI signed in to").as_str(),
                                account.details.as_str(),
                                Face::Data,
                            ),
                        ],
                    );
                    ui.add_space(space::S);
                    say(
                        ui,
                        &tr!(
                            "Using this account makes {account} the connection's account: \
                             FireCraft then uses its tokens, with what that account is allowed to \
                             reach, and no longer uses a token of {principal}. Nothing else of \
                             the connection changes, and FireCraft keeps no credential of either \
                             account.",
                            principal = principal.shown.as_str(),
                            account = account.shown.as_str()
                        ),
                    );
                }
            }
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let wait = accounts
                .is_none()
                .then(|| tr!("Wait until both accounts are read."));
            let confirm = Button::primary(tr!("Use this account"))
                .disabled_if(wait)
                .show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    let Some((confirmed, cancelled)) = answer else {
        if !switch.overlay.is_open() {
            switch.cancel();
            screens.overview.switch = None;
        }
        return;
    };
    if cancelled {
        switch.cancel();
        switch.overlay.close(ctx);
        screens.overview.switch = None;
        return;
    }
    if confirmed && let Some((principal, account)) = accounts {
        // Exactly the two accounts the engine named, sent back: a change since is refused.
        switch.step = SwitchStep::Saving(screens.engine.call::<SwitchPrincipal>(
            SwitchPrincipalParams {
                connection: switch.connection.clone(),
                address: Some(account.details),
                replaces: Some(principal.details),
            },
        ));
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

/// What the workspace shows when no tab is open: where an overview comes from.
pub(crate) fn none_open(ui: &mut Ui) {
    view::nothing_yet(
        ui,
        Icon::Database,
        &tr!("No connection is open"),
        &tr!("Open a project from Home to see its overview."),
    );
}

/// Draws the overview of the connection `id`, in its tab.
pub(crate) fn show(ui: &mut Ui, screens: &mut Screens, id: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let id = id.to_owned();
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
            screens.asked.push((
                Action::ConnectionSettings(view.id.clone()),
                Via::opened_by(&settings),
            ));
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
    project_list(ui, screens, &view);
    if view.method == MethodName::Gcloud {
        gcloud(ui, screens, &view, &palette);
    }
    super::emulators::overview(ui, screens, &view);
    credential(ui, screens, &view, &palette);
    ui.add_space(space::L);
    heading(ui, &palette, &tr!("Connection test"));
    if let Some(said) = connections::said(&view) {
        // The reason and the next step, in place of the results (UX-361, UX-006).
        let action = credential_action(&view);
        let mut sentence = tr!(
            "{state}. {next_step}",
            state = said.state,
            next_step = said.next_step
        );
        // CON-015: the device's time, and Google's where it is known, beside the reason.
        if let Some(times) = connections::state_clock_times(&view, formatting(screens)) {
            sentence = tr!("{before} {times}", before = sentence, times = times);
        }
        if feedback::banner(ui, said.status, &sentence, action.as_deref()) {
            screens
                .asked
                .push((Action::GiveCredential(view.id.clone()), Via::default()));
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
            let at = tested_at(last, formatting(screens));
            if let Some(service) = results(
                ui,
                last,
                &at,
                &palette,
                google.is_some(),
                formatting(screens),
            ) && let Some(account) = google
            {
                screens.asked.push((
                    Action::GrantAccess(account.to_owned(), granted_service(service)),
                    Via::default(),
                ));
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
    // A clock that is wrong is mended on this computer, not by a new key (CON-015).
    if matches!(
        &view.state,
        ConnectionState::NeedsAttention { next: Some(next), .. } if *next == wire!("set_clock")
    ) {
        return None;
    }
    if view.method == MethodName::Gcloud && !missing(view) {
        // The Google Cloud CLI's sign-in is mended in the user's own terminal; only a program
        // that changed is mended here, by confirming its location again (SEC-126).
        return location_changed(view).then(|| credential_label(view));
    }
    Some(credential_label(view))
}

/// Whether `view` has no credential on this device: imported, or its credential unreadable
/// (LOC-041, LOC-015).
const fn missing(view: &ConnectionView) -> bool {
    matches!(
        view.state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::Missing
        }
    )
}

/// What the action that gives `view` its credential is called, by its kind of credential: the
/// same in Home's menu and in the overview.
pub(crate) fn credential_label(view: &ConnectionView) -> String {
    match view.method {
        // CON-130, CON-133: the engine names the next step of a Google sign-in; one imported
        // without its sign-in begins with the client (LOC-041).
        MethodName::GoogleSignIn => match &view.state {
            ConnectionState::NeedsAttention { next, .. }
                if *next == Some(wire!("supply_client")) =>
            {
                tr!("Supply the client")
            }
            _ if missing(view) => tr!("Sign in"),
            _ => tr!("Sign in again"),
        },
        MethodName::Gcloud => tr!("Confirm the location again"),
        MethodName::PastedToken => tr!("Paste token"),
        _ if matches!(
            view.state,
            ConnectionState::CredentialNeeded {
                reason: CredentialNeed::PasteToken
            }
        ) =>
        {
            tr!("Paste token")
        }
        _ => tr!("Replace credential"),
    }
}

/// Where the action that gives `view` its credential leads (CON-101, CON-130, LOC-041,
/// SEC-126): Google sign-in for a Google account, the Google Cloud CLI's location for that
/// method, and Add connection's credential step for a key or a token.
pub(crate) fn credential_start(screens: &Screens, view: &ConnectionView) -> Start {
    match view.method {
        // Imported, the account is not on this device: its client, then a sign-in (LOC-041).
        MethodName::GoogleSignIn if missing(view) => Start::Google(Begin::Method),
        MethodName::GoogleSignIn => {
            google_start(screens, view).unwrap_or_else(|| Start::Credential(Box::new(view.clone())))
        }
        MethodName::Gcloud => Start::GcloudAgain(view.id.clone()),
        _ => Start::Credential(Box::new(view.clone())),
    }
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
            let cancel = Action::CancelTest(view.id.clone());
            let button = Button::new(cancel.title()).show(ui);
            if button.clicked() {
                screens.asked.push((cancel, Via::opened_by(&button)));
            }
        });
        return;
    }
    let reason = (!connections::usable(view))
        .then(|| tr!("It cannot be tested until it has a credential it can use."));
    ui.horizontal_wrapped(|ui| {
        let test = Action::TestConnection(view.id.clone());
        let button = Button::new(test.title())
            .icon(Icon::RefreshCw)
            .disabled_if(reason)
            .show(ui);
        if button.clicked() {
            screens.asked.push((test, Via::opened_by(&button)));
        }
    });
}

/// The time of a test, as the settings show times (ARC-072): `Last tested 2026-12-21 14:03 UTC`.
fn tested_at(last: &LastTest, formatting: dates::Formatting<'_>) -> String {
    tr!(
        "Last tested {date_time}",
        date_time = dates::date_time(last.at, formatting)
    )
}

/// How the settings show a time, with the system's time zone and clock where they are followed
/// (see [`dates`]).
pub(crate) const fn formatting(screens: &Screens) -> dates::Formatting<'_> {
    dates::Formatting {
        time_zone: screens.preferences.time_zone,
        clock: screens.preferences.clock,
        system: &screens.system_time,
    }
}

/// The connection's credential (SEC-009): its kind, when the connection was added and last used,
/// and how to revoke it where it was issued. Nothing is sent to show it: a page is opened only
/// when the user presses **Open in your browser**.
fn credential(ui: &mut Ui, screens: &Screens, view: &ConnectionView, palette: &Palette) {
    ui.add_space(space::L);
    heading(ui, palette, &tr!("Credential"));
    let now = screens.clock.now_utc();
    let formatting = formatting(screens);
    let kind_key = tr!("Kind");
    let kind = credential_kind(view.method);
    let added_key = tr!("Added");
    let added = view.added.map_or_else(
        || tr!("Not known: it was added before FireCraft kept the date"),
        |at| dates::when(at, now, formatting),
    );
    let used_key = tr!("Last used");
    let used = view.last_used.map_or_else(
        || tr!("Not since FireCraft started"),
        |at| dates::when(at, now, formatting),
    );
    key_value_rows(
        ui,
        [
            (kind_key.as_str(), kind.as_str(), Face::Words),
            (added_key.as_str(), added.as_str(), Face::Words),
            (used_key.as_str(), used.as_str(), Face::Words),
        ],
    );
    ui.add_space(space::S);
    let (sentence, page) = revoking(view.method);
    ui.add(
        egui::Label::new(Type::Body.wrapped(sentence).color(TEXT.color(palette))).selectable(true),
    );
    if let Some(page) = page {
        super::add::address(ui, &screens.links(), page, TEXT);
    }
}

/// Whether the credential of a connection is a user's, whose project list can be read again
/// (CON-110, CON-024): a pasted token, the Google Cloud CLI's sign-in or a Google sign-in.
fn lists_projects(view: &ConnectionView) -> bool {
    matches!(
        view.method,
        MethodName::PastedToken | MethodName::Gcloud | MethodName::GoogleSignIn
    ) && connections::usable(view)
}

/// That the connection's project was not in the last list its credential gave, and **Refresh
/// the project list** (CON-110): the connection is marked, never removed.
fn project_list(ui: &mut Ui, screens: &mut Screens, view: &ConnectionView) {
    if view.project_gone {
        ui.add_space(space::S);
        feedback::banner(
            ui,
            Status::Warning,
            &tr!(
                "Its project, {project}, was not in the last list of projects its credential can \
                 reach: the project may have been deleted, or the account may have lost access \
                 to it. The connection is kept; remove it from its menu if the project is gone \
                 for good.",
                project = view.project_id.as_str()
            ),
            None,
        );
    }
    if !lists_projects(view) {
        return;
    }
    ui.add_space(space::S);
    let running = screens
        .overview
        .refreshing
        .as_ref()
        .is_some_and(|(id, _)| *id == view.id);
    ui.horizontal_wrapped(|ui| {
        let refresh = Button::new(tr!("Refresh the project list"))
            .icon(Icon::RefreshCw)
            .disabled_if(running.then(|| tr!("The project list is being read.")))
            .show(ui);
        if refresh.clicked() {
            screens.asked.push((
                Action::RefreshProjects(view.id.clone()),
                Via::opened_by(&refresh),
            ));
        }
        if running {
            let _ = feedback::spinner(ui, &tr!("Reading the project list"));
        }
    });
    if let Some((id, status, sentence)) = &screens.overview.refreshed
        && *id == view.id
        && !running
    {
        ui.add_space(space::XS);
        feedback::banner(ui, *status, sentence, None);
        ui.add_space(space::S);
    }
}

/// What a refresh of the project list found (CON-110), in a sentence.
fn refreshed(output: &ListOutput) -> (Status, String) {
    if output.scope_not_granted {
        return (
            Status::Warning,
            tr!(
                "The account has not granted FireCraft the list of its Firebase projects, so \
                 nothing was sent. Grant it from the account on Home."
            ),
        );
    }
    if let Some(refused) = &output.refused {
        return (
            Status::Danger,
            match (&refused.permission, &refused.api) {
                (Some(permission), _) => tr!(
                    "Google refused to list the projects: the permission {permission} is missing.",
                    permission = permission.shown.as_str()
                ),
                (None, Some(api)) => tr!(
                    "Google refused to list the projects: the API {api} is not enabled in the \
                     project it counted the request against.",
                    api = api.shown.as_str()
                ),
                (None, None) => tr!(
                    "Google refused to list the projects (code {code}).",
                    code = refused.code
                ),
            },
        );
    }
    let count = u64::try_from(output.projects.len()).unwrap_or(u64::MAX);
    let listed = tr!(
        one: "The credential reaches {count} project.",
        other: "The credential reaches {count} projects.",
        count = count,
    );
    if !output.complete {
        return (
            Status::Warning,
            tr!(
                "{listed} The list stopped before its end, so no connection was marked as gone.",
                listed = listed
            ),
        );
    }
    if output.gone.is_empty() {
        return (
            Status::Success,
            tr!(
                "{listed} Every connection of this credential has its project in the list.",
                listed = listed
            ),
        );
    }
    let gone = u64::try_from(output.gone.len()).unwrap_or(u64::MAX);
    (
        Status::Warning,
        tr!(
            one: "{listed} {count} connection of this credential has a project that is not in \
                  the list: it is marked, not removed.",
            other: "{listed} {count} connections of this credential have a project that is not \
                    in the list: they are marked, not removed.",
            count = gone,
            listed = listed,
        ),
    )
}

/// The kind of credential a method holds, in words (SEC-009).
fn credential_kind(method: MethodName) -> String {
    match method {
        MethodName::ServiceAccountKey => tr!("Service account key, kept by FireCraft"),
        MethodName::GoogleSignIn => tr!("Google sign-in, its refresh token kept by FireCraft"),
        MethodName::Gcloud => tr!(
            "The Google Cloud CLI's application default sign-in: FireCraft keeps no credential of it"
        ),
        MethodName::PastedToken => tr!("Pasted access token, kept for this session only"),
        MethodName::Emulator => tr!("None: the emulators take no credential"),
    }
}

/// How the credential of a method is revoked where it was issued (SEC-009): the sentence, the
/// page that does it, if any.
fn revoking(method: MethodName) -> (String, Option<&'static str>) {
    match method {
        MethodName::ServiceAccountKey => (
            tr!(
                "To revoke the key, delete it from its service account in the Google Cloud \
                 console. Removing the connection deletes FireCraft's copy only; the key stays \
                 valid until it is deleted there."
            ),
            Some(super::add::SERVICE_ACCOUNTS_PAGE),
        ),
        MethodName::GoogleSignIn => (
            tr!(
                "To revoke FireCraft's access, remove FireCraft from the third-party access of \
                 your Google Account. Removing the connection deletes FireCraft's copy only."
            ),
            Some(crate::app::google_permissions_page()),
        ),
        MethodName::Gcloud => (
            tr!(
                "To revoke the application default sign-in, run gcloud auth application-default \
                 revoke in your own terminal. It ends the sign-in for every program that uses \
                 it, not only FireCraft."
            ),
            None,
        ),
        MethodName::PastedToken => (
            tr!(
                "A pasted token stops working by itself when it expires, and FireCraft never \
                 renews it. To end it sooner, revoke the sign-in that issued it."
            ),
            None,
        ),
        MethodName::Emulator => (
            tr!("There is nothing to revoke: FireCraft holds no credential for the emulators."),
            None,
        ),
    }
}

/// Whether the program at a Google Cloud CLI connection's confirmed location changed, so that the
/// location must be confirmed again (SEC-126).
fn location_changed(view: &ConnectionView) -> bool {
    matches!(
        &view.state,
        ConnectionState::NeedsAttention { code, .. } if *code == wire!("auth.gcloud.location_changed")
    )
}

/// What a saved Google Cloud CLI connection shows besides its account (CON-021, CON-022,
/// CON-125): the program it runs, an account its tokens now name for the user to confirm, both
/// accounts when they differ, and the command to run in the user's own terminal.
fn gcloud(ui: &mut Ui, screens: &mut Screens, view: &ConnectionView, palette: &Palette) {
    let Some(gcloud) = &view.gcloud else {
        return;
    };
    let program = tr!("Program");
    let location = gcloud.location.as_ref().map_or_else(
        || tr!("Not known until the connection is used"),
        |location| location.details.clone(),
    );
    key_value_rows(ui, [(program.as_str(), location.as_str(), Face::Data)]);
    ui.add_space(space::S);
    if let Some((id, problem)) = &screens.overview.principal_problem
        && *id == view.id
    {
        feedback::banner(ui, Status::Danger, problem, None);
        ui.add_space(space::S);
    }
    if let Some(offered) = &gcloud.offered_principal
        && view.principal.is_none()
    {
        let offer = (view.id.clone(), offered.details.clone());
        let confirming = screens
            .overview
            .confirming
            .as_ref()
            .is_some_and(|(id, _)| *id == view.id);
        if !screens.overview.waiting.contains(&offer) {
            feedback::banner(
                ui,
                Status::Info,
                &tr!(
                    "The Google Cloud CLI's token now names the account {address}, and this \
                     connection's account is not known yet. Use this account as its account? \
                     From then on a token of another account is not used.",
                    address = offered.shown.as_str()
                ),
                None,
            );
            ui.add_space(space::XS);
            ui.horizontal_wrapped(|ui| {
                let busy = confirming.then(|| tr!("Wait until the account is confirmed."));
                let confirm = Action::ConfirmAccount(view.id.clone());
                let button = Button::primary(confirm.title())
                    .disabled_if(busy.clone())
                    .show(ui);
                if button.clicked() {
                    screens.asked.push((confirm, Via::opened_by(&button)));
                }
                if Button::new(tr!("Keep waiting"))
                    .disabled_if(busy)
                    .show(ui)
                    .clicked()
                {
                    screens.overview.waiting.push(offer.clone());
                }
            });
            ui.add_space(space::S);
        } else {
            ui.label(
                Type::Small
                    .wrapped(tr!(
                        "The account stays unknown: {address} is not offered again until \
                         FireCraft starts again, and another account is offered as soon as the \
                         Google Cloud CLI names one.",
                        address = offered.shown.as_str()
                    ))
                    .color(DETAIL.color(palette)),
            );
            ui.add_space(space::S);
        }
    }
    if let Some(mismatch) = &gcloud.mismatch {
        feedback::banner(
            ui,
            Status::Danger,
            &tr!(
                "The Google Cloud CLI's token belongs to {account}, not to this connection's \
                 account {principal}, so it is not used. Sign the Google Cloud CLI in to \
                 {principal} again, in your own terminal, or use {account} for this connection.",
                account = mismatch.account.shown.as_str(),
                principal = mismatch.principal.shown.as_str()
            ),
            None,
        );
        ui.add_space(space::XS);
        // CON-021: the user may accept the account the token names now, after a caution.
        let switch = Action::SwitchAccount(view.id.clone());
        let busy = screens
            .overview
            .switch
            .is_some()
            .then(|| tr!("Wait until the account is switched or the switch is cancelled."));
        let button = Button::new(switch.title()).disabled_if(busy).show(ui);
        if button.clicked() {
            screens.asked.push((switch, Via::opened_by(&button)));
        }
        ui.add_space(space::S);
    }
    if let Some((id, sentence)) = &screens.overview.switched
        && *id == view.id
    {
        feedback::banner(ui, Status::Success, sentence, None);
        ui.add_space(space::S);
    }
    if let Some(command) = gcloud.command {
        ui.label(
            Type::Body
                .wrapped(tr!("Run this in your own terminal, then test again:"))
                .color(TEXT.color(palette)),
        );
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(command)
                        .text_style(Type::Mono.style())
                        .color(DETAIL.color(palette)),
                )
                .selectable(true),
            );
            if Button::quiet(tr!("Copy the command"))
                .icon(Icon::Copy)
                .show(ui)
                .clicked()
            {
                ui.ctx().copy_text(command.to_owned());
            }
        });
        ui.label(
            Type::Small
                .wrapped(tr!("FireCraft never runs this command for you."))
                .color(DETAIL.color(palette)),
        );
        ui.add_space(space::S);
    }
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
fn results(
    ui: &mut Ui,
    last: &LastTest,
    at: &str,
    palette: &Palette,
    grants: bool,
    formatting: dates::Formatting<'_>,
) -> Option<ServiceName> {
    ui.label(Type::Small.wrapped(at).color(DETAIL.color(palette)));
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
        if service_row(ui, service, palette, grants, formatting) {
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
fn service_row(
    ui: &mut Ui,
    service: &ServiceReport,
    palette: &Palette,
    grants: bool,
    formatting: dates::Formatting<'_>,
) -> bool {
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
                granted = details(ui, service, palette, grants, formatting);
            });
        } else {
            fixed(ui, &mut |ui| {
                let _ = chip(ui, &outcome, Some(status.icon()), Tone::Status(status));
            });
            ui.vertical(|ui| granted = details(ui, service, palette, grants, formatting));
        }
    });
    granted
}

/// What a service's answer named and what to do, and **Grant access** where it is offered.
fn details(
    ui: &mut Ui,
    service: &ServiceReport,
    palette: &Palette,
    grants: bool,
    formatting: dates::Formatting<'_>,
) -> bool {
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
    if service.code == Some(wire!("auth.token.clock_wrong")) {
        // CON-015: the token was refused because of this computer's clock, not the credential.
        detail(
            ui,
            tr!(
                "This computer's clock is too far from Google's: set it to the right time, with \
                 its time zone, then test again."
            ),
        );
    }
    // CON-015: both times where Google's answer gave its own, the device's alone otherwise.
    if let Some(times) =
        connections::clock_times(service.device_time, service.google_time, formatting)
    {
        detail(ui, times);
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
