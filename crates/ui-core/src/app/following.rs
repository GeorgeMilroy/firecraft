//! Following a command of the engine over frames, without waiting (ARC-040).

use firecraft_engine::{CANCELLED, Event, Invocation};
use firecraft_model::{Category, Error};

/// The end of `invocation`, if it has ended, without waiting.
pub fn ended<T>(invocation: &mut Invocation<T>) -> Option<Result<T, Error>> {
    while let Some(event) = invocation.try_next() {
        match event {
            Event::Finished(value) => return Some(Ok(value)),
            Event::Failed(error) => return Some(Err(error)),
            Event::Cancelled => return Some(Err(Error::new(Category::Cancelled, CANCELLED))),
            Event::Started | Event::Progress(_) | Event::PartialResult(_) => {}
        }
    }
    None
}
