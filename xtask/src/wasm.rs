//! `cargo xtask wasm`: the web crates compile for `wasm32-unknown-unknown` (ARC-012).
//!
//! It runs Clippy for that target rather than a plain `cargo check`, so that code compiled only
//! for the browser gets the same lints as the rest (SEC-088).

use crate::layers;
use crate::process;

pub const TARGET: &str = "wasm32-unknown-unknown";

/// The browser app with its feature of [`layers::UNRELEASED_FEATURES`]. No other row compiles that
/// code: the lints of the workspace turn every feature on, but for this machine's own target.
const UNRELEASED_ARGS: &[&str] = &[
    "clippy",
    "--target",
    TARGET,
    "--locked",
    "--package",
    "firecraft-web",
    "--lib",
    "--features",
    "gpui-interface",
    "--",
    "-D",
    "warnings",
];

/// Clippy's arguments for all that is compiled for the browser.
fn checks() -> Vec<Vec<&'static str>> {
    let mut crates = vec!["clippy", "--target", TARGET, "--locked"];
    for package in layers::wasm_packages() {
        crates.extend(["--package", package]);
    }
    crates.extend(["--", "-D", "warnings"]);
    // The browser probe of the browser tests is an example of the browser app, which the
    // command above does not reach: it gets the same lints for the same target.
    let probe = vec![
        "clippy",
        "--target",
        TARGET,
        "--locked",
        "--package",
        crate::web::PROBE_PACKAGE,
        "--example",
        crate::web::PROBE_EXAMPLE,
        "--",
        "-D",
        "warnings",
    ];
    // The interface in the page that is not released yet, which only its feature compiles.
    vec![crates, probe, UNRELEASED_ARGS.to_vec()]
}

pub fn run() -> Result<(), String> {
    let packages = layers::wasm_packages();
    println!(
        "Checking {} crates for {TARGET} with Clippy: {}",
        packages.len(),
        packages.join(", ")
    );
    checks().iter().try_for_each(|args| process::cargo(args))
    // The release build and its checks (ARC-065, SEC-070 to SEC-072) are in `web`.
}

#[cfg(test)]
mod tests {
    use super::{TARGET, UNRELEASED_ARGS, checks};
    use crate::layers::UNRELEASED_FEATURES;
    use firecraft_testkit::covers;

    #[test]
    fn the_interface_in_the_page_that_is_not_released_is_linted_too() {
        covers!("ARC-012", "SEC-088");
        let after = |flag: &str| {
            let at = UNRELEASED_ARGS.iter().position(|arg| *arg == flag);
            at.and_then(|at| UNRELEASED_ARGS.get(at.saturating_add(1)))
        };
        let (package, feature) = (after("--package").unwrap(), after("--features").unwrap());
        assert!(UNRELEASED_FEATURES.contains(&(*package, *feature)));
        assert_eq!(after("--target"), Some(&TARGET));
        assert!(UNRELEASED_ARGS.ends_with(&["--", "-D", "warnings"]));
        assert!(checks().iter().any(|args| args == UNRELEASED_ARGS));
    }

    #[test]
    fn every_crate_for_the_browser_and_the_probe_are_linted() {
        covers!("ARC-012", "SEC-088");
        let checks = checks();
        for args in &checks {
            assert!(args.starts_with(&["clippy", "--target", TARGET, "--locked"]));
            assert!(args.ends_with(&["--", "-D", "warnings"]));
        }
        let all: Vec<&str> = checks.concat();
        for package in crate::layers::wasm_packages() {
            assert!(all.windows(2).any(|pair| pair == ["--package", package]));
        }
        let probe = ["--example", crate::web::PROBE_EXAMPLE];
        assert!(all.windows(2).any(|pair| pair == probe));
    }
}
