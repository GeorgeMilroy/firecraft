//! Whether the browser has a network at all (PRD-017).
//!
//! `navigator.onLine` says `false` when the browser knows of no network. `true` promises nothing
//! about a host: a request can fail all the same and then says why itself. So what is read here
//! only chooses whether the offline banner is shown; it never keeps a request from being tried,
//! and nothing is sent to find out.

/// Whether the page counts as online, from what the browser says; one that says nothing does.
#[must_use]
pub fn counts_as_online(said: Option<bool>) -> bool {
    said != Some(false)
}

/// The last answer that was passed on: the browser may tell the same one twice.
#[derive(Clone, Copy, Debug)]
pub struct Told(bool);

impl Told {
    /// `online` is known already.
    #[must_use]
    pub const fn new(online: bool) -> Self {
        Self(online)
    }

    /// `online`, when it is not what was told last.
    pub fn news(&mut self, online: bool) -> Option<bool> {
        let changed = self.0 != online;
        self.0 = online;
        changed.then_some(online)
    }
}

#[cfg(target_arch = "wasm32")]
pub mod web {
    //! `navigator.onLine`, and the events `online` and `offline` of the window.

    use std::cell::RefCell;
    use std::rc::Rc;

    use js_sys::Reflect;
    use wasm_bindgen::JsValue;

    use super::{Told, counts_as_online};
    use crate::listening::Listener;

    /// Whether the browser counts as online now.
    #[must_use]
    pub fn is_online() -> bool {
        counts_as_online(web_sys::window().and_then(|window| {
            Reflect::get(&window.navigator(), &JsValue::from_str("onLine"))
                .ok()?
                .as_bool()
        }))
    }

    /// Tells a host when the browser goes offline and comes back, until it is dropped.
    pub struct Connection {
        _listeners: Vec<Listener>,
    }

    impl Connection {
        /// Calls `changed` with whether the browser is online, at every change from `known`, what
        /// the host read with [`is_online`] before.
        #[must_use]
        pub fn watch(known: bool, changed: impl FnMut(bool) + 'static) -> Self {
            let state = Rc::new(RefCell::new((Told::new(known), changed)));
            let listeners = web_sys::window().map_or_else(Vec::new, |window| {
                ["online", "offline"]
                    .into_iter()
                    .filter_map(|event| {
                        let state = Rc::clone(&state);
                        Listener::add(window.as_ref(), event, move |_| {
                            if let Ok(mut state) = state.try_borrow_mut() {
                                let (told, changed) = &mut *state;
                                if let Some(online) = told.news(is_online()) {
                                    changed(online);
                                }
                            }
                        })
                    })
                    .collect()
            });
            Self {
                _listeners: listeners,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Told, counts_as_online};
    use firecraft_testkit::covers;

    #[test]
    fn only_a_browser_that_says_so_is_offline_and_each_change_is_told_once() {
        covers!("PRD-017");
        assert!(!counts_as_online(Some(false)));
        assert!(counts_as_online(Some(true)));
        assert!(counts_as_online(None));
        let mut told = Told::new(true);
        assert_eq!(told.news(true), None);
        assert_eq!(told.news(false), Some(false));
        assert_eq!(told.news(false), None);
        assert_eq!(told.news(true), Some(true));
    }
}
