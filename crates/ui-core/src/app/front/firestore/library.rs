//! The queries that are kept on this device: the runs of a place (FS-055) and the saved ones
//! (FS-056). All of it is read and changed through the engine and asks no server; opening one
//! writes it into a tab and sends nothing.
//!
//! Names, folders, paths and queries are the user's: no `Debug` form shows them (SEC-091).

pub mod chips;
mod quick;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use firecraft_engine::commands::query_history::{self, EntryView};
use firecraft_engine::commands::saved_queries::{
    self, DatabaseParams, DatabaseUse, DatabaseView, FolderView, KeepDatabase, SavedQueryView,
    ScopeParams, ScopeView,
};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::queries::MAX_TARGETS;
use firecraft_engine::{
    CONFIRMATION_REQUIRED, Changes, Given, Invocation, Invoker, LeadsTo, STORE_UNAVAILABLE,
    StoreState,
};
use firecraft_i18n::tr;
use firecraft_model::firestore::Timestamp;
use firecraft_model::firestore::query::{
    Answers, ParentSegment, Query, Target, read_query, write_query,
};
use firecraft_model::json::Style;
use firecraft_model::{Error, FactValue, UtcTime};

use self::quick::Quick;
use super::several::picks::Picks;
use super::spot::Spot;
use crate::app::connections::Connections;
use crate::app::data::{Statement, failure, statement_by};
use crate::app::following::ended;
use crate::app::view::{ErrorReport, Load, report, said};
use crate::app::workspace::model::TabId;
use crate::tokens::data::MILLIS_PER_SECOND;
use crate::wire;

/// How many are read at a time.
const PAGE: usize = saved_queries::MAX_LIMIT;

/// What the user asks of the runs and the saved queries.
#[derive(Clone, PartialEq, Eq)]
pub enum LibraryDeed {
    /// Reads the runs of the database that a tab shows, or the saved queries, again.
    ReadAgain,
    /// Opens a run in the builder; with `run`, runs it there.
    OpenRun { entry: u64, run: bool },
    /// The same of a saved query, by its ID.
    OpenSaved { id: String, run: bool },
    /// Asks where a saved query runs that is saved for several databases, by its ID, and runs it on
    /// those that are chosen (FS-212).
    RunOnScope(String),
    /// Asks for the name to save something under, or the new name of something saved.
    Name(Naming),
    /// Saves the query of the tab in one step, under a name made for it (FS-213).
    SaveNow(TabId),
    /// Writes the query of the tab over the saved query that it was opened from.
    SaveChanges(TabId),
    /// Asks before something is deleted.
    Delete(Doomed),
    /// Writes saved queries to a file (FS-058).
    SaveToFile(Exported),
    /// Reads those of a file, to bring them in.
    OpenFromFile,
    /// Unfolds or folds a folder in the navigator, or all of them with an empty name.
    Fold(String),
}

/// The names are the user's (SEC-091).
impl std::fmt::Debug for LibraryDeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ReadAgain => wire!("read_again"),
            Self::OpenRun { .. } => wire!("open_run"),
            Self::OpenSaved { .. } => wire!("open_saved"),
            Self::RunOnScope(_) => wire!("run_on_scope"),
            Self::Name(_) => wire!("name"),
            Self::SaveNow(_) => wire!("save_now"),
            Self::SaveChanges(_) => wire!("save_changes"),
            Self::Delete(_) => wire!("delete"),
            Self::SaveToFile(_) => wire!("save_to_file"),
            Self::OpenFromFile => wire!("open_from_file"),
            Self::Fold(_) => wire!("fold"),
        })
    }
}

/// Which saved queries are written to a file.
#[derive(Clone, PartialEq, Eq)]
pub enum Exported {
    All,
    /// Those in this folder.
    Folder(String),
    /// The one with this ID.
    One(String),
}

/// What gets a name.
#[derive(Clone, PartialEq, Eq)]
pub enum Naming {
    /// The query that is written in a tab.
    Written(TabId),
    /// A run of the history.
    Run(u64),
    Rename(String),
    Copy(String),
    Folder(String),
}

/// What is to be deleted.
#[derive(Clone, PartialEq, Eq)]
pub enum Doomed {
    Run(u64),
    /// The history of one connection, or all of it.
    History(Option<String>),
    Saved(String),
    /// A folder with the saved queries in it.
    Folder(String),
}

/// One run.
pub struct Run {
    pub entry: u64,
    pub connection: String,
    pub database: String,
    pub time: Option<UtcTime>,
    /// The query; none when it is too long to be listed, or this version cannot read it.
    pub query: Option<Query>,
    /// The collection it read, with its wildcards.
    pub path: String,
    pub group: bool,
    /// This version cannot read it.
    pub unreadable: bool,
}

impl Run {
    pub(crate) fn of(view: EntryView) -> Self {
        let time = Timestamp::parse_rfc3339(&view.time).ok();
        let (path, group) = view.query.target.map_or_else(Default::default, |target| {
            (target.path, target.collection_group)
        });
        Self {
            entry: view.entry,
            connection: view.connection,
            database: view.database,
            time: time.map(|it| {
                UtcTime::from_millis_since_epoch(it.seconds().saturating_mul(MILLIS_PER_SECOND))
            }),
            query: view.text.and_then(|text| read_query(text.as_bytes()).ok()),
            path,
            group,
            unreadable: view.query.problem.is_some(),
        }
    }
}

/// The runs of one database, the newest first.
#[derive(Default)]
pub struct Runs {
    pub runs: Vec<Run>,
    pub unreadable: u64,
    pub session_only: bool,
}

/// Something that is read a page at a time and again when it may have changed. What was read
/// stays until the new is whole.
struct Pages<T, O> {
    load: Option<Load<T>>,
    reading: Option<(T, Invocation<O>)>,
    stale: bool,
    /// Counts what was read whole.
    revision: u64,
}

impl<T, O> Default for Pages<T, O> {
    fn default() -> Self {
        Self {
            load: None,
            reading: None,
            stale: true,
            revision: 0,
        }
    }
}

impl<T: Default, O> Pages<T, O> {
    fn begin(&mut self, ask: impl FnOnce() -> Invocation<O>) {
        if self.stale {
            self.stale = false;
            if !matches!(self.load, Some(Load::Ready(_))) {
                self.load = Some(Load::Loading);
            }
            self.reading = Some((T::default(), ask()));
        }
    }

    /// Takes in a page: `take` adds it to what is there and asks for the next, if any.
    fn follow(
        &mut self,
        what: impl FnOnce() -> String,
        take: impl FnOnce(&mut T, O) -> Option<Invocation<O>>,
    ) {
        let Some((_, reading)) = &mut self.reading else {
            return;
        };
        let Some(result) = ended(reading) else {
            return;
        };
        let Some((mut held, _)) = self.reading.take() else {
            return;
        };
        match result {
            Ok(page) => match take(&mut held, page) {
                Some(next) => self.reading = Some((held, next)),
                None => {
                    self.load = Some(Load::Ready(held));
                    self.revision = self.revision.wrapping_add(1);
                }
            },
            // The state of the saved data says why while it is not open.
            Err(error) if error.code() == STORE_UNAVAILABLE => {
                self.load = None;
                self.revision = self.revision.wrapping_add(1);
            }
            Err(error) => self.load = Some(Load::Failed(report(&error, &what()))),
        }
    }
}

/// The saved queries, by folder and name.
#[derive(Default)]
pub struct SavedQueries {
    pub queries: Vec<SavedQueryView>,
    pub folders: Vec<FolderView>,
    pub unreadable: u64,
    pub session_only: bool,
}

/// The end of a command whose result says nothing more.
type Pending = Box<dyn FnMut() -> Option<Result<(), Error>>>;

fn pending<T: 'static>(mut invocation: Invocation<T>) -> Pending {
    Box::new(move || ended(&mut invocation).map(|result| result.map(|_| ())))
}

/// The question before something is deleted.
pub struct Removing {
    pub what: Doomed,
    pub statement: Load<Statement>,
    /// How many runs or saved queries go.
    pub count: Option<u64>,
    /// What the engine wants as the confirmation: a number or a name that the user sees.
    confirm: String,
    /// Counts the questions, so that an answer is always to the one that was read.
    pub number: u64,
    waits: Option<Pending>,
}

/// Where a saved query runs (FS-056).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Database,
    /// The databases that are chosen.
    Databases,
    Connection,
    All,
}

impl Reach {
    pub const ALL: [Self; 4] = [Self::Database, Self::Databases, Self::Connection, Self::All];

    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Database => tr!("This database"),
            Self::Databases => tr!("Chosen databases"),
            Self::Connection => tr!("Every database of this connection's project"),
            Self::All => tr!("Every connection"),
        }
    }
}

/// The part of the form that a refusal is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    Folder,
    /// Those that are chosen.
    Databases,
    Whole,
}

/// The form in which something is named. A refusal keeps what was typed.
pub struct Saving {
    pub what: Naming,
    pub name: String,
    pub folder: String,
    pub reach: Reach,
    /// What [`Reach::Databases`] chooses from.
    pub databases: Picks,
    /// The IDs in the path of the collection are asked for when it runs.
    pub ask_ids: bool,
    /// Another saved query has the name, and may be replaced.
    pub taken: bool,
    pub problem: Option<(Part, String)>,
    /// What is saved: the query of a tab.
    query: Option<Query>,
    /// What the query of the tab was when the form was opened.
    mark: Option<Mark>,
    connection: String,
    /// Where that connection led when the form was opened.
    leads: Option<LeadsTo>,
    database: String,
    /// Counts the forms, so that a view takes each over anew.
    pub number: u64,
    waits: Option<Invocation<saved_queries::SaveOutput>>,
    moves: Option<Pending>,
}

impl Saving {
    #[must_use]
    pub const fn is_sending(&self) -> bool {
        self.waits.is_some() || self.moves.is_some()
    }

    /// Whether the query is new, so that it has to be said where it runs.
    #[must_use]
    pub const fn is_new(&self) -> bool {
        matches!(self.what, Naming::Written(_) | Naming::Run(_))
    }

    /// The path of the collection, when it lies below documents whose IDs could be asked for.
    #[must_use]
    pub fn path_with_ids(&self) -> Option<String> {
        let target = &self.query.as_ref()?.target;
        let ids = target
            .parent
            .iter()
            .any(|it| matches!(it, ParentSegment::Id(_)));
        (!target.all_descendants && ids)
            .then(|| format!("{}/{}", target.parent_text(), target.collection_id))
    }

    /// Takes over what was typed.
    pub fn change(&mut self, how: impl FnOnce(&mut Self)) {
        let stands = |it: &Self| {
            let chosen = it.databases.chosen();
            let chosen = chosen.map(|it| (it.connection.clone(), it.database.clone()));
            let chosen: Vec<_> = chosen.collect();
            (it.name.clone(), it.folder.clone(), it.reach, chosen)
        };
        let before = stands(self);
        how(self);
        if before != stands(self) {
            self.problem = None;
            self.taken = false;
        }
    }

    /// The query as it is saved, and its scope.
    fn as_saved(&self) -> (Option<Query>, ScopeParams) {
        let mut query = self.query.clone();
        let mut database = self.database.clone();
        if let Some(query) = &mut query {
            // The scope names the one database, which is the one that the query reads, or those
            // that are chosen instead of it.
            if matches!(self.reach, Reach::Database | Reach::Databases)
                && let Some(named) = query.database.take()
            {
                database = named;
            }
            if self.ask_ids {
                ask_for_ids(query);
            }
        }
        let scope = match self.reach {
            Reach::Database => ScopeParams::Databases(vec![DatabaseParams {
                connection: self.connection.clone(),
                database,
            }]),
            Reach::Databases => {
                let chosen = self.databases.chosen().map(|it| DatabaseParams {
                    connection: it.connection.clone(),
                    database: it.database.clone(),
                });
                ScopeParams::Databases(chosen.collect())
            }
            Reach::Connection => ScopeParams::Connection(self.connection.clone()),
            Reach::All => ScopeParams::All,
        };
        (query, scope)
    }

    /// Why the databases that are chosen cannot be a scope.
    fn refuses_databases(&self) -> Option<String> {
        if self.reach != Reach::Databases || !self.is_new() {
            return None;
        }
        match self.databases.chosen().count() {
            0 => Some(tr!("Choose at least one database.")),
            count if count > MAX_TARGETS => Some(tr!(
                "A query runs on at most {limit} databases at once.",
                limit = MAX_TARGETS.to_string()
            )),
            _ => None,
        }
    }

    /// Lets go of the databases of the connection `id`, which leads elsewhere now. A query that is
    /// to be saved for that connection, or for a database of it, is not saved for what took its
    /// place: the engine refuses it by the place the form was opened for.
    fn leads_elsewhere(&mut self, id: &str) {
        if self.is_new() && self.connection == id && self.states_place() {
            self.problem = Some((Part::Whole, scope_elsewhere()));
        }
        if self.databases.let_go(id) && self.reach == Reach::Databases {
            self.problem = Some((
                Part::Databases,
                tr!("A chosen connection leads elsewhere now, and its databases are left out."),
            ));
        }
    }

    /// Whether the scope names the connection of the tab, or a database of it.
    const fn states_place(&self) -> bool {
        matches!(self.reach, Reach::Database | Reach::Connection)
    }

    fn send(&mut self, engine: &Invoker, replace: bool) {
        self.taken = false;
        self.problem = self.refuses_databases().map(|it| (Part::Databases, it));
        if self.problem.is_some() {
            return;
        }
        let name = Some(self.name.clone());
        // One that is replaced stays in its folder, unless another is written.
        let stays = replace && self.folder.trim().is_empty();
        let folder = (!stays).then(|| self.folder.clone());
        let params = match &self.what {
            Naming::Written(_) | Naming::Run(_) => {
                let (query, scope) = self.as_saved();
                saved_queries::SaveParams {
                    name,
                    folder,
                    scope: Some(scope),
                    query: query.map(|it| write_query(&it, Style::Compact).into()),
                    history: match self.what {
                        Naming::Run(entry) => Some(entry),
                        _ => None,
                    },
                    replace,
                    // A run names the database it was in, instead of which one is chosen.
                    keep_database: (self.reach == Reach::Databases).then_some(KeepDatabase::Scope),
                    ..Default::default()
                }
            }
            Naming::Rename(id) => saved_queries::SaveParams {
                id: Some(id.clone()),
                name,
                folder,
                ..Default::default()
            },
            Naming::Copy(id) => {
                let params = saved_queries::DuplicateParams {
                    id: id.clone(),
                    name: self.name.clone(),
                };
                self.waits = Some(engine.call::<saved_queries::Duplicate>(params));
                return;
            }
            Naming::Folder(old) => {
                let params = saved_queries::MoveFolderParams {
                    folder: old.clone(),
                    to: self.folder.clone(),
                };
                self.moves = Some(pending(engine.call::<saved_queries::MoveFolder>(params)));
                return;
            }
        };
        let mut given = Given::default();
        if self.is_new()
            && self.states_place()
            && let Some(leads) = &self.leads
        {
            given = given.prepared_for(leads.clone());
        }
        self.waits = Some(engine.call_confirming::<saved_queries::Save>(params, given));
    }

    /// What the tab learns once its query is `saved`.
    fn saved(&self, saved: saved_queries::SaveOutput) -> Option<News> {
        let (Naming::Written(tab), Some(mark), Some(written), (Some(mut query), _)) =
            (&self.what, &self.mark, &self.query, self.as_saved())
        else {
            return None;
        };
        let named = query.database.take();
        query.database.clone_from(&written.database);
        let origin = Origin {
            id: saved.id,
            name: saved.name,
            query,
            named,
            reads: self.ask_ids.then(|| written.target.clone()),
        };
        Some(News::Saved(*tab, mark.clone(), origin))
    }

    fn refuse(&mut self, error: &Error) {
        let code = error.code();
        let rule = error.fact(wire!("rule")).and_then(|it| it.as_text());
        let part = if code == saved_queries::NAME_INVALID || code == saved_queries::NAME_EXISTS {
            Part::Name
        } else if code == saved_queries::FOLDER_INVALID {
            Part::Folder
        } else {
            Part::Whole
        };
        let hidden = rule == Some(wire!("hidden_character"));
        let limit = saved_queries::MAX_NAME_CHARACTERS.to_string();
        let message = if hidden {
            tr!("It holds a character that is not seen. Type it anew.")
        } else if code == saved_queries::NAME_EXISTS {
            self.taken = self.is_new();
            tr!("A saved query of the same scope has this name.")
        } else if code == saved_queries::NAME_INVALID {
            tr!("Enter a name of at most {limit} characters.", limit = limit)
        } else if rule == Some(wire!("too_deep")) {
            tr!(
                "Folders go at most {limit} deep.",
                limit = saved_queries::MAX_FOLDER_DEPTH.to_string()
            )
        } else if rule == Some(wire!("name_too_long")) {
            tr!(
                "The name of a folder has at most {limit} characters.",
                limit = limit
            )
        } else if rule == Some(wire!("into_itself")) {
            tr!("A folder cannot be moved into itself.")
        } else if code == saved_queries::FOLDER_INVALID {
            tr!("Write folders as one/two, each with a name.")
        } else if code == saved_queries::TOO_MANY {
            tr!(
                "There are {limit} saved queries, which is the most. Delete one first.",
                limit = saved_queries::MAX_QUERIES.to_string()
            )
        } else if code.as_str() == wire!("connections.changed_meanwhile") {
            scope_elsewhere()
        } else {
            failure(error).message
        };
        self.problem = Some((part, message));
    }
}

/// Why a query is not saved for a connection that leads elsewhere than when the form was opened.
fn scope_elsewhere() -> String {
    tr!(
        "The connection leads elsewhere now, so the query is not saved for it. Save it for every \
         connection, or close this and save it from its tab again."
    )
}

/// Makes the IDs of the documents in the path of `query` wildcards, named after the collection
/// each is in (FS-056).
fn ask_for_ids(query: &mut Query) {
    let mut names: Vec<String> = Vec::new();
    let mut above = String::new();
    for (at, segment) in query.target.parent.iter_mut().enumerate() {
        let text = match segment {
            ParentSegment::Id(id) => id.clone(),
            ParentSegment::Wildcard(name) => {
                names.push(name.clone());
                continue;
            }
        };
        if at & 1 == 0 {
            above = text;
            continue;
        }
        let one = above.strip_suffix(wire!("s")).unwrap_or(&above);
        let plain: String = one
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        let first = if plain.starts_with(|c: char| c.is_ascii_alphabetic()) {
            format!("{plain}_{}", wire!("id"))
        } else {
            wire!("document_id").to_owned()
        };
        let mut name = first.clone();
        let mut number = 1_usize;
        while names.contains(&name) {
            number = number.saturating_add(1);
            name = format!("{first}{number}");
        }
        names.push(name.clone());
        *segment = ParentSegment::Wildcard(name);
    }
}

/// The saved query that the query of a tab was opened from or saved as.
#[derive(Clone)]
pub struct Origin {
    pub id: String,
    pub name: String,
    /// The query as it is saved, naming its database as the tab does.
    pub query: Query,
    /// The database that the saved query names.
    pub named: Option<String>,
    /// What the tab reads where the saved query asks for the documents in its path.
    pub reads: Option<Target>,
}

impl Origin {
    /// `written` as it is saved: it still asks for the documents that it was saved to ask for.
    #[must_use]
    pub fn as_saved(&self, written: &Query) -> Query {
        let mut query = written.clone();
        if self.reads.as_ref() == Some(&query.target) {
            query.target.clone_from(&self.query.target);
        }
        query
    }
}

/// Which query a tab holds: another one that takes its place has another mark (ARC-047).
pub(super) type Mark = Arc<()>;

/// What was in front when the user asked for a query.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct InFront {
    pub tab: TabId,
    pub connection: String,
    pub spot: Option<Spot>,
}

/// Where a saved query runs that names the database `named`, asked for from `front`: the
/// connection, and the database unless it is the connection's default; or why nowhere.
fn place_for(
    scope: &ScopeView,
    used: &DatabaseUse,
    named: Option<String>,
    front: Option<&InFront>,
    connections: &Connections,
) -> Result<(String, Option<String>), String> {
    let not_opened = |why: String| tr!("The query was not opened. {why}", why = why);
    let gone = || match unread_in(scope, connections) {
        Some(why) => not_opened(why),
        None => {
            tr!("The query was not opened: its connection is not saved any more, or none is open.")
        }
    };
    let here = front.and_then(|front| front.spot.as_ref());
    let here = here.map(|spot| (spot.connection.as_str(), spot.database.as_str()));
    match scope {
        ScopeView::All => {
            let front = front.ok_or_else(gone)?;
            let database = named.or_else(|| here.map(|(_, it)| it.to_owned()));
            Ok((front.connection.clone(), database))
        }
        ScopeView::Connection(on) => {
            let here = here.filter(|(connection, _)| *connection == on.id);
            let database = named.or_else(|| here.map(|(_, it)| it.to_owned()));
            Ok((on.id.clone(), database))
        }
        ScopeView::Databases(scope) => {
            // Where the user looks is not left for another database that costs reads.
            let looked_at = scope
                .iter()
                .any(|on| here == Some((on.connection.as_str(), on.database.as_str())));
            let away = here.filter(|_| looked_at);
            if let Some(why) = away.and_then(|(connection, _)| connections.unread(connection)) {
                return Err(not_opened(why));
            }
            let all = used.runs_on.iter();
            let all: Vec<(&str, &str)> = all
                .filter_map(|on| Some((on.connection.as_deref()?, on.database.as_deref()?)))
                .collect();
            let there = |(connection, database): (&str, &str)| {
                Ok((connection.to_owned(), Some(database.to_owned())))
            };
            // The one that the user looks at, or the only one it can mean.
            if let Some(here) = here.filter(|here| all.contains(here)) {
                return there(here);
            }
            let mut near = all
                .iter()
                .filter(|(connection, _)| front.is_some_and(|it| it.connection == *connection));
            match (all.as_slice(), near.next(), near.next()) {
                ([], ..) => Err(gone()),
                ([only], ..) | (_, Some(only), None) => there(*only),
                _ => Err(tr!(
                    "The query was not opened: it is saved for several databases. Open a \
                     collection of the one it should read, and then the query again."
                )),
            }
        }
    }
}

/// Why nothing of this is kept once `FireCraft` is closed (SEC-079).
#[must_use]
pub fn session_words() -> String {
    tr!(
        "Kept until FireCraft is closed: it was not opened at the root of this site, whose other \
         pages could use what is saved."
    )
}

/// Whether a connection is left on which `query` can run.
#[must_use]
pub fn has_place(query: &SavedQueryView) -> bool {
    match &query.scope {
        ScopeView::All => true,
        ScopeView::Connection(on) => on.unresolved.is_none(),
        ScopeView::Databases(all) => all.iter().any(|on| on.unresolved.is_none()),
    }
}

/// Why `query` can run on no connection now.
pub struct NoPlace {
    /// Its connection only cannot be read now, or one of them (LOC-015), and why.
    pub unread: Option<String>,
}

impl NoPlace {
    /// Why, in a sentence.
    #[must_use]
    pub fn why(&self) -> String {
        self.unread
            .clone()
            .unwrap_or_else(|| tr!("The connection it was saved for is not here any more."))
    }
}

/// Why none of `connections` is there on which `query` can run; none when one is.
#[must_use]
pub fn no_place(query: &SavedQueryView, connections: &Connections) -> Option<NoPlace> {
    let unread = unread_in(&query.scope, connections);
    let is_there = match &query.scope {
        ScopeView::Databases(all) => all
            .iter()
            .any(|on| on.unresolved.is_none() && connections.unread(&on.connection).is_none()),
        _ => has_place(query) && unread.is_none(),
    };
    (!is_there).then_some(NoPlace { unread })
}

/// Why one of the connections of `scope` cannot be read now; none when none is only that.
fn unread_in(scope: &ScopeView, connections: &Connections) -> Option<String> {
    match scope {
        ScopeView::All => None,
        ScopeView::Connection(on) => connections.unread(&on.id),
        ScopeView::Databases(all) => {
            let mut all = all.iter();
            all.find_map(|on| connections.unread(&on.connection))
        }
    }
}

/// A query that was read to be opened.
pub(super) struct Found {
    pub query: Query,
    /// What was given to the run; none for a saved query, which was not answered.
    pub answers: Option<Answers>,
    pub connection: String,
    /// None for the default database.
    pub database: Option<String>,
    /// What was in front when it was asked for.
    pub front: Option<InFront>,
    pub origin: Option<Origin>,
    pub run: bool,
    /// The databases it is saved for, when it runs on those (FS-212).
    pub scope: Option<Vec<DatabaseView>>,
}

/// What was given to a run, as the history keeps it.
pub(super) fn answers_of(kept: query_history::AnswersView) -> Answers {
    let values = kept.values.iter().filter_map(|(name, text)| {
        let json = super::query::index::part_of(text)?;
        let value = firecraft_model::firestore::rest::read_value(&json).ok()?;
        Some((name.clone(), value))
    });
    Answers {
        values: values.collect(),
        wildcards: kept.wildcards,
    }
}

enum Fetch {
    Run(Invocation<query_history::GetOutput>),
    Saved(Invocation<saved_queries::GetOutput>),
}

struct Opening {
    fetch: Fetch,
    run: bool,
    /// It runs on the databases that it is saved for.
    on_scope: bool,
    front: Option<InFront>,
}

/// The query of a tab, on its way to the saved query it came from.
struct Changing {
    tab: TabId,
    mark: Mark,
    /// The saved query as it is with the changes.
    origin: Origin,
    running: Invocation<saved_queries::SaveOutput>,
}

/// The runs of a database, by its connection and its ID.
type RunPages = Pages<Runs, query_history::ListOutput>;

/// See the module documentation.
#[derive(Default)]
pub struct Library {
    runs: HashMap<(String, String), RunPages>,
    saved: Pages<SavedQueries, saved_queries::ListOutput>,
    /// The folders that are folded in the navigator.
    folded: HashSet<String>,
    opening: Option<Opening>,
    pub removing: Option<Removing>,
    deleting: Vec<(Doomed, Pending)>,
    pub saving: Option<Saving>,
    changing: Vec<Changing>,
    /// Those that are saved in one step.
    quick: Vec<Quick>,
    /// The one of them that was saved last, until the view has said it.
    named: Option<(String, String)>,
    /// The time on this device to the second, for a name.
    pub(in super::super) now: String,
    /// What did not work, until the user has read it.
    pub problem: Option<ErrorReport>,
    /// What was done, for the view to say once.
    pub done: Option<String>,
    number: u64,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("library"))
            .field(wire!("databases"), &self.runs.len())
            .field(wire!("saving"), &self.saving.is_some())
            .field(wire!("removing"), &self.removing.is_some())
            .finish_non_exhaustive()
    }
}

/// What a tab learns of its query.
pub(super) enum News {
    /// The query that the tab held is saved.
    Saved(TabId, Mark, Origin),
}

impl Library {
    /// The runs of `database`; none until a tab asked for them.
    #[must_use]
    pub fn runs(&self, connection: &str, database: &str) -> Option<&Load<Runs>> {
        let of = (connection.to_owned(), database.to_owned());
        self.runs.get(&of)?.load.as_ref()
    }

    /// The saved queries; none while there is no place to read them from.
    #[must_use]
    pub const fn saved(&self) -> Option<&Load<SavedQueries>> {
        self.saved.load.as_ref()
    }

    #[must_use]
    pub fn query(&self, id: &str) -> Option<&SavedQueryView> {
        let saved = self.saved()?.ready()?;
        saved.queries.iter().find(|query| query.id == id)
    }

    /// The saved queries that can run on `connection`, and those that no saved connection is
    /// left for, which can only be renamed and deleted.
    pub fn saved_for<'a>(
        &'a self,
        connection: &'a str,
    ) -> impl Iterator<Item = &'a SavedQueryView> {
        let saved = self.saved().and_then(Load::ready);
        let saved = saved.into_iter().flat_map(|saved| &saved.queries);
        saved.filter(move |query| match &query.scope {
            ScopeView::All => true,
            ScopeView::Connection(on) => on.id == connection || on.unresolved.is_some(),
            ScopeView::Databases(all) => {
                all.iter().any(|on| on.connection == connection) || !has_place(query)
            }
        })
    }

    /// Whether what is saved now is gone once `FireCraft` is closed (SEC-079).
    #[must_use]
    pub fn session_only(&self) -> bool {
        let saved = self.saved().and_then(Load::ready);
        saved.is_some_and(|saved| saved.session_only)
    }

    #[must_use]
    pub fn is_folded(&self, folder: &str) -> bool {
        self.folded.contains(folder)
    }

    #[must_use]
    pub const fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// A run may have been added.
    pub(super) fn ran(&mut self, connection: &str, database: &str) {
        let of = (connection.to_owned(), database.to_owned());
        if let Some(runs) = self.runs.get_mut(&of) {
            runs.stale = true;
        }
    }

    pub(in crate::app::front) fn read_again(&mut self) {
        self.saved.stale = true;
        self.runs.values_mut().for_each(|runs| runs.stale = true);
    }

    /// Takes in what the engine did. The runs are read of the databases in `shown`.
    pub(super) fn follow(
        &mut self,
        engine: &Invoker,
        known: &Connections,
        state: &StoreState,
        changes: &Changes,
        shown: &HashSet<(String, String)>,
    ) -> (Option<Found>, Vec<News>) {
        let connections = &changes.connections;
        if changes.store
            || changes.erased
            || changes.retention
            || !changes.cleared.is_empty()
            || connections.reloaded
            || !connections.appeared.is_empty()
            || !connections.went.is_empty()
        {
            self.read_again();
        }
        self.follow_removals(engine, known);
        let mut news = self.follow_saves();
        self.follow_quick(engine, &mut news);
        // What was just changed is read again at once: nothing else may wake the interface.
        self.read(engine, state, shown);
        (self.follow_opening(known), news)
    }

    /// Reads what is shown and was not read, or may have changed since.
    pub(super) fn read(
        &mut self,
        engine: &Invoker,
        state: &StoreState,
        shown: &HashSet<(String, String)>,
    ) {
        self.runs.retain(|of, _| shown.contains(of));
        for of in shown {
            self.runs.entry(of.clone()).or_default();
        }
        for ((connection, database), runs) in &mut self.runs {
            let ask = |before| {
                engine.call::<query_history::List>(query_history::ListParams {
                    connection: Some(connection.clone()),
                    database: Some(database.clone()),
                    limit: Some(PAGE),
                    before,
                    ..Default::default()
                })
            };
            runs.begin(|| ask(None));
            runs.follow(
                || tr!("The history could not be read."),
                |held, page| {
                    held.runs.extend(page.entries.into_iter().map(Run::of));
                    held.unreadable = page.unreadable;
                    held.session_only = page.session_only;
                    page.next.map(|next| ask(Some(next)))
                },
            );
        }
        if matches!(state, StoreState::Closed) {
            let had = u64::from(self.saved.load.is_some());
            self.saved = Pages {
                revision: self.saved.revision.wrapping_add(had),
                ..Pages::default()
            };
        } else {
            let ask = |offset| {
                engine.call::<saved_queries::List>(saved_queries::ListParams {
                    limit: Some(PAGE),
                    offset,
                    ..Default::default()
                })
            };
            self.saved.begin(|| ask(0));
            self.saved.follow(
                || tr!("The saved queries could not be read."),
                |held, page| {
                    held.queries.extend(page.queries);
                    held.folders = page.folders;
                    held.unreadable = page.unreadable;
                    held.session_only = page.session_only;
                    page.next.map(ask)
                },
            );
        }
    }

    // ----- opening ------------------------------------------------------------------------------

    pub(super) fn open_run(
        &mut self,
        engine: &Invoker,
        entry: u64,
        run: bool,
        front: Option<InFront>,
    ) {
        let params = query_history::EntryParams { entry };
        let fetch = Fetch::Run(engine.call::<query_history::Get>(params));
        self.opening = Some(Opening {
            fetch,
            run,
            on_scope: false,
            front,
        });
    }

    pub(super) fn open_saved(
        &mut self,
        engine: &Invoker,
        id: &str,
        run: bool,
        front: Option<InFront>,
    ) {
        let params = saved_queries::IdParams { id: id.to_owned() };
        let fetch = Fetch::Saved(engine.call::<saved_queries::Get>(params));
        self.opening = Some(Opening {
            fetch,
            run,
            on_scope: false,
            front,
        });
    }

    /// Reads the saved query `id` to run it on the databases that it is saved for.
    pub(super) fn open_on_scope(&mut self, engine: &Invoker, id: &str, front: Option<InFront>) {
        self.open_saved(engine, id, true, front);
        if let Some(opening) = &mut self.opening {
            opening.on_scope = true;
        }
    }

    fn follow_opening(&mut self, connections: &Connections) -> Option<Found> {
        let opening = self.opening.as_mut()?;
        let found = match &mut opening.fetch {
            Fetch::Run(running) => ended(running)?.map(|got| {
                let query = read_query(got.text.as_bytes()).ok();
                let place = Ok((got.run.connection, Some(got.run.database)));
                (query, Some(got.answers), place, None, (true, None))
            }),
            Fetch::Saved(running) => ended(running)?.map(|got| {
                let query = read_query(got.text.as_bytes()).ok();
                let named = query.as_ref().and_then(|query| query.database.clone());
                let (saved, front) = (got.saved, opening.front.as_ref());
                let mut place =
                    place_for(&saved.scope, &saved.databases, named, front, connections);
                let mut scope = None;
                if let ScopeView::Databases(all) = &saved.scope
                    && opening.run
                    && all.len() > 1
                    && (opening.on_scope || place.is_err())
                    && let Some(first) = all.iter().find(|on| {
                        on.unresolved.is_none() && connections.unread(&on.connection).is_none()
                    })
                {
                    place = Ok((first.connection.clone(), Some(first.database.clone())));
                    scope = Some(all.clone());
                }
                // One whose text names another database than its scope is looked at first.
                let may_run = !saved.databases.needs_choice;
                let origin = Some((saved.id, saved.name));
                (query, None, place, origin, (may_run, scope))
            }),
        };
        let Opening { run, front, .. } = self.opening.take()?;
        let (query, answers, place, origin, (may_run, scope)) = match found {
            Ok(found) => found,
            Err(error) => {
                self.problem = Some(report(&error, &tr!("The query was not opened.")));
                return None;
            }
        };
        let Some(mut query) = query else {
            self.problem = Some(said(tr!(
                "The query was not opened: this version of FireCraft cannot read it."
            )));
            return None;
        };
        let (connection, database) = match place {
            Ok(place) => place,
            Err(why) => {
                self.problem = Some(said(why));
                return None;
            }
        };
        // The tab is of that database.
        let named = query.database.take();
        Some(Found {
            answers: answers.map(answers_of),
            origin: origin.map(|(id, name)| Origin {
                id,
                name,
                query: query.clone(),
                named,
                reads: None,
            }),
            query,
            connection,
            database,
            front,
            run: run && may_run,
            scope,
        })
    }

    // ----- deleting -----------------------------------------------------------------------------

    /// Asks what deleting `what` removes.
    pub(super) fn ask_delete(&mut self, engine: &Invoker, connections: &Connections, what: Doomed) {
        let confirm = match &what {
            Doomed::Run(entry) => entry.to_string(),
            Doomed::History(None) => wire!("query_history").to_owned(),
            Doomed::History(Some(id)) => connections
                .known(id)
                .map(|view| view.name.clone())
                .unwrap_or_default(),
            Doomed::Saved(id) => self.query(id).map(|it| it.name.clone()).unwrap_or_default(),
            Doomed::Folder(folder) => folder.clone(),
        };
        let asks = delete(engine, &what, None);
        self.number = self.number.wrapping_add(1);
        self.removing = Some(Removing {
            what,
            confirm,
            number: self.number,
            statement: Load::Loading,
            count: None,
            waits: Some(asks),
        });
    }

    /// The user confirmed what was asked.
    pub(super) fn confirm_delete(&mut self, engine: &Invoker) {
        if let Some(removing) = &self.removing
            && let Load::Ready(statement) = &removing.statement
        {
            let running = delete(engine, &removing.what, Some(statement));
            self.deleting.push((removing.what.clone(), running));
            self.removing = None;
        }
    }

    fn follow_removals(&mut self, engine: &Invoker, connections: &Connections) {
        if let Some(removing) = &mut self.removing
            && let Some(result) = removing.waits.as_mut().and_then(|waits| waits())
        {
            removing.waits = None;
            removing.take(result);
        }
        let mut over = Vec::new();
        self.deleting.retain_mut(|(what, running)| {
            let result = running();
            let runs = result.is_none();
            over.extend(result.map(|result| (what.clone(), result)));
            runs
        });
        for (what, result) in over {
            match result {
                Ok(()) => {
                    self.done = Some(match what {
                        Doomed::Run(_) => tr!("The run was deleted from the history."),
                        Doomed::History(_) => tr!("The history was cleared."),
                        Doomed::Saved(_) => tr!("The saved query was deleted."),
                        Doomed::Folder(_) => {
                            tr!("The folder and its saved queries were deleted.")
                        }
                    });
                    self.read_again();
                }
                // What confirms it changed since, such as a name: it is asked again, unless the
                // user is asked about something else by now.
                Err(error) if error.code() == CONFIRMATION_REQUIRED && self.removing.is_none() => {
                    self.ask_delete(engine, connections, what);
                    self.read_again();
                    // The refusal says itself what goes now, and that this is not what was shown.
                    if error.fact(wire!("outdated")).is_some()
                        && let Some(removing) = &mut self.removing
                    {
                        removing.waits = None;
                        removing.take(Err(error));
                    }
                }
                Err(error) => self.problem = Some(failure(&error)),
            }
        }
    }

    // ----- saving -------------------------------------------------------------------------------

    /// Opens the form for `what`. `written` is the query of the tab.
    pub(super) fn name(
        &mut self,
        what: Naming,
        written: Option<(Query, Mark)>,
        view: Option<&ConnectionView>,
        database: Option<String>,
        databases: Picks,
    ) {
        let (mut name, mut folder) = (String::new(), String::new());
        match &what {
            Naming::Written(_) | Naming::Run(_) => {}
            Naming::Rename(id) | Naming::Copy(id) => {
                let Some(saved) = self.query(id) else {
                    return;
                };
                folder.clone_from(&saved.folder);
                name = if matches!(what, Naming::Copy(_)) {
                    tr!("{name} (copy)", name = saved.name.as_str())
                } else {
                    saved.name.clone()
                };
            }
            Naming::Folder(old) => folder.clone_from(old),
        }
        self.number = self.number.wrapping_add(1);
        let default_database = view
            .map(|it| it.default_database.clone())
            .unwrap_or_default();
        // A run is saved by its number: the engine has all of its query.
        let written = written.filter(|_| matches!(what, Naming::Written(_)));
        let (query, mark) = written.unzip();
        self.saving = Some(Saving {
            query,
            mark,
            what,
            name,
            folder,
            reach: Reach::Database,
            databases,
            ask_ids: false,
            taken: false,
            problem: None,
            connection: view.map(|it| it.id.clone()).unwrap_or_default(),
            leads: view.map(LeadsTo::of),
            database: database.unwrap_or(default_database),
            number: self.number,
            waits: None,
            moves: None,
        });
    }

    /// The connection `id` leads elsewhere: a form chooses no database of the one before.
    pub(super) fn leads_elsewhere(&mut self, id: &str) {
        if let Some(saving) = &mut self.saving {
            saving.leads_elsewhere(id);
        }
    }

    /// The user confirmed the form; with `replace`, over the saved query that has the name.
    pub(super) fn confirm_save(&mut self, engine: &Invoker, replace: bool) {
        if let Some(saving) = self.saving.as_mut().filter(|it| !it.is_sending()) {
            saving.send(engine, replace);
        }
    }

    /// Writes `query` over that of the saved query `origin`, for `tab`.
    pub(super) fn save_changes(
        &mut self,
        engine: &Invoker,
        (tab, mark): (TabId, Mark),
        origin: &Origin,
        written: &Query,
    ) {
        // The tab is of one database; which one the saved query names stays its own.
        // Another target is saved as it is written, and asks for nothing in its place.
        let reads = origin.reads.clone();
        let reads = reads.filter(|reads| *reads == written.target);
        let written = origin.as_saved(written);
        let mut query = written.clone();
        query.database.clone_from(&origin.named);
        let running = engine.call::<saved_queries::Save>(saved_queries::SaveParams {
            id: Some(origin.id.clone()),
            query: Some(write_query(&query, Style::Compact).into()),
            ..Default::default()
        });
        self.changing.push(Changing {
            tab,
            mark,
            origin: Origin {
                query: written,
                reads,
                ..origin.clone()
            },
            running,
        });
    }

    fn follow_saves(&mut self) -> Vec<News> {
        let mut news = Vec::new();
        let mut over = Vec::new();
        for mut changing in std::mem::take(&mut self.changing) {
            match ended(&mut changing.running) {
                Some(result) => over.push((changing, result)),
                None => self.changing.push(changing),
            }
        }
        for (changing, result) in over {
            match result {
                Ok(saved) => {
                    self.done = Some(tr!("The changes were saved."));
                    let origin = Origin {
                        id: saved.id,
                        name: saved.name,
                        ..changing.origin
                    };
                    news.push(News::Saved(changing.tab, changing.mark, origin));
                    self.saved.stale = true;
                }
                Err(error) => {
                    let what = tr!("The changes were not saved. The query is still in its tab.");
                    self.problem = Some(report(&error, &what));
                }
            }
        }
        let Some(saving) = &mut self.saving else {
            return news;
        };
        if let Some(result) = saving.moves.as_mut().and_then(|moves| moves()) {
            saving.moves = None;
            match result {
                Ok(()) => {
                    self.saving = None;
                    self.saved.stale = true;
                }
                Err(error) => saving.refuse(&error),
            }
            return news;
        }
        let Some(result) = saving.waits.as_mut().and_then(ended) else {
            return news;
        };
        saving.waits = None;
        match result {
            Ok(saved) => {
                news.extend(saving.saved(saved));
                if saving.is_new() {
                    self.done = Some(tr!("The query was saved."));
                }
                self.saving = None;
                self.saved.stale = true;
            }
            Err(error) => saving.refuse(&error),
        }
        news
    }

    pub(super) fn fold(&mut self, folder: String) {
        if !self.folded.remove(&folder) {
            self.folded.insert(folder);
        }
    }
}

impl Removing {
    /// What the engine said of a deletion that was not confirmed yet.
    fn take(&mut self, result: Result<(), Error>) {
        if let Err(error) = &result {
            let count = [wire!("entries"), wire!("queries")].map(|name| error.fact(name));
            self.count = count.into_iter().flatten().find_map(|fact| match fact {
                FactValue::Unsigned(count) => Some(count),
                _ => None,
            });
        }
        let confirm = self.confirm.clone();
        self.statement = statement_by(result, |error| Statement::with(error, confirm));
    }
}

/// Deletes `what` with what was confirmed, or asks what it removes.
fn delete(engine: &Invoker, what: &Doomed, confirmed: Option<&Statement>) -> Pending {
    let given = confirmed.map(Statement::given).unwrap_or_default();
    match what {
        Doomed::Run(entry) => {
            let params = query_history::EntryParams { entry: *entry };
            pending(engine.call_confirming::<query_history::Delete>(params, given))
        }
        Doomed::History(connection) => {
            let connection = connection.clone();
            let params = query_history::ClearParams { connection };
            pending(engine.call_confirming::<query_history::Clear>(params, given))
        }
        Doomed::Saved(id) => {
            let params = saved_queries::IdParams { id: id.clone() };
            pending(engine.call_confirming::<saved_queries::Delete>(params, given))
        }
        Doomed::Folder(folder) => {
            let folder = folder.clone();
            let params = saved_queries::DeleteFolderParams { folder };
            pending(engine.call_confirming::<saved_queries::DeleteFolder>(params, given))
        }
    }
}
