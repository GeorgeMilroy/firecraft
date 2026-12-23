//! A command whose result belongs to the place that asked for it: dropping it cancels it, so
//! that a late answer has nowhere to land.

use std::cell::RefCell;
use std::rc::Rc;

use firecraft_engine::{
    CANCELLED, CONFIRMATION_REQUIRED, Command, Event, Given, Invocation, Invoker,
};
use firecraft_model::{Category, Error, FactValue};

use crate::app::following::ended;
use crate::tokens::data::AGREED_GROWTH;
use crate::wire;

/// Says whether a cancelled command has ended.
type HasEnded = Box<dyn FnMut() -> bool>;

/// The commands that were cancelled and have not ended yet. What one of them read until then is
/// billed all the same (FS-140), and known once it has ended.
#[derive(Clone, Default)]
pub(super) struct Endings(Rc<RefCell<Vec<HasEnded>>>);

impl Endings {
    /// Whether any has ended since the last call.
    pub(super) fn ended(&self) -> bool {
        let mut any = false;
        self.0.borrow_mut().retain_mut(|has_ended| {
            let over = has_ended();
            any |= over;
            !over
        });
        any
    }
}

/// The engine, as Firestore asks it: every command it starts is followed to its end.
#[derive(Clone)]
pub(super) struct Reader {
    engine: Invoker,
    endings: Endings,
}

impl Reader {
    pub(super) fn new(engine: &Invoker, endings: &Endings) -> Self {
        Self {
            engine: engine.clone(),
            endings: endings.clone(),
        }
    }

    /// The same for the requests of `tab` (PRD-050).
    pub(super) fn in_tab(&self, tab: String) -> Self {
        Self {
            engine: self.engine.in_tab(tab),
            endings: self.endings.clone(),
        }
    }

    pub(super) fn call<C: Command>(&self, params: C::Params) -> Running<C::Output> {
        self.follows(self.engine.call::<C>(params))
    }

    /// Asks with what the user confirmed, if anything.
    pub(super) fn call_confirming<C: Command>(
        &self,
        params: C::Params,
        confirmed: Option<LargeRead>,
    ) -> Running<C::Output> {
        let given: Vec<String> = confirmed.iter().map(|read| read.text()).collect();
        self.follows(self.engine.call_confirming::<C>(params, given))
    }

    /// Asks with the user's confirmation of exactly what they were shown.
    pub(super) fn call_given<C: Command>(
        &self,
        params: C::Params,
        given: Given,
    ) -> Running<C::Output> {
        self.follows(self.engine.call_confirming::<C>(params, given))
    }

    fn follows<T>(&self, invocation: Invocation<T>) -> Running<T> {
        Running {
            invocation: Some(invocation),
            endings: self.endings.clone(),
        }
    }
}

pub(super) struct Running<T: 'static> {
    /// None once it has ended.
    invocation: Option<Invocation<T>>,
    endings: Endings,
}

impl<T: 'static> Drop for Running<T> {
    fn drop(&mut self) {
        if let Some(mut invocation) = self.invocation.take() {
            invocation.cancel();
            let ending = Box::new(move || ended(&mut invocation).is_some());
            self.endings.0.borrow_mut().push(ending);
        }
    }
}

impl<T: 'static> Running<T> {
    pub(super) fn ended(&mut self) -> Option<Result<T, Error>> {
        let result = ended(self.invocation.as_mut()?)?;
        self.invocation = None;
        Some(result)
    }

    /// The next event, for a command that gives its result in parts.
    pub(super) fn step(&mut self) -> Option<Step<T>> {
        loop {
            let result = match self.invocation.as_mut()?.try_next()? {
                Event::Started | Event::Progress(_) => continue,
                Event::PartialResult(part) => return Some(Step::Part(part.to_string())),
                Event::Finished(value) => Ok(value),
                Event::Failed(error) => Err(error),
                Event::Cancelled => Err(Error::new(Category::Cancelled, CANCELLED)),
            };
            self.invocation = None;
            return Some(Step::Ended(result));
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
    /// How many items are read already.
    pub loaded: u64,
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
            loaded,
            items,
            up_to: items.max(aim).max(loaded.saturating_mul(AGREED_GROWTH)),
        })
    }

    /// The text that confirms it.
    pub(super) fn text(self) -> String {
        self.up_to.to_string()
    }
}
