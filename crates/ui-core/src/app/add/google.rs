//! What signing in with a Google account says (CON-080, CON-105, CON-129 to CON-135): the
//! services and what each allows, how a sign-in ended, and why a client was refused.

use firecraft_engine::CONFIRMATION_REQUIRED;
use firecraft_engine::connections::google::ClientView;
use firecraft_engine::connections::google::{ServiceGrant, ServiceName};
use firecraft_i18n::tr;
use firecraft_model::{Error, FactValue};

use super::words;
use crate::app::connections;
use crate::status::Status;
use crate::{web_page, wire};

/// The console page of the Google Auth Platform where a desktop client is created (KC-392).
pub const CLIENTS_PAGE: &str = web_page!("https://console.developers.google.com/auth/clients");

/// The page where a client in Personal mode is made (KC-377, KC-392).
pub const PERSONAL_MODE_PAGE: &str =
    web_page!("https://console.cloud.google.com/auth/overview/personal");

/// The API Library, where an API is enabled (KC-392, CON-103).
pub const API_LIBRARY_PAGE: &str = web_page!("https://console.cloud.google.com/apis/library");

/// The label of the picker's filter for a client file, which the host translates.
pub const CLIENT_FILES: firecraft_i18n::Key = firecraft_i18n::key!("OAuth client files");

/// How a sign-in ended, when it did not end with an account to decide on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// What happened, in a sentence, and whether it is a problem.
    Said { status: Status, text: String },
    /// Google gave no refresh token: it may keep an earlier grant (CON-131).
    NoRefreshToken,
    /// Another account answered than the one asked for (CON-130, CON-101).
    DifferentAccount { held: String, signed_in: String },
    /// The decision waited too long (CON-132).
    Expired,
    /// The account signed in again or was granted a service: its grant was replaced.
    Renewed { address: String },
}

/// The services as M1 offers them (CON-105), in the order of the scope table.
pub const SERVICES: [ServiceName; 5] = [
    ServiceName::Projects,
    ServiceName::Firestore,
    ServiceName::Authentication,
    ServiceName::RealtimeDatabaseInstances,
    ServiceName::StorageBuckets,
];

/// A service's name.
pub fn service_name(service: ServiceName) -> String {
    match service {
        ServiceName::Projects => tr!("Your Firebase projects"),
        ServiceName::Firestore => tr!("Cloud Firestore"),
        ServiceName::Authentication => tr!("Authentication"),
        ServiceName::RealtimeDatabaseInstances => tr!("Realtime Database instances"),
        ServiceName::StorageBuckets => tr!("Cloud Storage buckets"),
    }
}

/// The scopes `service` needs, as Google names them: the engine's own list (CON-105), before the
/// browser opens and, for an account, as its grant gives them. Each is shown by its last part,
/// `datastore` for `…/auth/datastore`, the name the consent page and Google's lists use.
pub fn scopes_of(service: ServiceName, granted: &[ServiceGrant]) -> String {
    granted
        .iter()
        .find(|grant| grant.service == service)
        .map_or_else(|| service.scopes(), |grant| grant.scopes)
        .iter()
        .map(|scope| scope.rsplit('/').next().unwrap_or(scope))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What the scope lets FireCraft do, in FireCraft's own words (CON-105).
pub fn allows(service: ServiceName) -> String {
    match service {
        ServiceName::Projects => tr!(
            "Lists the Firebase projects the account can reach, and reads each one's name. It is \
             always asked for."
        ),
        ServiceName::Firestore => tr!(
            "Reads and writes the databases and documents of Cloud Firestore in the account's \
             projects."
        ),
        ServiceName::Authentication => tr!(
            "Reads and manages the users of Authentication, and the other Firebase settings of \
             the account's projects."
        ),
        ServiceName::RealtimeDatabaseInstances => tr!(
            "Lists the Realtime Database instances of the account's projects, without their data."
        ),
        ServiceName::StorageBuckets => {
            tr!("Lists the Cloud Storage buckets linked to Firebase, without the files in them.")
        }
    }
}

/// An address Google gave, cleaned, or that it gave none.
pub fn shown_address(shown: Option<&firecraft_engine::connections::view::Shown>) -> String {
    shown.map_or_else(
        || tr!("An account without an address"),
        |shown| shown.shown.clone(),
    )
}

/// The sentence of each way a sign-in fails (CON-080, CON-131): in words of its own.
pub fn ending_of(error: &Error) -> Ending {
    let code = error.code().as_str();
    let said = |status: Status, text: String| Ending::Said { status, text };
    if code == wire!("auth.google.sign_in.refused") {
        said(
            Status::Info,
            tr!("You did not allow access on Google's page, so nothing was saved."),
        )
    } else if code == wire!("auth.google.sign_in.timed_out") {
        said(
            Status::Warning,
            tr!("No answer came from the browser within five minutes, so nothing was saved."),
        )
    } else if code == wire!("auth.google.sign_in.cancelled")
        || code == firecraft_engine::CANCELLED.as_str()
    {
        said(
            Status::Info,
            tr!("The sign-in was cancelled. Nothing was saved."),
        )
    } else if code == wire!("auth.google.sign_in.browser_not_opened") {
        said(
            Status::Danger,
            tr!(
                "The browser could not be opened, so the sign-in did not start and nothing was \
                 saved."
            ),
        )
    } else if code == wire!("auth.google.sign_in.unusable_answer") {
        said(
            Status::Danger,
            tr!(
                "The answer that reached FireCraft from the browser could not be used, so \
                 nothing was saved."
            ),
        )
    } else if code == wire!("auth.google.exchange.no_refresh_token") {
        Ending::NoRefreshToken
    } else if code == wire!("auth.google.exchange.not_bearer") {
        said(
            Status::Danger,
            tr!("Google's answer has no access token of the type Bearer, so nothing was saved."),
        )
    } else if code == wire!("auth.google.exchange.no_id_token") {
        said(
            Status::Danger,
            tr!("Google's answer has no ID token, which says who signed in, so nothing was saved."),
        )
    } else if code == wire!("auth.google.exchange.invalid_sub") {
        said(
            Status::Danger,
            tr!(
                "Google's answer names the account in a form FireCraft does not accept, so \
                 nothing was saved."
            ),
        )
    } else if code == wire!("auth.google.exchange.repeated_member")
        || code == wire!("auth.google.exchange.malformed")
    {
        said(
            Status::Danger,
            tr!("Google's answer could not be read, so nothing was saved."),
        )
    } else if code == wire!("auth.google.exchange.client_refused") {
        said(
            Status::Danger,
            tr!(
                "Google refused the OAuth client, so nothing was saved. Check its ID and secret \
                 in the console, then supply the client again."
            ),
        )
    } else if code == wire!("auth.google.exchange.refused") {
        said(
            Status::Danger,
            tr!("Google refused to complete the sign-in, so nothing was saved."),
        )
    } else if code == wire!("connections.google.signed_out") {
        said(
            Status::Warning,
            tr!(
                "The account was signed out here meanwhile, so nothing was saved. Sign in again \
                 to use it."
            ),
        )
    } else if code == wire!("connections.google.client_missing") {
        said(
            Status::Warning,
            tr!(
                "The OAuth client is no longer on this device, or another one took its place, so \
                 nothing was saved. Supply the client again, then sign in again."
            ),
        )
    } else if code == wire!("connections.google.arrives_later") {
        said(
            Status::Info,
            tr!("This build of FireCraft cannot sign in with Google yet."),
        )
    } else {
        said(
            Status::Danger,
            tr!(
                "The sign-in did not complete: {failure}. Nothing was saved.",
                failure = words::failure(error)
            ),
        )
    }
}

/// Whether an answer to a sign-in's question was refused because the account was signed out, or its
/// client went, while the question waited. The question is over then, and [`ending_of`] says why.
pub fn ended_meanwhile(error: &Error) -> bool {
    let code = error.code().as_str();
    code == wire!("connections.google.signed_out")
        || code == wire!("connections.google.client_missing")
}

/// What a refusal of a command says, when it has no words of its own.
pub fn refusal(error: &Error) -> String {
    tr!(
        "This did not work: {failure}.",
        failure = words::failure(error)
    )
}

/// Why a client was not saved or not removed (CON-129, CON-133): one reason, never the file's
/// content.
pub fn client_refusal(error: &Error, clients: &[ClientView]) -> String {
    client_sentence(error, clients, &tr!("The client was not saved"))
}

/// Why a client supplied was not used: `source` names it (a file's name, the pasted text, the
/// typed client), and the reason is the engine's, never a quote of the file (CON-129).
pub fn not_used(error: &Error, source: &str, clients: &[ClientView]) -> String {
    client_sentence(
        error,
        clients,
        &tr!("{source} was not used", source = source),
    )
}

/// The sentence of a refusal of a client, which begins with `opening`.
pub fn client_sentence(error: &Error, clients: &[ClientView], opening: &str) -> String {
    let code = error.code().as_str();
    let place = match (error.fact(wire!("line")), error.fact(wire!("column"))) {
        (Some(FactValue::Unsigned(line)), Some(FactValue::Unsigned(column))) => Some(tr!(
            "The problem is at line {line}, column {column}.",
            line = line.to_string(),
            column = column.to_string()
        )),
        _ => None,
    };
    let reason = if code == wire!("auth.google.client.too_large") {
        tr!(
            "it is larger than {limit} bytes, the most a client file may be.",
            limit = match error.fact(wire!("limit_bytes")) {
                Some(FactValue::Unsigned(limit)) => limit.to_string(),
                _ => firecraft_engine::MAX_KEY_FILE_BYTES.to_string(),
            }
        )
    } else if code == wire!("auth.google.client.too_deep") {
        tr!("it nests deeper than a client file may.")
    } else if code == wire!("auth.google.client.not_json") {
        tr!("it is not JSON.")
    } else if code == wire!("auth.google.client.repeated_member") {
        tr!("an object in it names a member twice.")
    } else if code == wire!("auth.google.client.service_account") {
        tr!(
            "it is a service account key, not an OAuth client. Choose Use a service account key \
             to add it as a key."
        )
    } else if code == wire!("auth.google.client.web_client") {
        tr!("it is a client of the type Web application. Create a client of the type Desktop app.")
    } else if code == wire!("auth.google.client.no_secret") {
        tr!("its client has no secret, and Google has not been seen to accept one without.")
    } else if code == wire!("auth.google.client.invalid_id") {
        tr!("the client ID must be 1 to 256 letters, digits, “-”, “_” and “.”.")
    } else if code == wire!("auth.google.client.invalid_secret") {
        tr!("the client secret must be 1 to 256 printable characters without spaces.")
    } else if code == wire!("auth.google.client.not_a_client") {
        tr!("it is not the file of a Desktop app client.")
    } else if code == wire!("connections.google_client.in_use") {
        let users: Vec<String> = clients
            .iter()
            .flat_map(|client| client.accounts.iter())
            .map(|account| shown_address(account.address.as_ref()))
            .collect();
        return tr!(
            "The client was not changed: it is used by {accounts}. Sign those accounts out \
             first, from Home.",
            accounts = if users.is_empty() {
                tr!("a signed-in account")
            } else {
                connections::some_of(&users)
            }
        );
    } else if code == wire!("connections.google.no_such_client") {
        return tr!(
            "The client was not saved in the place of the one the account used, because that \
             client is no longer on this device. Sign the account out, then sign in with the \
             new client."
        );
    } else if code == CONFIRMATION_REQUIRED.as_str() {
        return tr!("The client was not removed: the confirmation was not taken.");
    } else {
        return tr!(
            "The client was not saved: {failure}.",
            failure = words::failure(error)
        );
    };
    let sentence = tr!("{opening}: {reason}", opening = opening, reason = reason);
    match place {
        Some(place) => tr!("{sentence} {place}", sentence = sentence, place = place),
        None => sentence,
    }
}

#[cfg(test)]
mod tests {
    use firecraft_engine::connections::google::{CLIENT_MISSING, NO_DECISION, SIGNED_OUT};
    use firecraft_model::Category;
    use firecraft_testkit::covers;

    use super::*;

    /// What ended a question while it waited is said in words of its own, not as a code (CON-132,
    /// CON-133).
    #[test]
    fn an_account_or_a_client_that_went_meanwhile_is_named() {
        covers!("CON-132", "CON-133");
        for (code, words) in [
            (SIGNED_OUT, "The account was signed out here meanwhile"),
            (
                CLIENT_MISSING,
                "The OAuth client is no longer on this device",
            ),
        ] {
            let error = Error::new(Category::Auth, code);
            assert!(ended_meanwhile(&error));
            let Ending::Said { status, text } = ending_of(&error) else {
                panic!("{code:?} is said");
            };
            assert_eq!(status, Status::Warning);
            assert!(text.starts_with(words), "{text}");
            assert!(text.contains("nothing was saved"), "{text}");
        }
        assert!(!ended_meanwhile(&Error::new(
            Category::NotFound,
            NO_DECISION
        )));
    }
}
