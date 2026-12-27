//! What the overview of a connection keeps between frames: the test it runs, the project list it
//! reads again, and the account of the Google Cloud CLI it asks about (UX-361, CON-021, CON-110).
//!
//! Moved from `firecraft-ui`'s `app/overview.rs`, without what draws.

use firecraft_engine::commands::connections::{Test, TestOutput, TestParams};
use firecraft_engine::commands::gcloud::{
    ConfirmPrincipal, ConfirmPrincipalOutput, ConfirmPrincipalParams, SwitchPrincipal,
    SwitchPrincipalOutput, SwitchPrincipalParams,
};
use firecraft_engine::commands::projects::{List, ListOutput, ListParams};
use firecraft_engine::connections::gcloud::NO_SWITCH_OFFERED;
use firecraft_engine::connections::view::{ConnectionView, Shown, Tag};
use firecraft_engine::{Given, Invocation, Invoker, LeadsTo};
use firecraft_i18n::tr;
use firecraft_model::Category;

use crate::app::add::words::failure as failure_words;
use crate::app::confirming::overtaken;
use crate::app::connections::{self, Connections};
use crate::app::following::ended;
use crate::app::overview::{changed_meanwhile, refreshed};
use crate::app::view::{self, ErrorReport};
use crate::status::Status;

/// The overview's test, kept between frames.
#[derive(Default)]
pub struct Overview {
    /// The test running, and the connection it tests.
    testing: Option<(String, Invocation<TestOutput>)>,
    /// A test that ended without a report: why, and of which connection.
    pub failed: Option<(String, ErrorReport)>,
    /// The connection as its last test returned it, until the listing has caught up.
    fresh: Option<ConnectionView>,
    /// A Google Cloud CLI connection whose offered account is being confirmed as its principal
    /// (CON-021): the connection, and `connections.confirm_principal`.
    confirming: Option<(String, Invocation<ConfirmPrincipalOutput>)>,
    /// The offers the user chose to keep waiting on, in this session: the connection and the
    /// address offered. A new address is offered again.
    pub waiting: Vec<(String, String)>,
    /// Why confirming an account did not work, for the connection named.
    pub principal_problem: Option<(String, String)>,
    /// The project list of a connection's credential being read again (CON-110): the
    /// connection, and `projects.list`.
    refreshing: Option<(String, Invocation<ListOutput>)>,
    /// What the last refresh found, for the connection named: how it is said, and the sentence.
    pub refreshed: Option<(String, Status, String)>,
    /// The switch of a Google Cloud CLI connection to the account its token now names
    /// (CON-021), from the reading of both accounts to the answer of the confirmed switch.
    pub switch: Option<Switch>,
    /// What the last switch did, for the connection named.
    pub switched: Option<(String, String)>,
}

/// A switch of a Google Cloud CLI connection's account (CON-021).
pub struct Switch {
    /// The connection, and its name as the overview showed it.
    pub connection: String,
    pub name: String,
    /// Its environment tag as the overview showed it.
    environment: Tag,
    /// Where it led when it was asked about.
    leads: LeadsTo,
    pub step: SwitchStep,
}

/// Where a switch is.
pub enum SwitchStep {
    /// `connections.switch_principal` without the accounts: it names both and saves nothing.
    Reading(Invocation<SwitchPrincipalOutput>),
    /// Both accounts, as the engine named them, for the user to confirm.
    Confirm { principal: Shown, account: Shown },
    /// `connections.switch_principal` with both accounts: the switch itself.
    Saving(Invocation<SwitchPrincipalOutput>),
}

impl Overview {
    /// Stops the test of `id`, if it runs.
    pub fn cancel_test(&self, id: &str) {
        if let Some((testing, running)) = &self.testing
            && testing == id
        {
            running.cancel();
        }
    }

    /// Runs the connection test of `id` (UX-361), unless one is running for it already.
    pub fn test(&mut self, engine: &Invoker, id: &str) {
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
    pub fn running(&self, id: &str) -> bool {
        self.testing
            .as_ref()
            .is_some_and(|(testing, _)| testing == id)
    }

    /// Takes in a test that has ended, and lets go of a connection the listing has caught up
    /// with.
    pub fn follow(&mut self, connections: &Connections) {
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
                        overtaken(&error).unwrap_or_else(|| tr!(
                            "The account was not confirmed: {failure}. Test the connection again \
                             to see what the Google Cloud CLI names now.",
                            failure = failure_words(&error)
                        )),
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
                        failure = failure_words(&error)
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
    pub fn refresh(&mut self, engine: &Invoker, id: &str) {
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
    pub fn confirm_account(&mut self, engine: &Invoker, view: &ConnectionView) {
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
        let params = ConfirmPrincipalParams {
            connection: view.id.clone(),
            address: offered.details.clone(),
        };
        let given = Given::default().prepared_for(LeadsTo::of(view));
        let invocation = engine.call_confirming::<ConfirmPrincipal>(params, given);
        self.principal_problem = None;
        self.confirming = Some((view.id.clone(), invocation));
    }

    /// Reads both accounts of the Google Cloud CLI connection `id` (CON-021) and opens the
    /// caution that names them; nothing is saved until the user confirms.
    pub fn ask_switch(&mut self, engine: &Invoker, view: &ConnectionView) {
        if let Some(switch) = self.switch.take() {
            switch.cancel();
        }
        self.principal_problem = None;
        self.switched = None;
        self.switch = Some(Switch {
            connection: view.id.clone(),
            name: view.name.clone(),
            environment: view.environment,
            leads: LeadsTo::of(view),
            step: SwitchStep::Reading(engine.call::<SwitchPrincipal>(SwitchPrincipalParams {
                connection: view.id.clone(),
                address: None,
                replaces: None,
            })),
        });
    }

    /// Closes the question which account to use when its connection leads elsewhere now, and gives
    /// back the name it had. A switch that was confirmed ends by itself: the engine refuses it.
    pub(super) fn close_elsewhere(&mut self, connections: &Connections) -> Option<String> {
        let switch = self.switch.as_ref()?;
        let now = connections.get(&switch.connection)?;
        if switch.leads == LeadsTo::of(now) || matches!(switch.step, SwitchStep::Saving(_)) {
            return None;
        }
        let name = switch.name.clone();
        self.cancel_switch();
        Some(name)
    }

    /// Whether the open question which account to use has to be put again, since its connection has
    /// another name or environment tag than it showed.
    pub(super) fn asks_anew(&mut self, connections: &Connections) -> bool {
        let Some(switch) = &mut self.switch else {
            return false;
        };
        let now = connections.get(&switch.connection);
        let other = |now: &&ConnectionView| {
            now.name != switch.name || now.environment != switch.environment
        };
        let Some(now) = now.filter(other) else {
            return false;
        };
        switch.name.clone_from(&now.name);
        switch.environment = now.environment;
        true
    }

    /// Takes in the answers of a switch. The question closes with the last one, so that how it
    /// ended is seen.
    fn follow_switch(&mut self) {
        let Some(switch) = &mut self.switch else {
            return;
        };
        let (SwitchStep::Reading(invocation) | SwitchStep::Saving(invocation)) = &mut switch.step
        else {
            return;
        };
        let Some(result) = ended(invocation) else {
            return;
        };
        let saving = matches!(switch.step, SwitchStep::Saving(_));
        let id = switch.connection.clone();
        match result {
            Ok(SwitchPrincipalOutput::ConfirmNeeded { principal, account }) if !saving => {
                switch.step = SwitchStep::Confirm { principal, account };
                return;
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
                    overtaken(&error).unwrap_or_else(|| {
                        tr!(
                            "The account was not switched: {failure}.",
                            failure = failure_words(&error)
                        )
                    }),
                ));
            }
        }
        self.switch = None;
    }
}

impl Switch {
    fn cancel(&self) {
        match &self.step {
            SwitchStep::Reading(invocation) | SwitchStep::Saving(invocation) => {
                invocation.cancel();
            }
            SwitchStep::Confirm { .. } => {}
        }
    }
}

impl Overview {
    /// The connection `id` as last known: its last test may be newer than the listing.
    #[must_use]
    pub fn current<'a>(
        &'a self,
        connections: &'a Connections,
        id: &str,
    ) -> Option<&'a ConnectionView> {
        self.fresh
            .as_ref()
            .filter(|fresh| fresh.id == id)
            .or_else(|| connections.known(id))
    }

    /// Whether the project list of `id`'s credential is being read again.
    #[must_use]
    pub fn is_refreshing(&self, id: &str) -> bool {
        self.refreshing
            .as_ref()
            .is_some_and(|(refreshing, _)| refreshing == id)
    }

    /// Whether the account offered to `id` is being confirmed.
    #[must_use]
    pub fn is_confirming(&self, id: &str) -> bool {
        self.confirming
            .as_ref()
            .is_some_and(|(confirming, _)| confirming == id)
    }

    /// Switches to the account the user confirmed (CON-021).
    pub fn confirm_switch(&mut self, engine: &Invoker) {
        let Some(switch) = &mut self.switch else {
            return;
        };
        if let SwitchStep::Confirm { principal, account } = &switch.step {
            let params = SwitchPrincipalParams {
                connection: switch.connection.clone(),
                address: Some(account.details.clone()),
                replaces: Some(principal.details.clone()),
            };
            let given = Given::default()
                .prepared_for(switch.leads.clone())
                .tagged(switch.environment);
            let saving = engine.call_confirming::<SwitchPrincipal>(params, given);
            switch.step = SwitchStep::Saving(saving);
        }
    }

    /// Closes the question which account to use, and stops what it waits for.
    pub fn cancel_switch(&mut self) {
        if let Some(switch) = self.switch.take() {
            switch.cancel();
        }
    }
}
