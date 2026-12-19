//! # xtask (project automation, outside the layers)
//!
//! `cargo xtask <command>` runs the project's checks, so that they are written in Rust and need
//! no shell, Python or JavaScript (ARC-001). Run `cargo xtask help` for the list of commands.
//!
//! No crate may depend on this one, and it depends on no FireCraft crate except
//! `firecraft-testkit`, as a dev-dependency. Its only external dependency is `serde_json`, to read
//! the output of `cargo metadata`; arguments are parsed by hand to keep it that way.

// Printing to the terminal is this program's whole interface, so the workspace's ban on printing
// (which exists to route application output through the logging facility) does not apply here.
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "xtask is a terminal program whose output is its interface"
)]

mod ci;
mod layers;
mod process;
mod wasm;

use std::process::ExitCode;

const USAGE: &str = "\
Usage: cargo xtask <command>

Commands:
  ci            Run every required check in order and print a summary (QA-093)
  fmt           Format the workspace
  fmt --check   Check formatting without changing files
  layers        Check the crate layering rules (ARC-010, ARC-011, ARC-014)
  wasm          Check that the web crates compile for wasm32-unknown-unknown (ARC-012)
  help          Show this message";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["ci"] => ci::run(),
        ["fmt"] => process::cargo(&["fmt", "--all"]),
        ["fmt", "--check"] => process::cargo(&["fmt", "--all", "--", "--check"]),
        ["layers"] => layers::run(),
        ["wasm"] => wasm::run(),
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
