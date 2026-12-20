//! Where `gcloud` may be run from, and what its runs mean (CON-022, CON-125, SEC-011, SEC-117,
//! SEC-118, SEC-121, SEC-126).
//!
//! The decisions are pure functions. Finding which candidate exists, reading a file's owner and
//! mode, resolving a real path and running the program belong to the adapter of the `Process`
//! port; [`run`] asks the port for each in turn and hands its findings to these functions.
//!
//! - [`location`]: the candidates for a `PATH` value, the path rules, the ownership rules and the
//!   confirmation.
//! - [`outcome`]: what a run of `print-access-token` or `version` means, and the command shown to
//!   the user when no token came.
//! - [`run`]: the search, the examination and confirmation of a location, and the run that
//!   prints a token, each through the `Process` port.
//! - [`unsettled`]: the parts that rest on register entries not yet settled (KC-281, KC-282,
//!   KC-350), kept apart so that settling them changes one module.

pub mod location;
pub mod outcome;
pub mod run;
pub mod unsettled;

use std::time::Duration;

/// The arguments that make `gcloud` print an access token (CON-021, KC-009), and those that make
/// it print its version as JSON, to check that a location is the Google Cloud CLI (SEC-118).
/// Constant, as SEC-011 requires: no text from the user or from remote data reaches the command
/// line. They are declared beside the `Process` port, whose adapter refuses any other list.
pub use firecraft_ports::system::process::{PRINT_TOKEN_ARGS, VERSION_ARGS};

/// The most bytes read from either stream of a `gcloud` run (SEC-061). The `Process` port is
/// given this limit and ends the program when a stream passes it; the run then counts as failed.
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// How long a run of `gcloud` may take before it is ended (SEC-119).
pub const TIME_LIMIT: Duration = Duration::from_secs(30);
