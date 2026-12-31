//! The signed-in Google accounts as Home shows them: the accounts, the projects each reaches, and
//! what adding a project and signing out are at (UX-363, CON-102, CON-106).
//!
//! Moved from `firecraft-ui`'s `app/google.rs`, without what draws.

use firecraft_engine::commands::connections::remove::Revocation;
use firecraft_engine::commands::connections::{
    AddOutput, AddProject, AddProjectParams, CredentialUsers, CredentialUsersOutput, NotSaved,
    RemoveCredential, RemoveCredentialOutput, RemoveCredentialParams, StayReason, Stayed,
};
use firecraft_engine::commands::google::{
    Answer, AnswerOutput, AnswerParams, AnswerSignIn, DecisionKind, DecisionView, ListAccounts,
    ListAccountsOutput, ListAccountsParams,
};
use firecraft_engine::commands::projects::{List, ListParams, ProjectView};
use firecraft_engine::connections::google::{
    AccountView, DECISION_EXPIRED, MANUAL_REVOCATION_PAGE, NO_DECISION,
};
use firecraft_engine::connections::view::Tag;
use firecraft_engine::{
    CONFIRMATION_REQUIRED, Changes, Given, Going, Invocation, Invoker, STORE_UNAVAILABLE,
    StatedChange, StoreState,
};
use firecraft_i18n::tr;
use firecraft_model::{Category, Error};

use crate::app::add::google::{Ending, ended_meanwhile, ending_of};
use crate::app::confirming::overtaken;
use crate::app::connections::Connections;
use crate::app::following::{all_ended, ended};
use crate::app::google::{Listing, Statement, address, failure, found, project_matches};
use crate::app::view::{self, ErrorReport, Load};
use crate::status::Status;

/// The tags a project of an account can have (CON-003).
pub const TAGS: [Tag; 3] = [Tag::Production, Tag::Staging, Tag::Development];

/// Adding a project of an account (UX-363, CON-003, CON-102).
#[derive(Default)]
pub struct Adding {
    /// The account, and the project as listed, or `None` for a project ID typed (CON-102).
    pub target: Option<(AccountView, Option<ProjectView>)>,
    running: Option<Invocation<AddOutput>>,
    pub problem: Option<ErrorReport>,
}

impl Adding {
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running.is_some()
    }
}

/// Signing an account out (CON-106, CON-109, SEC-124).
#[derive(Default)]
pub struct SignOut {
    pub target: Option<AccountView>,
    pub statement: Option<Load<Statement>>,
    /// The connections that go with it, with where each led and its tag when the question was asked.
    /// Which they are, and what one is that is not listed, the engine says (LOC-015). None until
    /// then.
    pub going: Option<Vec<Going>>,
    asking: Option<Invocation<RemoveCredentialOutput>>,
    asking_going: Option<Invocation<CredentialUsersOutput>>,
    /// The accounts being signed out, each until its own answer.
    running: Vec<(AccountView, Invocation<RemoveCredentialOutput>)>,
}

impl SignOut {
    /// Whether the account `id` is being signed out.
    #[must_use]
    pub fn runs(&self, id: &str) -> bool {
        self.running.iter().any(|(account, _)| account.id == id)
    }
}

/// What signing out ended in, shown above the accounts until the next action.
#[derive(Clone, Debug)]
pub enum Outcome {
    Said(Status, String),
    /// What failed, as the one place that reports errors made it (ARC-050).
    Failed(ErrorReport),
    /// The revocation could not be confirmed: the page where the access is removed by hand.
    Unconfirmed {
        address: String,
        page: String,
    },
    /// The sign-out failed after Google was asked to end the access, and the page where that is done
    /// by hand when Google did not confirm it.
    Unfinished {
        report: ErrorReport,
        page: Option<String>,
    },
    /// A sign-in whose question was closed was not kept: the page where its access is removed.
    Declined {
        page: String,
    },
}

/// The accounts as Home shows them.
#[derive(Default)]
pub struct Accounts {
    load: Option<Load<Vec<AccountView>>>,
    reading: Option<Invocation<ListAccountsOutput>>,
    stale: bool,
    listings: Vec<(String, Listing)>,
    /// Accounts whose projects are listed once, by themselves, as soon as they are read.
    list_soon: Vec<String>,
    pub adding: Adding,
    pub sign_out: SignOut,
    /// How the last actions ended: more than one when they ended after each other's start.
    pub outcomes: Vec<Outcome>,
    /// The answers on their way to sign-ins whose question was closed.
    answering: Vec<Invocation<AnswerOutput>>,
    /// The connection a project added from an account became, to open once it is listed.
    pub added: Option<String>,
}

impl Accounts {
    /// Takes in this frame's store `state` and `changes`, asks for the accounts when they are
    /// stale, and takes in what has ended.
    pub fn follow(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        changes: &Changes,
        previous: &StoreState,
    ) {
        if !state.is_open() {
            self.load = None;
            self.reading = None;
            self.stale = false;
            self.listings.clear();
            return;
        }
        if self.load.is_none()
            || state != previous
            || !changes.connections.is_empty()
            || changes.erased
            || !changes.cleared.is_empty()
        {
            self.stale = true;
        }
        if let Some(reading) = &mut self.reading
            && let Some(result) = ended(reading)
        {
            self.reading = None;
            match result {
                Ok(output) => {
                    // A listing of an account that went goes with it.
                    self.listings
                        .retain(|(id, _)| output.accounts.iter().any(|account| account.id == *id));
                    self.load = Some(Load::Ready(output.accounts));
                }
                Err(error) if error.code() == STORE_UNAVAILABLE => self.stale = true,
                Err(error) => {
                    self.load = Some(Load::Failed(view::report(
                        &error,
                        &tr!("Your signed-in Google accounts could not be read."),
                    )));
                }
            }
        }
        if self.stale && self.reading.is_none() {
            self.stale = false;
            self.reading = Some(engine.call::<ListAccounts>(ListAccountsParams {}));
        }
        if self.reading.is_none() {
            let soon = std::mem::take(&mut self.list_soon);
            for id in soon {
                if self.account(&id).is_some() {
                    self.list(engine, &id);
                } else {
                    self.list_soon.push(id);
                }
            }
        }
        self.follow_listings();
        self.follow_actions();
    }

    fn follow_listings(&mut self) {
        for (_, listing) in &mut self.listings {
            if let Listing::Running(running) = listing
                && let Some(result) = ended(running)
            {
                // A listing that finds Google ended the sign-in, or that the account is well
                // again, is announced by the engine (`Changes.connections.accounts`), and the
                // accounts are read again then; a listing that changed nothing reads nothing.
                *listing = match result {
                    Ok(output) => Listing::Listed(Box::new(output)),
                    Err(error) if error.category() == Category::Cancelled => Listing::Cancelled,
                    Err(error) => Listing::Failed(view::stated(
                        &error,
                        tr!(
                            "The projects could not be listed: {failure}.",
                            failure = failure(&error)
                        ),
                    )),
                };
            }
        }
    }

    /// Takes in which connections go with the account of the open question. One of them may only not
    /// be readable now: it goes too, and is what the engine says it is (LOC-015).
    pub(super) fn follow_going(&mut self, connections: &Connections) {
        let asking = self.sign_out.asking_going.as_mut();
        let Some(result) = asking.and_then(ended) else {
            return;
        };
        self.sign_out.asking_going = None;
        match result {
            Ok(output) => {
                let going = output.going.into_iter().map(|going| {
                    let listed = connections.get(&going.connection);
                    listed.map_or(going, Going::of)
                });
                self.sign_out.going = Some(going.collect());
            }
            Err(error) => {
                let what = tr!("What signing out would do could not be read.");
                self.sign_out.asking = None;
                self.sign_out.statement = Some(Load::Failed(view::report(&error, &what)));
            }
        }
    }

    fn follow_actions(&mut self) {
        if let Some(asking) = &mut self.sign_out.asking
            && let Some(result) = ended(asking)
        {
            self.sign_out.asking = None;
            let what = tr!("What signing out would do could not be read.");
            self.sign_out.statement = Some(match result {
                Err(error) => Statement::of(&error)
                    .map_or_else(|| Load::Failed(view::report(&error, &what)), Load::Ready),
                // The engine signs out only with the confirmation; it never ran here.
                Ok(_) => Load::Failed(view::report(
                    &Error::new(Category::Internal, CONFIRMATION_REQUIRED),
                    &what,
                )),
            });
        }
        for (account, result) in all_ended(&mut self.sign_out.running) {
            self.stale = true;
            self.outcomes.extend(signed_out(address(&account), result));
        }
        let mut answers = Vec::new();
        self.answering.retain_mut(|running| {
            let result = ended(running);
            let runs = result.is_none();
            answers.extend(result);
            runs
        });
        for answer in answers {
            match answer {
                Ok(AnswerOutput::Declined { manual_page }) => {
                    self.outcomes.push(Outcome::Declined {
                        page: manual_page.to_owned(),
                    });
                }
                Ok(AnswerOutput::Kept { account }) => self.kept(&account.id),
                Ok(AnswerOutput::Replaced { .. } | AnswerOutput::KeptHeld { .. }) => {
                    self.stale = true;
                }
                // Nothing was held any more: the time of the question was over.
                Err(error) if [NO_DECISION, DECISION_EXPIRED].contains(&error.code()) => {}
                Err(error) if ended_meanwhile(&error) => {
                    self.stale = true;
                    if let Ending::Said { status, text } = ending_of(&error) {
                        self.outcomes.push(Outcome::Said(status, text));
                    }
                }
                Err(error) => self.outcomes.push(Outcome::Failed(view::stated(
                    &error,
                    tr!(
                        "The account was not kept: {failure}.",
                        failure = failure(&error)
                    ),
                ))),
            }
        }
        if let Some(running) = &mut self.adding.running
            && let Some(result) = ended(running)
        {
            self.adding.running = None;
            match result {
                Ok(output) => {
                    if let Some(connection) = &output.connection {
                        let added = self
                            .adding
                            .target
                            .as_ref()
                            .map(|(account, _)| account.id.clone());
                        if let Some(account) = added {
                            self.mark_added(&account, &connection.project_id);
                        }
                        self.adding.target = None;
                        self.added = Some(connection.id.clone());
                    } else if output.not_saved == Some(NotSaved::ProjectUnknown) {
                        self.adding.problem = Some(view::said(tr!(
                            "Google does not know this project for this account, so nothing was \
                             saved. Check the project ID, or type another one."
                        )));
                    } else {
                        self.adding.problem = Some(view::said(tr!(
                            "The project was not added; the test did not let it be saved."
                        )));
                    }
                }
                Err(error) => {
                    self.adding.problem = Some(view::stated(
                        &error,
                        tr!(
                            "The project was not added: {failure}.",
                            failure = failure(&error)
                        ),
                    ));
                }
            }
        }
    }

    /// The accounts, once read.
    pub fn listed(&self) -> &[AccountView] {
        match &self.load {
            Some(Load::Ready(accounts)) => accounts,
            _ => &[],
        }
    }

    /// Whether the accounts have been read, so that an empty list means there is none.
    pub const fn read(&self) -> bool {
        matches!(self.load, Some(Load::Ready(_)))
    }

    /// The account `id`, once read.
    pub fn account(&self, id: &str) -> Option<&AccountView> {
        self.listed().iter().find(|account| account.id == id)
    }

    /// Reads the accounts again at the next frame: one was kept, changed or signed out.
    pub fn refresh(&mut self) {
        self.stale = true;
    }

    /// The account `id` was just kept: Home lists it, and lists its projects once (UX-363).
    pub fn kept(&mut self, id: &str) {
        self.stale = true;
        self.list_soon.push(id.to_owned());
    }

    /// Lists the projects of the account `id` (UX-363, CON-024), replacing an earlier listing.
    pub fn list(&mut self, engine: &Invoker, id: &str) {
        let running = engine.call::<List>(ListParams {
            connection: None,
            account: Some(id.to_owned()),
            decision: None,
        });
        self.listings.retain(|(listed, _)| listed != id);
        self.listings
            .push((id.to_owned(), Listing::Running(running)));
    }

    pub fn listing(&self, id: &str) -> Option<&Listing> {
        self.listings
            .iter()
            .find(|(listed, _)| listed == id)
            .map(|(_, listing)| listing)
    }

    /// The project `project` of the account `id` is a connection now: it leaves the account's
    /// "not added" list (UX-363).
    fn mark_added(&mut self, id: &str, project: &str) {
        for (listed, listing) in &mut self.listings {
            if listed == id
                && let Listing::Listed(output) = listing
            {
                for view in &mut output.projects {
                    if view.project_id.details == project {
                        view.added = true;
                    }
                }
            }
        }
    }
}

impl Accounts {
    /// The projects of `id` that are listed and are no connection yet.
    pub fn offered(&self, id: &str) -> impl Iterator<Item = &ProjectView> {
        let projects = match self.listing(id) {
            Some(Listing::Listed(output)) => output.projects.as_slice(),
            _ => &[],
        };
        projects.iter().filter(|project| !project.added)
    }

    /// How many entries Home shows for the accounts: each account and its listed projects.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.listed()
            .iter()
            .map(|account| self.offered(&account.id).count().saturating_add(1))
            .sum()
    }

    /// The accounts that `search` finds, by their address or by a project of theirs.
    #[must_use]
    pub fn found(&self, search: &str) -> Vec<&AccountView> {
        self.listed()
            .iter()
            .filter(|account| {
                found(&address(account), search)
                    || self
                        .offered(&account.id)
                        .any(|project| project_matches(project, search))
            })
            .collect()
    }

    /// Stops the listing of `id`'s projects.
    pub fn cancel_listing(&self, id: &str) {
        if let Some(Listing::Running(running)) = self.listing(id) {
            running.cancel();
        }
    }

    /// Asks which tag a project of the account `id` has, before it is added: the listed project
    /// `project`, or one whose ID is typed.
    pub fn ask_add(&mut self, id: &str, project: Option<&str>) {
        let Some(account) = self.account(id).cloned() else {
            return;
        };
        let project = project.and_then(|wanted| {
            self.offered(id)
                .find(|listed| listed.project_id.details == wanted)
                .cloned()
        });
        self.adding = Adding {
            target: Some((account, project)),
            ..Adding::default()
        };
    }

    /// Adds the project asked for, with `typed` as its ID when it is not a listed one.
    pub fn add(&mut self, engine: &Invoker, typed: &str, environment: Tag) {
        let Some((account, project)) = &self.adding.target else {
            return;
        };
        let project_id = match project {
            Some(project) => project.project_id.details.clone(),
            None => typed.trim().to_owned(),
        };
        if project_id.is_empty() || self.adding.running.is_some() {
            return;
        }
        if self.sign_out.runs(&account.id) {
            self.adding.problem = Some(view::said(tr!(
                "{address} is being signed out, so no project can be added from it.",
                address = address(account)
            )));
            return;
        }
        let running = engine.call::<AddProject>(AddProjectParams {
            from: None,
            account: Some(account.id.clone()),
            project_id,
            name: None,
            environment: Some(environment),
            read_only: false,
        });
        self.adding.problem = None;
        self.adding.running = Some(running);
    }

    /// Drops the question which project to add, and stops the adding.
    pub fn cancel_add(&mut self) {
        if let Some(running) = self.adding.running.take() {
            running.cancel();
        }
        self.adding = Adding::default();
    }

    /// Asks the engine what signing `id` out would do, for the dialog that confirms it
    /// (CON-109).
    pub fn ask_sign_out(&mut self, engine: &Invoker, id: &str) {
        let Some(account) = self.account(id).cloned() else {
            return;
        };
        self.sign_out.target = Some(account);
        self.outcomes.clear();
        self.ask_again(engine);
    }

    /// Asks once more what the open question says, since what it depends on changed.
    pub(super) fn ask_again(&mut self, engine: &Invoker) {
        let Some(account) = &self.sign_out.target else {
            return;
        };
        let params = RemoveCredentialParams {
            connection: None,
            account: Some(account.id.clone()),
        };
        self.sign_out.going = None;
        self.sign_out.asking_going = Some(engine.call::<CredentialUsers>(params.clone()));
        self.sign_out.asking = Some(engine.call::<RemoveCredential>(params));
        self.sign_out.statement = Some(Load::Loading);
    }

    /// Signs the account of the open dialog out, once its statement was read.
    pub fn sign_out(&mut self, engine: &Invoker) {
        if let (Some(target), Some(Load::Ready(statement)), Some(going)) = (
            &self.sign_out.target,
            &self.sign_out.statement,
            &self.sign_out.going,
        ) {
            let texts = vec![statement.confirm_text(target)];
            let given = Given::of(texts, vec![StatedChange::removed_with_credential(going)]);
            let running = engine.call_confirming::<RemoveCredential>(
                RemoveCredentialParams {
                    connection: None,
                    account: Some(target.id.clone()),
                },
                given,
            );
            self.sign_out.running.push((target.clone(), running));
            self.cancel_sign_out();
        }
    }

    /// Declines the sign-in whose `decision` was left without an answer (CON-132): nothing of it
    /// is kept.
    pub fn decline(&mut self, engine: &Invoker, decision: &DecisionView) {
        let answer = match decision.asks {
            DecisionKind::KeepNewAccount => Answer::Decline,
            DecisionKind::ReplaceOrKeep => Answer::KeepHeld,
        };
        self.answering
            .push(engine.call::<AnswerSignIn>(AnswerParams {
                decision: decision.id.clone(),
                answer,
            }));
    }

    /// Follows the answer to a sign-in whose question was closed before it came.
    pub fn answered(&mut self, answering: Invocation<AnswerOutput>) {
        self.answering.push(answering);
    }

    /// Closes the question whether to sign out.
    pub fn cancel_sign_out(&mut self) {
        self.sign_out.target = None;
        self.sign_out.statement = None;
        self.sign_out.asking = None;
        self.sign_out.asking_going = None;
        self.sign_out.going = None;
    }
}

/// How signing `address` out ended, and that another sign-in of the account is still held.
fn signed_out(address: String, result: Result<RemoveCredentialOutput, Error>) -> Vec<Outcome> {
    let others = result.as_ref().map_or(0, |output| output.others);
    let held = (others > 0).then(|| {
        let text = tr!(
            one: "FireCraft still holds {count} other sign-in of {address}, with another client. \
                  Sign it out by itself.",
            other: "FireCraft still holds {count} other sign-ins of {address}, with other clients. \
                    Sign each out by itself.",
            count = others,
            address = address.as_str(),
        );
        Outcome::Said(Status::Info, text)
    });
    let stayed = result.as_ref().map_or(&[][..], |output| &output.stayed);
    let left = left_behind(stayed).map(|text| Outcome::Said(Status::Warning, text));
    std::iter::once(ended_in(address, result))
        .chain(held)
        .chain(left)
        .collect()
}

/// Which connections of a signed-out account stay, each with why, since it was not as the question
/// named it, and that it needs a sign-in when it has no credential any more (CON-106); `None` when
/// none does.
#[must_use]
pub fn left_behind(stayed: &[Stayed]) -> Option<String> {
    let told = stayed.iter().map(|one| {
        let name = one.name.as_str();
        let why = match one.reason {
            StayReason::NotNamed => tr!(
                "{name} was not removed, because the question did not name it.",
                name = name
            ),
            StayReason::NotItsUser => tr!(
                "{name} was not removed, because it no longer uses the account.",
                name = name
            ),
            StayReason::AnotherPlace => tr!(
                "{name} was not removed, because it leads elsewhere than the question said.",
                name = name
            ),
            StayReason::AnotherTag => tr!(
                "{name} was not removed, because it has another environment tag than the question \
                 said.",
                name = name
            ),
            StayReason::AnotherName => tr!(
                "{name} was not removed, because it has another name than the question said.",
                name = name
            ),
        };
        if one.needs_sign_in {
            tr!("{why} It needs a sign-in.", why = why)
        } else {
            why
        }
    });
    let told: Vec<String> = told.collect();
    (!told.is_empty()).then(|| told.join(" "))
}

/// What to say of a sign-out of `address` that failed with `error` after the attempt to end the access
/// at Google, and the page where that is done by hand when Google did not confirm it (CON-106); `None`
/// when it failed before.
#[must_use]
pub fn unfinished(address: &str, error: &Error) -> Option<(ErrorReport, Option<String>)> {
    let failure = failure(error);
    let (sentence, page) = match Revocation::before(error)? {
        Revocation::Confirmed => (
            tr!(
                "Google confirmed that the access of {address} ended, but FireCraft could not \
                 remove the account from this device: {failure}. Sign it out again to remove it. \
                 Google may not confirm it a second time, since the access has ended already.",
                address = address,
                failure = failure
            ),
            None,
        ),
        Revocation::AlreadyEndedByGoogle => (
            tr!(
                "Google had already ended the access of {address}, but FireCraft could not remove \
                 the account from this device: {failure}. Sign it out again to remove it.",
                address = address,
                failure = failure
            ),
            None,
        ),
        Revocation::NotConfirmed => (
            tr!(
                "Google did not confirm that the access of {address} ended, and FireCraft could not \
                 remove the account from this device: {failure}. Sign it out again to remove it, and \
                 remove FireCraft's access by hand on this page of your Google Account:",
                address = address,
                failure = failure
            ),
            Some(MANUAL_REVOCATION_PAGE.to_owned()),
        ),
    };
    Some((view::stated_alone(error, sentence), page))
}

fn ended_in(address: String, result: Result<RemoveCredentialOutput, Error>) -> Outcome {
    let told = result.as_ref().err();
    if let Some((report, page)) = told.and_then(|error| unfinished(&address, error)) {
        return Outcome::Unfinished { report, page };
    }
    match result {
        Ok(output) => match output.revocation {
            Some(Revocation::Confirmed) => Outcome::Said(
                Status::Success,
                tr!(
                    "{address} is signed out, and Google confirmed that its access ended.",
                    address = address
                ),
            ),
            Some(Revocation::AlreadyEndedByGoogle) => Outcome::Said(
                Status::Success,
                tr!(
                    "{address} is signed out. Google had already ended its access, so \
                             nothing was sent.",
                    address = address
                ),
            ),
            Some(Revocation::NotConfirmed) | None => Outcome::Unconfirmed {
                address,
                page: output.manual_page.unwrap_or_default().to_owned(),
            },
        },
        Err(error) => Outcome::Failed(match overtaken(&error) {
            Some(overtaken) => view::stated_alone(&error, overtaken),
            None => view::stated(
                &error,
                tr!(
                    "{address} was not signed out: {failure}.",
                    address = address,
                    failure = failure(&error)
                ),
            ),
        }),
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::*;

    /// A sign-out removes only what its question named: that others stay, and what they need, is
    /// said beside how it ended (CON-106).
    #[test]
    fn a_connection_that_outlives_a_sign_out_is_told_of() {
        covers!("CON-106");
        let ended = |stayed: Vec<Stayed>| {
            let output = RemoveCredentialOutput {
                removed: vec!["one".to_owned()],
                revocation: Some(Revocation::Confirmed),
                manual_page: None,
                others: 0,
                perhaps: 0,
                left: stayed.iter().map(|one| one.connection.clone()).collect(),
                stayed,
            };
            signed_out("user@example.com".to_owned(), Ok(output))
        };
        let stays = |name: &str, reason, needs_sign_in| Stayed {
            connection: format!("id of {name}"),
            name: name.to_owned(),
            reason,
            needs_sign_in,
        };
        assert_eq!(ended(Vec::new()).len(), 1);
        let told = ended(vec![
            stays("Shop", StayReason::AnotherTag, true),
            stays("Archive", StayReason::AnotherPlace, true),
            stays("Reports", StayReason::NotItsUser, false),
        ]);
        let [
            Outcome::Said(Status::Success, _),
            Outcome::Said(Status::Warning, left),
        ] = &told[..]
        else {
            panic!("{} outcomes", told.len());
        };
        assert_eq!(
            left,
            "Shop was not removed, because it has another environment tag than the question said. \
             It needs a sign-in. Archive was not removed, because it leads elsewhere than the \
             question said. It needs a sign-in. Reports was not removed, because it no longer uses \
             the account."
        );
    }
}
