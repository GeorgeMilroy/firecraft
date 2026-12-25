//! Writing the clipboard in the browser (SEC-033): `navigator.clipboard.writeText`, whose promise
//! says whether the browser wrote it. A browser may refuse, for want of a permission or of the
//! user's recent click, and the interface then says that the clipboard was not emptied. The
//! error is plain data, compiled everywhere; the call exists in the WebAssembly build only.
//! Nothing here reads the clipboard: a browser hands its text to the page when the user pastes.

use firecraft_model::{Category, Error, ErrorCode, error_code};

/// The browser offered no clipboard, or refused the write.
pub const WRITE_REFUSED: ErrorCode = error_code!("clipboard.write_refused");

/// The error of [`WRITE_REFUSED`].
#[must_use]
pub const fn write_refused() -> Error {
    Error::new(Category::Permission, WRITE_REFUSED)
}

#[cfg(target_arch = "wasm32")]
pub use web::{WebClipboard, write_text};

#[cfg(target_arch = "wasm32")]
mod web {
    use firecraft_model::Error;
    use firecraft_ports::BoxFuture;
    use js_sys::futures::JsFuture;
    use js_sys::{Function, Promise, Reflect};
    use wasm_bindgen::{JsCast, JsValue};

    use super::write_refused;

    /// Writes `text` to the clipboard (`navigator.clipboard.writeText(text)`), looked up when
    /// called, as the page's script would call it. The browser is asked before this returns, while
    /// the user's click still counts; what is returned waits for its answer.
    ///
    /// # Errors
    ///
    /// `clipboard.write_refused` when the page has no clipboard or the browser refused the write.
    pub fn write_text(text: &str) -> impl Future<Output = Result<(), Error>> + use<> {
        let asked = ask(text);
        async move {
            JsFuture::from(asked?)
                .await
                .map(|_| ())
                .map_err(|_| write_refused())
        }
    }

    /// The browser's clipboard as an interface writes it: each host gives it the shape of its
    /// interface's own port.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct WebClipboard;

    impl WebClipboard {
        /// Writes `text`, as [`write_text`] does.
        ///
        /// # Errors
        ///
        /// Those of [`write_text`].
        #[must_use]
        pub fn write_text(&self, text: &str) -> BoxFuture<'static, Result<(), Error>> {
            Box::pin(write_text(text))
        }
    }

    fn ask(text: &str) -> Result<Promise, Error> {
        let window = web_sys::window().ok_or_else(write_refused)?;
        let navigator: JsValue = window.navigator().into();
        let clipboard = Reflect::get(&navigator, &JsValue::from_str("clipboard"))
            .ok()
            .filter(JsValue::is_object)
            .ok_or_else(write_refused)?;
        let write: Function = Reflect::get(&clipboard, &JsValue::from_str("writeText"))
            .ok()
            .and_then(|value| value.dyn_into().ok())
            .ok_or_else(write_refused)?;
        write
            .call1(&clipboard, &JsValue::from_str(text))
            .map_err(|_| write_refused())?
            .dyn_into()
            .map_err(|_| write_refused())
    }
}
