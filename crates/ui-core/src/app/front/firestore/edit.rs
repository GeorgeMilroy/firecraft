//! One document that is being edited: the version it was opened in, what is typed, and what
//! became of saving it (FS-086 to FS-088, UX-365). It belongs to the document and not to a view:
//! the details of a table and the tab of the document show the same one.

use std::cell::RefCell;
use std::rc::Rc;

use firecraft_engine::commands::firestore::GetOutput;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition};

use super::drafts::{Drafts, Shared, Verdict};
use super::running::Running;
use super::sending::Loaded;
use super::spot::Spot;
use super::versions::{Pick, Side, Version, merged, sides};
use super::writing::Target;
use crate::app::view::ErrorReport;
use crate::app::workspace::model::TabId;
use crate::wire;

/// Where an edit is.
pub(super) enum State {
    /// It can be typed in.
    Open,
    /// A save is under way: the only one of the document.
    Saving,
    /// It is not known what became of a save. Nothing is sent again before the document was read.
    Unknown,
    /// The document is read to find that out.
    Checking(Running<GetOutput>),
    /// The document is another one now: the user chooses.
    Changed(Meanwhile),
}

/// What a document became while it was edited, and the choices of the user (FS-088).
pub struct Meanwhile {
    /// The version there is now; none when the document was deleted.
    pub now: Option<Version>,
    pub sides: Vec<Side>,
}

impl Meanwhile {
    /// Whether every field that both sides changed was chosen for.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.sides
            .iter()
            .all(|side| !side.both || side.pick.is_some())
    }

    /// How many fields both sides changed.
    #[must_use]
    pub fn both(&self) -> usize {
        self.sides.iter().filter(|side| side.both).count()
    }
}

/// See the module documentation.
pub struct Edit {
    pub number: u64,
    /// Where the connection led when it was opened.
    pub(super) target: Target,
    spot: Spot,
    path: DocumentPath,
    /// The tab it was begun in, which asks before it goes.
    pub tab: TabId,
    /// What that tab showed.
    pub(super) home: Spot,
    pub(super) opened: Version,
    drafts: Shared,
    pub(super) state: State,
    /// Why the last save was refused.
    pub(super) problem: Option<ErrorReport>,
}

/// Where it is, never what it holds (SEC-091).
impl std::fmt::Debug for Edit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("edit"))
            .field(wire!("number"), &self.number)
            .field(wire!("saving"), &self.is_saving())
            .field(wire!("drafts"), &self.drafts)
            .finish_non_exhaustive()
    }
}

impl Edit {
    pub(super) fn new(
        number: u64,
        target: Target,
        (spot, path): (Spot, DocumentPath),
        (tab, home): (TabId, Spot),
        opened: Version,
        this: DatabaseName,
        edition: Edition,
    ) -> Self {
        let drafts = Drafts::of(opened.fields.clone(), path.clone(), this, edition);
        Self {
            number,
            target,
            spot,
            path,
            tab,
            home,
            opened,
            drafts: Rc::new(RefCell::new(drafts)),
            state: State::Open,
            problem: None,
        }
    }

    #[must_use]
    pub const fn spot(&self) -> &Spot {
        &self.spot
    }

    #[must_use]
    pub const fn path(&self) -> &DocumentPath {
        &self.path
    }

    #[must_use]
    pub const fn drafts(&self) -> &Shared {
        &self.drafts
    }

    /// The version that was read, which a save is sent with.
    #[must_use]
    pub const fn opened(&self) -> &Version {
        &self.opened
    }

    #[must_use]
    pub fn verdict(&self) -> Rc<Verdict> {
        self.drafts.borrow().verdict().clone()
    }

    #[must_use]
    pub fn this(&self) -> DatabaseName {
        self.drafts.borrow().this().clone()
    }

    #[must_use]
    pub const fn problem(&self) -> Option<&ErrorReport> {
        self.problem.as_ref()
    }

    /// Whether something would be lost with it.
    #[must_use]
    pub fn is_unsaved(&self) -> bool {
        !matches!(self.state, State::Open) || self.verdict().changed
    }

    /// Whether what is typed can be sent as it is.
    #[must_use]
    pub fn can_be_saved(&self) -> bool {
        let verdict = self.verdict();
        self.is_open() && verdict.fault.is_none() && verdict.edited.is_some()
    }

    /// Whether it can be typed in.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        matches!(self.state, State::Open)
    }

    #[must_use]
    pub const fn is_saving(&self) -> bool {
        matches!(self.state, State::Saving)
    }

    /// Whether it is not known what became of a save, and whether that is being looked at.
    #[must_use]
    pub const fn is_unknown(&self) -> Option<bool> {
        match self.state {
            State::Unknown => Some(false),
            State::Checking(_) => Some(true),
            _ => None,
        }
    }

    /// What the document became meanwhile, when a save was refused for it.
    #[must_use]
    pub const fn meanwhile(&self) -> Option<&Meanwhile> {
        match &self.state {
            State::Changed(meanwhile) => Some(meanwhile),
            _ => None,
        }
    }

    pub(super) fn pick(&mut self, at: usize, pick: Pick) {
        if let State::Changed(meanwhile) = &mut self.state
            && let Some(side) = meanwhile.sides.get_mut(at).filter(|side| side.both)
        {
            side.pick = Some(pick);
        }
    }

    /// The document is `now` in place of the version that was opened.
    pub(super) fn changed_to(&mut self, now: Option<Version>) {
        let verdict = self.verdict();
        let mine = verdict.fields.as_ref().unwrap_or(&self.opened.fields);
        let sides = now
            .as_ref()
            .map(|now| sides(&self.opened.fields, mine, &now.fields))
            .unwrap_or_default();
        self.problem = None;
        self.state = State::Changed(Meanwhile { now, sides });
    }

    /// Goes on from the version there is now with the user's changes, field by field. Nothing is
    /// sent. Whether every choice was made.
    pub(super) fn merge(&mut self) -> bool {
        let State::Changed(meanwhile) = &self.state else {
            return false;
        };
        let Some(now) = meanwhile.now.clone() else {
            return false;
        };
        let Some(fields) = merged(&now.fields, &meanwhile.sides) else {
            return false;
        };
        self.drafts.borrow_mut().rebase(now.fields.clone(), &fields);
        self.opened = now;
        self.state = State::Open;
        true
    }

    pub(super) const fn loaded<'a>(
        &'a self,
        version: &'a Version,
        this: &'a DatabaseName,
    ) -> Loaded<'a> {
        Loaded {
            spot: &self.spot,
            path: &self.path,
            this,
            version,
        }
    }
}
