//! One document that is being edited: the version it was opened in, what is typed, and what
//! became of saving it (FS-086 to FS-088, UX-365). It belongs to the document and not to a view:
//! the details of a table and the tab of the document show the same one.

use std::cell::RefCell;
use std::rc::Rc;

use firecraft_engine::LeadsTo;
use firecraft_engine::commands::firestore_writes::ValuesFrom;
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Map, Timestamp};
use firecraft_model::typed_json::HashRule;

use super::check::Check;
use super::document_files::Loaded as FileLoaded;
use super::drafts::{Drafts, Shared, Verdict};
use super::sending::Loaded;
use super::spot::Spot;
use super::versions::{Pick, Side, Version, merged, sides};
use super::writing::Target;
use crate::app::view::{ErrorReport, said};
use crate::app::workspace::model::TabId;
use crate::data_views::editors::Edited;
use crate::wire;

/// Where an edit is.
pub(super) enum State {
    /// It can be typed in.
    Open,
    /// A save is under way: the only one of the document.
    Saving,
    /// It is not known what became of a save, whose entry in the log this is. Nothing is sent again
    /// before that was looked up.
    Unknown(u64),
    /// It is looked up.
    Checking(u64, Check),
    /// The document is another one now: the user chooses.
    Changed(Meanwhile),
}

/// What a document became while it was edited, and the choices of the user (FS-088).
pub struct Meanwhile {
    /// The version there is now; none when the document was deleted.
    pub now: Option<Version>,
    pub sides: Vec<Side>,
    /// Whether what is typed was saved before that; none when it is not known.
    pub saved: Option<bool>,
    /// Whether a save before the one of which that is not known was made.
    pub earlier: bool,
}

impl Meanwhile {
    /// What became of the document, and of what was typed.
    #[must_use]
    pub fn words(&self) -> String {
        match (self.saved, self.now.is_some()) {
            (None, true) if self.earlier => tr!(
                "An earlier save of the document was made. It is not known whether the last one \
                 was, and the document was changed since. What you typed is kept."
            ),
            (None, false) if self.earlier => tr!(
                "An earlier save of the document was made. It is not known whether the last one \
                 was, and the document is not there any more. What you typed is kept."
            ),
            (Some(false), true) => tr!(
                "The document was changed by someone else after it was read. Nothing was saved; \
                 what you typed is kept."
            ),
            (Some(false), false) => tr!(
                "The document was deleted by someone else after it was read. Nothing was saved; \
                 what you typed is kept."
            ),
            (Some(true), true) => tr!(
                "The document was saved, and changed by someone else since. What you typed is kept."
            ),
            (Some(true), false) => tr!(
                "The document was saved, and deleted by someone else since. What you typed is kept."
            ),
            (None, true) => tr!(
                "The document is not as it was when it was read, and it is not known whether what \
                 you typed was saved. What you typed is kept."
            ),
            (None, false) => tr!(
                "The document is not there any more, and it is not known whether what you typed \
                 was saved. What you typed is kept."
            ),
        }
    }

    /// The same where the user decides, and what there is to decide.
    #[must_use]
    pub fn question(&self) -> String {
        let next = if self.now.is_some() {
            tr!("Choose what the document is to be.")
        } else {
            tr!("You can create the document again with your version, or let it go.")
        };
        format!("{} {next}", self.words())
    }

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

/// What a file says of its document besides the fields. It is shown and not used (FS-221).
#[derive(Clone, PartialEq, Eq)]
pub struct FromFile {
    /// The name of the file.
    pub name: String,
    pub path: DocumentPath,
    pub created: Option<Timestamp>,
    pub updated: Option<Timestamp>,
}

/// A save that was sent and has not succeeded yet.
struct Attempt {
    /// The whole document as it is meant to be.
    sent: Map,
    /// The version it was sent on; none when the document was not there.
    on: Option<Timestamp>,
    /// What the user had to decide on before. Until the save has succeeded it is not decided:
    /// whatever else ends it brings this back.
    back: Option<Meanwhile>,
}

/// What a save sends: the changed fields, on the version they were compared with.
pub(super) struct Planned {
    pub on: Version,
    pub edited: Edited,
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
    /// Where its values come from: a paste stays one, whatever is typed beside it (UX-206).
    from: ValuesFrom,
    /// The file that was loaded into it last.
    loaded: Option<FromFile>,
    pub(super) state: State,
    attempt: Option<Attempt>,
    /// Why the last save was refused.
    pub(super) problem: Option<ErrorReport>,
    /// That its connection leads elsewhere now than when it was opened. Nothing is saved then.
    elsewhere: Option<ErrorReport>,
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
            from: ValuesFrom::Typed,
            loaded: None,
            state: State::Open,
            attempt: None,
            problem: None,
            elsewhere: None,
        }
    }

    /// The same document with `fields` in it, which were pasted and not typed.
    pub(super) fn pasted(mut self, fields: &Map) -> Self {
        self.drafts.borrow_mut().take(fields);
        self.from = ValuesFrom::Pasted;
        self
    }

    /// Puts the fields of a file, whose `text` they are, in place of what is typed. Whatever is
    /// typed beside them, they were not typed.
    pub(super) fn load(&mut self, loaded: FileLoaded, text: String) {
        self.drafts.borrow_mut().load(text);
        self.from = ValuesFrom::File;
        self.problem = None;
        self.loaded = Some(FromFile {
            name: loaded.name,
            path: loaded.document.path,
            created: loaded.document.create_time,
            updated: loaded.document.update_time,
        });
    }

    /// The file that was loaded into it last.
    #[must_use]
    pub const fn from_file(&self) -> Option<&FromFile> {
        self.loaded.as_ref()
    }

    /// Whether what it holds was pasted.
    pub(super) fn is_pasted(&self) -> bool {
        self.from == ValuesFrom::Pasted
    }

    /// Notes whether its connection, which leads to `now`, still leads to where it was opened.
    pub(super) fn compare(&mut self, now: &LeadsTo) {
        let was = self.target.to();
        self.elsewhere = (was != now).then(|| {
            said(if was.project() == now.project() {
                tr!(
                    "This was opened from another place than the connection leads to now: the real \
                     project or an emulator. Nothing is saved from here: copy what you need, then \
                     discard the changes."
                )
            } else {
                tr!(
                    "This was opened from another project than the connection leads to now. \
                     Nothing is saved from here: copy what you need, then discard the changes."
                )
            })
        });
    }

    /// Whether its connection leads elsewhere now than when it was opened: what is typed can be
    /// copied and discarded, and is saved nowhere.
    #[must_use]
    pub const fn is_elsewhere(&self) -> bool {
        self.elsewhere.is_some()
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

    /// What is typed now, judged.
    #[must_use]
    pub fn verdict(&self) -> Rc<Verdict> {
        self.drafts.borrow().verdict()
    }

    /// The last verdict, to be drawn and never to decide by; see [`Self::is_stale`].
    #[must_use]
    pub fn seen(&self) -> Rc<Verdict> {
        self.drafts.borrow().seen()
    }

    /// Whether a large text was typed since it was judged.
    #[must_use]
    pub fn is_stale(&self) -> bool {
        self.drafts.borrow().is_stale()
    }

    #[must_use]
    pub fn this(&self) -> DatabaseName {
        self.drafts.borrow().this().clone()
    }

    /// Why it is not saved: its connection leads elsewhere now, or what the last save met.
    #[must_use]
    pub fn problem(&self) -> Option<&ErrorReport> {
        self.elsewhere.as_ref().or(self.problem.as_ref())
    }

    /// Whether something would be lost with it. This is asked with every key: a large text that
    /// was not judged yet counts when it is another one, whatever it means.
    #[must_use]
    pub fn is_unsaved(&self) -> bool {
        !matches!(self.state, State::Open) || self.drafts.borrow().is_changed()
    }

    /// The same, asked when it is about to be lost: what is typed is judged first.
    #[must_use]
    pub fn would_be_lost(&self) -> bool {
        !matches!(self.state, State::Open) || self.verdict().changed
    }

    /// Whether what is typed can be sent as it is.
    #[must_use]
    pub fn can_be_saved(&self) -> bool {
        let verdict = self.verdict();
        self.is_open()
            && !self.is_elsewhere()
            && verdict.fault.is_none()
            && verdict.edited.is_some()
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
            State::Unknown(_) => Some(false),
            State::Checking(..) => Some(true),
            _ => None,
        }
    }

    /// Whether what is typed was saved; none when it is not known, or not yet.
    #[must_use]
    pub const fn was_saved(&self) -> Option<bool> {
        match &self.state {
            State::Open => Some(false),
            State::Saving | State::Unknown(_) | State::Checking(..) => None,
            State::Changed(meanwhile) => meanwhile.saved,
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

    /// A save of `sent` on the version `on` is on its way.
    pub(super) fn attempts(&mut self, sent: Map, on: Option<Timestamp>) {
        let back = match std::mem::replace(&mut self.state, State::Saving) {
            State::Changed(meanwhile) => Some(meanwhile),
            _ => None,
        };
        self.attempt = Some(Attempt { sent, on, back });
        self.problem = None;
    }

    /// The save did not happen, for `problem` if it is known: everything is as before it, and
    /// what was not decided then is not decided now.
    pub(super) fn not_saved(&mut self, problem: Option<ErrorReport>) {
        let back = self.attempt.take().and_then(|attempt| attempt.back);
        self.state = back.map_or(State::Open, State::Changed);
        self.problem = problem;
    }

    /// Whether `now` is the version that a save without an answer was sent on.
    pub(super) fn is_as_opened(&self, now: Option<&Version>) -> bool {
        let on = self.attempt.as_ref().map(|attempt| attempt.on);
        on == Some(now.map(|now| now.updated))
    }

    /// Whether `now`, which was read after a save without an answer of which the log tells nothing,
    /// is what was sent (JOB-260); none when it is neither that nor the version it was sent on.
    pub(super) fn arrived(&self, now: Option<&Version>) -> Option<bool> {
        let attempt = self.attempt.as_ref()?;
        if now.map(|now| now.updated) == attempt.on {
            return Some(false);
        }
        now.is_some_and(|now| HashRule::CURRENT.same_fields(&now.fields, &attempt.sent))
            .then_some(true)
    }

    /// Whether `now` holds all that a save without an answer was to write, whatever others wrote
    /// beside it.
    pub(super) fn holds(&self, now: Option<&Version>) -> bool {
        let (Some(attempt), Some(now)) = (&self.attempt, now) else {
            return false;
        };
        let written = sides(&self.opened.fields, &attempt.sent, &now.fields);
        let same =
            |side: &Side| HashRule::CURRENT.same_value(side.mine.as_ref(), side.theirs.as_ref());
        written.iter().all(same)
    }

    /// The document is `now` in place of the version that was opened, and what is typed was `saved`
    /// before that or not. A choice stays where both sides are what it was made on, and so does what
    /// became of an earlier save: a later one that was refused takes nothing back, and one of which
    /// nothing is known is said beside it.
    pub(super) fn changed_to(&mut self, now: Option<Version>, saved: Option<bool>) {
        let before = match (
            std::mem::replace(&mut self.state, State::Open),
            self.attempt.take(),
        ) {
            (State::Changed(meanwhile), _) => Some(meanwhile),
            (_, attempt) => attempt.and_then(|attempt| attempt.back),
        };
        let verdict = self.verdict();
        let mine = verdict.fields.as_ref().unwrap_or(&self.opened.fields);
        let mut sides = now
            .as_ref()
            .map(|now| sides(&self.opened.fields, mine, &now.fields))
            .unwrap_or_default();
        let known = before.as_ref().map(|it| (it.saved, it.earlier));
        let (saved, earlier) = match (saved, known) {
            (Some(false), Some(known)) => known,
            (None, Some((before, earlier))) => (None, earlier || before == Some(true)),
            _ => (saved, false),
        };
        let chosen = before.map(|before| before.sides).unwrap_or_default();
        for side in sides.iter_mut().filter(|side| side.both) {
            let same = chosen.iter().find(|it| {
                it.path == side.path && it.mine == side.mine && it.theirs == side.theirs
            });
            side.pick = same.and_then(|it| it.pick);
        }
        self.problem = None;
        self.state = State::Changed(Meanwhile {
            now,
            sides,
            saved,
            earlier,
        });
    }

    /// The entry in the log of the save that is not known yet; none when there is no such save.
    pub(super) const fn waits_for(&self) -> Option<u64> {
        match self.state {
            State::Unknown(entry) | State::Checking(entry, _) => Some(entry),
            _ => None,
        }
    }

    /// A save of which it was not known was found to be made: the last one, or an earlier one. A
    /// save that is under way or waited for is none of them, and what is found is kept for its end.
    pub(super) const fn save_was_made(&mut self, is_last: bool) {
        let meanwhile = match (&mut self.state, &mut self.attempt) {
            (State::Changed(meanwhile), _) => Some(meanwhile),
            (_, Some(attempt)) => attempt.back.as_mut(),
            _ => None,
        };
        if let Some(meanwhile) = meanwhile {
            if is_last {
                meanwhile.saved = Some(true);
            } else {
                meanwhile.earlier = true;
            }
        }
    }

    /// What a save sends of what is typed; none when it cannot be saved as it is.
    pub(super) fn planned(&self) -> Option<Planned> {
        let verdict = self.verdict();
        let edited = verdict.edited.clone().filter(|_| self.can_be_saved())?;
        Some(Planned {
            on: self.opened.clone(),
            edited,
        })
    }

    /// The user's changes on the version there is now, field by field as they chose. The edit
    /// stays as it is until that is saved. None while a choice is missing.
    ///
    /// # Errors
    ///
    /// Why the document cannot be saved like that.
    pub(super) fn merging(&self) -> Option<Result<Option<Planned>, String>> {
        let meanwhile = self.meanwhile()?;
        let now = meanwhile.now.as_ref()?;
        let fields = merged(&now.fields, &meanwhile.sides)?;
        let held = self.drafts.borrow();
        let verdict = Drafts::verdict_of(
            now.fields.clone(),
            &fields,
            self.path.clone(),
            held.this().clone(),
            held.edition(),
        );
        if let Some(fault) = &verdict.fault {
            return Some(Err(fault.said.clone()));
        }
        Some(Ok(verdict.edited.clone().map(|edited| Planned {
            on: now.clone(),
            edited,
        })))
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
            from: self.from,
        }
    }
}
