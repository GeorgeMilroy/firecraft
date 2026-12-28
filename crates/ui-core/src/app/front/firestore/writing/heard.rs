//! What the log says by now of the changes of this session. An outcome can be found by a look-up
//! that nothing here asked for, and a change can be undone by its entry from elsewhere. What offers
//! to undo a change names how it and those after it stand, so that is asked for when the log
//! changes, and once more before the earlier change of an open question is undone (FS-302).

use firecraft_engine::commands::activity::{
    EntryView, List, ListOutput, ListParams, LookUpOutput, OutcomeName,
};
use firecraft_i18n::tr;
use firecraft_model::Error;

use super::super::running::{Reader, Running};
use super::{Done, Passing, Sheet, Stands, Writing, why_lasts};
use crate::app::connections::Connections;
use crate::app::view::report;

/// The question to the log about one change.
struct Asked {
    /// The number of the change here.
    number: u64,
    entry: u64,
    running: Running<ListOutput>,
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Heard {
    asked: Vec<Asked>,
    /// The log changed since it was asked.
    stale: bool,
    /// The number of the question whose earlier change is to be undone, if the log says that it is
    /// still as it was named.
    pressed: Option<u64>,
    /// Why the log could not be read when it was asked last.
    unread: Option<Error>,
}

/// What the log alone says, in the form of what a look-up finds.
fn found(change: Option<EntryView>, made: Option<bool>) -> LookUpOutput {
    LookUpOutput {
        change,
        documents: Vec::new(),
        gone_at: None,
        made,
        settled: false,
        open: None,
        code: None,
    }
}

impl Writing {
    /// The log holds something else than it did.
    pub(in crate::app::front) fn log_changed(&mut self) {
        self.heard.stale = true;
    }

    /// Whether the log is asked before the earlier change of the question `number` is undone.
    #[must_use]
    pub fn asks_log(&self, number: u64) -> bool {
        self.heard.pressed == Some(number)
    }

    /// The question `number`, while it is open.
    fn passing_mut(&mut self, number: u64) -> Option<&mut Passing> {
        self.sheets.iter_mut().find_map(|sheet| match sheet {
            Sheet::Passing(passing) if passing.number == number => Some(&mut **passing),
            _ => None,
        })
    }

    /// Undoes what the question `number` names, once the log says that it is as it was named.
    pub(super) fn undo_as_named(&mut self, engine: &Reader, number: u64) {
        if !self.asks_log(number) {
            self.heard.pressed = Some(number);
            if let Some(passing) = self.passing_mut(number) {
                passing.problem = None;
            }
            self.ask_log(engine);
        }
    }

    /// Asks how those changes stand that something shown depends on: the ones without an answer
    /// that nothing here looks up, and the earlier one that an open question offers to undo.
    fn ask_log(&mut self, engine: &Reader) {
        self.heard.stale = false;
        self.heard.unread = None;
        let offered = self.sheets.iter().find_map(|sheet| match sheet {
            Sheet::Passing(passing) => passing.next.as_ref().map(|next| next.done.number),
            _ => None,
        });
        let named = |done: &&Done| {
            offered == Some(done.number)
                || done.is_unanswered() && self.looked_up(done) != Some(true)
        };
        let asked = self.at_hand().filter(named).filter_map(|done| {
            let entry = done.log?;
            // The newest of those that are older than the next one, without its earlier versions.
            let running = engine.call::<List>(ListParams {
                limit: Some(1),
                before: Some(entry.checked_add(1)?),
                ..ListParams::default()
            });
            Some(Asked {
                number: done.number,
                entry,
                running,
            })
        });
        self.heard.asked = asked.collect();
    }

    /// Takes in what the log said.
    pub(super) fn follow_log(&mut self, engine: &Reader) {
        for mut asked in std::mem::take(&mut self.heard.asked) {
            match asked.running.ended() {
                None => self.heard.asked.push(asked),
                Some(Ok(output)) => {
                    let mut entries = output.entries.into_iter();
                    self.hear(asked.number, entries.find(|it| it.entry == asked.entry));
                }
                // Nothing is undone on the strength of what was not read.
                Some(Err(error)) => self.heard.unread = Some(error),
            }
        }
        // What is on its way was asked for before the change: it ends first.
        if self.heard.stale && self.heard.asked.is_empty() {
            self.ask_log(engine);
        }
    }

    /// The log holds `entry` for the change `number`, or holds it no longer.
    fn hear(&mut self, number: u64, entry: Option<EntryView>) {
        let Some(done) = self.done_mut(number) else {
            return;
        };
        match (&done.stands, entry) {
            // It could be undone when it was offered.
            (Stands::Entry(_), entry) if !entry.as_ref().is_some_and(|it| it.undoable) => {
                self.lasts(number, why_lasts(Some(&found(entry, Some(true)))));
            }
            (Stands::Unanswered, Some(entry)) => {
                let made = match entry.outcome {
                    OutcomeName::Succeeded => true,
                    OutcomeName::Failed | OutcomeName::Cancelled => false,
                    OutcomeName::Unknown => return,
                };
                self.learn(number, Some(made), Some(&found(Some(entry), Some(made))));
            }
            _ => {}
        }
    }

    /// Undoes the earlier change that was asked for, when the log has answered and the question
    /// still says what it said. One that says something else has another number. When the log could
    /// not be read, nothing is undone, and the question says why: another process may have undone
    /// the change since.
    pub(super) fn undo_when_heard(&mut self, engine: &Reader, connections: &Connections) {
        if self.heard.stale || !self.heard.asked.is_empty() {
            return;
        }
        let Some(number) = self.heard.pressed.take() else {
            return;
        };
        if let Some(error) = self.heard.unread.take() {
            if let Some(passing) = self.passing_mut(number) {
                let what = tr!(
                    "Nothing was undone: the activity log could not be read, so it is not known \
                     whether the change is still as it is named here."
                );
                passing.problem = Some(report(&error, &what));
            }
            return;
        }
        let next = match self.sheets.last() {
            Some(Sheet::Passing(passing)) if passing.number == number && !passing.waits() => {
                passing.next.as_ref().map(|next| next.done.clone())
            }
            _ => None,
        };
        if let Some(next) = next {
            self.sheets.pop();
            self.undo(engine, connections, &next, Vec::new());
        }
    }
}
