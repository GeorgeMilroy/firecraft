//! What a refusal of the Google Cloud CLI says, and the command it names (CON-022, SEC-121).

use firecraft_i18n::tr;
use firecraft_model::Error;

use super::words;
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
    let text = if code == wire!("auth.gcloud.not_found") {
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
