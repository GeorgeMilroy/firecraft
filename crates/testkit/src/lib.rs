//! # firecraft-testkit (test kit, outside the layers)
//!
//! Shared test support. Today it holds the [`covers!`] marker of QA-030. Later it gains the
//! emulator harness, fixtures and the interface test harness, each behind a cargo feature of its
//! own, so that the default build stays free of dependencies and every crate can use the kit as a
//! dev-dependency without a heavy build.
//!
//! Production code must never depend on this crate: it is allowed only as a dev-dependency
//! (ARC-091, enforced by `cargo xtask layers`). Behind its features it may later depend on any
//! crate in layers L0 to L5, but not on an adapter or an app.

/// Names the requirements a test proves (QA-030).
///
/// Call it as the first statement of a test. It expands to a constant item, so it costs nothing
/// at run time, and it fails to compile unless every argument is a string literal shaped like a
/// requirement ID (see [`is_requirement_id`]). `cargo xtask trace` reads these markers from the
/// source and joins them with the test results; whether a named requirement exists is checked
/// there, against the specifications.
///
/// ```
/// use firecraft_testkit::covers;
///
/// covers!("ARC-010", "ARC-011");
/// ```
///
/// A malformed ID is a compile error:
///
/// ```compile_fail
/// use firecraft_testkit::covers;
///
/// covers!("arc-10");
/// ```
#[macro_export]
macro_rules! covers {
    ($($id:literal),+ $(,)?) => {
        const _: () = {
            $(
                assert!(
                    $crate::is_requirement_id($id),
                    concat!("covers!: not a requirement ID: ", $id),
                );
            )+
        };
    };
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
        covers!("QA-030", "ARC-010",);
    }
}
