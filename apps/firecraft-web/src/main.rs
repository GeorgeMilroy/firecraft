//! # firecraft-web (browser app)
//!
//! The composition root of the browser build: it wires the `platform-web` adapters into the
//! engine and shows the `ui` crate in a canvas. It is built with `trunk` for
//! `wasm32-unknown-unknown` (ARC-012) and also compiles on desktop targets so that
//! workspace-wide checks cover it.
//!
//! It must not depend on `platform-native` or on another app. Behavior belongs in the library
//! crates, not here.

fn main() {
    // The canvas, the engine and the adapters are wired in by a later work package.
}
