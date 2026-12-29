//! The signed-in Google accounts in words (UX-363, UX-364): an account's state and what it
//! needs, its projects, and what signing out would do.

use firecraft_engine::commands::projects::{ListOutput, ProjectView};
use firecraft_engine::connections::google::{AccountState, AccountView, ServiceName};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation};
use firecraft_i18n::tr;
use firecraft_model::{Error, FactValue};

use super::asked::asked_one;
use super::home::SavedWith;
use super::view::{self, ErrorReport};
use crate::status::Status;
use crate::wire;

/// An account's listing of projects, for the session.
pub enum Listing {
    Running(Invocation<ListOutput>),
    Listed(Box<ListOutput>),
    Failed(ErrorReport),
    Cancelled,
}

/// What the engine said signing out would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statement {
    /// The refresh token is revoked at Google first; otherwise Google had already ended it.
    pub revokes: bool,
    /// How many connections go with it.
    pub connections: u64,
    /// How many other credentials of the same account FireCraft holds.
    pub others: u64,
    /// What was saved for those connections and goes with them.
    pub saved: SavedWith,
    /// The confirmation the engine asks for: the address, or the credential's ID.
    pub confirm_with: String,
}

impl Statement {
    /// The facts of the engine's refusal of a sign-out sent without its confirmation.
    pub fn of(error: &Error) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let count = |name: &str| match error.fact(name) {
            Some(FactValue::Unsigned(count)) => count,
            _ => 0,
        };
        Some(Self {
            revokes: matches!(error.fact(wire!("revokes")), Some(FactValue::Flag(true))),
            connections: count(wire!("connections")),
            others: count(wire!("other_credentials")),
            saved: SavedWith::of(error)?,
            confirm_with: asked_one(error, wire!("confirm_with"))
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

/// What a failed action says.
pub fn failure(error: &Error) -> String {
    tr!(
        "{problem}, code {code}",
        problem = view::category_name(error.category()).to_lowercase(),
        code = error.code().as_str()
    )
}

/// An account's address, cleaned, or that Google named none.
pub fn address(account: &AccountView) -> String {
    account.address.as_ref().map_or_else(
        || tr!("An account without an address"),
        |shown| shown.shown.clone(),
    )
}

/// The name of an account's client, or that it is gone (CON-133).
pub fn client_name(account: &AccountView) -> String {
    account
        .client
        .name
        .clone()
        .unwrap_or_else(|| tr!("a client no longer on this device"))
}

/// What an account's state needs, if anything: the action's name and what to begin with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Need {
    SignInAgain,
    SupplyClient,
    Grant(ServiceName),
}

/// Why the account is not of full use, with what to do and its action, or `None` when there is
/// nothing to say. The state itself is in [`accessible_name`], and [`state_line`] puts it first.
pub fn state_of(account: &AccountView) -> Option<(Status, String, Need)> {
    match &account.state {
        AccountState::NeedsAttention { next, .. } if *next == Some(wire!("supply_client")) => {
            Some((
                Status::Danger,
                tr!(
                    "Google refused its OAuth client, or the client is no longer on \
                 this device. Supply the client again."
                ),
                Need::SupplyClient,
            ))
        }
        AccountState::NeedsAttention { code, .. } => Some((
            Status::Danger,
            tr!(
                "Google ended its sign-in (code {code}). Its connections and \
                 their settings are kept; sign in again to use them.",
                code = *code
            ),
            Need::SignInAgain,
        )),
        AccountState::Ready if !account.lists_projects => Some((
            Status::Warning,
            tr!(
                "Its projects cannot be listed: the account did not grant the listing of its \
                 Firebase projects."
            ),
            Need::Grant(ServiceName::Projects),
        )),
        AccountState::Ready => None,
    }
}

/// What [`state_of`] says as it is drawn, where nothing beside it names the state.
pub fn state_line(why: &str, need: &Need) -> String {
    match need {
        Need::Grant(_) => why.to_owned(),
        Need::SignInAgain | Need::SupplyClient => tr!("Needs attention: {why}", why = why),
    }
}

/// The accessible name of an account's entry (UX-120, UX-364): its address first.
pub fn accessible_name(account: &AccountView) -> String {
    let name = tr!(
        "{address}, Google account, client {client}",
        address = address(account),
        client = client_name(account)
    );
    match state_of(account) {
        Some((_, _, Need::Grant(_))) => tr!("{before}, a service not granted", before = name),
        Some(_) => tr!("{before}, needs attention", before = name),
        None => name,
    }
}

/// The text of a listed project: its display name, or its ID when it has none.
pub fn project_title(project: &ProjectView) -> String {
    project.display_name.as_ref().map_or_else(
        || project.project_id.shown.clone(),
        |name| name.shown.clone(),
    )
}

/// The accessible name of a project not added (UX-364): that it is not added.
pub fn project_name(project: &ProjectView) -> String {
    tr!(
        "{title}, project {project}, not added",
        title = project_title(project),
        project = project.project_id.shown.as_str()
    )
}

/// Whether `text` is found in `shown`, whatever the case (UX-364, SEC-128).
pub fn found(shown: &str, text: &str) -> bool {
    let wanted = text.trim().to_lowercase();
    wanted.is_empty() || shown.to_lowercase().contains(&wanted)
}

pub fn project_matches(project: &ProjectView, search: &str) -> bool {
    found(&project.project_id.shown, search) || found(&project_title(project), search)
}

impl Statement {
    /// The confirmation the engine asked for: the account's address, or its credential's ID
    /// when Google named none (SEC-124).
    pub fn confirm_text(&self, account: &AccountView) -> String {
        if self.confirm_with == wire!("account_id") {
            account.id.clone()
        } else {
            account
                .address
                .as_ref()
                .map(|shown| shown.details.clone())
                .unwrap_or_default()
        }
    }
}
