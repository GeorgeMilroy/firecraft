//! The requests that wait before they are sent again: Google was busy or the network failed
//! (ARC-052). What is said of a wait goes when the wait is over, though nothing arrives then.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use firecraft_engine::{Progress, Waiting};
use firecraft_i18n::tr;
use firecraft_model::Category;

use super::spot::Spot;
use crate::app::front::activity::{Timing, Wait};
use crate::app::workspace::model::TabId;

/// One wait: whose request it is, how it was when it was first said, and until when.
pub(super) struct Held {
    pub tab: Option<TabId>,
    /// The place below which the request lists.
    pub below: Option<Spot>,
    waiting: Waiting,
    /// How long it still was when it was last said.
    left: Duration,
    until: Wait,
}

impl Held {
    /// Whether `waiting` is this wait, said again: the engine says one twice a second, with the
    /// time that is left (ARC-036).
    fn is_still(&self, waiting: &Waiting) -> bool {
        let same = |it: &Waiting| (it.cause, it.attempt, it.attempts);
        same(&self.waiting) == same(waiting) && waiting.left <= self.left && self.until.runs()
    }
}

/// The waits of all requests of a [`Firestore`](super::Firestore), each by the number of its
/// request.
#[derive(Clone, Default)]
pub(super) struct Waits {
    held: Rc<RefCell<BTreeMap<u64, Held>>>,
    next: Rc<Cell<u64>>,
}

impl Waits {
    /// Where one request of `tab`, which lists what is `below` a place if it lists, says that it
    /// waits.
    pub(super) fn ticket(&self, tab: Option<TabId>, below: Option<Spot>) -> Ticket {
        let number = self.next.get();
        self.next.set(number.wrapping_add(1));
        Ticket {
            waits: self.clone(),
            number,
            tab,
            below,
        }
    }

    /// Lets go of the waits that are over, and has the interface told when the others are.
    pub(super) fn follow(&self, timing: Timing<'_>) {
        let mut held = self.held.borrow_mut();
        held.retain(|_, held| !held.until.is_over(timing));
    }

    /// The longest of the waits that are `wanted`, as it was when it began.
    pub(super) fn of(&self, wanted: impl Fn(&Held) -> bool) -> Option<Waiting> {
        let held = self.held.borrow();
        let of = held.values().filter(|held| wanted(held));
        of.map(|held| held.waiting).max_by_key(|it| it.left)
    }
}

/// See [`Waits::ticket`].
pub(super) struct Ticket {
    waits: Waits,
    number: u64,
    tab: Option<TabId>,
    below: Option<Spot>,
}

impl Ticket {
    pub(super) fn say(&self, progress: &Progress) {
        let Some(waiting) = progress.waiting else {
            return self.over();
        };
        let mut held = self.waits.held.borrow_mut();
        if let Some(held) = held
            .get_mut(&self.number)
            .filter(|it| it.is_still(&waiting))
        {
            held.left = waiting.left;
            return;
        }
        let new = Held {
            tab: self.tab,
            below: self.below.clone(),
            waiting,
            left: waiting.left,
            until: Wait::Begins(waiting.left),
        };
        held.insert(self.number, new);
    }

    pub(super) fn over(&self) {
        self.waits.held.borrow_mut().remove(&self.number);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.over();
    }
}

/// What is said while a request waits: why, how long, and which attempt follows. A wait stays as it
/// was when it began ([`Ticket::say`]), so that this names the whole of it and is the same until it
/// is over: nothing ticks, and a screen reader says it once for each attempt.
#[must_use]
pub fn said(waiting: &Waiting, emulator: bool) -> String {
    let why = match waiting.cause {
        Category::Quota if emulator => tr!("The emulator refused the request because of a limit."),
        Category::Quota => tr!("Google refused the request because of a limit or a quota."),
        _ if emulator => tr!("The emulator did not answer as it should."),
        _ => tr!("The network or Google's service failed."),
    };
    // Never less than the wait is.
    let begun = u64::from(waiting.left.subsec_nanos() > 0);
    let seconds = waiting.left.as_secs().saturating_add(begun);
    let next = tr!(
        one: "Attempt {next} of {all} follows within {count} second.",
        other: "Attempt {next} of {all} follows within {count} seconds.",
        count = seconds.max(1),
        next = waiting.attempt,
        all = waiting.attempts
    );
    tr!("{why} {next}", why = why, next = next)
}
