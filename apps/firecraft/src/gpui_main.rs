//! # firecraft-gpui (desktop app)
//!
//! The desktop program on GPUI (ADR-0019), which is built only where its feature is named: no
//! release holds it. It shows `firecraft-gui`'s [`AppView`](firecraft_gui::app::AppView) in a
//! native window over the composition of `firecraft_host`, which it shares with the program that
//! ships, and whose documentation has the exit codes, `--self-test` and the store.
//!
//! - `platform.rs`: the toolkit over this system, the one part that differs between them.
//! - `window.rs`: the window, and how it ends.
//! - `view.rs`: what is around the interface inside the window: the system's reduced-motion
//!   setting, the window keys of a Mac, and the self-test's marker.
//! - `menu.rs`: the application menu of a Mac.
//! - `reading.rs`: `--self-test`.

// No console on Windows, as in the program that ships; see `main.rs`.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod menu;
mod platform;
mod reading;
mod view;
mod window;

use std::process::ExitCode;

use firecraft_host::start::{self, Program};
use firecraft_model::text;

fn main() -> ExitCode {
    start::main(
        &Program {
            usage: text!("firecraft-gpui [--self-test]"),
            renderer: text!("gpui"),
        },
        window::show,
    )
}
