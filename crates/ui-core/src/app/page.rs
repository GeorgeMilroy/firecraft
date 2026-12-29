//! Texts that the browser host shows in the page itself, outside the canvas, whichever toolkit
//! draws the interface: assistive technology reads the page, not the canvas (KC-086), and some of
//! these appear when the app does not start at all.

use firecraft_i18n::tr;

/// The notice of UX-132: the web build exposes no accessibility tree, and the desktop app
/// does.
#[must_use]
pub fn accessibility_notice() -> String {
    tr!(
        "Screen readers and other assistive technology cannot read this web version yet: the \
         browser sees a single drawing surface, not the controls on it. The desktop app for \
         Windows and macOS works with assistive technology."
    )
}

/// What the web version falls short of, in one notice for the first screen: that assistive
/// technology cannot read it (UX-132), and where production credentials are safer (SEC-074).
#[must_use]
pub fn web_limits() -> String {
    tr!(
        "Screen readers and other assistive technology cannot read this web version yet; the \
         desktop app works with them. For production credentials, the desktop app or a copy of \
         FireCraft that you host yourself is the safer choice."
    )
}

/// Why the app does not start inside a frame of another site (SEC-075).
#[must_use]
pub fn framed_refusal() -> String {
    tr!(
        "FireCraft does not run inside another site's page, because that page could lead you \
         into actions you did not mean to take. Open FireCraft in a tab of its own."
    )
}

/// Why the app did not start: the browser could not provide what it needs to draw.
#[must_use]
pub fn start_failed() -> String {
    tr!(
        "FireCraft could not start in this browser. It needs WebGPU or WebGL 2, which current \
         versions of Chrome, Edge, Firefox and Safari provide."
    )
}

/// What the page says when the browser took the graphics away while the app ran. The app ends with
/// them: what was typed is gone, and how a save ended that was under way is not known any more.
#[must_use]
pub fn graphics_lost() -> String {
    tr!(
        "FireCraft stopped because the browser took away the graphics it draws with. Changes that \
         were not saved are lost, and a save that was under way may or may not have finished. \
         Reload the page to start FireCraft again, and check what was saved last."
    )
}

/// What a browser may say when the page is left while an edit is unsaved (UX-365). Most say words
/// of their own instead.
#[must_use]
pub fn unsaved_edits() -> String {
    tr!("You have changes that are not saved. They are lost when you leave this page.")
}

/// What the page says after the app stopped on an internal error (SEC-043).
#[must_use]
pub fn crashed() -> String {
    tr!("FireCraft stopped because of an internal error. Reload the page to start it again.")
}
