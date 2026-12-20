//! Finding, confirming and running `gcloud` through the `Process` port (CON-021, CON-022,
//! CON-125, CON-126, SEC-011, SEC-061, SEC-118, SEC-119, SEC-126).
//!
//! The order is fixed, and each step needs the one before it:
//!
//! 1. [`find`]: the first candidate of CON-125's search that is a file. Nothing is started and no
//!    file's contents are read; a path the rules refuse is never asked about (CON-126).
//! 2. [`examine`]: the facts of the location, judged by SEC-126, for the confirmation to show:
//!    the facts are those of its real path, on every system.
//! 3. [`confirm`]: the user's confirmation of the full path (SEC-126, SEC-124's `--confirm`),
//!    then the check that it is the Google Cloud CLI, which runs it for the first time (SEC-118).
//!    The result, a [`ConfirmedLocation`], is what the connection remembers (CON-125).
//! 4. [`print_token`]: each later run, which starts only a location whose facts have not changed
//!    since it was confirmed.
//!
//! What is examined is what is started: every start, the version check and each token print, is
//! of the real path judged in the same call, in the folder that holds it, never of the location
//! the user knows, which only the confirmation and the messages name (SEC-126). A link swapped
//! after the check then changes nothing that is started; one swapped before it gives another real
//! path, which is judged by itself and, for a confirmed location, means "confirm again".
//!
//! What `gcloud` writes is read by [`super::outcome`] and then dropped: it is never logged and
//! never kept, and the buffers it was read into erase themselves ([`firecraft_model::SecretBytes`]).

use firecraft_model::{Category, Error, MonotonicTime, error_code};
use firecraft_ports::system::process::{Fingerprint, LocationFacts, Run, codes};
use firecraft_ports::{Clock, Process};

use super::location::{ProgramLocation, candidates, confirms, judge_ownership};
use super::outcome::{GcloudFailure, is_google_cloud_cli, read_print_token};
use super::{MAX_OUTPUT_BYTES, PRINT_TOKEN_ARGS, TIME_LIMIT, VERSION_ARGS};
use crate::cache::{RenewalFailure, Renewed};
use crate::token::AccessToken;
use crate::token_info::Expiry;

/// The location the user typed or the confirmation was given for is not the full path shown.
pub const NOT_CONFIRMED: firecraft_model::ErrorCode = error_code!("auth.gcloud.not_confirmed");

/// The location's facts changed since it was examined or confirmed: it is not started until the
/// user confirms it again (SEC-126).
pub const LOCATION_CHANGED: firecraft_model::ErrorCode =
    error_code!("auth.gcloud.location_changed");

/// The program at the location did not answer `version --format=json` as the Google Cloud CLI
/// does (SEC-118).
pub const NOT_GOOGLE_CLOUD_CLI: firecraft_model::ErrorCode =
    error_code!("auth.gcloud.not_google_cloud_cli");

/// On macOS or Linux the adapter gave no ownership facts, so SEC-126 cannot be judged.
pub const UNEXAMINED: firecraft_model::ErrorCode = error_code!("auth.gcloud.location_unexamined");

/// Looks for `gcloud` (CON-125, CON-126): the first of [`candidates`] for the port's inputs that
/// is a file. Starts nothing, contacts no host and reads no file's contents.
///
/// # Errors
///
/// The port's error.
pub async fn find(process: &dyn Process) -> Result<Option<ProgramLocation>, Error> {
    let inputs = process.search_inputs().await?;
    for candidate in candidates(
        inputs.system,
        inputs.path.as_deref(),
        inputs.home.as_deref(),
    ) {
        if process.is_file(&candidate).await? {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// A location examined under SEC-126: what its confirmation shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Examined {
    location: ProgramLocation,
    facts: LocationFacts,
    group_can_write: bool,
}

impl Examined {
    /// The location, whose full path the confirmation shows and the user confirms.
    #[must_use]
    pub const fn location(&self) -> &ProgramLocation {
        &self.location
    }

    /// The real path the location resolves to, which the facts are of and which is started
    /// (SEC-126).
    #[must_use]
    pub const fn real_path(&self) -> &ProgramLocation {
        &self.facts.real_path
    }

    /// Whether the real path differs from the location, so that the confirmation shows it too.
    #[must_use]
    pub fn resolves_elsewhere(&self) -> bool {
        self.facts.real_path != self.location
    }

    /// A group can write to the file or the folder that holds it: the confirmation says so
    /// (SEC-126). Always `false` on Windows, where this is not examined.
    #[must_use]
    pub const fn group_can_write(&self) -> bool {
        self.group_can_write
    }
}

/// Judges what the port found at a location (SEC-126).
fn judge(location: &ProgramLocation, facts: LocationFacts) -> Result<Examined, Error> {
    if facts.real_path.system() != location.system() {
        return Err(Error::new(Category::InvalidInput, UNEXAMINED));
    }
    let group_can_write = match (&facts.ownership, location.system()) {
        (Some((file, folders)), _) => {
            judge_ownership(*file, folders)
                .map_err(|refusal| refusal.to_error())?
                .group_can_write
        }
        // A deliberate limit of M1 on Windows (SEC-126); elsewhere the facts are required.
        (None, firecraft_ports::HostSystem::Windows) => false,
        (None, _) => return Err(Error::new(Category::InvalidInput, UNEXAMINED)),
    };
    Ok(Examined {
        location: location.clone(),
        facts,
        group_can_write,
    })
}

/// Examines a location found by [`find`] or chosen by the user (SEC-126): its real path, who owns
/// it and the folders above it, and who can write them. Starts nothing.
///
/// # Errors
///
/// The refusal of [`judge_ownership`] as an error, [`UNEXAMINED`], or the port's error.
pub async fn examine(process: &dyn Process, location: ProgramLocation) -> Result<Examined, Error> {
    let facts = process.inspect(&location).await?;
    judge(&location, facts)
}

/// A location the user confirmed and FireCraft checked (SEC-011, SEC-118, SEC-126). The
/// connection remembers it on this device only: it is never written to a settings export, and an
/// import never sets it (CON-125).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmedLocation {
    /// The location whose full path the user confirmed, and which every message names.
    pub location: ProgramLocation,
    /// The real path it resolved to when it was confirmed. `gcloud` is started by this path,
    /// in the folder that holds it, and only while the location still resolves to it.
    pub real_path: ProgramLocation,
    /// The file as it was when it was confirmed. A file that no longer matches is not started.
    pub fingerprint: Fingerprint,
}

/// Runs `args` at `real_path`, a real path judged by SEC-126, within the limits of SEC-061 and
/// SEC-119.
async fn run(
    process: &dyn Process,
    real_path: &ProgramLocation,
    args: &'static [&'static str],
) -> Result<firecraft_ports::ProcessOutput, Error> {
    process
        .run(Run {
            location: real_path.clone(),
            args,
            output_limit: MAX_OUTPUT_BYTES,
            time_limit: TIME_LIMIT,
        })
        .await
}

/// Confirms an examined location with the user's `confirmation`, which must be its full path
/// exactly (SEC-126; in the CLI the text of `--confirm`, SEC-124), and then checks that it is the
/// Google Cloud CLI by running `version --format=json` (SEC-118): the first run from that
/// location, which happens only after this confirmation. The location must not have changed
/// since it was examined.
///
/// # Errors
///
/// [`NOT_CONFIRMED`], [`LOCATION_CHANGED`], [`NOT_GOOGLE_CLOUD_CLI`], a refusal of SEC-126, or the
/// port's error when the run was cancelled.
pub async fn confirm(
    process: &dyn Process,
    examined: &Examined,
    confirmation: &str,
) -> Result<ConfirmedLocation, Error> {
    if !confirms(examined.location.as_str(), confirmation) {
        return Err(Error::new(Category::InvalidInput, NOT_CONFIRMED));
    }
    let now = examine(process, examined.location.clone()).await?;
    if now != *examined {
        return Err(Error::new(Category::Conflict, LOCATION_CHANGED));
    }
    // What was judged is what is started: the real path, not the location, so that a link
    // swapped after the check changes nothing that is started (SEC-126).
    let output = match run(process, &now.facts.real_path, VERSION_ARGS).await {
        Ok(output) => output,
        Err(error) if error.code() == codes::CANCELLED => return Err(error),
        Err(_) => return Err(Error::new(Category::InvalidInput, NOT_GOOGLE_CLOUD_CLI)),
    };
    if !is_google_cloud_cli(&output) {
        return Err(Error::new(Category::InvalidInput, NOT_GOOGLE_CLOUD_CLI));
    }
    Ok(ConfirmedLocation {
        location: examined.location.clone(),
        real_path: examined.facts.real_path.clone(),
        fingerprint: examined.facts.fingerprint,
    })
}

/// Why a run of `gcloud` for a token gave none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrintFailure {
    /// `gcloud` ran, or was not found, and gave no token: the user is shown
    /// [`GcloudFailure::command`] (CON-022).
    Gcloud(GcloudFailure),
    /// The location changed since the user confirmed it, or no longer passes SEC-126: it was not
    /// started, and needs confirming again.
    LocationChanged,
    /// The run was cancelled (ARC-037), and the program ended.
    Cancelled,
}

impl PrintFailure {
    /// Whether the connection needs attention (CON-053): `gcloud` is missing or signed out, or
    /// its location must be confirmed again.
    #[must_use]
    pub const fn needs_attention(self) -> bool {
        match self {
            Self::Gcloud(failure) => failure.needs_attention(),
            Self::LocationChanged => true,
            Self::Cancelled => false,
        }
    }

    /// The failure as the application's error.
    #[must_use]
    pub const fn to_error(self) -> Error {
        match self {
            Self::Gcloud(failure) => failure.to_error(),
            Self::LocationChanged => Error::new(Category::Conflict, LOCATION_CHANGED),
            Self::Cancelled => Error::new(Category::Cancelled, codes::CANCELLED),
        }
    }

    /// The failure as the token cache takes it (CON-053, CON-050): one that needs attention stops
    /// every renewal; any other stands until the minute of CON-050 is over.
    #[must_use]
    pub const fn to_renewal_failure(self) -> RenewalFailure {
        if self.needs_attention() {
            RenewalFailure::NeedsAttention(self.to_error())
        } else {
            RenewalFailure::Other(self.to_error())
        }
    }
}

/// A token `gcloud` printed, with the instant it was printed: the start of its assumed lifetime
/// when the token-information answer gives none (CON-021).
#[derive(Debug)]
pub struct Printed {
    /// The token.
    pub token: AccessToken,
    /// When `gcloud` finished printing it.
    pub printed: MonotonicTime,
}

impl Printed {
    /// The renewal result the token cache takes (CON-050), once the token-information answer has
    /// given the token's `expiry` at `answered`.
    #[must_use]
    pub fn renewed(self, expiry: Expiry, answered: MonotonicTime) -> Renewed {
        Renewed {
            deadline: expiry.deadline(self.printed, answered),
            token: self.token,
        }
    }
}

/// Runs the confirmed `gcloud` for a token (CON-021): `auth application-default
/// print-access-token`, within the limits of SEC-061 and SEC-119. It is started only while the
/// location still passes SEC-126 and its file is as it was when the user confirmed it.
///
/// The once-a-minute limit of CON-050 is the token cache's: call this when the cache's slot of a
/// `gcloud` connection says [`crate::cache::Decision::Renew`] or
/// [`crate::cache::Decision::UseAndRenew`], and hand the result back to it with
/// [`Printed::renewed`] or [`PrintFailure::to_renewal_failure`].
///
/// # Errors
///
/// The [`PrintFailure`] that applies.
pub async fn print_token(
    process: &dyn Process,
    clock: &dyn Clock,
    confirmed: &ConfirmedLocation,
) -> Result<Printed, PrintFailure> {
    let facts = match process.inspect(&confirmed.location).await {
        Ok(facts) => facts,
        Err(error) if error.code() == codes::NOT_FOUND => {
            return Err(PrintFailure::Gcloud(GcloudFailure::NotFound));
        }
        Err(_) => return Err(PrintFailure::LocationChanged),
    };
    let judged = facts.real_path.clone();
    let unchanged = facts.real_path == confirmed.real_path
        && facts.fingerprint == confirmed.fingerprint
        && judge(&confirmed.location, facts).is_ok();
    if !unchanged {
        return Err(PrintFailure::LocationChanged);
    }
    // The real path judged in this call is started, never the location (SEC-126).
    let output = match run(process, &judged, PRINT_TOKEN_ARGS).await {
        Ok(output) => output,
        Err(error) if error.code() == codes::CANCELLED => return Err(PrintFailure::Cancelled),
        Err(error) if error.code() == codes::NOT_FOUND => {
            return Err(PrintFailure::Gcloud(GcloudFailure::NotFound));
        }
        // A stream past its limit, the time limit, or a start that failed: no token.
        Err(_) => return Err(PrintFailure::Gcloud(GcloudFailure::NoToken)),
    };
    let printed = clock.monotonic();
    read_print_token(&output)
        .map(|token| Printed { token, printed })
        .map_err(PrintFailure::Gcloud)
}

#[cfg(test)]
mod tests;
