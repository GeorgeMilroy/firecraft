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
//! no browser bindings: the texts come from `firecraft-ui`, the page is reached through
//! `firecraft_platform_web::page`.
//!
//! ## Start
//!
//! 1. The crash hook of `firecraft-ports` replaces the toolkit's, which would print the panic's
//!    message to the console: the note goes to the in-memory ring buffer (ARC-080, SEC-043), and
//!    the page says that the app stopped.
//! 2. Inside a frame of another origin the app refuses to start, before anything else runs, and
//!    says why on the page (SEC-075). The page's policy cannot forbid framing by itself, because
//!    a policy in a `meta` element cannot set `frame-ancestors` (KC-094).
//! 3. The notice of UX-132 goes into the page's status paragraph, which assistive technology
//!    reads, since it cannot read the canvas (KC-086).
//! 4. The toolkit's runner starts on the canvas; once it is up, the root element gets the
//!    `data-fc-started` mark that the web smoke tests wait for. If it cannot start (as in a
//!    browser with neither WebGPU nor WebGL 2), the page says why and gets `data-fc-failed`. If
//!    this code never runs, because the script or the module could not be loaded or failed its
//!    integrity check, the page's loader shows the page's static message and sets the same mark
//!    (`xtask/src/web/dist.rs`). The page shows one of the two messages, never both: the app's
//!    hides the loader's, and the loader shows its own only while the app has set no mark.
//!
//! Before the runner starts, the app reads what the page offers of what keeping data needs (a
//! secure context, IndexedDB, WebCrypto, Web Locks). With all of it, the engine gets the store
//! in IndexedDB (`store.rs`) and opens it on a task; without any of it, the app runs in
//! session-only mode: it opens no store, saves nothing, and says why (SEC-125). Either way the
//! engine reaches the network through `fetch`, and addresses open in a new tab (`WebOpener`).
//!
//! Before it opens the store, the task asks the page's own origin for the deployment's
//! `/canonical-origin.txt` (`firecraft_platform_web::canonical`, REL-034). When it names another
//! origin, the page goes there, keeping its path, and opens nothing here; when it cannot be read,
//! the app keeps nothing at this origin. When there is none (a 404 or 410 answer, or the host's
//! page served in its place), this origin is canonical. The root element carries the release's
//! version as `data-fc-version` (REL-031), and `data-fc-not-canonical` when the app keeps nothing
//! because of this rule.
//!
//! When the page is left (`pagehide`), the adapters end what it has in flight in the browser's
//! database and let the store's lock go (LOC-069, `firecraft_platform_web::leaving`); a page shown
//! again out of the browser's back/forward cache (`pageshow` with `persisted`) loads again, so
//! that it opens the store anew as any start does.
//!
//! The theme follows the browser's `prefers-color-scheme` live (the toolkit passes it to egui).
//! Reduced motion and a coarse pointer come from the browser's media queries, read on every
//! frame (UX-125, UX-044).

#[cfg(target_arch = "wasm32")]
mod store;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

/// The app runs only in a browser; elsewhere there is nothing to start.
#[cfg(not(target_arch = "wasm32"))]
const fn main() {}
