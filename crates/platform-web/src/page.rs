//! The page the browser app runs in: where it is embedded, its canvas, the user's preferences,
//! and the marks and messages it leaves in the document. Compiled for `wasm32` only.
//!
//! The browser app reaches the document only through these functions, so that the browser
//! bindings stay in this adapter (ARC-021). The texts shown come from the caller, which takes
//! them from the interface crate's translation layer (ARC-070): this module holds none.
//!
//! The page (`apps/firecraft-web/index.html`) provides two elements: the canvas the app draws
//! in ([`CANVAS_ID`]) and a status paragraph ([`STATUS_ID`]) that assistive technology reads,
//! because it cannot read the canvas (KC-086, UX-132).

use std::rc::Rc;

use firecraft_model::{Category, Error, error_code};
use js_sys::Object;
use wasm_bindgen::JsCast;
use web_sys::{Document, Element, HtmlCanvasElement, MediaQueryList, Window};

use crate::listening::Listener;

/// The `id` of the canvas element in the page.
pub const CANVAS_ID: &str = "fc-canvas";

/// The `id` of the status paragraph in the page.
pub const STATUS_ID: &str = "fc-status";

/// The `id` of the page's static message, which the loader shows when the app's files cannot be
/// loaded or checked (`xtask/src/web/dist.rs`).
pub const UNAVAILABLE_ID: &str = "fc-unavailable";

/// Set on the root element once the app runs: its renderer is up and its first frame is
/// scheduled. Tests wait for it.
pub const STARTED: &str = "data-fc-started";
/// Set on the root element when the app refuses to run inside a frame of another origin
/// (SEC-075).
pub const REFUSED: &str = "data-fc-refused";
/// Set on the root element when the app could not start. The page's loader, which
/// `cargo xtask wasm` writes, sets it too when the app's script or module cannot be loaded or
/// fails its integrity check, and then shows the page's static message (`fc-unavailable`),
/// because no Rust code runs that could.
pub const FAILED: &str = "data-fc-failed";
/// Set on the root element after an internal error stopped the app (SEC-043).
pub const CRASHED: &str = "data-fc-crashed";
/// Set on the root element at start, with the version of the release as its value (REL-031), so
/// that a test or a person reading the page sees which release the origin serves.
pub const VERSION: &str = "data-fc-version";
/// Set on the root element when the page did not find that its origin is the deployment's canonical
/// one and opened no store (REL-034): `elsewhere` before it sends the user on, `unreadable` when
/// the deployment's file could not be read, `not-asked` when it was not asked for.
pub const NOT_CANONICAL: &str = "data-fc-not-canonical";

/// The class of the status paragraph while it only describes the canvas to assistive
/// technology: kept out of sight, because the canvas shows the same text.
const CLASS_FOR_ASSISTIVE_TECHNOLOGY: &str = "fc-assistive";
/// The class of the status paragraph when it is the only thing on the page.
const CLASS_VISIBLE: &str = "fc-message";

/// How deep a chain of frames is followed before it counts as foreign. Browsers limit nesting
/// far below this.
const MAX_FRAME_DEPTH: usize = 64;

/// Where the page is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// In a tab or window of its own.
    TopLevel,
    /// In a frame, and every frame around it, up to the top, has the page's own origin.
    SameOrigin,
    /// In a frame where some frame around it has another origin, or the origins cannot be read.
    OtherOrigin,
}

/// Where the page is shown (SEC-075).
///
/// It walks from the page to the top window. A parent whose origin script cannot read (the
/// browser refuses to tell a page another origin's location) or whose origin differs makes the
/// answer [`Framing::OtherOrigin`]; so does anything unexpected, so that a failure to check never
/// lets the app run in a foreign frame.
#[must_use]
pub fn framing() -> Framing {
    let Some(window) = web_sys::window() else {
        return Framing::OtherOrigin;
    };
    let Ok(own) = window.location().origin() else {
        return Framing::OtherOrigin;
    };
    let mut current = window;
    let mut framed = false;
    for _ in 0..MAX_FRAME_DEPTH {
        let parent = match current.parent() {
            Ok(Some(parent)) => parent,
            _ => return Framing::OtherOrigin,
        };
        if Object::is(parent.as_ref(), current.as_ref()) {
            return if framed {
                Framing::SameOrigin
            } else {
                Framing::TopLevel
            };
        }
        framed = true;
        match parent.location().origin() {
            Ok(origin) if origin == own => current = parent,
            _ => return Framing::OtherOrigin,
        }
    }
    Framing::OtherOrigin
}

/// The origin the page was served from, as the browser gives it (SEC-073), or `None` when it
/// cannot be read. The page shows it; it proves nothing, since it comes from the same server.
#[must_use]
pub fn origin() -> Option<String> {
    web_sys::window()?.location().origin().ok()
}

/// The path the page was served at, as the browser gives it; empty when it cannot be read, which is
/// not the root of the origin ([`crate::canonical::at_root`], SEC-079).
#[must_use]
pub fn path() -> String {
    web_sys::window()
        .and_then(|window| window.location().pathname().ok())
        .unwrap_or_default()
}

fn missing(code: firecraft_model::ErrorCode) -> Error {
    Error::new(Category::Internal, code)
}

fn window() -> Result<Window, Error> {
    web_sys::window().ok_or_else(|| missing(error_code!("browser.no_window")))
}

fn document() -> Result<Document, Error> {
    window()?
        .document()
        .ok_or_else(|| missing(error_code!("page.no_document")))
}

fn element(id: &str) -> Result<Element, Error> {
    document()?
        .get_element_by_id(id)
        .ok_or_else(|| missing(error_code!("page.element_missing")))
}

/// The canvas the app draws in.
///
/// # Errors
///
/// `Internal` when the page has no element with [`CANVAS_ID`] or it is not a canvas.
pub fn canvas() -> Result<HtmlCanvasElement, Error> {
    element(CANVAS_ID)?
        .dyn_into::<HtmlCanvasElement>()
        .map_err(|_| missing(error_code!("page.not_a_canvas")))
}

/// Sets a mark on the root element. A page that cannot be marked is left as it is: the mark is
/// for tests and diagnostics, and the app runs without it.
fn mark(attribute: &str) {
    mark_with(attribute, "");
}

/// Sets a mark with a value on the root element, as [`mark`] does.
fn mark_with(attribute: &str, value: &str) {
    if let Some(root) = document()
        .ok()
        .and_then(|document| document.document_element())
    {
        let _ = root.set_attribute(attribute, value);
    }
}

/// Marks the page with the version of the release it runs (REL-031).
pub fn mark_version(version: &str) {
    mark_with(VERSION, version);
}

/// Marks the page as one whose origin is not known to be the canonical one (REL-034), with why:
/// `elsewhere`, `unreadable` or `not-asked`.
pub fn mark_not_canonical(why: &str) {
    mark_with(NOT_CANONICAL, why);
}

/// Sends the browser to `address` in place of this page, so that the back button does not
/// return to it (REL-034).
///
/// # Errors
///
/// `Internal` when the page has no window, or the browser refused the address.
pub fn go_to(address: &str) -> Result<(), Error> {
    window()?
        .location()
        .replace(address)
        .map_err(|_| missing(error_code!("page.navigation_refused")))
}

/// Puts `text` in the status paragraph, for assistive technology only or for everyone. A message
/// for everyone is the page's only one: the loader's static message is hidden, because the app's
/// own says more precisely what happened. The loader in turn shows its message only while the
/// app has set no mark, so whichever of the two runs first, one message is shown.
fn status(text: &str, visible: bool) {
    if let Ok(paragraph) = element(STATUS_ID) {
        paragraph.set_text_content(Some(text));
        paragraph.set_class_name(if visible {
            CLASS_VISIBLE
        } else {
            CLASS_FOR_ASSISTIVE_TECHNOLOGY
        });
    }
    if visible && let Ok(unavailable) = element(UNAVAILABLE_ID) {
        let _ = unavailable.set_attribute("hidden", "");
    }
}

/// Describes the app to assistive technology, which cannot read the canvas (UX-132).
pub fn describe(text: &str) {
    status(text, false);
}

/// Marks the app as running.
pub fn mark_started() {
    mark(STARTED);
}

/// The app refuses to run here: shows `text` instead, and marks the page.
pub fn refuse(text: &str) {
    remove_canvas();
    status(text, true);
    mark(REFUSED);
}

/// The app could not start: shows `text` instead, and marks the page.
pub fn fail(text: &str) {
    remove_canvas();
    status(text, true);
    mark(FAILED);
}

/// An internal error stopped the app: shows `text` instead, and marks the page.
///
/// The question before the page is left goes too: what it asked about went with the app, and the
/// user is told to load the page again.
pub fn crashed(text: &str) {
    crate::unsaved::web::withdraw_for_good();
    remove_canvas();
    status(text, true);
    mark(CRASHED);
    // Last: a toolkit may hear that its field lost the keys.
    remove_fields();
}

/// Takes out of the page what a toolkit hears the keys through: a hidden field of its own, which
/// has no ID, while everything of the page's own has one (`index.html`). Without it the app would
/// go on typing, and answering its own questions, behind the message that it stopped.
fn remove_fields() {
    let body = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.body());
    let mut next = body.and_then(|body| body.first_element_child());
    while let Some(element) = next {
        next = element.next_element_sibling();
        let kind = element.tag_name();
        if element.id().is_empty()
            && ["textarea", "input"]
                .iter()
                .any(|field| kind.eq_ignore_ascii_case(field))
        {
            element.remove();
        }
    }
}

/// Takes the canvas out of the page, so that a message can take its place and the pointer reaches
/// nothing of the app; or so that a toolkit that makes a canvas of its own finds the place free.
/// The keys may still reach the app, through a field of the toolkit's beside the canvas.
pub fn remove_canvas() {
    if let Ok(canvas) = element(CANVAS_ID) {
        canvas.remove();
    }
}

/// Listens to the user's preferences until dropped ([`Preferences::watch`]).
pub struct PreferenceChanges {
    _listeners: Vec<Listener>,
}

/// The user's preferences that the browser reports through media queries: reduced motion
/// (UX-125) and a coarse pointer (UX-044). Each reading is live: a change in the system's
/// settings shows in the next frame.
#[derive(Debug, Default)]
pub struct Preferences {
    reduced_motion: Option<MediaQueryList>,
    coarse_pointer: Option<MediaQueryList>,
}

impl Preferences {
    /// The queries of this page's window. A query the browser does not support reads as `false`.
    #[must_use]
    pub fn new() -> Self {
        let query = |text: &str| {
            web_sys::window()
                .and_then(|window| window.match_media(text).ok())
                .flatten()
        };
        Self {
            reduced_motion: query("(prefers-reduced-motion: reduce)"),
            coarse_pointer: query("(pointer: coarse)"),
        }
    }

    /// Whether the user asks for reduced motion, or `None` when the browser offers no
    /// `matchMedia` to ask it with.
    #[must_use]
    pub fn reduced_motion(&self) -> Option<bool> {
        self.reduced_motion.as_ref().map(MediaQueryList::matches)
    }

    /// Calls `changed` whenever one of the two may have another answer, until what is returned is
    /// dropped: for a host that does not read them at every frame.
    #[must_use]
    pub fn watch(&self, changed: impl Fn() + 'static) -> PreferenceChanges {
        let changed = Rc::new(changed);
        let listeners = [&self.reduced_motion, &self.coarse_pointer]
            .into_iter()
            .flatten()
            .filter_map(|query| {
                let changed = Rc::clone(&changed);
                Listener::add(query.as_ref(), "change", move |_| changed())
            })
            .collect();
        PreferenceChanges {
            _listeners: listeners,
        }
    }

    /// Whether the primary pointer is coarse, such as a finger on a touch screen.
    #[must_use]
    pub fn coarse_pointer(&self) -> bool {
        self.coarse_pointer
            .as_ref()
            .is_some_and(MediaQueryList::matches)
    }
}
