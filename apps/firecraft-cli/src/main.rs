//! # firecraft-cli (headless command-line interface)
//!
//! The composition root of the CLI: it wires the `platform-native` adapters into the engine, so
//! that every registered command can be listed and invoked by ID with JSON parameters (ARC-035).
//!
//! It must not depend on `ui`, on an interface library, on `platform-web` or on another app.
//! Behavior belongs in the library crates, not here.

fn main() {
    // Command listing and invocation are wired in by a later work package.
}
