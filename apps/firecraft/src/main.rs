//! # firecraft (desktop app)
//!
//! The composition root of the desktop app: it wires the `platform-native` adapters into the
//! engine and shows the `ui` crate in a native window.
//!
//! Only this app, `firecraft-cli` and `firecraft-web` may depend on adapters, and only this app
//! and `firecraft-web` may depend on an interface library (ARC-010, ARC-011). It must not depend
//! on `platform-web` or on another app. Behavior belongs in the library crates, not here.

fn main() {
    // The window, the engine and the adapters are wired in by a later work package.
}
