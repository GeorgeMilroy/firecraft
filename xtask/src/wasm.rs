//! `cargo xtask wasm`: the web crates compile for `wasm32-unknown-unknown` (ARC-012).
//!
//! It runs Clippy for that target rather than a plain `cargo check`, so that code compiled only
//! for the browser gets the same lints as the rest (SEC-088).

use crate::layers;
use crate::process;

pub const TARGET: &str = "wasm32-unknown-unknown";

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
    ])
    // The release build and its checks (ARC-065, SEC-070 to SEC-072) are in `web`.
}
