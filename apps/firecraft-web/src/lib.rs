//! What the browser app does whatever draws its interface: the order of its start, the store's and
//! the network's adapters for the engine, and what the browser reports of the user's preferences.
//!
//! A host is a small program around it that names one interface toolkit: `src/web.rs` is the one on
//! egui, which ships. This library names none, so that the host on GPUI (ADR-0019) starts the page
//! by the same code; that host is the module `interface`, which only the feature `gpui-interface`
//! builds and no release does (ARC-091). On other targets than WebAssembly the library is empty.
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
//!    reads, since it cannot read the canvas (KC-086). The root element gets the release's version
//!    as `data-fc-version` (REL-031). Then the app reads what the page offers of what keeping data
//!    needs (a secure context, IndexedDB, WebCrypto, Web Locks). `start::open` does these three
//!    steps.
//! 4. `Opened::settle` asks the page's own origin for the deployment's `/canonical-origin.txt`
//!    (`firecraft_platform_web::canonical`, REL-034), before the store is opened. When it names
//!    another origin, the page goes there, keeping its path, and opens nothing here; when it cannot
//!    be read, the app keeps nothing at this origin. When there is none (a 404 or 410 answer, or
//!    the host's page served in its place), this origin is canonical. The root element carries
//!    `data-fc-not-canonical` when the app keeps nothing because of this rule. It asks
//!    only at an `https` origin in a secure context, or at a loopback address (SEC-021): anywhere
//!    else it keeps nothing either, and says why.
//! 5. `Settled::run` makes the engine once the host's toolkit has its canvas. With all of what
//!    keeping data needs, the engine gets the store in IndexedDB (`store.rs`) and opens it on a
//!    task; without any of it, the app runs in session-only mode: it opens no store, saves
//!    nothing, and says why (SEC-125). Either way the engine reaches the network through `fetch`,
//!    and addresses open in a new tab (`WebOpener`).
//!
//! The host then sets `data-fc-started`, which the web smoke tests wait for, or says that the app
//! cannot start and sets `data-fc-failed`. If this code never runs, because the script or the
//! module could not be loaded or failed its integrity check, the page's loader shows the page's
//! static message and sets the same mark (`xtask/src/web/dist.rs`). The page shows one of the two
//! messages, never both: the app's hides the loader's, and the loader shows its own only while the
//! app has set no mark.
//!
//! When the page is left (`pagehide`), the adapters end what it has in flight in the browser's
//! database and let the store's lock go (LOC-069, `firecraft_platform_web::leaving`); a page shown
//! again out of the browser's back/forward cache (`pageshow` with `persisted`) loads again, so
//! that it opens the store anew as any start does.

#[cfg(all(target_arch = "wasm32", feature = "gpui-interface"))]
pub mod interface;
#[cfg(target_arch = "wasm32")]
pub mod start;
#[cfg(target_arch = "wasm32")]
pub mod store;
