//! The fuzz harnesses of SEC-061 and QA-045: one function per parser of outside input.
//!
//! Each harness takes the bytes a fuzzer gives it, calls the parser as the application does, with
//! the application's limits, and checks what must hold for any input:
//!
//! - it returns: no panic, no endless loop;
//! - a refusal is a located error where the parser can locate one (a line and a column from 1, no
//!   further than the input reaches), and an error with a stable code;
//! - nothing above the parser's limit is accepted: a larger input is refused, and an accepted
//!   document is no deeper than its limit allows;
//! - what the parser accepted survives a round trip where it has an inverse: written out again
//!   and read back, it is the same.
//!
//! A broken rule panics, which is how a fuzzer and a test both see it. The harnesses are ordinary
//! library code, compiled by the stable toolchain: `tests/fuzzing.rs` runs each over its seed
//! corpus (`fuzz/corpus/<target>/`) and over generated input with the ordinary tests, and the
//! `fuzz/` crate's targets, each a call of one function here, run them under `cargo-fuzz` in the
//! nightly workflow (ADR-0015).
//!
//! Where a parser reads more than one input (a status, a header and a body), the harness carves
//! them out of the bytes with [`Parts`], always in the same way, so that a reproducer the fuzzer
//! saves replays the same call.

mod auth;
mod clients;
mod model;
mod ports;
mod store;

pub use auth::{
    exchange_answer, gcloud_output, gcloud_search, key_file, oauth_client_file, pasted_token,
    redirect_request, renewal_answer, token_answer, token_info,
};
pub use clients::{
    api_refusal, clients_json, emulator_address, emulator_answers, locator_file, project_listing,
};
pub use model::{
    TYPED_JSON_LIMITS, firestore_pasted_query, firestore_paths, firestore_query_json,
    firestore_value_text, typed_json_file, typed_json_value,
};
pub use ports::{egress_url, google_error_answer, http_body, passphrase_record};
pub use store::{settings_file, store_layout, store_records};

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use firecraft_model::{Error, FactValue};

/// The name of every fuzz target, as the `fuzz/` crate and the corpus folders name it. A target's
/// harness is the function of the same name in this module.
pub const TARGETS: &[&str] = &[
    "key_file",
    "token_answer",
    "token_info",
    "oauth_client_file",
    "exchange_answer",
    "renewal_answer",
    "redirect_request",
    "gcloud_output",
    "gcloud_search",
    "pasted_token",
    "clients_json",
    "api_refusal",
    "project_listing",
    "emulator_answers",
    "locator_file",
    "emulator_address",
    "store_layout",
    "store_records",
    "settings_file",
    "egress_url",
    "http_body",
    "google_error_answer",
    "typed_json_value",
    "typed_json_file",
    "firestore_paths",
    "firestore_value_text",
    "firestore_query_json",
    "firestore_pasted_query",
    "passphrase_record",
];

/// What a parser made of an input, as a harness reports it once every rule held. A fuzz target
/// drops it; the ordinary test uses it to show that each seed corpus reaches both outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The parser took the input (or, where a harness feeds it several parsers, at least one
    /// did).
    Accepted,
    /// The parser refused it.
    Refused,
}

impl Outcome {
    /// `Accepted` when `accepted`.
    pub(crate) const fn of(accepted: bool) -> Self {
        if accepted {
            Self::Accepted
        } else {
            Self::Refused
        }
    }
}

/// The statuses a harness gives an answer, chosen by one byte of the input: those each reader
/// treats apart, and a few it must treat as unexpected.
const STATUSES: [u16; 16] = [
    200, 200, 200, 400, 401, 403, 404, 409, 429, 500, 503, 302, 204, 0, 599, 999,
];

/// The input, taken apart from the front: a byte, a line, the rest.
pub(crate) struct Parts<'a> {
    rest: &'a [u8],
}

impl<'a> Parts<'a> {
    pub(crate) const fn new(data: &'a [u8]) -> Self {
        Self { rest: data }
    }

    /// The next byte, or 0 once the input is used up.
    pub(crate) fn byte(&mut self) -> u8 {
        match self.rest.split_first() {
            Some((first, rest)) => {
                self.rest = rest;
                *first
            }
            None => 0,
        }
    }

    /// A status of [`STATUSES`], chosen by the next byte.
    pub(crate) fn status(&mut self) -> u16 {
        let index = pick(self.byte(), STATUSES.len());
        STATUSES.get(index).copied().unwrap_or(200)
    }

    /// The bytes up to the next line feed, which is taken off and not returned; the rest of the
    /// input when there is none.
    pub(crate) fn line(&mut self) -> &'a [u8] {
        match self.rest.iter().position(|byte| *byte == b'\n') {
            Some(at) => {
                let line = self.rest.get(..at).unwrap_or_default();
                self.rest = self.rest.get(at.saturating_add(1)..).unwrap_or_default();
                line
            }
            None => std::mem::take(&mut self.rest),
        }
    }

    /// Three bytes, little-endian: a length of up to 16 MiB.
    pub(crate) fn length(&mut self) -> usize {
        let bytes = [self.byte(), self.byte(), self.byte(), 0];
        usize::try_from(u32::from_le_bytes(bytes)).unwrap_or(usize::MAX)
    }

    /// The next `count` bytes, or as many as are left.
    pub(crate) fn take(&mut self, count: usize) -> &'a [u8] {
        let at = count.min(self.rest.len());
        let (taken, rest) = self.rest.split_at(at);
        self.rest = rest;
        taken
    }

    /// Whatever is left.
    pub(crate) fn rest(self) -> &'a [u8] {
        self.rest
    }
}

/// An index below `len` chosen by `byte`; 0 when `len` is 0.
pub(crate) fn pick(byte: u8, len: usize) -> usize {
    usize::from(byte).checked_rem(len).unwrap_or(0)
}

/// Runs a future to its end on this thread. The futures of the harnesses never wait for anything
/// outside themselves (no clock, no network); one that is still pending after many polls is a
/// defect the harness reports.
pub(crate) fn finish<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    for _ in 0..1_000_000 {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
    unreachable_in_harness("a future of a parser never finished")
}

/// Ends the harness with `why`: a rule the parser broke.
#[expect(
    clippy::panic,
    reason = "a harness reports a broken rule as a crash, the one thing a fuzzer sees"
)]
pub(crate) fn unreachable_in_harness(why: &str) -> ! {
    panic!("{why}")
}

/// How many lines `input` has: one more than its line feeds.
fn lines_of(input: &[u8]) -> u64 {
    let feeds = input.iter().filter(|byte| **byte == b'\n').count();
    u64::try_from(feeds).unwrap_or(u64::MAX).saturating_add(1)
}

/// Checks that a place a parser named in `input` is one: a line and a column from 1, the line no
/// further than the input has.
pub(crate) fn check_place(input: &[u8], line: u64, column: u64) {
    assert!(line >= 1 && column >= 1, "a place is counted from 1");
    assert!(
        line <= lines_of(input),
        "a place is beyond the input's last line"
    );
    let longest = u64::try_from(input.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    assert!(column <= longest, "a place is beyond the input's length");
}

/// The unsigned fact `name` of `error`.
fn unsigned_fact(error: &Error, name: &str) -> Option<u64> {
    match error.fact(name) {
        Some(FactValue::Unsigned(value)) => Some(value),
        _ => None,
    }
}

/// Checks that `error` is located in `input`: it has the facts `line` and `column`, and they name
/// a place of the input.
pub(crate) fn check_located(input: &[u8], error: &Error) {
    let line = unsigned_fact(error, "line");
    let column = unsigned_fact(error, "column");
    match (line, column) {
        (Some(line), Some(column)) => check_place(input, line, column),
        _ => unreachable_in_harness("a refusal that should be located names no line and column"),
    }
}

/// Checks that `error`, if it has a `line` or a `column`, has both, and that they name a place of
/// `input`.
pub(crate) fn check_located_if_placed(input: &[u8], error: &Error) {
    if error.fact("line").is_some() || error.fact("column").is_some() {
        check_located(input, error);
    }
}

/// The nesting of JSON text that a reader accepted: the most arrays and objects open at once,
/// counted on the text so that it does not depend on the reader under test. `None` when the
/// brackets do not balance, which text a reader accepted never does.
pub(crate) fn json_depth(input: &[u8]) -> Option<usize> {
    let mut depth: usize = 0;
    let mut deepest: usize = 0;
    let mut in_string = false;
    let mut escaped = false;
    for byte in input {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth = depth.saturating_add(1);
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0 && !in_string).then_some(deepest)
}

/// Checks that JSON text a reader accepted is within its limits.
pub(crate) fn check_within(input: &[u8], max_bytes: usize, max_depth: usize) {
    assert!(
        input.len() <= max_bytes,
        "a document above its size limit was accepted"
    );
    match json_depth(input) {
        Some(depth) => assert!(
            depth <= max_depth,
            "a document above its nesting limit was accepted"
        ),
        None => unreachable_in_harness("text whose brackets do not balance was accepted as JSON"),
    }
}

/// Checks that a stable error code is well formed.
pub(crate) fn check_code(error: &Error) {
    assert!(
        firecraft_model::ErrorCode::is_well_formed(error.code().as_str()),
        "an error without a well-formed code"
    );
}
