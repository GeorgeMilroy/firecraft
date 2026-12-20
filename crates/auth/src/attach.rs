//! What a request carries to prove who sends it (SEC-024, SEC-054, CON-023, CON-024, CON-032,
//! CON-033).
//!
//! One function, [`attachment`], decides it for a connection's credential and a request's
//! destination class:
//!
//! - A token goes only with a request of the real-project class, in the `Authorization` header
//!   and nowhere else (SEC-024). A request of the emulator or the application class never
//!   carries one: a real token never reaches an emulator, whose Authentication emulator would
//!   write it to its log (CON-032, KC-316), nor the release check (SEC-025).
//! - A request to an emulator carries the emulators' admin token, `Bearer owner` (CON-032,
//!   KC-020, KC-315, KC-020a), and an emulator connection never makes a request of another class
//!   (CON-033).
//! - A user credential's request carries `x-goog-user-project` with the connection's quota
//!   project (CON-023, KC-008); a listing made before any project is chosen carries none
//!   (CON-024), and a Google sign-in connection may choose to send none.
//!
//! The HTTP adapter refuses a request whose host is not of its class (SEC-054), and a redirect to
//! another origin keeps only the headers of SEC-023, so the `Authorization` header never follows
//! a redirect elsewhere.

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{DestinationClass, HttpRequest};

use crate::token::AccessToken;
use crate::token_info::{Account, CredentialKind, sends_user_project};

/// The header that names the quota project of a user credential's request (CON-023, KC-008).
pub const USER_PROJECT_HEADER: &str = "x-goog-user-project";

/// The emulators' admin token, sent as `Authorization: Bearer owner` (CON-032, KC-020).
pub const EMULATOR_ADMIN_AUTHORIZATION: &str = "Bearer owner";

/// A request of a class that the connection's credential must never reach.
pub const WRONG_CLASS: firecraft_model::ErrorCode = error_code!("auth.attach.wrong_class");

/// A connection that may not leave the header out asked to send none (CON-023).
pub const USER_PROJECT_REQUIRED: firecraft_model::ErrorCode =
    error_code!("auth.attach.user_project_required");

/// Who a connection's requests are from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Credential<'a> {
    /// A credential of a real project, of `kind`, whose tokens belong to `account` as far as it
    /// is known (CON-021).
    Token {
        /// The kind.
        kind: CredentialKind,
        /// The account, for a `gcloud` sign-in (CON-023).
        account: &'a Account,
    },
    /// An emulator connection (CON-032).
    Emulator,
}

/// The quota project a request names (CON-023, CON-024).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum QuotaProject<'a> {
    /// No project is chosen yet: a listing of the account's projects (CON-024).
    NotChosen,
    /// The connection's quota project: its own, or the one the user chose for it.
    Project(&'a str),
    /// The connection chose to send none, which only a Google sign-in may (CON-023).
    NoneChosen,
}

impl std::fmt::Debug for QuotaProject<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotChosen => "NotChosen",
            Self::Project(_) => "Project(<identifier>)",
            Self::NoneChosen => "NoneChosen",
        })
    }
}

/// What a request carries.
#[derive(Clone, PartialEq, Eq)]
pub enum Attachment {
    /// The connection's access token, and the quota project when one is to be sent.
    Token {
        /// The value of `x-goog-user-project`, when the header is sent.
        user_project: Option<String>,
    },
    /// The emulators' admin token.
    EmulatorAdmin,
}

impl std::fmt::Debug for Attachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Token { user_project } => write!(
                f,
                "Token {{ user_project: {} }}",
                if user_project.is_some() {
                    "<identifier>"
                } else {
                    "None"
                }
            ),
            Self::EmulatorAdmin => f.write_str("EmulatorAdmin"),
        }
    }
}

/// What a request of `class` made with `credential` carries, or why it may carry nothing and
/// must not be sent.
///
/// # Errors
///
/// [`WRONG_CLASS`] for a real credential and a request that is not of the real-project class,
/// and for an emulator connection and a request that is not of the emulator class;
/// [`USER_PROJECT_REQUIRED`] when a connection other than a Google sign-in chose to send no
/// quota project.
pub fn attachment(
    credential: Credential<'_>,
    quota: QuotaProject<'_>,
    class: DestinationClass,
) -> Result<Attachment, Error> {
    match (credential, class) {
        (Credential::Emulator, DestinationClass::Emulator) => Ok(Attachment::EmulatorAdmin),
        (Credential::Token { kind, account }, DestinationClass::RealProject) => {
            if !sends_user_project(kind, account) {
                return Ok(Attachment::Token { user_project: None });
            }
            let user_project = match quota {
                QuotaProject::NotChosen => None,
                QuotaProject::Project(project) => Some(project.to_owned()),
                QuotaProject::NoneChosen if kind == CredentialKind::GoogleSignIn => None,
                QuotaProject::NoneChosen => {
                    return Err(Error::new(Category::InvalidInput, USER_PROJECT_REQUIRED));
                }
            };
            Ok(Attachment::Token { user_project })
        }
        _ => Err(Error::new(Category::InvalidInput, WRONG_CLASS)),
    }
}

/// `request` with what `attachment` says, `token` being the connection's current token. The
/// token is handed to the request as a secret (SEC-005).
///
/// # Errors
///
/// The request's own, such as `http.header_repeated` for a request that already carries
/// `Authorization`; `auth.attach.no_token` when a token is to be attached and none is given.
pub fn attach(
    request: HttpRequest,
    attachment: &Attachment,
    token: Option<&AccessToken>,
) -> Result<HttpRequest, Error> {
    match attachment {
        Attachment::EmulatorAdmin => {
            request.with_header("authorization", EMULATOR_ADMIN_AUTHORIZATION)
        }
        Attachment::Token { user_project } => {
            let Some(token) = token else {
                return Err(Error::new(
                    Category::Internal,
                    error_code!("auth.attach.no_token"),
                ));
            };
            let request = token.authorize(request)?;
            match user_project {
                Some(project) => request.with_header(USER_PROJECT_HEADER, project.as_bytes()),
                None => Ok(request),
            }
        }
    }
}

#[cfg(test)]
mod tests;
