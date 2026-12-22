//! A command whose result belongs to the place that asked for it: dropping it cancels it, so
//! that a late answer has nowhere to land.

use firecraft_engine::{CANCELLED, CONFIRMATION_REQUIRED, Event, Invocation};
use firecraft_model::{Category, Error, FactValue};

use crate::app::following::ended;
use crate::tokens::data::AGREED_GROWTH;
use crate::wire;

pub(super) struct Running<T>(Invocation<T>);

impl<T> Drop for Running<T> {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl<T> Running<T> {
    pub(super) const fn new(invocation: Invocation<T>) -> Self {
        Self(invocation)
    }

    pub(super) fn ended(&mut self) -> Option<Result<T, Error>> {
        ended(&mut self.0)
    }

    /// The next event, for a command that gives its result in parts.
    pub(super) fn step(&mut self) -> Option<Step<T>> {
        loop {
            return Some(match self.0.try_next()? {
                Event::Started | Event::Progress(_) => continue,
                Event::PartialResult(part) => Step::Part(part.to_string()),
                Event::Finished(value) => Step::Ended(Ok(value)),
                Event::Failed(error) => Step::Ended(Err(error)),
                Event::Cancelled => Step::Ended(Err(Error::new(Category::Cancelled, CANCELLED))),
            });
        }
    }
}

pub(super) enum Step<T> {
    /// A part of the result, as JSON.
    Part(String),
    Ended(Result<T, Error>),
}

/// The question before a read above the limit (PRD-015).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LargeRead {
    /// How many items are read in all once the next page is.
    pub items: u64,
    /// How many may be read before FireCraft asks again.
    pub up_to: u64,
}

impl LargeRead {
    /// What `error` asks after `loaded` items, when it asks this. `aim` is how many the user
    /// asked for in all, when that is known.
    pub(super) fn of(error: &Error, loaded: u64, aim: u64) -> Option<Self> {
        if error.code() != CONFIRMATION_REQUIRED {
            return None;
        }
        let Some(FactValue::Unsigned(items)) = error.fact(wire!("items")) else {
            return None;
        };
        // Twice what is there: asking again at every page would teach to agree unread.
        Some(Self {
            items,
            up_to: items.max(aim).max(loaded.saturating_mul(AGREED_GROWTH)),
        })
    }

    /// The text that confirms it.
    pub(super) fn text(self) -> String {
        self.up_to.to_string()
    }
}
