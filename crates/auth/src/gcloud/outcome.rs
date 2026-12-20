//! What a run of `gcloud` means (CON-021, CON-022, SEC-118, SEC-121).
//!
//! Both streams of a run are secrets (SEC-011, SEC-121): nothing here copies them into an error,
//! a log or a `Debug` form. A run is classified by its exit status and, for a failure, by the
//! patterns of [`super::unsettled`], and the user is shown a command to run in their own terminal
//! ([`GcloudFailure::command`]), never what `gcloud` wrote. FireCraft never starts a sign-in on
//! the user's behalf (CON-022).

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::ProcessOutput;

use super::MAX_OUTPUT_BYTES;
use super::unsettled;
use crate::token::AccessToken;

/// The command that signs the user in to Application Default Credentials, shown when `gcloud`
/// is missing or not signed in (CON-022, KC-009).
pub const LOGIN_COMMAND: &str = "gcloud auth application-default login";

/// The command FireCraft itself runs, shown when its failure was not recognised, so that the
/// user sees `gcloud`'s own message in their own terminal rather than in FireCraft (SEC-121).
pub const PRINT_TOKEN_COMMAND: &str = "gcloud auth application-default print-access-token";

/// Why `gcloud` gave no token: one of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GcloudFailure {
    /// No `gcloud` was found (CON-125), or the location chosen is gone.
    NotFound,
    /// `gcloud` has no Application Default Credentials, or their session expired (KC-282,
    /// KC-290).
    NotSignedIn,
    /// `gcloud` ended without printing a token, for a reason not recognised: it was stopped, it
    /// printed something that is not a token, or a stream was larger than
    /// [`MAX_OUTPUT_BYTES`].
    NoToken,
}

impl GcloudFailure {
    /// The exact command for the user to run in their own terminal (CON-022).
    #[must_use]
    pub const fn command(self) -> &'static str {
        match self {
            Self::NotFound | Self::NotSignedIn => LOGIN_COMMAND,
            Self::NoToken => PRINT_TOKEN_COMMAND,
        }
    }

    /// Whether the connection goes into "needs attention": a missing or signed-out `gcloud` is a
    /// credential that stopped working (CON-053). A failure not recognised is tried again after
    /// the minute of CON-050.
    #[must_use]
    pub const fn needs_attention(self) -> bool {
        matches!(self, Self::NotFound | Self::NotSignedIn)
    }

    /// The failure as the application's error.
    #[must_use]
    pub const fn to_error(self) -> Error {
        match self {
            Self::NotFound => Error::new(Category::Auth, error_code!("auth.gcloud.not_found")),
            Self::NotSignedIn => {
                Error::new(Category::Auth, error_code!("auth.gcloud.not_signed_in"))
            }
            Self::NoToken => Error::new(Category::Auth, error_code!("auth.gcloud.no_token")),
        }
    }
}

/// What a run of `print-access-token` ([`super::PRINT_TOKEN_ARGS`]) means.
///
/// # Errors
///
/// The one [`GcloudFailure`] that applies.
pub fn read_print_token(output: &ProcessOutput) -> Result<AccessToken, GcloudFailure> {
    let stdout = output.stdout.expose();
    let stderr = output.stderr.expose();
    if stdout.len() > MAX_OUTPUT_BYTES || stderr.len() > MAX_OUTPUT_BYTES {
        return Err(GcloudFailure::NoToken);
    }
    match output.exit_code {
        Some(0) => unsettled::token_from_stdout(stdout)
            .and_then(AccessToken::from_secret)
            .ok_or(GcloudFailure::NoToken),
        Some(code) => Err(unsettled::classify_failure(code, stderr)),
        None => Err(GcloudFailure::NoToken),
    }
}

/// Whether a run of `version --format=json` ([`super::VERSION_ARGS`]) shows the Google Cloud CLI
/// (SEC-118). Anything else refuses the location. The check guards against choosing the wrong
/// program by mistake; it runs the program, so it does not show that the program is genuine.
#[must_use]
pub fn is_google_cloud_cli(output: &ProcessOutput) -> bool {
    output.exit_code == Some(0)
        && output.stdout.len() <= MAX_OUTPUT_BYTES
        && output.stderr.len() <= MAX_OUTPUT_BYTES
        && unsettled::names_google_cloud_sdk(output.stdout.expose())
}

#[cfg(test)]
mod tests;
