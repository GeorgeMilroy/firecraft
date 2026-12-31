//! Changing documents: what is edited, what is on its way, what is asked before it is sent and
//! what became of it (spec 007, sections 6 and 9).
//!
//! Each change is made whole when the user asks for it ([`super::sending`]), and what is asked is
//! asked about that change: an answer names the question it was given to, so a press on something
//! that was drawn before never answers another. Nothing is sent again by itself.

pub mod from_file;
mod heard;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use firecraft_engine::commands::activity::LookUpOutput;
use firecraft_engine::commands::firestore::{GetDocument, GetOutput, GetParams};
use firecraft_engine::commands::firestore_writes::{FieldChange, UpdateManyParams, ValuesFrom};
use firecraft_engine::commands::utilities::{Generate, GenerateOutput, GenerateParams, Kind as Id};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::undo;
use firecraft_engine::firestore::writes::{
    DOCUMENT_CHANGED, DOCUMENT_DELETED, DOCUMENT_EXISTS, NOT_APPLIED, OUTCOME_UNKNOWN,
};
use firecraft_engine::{CONFIRMATION_REQUIRED, Given, LeadsTo, StatedChange};
use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DEFAULT_DATABASE_ID, DatabaseName, DocumentPath, Edition, IdRule, Map, Timestamp, check_id,
};
use firecraft_model::typed_json::HashRule;
use firecraft_model::{Error, FactItem, FactValue};

use super::check::{self, Check, Checked, Told};
use super::drafts::{Drafts, Form, Shared};
use super::edit::{Edit, Meanwhile, Planned, State};
use super::is_emulator;
use super::logged::{Found, Logged};
use super::many::{Among, Doing, Many, Opened, Wish, left_out_words, too_many};
use super::pasting::{Pasted, elsewhere};
use super::rows;
use super::running::{Reader, Running, Step};
use super::sending::{self, Call, Flight, Made};
use super::spot::{Spot, SpotKind};
use super::versions::{Both, Decision, Pick, Said, Version, said_in};
use super::way::Way;
use super::words;
use crate::app::connections::{self, Connections, Lock};
use crate::app::settings::Setting;
use crate::app::view::{ErrorReport, report, said};
use crate::app::workspace::model::{TabId, Workspace};
use crate::data_views::diff::{Counts, RecordDiff, diff_fields};
use crate::status::{Environment, Status};
use crate::tokens::data::{COMPARED_DOCUMENTS, KEPT_CHANGES, READ_AGAIN_AT_A_TIME};
use crate::wire;

/// What the user asks of the documents. Spots print their kind only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteDeed {
    /// Edits the document at the spot, which the tab shows.
    Edit(TabId, Spot),
    /// Shows what a save would change, and asks.
    Review(u64),
    /// Leaves an edit whose changes are not wanted.
    Discard(u64),
    /// Shows both versions of a document that changed while it was edited.
    Resolve(u64),
    /// Reads the document to find out what became of a save.
    Check(u64),
    /// Creates a document in a collection, or at the path of a document that is not there.
    Create(TabId, Spot),
    /// Creates one at a place that the tab need not show.
    CreateNew(TabId, New),
    Duplicate(TabId, Spot),
    /// Asks before the documents are deleted, each in the version that the tab shows. The last is how
    /// many were chosen besides at which there is no document, and then comes the collection in whose
    /// table they were chosen, which the documents do not tell: a document of a collection group is
    /// of its own collection too. None is that of the tab.
    Delete(TabId, Vec<Spot>, Among, usize, Option<Spot>),
    /// Shows what changing a field does to each of several documents, and asks.
    ChangeMany(TabId, Wish),
    /// Shows what pasted values do to the documents they fall on, and asks.
    Paste(TabId, Pasted),
    Undo(Done),
    /// Undoes the newest change of this session, which may be an undo. When that cannot be
    /// undone, it says why, and undoes no earlier one in its place. It names the change that was
    /// offered: when that is not the newest any more, or stands otherwise, nothing is undone.
    UndoLast(Done),
    /// Reads the documents of a change without an answer, to find out what became of it.
    LookUp(u64),
    /// Answers the question with this number.
    Answer(u64, Answer),
}

/// Where something new is created, wherever the user named that place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum New {
    /// A document in this collection, or at this path of one that is not there.
    Document(Spot),
    /// A collection in this database or below this document, with its first document (FS-219).
    Collection(Spot),
}

impl New {
    pub(super) const fn spot(&self) -> &Spot {
        match self {
            Self::Document(spot) | Self::Collection(spot) => spot,
        }
    }
}

/// An answer to a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// What the main button says.
    Yes,
    No,
    /// Takes one side of the field at this place.
    Take(usize, Pick),
    /// Puts the document at this place back though it changed since, or leaves that open.
    Restore(usize, bool),
    /// The same for every document that is shown.
    RestoreShown,
    /// Shows more of the documents.
    More,
    /// Makes the document the user's version.
    Overwrite,
    /// Drops what was typed.
    Discard,
    /// Another ID for a new document.
    NewId,
    /// Reads the documents to find out what became of the change.
    Check,
    /// Changes the field in the documents as they were shown under this revision.
    Change(u64),
    /// Reads the documents whole of which only a part is known.
    ReadWhole,
    /// Goes on to an earlier change, since this one cannot be undone.
    Earlier,
}

/// What a change that was made did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    Saved,
    Created,
    Duplicated,
    Deleted,
    /// A field was changed in several documents.
    Changed(Doing),
    Undone,
    /// A change that had been undone was made again.
    MadeAgain,
}

/// How a change stands that was sent in this session.
#[derive(Clone, PartialEq, Eq)]
enum Stands {
    /// It was sent and has no answer yet.
    UnderWay,
    /// Its answer was lost: it may have been made.
    Unanswered,
    /// It cannot be undone, for this reason.
    Lasts(String),
    /// It can be undone, by this entry of the log.
    Entry(u64),
    /// It was not made, as far as was seen when it was looked up. It may have landed since, and is
    /// offered again once that is found.
    NotMade,
}

/// A change that was made in this session, or may have been. It is known from when it is sent, so
/// that no earlier one is ever taken for the last.
#[derive(Clone, PartialEq, Eq)]
pub struct Done {
    number: u64,
    pub connection: String,
    /// Where its connection led when it was made; none when that is not known here.
    to: Option<Box<LeadsTo>>,
    pub database: String,
    pub did: Did,
    /// The documents that it changed.
    pub paths: Vec<String>,
    stands: Stands,
    /// Its entry in the log, once it is known, whatever can be done with it.
    log: Option<u64>,
    /// The number of the change that it undoes.
    undoes: Option<u64>,
    by: For,
}

impl Done {
    /// What undoing it is: undoing an undo makes the change again.
    #[must_use]
    pub fn way(&self) -> Way {
        if self.did == Did::Undone {
            Way::Redo
        } else {
            Way::Undo
        }
    }

    /// Its entry in the log, when it can be undone.
    #[must_use]
    pub const fn entry(&self) -> Option<u64> {
        match self.stands {
            Stands::Entry(entry) => Some(entry),
            _ => None,
        }
    }

    /// Whether its answer was lost, so that it may have been made or not.
    #[must_use]
    pub fn is_unanswered(&self) -> bool {
        self.stands == Stands::Unanswered
    }

    #[must_use]
    pub fn is_under_way(&self) -> bool {
        self.stands == Stands::UnderWay
    }

    /// What it was, without naming where, or what is in the documents.
    #[must_use]
    pub fn what(&self) -> String {
        if self.is_unanswered() {
            tr!("{change}, without an answer", change = self.kind())
        } else {
            self.kind()
        }
    }

    /// The same with the `connection` it went through, and its database when that is not the
    /// default one.
    #[must_use]
    pub fn words(&self, connection: &str) -> String {
        let place = if self.database == DEFAULT_DATABASE_ID {
            connection.to_owned()
        } else {
            tr!(
                "{connection}, database {database}",
                connection = connection,
                database = self.database.as_str()
            )
        };
        if self.is_unanswered() {
            tr!(
                "{change} in {connection}, without an answer",
                change = self.kind(),
                connection = place
            )
        } else {
            tr!(
                "{change} in {connection}",
                change = self.kind(),
                connection = place
            )
        }
    }

    fn kind(&self) -> String {
        let count = self.paths.len();
        match self.did {
            Did::Saved => tr!("saving a document"),
            Did::Created => tr!("creating a document"),
            Did::Duplicated => tr!("duplicating a document"),
            Did::Deleted => tr!(
                one: "deleting {count} document",
                other: "deleting {count} documents",
                count = count
            ),
            Did::Changed(Doing::Add) => tr!(
                one: "adding a field to {count} document",
                other: "adding a field to {count} documents",
                count = count
            ),
            Did::Changed(Doing::Rename) => tr!(
                one: "renaming a field in {count} document",
                other: "renaming a field in {count} documents",
                count = count
            ),
            Did::Changed(Doing::Remove) => tr!(
                one: "removing a field from {count} document",
                other: "removing a field from {count} documents",
                count = count
            ),
            Did::Changed(Doing::Paste) => tr!(
                one: "pasting into {count} document",
                other: "pasting into {count} documents",
                count = count
            ),
            Did::Undone => tr!("undoing a change"),
            Did::MadeAgain => tr!("making a change again"),
        }
    }
}

/// The IDs are the project's (SEC-091).
impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(wire!("done")).field(&self.number).finish()
    }
}

/// What became of something, for a notice that names no data (SEC-091).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub status: Status,
    pub text: String,
    pub offer: Option<Next>,
    /// It says what became of undoing something, and holds until the next undo.
    pub undoes: bool,
}

/// What can be done about something, from its notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// The change can be undone, or made again when it was an undo.
    Undo(Done),
    /// What became of the change with this number can be looked up.
    LookUp(u64),
    /// It stands in the Activity view, and is undone from there alone.
    Activity,
}

/// Where a change goes, as a question names it.
#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    connection: String,
    pub name: String,
    pub project: String,
    pub environment: Environment,
    pub database: String,
    pub emulator: bool,
    to: LeadsTo,
}

impl Target {
    pub(in crate::app::front) fn of(view: &ConnectionView, database: &str) -> Self {
        Self {
            connection: view.id.clone(),
            name: view.name.clone(),
            project: view.project_id.clone(),
            environment: connections::environment(view),
            database: database.to_owned(),
            emulator: is_emulator(view),
            to: LeadsTo::of(view),
        }
    }

    /// Whether it still leads to the same place, whatever it is called now.
    fn leads_to(&self, other: &Self) -> bool {
        (&self.connection, &self.database, &self.to)
            == (&other.connection, &other.database, &other.to)
    }

    /// Where its connection led.
    pub(super) const fn to(&self) -> &LeadsTo {
        &self.to
    }

    /// `else_said`, when the connection is there and is another one, or that `nothing` was done
    /// since it is not there.
    fn unless_away(
        &self,
        connections: &Connections,
        nothing: impl FnOnce(&str) -> String,
        else_said: String,
    ) -> String {
        let away = connections.view(&self.connection).err();
        away.map_or(else_said, |why| nothing(&why))
    }

    /// Why nothing is read through it.
    fn why_not_read(&self, connections: &Connections) -> String {
        let nothing = |why: &str| tr!("Nothing was read. {why}", why = why);
        self.unless_away(connections, nothing, not_read())
    }

    /// Whether the connection is still what the user was shown.
    fn holds(&self, connections: &Connections) -> bool {
        connections
            .get(&self.connection)
            .is_some_and(|view| Self::of(view, &self.database) == *self)
    }
}

/// Why nothing can be written to `database` of `view`, or none when it can (SEC-050, SEC-110).
#[must_use]
pub fn why_not(view: &ConnectionView, database: &str) -> Option<String> {
    match connections::lock_in(view, database) {
        Lock::Connection => {
            return Some(tr!(
                "The connection is read-only: nothing is changed through it."
            ));
        }
        Lock::Database => {
            return Some(tr!("The database is marked read-only for this connection."));
        }
        Lock::None => {}
    }
    (!connections::usable(view))
        .then(|| tr!("The connection cannot be used now. Its overview says why."))
}

/// What the user agreed to when they pressed **Save**.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Seen {
    /// Just what is changed.
    diff: bool,
    /// That it cannot be undone, since no earlier versions are kept.
    lasts: bool,
}

/// Who waits for a change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    /// An edit, and what the user was shown of it.
    Edit(u64, Seen),
    /// The dialog in which a document is created.
    Making(u64),
    /// The dialog in which a field of several documents is changed.
    Many(u64, Doing),
    /// Nothing that is open.
    Alone,
}

/// What a change of everything that a result holds was asked over. It is judged again for as long
/// as nothing is sent: a page may bring documents that cannot be read while a question is open
/// (SEC-061).
#[derive(Clone)]
pub(super) struct Everything {
    pub tab: TabId,
    /// The collection that the tab showed.
    pub of: Spot,
    /// That collection, or what a panel showed: a collection below it, or a document.
    pub at: Spot,
    pub among: Among,
    /// Why nothing is done with everything, once there was a reason.
    pub why: Option<String>,
}

/// A change as the user asked for it.
#[derive(Clone)]
struct Change {
    call: Call,
    /// The documents it changes, by their paths.
    paths: Vec<String>,
    target: Target,
    this: DatabaseName,
    by: For,
    /// The tab whose request it is (PRD-050).
    tab: Option<TabId>,
    /// What it changes, for the question.
    diff: Option<Rc<RecordDiff>>,
    /// The change that it undoes.
    undoes: Option<Done>,
    /// What the user decided to restore for that, in the versions they were shown.
    decided: Vec<Both>,
    /// The collection in whose table its documents were chosen; none for that of the tab.
    of: Option<Spot>,
    /// It is of everything that a result holds, not of what the user picked.
    all: Option<Everything>,
    /// How many were chosen besides at which there is no document.
    left_out: usize,
    /// The number of what it does among the changes of this session, once it is sent.
    step: u64,
}

impl Change {
    /// Why it is not made any more, since it was to be of everything.
    fn why_not_all(&self) -> Option<String> {
        self.all.as_ref()?.why.clone()
    }

    fn way(&self) -> Option<Way> {
        self.undoes.as_ref().map(Done::way)
    }

    fn did(&self) -> Did {
        match (&self.call, self.way()) {
            (Call::Create(..), _) => Did::Created,
            (Call::Duplicate(_), _) => Did::Duplicated,
            (Call::Update(..), _) => Did::Saved,
            (Call::Delete(_) | Call::DeleteSelected(_), _) => Did::Deleted,
            (Call::UpdateMany(params, _), _) => Did::Changed(doing_of(params)),
            (Call::Undo(_), Some(Way::Redo)) => Did::MadeAgain,
            (Call::Undo(_), _) => Did::Undone,
        }
    }
}

struct Sent {
    change: Change,
    flight: Flight,
    differing: Vec<Both>,
    refused: Vec<String>,
}

/// What confirms a change (SEC-052).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    /// That it was read which item it is.
    Item,
    /// That it was read how many they are.
    Count(u64),
    /// The project's ID, typed.
    Project,
    /// That so much is read first, and nothing about the change yet.
    Read,
}

/// The kind of a change, for the words of its question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Save,
    Overwrite,
    Create,
    Duplicate,
    Delete,
    /// A field of several documents.
    Field(Doing),
    /// An undo, or making a change again.
    Back(Way),
}

/// What the engine asks before it sends a change.
pub struct Question {
    pub number: u64,
    pub target: Target,
    pub what: What,
    /// The documents, by their paths.
    pub paths: Vec<String>,
    pub asks: Asks,
    /// How many reads are made before the change is made, when that is a large read.
    pub reads: Option<u64>,
    /// What else there is to know before agreeing.
    pub lines: Vec<String>,
    pub diff: Option<Rc<RecordDiff>>,
    pub this: DatabaseName,
    /// The project's ID as it is typed.
    pub typed: String,
    pub wrong: bool,
    change: Change,
    confirm: Vec<String>,
    stated: StatedChange,
}

impl Question {
    /// The tab whose documents would be deleted; none for any other change.
    #[must_use]
    pub fn deletes_in(&self) -> Option<TabId> {
        self.change.tab.filter(|_| self.what == What::Delete)
    }

    /// The collection in whose table its documents were chosen; none for that of the tab.
    pub(super) const fn of(&self) -> Option<&Spot> {
        self.change.of.as_ref()
    }
}

/// What a save would change, before it is sent (UX-114, FS-084).
pub struct Review {
    pub number: u64,
    pub target: Target,
    pub edit: u64,
    pub path: String,
    pub diff: Rc<RecordDiff>,
    pub this: DatabaseName,
    /// It is what the user chose of two versions, and goes over the newer one.
    pub merges: bool,
    /// Why it cannot be undone, when that is known already (FS-161).
    pub lasts: Option<String>,
}

/// Documents that changed before they were deleted, or since a change that is to be undone.
pub struct Differs {
    pub number: u64,
    pub target: Target,
    /// Both versions of each.
    pub all: Vec<Both>,
    pub this: DatabaseName,
    /// The change that is to be undone; none for a deletion.
    pub undoes: Option<Done>,
    /// It is of several documents, of which none was deleted unless it is [`Self::unsure`].
    pub several: bool,
    /// What was to be done to a field of them, when they were not to be deleted.
    pub field: Option<Doing>,
    /// No answer came, and the documents do not tell whether it was done.
    pub unsure: bool,
    /// How many of them are shown, from the first.
    pub shown: usize,
    /// Which the user decided to put back, after seeing both versions (JOB-132).
    restores: Vec<bool>,
    /// Those that were decided about before, which stand in the way of nothing as long as they
    /// are in the versions that were shown. They go with the next answer.
    kept: Vec<Both>,
    tab: Option<TabId>,
    /// The collection in whose table the documents were chosen; none for that of the tab.
    of: Option<Spot>,
    /// The deletion is of everything that a result holds.
    all_of: Option<Everything>,
    /// How many were selected besides at which there is no document: the next question says so too.
    left_out: usize,
}

impl Differs {
    /// Whether the undo cannot be made at all, since one of the documents cannot be put back.
    #[must_use]
    pub fn is_fixed(&self) -> bool {
        self.undoes.is_some() && self.all.iter().any(|both| both.fixed.is_some())
    }

    /// Whether the user decided to put back the document at `at`.
    #[must_use]
    pub fn restores(&self, at: usize) -> bool {
        self.restores.get(at) == Some(&true)
    }

    /// Whether the document at `at` needs a decision: others changed it.
    #[must_use]
    pub fn asks(&self, at: usize) -> bool {
        self.undoes.is_some() && self.all.get(at).is_some_and(|both| both.changed)
    }

    /// Whether the same undo can be tried again as it is: no document is another one than the
    /// change left.
    #[must_use]
    pub fn retries(&self) -> bool {
        self.undoes.is_some() && !self.is_fixed() && !self.all.iter().any(|both| both.changed)
    }

    /// How many documents that are not among [`Self::all`] were decided about before.
    #[must_use]
    pub const fn kept(&self) -> usize {
        self.kept.len()
    }

    /// How many documents wait for a decision.
    #[must_use]
    pub fn undecided(&self) -> usize {
        let all = self.restores.iter().enumerate();
        all.filter(|(at, restores)| !**restores && self.asks(*at))
            .count()
    }

    /// Whether the user decided on an earlier version of the document at `at`.
    #[must_use]
    pub fn is_stale(&self, at: usize) -> bool {
        let both = self.all.get(at);
        both.is_some_and(|both| both.decision == Decision::Stale)
    }

    fn decide(&mut self, answer: Answer) {
        match answer {
            Answer::More => {
                let more = self.shown.saturating_add(COMPARED_DOCUMENTS);
                self.shown = more.min(self.all.len());
            }
            Answer::Restore(at, restore) if at < self.shown => {
                if let Some(it) = self.restores.get_mut(at) {
                    *it = restore;
                }
            }
            Answer::RestoreShown => {
                for it in self.restores.iter_mut().take(self.shown) {
                    *it = true;
                }
            }
            _ => {}
        }
    }

    /// Those that the user decided to put back, in the versions they were shown.
    fn decided(&self) -> Vec<Both> {
        let all = self.all.iter().zip(&self.restores);
        let all = all.filter(|(both, restores)| **restores && both.changed);
        let all = all.map(|(both, _)| both).chain(&self.kept);
        all.cloned().collect()
    }
}

/// A change as it is named where one is passed over for another.
#[derive(PartialEq, Eq)]
pub struct Named {
    pub done: Done,
    /// Where it went, as its connection is now or was last known; none when nothing is known of it.
    pub target: Option<Target>,
    /// Its connection only cannot be read now, or was removed (LOC-015).
    pub unread: bool,
}

/// The last change cannot be undone. What is left as it is, and which earlier one can be undone.
///
/// Its buttons are about what it names. When that holds no longer, it is shown anew under another
/// number, and the last change may be one that can be undone by then.
pub struct Passing {
    pub number: u64,
    /// The changes that cannot be undone, the newest first, each with the reason.
    pub skipped: Vec<(Named, String)>,
    /// The newest that can be undone.
    pub next: Option<Named>,
    /// What became of the last one can be looked up.
    pub looks_up: bool,
    /// It was open before and said something else.
    pub again: bool,
    /// Why nothing was undone at the last press.
    pub problem: Option<ErrorReport>,
    /// A change that was found not to be undoable as things are, with the reason.
    fixed: Option<(u64, String)>,
}

impl Passing {
    /// Whether a change is under way that would be passed over: its end is waited for.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.skipped.iter().any(|(it, _)| it.done.is_under_way())
    }

    /// Whether both say the same.
    fn says(&self, other: &Self) -> bool {
        (&self.skipped, &self.next, self.looks_up) == (&other.skipped, &other.next, other.looks_up)
    }
}

/// What a new document holds.
pub enum Holds {
    /// What is typed.
    Typed(Shared),
    /// What another document holds.
    CopyOf(Spot),
}

enum Step3 {
    Open,
    Sending,
    /// With its entry in the log.
    Unknown(u64),
    Checking(u64, Check),
}

/// The dialog in which a document is created or duplicated. A refusal keeps what was typed.
pub struct Making {
    pub number: u64,
    pub target: Target,
    tab: TabId,
    /// The collection it is created in; what the new collection is below when there is a name for
    /// one.
    pub at: Spot,
    /// The name of the collection that begins with this document, as it is typed.
    pub collection: Option<String>,
    pub wrong_collection: Option<String>,
    this: DatabaseName,
    pub holds: Holds,
    pub id: String,
    /// The ID that was generated last, while nothing else is typed.
    offered: Option<String>,
    pub wrong_id: Option<String>,
    pub problem: Option<ErrorReport>,
    /// The document that has the ID already.
    pub exists: Option<Spot>,
    state: Step3,
    /// The document that was sent, and may be there.
    sent: Option<Spot>,
    ids: Option<Running<GenerateOutput>>,
    /// The ID that the one that is generated takes the place of.
    replaces: String,
    /// Asked whether to drop what was typed.
    pub leaving: bool,
}

impl Making {
    #[must_use]
    pub const fn is_sending(&self) -> bool {
        matches!(self.state, Step3::Sending)
    }

    /// Whether it is not known what became of it, and whether that is being looked at.
    #[must_use]
    pub const fn is_unknown(&self) -> Option<bool> {
        match self.state {
            Step3::Unknown(_) => Some(false),
            Step3::Checking(..) => Some(true),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        matches!(self.state, Step3::Open)
    }

    /// Whether it was sent, whatever became of that.
    #[must_use]
    pub const fn was_sent(&self) -> bool {
        self.sent.is_some()
    }

    /// Whether the user typed something that would be lost.
    #[must_use]
    pub fn holds_typed(&self) -> bool {
        let id = !self.id.is_empty() && self.offered.as_ref() != Some(&self.id);
        let fields = match &self.holds {
            Holds::Typed(drafts) => drafts.borrow().verdict().changed,
            Holds::CopyOf(_) => false,
        };
        let named = self.collection.as_ref().is_some_and(|it| !it.is_empty());
        id || fields || named || !self.is_open()
    }

    /// Takes over the ID as it is typed. While the document is being created, or it is not known
    /// whether it was, the ID is the one that was sent.
    pub fn set_id(&mut self, id: String) {
        if self.is_open() && self.id != id {
            self.id = id;
            self.wrong_id = None;
            self.exists = None;
            self.problem = None;
        }
    }

    /// The same for the name of the collection.
    pub fn set_collection(&mut self, name: String) {
        if self.is_open() && self.collection.as_ref().is_some_and(|it| *it != name) {
            self.collection = Some(name);
            self.wrong_collection = None;
            self.exists = None;
            self.problem = None;
        }
    }

    /// The collection that the document is created in.
    fn where_created(&self) -> Spot {
        match &self.collection {
            Some(name) => self.at.below(name),
            None => self.at.clone(),
        }
    }
}

/// A question that is open. One is shown at a time.
pub enum Sheet {
    Review(Review),
    Question(Box<Question>),
    /// The document of this edit changed meanwhile.
    Meanwhile {
        number: u64,
        edit: u64,
        target: Target,
    },
    Differs(Box<Differs>),
    Making(Box<Making>),
    Many(Box<Many>),
    Passing(Box<Passing>),
    /// What is typed in an editor would be replaced by a file.
    Replacing(Box<from_file::Replacing>),
}

impl Sheet {
    #[must_use]
    pub const fn number(&self) -> u64 {
        match self {
            Self::Review(review) => review.number,
            Self::Question(question) => question.number,
            Self::Meanwhile { number, .. } => *number,
            Self::Differs(differs) => differs.number,
            Self::Making(making) => making.number,
            Self::Many(many) => many.number,
            Self::Passing(passing) => passing.number,
            Self::Replacing(replacing) => replacing.number,
        }
    }
}

/// What a document is now, for every view that shows it.
#[derive(Clone)]
pub(super) enum Now {
    Is(Version),
    /// It was not there at that time, as far as it is known, which says nothing otherwise. A version
    /// that was written later is another document.
    Gone(Option<Timestamp>),
    /// It was changed and is read once where it is shown, or can still come as it was.
    Read,
    /// That did not succeed: nobody knows what it is.
    Unread,
}

pub(super) struct Landed {
    pub spot: Spot,
    /// Where its connection led. What came from elsewhere than it leads to now is shown nowhere.
    pub to: LeadsTo,
    pub this: DatabaseName,
    pub path: DocumentPath,
    pub now: Now,
}

/// A document that a change touched and that is read again, and where its connection led then.
#[derive(Clone)]
pub(super) struct Touched {
    pub spot: Spot,
    pub to: LeadsTo,
    pub this: DatabaseName,
    pub path: DocumentPath,
}

/// A document that is read before it can be edited, since the tab holds only a part of it.
struct Opening {
    target: Target,
    spot: Spot,
    tab: TabId,
    home: Spot,
    this: DatabaseName,
    edition: Edition,
    running: Running<GetOutput>,
}

/// What the tab of a document that is to be changed holds of it.
pub(super) struct Held {
    pub version: Option<Version>,
    /// Only some of its fields were read.
    pub partial: bool,
    pub this: DatabaseName,
    pub edition: Edition,
    pub home: Spot,
}

/// A change without an answer, which nothing that is open waits for: that of an editor or a dialog
/// is one once its documents were read and did not tell.
struct Lost {
    number: u64,
    /// Its entry in the log.
    entry: u64,
    change: Change,
}

/// The log is asked what became of a change without an answer.
struct Look {
    lost: Lost,
    running: Running<LookUpOutput>,
}

/// See the module documentation.
#[derive(Default)]
pub struct Writing {
    edits: Vec<Edit>,
    opening: Vec<Opening>,
    sent: Vec<Sent>,
    pub(super) sheets: Vec<Sheet>,
    news: Vec<News>,
    done: Vec<Done>,
    /// The changes of the log, of other sessions too, that are being undone.
    logged: Vec<Done>,
    lost: Vec<Lost>,
    looks: Vec<Look>,
    heard: heard::Heard,
    /// No earlier versions are kept, as the settings say.
    pub(in crate::app::front) keeps_none: bool,
    landed: Vec<Landed>,
    to_read: VecDeque<Touched>,
    reading: Vec<(Touched, Running<GetOutput>)>,
    numbers: u64,
}

impl std::fmt::Debug for Writing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("writing"))
            .field(wire!("edits"), &self.edits)
            .field(wire!("sent"), &self.sent.len())
            .field(wire!("sheets"), &self.sheets.len())
            .finish_non_exhaustive()
    }
}

pub(super) fn get(engine: &Reader, spot: &Spot) -> Running<GetOutput> {
    engine.call::<GetDocument>(params_of(spot))
}

/// The same where `to` says, or not at all.
pub(super) fn get_there(engine: &Reader, spot: &Spot, to: &LeadsTo) -> Running<GetOutput> {
    engine.call_there::<GetDocument>(params_of(spot), None, to)
}

fn params_of(spot: &Spot) -> GetParams {
    GetParams {
        connection: spot.connection.clone(),
        database: Some(spot.database.clone()),
        path: spot.path().unwrap_or_default().to_owned(),
    }
}

/// The document of an answer; an error when it cannot be read here.
pub(super) fn version_in(output: &GetOutput, this: &DatabaseName) -> Result<Option<Version>, ()> {
    let Some(json) = &output.document else {
        return Ok(None);
    };
    let document = rows::document(&json.to_string(), this).ok_or(())?;
    Version::of(document).map(|(_, it)| Some(it)).ok_or(())
}

fn path_of(spot: &Spot) -> Option<DocumentPath> {
    DocumentPath::from_text(spot.path()?)
}

fn id_words(rule: IdRule) -> String {
    match rule {
        IdRule::Empty => tr!("Enter an ID, or have one generated."),
        IdRule::TooLong => tr!("An ID has at most 1,500 bytes."),
        IdRule::Slash => tr!("An ID cannot hold a slash."),
        IdRule::Dot | IdRule::DotDot => tr!("An ID cannot be one or two dots alone."),
        IdRule::Reserved => {
            tr!("An ID cannot begin and end with two underscores; Firestore reserves them.")
        }
    }
}

/// Until the ID is chosen the size counts one as long as a generated one.
const LIKE_A_GENERATED: &str = "--------------------";

/// The fields of a new document in the collection `at`, to be typed; none where there can be none.
fn typed_in(at: &Spot, id: &str, this: &DatabaseName, edition: Edition) -> Option<Holds> {
    let id = if id.is_empty() { LIKE_A_GENERATED } else { id };
    let path = path_of(&at.below(id))?;
    let drafts = Drafts::of(Map::new(), path, this.clone(), edition);
    Some(Holds::Typed(Rc::new(RefCell::new(drafts))))
}

fn collection_words(rule: IdRule) -> String {
    match rule {
        IdRule::Empty => tr!("Enter a name for the collection."),
        IdRule::TooLong => tr!("The name of a collection has at most 1,500 bytes."),
        IdRule::Slash => tr!("The name of a collection cannot hold a slash."),
        IdRule::Dot | IdRule::DotDot => {
            tr!("The name of a collection cannot be one or two dots alone.")
        }
        IdRule::Reserved => tr!(
            "The name of a collection cannot begin and end with two underscores; Firestore \
             reserves them."
        ),
    }
}

/// That a document went from its tab after something was offered for it.
pub(super) fn not_shown() -> String {
    tr!("Not all of these documents are shown any more, so nothing was done.")
}

/// Why a change cannot be undone, in words (FS-161, JOB-130, JOB-136).
fn reason_words(reason: &str) -> String {
    if reason == wire!("capture_off") {
        tr!("keeping earlier versions is turned off in the settings")
    } else if reason == wire!("capture_items") {
        tr!("it is of more documents than earlier versions are kept for")
    } else if reason == wire!("capture_size") {
        tr!("the documents are larger than what earlier versions are kept for")
    } else if reason == wire!("undo_size") {
        tr!("putting it back would be too large for one step")
    } else if reason == wire!("store_full") {
        tr!("the space for saved data is nearly full")
    } else if reason == wire!("settings_unreadable") {
        tr!("the settings that say what is kept cannot be read")
    } else if reason == wire!("capture_read_failed") {
        tr!("the documents could not be read to keep them as they are")
    } else if reason == wire!("below_root") {
        tr!("this program may not keep earlier versions here")
    } else {
        tr!("no earlier version can be kept")
    }
}

impl Writing {
    fn number(&mut self) -> u64 {
        self.numbers = self.numbers.saturating_add(1);
        self.numbers
    }

    // ----- what there is ------------------------------------------------------------------------

    #[must_use]
    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }

    #[must_use]
    pub fn edit(&self, number: u64) -> Option<&Edit> {
        self.edits.iter().find(|edit| edit.number == number)
    }

    fn edit_mut(&mut self, number: u64) -> Option<&mut Edit> {
        self.edits.iter_mut().find(|edit| edit.number == number)
    }

    /// The edit of the document at `spot`: there is one at most. One that was begun where the
    /// connection does not lead any more is of another document.
    #[must_use]
    pub fn edit_at(&self, spot: &Spot) -> Option<&Edit> {
        let mut edits = self.edits.iter();
        edits.find(|edit| edit.spot() == spot && !edit.is_elsewhere())
    }

    /// Whether the document at `spot` is read to be edited.
    #[must_use]
    pub fn is_opening(&self, spot: &Spot) -> bool {
        self.opening.iter().any(|opening| opening.spot == *spot)
    }

    /// The question that is open.
    #[must_use]
    pub fn sheet(&self) -> Option<&Sheet> {
        self.sheets.last()
    }

    fn sheet_mut(&mut self, number: u64) -> Option<&mut Sheet> {
        self.sheets
            .last_mut()
            .filter(|sheet| sheet.number() == number)
    }

    /// The dialog `number` of a new document, when it is the open question.
    pub fn making_mut(&mut self, number: u64) -> Option<&mut Making> {
        match self.sheet_mut(number)? {
            Sheet::Making(making) => Some(making),
            _ => None,
        }
    }

    /// The dialog `number` about a field of several documents, when it is the open question.
    pub fn many_mut(&mut self, number: u64) -> Option<&mut Many> {
        match self.sheet_mut(number)? {
            Sheet::Many(many) => Some(many),
            _ => None,
        }
    }

    /// Takes over the project's ID as it is typed for the question `number`, while it is open.
    pub fn type_project(&mut self, number: u64, text: String) {
        if let Some(Sheet::Question(question)) = self.sheet_mut(number) {
            question.typed = text;
            question.wrong = false;
        }
    }

    /// Says that something beside the documents went wrong.
    pub(super) fn warn(&mut self, report: crate::app::view::ErrorReport) {
        self.say(
            Status::Warning,
            tr!(
                "{what} {next} Code {code}",
                what = report.message.as_str(),
                next = report.next_step.as_str(),
                code = report.detail.as_str()
            ),
        );
    }

    /// What became of changes since the last call.
    pub fn take_news(&mut self) -> Vec<News> {
        std::mem::take(&mut self.news)
    }

    /// The newest change of this session, made or perhaps made, which **Undo last change** undoes
    /// if it can be undone.
    #[must_use]
    pub fn last(&self) -> Option<&Done> {
        self.at_hand().next_back()
    }

    /// The changes of this session but for those that were found not to be made, the oldest first.
    fn at_hand(&self) -> impl DoubleEndedIterator<Item = &Done> {
        let done = self.done.iter();
        done.filter(|done| done.stands != Stands::NotMade)
    }

    /// Whether `done` is the newest change.
    #[must_use]
    pub fn is_last(&self, done: &Done) -> bool {
        self.last().map(|last| last.number) == Some(done.number)
    }

    /// Whether `done` can still be undone from where it was reported: it stands as it did there,
    /// and is not being undone.
    #[must_use]
    pub fn offers(&self, next: &Next) -> bool {
        match next {
            Next::Undo(done) => self.done.contains(done) && !self.is_undoing(done.number),
            Next::LookUp(number) => self.lost.iter().any(|lost| lost.number == *number),
            Next::Activity => true,
        }
    }

    fn is_undoing(&self, number: u64) -> bool {
        self.undone_now().any(|done| done.number == number)
    }

    fn done_mut(&mut self, number: u64) -> Option<&mut Done> {
        self.done.iter_mut().find(|done| done.number == number)
    }

    /// The change `number` was not made for good, or was undone.
    fn forget(&mut self, number: u64) {
        self.done.retain(|done| done.number != number);
        self.logged.retain(|done| done.number != number);
    }

    fn stands(&mut self, number: u64, stands: Stands) {
        if let Some(done) = self.done_mut(number) {
            done.stands = stands;
        }
    }

    fn lasts(&mut self, number: u64, reason: String) {
        self.stands(number, Stands::Lasts(reason));
    }

    /// How the change `number` stands by what was just found of it, and never by what its entry
    /// said before: whether it was `made`, and what the log found, if it holds the entry.
    fn learn(&mut self, number: u64, made: Option<bool>, output: Option<&LookUpOutput>) {
        let done = self.done_mut(number).map(|done| (done.undoes, done.by));
        let Some((undoes, by)) = done else {
            return;
        };
        let entry = output.and_then(|output| output.change.as_ref());
        let entry = entry.filter(|entry| entry.undoable).map(|it| it.entry);
        let left = |output: &LookUpOutput| {
            let mut documents = output.documents.iter();
            documents.any(|it| it.state == wire!("as_left"))
        };
        let stands = match (made, entry) {
            (Some(true), Some(entry)) => Stands::Entry(entry),
            (Some(true), None) => Stands::Lasts(why_lasts(output)),
            (Some(false), _) => Stands::NotMade,
            // The change that it was to undo is the last one again, and can be undone once more.
            (None, _) if undoes.is_some() => Stands::NotMade,
            // The engine judges each document again when it is undone.
            (None, Some(entry)) if output.is_some_and(left) => Stands::Entry(entry),
            (None, _) => Stands::Lasts(not_told()),
        };
        self.stands(number, stands);
        if let Some(undone) = undoes.filter(|_| made == Some(true)) {
            self.forget(undone);
        }
        if let For::Edit(edit, _) = by
            && made == Some(true)
        {
            // The save that the editor waits for tells its own end there.
            let waits = self.edit(edit).and_then(Edit::waits_for);
            let ended = |done: &&Done| {
                matches!(done.by, For::Edit(it, _) if it == edit)
                    && !done.is_under_way()
                    && (waits.is_none() || done.log != waits)
            };
            let last = self.at_hand().rfind(ended).map(|done| done.number);
            let is_known = self
                .at_hand()
                .filter(ended)
                .any(|done| done.number == number);
            if let Some(edit) = self.edit_mut(edit).filter(|_| is_known) {
                edit.save_was_made(last == Some(number));
            }
        }
    }

    /// Takes in what the log found of `logged`, where it is a change of this session.
    pub(super) fn found_in_log(&mut self, logged: &Logged, output: &LookUpOutput) {
        let mut done = self.done.iter();
        let done = done.find(|done| {
            done.log == Some(logged.entry)
                && done.connection == logged.connection
                && done.database == logged.database
        });
        if let Some(number) = done.map(|done| done.number) {
            self.learn(number, output.made, Some(output));
        }
    }

    /// The change with the entry `log` that `by` waits for, however it stands by now.
    fn awaited(&self, log: u64, by: impl Fn(For) -> bool) -> Option<u64> {
        let mut done = self.done.iter().rev();
        done.find(|done| done.log == Some(log) && by(done.by))
            .map(|done| done.number)
    }

    /// Whether what became of `done` is being looked up, or can be; none when it cannot.
    fn looked_up(&self, done: &Done) -> Option<bool> {
        let step = done.number;
        if self.looks.iter().any(|it| it.lost.change.step == step) {
            return Some(true);
        }
        if self.lost.iter().any(|it| it.change.step == step) {
            return Some(false);
        }
        match done.by {
            For::Edit(number, _) => self.edit(number)?.is_unknown(),
            For::Making(_) | For::Many(..) | For::Alone => None,
        }
    }

    /// Why `done` cannot be undone, in a sentence; none when it can.
    fn stays(&self, connections: &Connections, done: &Done) -> Option<String> {
        match &done.stands {
            Stands::UnderWay => return Some(tr!("It is still under way.")),
            Stands::Unanswered => {
                return Some(match self.looked_up(done) {
                    Some(false) => tr!(
                        "No answer came, so it may have been made or not. Look it up before you \
                         undo anything."
                    ),
                    Some(true) => tr!(
                        "No answer came, so it may have been made or not. It is being looked up."
                    ),
                    None => tr!(
                        "No answer came, so it may have been made or not. Its entry in Activity can \
                         be looked up."
                    ),
                });
            }
            Stands::Lasts(reason) => return Some(done.way().cannot(reason)),
            Stands::NotMade => return Some(tr!("It was not made.")),
            Stands::Entry(_) => {}
        }
        Self::why_not_undone(connections, done)
    }

    /// Why `done` cannot be undone where its connection leads now; none when it can.
    fn why_not_undone(connections: &Connections, done: &Done) -> Option<String> {
        let view = match connections.view(&done.connection) {
            Ok(view) => view,
            Err(why) => return Some(why),
        };
        if done.to.as_ref().is_some_and(|to| **to != LeadsTo::of(view)) {
            return Some(tr!(
                "The connection does not reach what it reached when the change was made."
            ));
        }
        why_not(view, &done.database)
    }

    /// Whether the undo that `differs` is about stands before earlier changes, which the user can
    /// go on to.
    #[must_use]
    pub fn can_pass(&self, differs: &Differs) -> bool {
        let undoes = differs.undoes.as_ref();
        differs.is_fixed()
            && self.at_hand().count() > 1
            && undoes.is_some_and(|it| self.is_last(it))
    }

    /// The changes that are being undone, or that it is asked about.
    fn undone_now(&self) -> impl Iterator<Item = &Done> {
        let sent = self.sent.iter();
        let sent = sent.filter_map(|sent| sent.change.undoes.as_ref());
        let asks = self.sheets.iter().filter_map(|sheet| match sheet {
            Sheet::Question(question) => question.change.undoes.as_ref(),
            Sheet::Differs(differs) => differs.undoes.as_ref(),
            _ => None,
        });
        sent.chain(asks)
    }

    /// Whether the change of the entry `entry` of the log is being undone, or it is asked about.
    #[must_use]
    pub fn is_undoing_entry(&self, entry: u64) -> bool {
        self.undone_now().any(|done| done.entry() == Some(entry))
    }

    /// Whether an undo was begun whose end is not said yet: what earlier ones said is over then.
    #[must_use]
    pub fn undoes(&self) -> bool {
        self.undone_now().next().is_some()
    }

    /// Whether a change is under way.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        !self.sent.is_empty()
    }

    /// The changes that are on their way, by their numbers.
    pub(in crate::app::front) fn under_way(&self) -> Vec<u64> {
        self.sent.iter().map(|sent| sent.change.step).collect()
    }

    pub(super) fn take_landed(&mut self) -> Vec<Landed> {
        std::mem::take(&mut self.landed)
    }

    pub(super) fn say(&mut self, status: Status, text: String) {
        self.news.push(News {
            status,
            text,
            offer: None,
            undoes: false,
        });
    }

    /// Opens `sheet` over what is open when that waits for it, and otherwise behind it.
    fn open_sheet(&mut self, sheet: Sheet, over: bool) {
        if over {
            self.sheets.push(sheet);
        } else {
            self.sheets.insert(0, sheet);
        }
    }

    /// Lets go of the edits whose tab went away. The user was asked before
    /// ([`crate::app::front::leaving`]).
    pub(super) fn let_go(&mut self, workspace: &Workspace) {
        let shown = |tab: TabId, home: &Spot| {
            workspace
                .tab(tab)
                .is_some_and(|tab| Spot::of(&tab.visit().place).as_ref() == Some(home))
        };
        self.opening.retain(|it| shown(it.tab, &it.home));
        self.edits
            .retain(|edit| edit.is_saving() || shown(edit.tab, &edit.home));
        self.drop_orphans();
    }

    /// Closes the questions about edits that are not there any more.
    fn drop_orphans(&mut self) {
        let edits = &self.edits;
        self.sheets.retain(|sheet| match sheet {
            Sheet::Review(Review { edit, .. }) | Sheet::Meanwhile { edit, .. } => {
                edits.iter().any(|it| it.number == *edit)
            }
            Sheet::Replacing(it) => edits.iter().any(|edit| edit.number == it.edit),
            _ => true,
        });
    }

    // ----- asking -------------------------------------------------------------------------------

    pub(super) fn perform(
        &mut self,
        deed: WriteDeed,
        engine: &Reader,
        connections: &Connections,
        all: Option<Everything>,
        held: impl Fn(TabId, &Spot) -> Option<Held>,
    ) {
        match deed {
            WriteDeed::Edit(tab, spot) => {
                if let Some(held) = held(tab, &spot) {
                    self.begin(engine, connections, tab, spot, held);
                }
            }
            WriteDeed::Review(number) => self.review(connections, number),
            WriteDeed::Discard(number) => self.discard(number),
            WriteDeed::Resolve(number) => self.resolve(connections, number),
            WriteDeed::Check(number) => self.check(engine, connections, number),
            WriteDeed::Create(tab, spot) => {
                if let Some(held) = held(tab, &spot) {
                    self.make(engine, connections, tab, &spot, held, false);
                }
            }
            // It is made where the edition of its database is known.
            WriteDeed::CreateNew(..) => {}
            WriteDeed::Duplicate(tab, spot) => match held(tab, &spot) {
                Some(held) => self.make(engine, connections, tab, &spot, held, true),
                None => self.say(Status::Warning, not_shown()),
            },
            WriteDeed::Delete(tab, spots, _, left_out, of) => {
                self.delete(
                    engine,
                    connections,
                    tab,
                    (&spots, left_out, of),
                    (all, held),
                );
            }
            WriteDeed::ChangeMany(tab, wish) => {
                self.change_many(connections, tab, (&wish, None), (all, held));
            }
            WriteDeed::Paste(tab, pasted) => {
                let leads = connections.view(&pasted.at.collection.connection);
                if leads.is_ok_and(|view| LeadsTo::of(view) != pasted.at.leads) {
                    self.say(Status::Warning, elsewhere());
                    return;
                }
                let wish = Wish {
                    doing: Doing::Paste,
                    among: Among::Picked,
                    field: String::new(),
                    spots: pasted.spots.clone(),
                    left_out: 0,
                    of: None,
                };
                self.change_many(connections, tab, (&wish, Some(pasted)), (None, held));
            }
            WriteDeed::Undo(done) => self.undo(engine, connections, &done, Vec::new()),
            WriteDeed::UndoLast(done) => self.undo_last(engine, connections, &done),
            WriteDeed::LookUp(number) => self.look_up(engine, connections, number),
            WriteDeed::Answer(number, answer) => self.answer(engine, connections, number, answer),
        }
    }

    /// Drops an edit. One that is being saved stays until that has ended.
    pub(in crate::app::front) fn discard(&mut self, number: u64) {
        self.edits
            .retain(|edit| edit.number != number || edit.is_saving());
    }

    /// Whether a new document is typed or on its way.
    pub(in crate::app::front) fn is_making(&self) -> bool {
        self.sheets
            .iter()
            .any(|sheet| matches!(sheet, Sheet::Making(making) if making.holds_typed()))
    }

    /// Drops the new document that is typed. One that is on its way stays.
    pub(in crate::app::front) fn drop_making(&mut self) {
        self.sheets
            .retain(|sheet| !matches!(sheet, Sheet::Making(making) if !making.is_sending()));
    }

    /// Where a change of `database` goes.
    ///
    /// # Errors
    ///
    /// Why nothing may be written there.
    fn target(
        connections: &Connections,
        connection: &str,
        database: &str,
    ) -> Result<Target, String> {
        let view = connections.view(connection)?;
        why_not(view, database).map_or_else(|| Ok(Target::of(view, database)), Err)
    }

    /// Where a change of `spot` goes. When nothing may be written there, that is said: what offers
    /// the change was drawn before.
    fn target_or_say(&mut self, connections: &Connections, spot: &Spot) -> Option<Target> {
        match Self::target(connections, &spot.connection, &spot.database) {
            Ok(target) => Some(target),
            Err(why) => {
                self.say(Status::Warning, why);
                None
            }
        }
    }

    /// Where the edit `number` is saved; none when there is no such edit.
    ///
    /// # Errors
    ///
    /// Why it cannot be saved: nothing can be written there, or its connection leads elsewhere
    /// than when it was opened.
    fn edit_target(
        &mut self,
        connections: &Connections,
        number: u64,
    ) -> Option<Result<Target, String>> {
        let edit = self.edit_mut(number)?;
        let spot = edit.spot();
        let target = match Self::target(connections, &spot.connection, &spot.database) {
            Ok(target) => target,
            Err(why) => return Some(Err(why)),
        };
        edit.compare(target.to());
        Some(match edit.problem().filter(|_| edit.is_elsewhere()) {
            Some(elsewhere) => Err(elsewhere.message.clone()),
            None => Ok(target),
        })
    }

    /// The same, saying why the edit cannot be saved.
    fn edit_target_or_say(&mut self, connections: &Connections, number: u64) -> Option<Target> {
        match self.edit_target(connections, number)? {
            Ok(target) => Some(target),
            Err(why) => {
                self.say_not_saved(&why);
                None
            }
        }
    }

    fn say_not_saved(&mut self, why: &str) {
        let text = tr!("Nothing was saved. {reason}", reason = why);
        self.say(Status::Danger, text);
    }

    fn begin(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        tab: TabId,
        spot: Spot,
        held: Held,
    ) {
        if self.edit_at(&spot).is_some() || self.is_opening(&spot) || self.is_changing(&spot) {
            return;
        }
        let Some(target) = self.target_or_say(connections, &spot) else {
            return;
        };
        let Some(path) = path_of(&spot) else {
            return;
        };
        let Held {
            version,
            partial,
            this,
            edition,
            home,
        } = held;
        match version.filter(|_| !partial) {
            Some(version) => {
                let number = self.number();
                let edit = Edit::new(
                    number,
                    target,
                    (spot, path),
                    (tab, home),
                    version,
                    this,
                    edition,
                );
                self.edits.push(edit);
            }
            // What was not asked for is not taken to be missing (FS-045).
            None => self.opening.push(Opening {
                running: get(&engine.in_tab(tab), &spot),
                target,
                spot,
                tab,
                home,
                this,
                edition,
            }),
        }
    }

    /// Whether a change of the document at `spot` is under way: one at a time.
    #[must_use]
    pub fn is_changing(&self, spot: &Spot) -> bool {
        self.sent.iter().any(|sent| {
            sent.change.target.connection == spot.connection
                && sent.change.target.database == spot.database
                && spot
                    .path()
                    .is_some_and(|path| sent.change.paths.iter().any(|it| it == path))
        })
    }

    fn review(&mut self, connections: &Connections, number: u64) {
        let Some(target) = self.edit_target_or_say(connections, number) else {
            return;
        };
        let Some(edit) = self.edit(number) else {
            return;
        };
        let Some(planned) = edit.planned() else {
            return;
        };
        self.show_review(number, target, &planned, false);
    }

    fn show_review(&mut self, edit: u64, target: Target, planned: &Planned, merges: bool) {
        let number = self.number();
        let lasts = self.keeps_none.then(|| reason_words(wire!("capture_off")));
        let Some(it) = self.edit(edit) else {
            return;
        };
        let review = Review {
            number,
            target,
            edit,
            path: it.path().format(),
            diff: Rc::new(planned.edited.diff.clone()),
            this: it.this(),
            merges,
            lasts,
        };
        self.open_sheet(Sheet::Review(review), true);
    }

    fn resolve(&mut self, connections: &Connections, number: u64) {
        if self.edit(number).and_then(Edit::meanwhile).is_none() {
            return;
        }
        if let Some(target) = self.edit_target_or_say(connections, number) {
            let sheet = Sheet::Meanwhile {
                number: self.number(),
                edit: number,
                target,
            };
            self.open_sheet(sheet, true);
        }
    }

    fn make(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        tab: TabId,
        spot: &Spot,
        held: Held,
        copy: bool,
    ) {
        let Some(target) = self.target_or_say(connections, spot) else {
            return;
        };
        // At the path of a document that is not there, its own ID is meant.
        let (at, id) = if spot.kind() == SpotKind::Document {
            let Some((above, id)) = spot.path().and_then(|path| path.rsplit_once('/')) else {
                return;
            };
            (spot.at(above), if copy { "" } else { id }.to_owned())
        } else {
            (spot.clone(), String::new())
        };
        let holds = if copy {
            Holds::CopyOf(spot.clone())
        } else {
            let Some(typed) = typed_in(&at, &id, &held.this, held.edition) else {
                return;
            };
            typed
        };
        let ids = id.is_empty().then(|| generate(engine));
        let making = Making {
            number: self.number(),
            target,
            tab,
            at,
            collection: None,
            wrong_collection: None,
            this: held.this,
            holds,
            offered: (!id.is_empty()).then(|| id.clone()),
            id,
            wrong_id: None,
            problem: None,
            exists: None,
            state: Step3::Open,
            sent: None,
            ids,
            replaces: String::new(),
            leaving: false,
        };
        self.open_sheet(Sheet::Making(Box::new(making)), true);
    }

    /// Asks for a new document, or for a collection with its first one, at a place that no tab need
    /// show: what the connection leads to now is what the dialog names.
    pub(super) fn make_new(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        tab: TabId,
        new: &New,
        edition: Edition,
    ) {
        let at = new.spot();
        let Some(target) = self.target_or_say(connections, at) else {
            return;
        };
        let Some(this) = DatabaseName::new(&target.project, &at.database) else {
            return;
        };
        let above = at.path().and_then(|path| path.rsplit_once('/'));
        let (at, id, collection) = match (new, at.kind(), above) {
            (New::Document(_), SpotKind::Collection, _) => (at.clone(), String::new(), None),
            (New::Document(_), SpotKind::Document, Some((above, id))) => {
                (at.at(above), id.to_owned(), None)
            }
            (New::Collection(_), SpotKind::Database | SpotKind::Document, _) => {
                (at.clone(), String::new(), Some(String::new()))
            }
            _ => return,
        };
        let within = match &collection {
            Some(_) => at.below(LIKE_A_GENERATED),
            None => at.clone(),
        };
        let Some(holds) = typed_in(&within, &id, &this, edition) else {
            return;
        };
        let making = Making {
            number: self.number(),
            target,
            tab,
            at,
            collection,
            wrong_collection: None,
            this,
            holds,
            offered: (!id.is_empty()).then(|| id.clone()),
            ids: id.is_empty().then(|| generate(engine)),
            id,
            wrong_id: None,
            problem: None,
            exists: None,
            state: Step3::Open,
            sent: None,
            replaces: String::new(),
            leaving: false,
        };
        self.open_sheet(Sheet::Making(Box::new(making)), true);
    }

    fn delete(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        tab: TabId,
        (spots, left_out, of): (&[Spot], usize, Option<Spot>),
        (all, held): (Option<Everything>, impl Fn(TabId, &Spot) -> Option<Held>),
    ) {
        let Some(first) = spots.first() else {
            return;
        };
        let Some(target) = self.target_or_say(connections, first) else {
            return;
        };
        if spots.iter().any(|spot| self.is_changing(spot)) {
            self.say(
                Status::Warning,
                tr!("A change is under way there. Delete once it has ended."),
            );
            return;
        }
        // What was typed would go with the document.
        if spots
            .iter()
            .any(|spot| self.edit_at(spot).is_some_and(Edit::would_be_lost))
        {
            self.say(
                Status::Warning,
                tr!("Nothing was deleted: there are changes that are not saved. Save or discard them first."),
            );
            return;
        }
        let mut documents = Vec::new();
        let mut this = None;
        for spot in spots {
            let same = spot.connection == first.connection && spot.database == first.database;
            let of = held(tab, spot).filter(|_| same);
            let there = of.and_then(|mut held| Some((held.version.take()?, held)));
            let Some(((version, held), path)) = there.zip(path_of(spot)) else {
                self.say(Status::Warning, not_shown());
                return;
            };
            documents.push((path, version, held.partial));
            this = Some(held.this);
        }
        let Some(this) = this else {
            return;
        };
        let change = Change {
            paths: documents.iter().map(|(path, ..)| path.format()).collect(),
            call: sending::delete(first, &this, &documents),
            target,
            this,
            by: For::Alone,
            tab: Some(tab),
            diff: None,
            undoes: None,
            decided: Vec::new(),
            of,
            all,
            left_out,
            step: 0,
        };
        self.send(engine, change, Given::default());
    }

    /// Opens the dialog in which a field of the documents is changed. Nothing is read or sent.
    fn change_many(
        &mut self,
        connections: &Connections,
        tab: TabId,
        (wish, pasted): (&Wish, Option<Pasted>),
        (all, held): (Option<Everything>, impl Fn(TabId, &Spot) -> Option<Held>),
    ) {
        let Some(first) = wish.spots.first() else {
            return;
        };
        let Some(target) = self.target_or_say(connections, first) else {
            return;
        };
        let refused = too_many(wish.spots.len()).or_else(|| self.why_not_many(&wish.spots));
        if let Some(why) = refused {
            self.say(Status::Warning, why);
            return;
        }
        let mut documents = Vec::with_capacity(wish.spots.len());
        let mut known = None;
        for spot in &wish.spots {
            let same = spot.connection == first.connection && spot.database == first.database;
            let of = held(tab, spot).filter(|_| same);
            let there = of.and_then(|mut held| Some((held.version.take()?, held)));
            let Some(((version, held), path)) = there.zip(path_of(spot)) else {
                self.say(Status::Warning, not_shown());
                return;
            };
            documents.push((path, version, held.partial));
            known = Some(held);
        }
        let Some(known) = known else {
            return;
        };
        let opened = Opened {
            number: self.number(),
            target,
            tab,
            base: Spot::database(&first.connection, &first.database),
            lasts: self.keeps_none.then(|| reason_words(wire!("capture_off"))),
            all,
            pasted,
        };
        let many = Many::new(opened, wish, &known, documents);
        self.open_sheet(Sheet::Many(Box::new(many)), true);
    }

    /// Why a field of the documents at `spots` is not changed now.
    fn why_not_many(&self, spots: &[Spot]) -> Option<String> {
        if spots.iter().any(|spot| self.is_changing(spot)) {
            return Some(tr!(
                "A change is under way in one of the documents. Try again once it has ended."
            ));
        }
        let unsaved = |spot: &Spot| self.edit_at(spot).is_some_and(Edit::would_be_lost);
        spots.iter().any(unsaved).then(|| {
            tr!("One of the documents has changes that are not saved. Save or discard them first.")
        })
    }

    /// What the user chose where a field of several documents is changed.
    fn answer_many(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        number: u64,
        answer: Answer,
    ) {
        let Some(many) = self.many_mut(number) else {
            return;
        };
        let revision = match answer {
            // What is under way is waited for.
            Answer::No => {
                if !many.is_sending() {
                    self.sheets.pop();
                }
                return;
            }
            Answer::More => {
                many.show_more();
                return;
            }
            // A page may have come since the dialog was opened (SEC-061).
            Answer::ReadWhole | Answer::Change(_) if many.why_not_all().is_some() => {
                many.problem = many.why_not_all().map(said);
                return;
            }
            Answer::ReadWhole if !many.target.holds(connections) => {
                many.problem = Some(said(many.target.why_not_read(connections)));
                return;
            }
            Answer::ReadWhole => {
                let engine = engine.in_tab(many.tab);
                many.read_whole(&engine);
                return;
            }
            Answer::Change(revision) => revision,
            _ => return,
        };
        // The dialog stays with the reason, and nothing is left of what was to be written.
        let target = &many.target;
        if let Err(why) = Self::target(connections, &target.connection, &target.database) {
            many.problem = Some(said(tr!("Nothing was changed. {reason}", reason = why)));
            return;
        }
        if !many.target.holds(connections) {
            many.problem = Some(said(tr!(
                "Nothing was changed: the connection is not what it was when this was opened. \
                 Close this and begin again."
            )));
            return;
        }
        let spots = many.documents.iter();
        let spots: Vec<Spot> = spots.map(|one| many.base.at(one.path.format())).collect();
        if let Some(why) = self.why_not_many(&spots) {
            if let Some(many) = self.many_mut(number) {
                many.problem = Some(said(why));
            }
            return;
        }
        let Some(many) = self.many_mut(number) else {
            return;
        };
        if many.doing == Doing::Paste && many.plan.changed.len() == 1 {
            self.paste_into_one(engine, connections, number, revision);
            return;
        }
        let Some((paths, steps)) = many.send(revision) else {
            return;
        };
        let Some(call) = sending::update_many(many, &steps) else {
            many.not_made(Some(said(tr!(
                "Nothing was changed: the value could not be written down to be sent."
            ))));
            return;
        };
        let change = Change {
            paths,
            call,
            target: many.target.clone(),
            this: many.this.clone(),
            by: For::Many(number, many.doing),
            tab: Some(many.tab),
            diff: None,
            undoes: None,
            decided: Vec::new(),
            of: None,
            all: many.all.clone(),
            left_out: many.without_document,
            step: 0,
        };
        self.send(engine, change, Given::default());
    }

    /// Pastes into the only document that is changed by it: that is an edit of it, and becomes one
    /// that holds what was pasted (UX-206). The user was shown just what it sends.
    fn paste_into_one(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        number: u64,
        revision: u64,
    ) {
        let edit = self.number();
        let Some(many) = self.many_mut(number) else {
            return;
        };
        let Some((_, steps)) = many.send(revision) else {
            return;
        };
        let after = many.after(&steps);
        let (Some(after), Some(path)) = (
            after.first(),
            after
                .first()
                .and_then(|it| DocumentPath::from_text(&it.path)),
        ) else {
            many.not_made(None);
            return;
        };
        let spot = many.base.at(&after.path);
        let edit = Edit::new(
            edit,
            many.target.clone(),
            (spot.clone(), path),
            (many.tab, many.home.clone()),
            after.on.clone(),
            many.this.clone(),
            many.edition,
        )
        .pasted(&after.fields);
        if !edit.can_be_saved() {
            let verdict = edit.verdict();
            let why = verdict.fault.as_ref().map(|fault| fault.said.clone());
            let why = why.map_or_else(
                || tr!("The document holds what was pasted already."),
                |why| {
                    tr!(
                        "The document cannot be saved with what was pasted. {reason}",
                        reason = why
                    )
                },
            );
            many.not_made(Some(said(why)));
            return;
        }
        let seen = Seen {
            diff: true,
            lasts: many.lasts.is_some(),
        };
        let number = edit.number;
        // An editor in which nothing was typed holds nothing that is lost.
        self.opening.retain(|opening| opening.spot != spot);
        self.edits.retain(|edit| *edit.spot() != spot);
        self.sheets.pop();
        self.edits.push(edit);
        self.save(engine, connections, number, seen);
    }

    fn many_of(&mut self, number: u64) -> Option<&mut Many> {
        self.sheets.iter_mut().find_map(|sheet| match sheet {
            Sheet::Many(many) if many.number == number => Some(&mut **many),
            _ => None,
        })
    }

    /// Undoes the change `offered`, which was the last one.
    fn undo_last(&mut self, engine: &Reader, connections: &Connections, offered: &Done) {
        if self.is_undoing(offered.number) {
            return;
        }
        if self.last() != Some(offered) {
            self.is_another(offered.way());
        } else if offered.is_under_way() {
            self.say(
                Status::Info,
                tr!("The last change is still under way. Undo it once it has ended."),
            );
        } else if self.stays(connections, offered).is_some() {
            self.pass(connections, None);
        } else {
            self.undo(engine, connections, offered, Vec::new());
        }
    }

    /// Undoes a change of the log, in the same way as one of this session.
    pub(super) fn undo_logged(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        logged: &Logged,
    ) {
        let is = |done: &&Done| {
            done.entry() == Some(logged.entry)
                && done.connection == logged.connection
                && done.database == logged.database
        };
        let known = self.done.iter().chain(&self.logged).find(is).cloned();
        let done = known.unwrap_or_else(|| {
            let done = Done {
                number: self.number(),
                connection: logged.connection.clone(),
                to: logged
                    .today
                    .as_ref()
                    .map(|today| Box::new(today.to.clone())),
                database: logged.database.clone(),
                did: match logged.way {
                    Way::Undo => Did::MadeAgain,
                    Way::Redo => Did::Undone,
                },
                paths: logged.paths.clone(),
                stands: Stands::Entry(logged.entry),
                log: Some(logged.entry),
                undoes: None,
                by: For::Alone,
            };
            self.logged.push(done.clone());
            done
        });
        self.undo(engine, connections, &done, Vec::new());
    }

    /// Says that a change is not what it was when it was offered to undo it.
    pub(in crate::app::front) fn is_another(&mut self, way: Way) {
        let text = format!("{} {}", way.not_done(), way.another());
        self.say(Status::Warning, text);
    }

    /// What there is to say of the last change when it cannot be undone, and the newest one that
    /// can.
    fn passing(&self, connections: &Connections, fixed: Option<(u64, String)>) -> Passing {
        let named = |done: &Done| Named {
            target: connections
                .known(&done.connection)
                .map(|view| Target::of(view, &done.database)),
            unread: connections.unread(&done.connection).is_some(),
            done: done.clone(),
        };
        let mut skipped = Vec::new();
        let mut next = None;
        for done in self.at_hand().rev() {
            let known = fixed.iter().find(|(number, _)| *number == done.number);
            let why = known.map(|(_, why)| why.clone());
            let Some(why) = why.or_else(|| self.stays(connections, done)) else {
                next = Some(named(done));
                break;
            };
            skipped.push((named(done), why));
        }
        let last = self.last().filter(|done| done.is_unanswered());
        Passing {
            looks_up: last.and_then(|done| self.looked_up(done)) == Some(false),
            number: 0,
            skipped,
            next,
            again: false,
            problem: None,
            fixed,
        }
    }

    /// Says why the last change cannot be undone, and offers the newest one that can. `fixed` is
    /// a change that was found not to be undoable as things are, with the reason.
    fn pass(&mut self, connections: &Connections, fixed: Option<(u64, String)>) {
        let mut passing = self.passing(connections, fixed);
        passing.number = self.number();
        let mut sheets = self.sheets.iter_mut();
        // There is one last change, and one question about it.
        let open = sheets.find_map(|sheet| match sheet {
            Sheet::Passing(open) => Some(open),
            _ => None,
        });
        match open {
            Some(open) if passing.says(open) => {}
            Some(open) => {
                passing.again = true;
                **open = passing;
            }
            None => self.open_sheet(Sheet::Passing(Box::new(passing)), false),
        }
    }

    /// Shows what holds now where the last change cannot be undone, when that is not what is
    /// shown any more. Whether it was another thing.
    fn renew(&mut self, connections: &Connections) -> bool {
        let mut sheets = self.sheets.iter().enumerate();
        let open = sheets.find_map(|(at, sheet)| match sheet {
            Sheet::Passing(passing) => Some((at, passing)),
            _ => None,
        });
        let Some((at, shown)) = open else {
            return false;
        };
        let mut now = self.passing(connections, shown.fixed.clone());
        if now.says(shown) {
            return false;
        }
        now.again = true;
        now.number = self.number();
        if let Some(sheet) = self.sheets.get_mut(at) {
            *sheet = Sheet::Passing(Box::new(now));
        }
        true
    }

    /// Leaves the undo that cannot be made as things are, for an earlier one.
    fn go_on(&mut self, connections: &Connections) {
        let Some(Sheet::Differs(differs)) = self.sheets.last() else {
            return;
        };
        if let Some(done) = differs.undoes.clone().filter(|_| self.can_pass(differs)) {
            self.sheets.pop();
            let why = tr!("what is in its place now does not allow it");
            self.pass(connections, Some((done.number, done.way().cannot(&why))));
        }
    }

    /// What the user chose where the last change cannot be undone. A button does what was named
    /// beside it, or nothing.
    fn answer_passing(&mut self, engine: &Reader, connections: &Connections, answer: Answer) {
        if answer == Answer::No {
            self.sheets.pop();
            return;
        }
        if self.renew(connections) {
            return;
        }
        let Some(Sheet::Passing(passing)) = self.sheets.last() else {
            return;
        };
        let next = passing.next.as_ref().filter(|_| !passing.waits());
        let next = next.map(|_| passing.number);
        let last = passing.skipped.first().map(|(last, _)| last.done.clone());
        let last = last.filter(|_| passing.looks_up);
        match (answer, next, last) {
            (Answer::Yes, Some(number), _) => self.undo_as_named(engine, number),
            (Answer::Check, _, Some(last)) => {
                self.sheets.pop();
                // The question named the connection as it is now.
                let now = Self::target(connections, &last.connection, &last.database).ok();
                let mut lost = self.lost.iter_mut();
                let lost = lost.find(|lost| lost.change.step == last.number);
                if let Some(lost) = lost {
                    let number = lost.number;
                    if let Some(now) = now.filter(|now| now.leads_to(&lost.change.target)) {
                        lost.change.target = now;
                    }
                    self.look_up(engine, connections, number);
                } else if let For::Edit(number, _) = last.by {
                    self.check(engine, connections, number);
                }
            }
            _ => {}
        }
    }

    /// Looks up what became of saving an edit.
    fn check(&mut self, engine: &Reader, connections: &Connections, number: u64) {
        // An edit names the connection as it is now, so only where it leads counts.
        let there = Self::leads_there(connections, self.edit(number).map(|edit| &edit.target));
        let Some(edit) = self.edit_mut(number) else {
            return;
        };
        let State::Unknown(entry) = edit.state else {
            return;
        };
        if !there {
            edit.problem = Some(said(edit.target.why_not_read(connections)));
            return;
        }
        let engine = engine.in_tab(edit.tab);
        let check = Check::begin(&engine, (edit.spot(), &edit.target.to), entry);
        edit.state = State::Checking(entry, check);
    }

    /// Whether the connection of `target` leads to where it led then.
    fn leads_there(connections: &Connections, target: Option<&Target>) -> bool {
        target.is_some_and(|target| {
            Self::target(connections, &target.connection, &target.database)
                .is_ok_and(|now| now.leads_to(target))
        })
    }

    /// Undoes `done`, and restores the documents that were `decided` about whatever others wrote.
    fn undo(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        done: &Done,
        decided: Vec<Both>,
    ) {
        if self.is_undoing(done.number) {
            return;
        }
        let known = self.done.contains(done) || self.logged.contains(done);
        let Some(entry) = done.entry().filter(|_| known) else {
            self.is_another(done.way());
            return;
        };
        let view = connections.get(&done.connection);
        let refused = Self::why_not_undone(connections, done);
        let place = view.and_then(|view| {
            let this = DatabaseName::new(&view.project_id, &done.database)?;
            Some((Target::of(view, &done.database), this))
        });
        let (Some((target, this)), None) = (place, &refused) else {
            let why = refused.unwrap_or_default();
            self.say(Status::Danger, format!("{} {why}", done.way().not_done()));
            return;
        };
        let change = Change {
            paths: done.paths.clone(),
            call: sending::undo(&done.connection, &done.database, entry, &decided),
            target,
            this,
            by: For::Alone,
            tab: None,
            diff: None,
            undoes: Some(done.clone()),
            decided,
            of: None,
            all: None,
            left_out: 0,
            step: 0,
        };
        self.send(engine, change, Given::default());
    }

    fn send(&mut self, engine: &Reader, mut change: Change, given: Given) {
        // It is the last change from here on, whatever becomes of it.
        change.step = self.number();
        self.done.push(Done {
            number: change.step,
            connection: change.target.connection.clone(),
            to: Some(Box::new(change.target.to.clone())),
            database: change.target.database.clone(),
            did: change.did(),
            paths: change.paths.clone(),
            stands: Stands::UnderWay,
            log: None,
            undoes: change.undoes.as_ref().map(|undone| undone.number),
            by: change.by,
        });
        let engine = change
            .tab
            .map_or_else(|| engine.clone(), |tab| engine.in_tab(tab));
        let flight = change.call.send(&engine, given, &change.target.to);
        self.sent.push(Sent {
            change,
            flight,
            differing: Vec::new(),
            refused: Vec::new(),
        });
    }

    /// Sends what is typed in the edit `number`; `seen` says what the user was shown of it.
    fn save(&mut self, engine: &Reader, connections: &Connections, number: u64, seen: Seen) {
        if let Some(planned) = self.edit(number).and_then(Edit::planned) {
            self.save_as(engine, connections, number, &planned, seen);
        }
    }

    fn save_as(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        number: u64,
        planned: &Planned,
        seen: Seen,
    ) {
        let Some(target) = self.edit_target_or_say(connections, number) else {
            return;
        };
        let Some(edit) = self.edit(number) else {
            return;
        };
        let this = edit.this();
        let change = Change {
            paths: vec![edit.path().format()],
            call: edit.loaded(&planned.on, &this).save(&planned.edited),
            target,
            by: For::Edit(number, seen),
            tab: Some(edit.tab),
            diff: Some(Rc::new(planned.edited.diff.clone())),
            this,
            undoes: None,
            decided: Vec::new(),
            of: None,
            all: None,
            left_out: 0,
            step: 0,
        };
        let sent = planned.edited.fields.clone();
        self.send_edit(engine, number, change, sent, Some(planned.on.updated));
    }

    /// Sends `change`, which leaves the document of the edit with the fields `sent`, on the
    /// version `on`. The edit is what it was until that has succeeded.
    fn send_edit(
        &mut self,
        engine: &Reader,
        number: u64,
        change: Change,
        sent: Map,
        on: Option<Timestamp>,
    ) {
        if let Some(edit) = self.edit_mut(number) {
            edit.attempts(sent, on);
            self.send(engine, change, Given::default());
        }
    }

    /// Saves each of `edits`, as the user chose before leaving them. Whether every one of them can
    /// be saved: one that cannot keeps them all where they are.
    pub(super) fn save_all(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        edits: &[u64],
    ) -> bool {
        // What is on its way already is only waited for.
        let still = |number: &&u64| !self.edit(**number).is_some_and(Edit::is_saving);
        let edits: Vec<u64> = edits.iter().filter(still).copied().collect();
        let sound = edits.iter().all(|number| {
            self.edit_target_or_say(connections, *number).is_some()
                && self.edit(*number).is_some_and(Edit::can_be_saved)
        });
        if sound {
            for number in &edits {
                self.save(engine, connections, *number, Seen::default());
            }
        }
        sound
    }

    // ----- answering ----------------------------------------------------------------------------

    fn answer(&mut self, engine: &Reader, connections: &Connections, number: u64, answer: Answer) {
        // An answer is to the question that is open, never to one that was.
        let Some(sheet) = self.sheet_mut(number) else {
            return;
        };
        if let Sheet::Making(_) = sheet {
            self.answer_making(engine, connections, number, answer);
            return;
        }
        if let Sheet::Many(_) = sheet {
            self.answer_many(engine, connections, number, answer);
            return;
        }
        if let Sheet::Passing(_) = sheet {
            self.answer_passing(engine, connections, answer);
            return;
        }
        if let Sheet::Replacing(_) = sheet {
            self.answer_replacing(answer);
            return;
        }
        if answer == Answer::Earlier {
            self.go_on(connections);
            return;
        }
        if let (Sheet::Question(question), Answer::Yes) = (&mut *sheet, answer)
            && question.asks == Asks::Project
            && question.typed != question.target.project
        {
            question.wrong = true;
            return;
        }
        if let (Sheet::Meanwhile { edit, .. }, Answer::Take(at, pick)) = (&*sheet, answer) {
            let edit = *edit;
            if let Some(edit) = self.edit_mut(edit) {
                edit.pick(at, pick);
            }
            return;
        }
        if let Sheet::Differs(differs) = &mut *sheet
            && differs.undoes.is_some()
        {
            // The one that is shown is what the button is about.
            differs.decide(if answer == Answer::Yes && differs.all.len() == 1 {
                Answer::RestoreShown
            } else {
                answer
            });
            // While one is left as it is, nothing at all is put back.
            if answer == Answer::Yes && !differs.is_fixed() && differs.undecided() > 0 {
                return;
            }
        }
        if matches!(
            answer,
            Answer::Restore(..) | Answer::RestoreShown | Answer::More
        ) {
            if let Sheet::Differs(differs) = sheet
                && differs.undoes.is_none()
                && answer == Answer::More
            {
                differs.decide(answer);
            }
            return;
        }
        if let (Sheet::Meanwhile { edit, .. }, Answer::Yes) = (&*sheet, answer) {
            let edit = *edit;
            let settled = self.edit(edit).and_then(Edit::meanwhile);
            if settled.is_some_and(|it| it.now.is_some() && !it.is_settled()) {
                return;
            }
        }
        let Some(sheet) = self.sheets.pop() else {
            return;
        };
        let target = match &sheet {
            Sheet::Review(review) => &review.target,
            Sheet::Question(question) => &question.target,
            Sheet::Meanwhile { target, .. } => target,
            Sheet::Differs(differs) => &differs.target,
            Sheet::Making(making) => &making.target,
            Sheet::Many(_) | Sheet::Passing(_) | Sheet::Replacing(_) => return,
        };
        let sends = !matches!(answer, Answer::No | Answer::Discard);
        if sends && !target.holds(connections) {
            // The user agreed to a change of something that is another thing now.
            let said = target.unless_away(
                connections,
                |why| tr!("Nothing was changed. {reason}", reason = why),
                tr!("Nothing was changed: the connection is not what it was when this was asked."),
            );
            self.say(Status::Danger, said);
            if let Sheet::Question(question) = &sheet {
                self.give_back(question.change.by, None);
            }
            return;
        }
        let all = match &sheet {
            Sheet::Question(question) => question.change.all.as_ref(),
            Sheet::Differs(differs) => differs.all_of.as_ref(),
            _ => None,
        };
        if sends && let Some(why) = all.and_then(|all| all.why.clone()) {
            let by = match sheet {
                Sheet::Question(question) => question.change.by,
                _ => For::Alone,
            };
            self.say_not_all(by, why);
            return;
        }
        match sheet {
            Sheet::Review(review) => {
                if answer != Answer::Yes {
                    return;
                }
                // Only what was shown is sent, on the version it was compared with.
                let edit = self.edit(review.edit);
                let planned = if review.merges {
                    edit.and_then(Edit::merging).and_then(Result::ok).flatten()
                } else {
                    edit.and_then(Edit::planned)
                };
                let planned = planned.filter(|planned| planned.edited.diff == *review.diff);
                if let Some(planned) = planned {
                    let seen = Seen {
                        diff: true,
                        lasts: review.lasts.is_some(),
                    };
                    self.save_as(engine, connections, review.edit, &planned, seen);
                } else {
                    self.say_not_saved(&tr!(
                        "The changes are not the ones that were shown. Look at them again."
                    ));
                }
            }
            Sheet::Question(question) => {
                let Question {
                    change,
                    confirm,
                    stated,
                    ..
                } = *question;
                if answer == Answer::Yes {
                    self.send(engine, change, Given::of(confirm, vec![stated]));
                } else {
                    self.give_back(change.by, None);
                }
            }
            Sheet::Meanwhile { edit, target, .. } => {
                self.settle_edit(engine, edit, target, answer);
            }
            Sheet::Differs(differs) => {
                if answer != Answer::Yes || differs.several || differs.is_fixed() {
                    return;
                }
                if let Some(done) = &differs.undoes {
                    self.undo(engine, connections, done, differs.decided());
                    return;
                }
                let new = differs.all.iter().filter_map(|both| {
                    let path = DocumentPath::from_text(&both.path)?;
                    Some((path, both.now.clone()?, false))
                });
                let new: Vec<_> = new.collect();
                if new.is_empty() {
                    return;
                }
                let base = Spot::database(&differs.target.connection, &differs.target.database);
                let change = Change {
                    paths: new.iter().map(|(path, ..)| path.format()).collect(),
                    call: sending::delete(&base, &differs.this, &new),
                    target: differs.target,
                    this: differs.this,
                    by: For::Alone,
                    tab: differs.tab,
                    diff: None,
                    undoes: None,
                    decided: Vec::new(),
                    of: differs.of,
                    all: differs.all_of,
                    left_out: differs.left_out,
                    step: 0,
                };
                self.send(engine, change, Given::default());
            }
            Sheet::Making(_) | Sheet::Many(_) | Sheet::Replacing(_) | Sheet::Passing(_) => {}
        }
    }

    /// What the user chose for a document that changed while it was edited (FS-088).
    fn settle_edit(&mut self, engine: &Reader, number: u64, target: Target, answer: Answer) {
        if answer == Answer::Discard {
            self.edits.retain(|edit| edit.number != number);
            return;
        }
        if answer == Answer::Yes
            && let Some(merged) = self.edit(number).and_then(Edit::merging)
        {
            // What is merged is looked at before it is sent, as any other edit is.
            match merged {
                Ok(Some(planned)) => self.show_review(number, target, &planned, true),
                Ok(None) => {
                    // Nothing of the user's is left to save.
                    self.edits.retain(|edit| edit.number != number);
                    self.say(
                        Status::Info,
                        tr!("Nothing had to be saved: the document holds what you chose already."),
                    );
                }
                Err(why) => {
                    if let Some(edit) = self.edit_mut(number) {
                        edit.problem = Some(said(tr!(
                            "Your changes do not fit the document as it is now. {reason}",
                            reason = why
                        )));
                    }
                }
            }
            return;
        }
        let Some(edit) = self.edit(number) else {
            return;
        };
        let Some(meanwhile) = edit.meanwhile() else {
            return;
        };
        let Some(mine) = edit.verdict().fields.clone() else {
            return;
        };
        let this = edit.this();
        let (call, before) = match (answer, &meanwhile.now) {
            (Answer::Overwrite, Some(now)) => (edit.loaded(now, &this).overwrite(&mine), Some(now)),
            (Answer::Yes, None) => {
                let call = sending::create(edit.path(), edit.spot(), &this, mine.clone());
                (call, None)
            }
            _ => return,
        };
        let diff = diff_fields(before.map(|now| &now.fields), Some(&mine));
        let on = before.map(|now| now.updated);
        let change = Change {
            paths: vec![edit.path().format()],
            call,
            target,
            this,
            by: For::Edit(number, Seen::default()),
            tab: Some(edit.tab),
            diff: Some(Rc::new(diff)),
            undoes: None,
            decided: Vec::new(),
            of: None,
            all: None,
            left_out: 0,
            step: 0,
        };
        self.send_edit(engine, number, change, mine, on);
    }

    fn answer_making(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        number: u64,
        answer: Answer,
    ) {
        let Some(making) = self.making_mut(number) else {
            return;
        };
        let change = match answer {
            // What is under way is waited for.
            Answer::No if making.is_sending() => return,
            Answer::No if making.leaving => {
                making.leaving = false;
                return;
            }
            Answer::No if making.holds_typed() => {
                making.leaving = true;
                return;
            }
            Answer::No | Answer::Discard => {
                if !making.is_sending() {
                    self.sheets.pop();
                }
                return;
            }
            Answer::NewId => {
                if making.is_open() {
                    making.replaces.clone_from(&making.id);
                    making.ids = Some(generate(engine));
                }
                return;
            }
            Answer::Check => {
                if let (Step3::Unknown(entry), Some(spot)) = (&making.state, making.sent.clone()) {
                    if !making.target.holds(connections) {
                        making.problem = Some(said(making.target.why_not_read(connections)));
                        return;
                    }
                    let entry = *entry;
                    let engine = engine.in_tab(making.tab);
                    let check = Check::begin(&engine, (&spot, &making.target.to), entry);
                    making.state = Step3::Checking(entry, check);
                }
                return;
            }
            Answer::Yes => {
                if !making.is_open() || making.leaving {
                    return;
                }
                let name = making.collection.as_deref().map(check_id);
                making.wrong_collection = name.and_then(Result::err).map(collection_words);
                making.wrong_id = check_id(&making.id).err().map(id_words);
                if making.wrong_collection.is_some() || making.wrong_id.is_some() {
                    return;
                }
                if !making.target.holds(connections) {
                    making.problem = Some(said(making.target.unless_away(
                        connections,
                        |why| tr!("Nothing was created. {why}", why = why),
                        tr!(
                            "Nothing was created: the connection is not what it was when this was \
                             opened. Close this and begin again."
                        ),
                    )));
                    return;
                }
                let within = making.where_created();
                let spot = within.below(&making.id);
                let Some(path) = path_of(&spot) else {
                    return;
                };
                let call = match &making.holds {
                    Holds::CopyOf(of) => sending::duplicate(of, &making.id),
                    Holds::Typed(drafts) => {
                        let verdict = drafts.borrow().verdict();
                        let Some(fields) =
                            verdict.fields.clone().filter(|_| verdict.fault.is_none())
                        else {
                            return;
                        };
                        sending::create(&path, &within, &making.this, fields)
                    }
                };
                making.state = Step3::Sending;
                // An ID that is still on its way is not the one that was sent.
                making.ids = None;
                making.sent = Some(spot);
                making.problem = None;
                making.exists = None;
                Change {
                    paths: vec![path.format()],
                    call,
                    target: making.target.clone(),
                    this: making.this.clone(),
                    by: For::Making(making.number),
                    tab: Some(making.tab),
                    diff: None,
                    undoes: None,
                    decided: Vec::new(),
                    of: None,
                    all: None,
                    left_out: 0,
                    step: 0,
                }
            }
            Answer::Take(..)
            | Answer::Overwrite
            | Answer::Restore(..)
            | Answer::RestoreShown
            | Answer::Earlier
            | Answer::Change(_)
            | Answer::ReadWhole
            | Answer::More => return,
        };
        self.send(engine, change, Given::default());
    }

    fn making_of(&mut self, number: u64) -> Option<&mut Making> {
        self.sheets.iter_mut().find_map(|sheet| match sheet {
            Sheet::Making(making) if making.number == number => Some(&mut **making),
            _ => None,
        })
    }

    /// Lets who asked for a change go on where they were, with why it was not made.
    fn give_back(&mut self, by: For, problem: Option<ErrorReport>) {
        match by {
            For::Edit(number, _) => {
                let Some(edit) = self.edit_mut(number) else {
                    return;
                };
                // Its editor need not be open, since nothing was typed there.
                let away = problem.clone().filter(|_| edit.is_pasted());
                edit.not_saved(problem);
                if let Some(report) = away {
                    let kept = tr!("What was pasted is kept in the editor of the document.");
                    let text = format!("{} {} {kept}", report.message, report.next_step);
                    self.say(Status::Danger, text);
                }
            }
            For::Making(number) => {
                if let Some(making) = self.making_of(number) {
                    making.state = Step3::Open;
                    making.problem = problem;
                }
            }
            For::Many(number, _) => {
                if let Some(many) = self.many_of(number) {
                    many.not_made(problem);
                }
            }
            For::Alone => {
                if let Some(report) = problem {
                    let text = format!("{} {}", report.message, report.next_step);
                    self.say(Status::Danger, text.trim().to_owned());
                }
            }
        }
    }

    // ----- following ----------------------------------------------------------------------------

    /// Takes in what became of what was sent and read. Whether a request ended.
    pub(super) fn follow(&mut self, engine: &Reader, connections: &Connections) -> bool {
        let mut ended = self.follow_openings();
        ended |= self.follow_checks(engine, connections);
        ended |= self.follow_making(engine, connections);
        ended |= self.follow_many(engine, connections);
        ended |= self.follow_looks();
        for mut sent in std::mem::take(&mut self.sent) {
            let result = loop {
                match sent.flight.step() {
                    None => break None,
                    Some(Step::Part(part)) => match said_in(&part, &sent.change.this) {
                        Some(Said::Differing(both)) => sent.differing.extend(both),
                        Some(Said::Refused(fields)) => sent.refused.extend(fields),
                        None => {}
                    },
                    Some(Step::Ended(result)) => break Some(result),
                }
            };
            match result {
                None => self.sent.push(sent),
                Some(result) => {
                    ended = true;
                    match result {
                        Ok(made) => self.made(sent.change, &made),
                        Err(error) => self.refused(engine, connections, sent, &error),
                    }
                }
            }
        }
        let mut found = Vec::new();
        self.reading.retain_mut(|(what, running)| {
            let Some(result) = running.ended() else {
                return true;
            };
            found.push((what.clone(), result));
            false
        });
        for (what, result) in found {
            let Touched {
                spot,
                to,
                this,
                path,
            } = what;
            ended = true;
            let now = result.map(|output| (version_in(&output, &this), output.gone_at));
            let now = if let Ok((Ok(now), gone)) = now {
                now.map_or_else(|| Now::Gone(check::time_of(gone.as_ref())), Now::Is)
            } else {
                self.say(
                    Status::Warning,
                    tr!("The change was made, but a document could not be read again. Refresh to see it."),
                );
                Now::Unread
            };
            self.landed.push(Landed {
                spot,
                to,
                this,
                path,
                now,
            });
        }
        while self.reading.len() < READ_AGAIN_AT_A_TIME
            && let Some(what) = self.to_read.pop_front()
        {
            let running = get(engine, &what.spot);
            self.reading.push((what, running));
        }
        self.forget_oldest();
        let undone: Vec<u64> = self.undone_now().map(|done| done.number).collect();
        self.logged.retain(|done| undone.contains(&done.number));
        self.follow_log(engine);
        self.renew(connections);
        self.undo_when_heard(engine, connections);
        ended
    }

    /// Lets go of the oldest changes beyond what is kept. One that is under way is no such one.
    fn forget_oldest(&mut self) {
        let settled = self.at_hand().filter(|done| !done.is_under_way());
        let mut over = settled.count().saturating_sub(KEPT_CHANGES);
        self.done.retain(|done| {
            let goes = over > 0 && !done.is_under_way();
            let counts = goes && done.stands != Stands::NotMade;
            over = over.saturating_sub(usize::from(counts));
            !goes
        });
    }

    /// Reads a document again that a change touched, since what it holds now is not known here.
    pub(super) fn read_again(&mut self, what: Touched) {
        self.to_read.push_back(what);
    }

    /// The connection `id` leads to `now`, and led elsewhere. What was being read of the documents
    /// of before is let go of. What is typed stays, though it is of no document that there is now;
    /// a question that is open stays too, and nothing is sent when it is answered.
    pub(super) fn leads_elsewhere(&mut self, id: &str, now: &LeadsTo) {
        self.opening.retain(|it| it.spot.connection != id);
        self.to_read.retain(|it| it.spot.connection != id);
        self.reading.retain(|(it, _)| it.spot.connection != id);
        self.edits
            .retain(|edit| edit.spot().connection != id || edit.is_unsaved());
        let edits = self.edits.iter_mut();
        for edit in edits.filter(|edit| edit.spot().connection == id) {
            edit.compare(now);
        }
        self.drop_orphans();
    }

    fn follow_openings(&mut self) -> bool {
        let mut opened = Vec::new();
        self.opening.retain_mut(|opening| {
            let Some(result) = opening.running.ended() else {
                return true;
            };
            opened.push((
                opening.target.clone(),
                opening.spot.clone(),
                (opening.tab, opening.home.clone()),
                opening.this.clone(),
                opening.edition,
                result,
            ));
            false
        });
        let ended = !opened.is_empty();
        for (target, spot, home, this, edition, result) in opened {
            let what = tr!("The document was not opened for editing.");
            match result.map(|output| version_in(&output, &this)) {
                Ok(Ok(Some(version))) => {
                    if let Some(path) = path_of(&spot) {
                        let number = self.number();
                        let edit =
                            Edit::new(number, target, (spot, path), home, version, this, edition);
                        self.edits.push(edit);
                    }
                }
                Ok(Ok(None)) => self.say(
                    Status::Warning,
                    tr!("The document is not there any more. Refresh to see what is."),
                ),
                Ok(Err(())) => self.say(
                    Status::Danger,
                    tr!("The document arrived in a form this version cannot read."),
                ),
                Err(error) => {
                    let report = words::refusal(&error, &what, words::Sought::Document);
                    let text = format!("{} {}", report.message, report.next_step);
                    self.say(Status::Danger, text);
                }
            }
        }
        ended
    }

    fn land(&mut self, target: &Target, this: &DatabaseName, path: &str, now: Now) {
        if let Some(document) = DocumentPath::from_text(path) {
            self.landed.push(Landed {
                spot: Spot::database(&target.connection, &target.database).at(path),
                to: target.to.clone(),
                this: this.clone(),
                path: document,
                now,
            });
        }
    }

    /// Takes in what was looked up of saves without an answer (JOB-260). Nothing is taken for one
    /// whose connection leads elsewhere by now, and nothing more is read of it (LOC-041).
    fn follow_checks(&mut self, engine: &Reader, connections: &Connections) -> bool {
        let mut checked = Vec::new();
        let mut left = false;
        for edit in &mut self.edits {
            let State::Checking(entry, _) = &edit.state else {
                continue;
            };
            if !Self::leads_there(connections, Some(&edit.target)) {
                edit.state = State::Unknown(*entry);
                edit.problem = Some(said(edit.target.why_not_read(connections)));
                left = true;
                continue;
            }
            let (spot, this) = (edit.spot().clone(), edit.this());
            let engine = engine.in_tab(edit.tab);
            if let State::Checking(entry, check) = &mut edit.state
                && let Some(result) = check.ended(&engine, (&spot, &edit.target.to), &this)
            {
                let entry = *entry;
                edit.state = State::Unknown(entry);
                checked.push((edit.number, entry, result));
            }
        }
        let ended = left || !checked.is_empty();
        for (number, entry, result) in checked {
            let step = self.awaited(entry, |by| matches!(by, For::Edit(it, _) if it == number));
            let Some(edit) = self.edit_mut(number) else {
                continue;
            };
            let Checked {
                told,
                now,
                gone,
                output,
            } = match result {
                Ok(checked) => checked,
                Err(error) => {
                    if let Some(error) = error {
                        let what = tr!("It is still not known whether the document was saved.");
                        edit.problem = Some(check::failed(&error, &what));
                    }
                    continue;
                }
            };
            let this = edit.this();
            let to = edit.target.to.clone();
            let (spot, path) = (edit.spot().clone(), edit.path().clone());
            let made = match told {
                Told::Made => Some(true),
                Told::NotMade => Some(false),
                Told::Neither => None,
                Told::Nothing => edit.arrived(now.as_ref()),
            };
            match made {
                Some(true) if edit.holds(now.as_ref()) => {
                    let text = tr!("The document was saved: it holds your changes.");
                    self.edits.retain(|edit| edit.number != number);
                    self.found_made(step, output.as_ref(), text);
                }
                // What was typed is not there any more, and stays here.
                Some(true) => {
                    edit.changed_to(now.clone(), made);
                    let text = edit.meanwhile().map(Meanwhile::words).unwrap_or_default();
                    self.found_made(step, output.as_ref(), text);
                }
                Some(false) if edit.is_as_opened(now.as_ref()) => {
                    let text = tr!(
                        "The document was not saved: it is as it was before. Your changes are \
                         here, and can be saved again."
                    );
                    edit.not_saved(Some(said(check::with_unkept(text, output.as_ref()))));
                }
                // Others changed it since.
                Some(false) | None => {
                    edit.changed_to(now.clone(), made);
                    let more = output.as_ref();
                    let more = more.and_then(|it| check::unkept(it.open, it.code.as_deref()));
                    if let Some(more) = more {
                        self.say(Status::Warning, more);
                    }
                }
            }
            if let Some(step) = step.filter(|_| made != Some(true)) {
                self.learn(step, made, output.as_ref());
            }
            self.landed.push(Landed {
                spot,
                to,
                this,
                path,
                now: now.map_or(Now::Gone(gone), Now::Is),
            });
        }
        ended
    }

    fn follow_many(&mut self, engine: &Reader, connections: &Connections) -> bool {
        let mut read = false;
        for sheet in &mut self.sheets {
            if let Sheet::Many(many) = sheet {
                let engine = engine.in_tab(many.tab);
                // Each further group of reads goes where the dialog says, or not at all.
                if many.is_reading() && !many.target.holds(connections) {
                    many.stop_reading(said(many.target.why_not_read(connections)));
                }
                read |= many.follow(&engine);
            }
        }
        read
    }

    fn follow_making(&mut self, engine: &Reader, connections: &Connections) -> bool {
        let mut found = None;
        let mut left = false;
        for sheet in &mut self.sheets {
            let Sheet::Making(making) = sheet else {
                continue;
            };
            if let Some(result) = making.ids.as_mut().and_then(Running::ended) {
                making.ids = None;
                // An ID that was typed meanwhile stays.
                let untouched = making.id == making.replaces;
                if let (Ok(Some(id)), true) = (result.map(|output| output.value), untouched) {
                    making.set_id(id.clone());
                    making.offered = Some(id);
                }
            }
            let Some(spot) = making.sent.clone() else {
                continue;
            };
            if let Step3::Checking(entry, _) = &making.state
                && !Self::leads_there(connections, Some(&making.target))
            {
                making.state = Step3::Unknown(*entry);
                making.problem = Some(said(making.target.why_not_read(connections)));
                left = true;
                continue;
            }
            let engine = engine.in_tab(making.tab);
            if let Step3::Checking(entry, check) = &mut making.state
                && let Some(result) = check.ended(&engine, (&spot, &making.target.to), &making.this)
            {
                let entry = *entry;
                making.state = Step3::Unknown(entry);
                found = Some((making.number, entry, spot, result));
            }
        }
        let Some((number, entry, spot, result)) = found else {
            return left;
        };
        let step = self.awaited(entry, |by| by == For::Making(number));
        let Some(making) = self.making_of(number) else {
            return true;
        };
        let Checked {
            told,
            now,
            gone,
            output,
        } = match result {
            Ok(checked) => checked,
            Err(error) => {
                if let Some(error) = error {
                    let what = tr!("It is still not known whether the document was created.");
                    making.problem = Some(check::failed(&error, &what));
                }
                return true;
            }
        };
        let mine = match &making.holds {
            Holds::Typed(drafts) => drafts.borrow().verdict().fields.clone(),
            Holds::CopyOf(_) => None,
        };
        let made = match (told, &now) {
            (Told::Made, _) => Some(true),
            (Told::NotMade, _) | (Told::Nothing, None) => Some(false),
            (Told::Nothing, Some(now)) => {
                let same = |mine: &Map| HashRule::CURRENT.same_fields(mine, &now.fields);
                mine.as_ref().is_some_and(same).then_some(true)
            }
            (Told::Neither, _) => None,
        };
        let (this, to) = (making.this.clone(), making.target.to.clone());
        match (made, &now) {
            (Some(true), _) => {
                self.sheets.retain(|sheet| sheet.number() != number);
                let text = tr!("The document was created.");
                self.found_made(step, output.as_ref(), text);
            }
            (_, Some(_)) => {
                making.state = Step3::Open;
                let text = may_be_yours();
                making.problem = Some(said(check::with_unkept(text, output.as_ref())));
                making.exists = Some(spot.clone());
            }
            (_, None) => {
                making.state = Step3::Open;
                let text = if made.is_some() {
                    tr!(
                        "The document was not created. What you entered is here, and can be sent \
                         again."
                    )
                } else {
                    tr!(
                        "There is no document with this ID now, and it is not known whether yours \
                         was created. What you entered is here, and can be sent again."
                    )
                };
                making.problem = Some(said(check::with_unkept(text, output.as_ref())));
            }
        }
        if let Some(step) = step.filter(|_| made != Some(true)) {
            self.learn(step, made, output.as_ref());
        }
        if let Some(path) = path_of(&spot) {
            self.landed.push(Landed {
                spot,
                to,
                this,
                path,
                now: now.map_or(Now::Gone(gone), Now::Is),
            });
        }
        true
    }

    /// Says `text` of a change that was found to have been made. It can be undone from there where
    /// the entry of `output` can be, once it stands among the changes that are at hand.
    fn found_made(&mut self, step: Option<u64>, output: Option<&LookUpOutput>, text: String) {
        if let Some(step) = step {
            self.learn(step, Some(true), output);
        }
        let done = step.and_then(|step| self.done_mut(step)).cloned();
        let Some(done) = done else {
            let text = tr!(
                one: "{what} It cannot be undone from here: only the newest change is kept \
                      at hand for that.",
                other: "{what} It cannot be undone from here: only the newest {count} changes \
                        are kept at hand for that.",
                count = KEPT_CHANGES,
                what = text
            );
            self.news.push(News {
                status: Status::Success,
                text,
                offer: Some(Next::Activity),
                undoes: false,
            });
            return;
        };
        if let Stands::Lasts(reason) = &done.stands {
            let text = tr!(
                "{what} It cannot be undone from here: {reason}.",
                what = text,
                reason = reason.as_str()
            );
            // That the entry is gone is the reason already.
            let kept = output.filter(|output| output.change.is_some());
            self.say(Status::Success, check::with_unkept(text, kept));
            return;
        }
        self.news.push(News {
            status: Status::Success,
            text: check::with_unkept(text, output),
            offer: Some(Next::Undo(done)),
            undoes: false,
        });
    }

    /// Asks the log what became of a change, through the connection that was shown or not at all.
    fn look_up(&mut self, engine: &Reader, connections: &Connections, number: u64) {
        let Some(at) = self.lost.iter().position(|lost| lost.number == number) else {
            return;
        };
        let mut lost = self.lost.remove(at);
        let target = &lost.change.target;
        if !target.holds(connections) {
            let now = Self::target(connections, &target.connection, &target.database).ok();
            let still = tr!("It is still not known what became of the change.");
            let text = match now.filter(|now| now.leads_to(target)) {
                Some(now) => {
                    lost.change.target = now;
                    tr!(
                        "Nothing was read: the connection was changed since. Look at it, then look \
                         the change up again."
                    )
                }
                None => target.why_not_read(connections),
            };
            let text = format!("{text} {still}");
            self.lose(lost.change, lost.entry, text);
            return;
        }
        let base = Spot::database(&target.connection, &target.database);
        let count = lost.change.paths.len();
        let running = check::ask(engine, (&base, &target.to), lost.entry, count);
        self.looks.push(Look { lost, running });
    }

    /// Takes in what the log found out of changes (JOB-260).
    fn follow_looks(&mut self) -> bool {
        let mut ended = false;
        for mut look in std::mem::take(&mut self.looks) {
            let Some(result) = look.running.ended() else {
                self.looks.push(look);
                continue;
            };
            ended = true;
            match result {
                Ok(output) => self.found_out(look.lost.change, &output),
                Err(error) => {
                    let Lost { change, entry, .. } = look.lost;
                    let report = check::failed(&error, &tr!("The documents could not be read."));
                    let why = format!("{} {}", report.message, report.next_step);
                    let text = tr!("It is still not known. {reason}", reason = why);
                    // A connection that leads elsewhere can lead back.
                    let never =
                        check::never(&error).filter(|_| error.code() != undo::UNDO_TARGET_CHANGED);
                    if let Some(reason) = never {
                        self.lasts(change.step, reason);
                        self.say(Status::Danger, text);
                    } else {
                        self.lose(change, entry, text);
                    }
                }
            }
        }
        ended
    }

    fn found_out(&mut self, change: Change, output: &LookUpOutput) {
        let way = change.way();
        let Change {
            target,
            this,
            paths,
            step,
            by,
            ..
        } = change;
        let gone = check::time_of(output.gone_at.as_ref());
        for document in &output.documents {
            let now = check::version_of(document, &this);
            let now = now.map_or(Now::Read, |now| now.map_or(Now::Gone(gone), Now::Is));
            self.land(&target, &this, &document.path, now);
        }
        if output.documents.is_empty() {
            for path in &paths {
                self.land(&target, &this, path, Now::Read);
            }
        }
        let count = paths.len();
        if output.made == Some(true) {
            let text = match (way, by) {
                (Some(way), _) => way.done(),
                (None, For::Edit(..)) => tr!("The document was saved."),
                (None, For::Making(_)) => tr!("The document was created."),
                (None, For::Many(..)) => tr!(
                    one: "{count} document was changed.",
                    other: "{count} documents were changed.",
                    count = count
                ),
                (None, _) => tr!(
                    one: "{count} document was deleted.",
                    other: "{count} documents were deleted.",
                    count = count
                ),
            };
            self.found_made(Some(step), Some(output), text);
            return;
        }
        self.learn(step, output.made, Some(output));
        let (status, text) = match (way, output.made) {
            (Some(way), _) => (Status::Info, way.looked_up()),
            (None, Some(_)) if matches!(by, For::Edit(..)) => (
                Status::Info,
                tr!("Nothing was saved when it was looked up: the document is as it was."),
            ),
            (None, Some(_)) if matches!(by, For::Making(_)) => (
                Status::Info,
                tr!("Nothing was created when it was looked up: the document is not there."),
            ),
            (None, Some(_)) if matches!(by, For::Many(..)) => (
                Status::Info,
                tr!("Nothing was changed when it was looked up: the documents are as they were."),
            ),
            (None, Some(_)) => (
                Status::Info,
                tr!("Nothing was deleted when it was looked up: the documents are there."),
            ),
            (None, None) => {
                self.say(Status::Warning, Found::of(output).words());
                return;
            }
        };
        self.say(status, check::with_unkept(text, Some(output)));
    }

    /// Says `text` of a change without an answer, which can be looked up.
    fn lose(&mut self, change: Change, entry: u64, text: String) {
        let number = self.number();
        let undoes = change.undoes.is_some();
        self.lost.push(Lost {
            number,
            entry,
            change,
        });
        self.news.push(News {
            status: Status::Danger,
            text,
            offer: Some(Next::LookUp(number)),
            undoes,
        });
    }

    /// A change was made: every view shows it, and it can be undone.
    fn made(&mut self, change: Change, made: &Made) {
        let way = change.way();
        let Change {
            call,
            paths,
            target,
            this,
            by,
            undoes,
            step,
            ..
        } = change;
        let output = &made.change;
        for written in &output.documents {
            // What is being read of it since an earlier change is what it was.
            let at = Spot::database(&target.connection, &target.database).at(&written.path);
            self.reading.retain(|(it, _)| it.spot != at);
            self.to_read.retain(|it| it.spot != at);
            let time = written.update_time.as_deref();
            let time = time.map(Timestamp::parse_rfc3339);
            let now = match (time, &call) {
                // It is another version by now, whose time this change does not know.
                _ if written.read_again => Now::Read,
                (None, _) => {
                    let gone = check::time_of(written.gone_at.as_ref());
                    Now::Gone(gone.or_else(|| call.deleted(&written.path)))
                }
                (Some(Ok(updated)), Call::Create(_, fields)) => Now::Is(Version {
                    fields: fields.clone(),
                    // The result of a write does not say it (FS-205).
                    created: None,
                    updated,
                }),
                (Some(Ok(updated)), Call::Update(_, fields, created)) => Now::Is(Version {
                    fields: fields.clone(),
                    created: *created,
                    updated,
                }),
                (Some(Ok(updated)), Call::UpdateMany(_, after)) => {
                    let after = after.iter().find(|after| after.path == written.path);
                    after.map_or(Now::Read, |after| {
                        Now::Is(Version {
                            fields: after.fields.clone(),
                            created: after.on.created,
                            updated,
                        })
                    })
                }
                _ => Now::Read,
            };
            self.land(&target, &this, &written.path, now);
        }
        match by {
            For::Edit(number, _) => self.edits.retain(|edit| edit.number != number),
            For::Making(number) | For::Many(number, _) => {
                self.sheets.retain(|sheet| sheet.number() != number);
            }
            For::Alone => {}
        }
        // What could be read into the views goes with the documents that were deleted, and an
        // editor in which nothing was typed holds what a changed document was.
        if matches!(
            call,
            Call::Delete(_) | Call::DeleteSelected(_) | Call::UpdateMany(..)
        ) {
            let gone = &paths;
            self.edits.retain(|edit| {
                let spot = edit.spot();
                !(spot.connection == target.connection
                    && spot.database == target.database
                    && !edit.is_unsaved()
                    && gone.iter().any(|path| spot.path() == Some(path)))
            });
        }
        let count = output.changed;
        let mut text = match &call {
            Call::Create(..) => tr!("The document was created."),
            Call::Duplicate(_) if made.below => {
                tr!("The document was duplicated. The collections below it were not copied.")
            }
            Call::Duplicate(_) => tr!("The document was duplicated."),
            Call::Update(..) => tr!("The document was saved."),
            Call::Delete(_) if made.below => {
                tr!("The document was deleted. The collections below it stay.")
            }
            Call::Delete(_) => tr!("The document was deleted."),
            Call::DeleteSelected(_) => tr!(
                one: "{count} document was deleted.",
                other: "{count} documents were deleted.",
                count = count
            ),
            Call::UpdateMany(..) => {
                let changed = tr!(
                    one: "{count} document was changed.",
                    other: "{count} documents were changed.",
                    count = count
                );
                if output.skipped == 0 {
                    changed
                } else {
                    let left = tr!(
                        one: "{count} was left as it is.",
                        other: "{count} were left as they are.",
                        count = output.skipped
                    );
                    format!("{changed} {left}")
                }
            }
            Call::Undo(_) if made.nothing => way.unwrap_or(Way::Undo).was_done(),
            Call::Undo(_) => way.unwrap_or(Way::Undo).done(),
        };
        if let Some(undone) = &undoes {
            self.forget(undone.number);
        }
        let lasts =
            (!output.undoable).then(|| reason_words(output.not_undoable.unwrap_or_default()));
        let paths: Vec<String> = output.documents.iter().map(|it| it.path.clone()).collect();
        let done = self.done_mut(step).map(|done| {
            if !paths.is_empty() {
                done.paths = paths;
            }
            done.log = output.entry;
            done.stands = match (output.entry, &lasts) {
                (Some(entry), None) => Stands::Entry(entry),
                (Some(_), Some(reason)) => Stands::Lasts(reason.clone()),
                // Nothing was sent: it was as it should be before.
                (None, _) => Stands::Lasts(tr!("there was nothing left to do")),
            };
            done.clone()
        });
        let done = done.filter(|_| output.entry.is_some());
        if let (Some(reason), Some(done)) = (lasts, &done) {
            text = format!("{text} {}", done.way().cannot(&reason));
        }
        let done = done.filter(|done| done.entry().is_some());
        self.news.push(News {
            status: Status::Success,
            text,
            offer: done.map(Next::Undo),
            undoes: undoes.is_some(),
        });
    }

    /// A change was not made, or is not known to be.
    fn refused(&mut self, engine: &Reader, connections: &Connections, sent: Sent, error: &Error) {
        let Sent {
            change,
            differing,
            refused,
            ..
        } = sent;
        // No answer came, and the documents were read since: they are neither as before nor as the
        // change would have left them (JOB-260).
        let unsure = error.fact(wire!("settled")) == Some(FactValue::Flag(true));
        let unknown = error.code() == OUTCOME_UNKNOWN || (unsure && differing.is_empty());
        if unknown || unsure {
            if let Some(done) = self.done_mut(change.step) {
                done.stands = Stands::Unanswered;
                done.log = Some(entry_named(error));
            }
            // The documents were not told apart when they were read: looking it up does that. An undo
            // is not waited for, since the change that it was to undo can be undone again.
            if !unknown && change.undoes.is_some() {
                self.learn(change.step, None, None);
            } else if !unknown {
                let lost = Lost {
                    number: self.number(),
                    entry: entry_named(error),
                    change: change.clone(),
                };
                self.lost.push(lost);
            }
        } else {
            self.forget(change.step);
        }
        if error.code() == CONFIRMATION_REQUIRED {
            self.asked(engine, change, error);
            return;
        }
        // What the documents are now came with the refusal, and costs no other read.
        for both in &differing {
            let now = both.now.clone().map_or(Now::Gone(both.gone), Now::Is);
            self.land(&change.target, &change.this, &both.path, now);
        }
        let code = error.code();
        if unknown {
            self.unknown(change, error);
            return;
        }
        let never = [
            undo::NOT_UNDOABLE,
            undo::ENTRY_NOT_FOUND,
            undo::UNDO_TARGET_CHANGED,
            undo::UNDO_SNAPSHOT_MISMATCH,
        ];
        if let Some(done) = change.undoes.as_ref()
            && never.contains(&code)
        {
            // It stays the last change: getting to an earlier one takes a step of its own.
            let reason = if code == undo::NOT_UNDOABLE || code == undo::ENTRY_NOT_FOUND {
                tr!("what it needs is not kept any more, or it was done already")
            } else if code == undo::UNDO_TARGET_CHANGED {
                tr!("the connection does not reach what it reached when it was made")
            } else {
                tr!("the version that was kept is not the one of this change")
            };
            self.lasts(done.number, reason);
        }
        if code == undo::UNDO_CONFLICT
            && let Some(done) = &change.undoes
            && !differing.is_empty()
        {
            let done = done.clone();
            let restores = differing.iter();
            let restores = restores.map(|both| both.decision == Decision::Current);
            // What is not listed is in the version that was decided on, and is not asked again.
            let listed = |both: &Both| differing.iter().any(|it| it.path == both.path);
            let kept = change.decided.into_iter().filter(|both| !listed(both));
            let sheet = Sheet::Differs(Box::new(Differs {
                number: self.number(),
                target: change.target,
                kept: kept.collect(),
                restores: restores.collect(),
                shown: COMPARED_DOCUMENTS.min(differing.len()),
                all: differing,
                this: change.this,
                undoes: Some(done),
                several: false,
                field: None,
                unsure,
                tab: None,
                of: None,
                all_of: None,
                left_out: change.left_out,
            }));
            self.open_sheet(sheet, false);
            return;
        }
        match change.by {
            // What was shown is not what there is any more: it is begun again on what is read anew.
            For::Many(number, doing) if !differing.is_empty() => {
                self.sheets.retain(|sheet| sheet.number() != number);
                let sheet = Sheet::Differs(Box::new(Differs {
                    number: self.number(),
                    target: change.target,
                    several: true,
                    field: Some(doing),
                    unsure,
                    restores: Vec::new(),
                    kept: Vec::new(),
                    shown: COMPARED_DOCUMENTS.min(differing.len()),
                    all: differing,
                    this: change.this,
                    undoes: None,
                    tab: change.tab,
                    of: change.of,
                    all_of: None,
                    left_out: change.left_out,
                }));
                self.open_sheet(sheet, false);
            }
            For::Edit(number, _)
                if (code == DOCUMENT_CHANGED || code == DOCUMENT_EXISTS)
                    && !differing.is_empty() =>
            {
                let now = differing.into_iter().next().and_then(|both| both.now);
                if let Some(edit) = self.edit_mut(number) {
                    edit.changed_to(now, (!unsure).then_some(false));
                    let _ = connections;
                    let sheet = Sheet::Meanwhile {
                        number: self.number(),
                        edit: number,
                        target: change.target,
                    };
                    self.open_sheet(sheet, false);
                }
            }
            For::Making(number) if code == DOCUMENT_EXISTS => {
                if let Some(making) = self.making_of(number) {
                    making.state = Step3::Open;
                    if unsure {
                        making.problem = Some(said(may_be_yours()));
                    } else {
                        making.wrong_id = Some(tr!("A document with this ID exists already."));
                    }
                    making.exists.clone_from(&making.sent);
                }
            }
            For::Alone if code == DOCUMENT_DELETED => {
                for path in change.paths.clone() {
                    // The version that was to be deleted was not there any more.
                    let gone = Now::Gone(change.call.deleted(&path));
                    self.land(&change.target, &change.this, &path, gone);
                }
                self.say(
                    Status::Info,
                    tr!("The document had been deleted already, by someone else."),
                );
            }
            For::Alone if code == DOCUMENT_CHANGED && !differing.is_empty() => {
                if !unsure && self.is_not_all(&change) {
                    return;
                }
                let sheet = Sheet::Differs(Box::new(Differs {
                    number: self.number(),
                    target: change.target,
                    several: matches!(change.call, Call::DeleteSelected(_)),
                    field: None,
                    unsure,
                    restores: Vec::new(),
                    kept: Vec::new(),
                    shown: COMPARED_DOCUMENTS.min(differing.len()),
                    all: differing,
                    this: change.this,
                    undoes: None,
                    tab: change.tab,
                    of: change.of,
                    all_of: change.all,
                    left_out: change.left_out,
                }));
                self.open_sheet(sheet, false);
            }
            by => {
                let report = why(&change, error, &refused);
                self.give_back(by, Some(report));
                if let Some(news) = self.news.last_mut().filter(|_| change.undoes.is_some()) {
                    news.undoes = true;
                }
            }
        }
    }

    fn unknown(&mut self, change: Change, error: &Error) {
        let next = tr!(
            "No answer came, so it may have been made or not. Nothing is sent again by itself."
        );
        let entry = entry_named(error);
        match change.by {
            For::Edit(number, _) => {
                if let Some(edit) = self.edit_mut(number) {
                    let mut report = report(
                        error,
                        &tr!("It is not known whether the document was saved."),
                    );
                    report.next_step = next;
                    edit.state = State::Unknown(entry);
                    edit.problem = Some(report);
                }
            }
            For::Making(number) => {
                if let Some(making) = self.making_of(number) {
                    let mut report = report(
                        error,
                        &tr!("It is not known whether the document was created."),
                    );
                    report.next_step = next;
                    making.state = Step3::Unknown(entry);
                    making.problem = Some(report);
                }
            }
            For::Many(number, _) => {
                self.sheets.retain(|sheet| sheet.number() != number);
                let text = tr!("It is not known whether anything was changed: no answer came.");
                self.lose(change, entry, text);
            }
            For::Alone => {
                let text = change.way().map_or_else(
                    || tr!("It is not known whether anything was deleted: no answer came."),
                    Way::not_known,
                );
                self.lose(change, entry, text);
            }
        }
    }

    /// Judges again what is to be done with everything: `why` gives the reason against it that is
    /// known now. One that was given stays until the question is answered or cancelled.
    pub(super) fn judge(&mut self, why: impl Fn(&Everything) -> Option<String>) {
        let sent = self.sent.iter_mut().filter_map(|it| it.change.all.as_mut());
        let asked = self.sheets.iter_mut().filter_map(|sheet| match sheet {
            Sheet::Question(question) => question.change.all.as_mut(),
            Sheet::Differs(differs) => differs.all_of.as_mut(),
            Sheet::Many(many) => many.all.as_mut(),
            _ => None,
        });
        for all in sent.chain(asked) {
            if let Some(now) = why(all) {
                all.why = Some(now);
            }
        }
    }

    /// Says why `change` is not made, when it was to be of everything and documents that cannot be
    /// read came since. Whether that is so: nothing more is asked about it then.
    fn is_not_all(&mut self, change: &Change) -> bool {
        let why = change.why_not_all();
        let refused = why.is_some();
        if let Some(why) = why {
            self.say_not_all(change.by, why);
        }
        refused
    }

    /// Says where it was asked that nothing is done with everything, for `why`.
    fn say_not_all(&mut self, by: For, why: String) {
        match by {
            For::Many(..) => self.give_back(by, Some(said(why))),
            _ => self.say(Status::Warning, why),
        }
    }

    /// The engine asks before it sends `change`.
    fn asked(&mut self, engine: &Reader, change: Change, error: &Error) {
        if self.is_not_all(&change) {
            return;
        }
        let texts = |name: &str| -> Vec<FactItem> {
            match error.fact(name) {
                Some(FactValue::List(items)) => items.clone(),
                _ => Vec::new(),
            }
        };
        let (mut confirm, mut with) = (texts(wire!("confirm")), texts(wire!("confirm_with")));
        let covers = texts(wire!("covers"));
        let covered = |name: &str| {
            let mut covers = covers.iter();
            covers.any(|it| matches!(it, FactItem::Static(text) if *text == *name))
        };
        // A large read is agreed to beside the rest, with a number of its own that comes last, and
        // so is that the change cannot be undone. All of it is one question.
        let mut reads = None;
        if covered(wire!("large_read"))
            && let Some(FactItem::Unsigned(count)) = confirm.last()
        {
            reads = Some(*count);
            confirm.pop();
            with.pop();
        }
        let lasts = matches!(confirm.last(), Some(FactItem::Static(text)) if *text == wire!("not_undoable"));
        if lasts {
            confirm.pop();
            with.pop();
        }
        let paths = change.paths.clone();
        let asks = match (confirm.as_slice(), with.as_slice()) {
            ([_], [FactItem::Static(kind)]) if *kind == wire!("item_path") => {
                paths.first().map(|path| (Asks::Item, Some(path.clone())))
            }
            ([_], [FactItem::Static(kind)]) if *kind == wire!("project_id") => {
                Some((Asks::Project, Some(change.target.project.clone())))
            }
            ([FactItem::Unsigned(count)], [_]) => {
                Some((Asks::Count(*count), Some(count.to_string())))
            }
            ([], _) if reads.is_some() => Some((Asks::Read, None)),
            _ => None,
        };
        let reason = match error.fact(wire!("not_undoable")) {
            Some(FactValue::Static(reason)) => Some(reason.as_str()),
            _ => None,
        };
        // That it cannot be undone is asked only together with the reason, which the question says.
        let Some((asks, confirm)) = asks.filter(|_| !lasts || reason.is_some()) else {
            let report = why(&change, error, &[]);
            self.give_back(change.by, Some(report));
            return;
        };
        let mut confirm = Vec::from_iter(confirm);
        if lasts {
            confirm.push(wire!("not_undoable").to_owned());
        }
        confirm.extend(reads.map(|reads| reads.to_string()));
        let stated = StatedChange::cleared(error);
        // The difference that the user agreed to is the confirmation of one document (SEC-052),
        // with the word that it cannot be undone where it said so.
        if let For::Edit(_, seen) = change.by
            && seen.diff
            && asks == Asks::Item
            && reads.is_none()
            && !covered(wire!("other_principal"))
            && (reason.is_none() || (seen.lasts && reason == Some(wire!("capture_off"))))
        {
            self.send(engine, change, Given::of(confirm, vec![stated]));
            return;
        }
        // What was shown for each document is the confirmation of their count. A question about
        // another number of them is about something that was not shown.
        if let For::Many(number, _) = change.by {
            let shown = u64::try_from(change.paths.len()).unwrap_or(u64::MAX);
            let agreed = match asks {
                Asks::Item => shown == 1,
                Asks::Count(count) => count == shown,
                Asks::Project | Asks::Read => true,
            };
            if !agreed {
                let report = said(tr!(
                    "Nothing was changed: the documents are not what was shown. Close this, \
                     refresh the collection and begin again."
                ));
                self.give_back(change.by, Some(report));
                return;
            }
            let lasts = self
                .many_of(number)
                .is_some_and(|many| many.lasts.is_some());
            let known = reason.is_none() || (lasts && reason == Some(wire!("capture_off")));
            if matches!(asks, Asks::Item | Asks::Count(_))
                && known
                && reads.is_none()
                && !covered(wire!("other_principal"))
            {
                self.send(engine, change, Given::of(confirm, vec![stated]));
                return;
            }
        }
        let what = match &change.call {
            Call::UpdateMany(params, _) => What::Field(doing_of(params)),
            Call::Create(..) => What::Create,
            Call::Update(params, ..) if params.update_mask.is_none() => What::Overwrite,
            Call::Update(..) => What::Save,
            Call::Duplicate(_) => What::Duplicate,
            Call::Delete(_) | Call::DeleteSelected(_) => What::Delete,
            Call::Undo(_) => What::Back(change.way().unwrap_or(Way::Undo)),
        };
        let mut lines = Vec::from_iter(left_out_words(change.left_out));
        if let Call::UpdateMany(params, _) = &change.call {
            lines.extend(params.change.as_ref().map(field_words));
            if doing_of(params) == Doing::Paste {
                lines.push(tr!(
                    "The pasted values are written as they were shown, also where there are \
                     others now."
                ));
            }
        }
        match error.fact(wire!("subcollections_stay")) {
            Some(FactValue::Flag(true)) => lines.push(tr!(
                "It has collections below it. They are not deleted, and can then be reached only \
                 by their path."
            )),
            Some(FactValue::Static(_)) => lines.push(tr!(
                "Collections below these documents, if there are any, are not deleted, and can \
                 then be reached only by their path."
            )),
            _ => {}
        }
        if covered(wire!("other_principal")) {
            lines.push(tr!(
                "The change was made by another account than the one the connection uses now."
            ));
        }
        if let What::Back(way) = what {
            lines.push(way.does());
        }
        if let Some(reads) = reads {
            let emulator = change.target.emulator;
            lines.push(if emulator {
                tr!(
                    one: "FireCraft first makes {count} read.",
                    other: "FireCraft first makes {count} reads.",
                    count = reads
                )
            } else {
                tr!(
                    one: "FireCraft first makes {count} read, which is billed.",
                    other: "FireCraft first makes {count} reads, which are billed.",
                    count = reads
                )
            });
        }
        lines.push(match (reason, what) {
            (None, _) if reads.is_some() => tr!(
                "Whether it can be undone is known after that. If it cannot, FireCraft \
                 asks again before it changes anything."
            ),
            (Some(reason), What::Delete) => tr!(
                "This cannot be undone: {reason}. Every field of what is deleted is lost.",
                reason = reason_words(reason)
            ),
            (Some(reason), What::Create | What::Duplicate) => tr!(
                "FireCraft cannot undo this: {reason}. The new document can still be deleted.",
                reason = reason_words(reason)
            ),
            (Some(reason), _) => tr!(
                "This cannot be undone: {reason}. The values that are replaced or removed are \
                 lost.",
                reason = reason_words(reason)
            ),
            (None, What::Back(way)) => way.afterwards(),
            // JOB-137: what an undo does not restore is said before.
            (None, What::Delete) => tr!(
                "You can undo it afterwards. That puts the fields back, but not the time at which a \
                 document was created."
            ),
            (None, _) => tr!("You can undo it afterwards."),
        });
        let over = match change.by {
            For::Making(number) | For::Many(number, _) => {
                self.sheets.last().is_some_and(|it| it.number() == number)
            }
            _ => false,
        };
        let question = Question {
            number: self.number(),
            target: change.target.clone(),
            what,
            paths,
            asks,
            reads,
            lines,
            diff: change.diff.clone(),
            this: change.this.clone(),
            typed: String::new(),
            wrong: false,
            change,
            confirm,
            stated,
        };
        self.open_sheet(Sheet::Question(Box::new(question)), over);
    }
}

fn doing_of(params: &UpdateManyParams) -> Doing {
    match params.change {
        _ if params.values_from == ValuesFrom::Pasted => Doing::Paste,
        Some(FieldChange::Rename { .. }) => Doing::Rename,
        Some(FieldChange::Remove { .. }) => Doing::Remove,
        Some(FieldChange::Add { .. }) | None => Doing::Add,
    }
}

/// What a change does, with the field as it is written.
fn field_words(change: &FieldChange) -> String {
    let inert = |text: &str| crate::data_views::value::inert(text).0;
    match change {
        FieldChange::Add {
            field,
            overwrite: true,
            ..
        } => tr!(
            "The field {field} gets the value you entered, also where it has another.",
            field = inert(field)
        ),
        FieldChange::Add { field, .. } => {
            tr!("The field {field} is added.", field = inert(field))
        }
        FieldChange::Rename { field, to } => tr!(
            "The field {field} becomes {name}.",
            field = inert(field),
            name = inert(to)
        ),
        FieldChange::Remove { field } => tr!(
            "The field {field} is removed with what it holds.",
            field = inert(field)
        ),
    }
}

fn generate(engine: &Reader) -> Running<GenerateOutput> {
    engine.call::<Generate>(GenerateParams {
        kind: Some(Id::DocumentId),
        ..GenerateParams::default()
    })
}

/// Why nothing was read of what was asked for.
pub(super) fn not_read() -> String {
    tr!("Nothing was read: the connection is not what it was when this was shown.")
}

/// The entry that the error of a change without an answer names. One that names none is looked up
/// as an entry that is not there.
fn entry_named(error: &Error) -> u64 {
    match error.fact(wire!("entry")) {
        Some(FactValue::Unsigned(entry)) => entry,
        _ => 0,
    }
}

/// What is said of a document with the ID of one whose creation got no answer.
fn may_be_yours() -> String {
    tr!(
        "There is a document with this ID now. It may be the one you sent, or another's: open it \
         to see."
    )
}

/// Why a change that was found to be made cannot be undone.
fn why_lasts(output: Option<&LookUpOutput>) -> String {
    let Some(output) = output else {
        return tr!("its entry in the activity log is gone or cannot be read");
    };
    let Some(entry) = output.change.as_ref() else {
        return tr!("its entry is not in the activity log any more");
    };
    if entry.not_undoable == Some(wire!("already_undone")) {
        tr!("it was undone already")
    } else {
        tr!("no earlier version of it is kept")
    }
}

/// Why a change without an answer cannot be undone when its documents do not tell either.
fn not_told() -> String {
    tr!("no answer came, and the documents do not tell whether it was made")
}

/// Why a change was not made, and what to do about it. A notice names no field.
fn why(change: &Change, error: &Error, fields: &[String]) -> ErrorReport {
    let alone = change.by == For::Alone;
    let (what, permission) = match &change.call {
        Call::Create(..) => (
            tr!("The document was not created."),
            wire!("datastore.entities.create"),
        ),
        Call::Duplicate(_) => (
            tr!("The document was not duplicated."),
            wire!("datastore.entities.create"),
        ),
        Call::Update(..) => (
            tr!("The document was not saved."),
            wire!("datastore.entities.update"),
        ),
        Call::Delete(_) | Call::DeleteSelected(_) => (
            tr!("Nothing was deleted."),
            wire!("datastore.entities.delete"),
        ),
        Call::UpdateMany(..) => (
            tr!("Nothing was changed."),
            wire!("datastore.entities.update"),
        ),
        Call::Undo(_) => (
            change.way().unwrap_or(Way::Undo).not_done(),
            wire!("datastore.entities.update"),
        ),
    };
    let mut report = words::refusal(error, &what, words::Sought::Change(permission));
    let code = error.code().as_str();
    let number = |name: &str| match error.fact(name) {
        Some(FactValue::Unsigned(number)) => number,
        _ => 0,
    };
    let next = if code == NOT_APPLIED.as_str() {
        tr!("No answer came, and the document was then found unchanged. Try again.")
    } else if code == undo::UNDO_TOO_EARLY.as_str() {
        tr!(
            "What became of the change is not known yet. Try again in {seconds} seconds.",
            seconds = number(wire!("wait_seconds"))
        )
    } else if code == undo::NOT_UNDOABLE.as_str() || code == undo::ENTRY_NOT_FOUND.as_str() {
        change.way().unwrap_or(Way::Undo).not_kept()
    } else if code == undo::UNDO_TARGET_CHANGED.as_str() {
        tr!("The connection does not reach what it reached when the change was made.")
    } else if code == undo::UNDO_SNAPSHOT_MISMATCH.as_str() {
        tr!("The version that was kept is not the one of this change.")
    } else if code == wire!("activity.log_unavailable") {
        not_noted(error)
    } else if code == wire!("connections.changed_meanwhile") {
        tr!("The connection was changed meanwhile. Look at it, then try again.")
    } else if code == wire!("command.too_many_items") {
        tr!("It is more than one step can change. Choose fewer documents.")
    } else if code == wire!("safety.read_only") {
        tr!("The connection or the database is read-only.")
    } else if code == wire!("firestore.document_not_found") {
        tr!("The document is not there any more. Refresh to see what is.")
    } else if let (Some(field), false) = (fields.first(), alone) {
        tr!(
            "The field {field} holds something that Firestore does not allow.",
            field = crate::data_views::value::inert(field).0
        )
    } else {
        return report;
    };
    report.next_step = next;
    report
}

/// What to do where a change could not be noted before it was sent. Where only what it replaces
/// cannot be kept, it can be made without that (JOB-136).
pub(super) fn not_noted(error: &Error) -> String {
    let family = error.fact(wire!("family"));
    if family.and_then(|family| family.as_text()) == Some(wire!("undo_snapshots")) {
        return tr!(
            "FireCraft keeps what a change replaces before it is sent, and could not: this version \
             does not use the undo snapshots as they are stored. To make changes that cannot be \
             undone, turn off “{setting}” in Settings, Data.",
            setting = Setting::Capture.label()
        );
    }
    tr!(
        "FireCraft notes every change before it is sent, and could not. Settings, Data says what \
         the saved data needs."
    )
}

/// How many values `diff` adds, changes and removes, in words.
#[must_use]
pub fn in_numbers(diff: &RecordDiff) -> String {
    let Counts {
        added,
        changed,
        removed,
    } = diff.changes.counts();
    let parts = [
        (added, tr!("{number} added", number = added)),
        (changed, tr!("{number} changed", number = changed)),
        (removed, tr!("{number} removed", number = removed)),
    ];
    let parts: Vec<String> = parts
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, text)| text)
        .collect();
    parts.join(", ")
}

/// How the fields of a new document are typed, when they are.
#[must_use]
pub fn form_of(making: &Making) -> Option<Form> {
    match &making.holds {
        Holds::Typed(drafts) => Some(drafts.borrow().form()),
        Holds::CopyOf(_) => None,
    }
}
