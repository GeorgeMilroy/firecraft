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
    process::cargo(&args)

    // Still to come, from the work package that adds the trunk build, as rows of their own in
    // `cargo xtask ci`:
    // - ARC-065: build the browser app with the `release-web` profile, then fail above 24 MiB
    //   uncompressed and report the module against its 16 MiB and 5 MiB (Brotli) budgets.
    // - SEC-072: recompute the hashes of the final script and WebAssembly files and fail if a
    //   file name, an integrity value or the loader hash in the content security policy differs.
}
