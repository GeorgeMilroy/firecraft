//! Turning off that what a change replaces is kept (JOB-136): what follows from it, and whether the
//! undo snapshots kept already are deleted at once or stay until their entries expire.
//!
//! The question itself is the one of every change that weakens a protection
//! ([`EngineStore::asked`]). This adds the choice to it, which nothing makes for the user, and
//! deletes the snapshots only after the setting was saved.

use firecraft_engine::Invoker;
use firecraft_engine::commands::data::{Clear, ClearOutput, ClearParams, DataFamily};
use firecraft_i18n::tr;

use super::data::{Asking, Data};
use crate::app::data::{Statement, family_clears};
use crate::app::kept::EngineStore;
use crate::app::settings::Setting;
use crate::app::view::Load;

const SNAPSHOTS: DataFamily = DataFamily::UndoSnapshots;

/// What becomes of the snapshots kept already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Already {
    /// Each stays until its entry in the activity log expires.
    Stays,
    /// All of them are deleted at once.
    Goes,
}

impl Already {
    /// In the order the question shows them.
    pub const ALL: [Self; 2] = [Self::Stays, Self::Goes];

    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Stays => tr!("Keep them until their entries expire"),
            Self::Goes => tr!("Delete them at once"),
        }
    }

    /// What follows from choosing it.
    #[must_use]
    pub fn says(self, data: &Data) -> String {
        if data.not_read(SNAPSHOTS).is_some() {
            // Whichever is chosen, they stay (LOC-023).
            return tr!(
                "What is kept stays as it is: this version does not read both the undo snapshots \
                 and the activity log as they are stored, so it can neither delete the snapshots \
                 nor undo a change with them. A newer version may; {erase} removes both, together \
                 with everything else that FireCraft saved.",
                erase = tr!("Erase all data")
            );
        }
        match self {
            Self::Stays => tr!(
                "The changes made so far can still be undone, until their entries in the activity \
                 log expire or you clear the undo snapshots."
            ),
            Self::Goes => tr!(
                "{removed} This cannot be undone.",
                removed = family_clears(SNAPSHOTS)
            ),
        }
    }
}

/// See the module documentation.
#[derive(Default)]
pub struct Capturing {
    /// What deleting them would remove, as the engine says it, while the question is open.
    deletes: Option<Asking<ClearOutput>>,
    chosen: Option<Already>,
    /// They are deleted, as this says, once the setting is saved.
    agreed: Option<Statement>,
}

impl Capturing {
    /// Takes in where the setting stands, and what the engine answered.
    pub(super) fn follow(&mut self, engine: &Invoker, settings: &EngineStore, data: &mut Data) {
        if !settings.asks_to_keep_none() {
            self.forget();
        } else if let Some(deletes) = &mut self.deletes {
            deletes.follow();
        } else {
            data.read_again();
            let asked = engine.call::<Clear>(ClearParams { family: SNAPSHOTS });
            self.deletes = Some(Asking::new(asked));
        }
        if settings.is_changing(Setting::Capture) {
            return;
        }
        // Refused, or turned on again meanwhile: they are still needed.
        if let Some(statement) = self.agreed.take().filter(|_| settings.keeps_no_versions()) {
            data.send_clear(engine, SNAPSHOTS, &statement);
        }
    }

    /// The question was answered or left: the next one chooses anew.
    pub(super) fn forget(&mut self) {
        self.deletes = None;
        self.chosen = None;
    }

    /// Whether the question has the choice: not when nothing is kept.
    #[must_use]
    pub fn chooses(data: &Data) -> bool {
        !matches!(data.records(SNAPSHOTS), Load::Ready(Some(0)))
    }

    #[must_use]
    pub const fn chosen(&self) -> Option<Already> {
        self.chosen
    }

    pub const fn choose(&mut self, already: Already) {
        self.chosen = Some(already);
    }

    /// What deleting them would remove, or that it is not known yet or cannot be.
    #[must_use]
    pub fn deletes(&self) -> Option<&Load<Statement>> {
        self.deletes.as_ref().map(|asking| &asking.statement)
    }

    /// Why it cannot be confirmed yet.
    #[must_use]
    pub fn blocked(&self, data: &Data) -> Option<String> {
        if matches!(data.records(SNAPSHOTS), Load::Loading) {
            return Some(tr!("Wait until it says what is kept."));
        }
        if !Self::chooses(data) {
            return None;
        }
        match self.chosen {
            None => Some(tr!("Choose what becomes of what is kept already.")),
            Some(Already::Stays) => None,
            Some(Already::Goes) if data.not_read(SNAPSHOTS).is_some() => Some(tr!(
                "This version cannot delete them; what is said above gives the reason."
            )),
            Some(Already::Goes) => match self.deletes() {
                Some(Load::Ready(_)) => None,
                Some(Load::Failed(_)) => Some(tr!("It could not be read what this would remove.")),
                Some(Load::Loading) | None => Some(tr!("Wait until it says what is removed.")),
            },
        }
    }

    /// The user confirmed: remembers what to delete once the setting is saved. Returns whether
    /// the setting is to be sent.
    pub(super) fn agree(&mut self, data: &Data) -> bool {
        if self.blocked(data).is_some() {
            return false;
        }
        self.agreed = match (self.chosen, self.deletes()) {
            (Some(Already::Goes), Some(Load::Ready(statement))) if Self::chooses(data) => {
                Some(statement.clone())
            }
            _ => None,
        };
        self.forget();
        true
    }

    /// Whether confirming deletes them.
    #[must_use]
    pub fn removes(&self, data: &Data) -> bool {
        self.chosen == Some(Already::Goes) && Self::chooses(data)
    }
}

/// What turning it off means from then on. Without a log that can be written nothing is changed
/// either way (SEC-055).
#[must_use]
pub fn follows(data: &Data) -> String {
    if data.is_not_used(DataFamily::Activity) {
        return tr!(
            "From then on FireCraft keeps nothing of what a change replaces, on any connection, so \
             no new change can be undone. No document can be changed for now, whether this is on or \
             off: every change is written to the activity log before it is sent, and this version \
             does not use the log as it is stored."
        );
    }
    tr!(
        "From then on FireCraft keeps nothing of what a change replaces, on any connection, so no \
         new change can be undone. Every change is still written to the activity log, which says \
         that nothing was kept of it."
    )
}

/// What is kept now of the changes made so far, in words; nothing where that is not known.
#[must_use]
pub fn kept_now(data: &Data) -> Option<String> {
    match data.records(SNAPSHOTS) {
        Load::Ready(Some(0)) => Some(tr!("Nothing is kept of the changes made so far.")),
        Load::Ready(Some(count)) => Some(tr!(
            one: "Of the changes made so far, {count} undo snapshot is kept on this device.",
            other: "Of the changes made so far, {count} undo snapshots are kept on this device.",
            count = count,
        )),
        _ => None,
    }
}

/// What importing the setting turned off leaves as it is: an import has no such choice.
#[must_use]
pub fn import_leaves(data: &Data) -> String {
    if data.not_read(SNAPSHOTS).is_some() {
        // Settings, Data clears them no more than this does (LOC-023).
        return tr!(
            "The undo snapshots kept already stay as they are: this version does not read both \
             them and the activity log as they are stored, so it cannot clear them. A newer \
             version may."
        );
    }
    tr!(
        "The undo snapshots kept already stay until their entries in the activity log expire. \
         Settings, Data clears them."
    )
}
