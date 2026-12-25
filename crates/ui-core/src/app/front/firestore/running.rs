//! A command whose result belongs to the place that asked for it: dropping it cancels it, so
//! that a late answer has nowhere to land.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use firecraft_engine::{
    CANCELLED, CONFIRMATION_REQUIRED, Command, Event, Given, Invocation, Invoker, LeadsTo,
    RunRecord,
};
use firecraft_model::{Category, Error, FactValue};

use super::spot::Spot;
use super::tab_name;
use super::waiting::{Ticket, Waits};
use crate::app::following::ended_after;
use crate::app::workspace::model::TabId;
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
    sizes: PageSizes,
    waits: Waits,
    /// The tab whose requests these are; none for the navigator.
    tab: Option<TabId>,
    /// What is listed is below this place.
    below: Option<Spot>,
}

/// The page sizes of the tabs that have one of their own (FS-009).
pub(super) type PageSizes = Rc<HashMap<TabId, u32>>;

impl Reader {
    pub(super) fn new(
        engine: &Invoker,
        endings: &Endings,
        sizes: &PageSizes,
        waits: &Waits,
    ) -> Self {
        Self {
            engine: engine.clone(),
            endings: endings.clone(),
            sizes: Rc::clone(sizes),
            waits: waits.clone(),
            tab: None,
            below: None,
        }
    }

    /// The same for the requests of `tab` (PRD-050).
    pub(super) fn in_tab(&self, tab: TabId) -> Self {
        Self {
            engine: self.engine.in_tab(tab_name(tab)),
            tab: Some(tab),
            ..self.clone()
        }
    }

    /// The same for the requests that list what is below `spot`.
    pub(super) fn below(&self, spot: &Spot) -> Self {
        Self {
            below: Some(spot.clone()),
            ..self.clone()
        }
    }

    /// The page size of the tab, when it has one of its own.
    pub(super) fn page_size(&self) -> Option<u32> {
        self.sizes.get(&self.tab?).copied()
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

    /// Reads where `place` says, or not at all: what is there is held against what was sent there.
    pub(super) fn call_there<C: Command>(
        &self,
        params: C::Params,
        confirmed: Option<LargeRead>,
        place: &LeadsTo,
    ) -> Running<C::Output> {
        let given: Vec<String> = confirmed.iter().map(|read| read.text()).collect();
        let given = Given::from(given).prepared_for(place.clone());
        self.follows(self.engine.call_confirming::<C>(params, given))
    }

    /// Changes something, with the user's confirmation of exactly what they were shown. It was
    /// prepared from what was read where `place` says, and the engine sends it nowhere else: there is
    /// no other way here to a command that writes, and one that is called without a place is refused.
    pub(super) fn change<C: Command>(
        &self,
        params: C::Params,
        given: Given,
        place: &LeadsTo,
    ) -> Running<C::Output> {
        let given = given.prepared_for(place.clone());
        self.follows(self.engine.call_confirming::<C>(params, given))
    }

    fn follows<T>(&self, invocation: Invocation<T>) -> Running<T> {
        Running {
            invocation: Some(invocation),
            endings: self.endings.clone(),
            waits: self.waits.ticket(self.tab, self.below.clone()),
        }
    }
}

pub(super) struct Running<T: 'static> {
    /// None once it has ended.
    invocation: Option<Invocation<T>>,
    endings: Endings,
    /// Where it says that it waits before a retry; it says so no more once this is dropped.
    waits: Ticket,
}

impl<T: 'static> Drop for Running<T> {
    fn drop(&mut self) {
        if let Some(mut invocation) = self.invocation.take() {
            invocation.cancel();
            let ending = Box::new(move || ended_after(&mut invocation, |_| {}).is_some());
            self.endings.0.borrow_mut().push(ending);
        }
    }
}

impl<T: 'static> Running<T> {
    /// Where it says which entry of the history it becomes, until it has ended.
    pub(super) fn history(&self) -> Option<RunRecord> {
        self.invocation.as_ref().map(Invocation::history)
    }

    pub(super) fn ended(&mut self) -> Option<Result<T, Error>> {
        let waits = &self.waits;
        let result = ended_after(self.invocation.as_mut()?, |progress| waits.say(&progress))?;
        self.waits.over();
        self.invocation = None;
        Some(result)
    }

    /// The next event, for a command that gives its result in parts.
    pub(super) fn step(&mut self) -> Option<Step<T>> {
        loop {
            let result = match self.invocation.as_mut()?.try_next()? {
                Event::Started => continue,
                Event::Progress(progress) => {
                    self.waits.say(&progress);
                    continue;
                }
                Event::PartialResult(part) => {
                    self.waits.over();
                    return Some(Step::Part(part.to_string()));
                }
                Event::Finished(value) => Ok(value),
                Event::Failed(error) => Err(error),
                Event::Cancelled => Err(Error::new(Category::Cancelled, CANCELLED)),
            };
            self.waits.over();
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
