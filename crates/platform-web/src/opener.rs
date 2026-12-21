//! The `Opener` port in the browser (SEC-011). Compiled for `wasm32` only; which addresses it
//! hands over and its errors are plain data in [`crate::vault`], tested on desktop.
//!
//! An `https` address is opened in a new browsing context, `window.open(address, "_blank",
//! "noopener,noreferrer")`: the page it opens has no handle back to this one and receives no
//! `Referer`. Every other scheme is refused before the browser is asked. No address is ever
//! assigned to the page's own location.
//!
//! A browser blocks a pop-up opened without transient activation (a click or a key press just
//! before), so where the browser reports the page's activation and there is none, the opener
//! refuses with `opener.popup_blocked` without asking: the interface shows the address to copy.
//! With `noopener` the browser answers `null` whether it opened the page or not (KC-411), so a
//! pop-up blocked for another reason (a setting of the user's) cannot be told from an opened one;
//! only a call the browser refused by throwing is reported as blocked too.

use firecraft_model::Error;
use firecraft_ports::{BoxFuture, Opener, Url};
use js_sys::{Function, Reflect};
use wasm_bindgen::{JsCast, JsValue};

use crate::vault::{OPEN_FEATURES, OPEN_TARGET, openable, popup_blocked};

/// The `Opener` port in the browser (see the module documentation).
#[derive(Clone, Copy, Debug, Default)]
pub struct WebOpener;

/// Whether the page has transient activation, where the browser can say.
fn has_activation(window: &web_sys::Window) -> Option<bool> {
    let navigator: JsValue = window.navigator().into();
    let activation = Reflect::get(&navigator, &JsValue::from_str("userActivation")).ok()?;
    if activation.is_undefined() || activation.is_null() {
        return None;
    }
    Reflect::get(&activation, &JsValue::from_str("isActive"))
        .ok()?
        .as_bool()
}

impl WebOpener {
    /// The opener.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    fn open_now(url: &Url) -> Result<(), Error> {
        openable(url)?;
        let window = web_sys::window().ok_or_else(popup_blocked)?;
        if has_activation(&window) == Some(false) {
            return Err(popup_blocked());
        }
        // `window.open` is looked up when called, as the page's script would call it.
        let open: Function = Reflect::get(&window, &JsValue::from_str("open"))
            .ok()
            .and_then(|value| value.dyn_into().ok())
            .ok_or_else(popup_blocked)?;
        open.call3(
            &window,
            &JsValue::from_str(url.as_str()),
            &JsValue::from_str(OPEN_TARGET),
            &JsValue::from_str(OPEN_FEATURES),
        )
        .map(|_| ())
        .map_err(|_| popup_blocked())
    }
}

impl Opener for WebOpener {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        let result = Self::open_now(url);
        Box::pin(async move { result })
    }
}
