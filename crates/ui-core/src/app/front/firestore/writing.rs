//! Changing documents: what is edited, what is on its way, what is asked before it is sent and
//! what became of it (spec 007, sections 6 and 9).
//!
//! Each change is made whole when the user asks for it ([`super::sending`]), and what is asked is
//! asked about that change: an answer names the question it was given to, so a press on something
//! that was drawn before never answers another. Nothing is sent again by itself.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use firecraft_engine::commands::firestore::{GetDocument, GetOutput, GetParams};
use firecraft_engine::commands::utilities::{Generate, GenerateOutput, GenerateParams, Kind as Id};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::undo;
use firecraft_engine::firestore::writes::{
    DOCUMENT_CHANGED, DOCUMENT_DELETED, DOCUMENT_EXISTS, NOT_APPLIED, OUTCOME_UNKNOWN,
};
use firecraft_engine::{CONFIRMATION_REQUIRED, Given, StatedChange};
use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, IdRule, Map, Timestamp, check_id,
};
use firecraft_model::{Error, FactItem, FactValue};

use super::drafts::{Drafts, Form, Shared};
use super::edit::{Edit, State};
use super::is_emulator;
use super::rows;
use super::running::{Reader, Running, Step};
use super::sending::{self, Call, Flight, Made};
use super::spot::{Spot, SpotKind};
use super::tab_name;
use super::versions::{Both, Pick, Said, Version, said_in};
use super::words;
use crate::app::connections::{self, Connections, Lock};
use crate::app::view::{ErrorReport, report, said};
use crate::app::workspace::model::{TabId, Workspace};
use crate::data_views::diff::{ChangeKind, RecordDiff, diff_fields};
use crate::status::{Environment, Status};
use crate::wire;

/// How many documents are read at a time after an undo.
const AT_A_TIME: usize = 8;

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
    Duplicate(TabId, Spot),
    /// Asks before the documents are deleted, each in the version that the tab shows.
    Delete(TabId, Vec<Spot>),
    Undo(Done),
    /// Undoes the last change of this session that was not undone.
    UndoLast,
    /// Answers the question with this number.
    Answer(u64, Answer),
}

/// An answer to a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// What the main button says.
    Yes,
    No,
    /// Takes one side of the field at this place.
    Take(usize, Pick),
    /// Makes the document the user's version.
    Overwrite,
    /// Drops what was typed.
    Discard,
    /// Another ID for a new document.
    NewId,
    /// Reads the document to find out what became of creating it.
    Check,
}

/// A change that was made, and can be undone.
#[derive(Clone, PartialEq, Eq)]
pub struct Done {
    pub connection: String,
    pub database: String,
    pub entry: u64,
    /// The documents that it changed.
    pub paths: Vec<String>,
}

/// The IDs are the project's (SEC-091).
impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(wire!("done")).field(&self.entry).finish()
    }
}

/// What became of something, for a notice that names no data (SEC-091).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub status: Status,
    pub text: String,
    /// The change to undo, and whether that makes an undone change again.
    pub undo: Option<(Done, bool)>,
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
}

impl Target {
    fn of(view: &ConnectionView, database: &str) -> Self {
        Self {
            connection: view.id.clone(),
            name: view.name.clone(),
            project: view.project_id.clone(),
            environment: connections::environment(view),
            database: database.to_owned(),
            emulator: is_emulator(view),
        }
    }

    /// Whether it still leads to the same place, whatever it is called now.
    fn leads_to(&self, other: &Self) -> bool {
        (
            &self.connection,
            &self.project,
            &self.database,
            self.emulator,
        ) == (
            &other.connection,
            &other.project,
            &other.database,
            other.emulator,
        )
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

/// Who waits for a change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    /// An edit. With `true` the user was shown just what is changed.
    Edit(u64, bool),
    /// The dialog in which a document is created.
    Making(u64),
    /// Nothing that is open.
    Alone,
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
}

/// The kind of a change, for the words of its question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Save,
    Overwrite,
    Create,
    Duplicate,
    Delete,
    Undo,
}

/// What the engine asks before it sends a change.
pub struct Question {
    pub number: u64,
    pub target: Target,
    pub what: What,
    /// The documents, by their paths.
    pub paths: Vec<String>,
    pub asks: Asks,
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

/// What a save would change, before it is sent (UX-114, FS-084).
pub struct Review {
    pub number: u64,
    pub target: Target,
    pub edit: u64,
    pub path: String,
    pub diff: Rc<RecordDiff>,
    pub this: DatabaseName,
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
    /// A deletion of several documents, of which none was deleted.
    pub several: bool,
    tab: Option<TabId>,
}

impl Differs {
    /// Whether the undo cannot be made at all, since one of the documents cannot be put back.
    #[must_use]
    pub fn is_fixed(&self) -> bool {
        self.undoes.is_some() && self.all.iter().any(|both| both.is_fixed)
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
    Unknown,
    Checking(Running<GetOutput>),
}

/// The dialog in which a document is created or duplicated. A refusal keeps what was typed.
pub struct Making {
    pub number: u64,
    pub target: Target,
    tab: TabId,
    /// The collection it is created in.
    pub at: Spot,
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
    ids: Option<Running<GenerateOutput>>,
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
            Step3::Unknown => Some(false),
            Step3::Checking(_) => Some(true),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        matches!(self.state, Step3::Open)
    }

    /// Whether the user typed something that would be lost.
    #[must_use]
    pub fn holds_typed(&self) -> bool {
        let id = !self.id.is_empty() && self.offered.as_ref() != Some(&self.id);
        let fields = match &self.holds {
            Holds::Typed(drafts) => drafts.borrow().verdict().changed,
            Holds::CopyOf(_) => false,
        };
        id || fields || !self.is_open()
    }

    pub fn set_id(&mut self, id: String) {
        if self.id != id {
            self.id = id;
            self.wrong_id = None;
            self.exists = None;
            self.problem = None;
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
    Differs(Differs),
    Making(Box<Making>),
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
        }
    }
}

/// What a document is now, for every view that shows it.
#[derive(Clone)]
pub(super) enum Now {
    Is(Version),
    Gone,
    /// It was changed and is read once where it is shown.
    Read,
}

pub(super) struct Landed {
    pub spot: Spot,
    pub this: DatabaseName,
    pub path: DocumentPath,
    pub now: Now,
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

/// See the module documentation.
#[derive(Default)]
pub struct Writing {
    edits: Vec<Edit>,
    opening: Vec<Opening>,
    sent: Vec<Sent>,
    sheets: Vec<Sheet>,
    news: Vec<News>,
    done: Vec<Done>,
    landed: Vec<Landed>,
    to_read: VecDeque<(Spot, DatabaseName, DocumentPath)>,
    reading: Vec<(Spot, DatabaseName, DocumentPath, Running<GetOutput>)>,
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

fn get(engine: &Reader, spot: &Spot) -> Running<GetOutput> {
    engine.call::<GetDocument>(GetParams {
        connection: spot.connection.clone(),
        database: Some(spot.database.clone()),
        path: spot.path().unwrap_or_default().to_owned(),
    })
}

/// The document of an answer; an error when it cannot be read here.
fn version_in(output: &GetOutput, this: &DatabaseName) -> Result<Option<Version>, ()> {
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

    /// The edit of the document at `spot`: there is one at most.
    #[must_use]
    pub fn edit_at(&self, spot: &Spot) -> Option<&Edit> {
        self.edits.iter().find(|edit| edit.spot() == spot)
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

    /// The dialog of a new document, when it is the open question.
    pub fn making_mut(&mut self) -> Option<&mut Making> {
        match self.sheets.last_mut()? {
            Sheet::Making(making) => Some(making),
            _ => None,
        }
    }

    /// Takes over the project's ID as it is typed for the open question.
    pub fn type_project(&mut self, text: String) {
        if let Some(Sheet::Question(question)) = self.sheets.last_mut() {
            question.typed = text;
            question.wrong = false;
        }
    }

    /// What became of changes since the last call.
    pub fn take_news(&mut self) -> Vec<News> {
        std::mem::take(&mut self.news)
    }

    /// The change that **Undo last change** undoes.
    #[must_use]
    pub fn last(&self) -> Option<&Done> {
        self.done.last()
    }

    /// Whether a change is under way.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        !self.sent.is_empty()
    }

    /// Whether anything that the user typed is not saved.
    #[must_use]
    pub fn has_unsaved(&self) -> bool {
        self.edits.iter().any(Edit::is_unsaved) || self.is_making()
    }

    pub(super) fn take_landed(&mut self) -> Vec<Landed> {
        std::mem::take(&mut self.landed)
    }

    fn say(&mut self, status: Status, text: String) {
        self.news.push(News {
            status,
            text,
            undo: None,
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
        let edits = &self.edits;
        self.sheets.retain(|sheet| match sheet {
            Sheet::Review(Review { edit, .. }) | Sheet::Meanwhile { edit, .. } => {
                edits.iter().any(|it| it.number == *edit)
            }
            _ => true,
        });
    }

    // ----- asking -------------------------------------------------------------------------------

    pub(super) fn perform(
        &mut self,
        deed: WriteDeed,
        engine: &Reader,
        connections: &Connections,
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
            WriteDeed::Check(number) => {
                if let Some(edit) = self.edit_mut(number)
                    && matches!(edit.state, State::Unknown)
                {
                    let running = get(&engine.in_tab(tab_name(edit.tab)), edit.spot());
                    edit.state = State::Checking(running);
                }
            }
            WriteDeed::Create(tab, spot) => {
                if let Some(held) = held(tab, &spot) {
                    self.make(engine, connections, tab, &spot, held, false);
                }
            }
            WriteDeed::Duplicate(tab, spot) => {
                if let Some(held) = held(tab, &spot) {
                    self.make(engine, connections, tab, &spot, held, true);
                }
            }
            WriteDeed::Delete(tab, spots) => self.delete(engine, connections, tab, &spots, held),
            WriteDeed::Undo(done) => self.undo(engine, connections, &done, &[]),
            WriteDeed::UndoLast => {
                if let Some(done) = self.done.last().cloned() {
                    self.undo(engine, connections, &done, &[]);
                }
            }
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

    /// Where a change of `spot` goes; none when nothing may be written there.
    fn target(connections: &Connections, connection: &str, database: &str) -> Option<Target> {
        let view = connections.get(connection)?;
        why_not(view, database)
            .is_none()
            .then(|| Target::of(view, database))
    }

    /// Where the edit `number` is saved; none when nothing can be written there, or when its
    /// connection leads elsewhere than when it was opened, which it then says.
    fn edit_target(&mut self, connections: &Connections, number: u64) -> Option<Target> {
        let edit = self.edit_mut(number)?;
        let spot = edit.spot();
        let target = Self::target(connections, &spot.connection, &spot.database)?;
        if target.leads_to(&edit.target) {
            return Some(target);
        }
        edit.problem = Some(said(tr!(
            "This was opened from another project than the connection leads to now. Nothing is \
             saved from here: copy what you need, then discard the changes."
        )));
        None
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
        let Some(target) = Self::target(connections, &spot.connection, &spot.database) else {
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
                running: get(&engine.in_tab(tab_name(tab)), &spot),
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
        let next = self.numbers.saturating_add(1);
        let Some(target) = self.edit_target(connections, number) else {
            return;
        };
        let Some(edit) = self.edit(number).filter(|edit| edit.is_open()) else {
            return;
        };
        let verdict = edit.verdict();
        let Some(edited) = verdict.edited.as_ref().filter(|_| verdict.fault.is_none()) else {
            return;
        };
        let review = Review {
            number: next,
            target,
            edit: number,
            path: edit.path().format(),
            diff: Rc::new(edited.diff.clone()),
            this: edit.this(),
        };
        self.numbers = next;
        self.open_sheet(Sheet::Review(review), true);
    }

    fn resolve(&mut self, connections: &Connections, number: u64) {
        if self.edit(number).and_then(Edit::meanwhile).is_none() {
            return;
        }
        if let Some(target) = self.edit_target(connections, number) {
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
        let Some(target) = Self::target(connections, &spot.connection, &spot.database) else {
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
            // Until the ID is chosen the size counts one as long as a generated one.
            const LIKE_A_GENERATED: &str = "--------------------";
            let id = if id.is_empty() { LIKE_A_GENERATED } else { &id };
            let Some(path) = path_of(&at.below(id)) else {
                return;
            };
            let drafts = Drafts::of(Map::new(), path, held.this.clone(), held.edition);
            Holds::Typed(Rc::new(RefCell::new(drafts)))
        };
        let ids = id.is_empty().then(|| generate(engine));
        let making = Making {
            number: self.number(),
            target,
            tab,
            at,
            this: held.this,
            holds,
            offered: (!id.is_empty()).then(|| id.clone()),
            id,
            wrong_id: None,
            problem: None,
            exists: None,
            state: Step3::Open,
            ids,
            leaving: false,
        };
        self.open_sheet(Sheet::Making(Box::new(making)), true);
    }

    fn delete(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        tab: TabId,
        spots: &[Spot],
        held: impl Fn(TabId, &Spot) -> Option<Held>,
    ) {
        let Some(first) = spots.first() else {
            return;
        };
        let Some(target) = Self::target(connections, &first.connection, &first.database) else {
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
            .any(|spot| self.edit_at(spot).is_some_and(Edit::is_unsaved))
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
            let Some((held, path)) = of.zip(path_of(spot)) else {
                return;
            };
            let Some(version) = held.version else {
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
        };
        self.send(engine, change, Given::default());
    }

    fn undo(&mut self, engine: &Reader, connections: &Connections, done: &Done, shown: &[Both]) {
        let under_way = self.sent.iter().any(
            |sent| matches!(&sent.change.call, Call::Undo(params) if params.entry == done.entry),
        );
        if under_way {
            return;
        }
        let view = connections.get(&done.connection);
        let refused = view.map_or_else(
            || Some(tr!("Its connection is not saved any more.")),
            |view| why_not(view, &done.database),
        );
        let place = view.and_then(|view| {
            let this = DatabaseName::new(&view.project_id, &done.database)?;
            Some((Target::of(view, &done.database), this))
        });
        let (Some((target, this)), None) = (place, &refused) else {
            let why = refused.unwrap_or_default();
            self.say(
                Status::Danger,
                tr!("Nothing was undone. {reason}", reason = why),
            );
            return;
        };
        let change = Change {
            paths: done.paths.clone(),
            call: sending::undo(&done.connection, &done.database, done.entry, shown),
            target,
            this,
            by: For::Alone,
            tab: None,
            diff: None,
        };
        self.send(engine, change, Given::default());
    }

    fn send(&mut self, engine: &Reader, change: Change, given: Given) {
        let engine = change
            .tab
            .map_or_else(|| engine.clone(), |tab| engine.in_tab(tab_name(tab)));
        let flight = change.call.send(&engine, given);
        self.sent.push(Sent {
            change,
            flight,
            differing: Vec::new(),
            refused: Vec::new(),
        });
    }

    /// Sends what is typed in the edit `number`. `shown` when the user saw what it changes.
    fn save(&mut self, engine: &Reader, connections: &Connections, number: u64, shown: bool) {
        let Some(target) = self.edit_target(connections, number) else {
            return;
        };
        let Some(edit) = self.edit(number).filter(|edit| edit.is_open()) else {
            return;
        };
        let verdict = edit.verdict();
        let Some(edited) = verdict.edited.as_ref().filter(|_| verdict.fault.is_none()) else {
            return;
        };
        let this = edit.this();
        let change = Change {
            paths: vec![edit.path().format()],
            call: edit.loaded(edit.opened(), &this).save(edited),
            target,
            by: For::Edit(number, shown),
            tab: Some(edit.tab),
            diff: Some(Rc::new(edited.diff.clone())),
            this,
        };
        self.send_edit(engine, number, change);
    }

    fn send_edit(&mut self, engine: &Reader, number: u64, change: Change) {
        if let Some(edit) = self.edit_mut(number) {
            edit.state = State::Saving;
            edit.problem = None;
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
            self.edit_target(connections, *number).is_some()
                && self.edit(*number).is_some_and(Edit::can_be_saved)
        });
        if sound {
            for number in &edits {
                self.save(engine, connections, *number, false);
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
            self.answer_making(engine, connections, answer);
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
        };
        let sends = !matches!(answer, Answer::No | Answer::Discard);
        if sends && !target.holds(connections) {
            // The user agreed to a change of something that is another thing now.
            self.say(
                Status::Danger,
                tr!("Nothing was changed: the connection is not what it was when this was asked."),
            );
            if let Sheet::Question(question) = &sheet {
                self.give_back(question.change.by, None);
            }
            return;
        }
        match sheet {
            Sheet::Review(review) => {
                if answer == Answer::Yes {
                    // Only what was shown is sent.
                    let same = self.edit(review.edit).is_some_and(|edit| {
                        let verdict = edit.verdict();
                        let edited = verdict.edited.as_ref();
                        edited.is_some_and(|edited| edited.diff == *review.diff)
                    });
                    if same {
                        self.save(engine, connections, review.edit, true);
                    }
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
                self.settle_edit(engine, connections, edit, target, answer);
            }
            Sheet::Differs(differs) => {
                if answer != Answer::Yes || differs.several || differs.is_fixed() {
                    return;
                }
                if let Some(done) = &differs.undoes {
                    self.undo(engine, connections, done, &differs.all);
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
                };
                self.send(engine, change, Given::default());
            }
            Sheet::Making(_) => {}
        }
    }

    /// What the user chose for a document that changed while it was edited (FS-088).
    fn settle_edit(
        &mut self,
        engine: &Reader,
        connections: &Connections,
        number: u64,
        target: Target,
        answer: Answer,
    ) {
        if answer == Answer::Discard {
            self.edits.retain(|edit| edit.number != number);
            return;
        }
        let Some(edit) = self.edit_mut(number) else {
            return;
        };
        let Some(meanwhile) = edit.meanwhile() else {
            return;
        };
        let now = meanwhile.now.clone();
        let this = edit.this();
        let by = For::Edit(number, false);
        let tab = Some(edit.tab);
        let mine = edit.verdict().fields.clone();
        let (Some(mine), true) = (mine, matches!(answer, Answer::Yes | Answer::Overwrite)) else {
            return;
        };
        let (call, before) = match (answer, &now) {
            // What is merged is looked at before it is sent, as any other edit is.
            (Answer::Yes, Some(_)) => {
                if edit.merge() {
                    if edit.verdict().edited.is_some() {
                        self.review(connections, number);
                    } else {
                        // Nothing of the user's is left to save.
                        self.edits.retain(|edit| edit.number != number);
                        self.say(
                            Status::Info,
                            tr!("Nothing was saved: the document holds what you chose already."),
                        );
                    }
                }
                return;
            }
            (Answer::Overwrite, Some(now)) => {
                let call = edit.loaded(now, &this).overwrite(&mine);
                (call, Some(now.fields.clone()))
            }
            (Answer::Yes, None) => {
                let call = sending::create(edit.path(), edit.spot(), &this, mine.clone());
                (call, None)
            }
            _ => return,
        };
        let diff = diff_fields(before.as_ref(), Some(&mine));
        let change = Change {
            paths: vec![edit.path().format()],
            call,
            target,
            this,
            by,
            tab,
            diff: Some(Rc::new(diff)),
        };
        // What the document is now is the version that was opened from here on.
        if let Some(now) = now {
            let fields = mine;
            edit.drafts()
                .borrow_mut()
                .rebase(now.fields.clone(), &fields);
            edit.opened = now;
        }
        self.send_edit(engine, number, change);
    }

    fn answer_making(&mut self, engine: &Reader, connections: &Connections, answer: Answer) {
        let Some(making) = self.making_mut() else {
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
                    making.ids = Some(generate(engine));
                }
                return;
            }
            Answer::Check => {
                if matches!(making.state, Step3::Unknown) {
                    let spot = making.at.below(&making.id);
                    let running = get(&engine.in_tab(tab_name(making.tab)), &spot);
                    making.state = Step3::Checking(running);
                }
                return;
            }
            Answer::Yes => {
                if !making.is_open() || making.leaving {
                    return;
                }
                if let Err(rule) = check_id(&making.id) {
                    making.wrong_id = Some(id_words(rule));
                    return;
                }
                if !making.target.holds(connections) {
                    making.problem = Some(said(tr!(
                        "Nothing was created: the connection is not what it was when this was \
                         opened. Close this and begin again."
                    )));
                    return;
                }
                let spot = making.at.below(&making.id);
                let Some(path) = path_of(&spot) else {
                    return;
                };
                let call = match &making.holds {
                    Holds::CopyOf(of) => sending::duplicate(of, &making.id),
                    Holds::Typed(drafts) => {
                        let verdict = drafts.borrow().verdict().clone();
                        let Some(fields) =
                            verdict.fields.clone().filter(|_| verdict.fault.is_none())
                        else {
                            return;
                        };
                        sending::create(&path, &making.at, &making.this, fields)
                    }
                };
                making.state = Step3::Sending;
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
                }
            }
            Answer::Take(..) | Answer::Overwrite => return,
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
                if let Some(edit) = self.edit_mut(number) {
                    edit.state = State::Open;
                    edit.problem = problem;
                }
            }
            For::Making(number) => {
                if let Some(making) = self.making_of(number) {
                    making.state = Step3::Open;
                    making.problem = problem;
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
        ended |= self.follow_checks();
        self.follow_making();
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
        self.reading.retain_mut(|(spot, this, path, running)| {
            let Some(result) = running.ended() else {
                return true;
            };
            found.push((spot.clone(), this.clone(), path.clone(), result));
            false
        });
        for (spot, this, path, result) in found {
            ended = true;
            let now = result.map(|output| version_in(&output, &this));
            if let Ok(Ok(now)) = now {
                self.landed.push(Landed {
                    spot,
                    this,
                    path,
                    now: now.map_or(Now::Gone, Now::Is),
                });
            } else {
                self.say(
                    Status::Warning,
                    tr!("The change was made, but a document could not be read again. Refresh to see it."),
                );
            }
        }
        while self.reading.len() < AT_A_TIME
            && let Some((spot, this, path)) = self.to_read.pop_front()
        {
            let running = get(engine, &spot);
            self.reading.push((spot, this, path, running));
        }
        ended
    }

    /// Reads a document again that a change touched, since what it holds now is not known here.
    pub(super) fn read_again(&mut self, spot: Spot, this: DatabaseName, path: DocumentPath) {
        self.to_read.push_back((spot, this, path));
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
                    let report = words::refusal(&error, &what, words::GET_PERMISSION);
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
                this: this.clone(),
                path: document,
                now,
            });
        }
    }

    /// The document was read to find what became of a save (JOB-260).
    fn follow_checks(&mut self) -> bool {
        let mut checked = Vec::new();
        for edit in &mut self.edits {
            if let State::Checking(running) = &mut edit.state
                && let Some(result) = running.ended()
            {
                edit.state = State::Unknown;
                checked.push((edit.number, result));
            }
        }
        let ended = !checked.is_empty();
        for (number, result) in checked {
            let Some(edit) = self.edit_mut(number) else {
                continue;
            };
            let this = edit.this();
            let (spot, path) = (edit.spot().clone(), edit.path().clone());
            let now = match result.map(|output| version_in(&output, &this)) {
                Ok(Ok(now)) => now,
                Ok(Err(())) => continue,
                Err(error) => {
                    let what = tr!("It is still not known whether the document was saved.");
                    edit.problem = Some(words::refusal(&error, &what, words::GET_PERMISSION));
                    continue;
                }
            };
            let sent = edit.verdict().fields.clone();
            let saved = now.as_ref().map(|now| &now.fields) == sent.as_ref();
            let same = now.as_ref().map(|now| now.updated) == Some(edit.opened.updated);
            if saved && !same {
                self.edits.retain(|edit| edit.number != number);
                self.say(
                    Status::Success,
                    tr!("The document was saved: it holds your changes."),
                );
            } else if same {
                edit.state = State::Open;
                edit.problem = Some(said(tr!(
                    "The document was not saved: it is as it was when it was read. Your changes \
                     are here, and can be saved again."
                )));
            } else {
                edit.changed_to(now.clone());
            }
            self.landed.push(Landed {
                spot,
                this,
                path,
                now: now.map_or(Now::Gone, Now::Is),
            });
        }
        ended
    }

    fn follow_making(&mut self) {
        let mut landed = None;
        let mut created = None;
        for sheet in &mut self.sheets {
            let Sheet::Making(making) = sheet else {
                continue;
            };
            if let Some(result) = making.ids.as_mut().and_then(Running::ended) {
                making.ids = None;
                // An ID that was typed meanwhile stays.
                let untouched = making.id.is_empty() || making.offered.as_ref() == Some(&making.id);
                if let (Ok(Some(id)), true) = (result.map(|output| output.value), untouched) {
                    making.set_id(id.clone());
                    making.offered = Some(id);
                }
            }
            let Step3::Checking(running) = &mut making.state else {
                continue;
            };
            let Some(result) = running.ended() else {
                continue;
            };
            making.state = Step3::Unknown;
            let spot = making.at.below(&making.id);
            match result.map(|output| version_in(&output, &making.this)) {
                Ok(Ok(None)) => {
                    making.state = Step3::Open;
                    making.problem = Some(said(tr!(
                        "The document was not created. What you entered is here, and can be sent \
                         again."
                    )));
                }
                Ok(Ok(Some(now))) => {
                    let mine = match &making.holds {
                        Holds::Typed(drafts) => drafts.borrow().verdict().fields.clone(),
                        Holds::CopyOf(_) => None,
                    };
                    if mine.as_ref() == Some(&now.fields) {
                        created = Some(making.number);
                    } else {
                        making.state = Step3::Open;
                        making.problem = Some(said(tr!(
                            "There is a document with this ID now. It may be the one you sent, or \
                             another's: open it to see."
                        )));
                        making.exists = Some(spot.clone());
                    }
                    if let Some(path) = path_of(&spot) {
                        landed = Some(Landed {
                            spot,
                            this: making.this.clone(),
                            path,
                            now: Now::Is(now),
                        });
                    }
                }
                Ok(Err(())) => {}
                Err(error) => {
                    let what = tr!("It is still not known whether the document was created.");
                    making.problem = Some(words::refusal(&error, &what, words::GET_PERMISSION));
                }
            }
        }
        self.landed.extend(landed);
        if let Some(number) = created {
            self.sheets.retain(|sheet| sheet.number() != number);
            self.say(Status::Success, tr!("The document was created."));
        }
    }

    /// A change was made: every view shows it, and it can be undone.
    fn made(&mut self, change: Change, made: &Made) {
        let Change {
            call,
            paths,
            target,
            this,
            by,
            ..
        } = change;
        let output = &made.change;
        for written in &output.documents {
            let time = written.update_time.as_deref();
            let time = time.map(Timestamp::parse_rfc3339);
            let now = match (time, &call) {
                (None, _) => Now::Gone,
                (Some(Ok(updated)), Call::Create(_, fields)) => Now::Is(Version {
                    fields: fields.clone(),
                    created: Some(updated),
                    updated,
                }),
                (Some(Ok(updated)), Call::Update(_, fields, created)) => Now::Is(Version {
                    fields: fields.clone(),
                    created: *created,
                    updated,
                }),
                _ => Now::Read,
            };
            self.land(&target, &this, &written.path, now);
        }
        match by {
            For::Edit(number, _) => self.edits.retain(|edit| edit.number != number),
            For::Making(number) => self.sheets.retain(|sheet| sheet.number() != number),
            For::Alone => {}
        }
        // What could be read into the views goes with the documents that were deleted.
        if matches!(call, Call::Delete(_) | Call::DeleteSelected(_)) {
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
            Call::Undo(_) if made.nothing => {
                tr!("Nothing had to be undone: everything is as it was before the change.")
            }
            Call::Undo(_) => tr!("The change was undone."),
        };
        let undoes = match &call {
            Call::Undo(params) => {
                self.done.retain(|done| done.entry != params.entry);
                true
            }
            _ => false,
        };
        let done = output.entry.filter(|_| output.undoable).map(|entry| Done {
            connection: target.connection.clone(),
            database: target.database.clone(),
            entry,
            paths: output.documents.iter().map(|it| it.path.clone()).collect(),
        });
        if let Some(reason) = output.not_undoable.filter(|_| done.is_none()) {
            text = tr!(
                "{what} It cannot be undone: {reason}.",
                what = text,
                reason = reason_words(reason)
            );
        }
        if !undoes {
            self.done.extend(done.clone());
        }
        self.news.push(News {
            status: Status::Success,
            text,
            undo: done.map(|done| (done, undoes)),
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
        if error.code() == CONFIRMATION_REQUIRED {
            self.asked(engine, change, error);
            return;
        }
        // What the documents are now came with the refusal, and costs no other read.
        for both in &differing {
            let now = both.now.clone().map_or(Now::Gone, Now::Is);
            self.land(&change.target, &change.this, &both.path, now);
        }
        let code = error.code();
        if code == OUTCOME_UNKNOWN {
            self.unknown(&change, error);
            return;
        }
        if code == undo::UNDO_CONFLICT
            && let Call::Undo(params) = &change.call
            && !differing.is_empty()
        {
            let done = Done {
                connection: params.connection.clone(),
                database: params.database.clone(),
                entry: params.entry,
                paths: change.paths.clone(),
            };
            let sheet = Sheet::Differs(Differs {
                number: self.number(),
                target: change.target,
                all: differing,
                this: change.this,
                undoes: Some(done),
                several: false,
                tab: None,
            });
            self.open_sheet(sheet, false);
            return;
        }
        match change.by {
            For::Edit(number, _)
                if (code == DOCUMENT_CHANGED || code == DOCUMENT_EXISTS)
                    && !differing.is_empty() =>
            {
                let now = differing.into_iter().next().and_then(|both| both.now);
                if let Some(edit) = self.edit_mut(number) {
                    edit.changed_to(now);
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
                    making.wrong_id = Some(tr!("A document with this ID exists already."));
                    making.exists = Some(making.at.below(&making.id));
                }
            }
            For::Alone if code == DOCUMENT_DELETED => {
                for path in change.paths.clone() {
                    self.land(&change.target, &change.this, &path, Now::Gone);
                }
                self.say(
                    Status::Info,
                    tr!("The document had been deleted already, by someone else."),
                );
            }
            For::Alone if code == DOCUMENT_CHANGED && !differing.is_empty() => {
                let sheet = Sheet::Differs(Differs {
                    number: self.number(),
                    target: change.target,
                    several: matches!(change.call, Call::DeleteSelected(_)),
                    all: differing,
                    this: change.this,
                    undoes: None,
                    tab: change.tab,
                });
                self.open_sheet(sheet, false);
            }
            by => {
                let report = why(&change.call, error, &refused, matches!(by, For::Alone));
                self.give_back(by, Some(report));
            }
        }
    }

    fn unknown(&mut self, change: &Change, error: &Error) {
        let next = tr!(
            "No answer came, so it may have been made or not. Nothing is sent again by itself."
        );
        match change.by {
            For::Edit(number, _) => {
                if let Some(edit) = self.edit_mut(number) {
                    let mut report = report(
                        error,
                        &tr!("It is not known whether the document was saved."),
                    );
                    report.next_step = next;
                    edit.state = State::Unknown;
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
                    making.state = Step3::Unknown;
                    making.problem = Some(report);
                }
            }
            For::Alone => {
                let text = if matches!(change.call, Call::Undo(_)) {
                    tr!(
                        "It is not known whether the change was undone. Refresh to see the documents as they are."
                    )
                } else {
                    tr!(
                        "It is not known whether anything was deleted. Refresh to see the documents as they are."
                    )
                };
                self.say(Status::Danger, text);
            }
        }
    }

    /// The engine asks before it sends `change`.
    fn asked(&mut self, engine: &Reader, change: Change, error: &Error) {
        let texts = |name: &str| -> Vec<FactItem> {
            match error.fact(name) {
                Some(FactValue::List(items)) => items.clone(),
                _ => Vec::new(),
            }
        };
        let (mut confirm, mut with) = (texts(wire!("confirm")), texts(wire!("confirm_with")));
        // That it cannot be undone is agreed to beside the usual confirmation, in one question.
        let lasts = matches!(
            (confirm.as_slice(), with.as_slice()),
            ([_, FactItem::Static(text)], [_, _]) if *text == wire!("not_undoable")
        );
        if lasts {
            confirm.truncate(1);
            with.truncate(1);
        }
        let paths = change.paths.clone();
        let asks = match (confirm.as_slice(), with.as_slice()) {
            ([_], [FactItem::Static(kind)]) if *kind == wire!("item_path") => {
                paths.first().map(|path| (Asks::Item, path.clone()))
            }
            ([_], [FactItem::Static(kind)]) if *kind == wire!("project_id") => {
                Some((Asks::Project, change.target.project.clone()))
            }
            ([FactItem::Unsigned(count)], [_]) => Some((Asks::Count(*count), count.to_string())),
            _ => None,
        };
        let Some((asks, confirm)) = asks else {
            let report = why(&change.call, error, &[], change.by == For::Alone);
            self.give_back(change.by, Some(report));
            return;
        };
        let reason = match error.fact(wire!("not_undoable")) {
            Some(FactValue::Static(reason)) => Some(reason.as_str()),
            _ => None,
        };
        // It is asked only together with the reason, which the question says.
        if lasts && reason.is_none() {
            let report = why(&change.call, error, &[], change.by == For::Alone);
            self.give_back(change.by, Some(report));
            return;
        }
        let mut confirm = vec![confirm];
        if lasts {
            confirm.push(wire!("not_undoable").to_owned());
        }
        let stated = StatedChange::cleared(error);
        let covers = texts(wire!("covers"));
        let plain = asks == Asks::Item
            && reason.is_none()
            && matches!(covers.as_slice(), [FactItem::Static(only)] if *only == wire!("item"));
        // The difference that the user agreed to is the confirmation of one document (SEC-052).
        if plain && matches!(change.by, For::Edit(_, true)) {
            self.send(engine, change, Given::of(confirm, vec![stated]));
            return;
        }
        let what = match &change.call {
            Call::Create(..) => What::Create,
            Call::Update(params, ..) if params.update_mask.is_none() => What::Overwrite,
            Call::Update(..) => What::Save,
            Call::Duplicate(_) => What::Duplicate,
            Call::Delete(_) | Call::DeleteSelected(_) => What::Delete,
            Call::Undo(_) => What::Undo,
        };
        let mut lines = Vec::new();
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
        if covers.contains(&FactItem::Static(firecraft_model::text!("other_principal"))) {
            lines.push(tr!(
                "The change was made by another account than the one the connection uses now."
            ));
        }
        if what == What::Undo {
            lines.push(tr!(
                "What the change wrote is put back to what was there before it."
            ));
        }
        lines.push(match (reason, what) {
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
            (None, _) => tr!("You can undo it afterwards."),
        });
        let over = match change.by {
            For::Making(number) => self.sheets.last().is_some_and(|it| it.number() == number),
            _ => false,
        };
        let question = Question {
            number: self.number(),
            target: change.target.clone(),
            what,
            paths,
            asks,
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

fn generate(engine: &Reader) -> Running<GenerateOutput> {
    engine.call::<Generate>(GenerateParams {
        kind: Some(Id::DocumentId),
        ..GenerateParams::default()
    })
}

/// Why a change was not made, and what to do about it. `alone` when it is said in a notice, which
/// names no field.
fn why(call: &Call, error: &Error, fields: &[String], alone: bool) -> ErrorReport {
    let (what, permission) = match call {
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
        Call::Undo(_) => (
            tr!("Nothing was undone."),
            wire!("datastore.entities.update"),
        ),
    };
    let mut report = words::refusal(error, &what, permission);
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
        tr!("Its earlier versions are not kept any more, or it was undone already.")
    } else if code == undo::UNDO_TARGET_CHANGED.as_str() {
        tr!("The connection does not reach what it reached when the change was made.")
    } else if code == undo::UNDO_SNAPSHOT_MISMATCH.as_str() {
        tr!("The version that was kept is not the one of this change.")
    } else if code == wire!("activity.log_unavailable") {
        tr!(
            "FireCraft notes every change before it is sent, and could not. Settings, Data says \
             what the saved data needs."
        )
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

/// How many values `diff` adds, changes and removes, in words.
#[must_use]
pub fn in_numbers(diff: &RecordDiff) -> String {
    let count = |kind: ChangeKind| diff.changes.iter().filter(|it| it.kind == kind).count();
    let parts = [
        (
            count(ChangeKind::Added),
            tr!("{number} added", number = count(ChangeKind::Added)),
        ),
        (
            count(ChangeKind::Changed),
            tr!("{number} changed", number = count(ChangeKind::Changed)),
        ),
        (
            count(ChangeKind::Removed),
            tr!("{number} removed", number = count(ChangeKind::Removed)),
        ),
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
