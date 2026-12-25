//! Bytes of a file that the user chooses, for the parts of a view that a value is entered in.
//! The host's picker is the system's own window; without one nothing is offered.

use std::sync::Arc;

use firecraft_model::Error;
use firecraft_ports::FilePicker;
use firecraft_ui_core::app::data::read_bytes;
use gpui::{App, Global, Task};

struct Host(Arc<dyn FilePicker>);

impl Global for Host {}

/// Chooses files with `picker` from now on.
pub fn set_picker(picker: Arc<dyn FilePicker>, cx: &mut App) {
    cx.set_global(Host(picker));
}

/// Whether files can be chosen here.
#[must_use]
pub fn can_be_chosen(cx: &App) -> bool {
    cx.has_global::<Host>()
}

/// What a file was found to hold.
pub enum Bytes {
    Fit(Vec<u8>),
    /// It is larger than what was asked for, and nothing of it is kept.
    Large,
}

/// Asks for a file of any kind and reads it, `most` bytes at the most (SEC-061). One that is said
/// to be larger is not read. None where files cannot be chosen, and in the task when the user
/// chose none.
#[must_use]
pub fn read(most: usize, cx: &App) -> Option<Task<Result<Option<Bytes>, Error>>> {
    let picker = cx.try_global::<Host>()?.0.clone();
    Some(cx.spawn(async move |_| {
        let mut chosen = picker.pick_open(Vec::new(), false).await?;
        let Some(source) = chosen.pop() else {
            return Ok(None);
        };
        let larger = |size: u64| usize::try_from(size).map_or(true, |size| size > most);
        if source.size().is_some_and(larger) {
            return Ok(Some(Bytes::Large));
        }
        // One byte more than it may hold, so that a larger one is known.
        let (_, bytes) = read_bytes(source, most.saturating_add(1)).await?;
        Ok(Some(if bytes.len() > most {
            Bytes::Large
        } else {
            Bytes::Fit(bytes)
        }))
    }))
}
