//! Persistent storage (SEC-077, KC-338, KC-339): one call that asks the browser to keep the
//! origin's data under storage pressure, `navigator.storage.persist()`, and one that reads whether
//! it does, `navigator.storage.persisted()`. Asking is the caller's decision: SEC-077 asks when
//! the user first saves something, because Firefox answers with a prompt (KC-339). The answers
//! are plain data, compiled everywhere; the calls exist in the WebAssembly build only.

use firecraft_model::{Category, Error, ErrorCode, error_code};

/// What the browser answered about persistent storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Persistence {
    /// The origin's data is kept under storage pressure.
    Granted,
    /// It is not: the browser may clear it (KC-338).
    NotGranted,
    /// This browser, or this page, offers no such call: outside a secure context there is no
    /// `navigator.storage`.
    NotOffered,
}

impl Persistence {
    /// The answer of a call that resolved with `granted`.
    #[must_use]
    pub const fn of(granted: bool) -> Self {
        if granted {
            Self::Granted
        } else {
            Self::NotGranted
        }
    }

    /// A stable name, for the interface and the browser tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::NotGranted => "not granted",
            Self::NotOffered => "not offered",
        }
    }
}

/// The browser offered the call and refused it, or answered with something other than a yes or
/// a no.
pub const PERSISTENCE_FAILED: ErrorCode = error_code!("storage.persistence_failed");

/// The error of [`PERSISTENCE_FAILED`].
#[must_use]
pub const fn persistence_failed() -> Error {
    Error::new(Category::Internal, PERSISTENCE_FAILED)
}

#[cfg(target_arch = "wasm32")]
pub use web::{persisted, request_persistence};

#[cfg(target_arch = "wasm32")]
mod web {
    use firecraft_model::Error;
    use js_sys::futures::JsFuture;
    use js_sys::{Function, Promise, Reflect};
    use wasm_bindgen::{JsCast, JsValue};

    use super::{Persistence, persistence_failed};

    /// Calls `method` of `navigator.storage`, or answers [`Persistence::NotOffered`] when the
    /// page has no such method.
    async fn ask(method: &str) -> Result<Persistence, Error> {
        let Some(window) = web_sys::window() else {
            return Ok(Persistence::NotOffered);
        };
        let navigator: JsValue = window.navigator().into();
        let storage =
            Reflect::get(&navigator, &JsValue::from_str("storage")).unwrap_or(JsValue::UNDEFINED);
        if !storage.is_object() {
            return Ok(Persistence::NotOffered);
        }
        let Some(function) = Reflect::get(&storage, &JsValue::from_str(method))
            .ok()
            .and_then(|value| value.dyn_into::<Function>().ok())
        else {
            return Ok(Persistence::NotOffered);
        };
        let promise: Promise = function
            .call0(&storage)
            .map_err(|_| persistence_failed())?
            .dyn_into()
            .map_err(|_| persistence_failed())?;
        JsFuture::from(promise)
            .await
            .ok()
            .and_then(|answer| answer.as_bool())
            .map(Persistence::of)
            .ok_or_else(persistence_failed)
    }

    /// Asks the browser to keep the origin's data (`navigator.storage.persist()`). Firefox asks
    /// the user (KC-339); Chromium and Safari decide by themselves.
    ///
    /// # Errors
    ///
    /// `storage.persistence_failed` when the browser refused the call.
    pub async fn request_persistence() -> Result<Persistence, Error> {
        ask("persist").await
    }

    /// Whether the browser keeps the origin's data (`navigator.storage.persisted()`), without
    /// asking for anything.
    ///
    /// # Errors
    ///
    /// `storage.persistence_failed` when the browser refused the call.
    pub async fn persisted() -> Result<Persistence, Error> {
        ask("persisted").await
    }
}
