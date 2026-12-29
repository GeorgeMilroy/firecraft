//! What a refusal of the Google Cloud CLI says, and the command it names (CON-022, SEC-121), and
//! what is asked before its account is given to a saved connection (CON-101, LOC-041).

use firecraft_engine::commands::connections::{CheckCredentialOutput, edit::Principals};
use firecraft_engine::commands::gcloud::{GcloudDecision, Gives};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{Given, LeadsTo, StatedChange};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::words;
use crate::app::confirming::{leads_elsewhere, overtaken, shows};
use crate::app::connections;
use crate::wire;

/// A failure, in words, with the command the engine names for the user's own terminal.
#[derive(Clone, Debug)]
pub struct Failure {
    pub text: String,
    /// The command to run, exactly as the engine names it (CON-022).
    pub command: Option<String>,
}

/// Whether `error` ends the decision, so that the account step cannot go on.
pub fn ends(error: &Error) -> bool {
    let code = error.code().as_str();
    code == wire!("connections.gcloud.decision_expired")
        || code == wire!("connections.gcloud.no_decision")
        || code == wire!("connections.gcloud.answer_invalid")
}

/// What a refusal says, and the command it names (CON-022, SEC-121).
pub fn failure(error: &Error) -> Failure {
    let code = error.code().as_str();
    let command = error
        .fact(wire!("command"))
        .and_then(|value| value.as_text())
        .map(str::to_owned);
    let text = if let Some(overtaken) = overtaken(error) {
        overtaken
    } else if code == wire!("auth.gcloud.not_found") {
        tr!(
            "The Google Cloud CLI was not found on this computer. Install it, then sign in by \
             running this in your own terminal:"
        )
    } else if code == wire!("auth.gcloud.not_signed_in") {
        tr!(
            "The Google Cloud CLI is not signed in. Run this in your own terminal, then start \
             again:"
        )
    } else if code == wire!("auth.gcloud.no_token") {
        tr!(
            "The Google Cloud CLI printed no token. Run this in your own terminal, then start \
             again:"
        )
    } else if code == wire!("connections.gcloud.decision_expired")
        || code == wire!("connections.gcloud.no_decision")
    {
        tr!("The choice waited too long and was dropped, and nothing was saved. Start again.")
    } else if code == wire!("connections.gcloud.needs_desktop") {
        tr!("Only the desktop app can run the Google Cloud CLI.")
    } else if code == wire!("auth.gcloud.location_changed") {
        tr!(
            "The program changed since it was examined, so it was not run. Start again to \
             examine it once more."
        )
    } else if code == wire!("auth.gcloud.account_not_confirmed") {
        tr!(
            "The account that the program's token belongs to could not be learned, and this \
             connection is used with its own account only. Nothing was saved. Start again."
        )
    } else if code == wire!("auth.gcloud.not_google_cloud_cli") {
        tr!("The program at this location is not the Google Cloud CLI, so it was not used.")
    } else if code.starts_with(wire!("auth.gcloud.location")) {
        tr!(
            "This location cannot be used ({failure}): the program must be a local file that \
             only you can change. Type another location.",
            failure = words::failure(error)
        )
    } else if code == firecraft_engine::CANCELLED.as_str() {
        tr!("This was cancelled. Nothing was saved.")
    } else {
        tr!(
            "Nothing was saved: {failure}.",
            failure = words::failure(error)
        )
    };
    Failure { text, command }
}

/// What is asked before the account of the Google Cloud CLI is given to a saved connection that has
/// none here: what is known of the account it had (CON-101).
#[must_use]
pub fn gives_sentence(connection: &ConnectionView, compared: &CheckCredentialOutput) -> String {
    if let Some(account) = &compared.claimed {
        tr!(
            "{claim} So it cannot be told whose access it had. Its project and its settings stay.",
            claim = connections::claim(&connection.name, &account.shown)
        )
    } else if compared.principals == Principals::BothKnownDiffer {
        tr!(
            "The Google Cloud CLI is signed in to another account than the one this connection \
             used before, so what it can reach may change. Its project and its settings stay."
        )
    } else {
        tr!(
            "It cannot be told whether this is the account that the connection used before, so \
             what it can reach may change. Its project and its settings stay."
        )
    }
}

/// How long the question about the account waits, and that nothing is saved before it is answered.
#[must_use]
pub fn gives_waits(decision: &GcloudDecision) -> String {
    tr!(
        one: "Use the account for this connection, or decline. Nothing is saved until you choose. The choice waits up to {count} minute; then it is dropped, and you start again.",
        other: "Use the account for this connection, or decline. Nothing is saved until you choose. The choice waits up to {count} minutes; then it is dropped, and you start again.",
        count = decision.expires_in_minutes,
    )
}

/// Yes to the question about `gives`: the connection's name, with all that the question showed, so
/// that it confirms no other account and no other connection than those (CON-101, LOC-041).
#[must_use]
pub fn gives_confirmed(gives: &Gives) -> Given {
    let connection = &gives.connection;
    Given::of(
        vec![connection.name.clone()],
        vec![StatedChange::credential(&gives.compared)],
    )
    .prepared_for(LeadsTo::of(connection))
    .named(connection.name.clone())
    .tagged(connection.environment)
    .read_only(connection.read_only)
    .quota(connection.quota_project.clone())
}

/// Whether the question about `gives` still shows its connection as it is `now`.
#[must_use]
pub fn gives_holds(gives: &Gives, now: Option<&ConnectionView>) -> bool {
    let asked = &gives.connection;
    now.is_some_and(|now| {
        !leads_elsewhere(asked, now)
            && shows(asked, now)
            && now.method == asked.method
            && now.principal == asked.principal
            && now.credential == asked.credential
            && now.read_only == asked.read_only
            && now.quota_project == asked.quota_project
    })
}

/// That the connection `name` is not what the open question showed any more.
#[must_use]
pub fn gives_overtaken(name: &str) -> Failure {
    Failure {
        text: tr!(
            "{name} was changed or removed meanwhile, so nothing was saved. Look at it as it is \
             now, and start again.",
            name = name
        ),
        command: None,
    }
}

/// That the connection has the account from now on.
#[must_use]
pub fn gives_done(connection: &ConnectionView) -> String {
    tr!(
        "{name} uses the Google Cloud CLI's sign-in from now on. Its settings are as they were. \
         Test it to see what the account can reach.",
        name = connection.name.as_str()
    )
}
