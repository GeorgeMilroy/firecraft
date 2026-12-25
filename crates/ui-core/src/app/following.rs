//! Following a command of the engine over frames, without waiting (ARC-040).

use firecraft_engine::{CANCELLED, Event, Invocation, Progress};
use firecraft_model::{Category, Error};

/// The end of `invocation`, if it has ended, without waiting.
pub fn ended<T>(invocation: &mut Invocation<T>) -> Option<Result<T, Error>> {
    ended_after(invocation, |_| {})
}

/// The same, telling `told` how far it got.
pub fn ended_after<T>(
    invocation: &mut Invocation<T>,
    mut told: impl FnMut(Progress),
) -> Option<Result<T, Error>> {
    while let Some(event) = invocation.try_next() {
        match event {
            Event::Finished(value) => return Some(Ok(value)),
            Event::Failed(error) => return Some(Err(error)),
            Event::Cancelled => return Some(Err(Error::new(Category::Cancelled, CANCELLED))),
            Event::Progress(progress) => told(progress),
            Event::Started | Event::PartialResult(_) => {}
        }
    }
    None
}

/// Takes those of `running` that have ended, each with what was kept beside it.
pub fn all_ended<K: Clone, T>(running: &mut Vec<(K, Invocation<T>)>) -> Vec<(K, Result<T, Error>)> {
    let mut all = Vec::new();
    running.retain_mut(|(beside, invocation)| {
        let result = ended(invocation);
        let runs = result.is_none();
        all.extend(result.map(|result| (beside.clone(), result)));
        runs
    });
    all
}
