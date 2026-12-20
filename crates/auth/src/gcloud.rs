//! Where `gcloud` may be run from, and what its runs mean (CON-022, CON-125, SEC-011, SEC-117,
//! SEC-118, SEC-121, SEC-126).
//!
//! Everything here is a pure decision. Finding which candidate exists, reading a file's owner and
//! mode, resolving a real path and running the program belong to the adapter of the `Process`
//! port; it hands its findings to these functions.
//!
//! - [`location`]: the candidates for a `PATH` value, the path rules, the ownership rules and the
//!   confirmation.
//! - [`outcome`]: what a run of `print-access-token` or `version` means, and the command shown to
//!   the user when no token came.
//! - [`unsettled`]: the parts that rest on register entries not yet settled (KC-281, KC-282,
//!   KC-350), kept apart so that settling them changes one module.

pub mod location;
pub mod outcome;
pub mod unsettled;

/// The arguments that make `gcloud` print an access token (CON-021, KC-009). Constant, as SEC-011
/// requires: no text from the user or from remote data reaches the command line.
pub const PRINT_TOKEN_ARGS: &[&str] = &["auth", "application-default", "print-access-token"];

/// The arguments that make `gcloud` print its version as JSON, to check that a location is the
/// Google Cloud CLI (SEC-118).
pub const VERSION_ARGS: &[&str] = &["version", "--format=json"];

/// The most bytes read from either stream of a `gcloud` run (SEC-061). A stream that says more is
/// not read, and the run counts as failed.
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;
