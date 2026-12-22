//! Copying to the clipboard.
//!
//! On the desktop the toolkit writes the system clipboard. A browser may refuse the write, and
//! only its answer says so: the web host gives a [`Writer`], which has the shape of the port the
//! present interface has for the same purpose.

use std::sync::Arc;

use firecraft_model::Error;
use firecraft_ports::{BoxFuture, MaybeSend, MaybeSync};
use gpui::{App, ClipboardItem, Global, Task};

/// The clipboard as the host reaches it.
pub trait Writer: MaybeSend + MaybeSync {
    /// Writes `text`; fails when the browser refuses.
    fn write_text(&self, text: String) -> BoxFuture<'static, Result<(), Error>>;
}

struct Host(Arc<dyn Writer>);

impl Global for Host {}

/// Writes through `writer` from now on, in place of the toolkit.
pub fn set_writer(writer: Arc<dyn Writer>, cx: &mut App) {
    cx.set_global(Host(writer));
}

/// Writes `text`. The task ends with whether it was written; dropping it does not stop the
/// write once it has begun.
pub fn write(text: String, cx: &mut App) -> Task<Result<(), Error>> {
    let Some(host) = cx.try_global::<Host>() else {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        return Task::ready(Ok(()));
    };
    let writing = host.0.write_text(text);
    cx.spawn(async move |_| writing.await)
}

/// The text on the clipboard, where the toolkit may read it: not in a browser, which hands it
/// over only when the user pastes.
#[must_use]
pub fn read(cx: &App) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}
