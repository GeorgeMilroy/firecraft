//! The Google Cloud CLI's sign-in: the program's location, which is confirmed before anything is
//! run, the account it names, and the project it is kept with, or the saved connection that it is
//! given to (spec 003, section 5; CON-101, LOC-041).
//!
//! Taken from `firecraft-ui`'s `app/add/gcloud.rs`, without what draws.

use firecraft_engine::commands::connections::AddOutput;
use firecraft_engine::commands::gcloud::{
    AddGcloud, AddGcloudOutput, AddGcloudParams, AnswerGcloud, AnswerGcloudOutput,
    AnswerGcloudParams, ConfirmGcloudLocation, ConfirmLocationOutput, ConfirmLocationParams,
    GcloudAnswer, GcloudDecision,
};
use firecraft_engine::commands::projects::{List, ListOutput, ListParams};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{Given, Invocation, LeadsTo, Options};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::Field;
use crate::app::add::Form;
use crate::app::add::gcloud::{
    Failure, ends, failure, gives_confirmed, gives_holds, gives_overtaken,
};
use crate::app::following::ended;
use crate::app::front::Front;

pub enum Step {
    /// The program is looked for; nothing is run.
    Examining,
    /// The location waits to be confirmed.
    Location(Box<GcloudDecision>),
    /// The program runs, to say whose token it prints.
    Running,
    /// The account waits to be kept with a project, or declined.
    Account(Box<GcloudDecision>),
    /// The account waits to be given to the saved connection that the decision names, or declined.
    Give(Box<GcloudDecision>),
    /// The answer is on its way; keeping it tests the connection.
    Answering(Box<GcloudDecision>),
    Added(Box<AddOutput>),
    /// The connection has the location and the account.
    Given(Box<ConnectionView>),
    Declined,
    Failed(Failure),
    /// The location was confirmed again, for this many connections.
    Confirmed(usize),
}

/// The projects of the account that waits.
pub enum Listing {
    None,
    Running(Invocation<ListOutput>),
    /// The IDs, and whether they are all there are.
    Listed(Vec<String>, bool),
    Refused(String),
}

/// See the module documentation.
pub struct Flow {
    step: Step,
    /// The connection that the location is confirmed for, as it was when the dialog opened.
    of: Option<Box<ConnectionView>>,
    adding: Option<Invocation<AddGcloudOutput>>,
    confirming: Option<Invocation<ConfirmLocationOutput>>,
    answering: Option<Invocation<AnswerGcloudOutput>>,
    listing: Listing,
    pub(super) location: String,
    problem: Option<String>,
}

impl Flow {
    pub(super) fn new(of: Option<Box<ConnectionView>>, front: &Front) -> Self {
        let mut flow = Self {
            step: Step::Examining,
            of,
            adding: None,
            confirming: None,
            answering: None,
            listing: Listing::None,
            location: String::new(),
            problem: None,
        };
        flow.examine(None, front);
        flow
    }

    #[must_use]
    pub const fn step(&self) -> &Step {
        &self.step
    }

    #[must_use]
    pub const fn listing(&self) -> &Listing {
        &self.listing
    }

    pub(super) const fn problem(&self) -> Option<&String> {
        self.problem.as_ref()
    }

    pub(super) fn asks(&self) -> Vec<Field> {
        match self.step {
            Step::Location(_) | Step::Failed(_) => vec![Field::Location],
            Step::Account(_) => vec![Field::Project, Field::Name],
            _ => Vec::new(),
        }
    }

    pub(super) fn saved(&self) -> Option<String> {
        match &self.step {
            Step::Added(output) => output.connection.as_ref().map(|view| view.id.clone()),
            Step::Given(view) => Some(view.id.clone()),
            Step::Confirmed(_) => self.of.as_ref().map(|view| view.id.clone()),
            _ => None,
        }
    }

    pub(super) fn end(&mut self) {
        if let Some(adding) = self.adding.take() {
            adding.cancel();
        }
        if let Some(confirming) = self.confirming.take() {
            confirming.cancel();
        }
        if let Some(answering) = self.answering.take() {
            answering.cancel();
        }
        if let Listing::Running(listing) = &self.listing {
            listing.cancel();
        }
    }

    fn examine(&mut self, location: Option<String>, front: &Front) {
        self.problem = None;
        self.listing = Listing::None;
        self.step = Step::Examining;
        let of = self.of.as_deref();
        let given = Given::default();
        self.adding = Some(front.engine.call_confirming::<AddGcloud>(
            AddGcloudParams {
                location,
                connection: of.map(|view| view.id.clone()),
            },
            // What is confirmed for a connection is for the project it led to (LOC-041).
            of.map_or(given.clone(), |view| given.prepared_for(LeadsTo::of(view))),
        ));
    }

    /// Looks for the program again.
    pub fn start_again(&mut self, front: &Front) {
        self.examine(None, front);
    }

    /// Looks at the path typed.
    pub fn use_location(&mut self, front: &Front) {
        let typed = self.location.trim();
        if !typed.is_empty() {
            self.examine(Some(typed.to_owned()), front);
        }
    }

    /// Runs the program at the location shown, which the user confirmed.
    pub fn run(&mut self, front: &Front) {
        if let Step::Location(decision) = &self.step {
            let options = Options::default().confirmed(decision.location.details.clone());
            let params = ConfirmLocationParams {
                decision: Some(decision.id.clone()),
                location: None,
                keep: None,
            };
            self.confirming = Some(
                front
                    .engine
                    .call_with::<ConfirmGcloudLocation>(params, options),
            );
            self.step = Step::Running;
        }
    }

    pub fn list_projects(&mut self, front: &Front) {
        if let Step::Account(decision) = &self.step {
            self.listing = Listing::Running(front.engine.call::<List>(ListParams {
                connection: None,
                account: None,
                decision: Some(decision.id.clone()),
            }));
        }
    }

    pub fn answer(&mut self, answer: GcloudAnswer, form: &Form, front: &Front) {
        self.step = match std::mem::replace(&mut self.step, Step::Declined) {
            Step::Account(decision) => {
                self.problem = None;
                self.answering = Some(front.engine.call::<AnswerGcloud>(AnswerGcloudParams {
                    decision: decision.id.clone(),
                    answer,
                    project_id: form.project(),
                    name: form.name(),
                    environment: form.tag(),
                    read_only: form.read_only,
                }));
                Step::Answering(decision)
            }
            other => other,
        };
    }

    /// Gives the account shown to the saved connection, or declines it.
    pub fn answer_gives(&mut self, answer: GcloudAnswer, front: &Front) {
        self.step = match std::mem::replace(&mut self.step, Step::Declined) {
            Step::Give(decision) => {
                self.problem = None;
                let gives = decision.gives.as_deref();
                let given = gives
                    .filter(|_| answer == GcloudAnswer::Keep)
                    .map(gives_confirmed);
                let params = AnswerGcloudParams {
                    decision: decision.id.clone(),
                    answer,
                    project_id: None,
                    name: None,
                    environment: None,
                    read_only: false,
                };
                self.answering = Some(
                    front
                        .engine
                        .call_confirming::<AnswerGcloud>(params, given.unwrap_or_default()),
                );
                Step::Answering(decision)
            }
            other => other,
        };
    }

    pub(super) fn follow(&mut self, form: &Form, front: &Front) {
        self.take_in(form);
        // The question is about the connection as it was shown (SEC-051).
        if let Step::Give(decision) = &self.step
            && let Some(gives) = &decision.gives
            && !gives_holds(gives, front.connections.get(&gives.connection.id))
        {
            self.step = Step::Failed(gives_overtaken(&gives.connection.name));
        }
    }

    fn take_in(&mut self, form: &Form) {
        if let Some(result) = self.adding.as_mut().and_then(ended) {
            self.adding = None;
            self.step = match result {
                Ok(output) => Step::Location(Box::new(output.decision)),
                Err(error) => Step::Failed(failure(&error)),
            };
        }
        if let Some(result) = self.confirming.as_mut().and_then(ended) {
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
        if let Some(result) = self.answering.as_mut().and_then(ended) {
            self.answering = None;
            self.answered(result, form);
        }
        if let Listing::Running(listing) = &mut self.listing
            && let Some(result) = ended(listing)
        {
            self.listing = match result {
                Ok(output) if output.refused.is_some() => Listing::Refused(tr!(
                    "Google refused the listing. Type the project ID instead."
                )),
                Ok(output) => Listing::Listed(
                    output
                        .projects
                        .into_iter()
                        .map(|project| project.project_id.shown)
                        .collect(),
                    output.complete,
                ),
                Err(error) => Listing::Refused(failure(&error).text),
            };
        }
    }

    fn answered(&mut self, result: Result<AnswerGcloudOutput, Error>, form: &Form) {
        let waiting = match std::mem::replace(&mut self.step, Step::Declined) {
            Step::Answering(decision) => Some(decision),
            _ => None,
        };
        self.step = match (result, waiting) {
            (Ok(AnswerGcloudOutput::Declined), _) => Step::Declined,
            (Ok(AnswerGcloudOutput::Given { connection }), _) => Step::Given(connection),
            (Ok(AnswerGcloudOutput::Added { added }), Some(decision))
                if added.connection.is_none() =>
            {
                self.problem = Some(tr!(
                    "Nothing was saved: Google does not know the project {project} for this \
                     account. Check the project ID, or choose another one.",
                    project = form.project.trim()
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
}
