//! # firecraft-web (browser app)
//!
//! The composition root of the browser build: it wires the `platform-web` adapters into the
//! engine and shows the `ui` crate's [`App`](firecraft_ui::app::App) in the page's canvas. It is
//! built with `trunk` for `wasm32-unknown-unknown` (ARC-012), by `cargo xtask wasm`, which then
//! fixes the file names, integrity values and content security policy of the result (SEC-070,
//! SEC-072). On other targets it compiles to an empty program, so that workspace-wide checks
//! cover it.
//!
//! It must not depend on `platform-native` or on another app, and it holds no interface text and
//! no browser bindings: the texts come from `firecraft-ui-core`, the page is reached through
//! `firecraft_platform_web::page`.
//!
//! ## Start
//!
//! The library beside this program (`src/lib.rs`) holds the order of the start and everything of
//! it that needs no toolkit. This program is the host on egui (`src/web.rs`): the toolkit's runner
//! starts on the canvas, and once it is up, the root element gets the `data-fc-started` mark. If
//! it cannot start (as in a browser with neither WebGPU nor WebGL 2), the page says why and gets
//! `data-fc-failed`.
//!
//! The theme follows the browser's `prefers-color-scheme` live (the toolkit passes it to egui).
//! Reduced motion and a coarse pointer come from the browser's media queries, read on every
//! frame (UX-125, UX-044).

#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

/// The app runs only in a browser; elsewhere there is nothing to start.
#[cfg(not(target_arch = "wasm32"))]
const fn main() {}
