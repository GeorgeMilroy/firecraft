//! Whether the page has graphics to draw with, and whether it keeps them, for a toolkit that makes
//! its own canvas and does not say how its start ended (PRD-002).
//!
//! Such a toolkit puts a canvas into the page, asks for WebGPU, and tries WebGL 2 on a canvas in
//! place of the first when that fails. Its host is called when the graphics are there. When there
//! are none, it takes the canvas away and writes a sentence of its own with the browser's raw
//! error into the page, and calls nobody. The page is to say in one message of its own what
//! happened, so it is asked beforehand what the browser offers, and then watched.
//!
//! A slow start is no failure: the first start of a machine's graphics can take many seconds. So
//! nothing is ever concluded from time alone, but only from what the page holds: the toolkit's
//! sentence, or no canvas where there was one. After [`LONGEST`] a page that never got a canvas
//! has failed too, because a toolkit that starts makes one at once; one that has a canvas is
//! waited for however long it takes.
//!
//! What follows from what is seen is plain data, tested on every target; the page is in `web`.

use std::time::Duration;

/// How long a toolkit that made no canvas at all is waited for.
pub const LONGEST: Duration = Duration::from_secs(20);

/// What the page holds of the toolkit's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The canvas it draws on, or tries to.
    pub canvas: bool,
    /// Its own words that there are no graphics.
    pub refused: bool,
}

/// The start of the toolkit's graphics, as far as it can be seen.
#[derive(Debug, Default)]
pub struct Start {
    had_canvas: bool,
    over: bool,
}

impl Start {
    /// The page holds `seen` now, all that belongs together having been done. Whether the start
    /// failed; said once.
    pub fn sees(&mut self, seen: Seen) -> bool {
        let gone = self.had_canvas && !seen.canvas;
        self.had_canvas |= seen.canvas;
        self.ends(seen.refused || gone)
    }

    /// [`LONGEST`] is over, and the page holds `seen`. Whether the start failed; said once.
    pub fn waited(&mut self, seen: Seen) -> bool {
        self.sees(seen) || self.ends(!seen.canvas)
    }

    /// The graphics are there: whatever the page holds from now on is no failed start.
    pub const fn began(&mut self) {
        self.over = true;
    }

    const fn ends(&mut self, failed: bool) -> bool {
        let first = failed && !self.over;
        self.over |= failed;
        first
    }
}

#[cfg(target_arch = "wasm32")]
pub mod web {
    //! The page's canvas, what the browser offers to draw on it, and what the toolkit does to it.

    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use firecraft_ports::{Clock as _, Spawner as _};
    use js_sys::futures::JsFuture;
    use js_sys::{Array, Function, Promise, Reflect};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::{Element, HtmlCanvasElement, MutationObserver, MutationObserverInit};

    use super::{LONGEST, Seen, Start};
    use crate::listening::Listener;
    use crate::page::{self, CANVAS_ID};
    use crate::{BrowserClock, BrowserSpawner};

    /// Whether the browser offers WebGL 2 or an adapter of WebGPU. That it does not is certain;
    /// that it does promises no start, which [`watch`] sees.
    pub async fn offered() -> bool {
        // WebGL 2 answers at once, so WebGPU, which may take long, is asked only without it.
        offers_webgl2() || offers_webgpu().await.is_some()
    }

    fn call(of: &JsValue, name: &str, arguments: &Array) -> Option<JsValue> {
        let function: Function = Reflect::get(of, &JsValue::from_str(name))
            .ok()?
            .dyn_into()
            .ok()?;
        function.apply(of, arguments).ok()
    }

    fn offers_webgl2() -> bool {
        let canvas = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.create_element("canvas").ok())
            .and_then(|canvas| canvas.dyn_into::<HtmlCanvasElement>().ok());
        let Some(context) = canvas.and_then(|canvas| canvas.get_context("webgl2").ok().flatten())
        else {
            return false;
        };
        // A page may have a few contexts only: this one is given back at once.
        let name = Array::of1(&JsValue::from_str("WEBGL_lose_context"));
        if let Some(extension) = call(&context, "getExtension", &name)
            && extension.is_object()
        {
            call(&extension, "loseContext", &Array::new());
        }
        true
    }

    async fn offers_webgpu() -> Option<()> {
        let navigator: JsValue = web_sys::window()?.navigator().into();
        let gpu = Reflect::get(&navigator, &JsValue::from_str("gpu"))
            .ok()
            .filter(JsValue::is_object)?;
        let asked: Promise = call(&gpu, "requestAdapter", &Array::new())?
            .dyn_into()
            .ok()?;
        let adapter = JsFuture::from(asked).await.ok()?;
        adapter.is_object().then_some(())
    }

    /// What draws on the page's canvas, for the diagnostics bundle (ARC-082).
    #[must_use]
    pub fn backend() -> Option<&'static str> {
        let canvas = page::canvas().ok()?;
        // A canvas gives the context it has when it is asked for that kind, and none of another.
        let is_webgl2 = canvas.get_context("webgl2").ok()?.is_some();
        Some(if is_webgl2 { "WebGL 2" } else { "WebGPU" })
    }

    type Failed = Box<dyn FnOnce()>;

    struct Watched {
        observer: MutationObserver,
        /// Called by the observer, which must not outlive it.
        _heard: Closure<dyn FnMut()>,
        start: Rc<RefCell<Start>>,
    }

    thread_local! {
        /// The page has one thread and one start. It is not kept by whoever waits for that: a
        /// toolkit that fails drops what it was to call.
        static WATCHED: RefCell<Option<Watched>> = const { RefCell::new(None) };
    }

    /// Watches the toolkit's start, from just before it, until [`began`]. The toolkit's canvas gets
    /// the ID of the page's ([`CANVAS_ID`]) as soon as it is there, so that a message can take its
    /// place; its own words are taken away; and `failed` is called when there are no graphics, at
    /// most once.
    pub fn watch(failed: impl FnOnce() + 'static) {
        let start = Rc::new(RefCell::new(Start::default()));
        let failed: Rc<Cell<Option<Failed>>> = Rc::new(Cell::new(Some(Box::new(failed))));
        let ends = move || {
            if let Some(failed) = failed.take() {
                failed();
            }
        };
        let (watched, end) = (Rc::clone(&start), ends.clone());
        // The browser calls this when the task that changed the page is done, so that a canvas
        // that another one replaced at once is not missed.
        let heard = Closure::<dyn FnMut()>::new(move || {
            let seen = tidy();
            let has_failed = watched.borrow_mut().sees(seen);
            if has_failed {
                end();
            }
        });
        let body = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.body());
        if let (Ok(observer), Some(body)) =
            (MutationObserver::new(heard.as_ref().unchecked_ref()), body)
        {
            let children = MutationObserverInit::new();
            children.set_child_list(true);
            let _ = observer.observe_with_options(&body, &children);
            WATCHED.set(Some(Watched {
                observer,
                _heard: heard,
                start: Rc::clone(&start),
            }));
        }
        let _ = BrowserSpawner.spawn(Box::pin(async move {
            BrowserClock.sleep(LONGEST).await;
            let seen = tidy();
            let has_failed = start.borrow_mut().waited(seen);
            if has_failed {
                ends();
            }
        }));
    }

    /// The toolkit's graphics are there: the watch ends.
    pub fn began() {
        tidy();
        if let Some(watched) = WATCHED.take() {
            watched.start.borrow_mut().began();
            watched.observer.disconnect();
        }
    }

    /// Gives the toolkit's canvas its ID and takes the toolkit's words away. What the page holds
    /// of either has no ID, while everything of the page's own has one (`index.html`).
    fn tidy() -> Seen {
        let mut seen = Seen {
            canvas: false,
            refused: false,
        };
        let body = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.body());
        let mut next = body.and_then(|body| body.first_element_child());
        while let Some(element) = next {
            next = element.next_element_sibling();
            if element.is_instance_of::<HtmlCanvasElement>() {
                name(&element);
                seen.canvas = true;
            } else if element.id().is_empty() && element.tag_name().eq_ignore_ascii_case("p") {
                element.remove();
                seen.refused = true;
            }
        }
        seen
    }

    fn name(canvas: &Element) {
        if canvas.id().is_empty() {
            canvas.set_id(CANVAS_ID);
        }
    }

    /// Listens for the loss of the graphics until dropped.
    pub struct Loss {
        _listener: Option<Listener>,
    }

    impl Loss {
        /// Calls `lost` when the browser takes the graphics of the page's canvas away, unless the
        /// canvas is gone from the page by then, as when the app has stopped. The browser says so
        /// of WebGL 2; of WebGPU only whoever holds the device is told.
        #[must_use]
        pub fn watch(lost: impl Fn() + 'static) -> Self {
            Self {
                _listener: page::canvas().ok().and_then(|canvas| {
                    Listener::add(canvas.as_ref(), "webglcontextlost", move |_| {
                        if page::canvas().is_ok() {
                            lost();
                        }
                    })
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Seen, Start};
    use firecraft_testkit::covers;

    const NOTHING: Seen = Seen {
        canvas: false,
        refused: false,
    };
    const CANVAS: Seen = Seen {
        canvas: true,
        refused: false,
    };
    const REFUSED: Seen = Seen {
        canvas: false,
        refused: true,
    };

    #[test]
    fn a_start_that_fails_is_told_once() {
        covers!("ARC-048", "PRD-002");
        // The toolkit takes its canvas away and says why, in one go or not, or says nothing.
        for steps in [
            &[CANVAS, REFUSED, NOTHING, REFUSED][..],
            &[CANVAS, NOTHING, REFUSED],
            &[CANVAS, NOTHING],
            &[REFUSED, REFUSED],
        ] {
            let mut start = Start::default();
            let told = steps.iter().filter(|seen| start.sees(**seen)).count();
            assert_eq!(told, 1, "{steps:?}");
            assert!(!start.waited(NOTHING), "{steps:?}");
        }
    }

    #[test]
    fn a_slow_start_is_not_a_failed_one() {
        covers!("ARC-048", "PRD-002");
        let mut start = Start::default();
        assert!(!start.sees(NOTHING));
        assert!(!start.sees(CANVAS));
        // It is still at it when the time is over, and fails or begins later.
        assert!(!start.waited(CANVAS));
        assert!(!start.sees(CANVAS));
        assert!(start.sees(REFUSED));

        let mut start = Start::default();
        assert!(!start.waited(CANVAS));
        start.began();
        assert!(!start.sees(NOTHING), "the app itself takes its canvas away");
    }

    #[test]
    fn a_toolkit_that_never_made_a_canvas_did_not_start() {
        covers!("ARC-048", "PRD-002");
        let mut start = Start::default();
        assert!(!start.sees(NOTHING));
        assert!(start.waited(NOTHING));
        assert!(!start.waited(NOTHING));
    }
}
