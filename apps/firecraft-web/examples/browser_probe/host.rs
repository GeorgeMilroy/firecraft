//! What a host of the interface needs of the page beside its canvas, for
//! `crates/testkit/tests/web/host.rs`: the confirm-before-leave request, dropped files, whether the
//! browser is online, the clipboard, the user's preferences, and the store taken over from
//! another tab. Where a browser gives a page no way to cause something, its property is replaced by
//! a stand-in for the time of the test; nothing reaches the machine's clipboard.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::task::{Context, Waker};

use firecraft_engine::StoreState;
use firecraft_platform_web::drops::web::{Dragged, Drops};
use firecraft_platform_web::indexeddb::DATABASE;
use firecraft_platform_web::online::web::{Connection, is_online};
use firecraft_platform_web::page::Preferences;
use firecraft_platform_web::unsaved::{Unsaved, web::BeforeUnload};
use firecraft_platform_web::{
    IndexedDbStore, TakeOver, WebClipboard, WebFilePicker, WebInstanceLock,
};
use firecraft_ports::{BoxFuture, FilePicker as _};
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use serde_json::json;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{
    DataTransfer, DragEvent, DragEventInit, Event, EventTarget, File, PageTransitionEvent,
    PageTransitionEventInit, Window,
};

use super::app::{
    describe, engine, engine_taking_over, pause, ready, report, run, set_theme, theme,
};

fn window() -> Result<Window, String> {
    web_sys::window().ok_or_else(|| String::from("no window"))
}

fn thrown(value: &JsValue) -> String {
    format!("{value:?}")
}

/// A property of an object of the page, replaced until this is dropped.
struct Replaced {
    object: Object,
    name: &'static str,
    /// The descriptor of the object's own property, `undefined` when it had none.
    before: JsValue,
}

impl Replaced {
    /// An own property of `object` hides the one of its prototype, which deleting it shows again.
    /// One that `object` had itself, as a window has its functions, is put back as it was.
    fn with(object: &Object, name: &'static str, value: &JsValue) -> Result<Self, String> {
        let before = Reflect::get_own_property_descriptor(object, &JsValue::from_str(name))
            .map_err(|error| thrown(&error))?;
        let property = Object::new();
        for (member, value) in [("value", value), ("configurable", &JsValue::TRUE)] {
            Reflect::set(&property, &JsValue::from_str(member), value)
                .map_err(|error| thrown(&error))?;
        }
        Reflect::define_property(object, &JsValue::from_str(name), &property)
            .map_err(|error| thrown(&error))?;
        Ok(Self {
            object: object.clone(),
            name,
            before,
        })
    }
}

impl Drop for Replaced {
    fn drop(&mut self) {
        let name = JsValue::from_str(self.name);
        let _ = match self.before.dyn_ref::<Object>() {
            Some(before) => Reflect::define_property(&self.object, &name, before),
            None => Reflect::delete_property(&self.object, &name),
        };
    }
}

/// The request is a property of the window that is there while an edit is unsaved and gone after,
/// and its handler asks the browser to confirm.
#[wasm_bindgen]
pub fn host_unsaved(_prefix: String) -> Promise {
    report(async move {
        let window = window()?;
        let document = window.document().ok_or("no document")?;
        let mut unsaved = Unsaved::new(BeforeUnload::new(String::from("unsaved")));
        unsaved.tell(false);
        if window.onbeforeunload().is_some() {
            return Err(String::from("a request stands with nothing unsaved"));
        }
        unsaved.tell(true);
        if window.onbeforeunload().is_none() {
            return Err(String::from("no request stands while an edit is unsaved"));
        }
        // An event of the page's own making: it runs the handler and leaves nothing.
        let leaving = |when: &str| -> Result<bool, String> {
            let event = document
                .create_event("BeforeUnloadEvent")
                .map_err(|error| format!("{when}: {}", thrown(&error)))?;
            event.init_event_with_bubbles_and_cancelable("beforeunload", false, true);
            window
                .dispatch_event(&event)
                .map_err(|error| format!("{when}: {}", thrown(&error)))?;
            Ok(event.default_prevented())
        };
        if !leaving("unsaved")? {
            return Err(String::from("the handler did not ask to confirm leaving"));
        }
        unsaved.tell(false);
        if window.onbeforeunload().is_some() || leaving("saved")? {
            return Err(String::from("the request stands after the edit was saved"));
        }
        unsaved.tell(true);
        drop(unsaved);
        if window.onbeforeunload().is_some() {
            return Err(String::from("the request outlived what made it"));
        }
        // Last, since no request is made on this page any more.
        let mut unsaved = Unsaved::new(BeforeUnload::new(String::from("unsaved")));
        unsaved.tell(true);
        firecraft_platform_web::page::crashed("the probe's stand-in of a crash");
        if window.onbeforeunload().is_some() {
            return Err(String::from("the request outlived a crash"));
        }
        unsaved.tell(false);
        unsaved.tell(true);
        if window.onbeforeunload().is_some() {
            return Err(String::from("a request was made after a crash"));
        }
        Ok(String::from(
            "onbeforeunload is set while an edit is unsaved, asks to confirm, and is cleared \
             after, and by a crash",
        ))
    })
}

/// What the page's name says while [`host_shown_again`] loads it again: whether the request stood
/// as the page was about to load.
const GONE: &str = "fc-request-gone";
const STOOD: &str = "fc-request-stood";

/// A page shown again out of the back/forward cache with an unsaved edit loads again without a
/// question. The page's name outlives the reload, and carries what the first document saw.
#[wasm_bindgen]
pub fn host_shown_again(_prefix: String) -> Promise {
    report(async move {
        let window = window()?;
        let name = window.name().map_err(|error| thrown(&error))?;
        if name == GONE || name == STOOD {
            window.set_name("").map_err(|error| thrown(&error))?;
            return if name == GONE {
                Ok(String::from(
                    "the request was taken back before the page loaded again",
                ))
            } else {
                Err(String::from("the request stood as the page loaded again"))
            };
        }
        // The page installs it too; a second call does nothing.
        firecraft_platform_web::leaving::web::reload_when_shown_again();
        let mut unsaved = Unsaved::new(BeforeUnload::new(String::from("unsaved")));
        unsaved.tell(true);
        if window.onbeforeunload().is_none() {
            return Err(String::from("no request stands while an edit is unsaved"));
        }
        let init = PageTransitionEventInit::new();
        init.set_persisted(true);
        let event = PageTransitionEvent::new_with_event_init_dict("pageshow", &init)
            .map_err(|error| thrown(&error))?;
        window
            .dispatch_event(&event)
            .map_err(|error| thrown(&error))?;
        let stood = window.onbeforeunload().is_some();
        window
            .set_name(if stood { STOOD } else { GONE })
            .map_err(|error| thrown(&error))?;
        pause(20_000).await;
        let _ = window.set_name("");
        Err(String::from("the page did not load again within 20 s"))
    })
}

/// A lock whose request is given up while it waits stays with nobody: neither one asked for nor
/// one taken from its holder.
#[wasm_bindgen]
pub fn host_lock_given_up(prefix: String) -> Promise {
    report(async move {
        let lock = WebInstanceLock::named(&format!("{prefix}-given-up"));
        let give_up = |mut asking: BoxFuture<'_, bool>| {
            let mut context = Context::from_waker(Waker::noop());
            asking.as_mut().poll(&mut context).is_pending()
        };
        let free = async |when: &str| {
            for _ in 0..50 {
                let guard = lock.acquire().await.map_err(|error| describe(&error))?;
                if guard.is_some() {
                    return Ok(guard);
                }
                pause(100).await;
            }
            Err(format!("{when}: the lock is still held after 5 s"))
        };
        if !give_up(Box::pin(async { lock.acquire().await.is_ok() })) {
            return Err(String::from("asking for the lock did not wait"));
        }
        let holder = free("asked for and given up").await?;
        if !give_up(Box::pin(async { lock.take_over().await.is_ok() })) {
            return Err(String::from("taking the lock over did not wait"));
        }
        pause(500).await;
        drop(holder);
        drop(free("taken over and given up").await?);
        Ok(String::from(
            "a request given up while it waited left the lock free, a takeover too",
        ))
    })
}

fn dragged(name: &str, transfer: &DataTransfer) -> Result<DragEvent, String> {
    let init = DragEventInit::new();
    init.set_bubbles(true);
    init.set_cancelable(true);
    init.set_client_x(30);
    init.set_client_y(40);
    init.set_data_transfer(Some(transfer));
    DragEvent::new_with_event_init_dict(name, &init).map_err(|error| thrown(&error))
}

/// Files dragged over the page and dropped are told to the host and kept from the browser; a
/// dropped file is opened once by its path, and read piece by piece. Dragged text is left alone.
#[wasm_bindgen]
pub fn host_drops(_prefix: String) -> Promise {
    report(async move {
        let window = window()?;
        let told: Rc<RefCell<Vec<Dragged>>> = Rc::default();
        let drops = Drops::watch({
            let told = Rc::clone(&told);
            move |dragged| told.borrow_mut().push(dragged)
        });
        let send = |name: &str, transfer: &DataTransfer| -> Result<bool, String> {
            let event = dragged(name, transfer)?;
            window
                .dispatch_event(&event)
                .map_err(|error| thrown(&error))?;
            Ok(event.default_prevented())
        };

        let text = DataTransfer::new().map_err(|error| thrown(&error))?;
        text.set_data("text/plain", "probe")
            .map_err(|error| thrown(&error))?;
        if send("dragover", &text)? || send("drop", &text)? || !told.borrow().is_empty() {
            return Err(String::from("dragged text was taken from the browser"));
        }

        let bytes = br#"{"type":"probe"}"#;
        let parts = Array::of1(&Uint8Array::from(bytes.as_slice()));
        let file = File::new_with_u8_array_sequence(&parts, "probe key.json")
            .map_err(|error| thrown(&error))?;
        let files = DataTransfer::new().map_err(|error| thrown(&error))?;
        files
            .items()
            .add_with_file(&file)
            .map_err(|error| thrown(&error))?;
        for name in ["dragover", "dragleave", "drop"] {
            if !send(name, &files)? {
                return Err(format!(
                    "{name} was left to the browser, which opens the file"
                ));
            }
        }
        let heard = told.take();
        let [
            Dragged::Over { x, y },
            Dragged::Left,
            Dragged::Dropped { paths, .. },
        ] = heard.as_slice()
        else {
            return Err(format!("the host was told {heard:?}"));
        };
        if (*x, *y) != (30.0, 40.0) {
            return Err(format!("the files are said to be at {x}, {y}"));
        }
        let [path] = paths.as_slice() else {
            return Err(format!("{} files of one", paths.len()));
        };
        if path.file_name().and_then(|name| name.to_str()) != Some("probe key.json") {
            return Err(format!("the file is named {path:?}"));
        }
        let mut source = WebFilePicker
            .open_dropped(path.clone())
            .await
            .map_err(|error| describe(&error))?;
        let mut read = Vec::new();
        while let Some(piece) = source.read(5).await.map_err(|error| describe(&error))? {
            if piece.is_empty() || piece.len() > 5 {
                return Err(format!("a piece of {} bytes for a limit of 5", piece.len()));
            }
            read.extend_from_slice(&piece);
        }
        if read != bytes {
            return Err(String::from("the bytes read differ from the file's"));
        }
        for (path, what) in [
            (path.clone(), "a file opened before"),
            (PathBuf::from("probe key.json"), "a path no drop gave"),
        ] {
            if WebFilePicker.open_dropped(path).await.is_ok() {
                return Err(format!("{what} was opened"));
            }
        }
        // A drop the host does not take, and one it had no time to open.
        let dropped = |what: &str| -> Result<PathBuf, String> {
            send("drop", &files)?;
            match told.take().pop() {
                Some(Dragged::Dropped { mut paths, .. }) => paths.pop(),
                _ => None,
            }
            .ok_or_else(|| format!("{what}: no path was told"))
        };
        let refused = dropped("a drop to refuse")?;
        drops.forget();
        if WebFilePicker.open_dropped(refused).await.is_ok() {
            return Err(String::from("a file of a drop let go of was opened"));
        }
        let left = dropped("a drop to leave")?;
        drop(drops);
        if WebFilePicker.open_dropped(left).await.is_ok() {
            return Err(String::from(
                "a file was opened after the host stopped listening",
            ));
        }
        if send("drop", &files)? || !told.borrow().is_empty() {
            return Err(String::from(
                "a drop was heard after the host stopped listening",
            ));
        }
        Ok(String::from(
            "over, left and dropped were told; the file was opened once and read in pieces of 5 \
             bytes; dragged text was left to the browser",
        ))
    })
}

/// `navigator.onLine` and its two events, with the answer replaced: each change is told once.
#[wasm_bindgen]
pub fn host_online(_prefix: String) -> Promise {
    report(async move {
        let window = window()?;
        let navigator: Object = window.navigator().unchecked_into();
        let real = is_online();
        let told: Rc<RefCell<Vec<bool>>> = Rc::default();
        let say = |online: bool| -> Result<(), String> {
            let _said = Replaced::with(&navigator, "onLine", &JsValue::from_bool(online))?;
            if is_online() != online {
                return Err(format!("the browser says {online}, and it was not read"));
            }
            let event = Event::new(if online { "online" } else { "offline" })
                .map_err(|error| thrown(&error))?;
            window
                .dispatch_event(&event)
                .map_err(|error| thrown(&error))?;
            Ok(())
        };
        let connection = Connection::watch(true, {
            let told = Rc::clone(&told);
            move |online| told.borrow_mut().push(online)
        });
        for online in [true, false, false, true] {
            say(online)?;
        }
        if told.take() != [false, true] {
            return Err(String::from("not every change was told, or one twice"));
        }
        drop(connection);
        say(false)?;
        if !told.take().is_empty() {
            return Err(String::from(
                "a change was told after the host stopped listening",
            ));
        }
        Ok(format!(
            "each change was told once; this browser itself says online: {real}"
        ))
    })
}

/// The clipboard's writer asks the browser at once, passes on whether it wrote, and reads nothing.
/// `navigator.clipboard` is a stand-in, so that the machine's clipboard is not touched.
#[wasm_bindgen]
pub fn host_clipboard(_prefix: String) -> Promise {
    report(async move {
        let navigator: Object = window()?.navigator().unchecked_into();
        let written: Rc<RefCell<Vec<String>>> = Rc::default();
        let write = Closure::<dyn FnMut(JsValue) -> Promise>::new({
            let written = Rc::clone(&written);
            move |text: JsValue| {
                let text = text.as_string().unwrap_or_default();
                let refuse = text == "refuse";
                written.borrow_mut().push(text);
                if refuse {
                    Promise::reject(&JsValue::from_str("NotAllowedError"))
                } else {
                    Promise::resolve(&JsValue::UNDEFINED)
                }
            }
        });
        let reads = Rc::new(RefCell::new(0_u32));
        let read = Closure::<dyn FnMut() -> Promise>::new({
            let reads = Rc::clone(&reads);
            move || {
                *reads.borrow_mut() = 1;
                Promise::resolve(&JsValue::from_str("never"))
            }
        });
        let clipboard = Object::new();
        for (name, function) in [("writeText", write.as_ref()), ("readText", read.as_ref())] {
            Reflect::set(&clipboard, &JsValue::from_str(name), function)
                .map_err(|error| thrown(&error))?;
        }
        let stand_in = Replaced::with(&navigator, "clipboard", &clipboard)?;
        let writing = WebClipboard.write_text("copied");
        if written.take() != ["copied"] {
            return Err(String::from(
                "the browser was not asked before the user's click was over",
            ));
        }
        writing.await.map_err(|error| describe(&error))?;
        let refused = match WebClipboard.write_text("refuse").await {
            Ok(()) => return Err(String::from("a refused write passed for one done")),
            Err(error) => describe(&error),
        };
        drop(stand_in);
        let nothing = Replaced::with(&navigator, "clipboard", &JsValue::UNDEFINED)?;
        if WebClipboard.write_text("copied").await.is_ok() {
            return Err(String::from("a page without a clipboard wrote to it"));
        }
        drop(nothing);
        if *reads.borrow() != 0 {
            return Err(String::from("the clipboard was read"));
        }
        Ok(format!(
            "asked at once, written, and refused with {refused}; nothing was read"
        ))
    })
}

/// The media queries of the preferences, replaced by targets the probe speaks for: a change is
/// told and then read.
#[wasm_bindgen]
pub fn host_preferences(_prefix: String) -> Promise {
    report(async move {
        let window = window()?;
        let target = || -> Result<EventTarget, String> {
            let query = EventTarget::new().map_err(|error| thrown(&error))?;
            Reflect::set(&query, &"matches".into(), &JsValue::FALSE)
                .map_err(|error| thrown(&error))?;
            Ok(query)
        };
        let (motion, pointer) = (target()?, target()?);
        let asked = Closure::<dyn FnMut(JsValue) -> JsValue>::new({
            let (motion, pointer) = (motion.clone(), pointer.clone());
            move |query: JsValue| {
                let query = query.as_string().unwrap_or_default();
                if query.contains("prefers-reduced-motion") {
                    motion.clone().into()
                } else if query.contains("coarse") {
                    pointer.clone().into()
                } else {
                    JsValue::NULL
                }
            }
        });
        let replaced = Replaced::with(
            window.unchecked_ref(),
            "matchMedia",
            asked.as_ref().unchecked_ref::<Function>(),
        )?;
        let preferences = Preferences::new();
        drop(replaced);
        if window.match_media("all").ok().flatten().is_none() {
            return Err(String::from("the window's own matchMedia was not put back"));
        }
        let read = || (preferences.reduced_motion(), preferences.coarse_pointer());
        if read() != (Some(false), false) {
            return Err(format!("read {:?} at first", read()));
        }
        let told = Rc::new(RefCell::new(0_u32));
        let watching = preferences.watch({
            let told = Rc::clone(&told);
            move || {
                let mut told = told.borrow_mut();
                *told = told.saturating_add(1);
            }
        });
        let change = |query: &EventTarget| -> Result<(), String> {
            Reflect::set(query, &"matches".into(), &JsValue::TRUE)
                .map_err(|error| thrown(&error))?;
            let event = Event::new("change").map_err(|error| thrown(&error))?;
            query
                .dispatch_event(&event)
                .map_err(|error| thrown(&error))?;
            Ok(())
        };
        change(&motion)?;
        if *told.borrow() != 1 || read() != (Some(true), false) {
            return Err(format!("read {:?} once motion is reduced", read()));
        }
        change(&pointer)?;
        if *told.borrow() != 2 || read() != (Some(true), true) {
            return Err(format!("read {:?} once the pointer is coarse", read()));
        }
        drop(watching);
        change(&motion)?;
        if *told.borrow() != 2 {
            return Err(String::from(
                "a change was told after the host stopped listening",
            ));
        }
        Ok(String::from(
            "reduced motion and a coarse pointer were told as they changed",
        ))
    })
}

/// Two engines on the page, as two tabs: the second finds the store held, takes it over once it is
/// asked to, and saves; the first can save nothing more. An opening that is not asked to take the
/// store over never does.
#[wasm_bindgen]
pub fn host_take_over(_prefix: String) -> Promise {
    report(async move {
        IndexedDbStore::delete_named(DATABASE)
            .await
            .map_err(|error| format!("a store left before: {}", describe(&error)))?;
        let first = engine()?;
        ready(&first, true, "the first tab").await?;
        let take_over = TakeOver::new();
        let second = engine_taking_over(&take_over)?;
        for turn in ["at first", "tried again"] {
            let state = second.open_store().await;
            if state != StoreState::HeldElsewhere {
                return Err(format!("the second tab's store is {state:?} {turn}"));
            }
        }
        set_theme(&first, "light")
            .await
            .map_err(|error| format!("the first tab lost the store: {}", describe(&error)))?;
        take_over
            .during(ready(&second, false, "the second tab, taking over"))
            .await?;
        if take_over.is_asked() {
            return Err(String::from("the asking outlived the opening"));
        }
        set_theme(&second, "dark")
            .await
            .map_err(|error| format!("the second tab cannot save: {}", describe(&error)))?;
        // The first tab knows without having tried: its guard says so.
        let mut known = first.store_state();
        for _ in 0..50 {
            if known == StoreState::HeldElsewhere {
                break;
            }
            pause(100).await;
            known = first.store_state();
        }
        if known != StoreState::HeldElsewhere {
            return Err(format!("the first tab's store is still {known:?}"));
        }
        let state = first.open_store().await;
        if state != StoreState::HeldElsewhere {
            return Err(format!("the first tab's store opened as {state:?}"));
        }
        if run(&first, "data.erase_all", &json!({}), Some("erase"))
            .await
            .is_ok()
        {
            return Err(String::from("the first tab erased the second tab's store"));
        }
        let refused = match set_theme(&first, "system").await {
            Ok(()) => return Err(String::from("the first tab still saves")),
            Err(error) => describe(&error),
        };
        if theme(&second).await? != json!("dark") {
            return Err(String::from("the first tab changed what the second saved"));
        }
        drop(second);
        drop(first);
        let _ = IndexedDbStore::delete_named(DATABASE).await;
        Ok(format!(
            "held elsewhere until asked to take over; then the second tab saved and the first \
             was refused with {refused}"
        ))
    })
}
