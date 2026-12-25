//! # firecraft-testkit (test kit, outside the layers)
//!
//! Shared test support. Today it holds the [`covers!`] marker of QA-030. Later it gains the
//! emulator harness, fixtures and the interface test harness, each behind a cargo feature of its
//! own, so that the default build stays free of dependencies and every crate can use the kit as a
//! dev-dependency without a heavy build.
//!
//! Production code must never depend on this crate: it is allowed only as a dev-dependency
//! (ARC-091, enforced by `cargo xtask layers`). Behind its features it may later depend on any
//! crate in layers L0 to L6, but not on an adapter or an app. It is also the one crate besides
//! `ui` that may depend on an interface library: the interface test harness uses the toolkit's
//! test library, behind a feature that only tests turn on (ARC-011).
//!
//! Property tests (Verify code P) take their configuration and shared generators from
//! [`property`], behind the `property` feature: see that module for how a property test is
//! written and why every run is deterministic.

#[cfg(feature = "emulators")]
#[expect(
    clippy::disallowed_methods,
    reason = "the test kit starts the Firebase CLI and its emulators, and the tools that look at \
              their processes and ports; no release build contains it (SEC-011, ARC-091)"
)]
pub mod emulators;

#[cfg(feature = "web")]
#[expect(
    clippy::disallowed_methods,
    reason = "the test kit starts the browsers' drivers for the web tests; no release build \
              contains it (SEC-011, ARC-091)"
)]
pub mod web;

/// The response headers a host sends with the web build, as the web archive's samples give them,
/// and the canonical-origin file of a deployment. `cargo xtask package web` and `package hosting`
/// compile this same file to write them, so that the smoke tests' server sends the headers the
/// archive ships. Behind `web`, and alone behind `hosting`.
#[cfg(any(feature = "web", feature = "hosting"))]
pub mod hosting;

#[cfg(feature = "property")]
pub mod property;

#[cfg(feature = "standins")]
pub mod standins;

/// A small Cloud Firestore in memory, behind the `documents` feature.
#[cfg(feature = "documents")]
pub mod documents;

/// The RS256 check of the token endpoint's stand-in and of the browser key prototype.
#[cfg(any(feature = "standins", feature = "web"))]
pub mod rs256;

/// The passphrase half of the browser key prototype of LOC-059, behind the `passphrase` feature.
#[cfg(feature = "passphrase")]
pub mod passphrase;

/// The conformance suite of the `KvStore` port, behind the `kv` feature.
#[cfg(feature = "kv")]
pub mod kv;

/// The rule of the `KeyProtector` port that fences its deletions by a record of the store, behind
/// the `kv` feature with the store's suite.
#[cfg(feature = "kv")]
pub mod keys;

/// The conformance checks of the `Clock` port's `sleep`, behind the `clock` feature.
#[cfg(feature = "clock")]
pub mod clock;

/// A recording stand-in for the `Signer` port, behind the `signer` feature.
#[cfg(feature = "signer")]
pub mod signer;

/// The fuzz harnesses of every parser of outside input (SEC-061, QA-045), behind the `fuzzing`
/// feature.
#[cfg(feature = "fuzzing")]
pub mod fuzzing;

/// Which kind of request a path is, for the tests of the privacy statement (SEC-093).
pub mod requests;

/// The words of the drive-letter contract test (KC-398), tested on every machine.
pub mod drives;
/// The search of saved bytes and memory for a secret, which the web app's browser tests run
/// (SEC-076, LOC-014), tested on every machine.
pub mod leaks;
mod net;
/// Programs that a test ends, under coverage measurement (QA-069).
pub mod profiles;
/// What the files of the built web site may hold (REL-036), tested on every machine.
pub mod site;
mod temp;

pub use net::{loopback_listener, loopback_listener_at};
pub use temp::TempDir;

/// Names the requirements a test proves, and what kind of test it is (QA-030).
///
/// Call it as the first statement of a `#[test]` function. A marker anywhere else is an error
/// that `cargo xtask trace` reports. The kinds are the Verify codes of the specifications that a
/// test can prove:
///
/// | Form | Kind |
/// | --- | --- |
/// | `covers!("ARC-010", "ARC-011")` | U, unit test |
/// | `covers!(P: "ARC-010")` | P, property-based test |
/// | `covers!(C: "ARC-010")` | C, contract test |
/// | `covers!(UI: "ARC-010")` | UI, interface test |
/// | `covers!(E: "ARC-010")` | E, end-to-end test |
/// | `covers!(W: "ARC-010")` | W, web smoke test |
/// | `covers!(B: "ARC-010")` | B, benchmark |
///
/// Review (R) and manual checks (M) are proven by evidence records, not tests (QA-038), so they
/// have no form here.
///
/// It expands to a constant item, so it costs nothing at run time, and it fails to compile unless
/// every argument is a string literal shaped like a requirement ID (see [`is_requirement_id`]).
/// `cargo xtask trace` reads these markers from the source and joins them with the test results;
/// whether a named requirement exists is checked there, against the specifications.
///
/// ```
/// use firecraft_testkit::covers;
///
/// covers!("ARC-010", "ARC-011");
/// covers!(P: "QA-061");
/// covers!(C: "QA-063");
/// covers!(UI: "UX-046", "UX-120",);
/// covers!(E: "QA-051");
/// covers!(W: "QA-053");
/// covers!(B: "ARC-060");
/// ```
///
/// (Every form is shown here, as a documentation test, rather than in a unit test: several
/// markers in one test would claim kinds of test that it is not.)
///
/// A malformed ID is a compile error:
///
/// ```compile_fail
/// use firecraft_testkit::covers;
///
/// covers!("arc-10");
/// ```
///
/// So is a kind that a test cannot prove:
///
/// ```compile_fail
/// use firecraft_testkit::covers;
///
/// covers!(R: "QA-040");
/// ```
#[macro_export]
macro_rules! covers {
    (P: $($id:literal),+ $(,)?) => { $crate::covers!(@ids $($id),+); };
    (C: $($id:literal),+ $(,)?) => { $crate::covers!(@ids $($id),+); };
    (UI: $($id:literal),+ $(,)?) => { $crate::covers!(@ids $($id),+); };
    (E: $($id:literal),+ $(,)?) => { $crate::covers!(@ids $($id),+); };
    (W: $($id:literal),+ $(,)?) => { $crate::covers!(@ids $($id),+); };
    (B: $($id:literal),+ $(,)?) => { $crate::covers!(@ids $($id),+); };
    (@ids $($id:literal),+) => {
        const _: () = {
            $(
                assert!(
                    $crate::is_requirement_id($id),
                    concat!("covers!: not a requirement ID: ", $id),
                );
            )+
        };
    };
    ($($id:literal),+ $(,)?) => { $crate::covers!(@ids $($id),+); };
}

/// Whether `id` has the shape `AREA-NNN` of a requirement ID: two to four upper-case ASCII
/// letters, a hyphen and three digits (see `docs/specs/README.md`).
///
/// This checks the shape only. It is a `const fn` so that [`covers!`] can check its arguments
/// while compiling.
#[must_use]
pub const fn is_requirement_id(id: &str) -> bool {
    match id.as_bytes() {
        [a, b, b'-', d1, d2, d3] => is_area(&[*a, *b]) && are_digits(*d1, *d2, *d3),
        [a, b, c, b'-', d1, d2, d3] => is_area(&[*a, *b, *c]) && are_digits(*d1, *d2, *d3),
        [a, b, c, d, b'-', d1, d2, d3] => is_area(&[*a, *b, *c, *d]) && are_digits(*d1, *d2, *d3),
        _ => false,
    }
}

const fn is_area(letters: &[u8]) -> bool {
    match letters {
        [] => true,
        [first, rest @ ..] => first.is_ascii_uppercase() && is_area(rest),
    }
}

const fn are_digits(a: u8, b: u8, c: u8) -> bool {
    a.is_ascii_digit() && b.is_ascii_digit() && c.is_ascii_digit()
}

/// Pictures of the interface kept in the repository, for both interface harnesses.
#[cfg(any(feature = "gui", feature = "ui"))]
pub mod snapshot;

/// The harness of the GPUI interface (ADR-0019), behind the `gui` feature.
#[cfg(feature = "gui")]
pub mod gui;

#[cfg(feature = "ui")]
pub mod ui;

#[cfg(test)]
mod tests {
    use super::is_requirement_id;

    #[test]
    fn accepts_requirement_ids_of_every_prefix_length() {
        covers!("QA-030");
        for id in ["QA-030", "ARC-010", "UX-046", "JOB-254", "ABCD-000"] {
            assert!(is_requirement_id(id), "{id} should be accepted");
        }
    }

    #[test]
    fn rejects_malformed_ids() {
        covers!("QA-030");
        for id in [
            "",
            "QA",
            "QA-",
            "QA-30",
            "QA-0300",
            "qa-030",
            "Q-030",
            "ABCDE-030",
            "QA_030",
            "QA-03a",
            "QA-030 ",
            " QA-030",
            "ÄB-030",
            "QA–030",
        ] {
            assert!(!is_requirement_id(id), "{id:?} should be rejected");
        }
    }

    #[test]
    fn marker_accepts_several_ids_and_a_trailing_comma() {
        covers!("QA-030");
        // Called through another name so that the trace does not count this test as proof of
        // the requirements used as sample arguments.
        use crate::covers as marker;
        marker!("QA-030", "ARC-010",);
    }
}
