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

pub fn run() -> Result<(), String> {
    let packages = layers::wasm_packages();
    let mut args = vec!["clippy", "--target", TARGET, "--locked"];
    for package in &packages {
        args.push("--package");
        args.push(package);
    }
    args.extend(["--", "-D", "warnings"]);
    println!(
        "Checking {} crates for {TARGET} with Clippy: {}",
        packages.len(),
        packages.join(", ")
    );
    process::cargo(&args)?;
    // The browser probe of the browser tests is an example of the browser app, which the
    // command above does not reach: it gets the same lints for the same target.
    process::cargo(&[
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
    ])?;
    // The interface in the page that is not released yet, which only its feature compiles.
    process::cargo(UNRELEASED_ARGS)
    // The release build and its checks (ARC-065, SEC-070 to SEC-072) are in `web`.
}

#[cfg(test)]
mod tests {
    use super::{TARGET, UNRELEASED_ARGS};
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
    }
}
