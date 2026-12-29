//! The Google Cloud CLI method of Add connection, on desktop (CON-002, CON-003, CON-020 to
//! CON-022, CON-102, CON-125, SEC-010, SEC-118, SEC-121, SEC-126): the location of `gcloud`, its
//! confirmation by its full path, the account its token belongs to, and keeping that account
//! with a project and a tag, or declining it.
//!
//! Every step is an engine command: `connections.add_gcloud` examines a location and holds a
//! decision; `connections.confirm_gcloud_location`, confirmed with the location's full path as
//! the decision gives it, runs it once and shows whose token it prints; `projects.list` with the
//! decision lists the account's projects; `connections.answer_gcloud` tests and saves, or
//! declines. The interface never runs the program, and never shows what it printed: a failure
//! shows the command the engine names, for the user to run in their own terminal.

use egui::{RichText, Ui};
use firecraft_engine::commands::connections::AddOutput;
use firecraft_engine::commands::gcloud::{
    AddGcloud, AddGcloudOutput, AddGcloudParams, AnswerGcloud, AnswerGcloudOutput,
    AnswerGcloudParams, ConfirmGcloudLocation, ConfirmLocationOutput, ConfirmLocationParams,
    GcloudAnswer, GcloudAsks, GcloudDecision,
};
use firecraft_engine::commands::projects::{
    List as ListProjects, ListOutput as ProjectsOutput, ListParams as ProjectsParams,
};
use firecraft_engine::connections::view::{ConnectionView, QuotaProject, Tag};
use firecraft_engine::{Invocation, Options};
use firecraft_i18n::tr;

use super::{DATA, SECONDARY, TEXT, fact, report, sentence, words};
use crate::app::kept::ended;
use crate::app::screens::Screens;
use crate::components::chip::{Status, environment_tag};
use crate::components::choice::{checkbox, radio_group};
use crate::components::{Button, TextField, feedback};
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::color::Palette;
use crate::tokens::space;

use firecraft_ui_core::app::add::principal_shown;

pub(crate) use firecraft_ui_core::app::add::gcloud::*;

/// Where the method is.
enum Step {
    /// `connections.add_gcloud` examines the location.
    Examining,
    /// The location, for the user to confirm by running it (SEC-126).
    Location(Box<GcloudDecision>),
    /// The program runs once: version, token, token information.
    Running,
    /// The account its token belongs to, to keep with a project and a tag, or to decline.
    Account(Box<GcloudDecision>),
    /// The same for the saved connection that the decision names, which has no location on this
    /// device: the account is given to it, or declined (CON-101, LOC-041).
    Give(Box<GcloudDecision>),
    /// The connection is tested and saved, or given the account.
    Answering(Box<GcloudDecision>),
    /// Tested; saved when a tag was chosen.
    Added(Box<AddOutput>),
    /// The saved connection has the location and the account.
    Given(Box<ConnectionView>),
    /// Nothing was kept.
    Declined,
    /// It cannot go on: why, and what to do.
    Failed(Failure),
    /// The location was confirmed again for these connections (SEC-126): they run it from now
    /// on.
    Confirmed(usize),
}

/// The account's projects, as `projects.list` with the decision gave them (CON-024).
enum Listing {
    None,
    Running(Invocation<ProjectsOutput>),
    Listed(Vec<String>, bool),
    Refused(String),
}

/// The Google Cloud CLI part of Add connection.
pub(crate) struct Flow {
    step: Step,
    started: bool,
    /// The saved connection whose location is confirmed again, when that is what this is
    /// (`auth.gcloud.location_changed`, SEC-126), or confirmed for the first time on this device.
    again: Option<String>,
    adding: Option<Invocation<AddGcloudOutput>>,
    confirming: Option<Invocation<ConfirmLocationOutput>>,
    answering: Option<Invocation<AnswerGcloudOutput>>,
    listing: Listing,
    /// Another location the user typed (CON-125).
    location: String,
    project: String,
    /// The index of the listed project chosen.
    listed: usize,
    name: String,
    /// The index of the chosen tag in [`words::TAGS`]; none at first (CON-003).
    tag: usize,
    read_only: bool,
    problem: Option<String>,
}

impl Flow {
    pub(crate) fn new() -> Self {
        Self::for_connection(None)
    }

    /// The method for confirming again the location of the saved connection `again` (SEC-126):
    /// the location is examined and shown in full, and confirming it runs it once, as when it
    /// was added.
    pub(crate) fn again(connection: String) -> Self {
        Self::for_connection(Some(connection))
    }

    fn for_connection(again: Option<String>) -> Self {
        Self {
            step: Step::Examining,
            started: false,
            again,
            adding: None,
            confirming: None,
            answering: None,
            listing: Listing::None,
            location: String::new(),
            project: String::new(),
            listed: usize::MAX,
            name: String::new(),
            tag: usize::MAX,
            read_only: false,
            problem: None,
        }
    }

    /// Whether the location is shown for the user to confirm (CON-125), or the account for a saved
    /// connection (CON-101): **Cancel** has the focus.
    pub(crate) const fn asks_first(&self) -> bool {
        matches!(self.step, Step::Location(_) | Step::Give(_))
    }

    /// The connection saved, or confirmed again, by this flow.
    pub(crate) fn saved(&self) -> Option<String> {
        match &self.step {
            Step::Added(output) => output.connection.as_ref().map(|view| view.id.clone()),
            Step::Given(view) => Some(view.id.clone()),
            Step::Confirmed(_) => self.again.clone(),
            _ => None,
        }
    }

    /// Stops what runs; a decision left waiting ends with its lifetime.
    pub(crate) fn end(&mut self) {
        for cancel in [
            self.adding
                .take()
                .map(|i| Box::new(move || i.cancel()) as Box<dyn FnOnce()>),
            self.confirming
                .take()
                .map(|i| Box::new(move || i.cancel()) as Box<dyn FnOnce()>),
            self.answering
                .take()
                .map(|i| Box::new(move || i.cancel()) as Box<dyn FnOnce()>),
        ]
        .into_iter()
        .flatten()
        {
            cancel();
        }
        if let Listing::Running(listing) = &self.listing {
            listing.cancel();
        }
    }

    /// Examines the location found, or `location` (CON-125).
    fn examine(&mut self, screens: &Screens, location: Option<String>) {
        self.problem = None;
        self.listing = Listing::None;
        self.step = Step::Examining;
        self.adding = Some(screens.engine.call::<AddGcloud>(AddGcloudParams {
            location,
            connection: self.again.clone(),
        }));
    }

    /// Takes in what arrived since the last frame.
    pub(crate) fn follow(&mut self, screens: &Screens) {
        if !self.started {
            self.started = true;
            self.examine(screens, None);
        }
        if let Some(adding) = &mut self.adding
            && let Some(result) = ended(adding)
        {
            self.adding = None;
            self.step = match result {
                Ok(output) => Step::Location(Box::new(output.decision)),
                Err(error) => Step::Failed(failure(&error)),
            };
        }
        if let Some(confirming) = &mut self.confirming
            && let Some(result) = ended(confirming)
        {
            self.confirming = None;
            self.step = match result {
                Ok(ConfirmLocationOutput::AccountShown { decision }) => {
                    if decision.gives.is_some() {
                        Step::Give(decision)
                    } else {
                        Step::Account(decision)
                    }
                }
                Ok(ConfirmLocationOutput::Added { added }) => Step::Added(added),
                Ok(ConfirmLocationOutput::LocationConfirmed { connections }) => {
                    Step::Confirmed(connections.len())
                }
                Err(error) => Step::Failed(failure(&error)),
            };
        }
        if let Some(answering) = &mut self.answering
            && let Some(result) = ended(answering)
        {
            self.answering = None;
            let waiting = match std::mem::replace(&mut self.step, Step::Declined) {
                Step::Answering(decision) => Some(decision),
                _ => None,
            };
            self.step = match (result, waiting) {
                (Ok(AnswerGcloudOutput::Declined), _) => Step::Declined,
                (Ok(AnswerGcloudOutput::Given { connection }), _) => Step::Given(connection),
                // Not saved: the decision waits again, for another project (CON-102).
                (Ok(AnswerGcloudOutput::Added { added }), Some(decision))
                    if added.connection.is_none() =>
                {
                    self.problem = Some(tr!(
                        "Nothing was saved: Google does not know the project {project} for this \
                         account. Check the project ID, or choose another one.",
                        project = self.project.trim()
                    ));
                    Step::Account(decision)
                }
                (Ok(AnswerGcloudOutput::Added { added }), _) => Step::Added(added),
                (Err(error), Some(decision)) if decision.gives.is_none() && !ends(&error) => {
                    self.problem = Some(failure(&error).text);
                    Step::Account(decision)
                }
                (Err(error), _) => Step::Failed(failure(&error)),
            };
        }
        // The question is about the connection as it was shown (SEC-051).
        if let Step::Give(decision) = &self.step
            && let Some(gives) = &decision.gives
            && !gives_holds(gives, screens.connections.get(&gives.connection.id))
        {
            self.step = Step::Failed(gives_overtaken(&gives.connection.name));
        }
        if let Listing::Running(listing) = &mut self.listing
            && let Some(result) = ended(listing)
        {
            self.listing = match result {
                Ok(output) => match output.refused {
                    Some(_) => Listing::Refused(tr!(
                        "Google refused the listing. Type the project ID instead."
                    )),
                    None => Listing::Listed(
                        output
                            .projects
                            .into_iter()
                            .map(|project| project.project_id.shown)
                            .collect(),
                        output.complete,
                    ),
                },
                Err(error) => Listing::Refused(failure(&error).text),
            };
        }
    }

    // ----- drawing ----------------------------------------------------------------------------

    pub(crate) fn body(&mut self, ui: &mut Ui, screens: &mut Screens) {
        if let Some(problem) = self.problem.clone() {
            feedback::banner(ui, Status::Danger, &problem, None);
            ui.add_space(space::S);
        }
        match &self.step {
            Step::Examining => {
                let _ = feedback::spinner(ui, &tr!("Looking at the Google Cloud CLI"));
                sentence(
                    ui,
                    &tr!("Nothing is run until you confirm the program's location."),
                );
            }
            Step::Location(decision) => {
                let decision = decision.clone();
                location_step(ui, &decision);
                self.other_location(ui, screens);
            }
            Step::Running | Step::Answering(_) => {
                let label = match &self.step {
                    Step::Running => {
                        tr!("Running the Google Cloud CLI to learn whose token it prints")
                    }
                    Step::Answering(decision) if decision.gives.is_some() => {
                        tr!("Saving your answer")
                    }
                    _ => tr!("Testing the connection to each service"),
                };
                let _ = feedback::spinner(ui, &label);
            }
            Step::Account(decision) => {
                let decision = decision.clone();
                self.account_step(ui, screens, &decision);
            }
            Step::Give(decision) => give_step(ui, decision),
            Step::Given(view) => {
                feedback::banner(ui, Status::Success, &gives_done(view), None);
                ui.add_space(space::S);
                let principal = super::super::connections::principal(view);
                fact(ui, &tr!("Principal"), &principal);
            }
            Step::Added(output) => {
                let output = output.clone();
                added_step(ui, screens, &output, self.project.trim());
            }
            Step::Declined => {
                feedback::banner(
                    ui,
                    Status::Info,
                    &tr!("Nothing was kept. The Google Cloud CLI's sign-in is as it was."),
                    None,
                );
            }
            Step::Failed(failed) => {
                let failed = failed.clone();
                failed_step(ui, &failed);
                self.other_location(ui, screens);
            }
            Step::Confirmed(count) => {
                feedback::banner(
                    ui,
                    Status::Success,
                    &tr!(
                        one: "The location was confirmed again: {count} connection runs this \
                              program from now on. Test it again to use it.",
                        other: "The location was confirmed again: {count} connections run this \
                                program from now on. Test them again to use them.",
                        count = *count,
                    ),
                    None,
                );
            }
        }
    }

    /// The field for another location, and **Use this location** (CON-125).
    fn other_location(&mut self, ui: &mut Ui, screens: &Screens) {
        let _ = TextField::new(tr!("Another location"), &mut self.location)
            .hint(tr!(
                "The full path of the program, if you want another one than the one shown."
            ))
            .show(ui);
        let typed = self.location.trim().to_owned();
        if Button::new(tr!("Use this location"))
            .disabled_if(typed.is_empty().then(|| tr!("Type the full path first.")))
            .show(ui)
            .clicked()
        {
            self.examine(screens, Some(typed));
        }
    }

    fn account_step(&mut self, ui: &mut Ui, screens: &Screens, decision: &GcloudDecision) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let account = decision.account.as_ref();
        match account.and_then(|account| account.address.as_ref()) {
            Some(address) => {
                sentence(
                    ui,
                    &tr!("The Google Cloud CLI's token belongs to this account:"),
                );
                data(ui, &address.shown, &palette);
                if account.is_some_and(|account| account.service_account) {
                    sentence(ui, &tr!("It is a service account."));
                }
            }
            None => sentence(
                ui,
                &tr!(
                    "The account the token belongs to could not be learned. The connection's \
                     account is then shown as Unknown until a later token names it."
                ),
            ),
        }
        // How long the choice waits, in whole minutes as the engine rounds them (CON-020).
        sentence(
            ui,
            &tr!(
                one: "Keep it with a project and an environment tag, or decline. Nothing is \
                      saved until you choose. The choice waits up to {count} minute; then it is \
                      dropped, and you start again.",
                other: "Keep it with a project and an environment tag, or decline. Nothing is \
                        saved until you choose. The choice waits up to {count} minutes; then it \
                        is dropped, and you start again.",
                count = decision.expires_in_minutes,
            ),
        );
        self.projects(ui, screens, decision);
        let _ = TextField::new(tr!("Project ID"), &mut self.project)
            .hint(tr!(
                "A project this account can reach. The test checks it before anything is saved."
            ))
            .show(ui);
        let _ = TextField::new(tr!("Name"), &mut self.name)
            .hint(tr!("Leave empty to use the project ID."))
            .show(ui);
        ui.add_space(space::S);
        let options: Vec<String> = words::TAGS
            .iter()
            .map(|tag| words::environment(*tag).name())
            .collect();
        let _ = radio_group(ui, &tr!("Environment"), &mut self.tag, &options, None);
        if let Some(tag) = self.tag() {
            let _ = environment_tag(ui, words::environment(tag));
        }
        let _ = checkbox(
            ui,
            &mut self.read_only,
            &tr!("Read-only: refuse every change to this project's data"),
            false,
            None,
        );
    }

    /// The account's projects, listed on request (CON-024), or typed (CON-102).
    fn projects(&mut self, ui: &mut Ui, screens: &Screens, decision: &GcloudDecision) {
        match &self.listing {
            Listing::None => {
                if Button::new(tr!("List the account's projects"))
                    .icon(Icon::Search)
                    .show(ui)
                    .clicked()
                {
                    self.listing =
                        Listing::Running(screens.engine.call::<ListProjects>(ProjectsParams {
                            connection: None,
                            account: None,
                            decision: Some(decision.id.clone()),
                        }));
                }
            }
            Listing::Running(_) => {
                let _ = feedback::spinner(ui, &tr!("Listing the account's projects"));
            }
            Listing::Refused(text) => {
                let text = text.clone();
                feedback::banner(ui, Status::Warning, &text, None);
            }
            Listing::Listed(projects, complete) => {
                if projects.is_empty() {
                    sentence(
                        ui,
                        &tr!(
                            "The account reaches no Firebase project. Type a project ID, or add \
                             Firebase to a project in the Firebase console first."
                        ),
                    );
                } else {
                    let projects = projects.clone();
                    let complete = *complete;
                    let before = self.listed;
                    let _ = radio_group(
                        ui,
                        &tr!("The account's projects"),
                        &mut self.listed,
                        &projects,
                        None,
                    );
                    if self.listed != before
                        && let Some(chosen) = projects.get(self.listed)
                    {
                        self.project.clone_from(chosen);
                    }
                    if !complete {
                        sentence(
                            ui,
                            &tr!(
                                "The listing is incomplete: type the project ID if it is not here."
                            ),
                        );
                    }
                }
            }
        }
        ui.add_space(space::S);
    }

    fn tag(&self) -> Option<Tag> {
        words::TAGS.get(self.tag).copied()
    }

    /// Answers the decision: keeps the account with the settings typed, or declines.
    fn answer(&mut self, screens: &Screens, decision: Box<GcloudDecision>, answer: GcloudAnswer) {
        let project = self.project.trim().to_owned();
        let name = self.name.trim().to_owned();
        self.problem = None;
        self.answering = Some(screens.engine.call::<AnswerGcloud>(AnswerGcloudParams {
            decision: decision.id.clone(),
            answer,
            project_id: (!project.is_empty()).then_some(project),
            name: (!name.is_empty()).then_some(name),
            environment: self.tag(),
            read_only: self.read_only,
        }));
        self.step = Step::Answering(decision);
    }

    /// The actions of the method; returns whether **Done** or **Close** was pressed.
    pub(crate) fn actions(&mut self, ui: &mut Ui, screens: &mut Screens) -> bool {
        let store = super::store_blocked(screens);
        match &self.step {
            Step::Location(decision) => {
                // A caution, not a deletion: running the program is what the user confirms, and
                // Cancel keeps the focus (SEC-126).
                if Button::caution(tr!("Run this program"))
                    .disabled_if(store)
                    .show(ui)
                    .clicked()
                {
                    // The engine's confirmation is the location's full path, as the decision
                    // names it (SEC-126).
                    let decision = decision.clone();
                    let options = Options::default().confirmed(decision.location.details.clone());
                    self.confirming = Some(screens.engine.call_with::<ConfirmGcloudLocation>(
                        ConfirmLocationParams {
                            decision: Some(decision.id.clone()),
                            location: None,
                            keep: None,
                        },
                        options,
                    ));
                    self.step = Step::Running;
                }
            }
            Step::Account(decision) => {
                let decision = decision.clone();
                if Button::new(tr!("Decline")).show(ui).clicked() {
                    self.answer(screens, decision, GcloudAnswer::Decline);
                    return false;
                }
                let missing = if self.project.trim().is_empty() {
                    Some(tr!("Enter the project ID first."))
                } else if self.tag().is_none() {
                    Some(tr!("Choose an environment tag first."))
                } else {
                    None
                };
                if Button::primary(tr!("Keep and test"))
                    .disabled_if(store.or(missing))
                    .show(ui)
                    .clicked()
                {
                    self.answer(screens, decision, GcloudAnswer::Keep);
                }
            }
            Step::Give(decision) => {
                let decision = decision.clone();
                if Button::new(tr!("Decline")).show(ui).clicked() {
                    self.answer(screens, decision, GcloudAnswer::Decline);
                    return false;
                }
                // The engine's confirmation is the connection's name, with what was shown.
                if let Some(gives) = &decision.gives
                    && Button::caution(tr!("Use this account"))
                        .disabled_if(store)
                        .show(ui)
                        .clicked()
                {
                    let given = gives_confirmed(gives);
                    let params = AnswerGcloudParams {
                        decision: decision.id.clone(),
                        answer: GcloudAnswer::Keep,
                        project_id: None,
                        name: None,
                        environment: None,
                        read_only: false,
                    };
                    self.problem = None;
                    let answering = screens
                        .engine
                        .call_confirming::<AnswerGcloud>(params, given);
                    self.answering = Some(answering);
                    self.step = Step::Answering(decision);
                }
            }
            Step::Failed(_) | Step::Declined => {
                if Button::new(tr!("Start again")).show(ui).clicked() {
                    self.examine(screens, None);
                }
            }
            Step::Added(output) => {
                if output.connection.is_some() && Button::primary(tr!("Done")).show(ui).clicked() {
                    return true;
                }
            }
            Step::Confirmed(_) | Step::Given(_) => {
                if Button::primary(tr!("Done")).show(ui).clicked() {
                    return true;
                }
            }
            Step::Examining | Step::Running | Step::Answering(_) => {}
        }
        false
    }
}

fn data(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .text_style(Type::Mono.style())
                .color(DATA.color(palette)),
        )
        .selectable(true),
    );
    ui.add_space(space::S);
}

/// The location as the decision gives it: its full path, its real path when it differs, and
/// whether a group can write to it (CON-125, SEC-118, SEC-126).
fn location_step(ui: &mut Ui, decision: &GcloudDecision) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let intro = if decision.again {
        // The program at the confirmed location changed: what runs is confirmed again (SEC-126).
        tr!(
            "The program at the confirmed location changed since you confirmed it, so it was not \
             run. Running it lets that program act with your Google account, so confirm it again \
             only if you updated or reinstalled the Google Cloud CLI yourself:"
        )
    } else {
        tr!(
            "FireCraft found the Google Cloud CLI here. Running it lets that program act with \
             your Google account, so confirm only the program you installed:"
        )
    };
    sentence(ui, &intro);
    data(ui, &decision.location.details, &palette);
    if let Some(real) = &decision.real_path {
        sentence(ui, &tr!("It leads to this file, which is what runs:"));
        data(ui, &real.details, &palette);
    }
    if decision.group_can_write {
        feedback::banner(
            ui,
            Status::Warning,
            &tr!(
                "A group of users other than you can change this program or its folder: anyone \
                 in it could change what runs with your account."
            ),
            None,
        );
        ui.add_space(space::S);
    }
    if decision.asks == GcloudAsks::ConfirmLocation {
        ui.label(
            Type::Small
                .wrapped(tr!(
                    "Run this program confirms this full path. FireCraft runs it once to read its \
                     version and print a token, and runs nothing else."
                ))
                .color(SECONDARY.color(&palette)),
        );
        ui.add_space(space::S);
    }
}

/// What is asked before the account is given to a saved connection that has none here (CON-101).
fn give_step(ui: &mut Ui, decision: &GcloudDecision) {
    let Some(gives) = &decision.gives else {
        return;
    };
    let (view, compared) = (&gives.connection, &gives.compared);
    sentence(
        ui,
        &tr!("Give {name} this account?", name = view.name.as_str()),
    );
    let _ = environment_tag(ui, words::environment(view.environment));
    sentence(ui, &gives_sentence(view, compared));
    let shown = |of| principal_shown(of).unwrap_or_else(|| tr!("Not known"));
    fact(ui, &tr!("Project"), &view.project_id);
    fact(ui, &tr!("Account before"), &shown(&compared.old));
    fact(
        ui,
        &tr!("Account of the Google Cloud CLI"),
        &shown(&compared.new),
    );
    let changes = if view.read_only {
        tr!("Refused, the connection is read-only")
    } else {
        tr!("Allowed, the connection is not read-only")
    };
    fact(ui, &tr!("Changes"), &changes);
    match &view.quota_project {
        QuotaProject::ConnectionProject => {}
        QuotaProject::Project { project_id } => fact(ui, &tr!("Quota project"), project_id),
        QuotaProject::None => fact(
            ui,
            &tr!("Quota project"),
            &tr!("None, the requests name no project"),
        ),
    }
    if compared.new.address.is_none() {
        sentence(
            ui,
            &tr!(
                "The account the token belongs to could not be learned. The connection's \
                 account is then shown as Unknown until a later token names it."
            ),
        );
    }
    if (decision.account.as_ref()).is_some_and(|account| account.service_account) {
        sentence(ui, &tr!("It is a service account."));
    }
    sentence(ui, &gives_waits(decision));
}

/// A failure: its sentence, and the command to copy (CON-022). The program's own output is
/// never shown (SEC-121).
fn failed_step(ui: &mut Ui, failed: &Failure) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    feedback::banner(ui, Status::Danger, &failed.text, None);
    ui.add_space(space::S);
    if let Some(command) = &failed.command {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(command.as_str())
                        .text_style(Type::Mono.style())
                        .color(DATA.color(&palette)),
                )
                .selectable(true),
            );
            if Button::quiet(tr!("Copy the command"))
                .icon(Icon::Copy)
                .show(ui)
                .clicked()
            {
                ui.ctx().copy_text(command.clone());
            }
        });
        ui.label(
            Type::Small
                .wrapped(tr!("FireCraft never runs this command for you."))
                .color(SECONDARY.color(&palette)),
        );
        ui.add_space(space::S);
    }
}

/// What keeping the account gave: saved and tested, or tested and not saved.
fn added_step(ui: &mut Ui, screens: &Screens, output: &AddOutput, project: &str) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    match &output.connection {
        Some(connection) => {
            feedback::banner(
                ui,
                Status::Success,
                &tr!("Connection saved: {name}.", name = connection.name.as_str()),
                None,
            );
            ui.add_space(space::S);
            fact(ui, &tr!("Project"), &connection.project_id);
            fact(
                ui,
                &tr!("Principal"),
                &super::super::connections::principal(connection),
            );
            let _ = environment_tag(ui, words::environment(connection.environment));
        }
        None => {
            feedback::banner(
                ui,
                Status::Warning,
                &tr!(
                    "Nothing was saved: Google does not know the project {project} for this \
                     account. Start again with another project ID.",
                    project = project
                ),
                None,
            );
        }
    }
    for notice in &output.notices {
        ui.label(
            Type::Small
                .wrapped(words::notice(*notice))
                .color(TEXT.color(&palette)),
        );
    }
    if let Some(test) = &output.test {
        ui.add_space(space::S);
        let principal = output
            .connection
            .as_ref()
            .map_or_else(|| tr!("Unknown"), super::super::connections::principal);
        report::show(
            ui,
            &screens.links(),
            test,
            &principal,
            project,
            crate::app::overview::formatting(screens),
        );
    }
}
