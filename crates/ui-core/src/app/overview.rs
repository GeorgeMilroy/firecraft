//! What the overview of a connection says (UX-361): its credential and what mends it, its last
//! test, and the reading of its project list.

use firecraft_engine::commands::data::GOOGLE_PERMISSIONS_PAGE;
use firecraft_engine::commands::projects::ListOutput;
use firecraft_engine::connections::google::ServiceName as GrantedService;
use firecraft_engine::connections::view::{
    ConnectionState, ConnectionView, CredentialNeed, LastTest, MethodName, RemedyReport,
    ServiceName, ServiceReport,
};
use firecraft_i18n::tr;

use super::connections;
use crate::dates;
use crate::status::Status;
use crate::wire;

/// Why a switch did not happen when the accounts changed while the dialog was open.
pub fn changed_meanwhile() -> String {
    tr!(
        "The accounts changed meanwhile, so the account was not switched. Test the connection \
         again to see which account the Google Cloud CLI names now."
    )
}

/// The action of a state that a new credential mends, or `None`.
pub fn credential_action(view: &ConnectionView) -> Option<String> {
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
pub const fn missing(view: &ConnectionView) -> bool {
    matches!(
        view.state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::Missing
        }
    )
}

/// What the action that gives `view` its credential is called, by its kind of credential: the
/// same in Home's menu and in the overview.
pub fn credential_label(view: &ConnectionView) -> String {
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
        MethodName::Gcloud if missing(view) => tr!("Confirm the location"),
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

/// The time of a test, as the settings show times (ARC-072): `Last tested 2026-12-21 14:03 UTC`.
pub fn tested_at(last: &LastTest, formatting: dates::Formatting<'_>) -> String {
    tr!(
        "Last tested {date_time}",
        date_time = dates::date_time(last.at, formatting)
    )
}

/// Whether the credential of a connection is a user's, whose project list can be read again
/// (CON-110, CON-024): a pasted token, the Google Cloud CLI's sign-in or a Google sign-in.
pub fn lists_projects(view: &ConnectionView) -> bool {
    matches!(
        view.method,
        MethodName::PastedToken | MethodName::Gcloud | MethodName::GoogleSignIn
    ) && connections::usable(view)
}

/// What a refresh of the project list found (CON-110), in a sentence.
pub fn refreshed(output: &ListOutput) -> (Status, String) {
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
pub fn credential_kind(method: MethodName) -> String {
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
/// page that does it, if any. For a key it is the page of its `project`.
pub fn revoking(method: MethodName, project: &str) -> (String, Option<String>) {
    match method {
        MethodName::ServiceAccountKey => (
            tr!(
                "To revoke the key, delete it from its service account in the Google Cloud \
                 console. Removing the connection does not do that: the key stays valid until it \
                 is deleted there."
            ),
            Some(super::add::service_accounts_page(Some(project))),
        ),
        MethodName::GoogleSignIn => (
            tr!(
                "To revoke FireCraft's access, remove FireCraft from the third-party access of \
                 your Google Account. Removing the connection does not do that."
            ),
            Some(GOOGLE_PERMISSIONS_PAGE.as_str().to_owned()),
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
pub fn location_changed(view: &ConnectionView) -> bool {
    matches!(
        &view.state,
        ConnectionState::NeedsAttention { code, .. } if *code == wire!("auth.gcloud.location_changed")
    )
}

/// The service a connection test's service needs granted to a Google sign-in (CON-105).
pub const fn granted_service(service: ServiceName) -> GrantedService {
    match service {
        ServiceName::Firestore => GrantedService::Firestore,
        ServiceName::Authentication => GrantedService::Authentication,
        ServiceName::CloudStorage => GrantedService::StorageBuckets,
        ServiceName::RealtimeDatabase => GrantedService::RealtimeDatabaseInstances,
    }
}

/// What to do about a refusal, in words (CON-103). The full view of the remedy, with its links
/// and the command to copy, belongs to Add connection.
pub fn remedy_sentence(remedy: &RemedyReport, service: &ServiceReport) -> Option<String> {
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
