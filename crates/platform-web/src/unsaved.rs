//! Asking the user before the page is left while an edit is unsaved (UX-365).
//!
//! While an edit is unsaved, `window.onbeforeunload` holds a handler that asks the browser to
//! confirm leaving; as soon as none is, the property is cleared, so that the request stands in
//! the way of nothing else, such as the back/forward cache (LOC-069). Whether and with what words
//! a browser then asks is the browser's own (KC-581): the unsaved mark on the tab stays the
//! warning where it does not.
//!
//! When the request is made and withdrawn is plain data, tested on every target; the browser's
//! property is behind [`Request`], which `web` implements.

/// The browser's confirm-before-leave request.
pub trait Request {
    /// Makes the request.
    fn make(&self);
    /// Withdraws it.
    fn withdraw(&self);
}

/// Whether the browser is asked to confirm leaving. The host tells it, as often as it likes,
/// whether an edit is unsaved; the browser is reached only when that changes.
#[derive(Debug)]
pub struct Unsaved<R: Request> {
    request: R,
    made: bool,
}

impl<R: Request> Unsaved<R> {
    /// Nothing is unsaved yet, and nothing asked.
    pub const fn new(request: R) -> Self {
        Self {
            request,
            made: false,
        }
    }

    /// Whether an edit is unsaved now.
    pub fn tell(&mut self, unsaved: bool) {
        if self.made == unsaved {
            return;
        }
        self.made = unsaved;
        if unsaved {
            self.request.make();
        } else {
            self.request.withdraw();
        }
    }
}

impl<R: Request> Drop for Unsaved<R> {
    fn drop(&mut self) {
        self.tell(false);
    }
}

#[cfg(target_arch = "wasm32")]
pub mod web {
    //! `window.onbeforeunload`.

    use std::cell::Cell;

    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_sys::BeforeUnloadEvent;

    use super::Request;

    /// The page's `onbeforeunload` property. Nothing else of the page may set it.
    #[derive(Debug)]
    pub struct BeforeUnload {
        asked: Closure<dyn FnMut(BeforeUnloadEvent)>,
    }

    impl BeforeUnload {
        /// The request, not made yet. `words` are for a browser that shows a page's own.
        #[must_use]
        pub fn new(words: String) -> Self {
            Self {
                asked: Closure::new(move |event: BeforeUnloadEvent| {
                    // The standard's way to ask, and the older one: a return value that is not
                    // empty.
                    event.prevent_default();
                    event.set_return_value(&words);
                }),
            }
        }
    }

    thread_local! {
        /// The page is to be left without a question: it loads again or crashed.
        static FOR_GOOD: Cell<bool> = const { Cell::new(false) };
    }

    /// Takes the request back, whoever made it, and lets none be made on this page any more: the
    /// page is about to load again because its store is closed (LOC-069), or the app crashed.
    /// Nothing of it can be saved then, and a user who chose to stay would keep a dead page.
    pub fn withdraw_for_good() {
        FOR_GOOD.set(true);
        if let Some(window) = web_sys::window() {
            window.set_onbeforeunload(None);
        }
    }

    impl Request for BeforeUnload {
        fn make(&self) {
            if !FOR_GOOD.get()
                && let Some(window) = web_sys::window()
            {
                window.set_onbeforeunload(Some(self.asked.as_ref().unchecked_ref()));
            }
        }

        fn withdraw(&self) {
            if let Some(window) = web_sys::window() {
                window.set_onbeforeunload(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{Request, Unsaved};
    use firecraft_testkit::covers;

    #[derive(Default)]
    struct Calls(RefCell<Vec<&'static str>>);

    impl Request for &Calls {
        fn make(&self) {
            self.0.borrow_mut().push("make");
        }

        fn withdraw(&self) {
            self.0.borrow_mut().push("withdraw");
        }
    }

    #[test]
    fn the_browser_is_asked_only_while_an_edit_is_unsaved() {
        covers!("ARC-048");
        let calls = Calls::default();
        let mut unsaved = Unsaved::new(&calls);
        unsaved.tell(false);
        assert!(calls.0.take().is_empty(), "nothing was unsaved");
        unsaved.tell(true);
        unsaved.tell(true);
        assert_eq!(calls.0.take(), ["make"]);
        unsaved.tell(false);
        unsaved.tell(false);
        assert_eq!(calls.0.take(), ["withdraw"]);
    }

    #[test]
    fn a_request_does_not_outlive_what_made_it() {
        covers!("ARC-048");
        let calls = Calls::default();
        let mut unsaved = Unsaved::new(&calls);
        unsaved.tell(true);
        drop(unsaved);
        assert_eq!(calls.0.take(), ["make", "withdraw"]);
        drop(Unsaved::new(&calls));
        assert!(calls.0.take().is_empty());
    }
}
