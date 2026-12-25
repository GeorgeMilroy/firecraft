//! Go to path (UX-026, FS-007) and going to a document of a collection by its ID (FS-200): what
//! completes the text that is typed, read from the names that listings saw on this device, and
//! what the text names. Nothing here sends a request; opening what was chosen does.

use std::collections::{BTreeSet, HashMap};

use firecraft_engine::commands::known_names::{List, ListOutput, ListParams, MAX_NAMES};
use firecraft_engine::connections::view::{ConnectionView, ResourceKindName};
use firecraft_engine::firestore::PATH_INVALID;
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::firestore::{
    AnyPath, DEFAULT_DATABASE_ID, DatabaseName, DocumentPath, IdRule, PathError, PathRule, check_id,
};

use super::Front;
use super::firestore::is_offered;
use super::firestore::spot::{Spot, SpotKind};
use crate::app::connections::{matches, usable};
use crate::app::following::all_ended;
use crate::data_views::value::inert;
use crate::tokens::data::NAMED_SEGMENT;
use crate::wire;

/// Which names were asked for: the databases of the connection, or the collections of one of
/// them, that begin with a text.
type Asked = (Option<String>, String);

/// Where the text that is typed is read.
#[derive(Clone, PartialEq, Eq)]
enum Base {
    /// The view in front belongs to no connection: one is chosen first.
    Asks,
    /// A path in this database, or one that begins with the ID of another of its connection.
    Path { spot: Spot, project: String },
    /// The ID of a document in this collection.
    Document { spot: Spot, project: String },
}

/// What completes the segment that is typed.
#[derive(Clone, PartialEq, Eq)]
pub struct Completion {
    /// The whole text with it.
    pub text: String,
    pub kind: SpotKind,
    /// The database it is in, or is.
    pub database: String,
}

/// The kind only: names are the project's data (SEC-091).
impl std::fmt::Debug for Completion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(wire!("completion"))
            .field(&self.kind)
            .finish()
    }
}

/// What the typed text names.
#[derive(Clone, PartialEq, Eq)]
pub enum Typed {
    /// Nothing is typed.
    Nothing,
    /// The names that decide how it is read are still being read on this device.
    Waits,
    Opens(Spot),
    /// It can be read in more than one way, and the user chooses.
    Either(Vec<Spot>),
    /// The rule it breaks, in words.
    Refused(String),
}

/// Which it is, only: the places, and the part of the path that a refusal quotes, are the
/// project's data (SEC-091).
impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Nothing => wire!("nothing"),
            Self::Waits => wire!("waits"),
            Self::Opens(_) => wire!("opens"),
            Self::Either(_) => wire!("either"),
            Self::Refused(_) => wire!("refused"),
        })
    }
}

/// See the module documentation.
pub struct Going {
    base: Base,
    typed: String,
    answers: HashMap<Asked, Option<ListOutput>>,
    reading: Vec<(Asked, Invocation<ListOutput>)>,
    /// The databases that were known when it was last asked how the text is read.
    databases: BTreeSet<String>,
}

/// Counts only: what is typed and known is the project's data (SEC-091).
impl std::fmt::Debug for Going {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("going"))
            .field(wire!("typed"), &self.typed.len())
            .field(wire!("answers"), &self.answers.len())
            .finish_non_exhaustive()
    }
}

fn segment_words(rule: IdRule) -> String {
    match rule {
        IdRule::Empty => tr!("it is empty."),
        IdRule::TooLong => tr!("an ID has at most 1,500 bytes."),
        IdRule::Slash => tr!("an ID cannot hold a slash."),
        IdRule::Dot | IdRule::DotDot => tr!("an ID cannot be one or two dots alone."),
        IdRule::Reserved => {
            tr!("an ID cannot begin and end with two underscores; Firestore reserves them.")
        }
    }
}

/// Why the path `text` was refused, naming the segment and the rule (FS-007).
fn refused(text: &str, error: PathError) -> String {
    let why = match error.rule {
        PathRule::Id(rule) => {
            let segment = text.split('/').nth(error.segment.saturating_sub(1));
            let segment = segment.unwrap_or_default();
            let (shown, _) = inert(&segment.chars().take(NAMED_SEGMENT).collect::<String>());
            if segment.is_empty() {
                tr!("Segment {number} is empty.", number = error.segment)
            } else if segment.chars().count() > NAMED_SEGMENT {
                tr!(
                    "Segment {number}, “{segment}…”: {rule}",
                    number = error.segment,
                    segment = shown,
                    rule = segment_words(rule)
                )
            } else {
                tr!(
                    "Segment {number}, “{segment}”: {rule}",
                    number = error.segment,
                    segment = shown,
                    rule = segment_words(rule)
                )
            }
        }
        PathRule::NameTooLong => {
            tr!("The name of a document, with its project and database, has at most 6 KiB.")
        }
        PathRule::TooDeep => tr!("A path passes through at most 100 collections."),
        PathRule::NotDocument => tr!("This is the path of a collection, not of a document."),
        PathRule::NotCollection => tr!("This is the path of a document, not of a collection."),
    };
    with_code(&why)
}

/// `why` with the code of the refusal.
fn with_code(why: &str) -> String {
    tr!("{why} Code {code}", why = why, code = PATH_INVALID.as_str())
}

/// A whole name as the interfaces of Firestore write it, which other tools show and copy:
/// `projects/{project}/databases/{database}/documents/{path}`.
struct WholeName<'a> {
    project: &'a str,
    database: &'a str,
    /// None when it ends with `documents`: the database is meant.
    path: Option<&'a str>,
}

impl<'a> WholeName<'a> {
    fn of(typed: &'a str) -> Option<Self> {
        let below = |text: &'a str, word: &str| -> Option<(&'a str, &'a str)> {
            text.strip_prefix(word)?.strip_prefix('/')?.split_once('/')
        };
        let (project, rest) = below(typed, wire!("projects"))?;
        let (database, rest) = below(rest, wire!("databases"))?;
        let path = rest.strip_prefix(wire!("documents"))?;
        let path = match path.strip_prefix('/') {
            None if path.is_empty() => None,
            path => Some(path?),
        };
        Some(Self {
            project,
            database,
            path,
        })
    }
}

/// The place that `path`, the end of what was `typed`, names in `database`. The segments of a
/// refusal are counted as they were typed.
fn read_end(
    typed: &str,
    path: Option<&str>,
    database: &Spot,
    project: &str,
) -> Result<Spot, PathError> {
    let Some(path) = path else {
        return Ok(database.clone());
    };
    read(path, database, project).map_err(|mut error| {
        if error.segment > 0 {
            let before = typed.get(..typed.len().saturating_sub(path.len()));
            let before = before.unwrap_or_default().matches('/').count();
            error.segment = error.segment.saturating_add(before);
        }
        error
    })
}

/// The place that `path` names in `database`.
fn read(path: &str, database: &Spot, project: &str) -> Result<Spot, PathError> {
    let parsed = AnyPath::parse(path)?;
    if let Some(name) = DatabaseName::new(project, &database.database) {
        parsed.check_limits(&name)?;
    }
    Ok(database.at(path))
}

/// The place that the whole name `whole`, which was `typed`, names, or why it is refused
/// (FS-007). `is_known` says whether the connection is known to have its database; none while
/// that is being read. Nothing is asked of the server for it.
fn read_whole(
    typed: &str,
    whole: &WholeName<'_>,
    spot: &Spot,
    project: &str,
    is_known: Option<bool>,
) -> Option<Result<Spot, String>> {
    let cut = |id: &str| inert(&id.chars().take(NAMED_SEGMENT).collect::<String>()).0;
    if whole.project != project {
        return Some(Err(with_code(&tr!(
            "This is a name in the project {other}, and the connection is one of {project}.",
            other = cut(whole.project),
            project = project
        ))));
    }
    if whole.database != spot.database && !is_known? {
        return Some(Err(with_code(&tr!(
            "This is a name in the database {database}, which is not known of this connection.",
            database = cut(whole.database)
        ))));
    }
    let database = Spot::database(&spot.connection, whole.database);
    let read = read_end(typed, whole.path, &database, project);
    Some(read.map_err(|error| refused(typed, error)))
}

impl Going {
    fn new(base: Base) -> Self {
        Self {
            base,
            typed: String::new(),
            answers: HashMap::new(),
            reading: Vec::new(),
            databases: BTreeSet::new(),
        }
    }

    /// The database, or for a document the collection, that the text is read in; none while a
    /// connection is to be chosen.
    #[must_use]
    pub const fn within(&self) -> Option<&Spot> {
        match &self.base {
            Base::Asks => None,
            Base::Path { spot, .. } | Base::Document { spot, .. } => Some(spot),
        }
    }

    /// Whether the text is the ID of a document, and not a path.
    #[must_use]
    pub const fn is_document(&self) -> bool {
        matches!(self.base, Base::Document { .. })
    }

    #[must_use]
    pub fn typed(&self) -> &str {
        &self.typed
    }

    fn ask(&mut self, engine: &Invoker, database: Option<&str>, prefix: &str) {
        let Some(connection) = self.within().map(|spot| spot.connection.clone()) else {
            return;
        };
        let asked = (database.map(str::to_owned), prefix.to_owned());
        let known = self.answers.contains_key(&asked);
        if known || self.reading.iter().any(|(other, _)| *other == asked) {
            return;
        }
        let reading = engine.call::<List>(ListParams {
            connection,
            database: asked.0.clone(),
            prefix: Some(asked.1.clone()),
        });
        self.reading.push((asked, reading));
    }

    /// What must be known to say how the text is read, and what completes it.
    fn ask_for_typed(&mut self, engine: &Invoker, databases: &BTreeSet<String>) {
        self.databases.clone_from(databases);
        let Base::Path { spot, .. } = &self.base else {
            return;
        };
        let here = spot.database.clone();
        let typed = self.typed.clone();
        if let Some(whole) = WholeName::of(&typed) {
            // Whether the connection has the database that it names.
            self.ask(engine, None, whole.database);
        }
        let (first, rest) = typed.split_once('/').unwrap_or((&typed, ""));
        self.ask(engine, Some(&here), &typed);
        self.ask(engine, None, first);
        if !first.is_empty() && self.is_database(first, databases) {
            // Whether it is a root collection too, by its own name or by one below it.
            self.ask(engine, Some(&here), first);
            self.ask(engine, Some(&here), &format!("{first}/"));
            if typed.contains('/') {
                self.ask(engine, Some(first), rest);
            }
        }
    }

    fn follow(&mut self, engine: &Invoker, databases: &BTreeSet<String>) {
        let ended = all_ended(&mut self.reading);
        // A database that became known gives the text another way to be read.
        if ended.is_empty() && self.databases == *databases {
            return;
        }
        for (asked, result) in ended {
            self.answers.insert(asked, result.ok());
        }
        self.ask_for_typed(engine, databases);
    }

    /// The names seen in `database` that begin with `prefix`.
    fn names(&self, database: Option<&str>, prefix: &str) -> impl Iterator<Item = &str> {
        let asked = (database.map(str::to_owned), prefix.to_owned());
        let answer = self.answers.get(&asked).and_then(Option::as_ref);
        let of_databases = database.is_none();
        let names = answer.into_iter().flat_map(|answer| &answer.names);
        names.map(move |name| {
            if of_databases {
                name.database.as_str()
            } else {
                name.path.as_str()
            }
        })
    }

    fn is_database(&self, id: &str, databases: &BTreeSet<String>) -> bool {
        databases.contains(id) || self.names(None, id).any(|name| name == id)
    }

    /// Whether `id` is a root collection of `database` that was seen; none while that is being
    /// read. What could not be read counts as seen: the user chooses then.
    fn is_root(&self, id: &str, database: &str) -> Option<bool> {
        let below = format!("{id}/");
        for prefix in [id, &below] {
            let asked = (Some(database.to_owned()), prefix.to_owned());
            let answer = self.answers.get(&asked)?;
            let Some(answer) = answer else {
                return Some(true);
            };
            let mut names = answer.names.iter();
            if names.any(|name| name.path == id || name.path.starts_with(&below)) {
                return Some(true);
            }
        }
        Some(false)
    }

    fn reads(&self, databases: &BTreeSet<String>) -> Typed {
        if self.typed.is_empty() {
            return Typed::Nothing;
        }
        let answer = |read: Result<Spot, PathError>| match read {
            Ok(spot) => Typed::Opens(spot),
            Err(error) => Typed::Refused(refused(&self.typed, error)),
        };
        match &self.base {
            Base::Asks => Typed::Nothing,
            Base::Document { spot, project } => {
                // Exactly as it was typed: a space at its end is part of an ID (FS-200).
                if let Err(rule) = check_id(&self.typed) {
                    return Typed::Refused(with_code(&tr!(
                        "This cannot be an ID: {rule}",
                        rule = segment_words(rule)
                    )));
                }
                answer(within_limits(&spot.below(&self.typed), project))
            }
            Base::Path { spot, project } => {
                if let Some(whole) = WholeName::of(&self.typed) {
                    return self.reads_whole(&whole, spot, project, databases);
                }
                let (first, rest) = match self.typed.split_once('/') {
                    Some((first, rest)) => (first, Some(rest)),
                    None => (self.typed.as_str(), None),
                };
                let asked = (None, first.to_owned());
                if !self.is_database(first, databases) {
                    if !first.is_empty() && !self.answers.contains_key(&asked) {
                        return Typed::Waits;
                    }
                    return answer(read(&self.typed, spot, project));
                }
                let database = Spot::database(&spot.connection, first);
                let there = read_end(&self.typed, rest, &database, project);
                match self.is_root(first, &spot.database) {
                    None => Typed::Waits,
                    Some(false) => answer(there),
                    Some(true) => {
                        let here = read(&self.typed, spot, project);
                        match (here, there) {
                            (Err(error), Err(_)) => Typed::Refused(refused(&self.typed, error)),
                            (Ok(one), Err(_)) | (Err(_), Ok(one)) => Typed::Opens(one),
                            (Ok(here), Ok(there)) => Typed::Either(vec![here, there]),
                        }
                    }
                }
            }
        }
    }

    /// Reads a whole name (FS-007): one of the project and of a database of the connection is
    /// the path that it ends with, and another is refused.
    fn reads_whole(
        &self,
        whole: &WholeName<'_>,
        spot: &Spot,
        project: &str,
        databases: &BTreeSet<String>,
    ) -> Typed {
        let asked = (None, whole.database.to_owned());
        let known = self.is_database(whole.database, databases);
        let answered = whole.database.is_empty() || self.answers.contains_key(&asked);
        let known = (known || answered).then_some(known);
        match read_whole(&self.typed, whole, spot, project, known) {
            None => Typed::Waits,
            Some(Ok(spot)) => Typed::Opens(spot),
            Some(Err(why)) => Typed::Refused(why),
        }
    }

    /// What completes the segment that is typed, at most [`MAX_NAMES`].
    fn completions(&self, databases: &BTreeSet<String>) -> Vec<Completion> {
        let Base::Path { spot, .. } = &self.base else {
            return Vec::new();
        };
        let typed = self.typed.as_str();
        let mut found: Vec<Completion> = Vec::new();
        let mut add = |text: String, kind, database: &str| {
            let there = found.iter().any(|other: &Completion| {
                other.text == text && other.kind == kind && other.database == database
            });
            if text != typed && !there && found.len() < MAX_NAMES {
                found.push(Completion {
                    text,
                    kind,
                    database: database.to_owned(),
                });
            }
        };
        let mut paths = |prefix: &str, before: &str, database: &str| {
            for name in self.names(Some(database), prefix) {
                let typed_so_far = name.get(prefix.len()..).unwrap_or_default();
                let more = typed_so_far.find('/').unwrap_or(typed_so_far.len());
                let whole = name.get(..prefix.len().saturating_add(more));
                let whole = whole.unwrap_or(name);
                if !whole.is_empty() {
                    let kind = spot.at(whole).kind();
                    add(format!("{before}{whole}"), kind, database);
                }
            }
        };
        paths(typed, "", &spot.database);
        if let Some((first, rest)) = typed.split_once('/')
            && self.is_database(first, databases)
        {
            paths(rest, &format!("{first}/"), first);
        }
        if !typed.contains('/') {
            let seen = self.names(None, typed);
            let known = databases.iter().map(String::as_str);
            let all: BTreeSet<&str> = seen
                .chain(known.filter(|id| id.starts_with(typed)))
                .collect();
            for id in all {
                add(id.to_owned(), SpotKind::Database, id);
            }
        }
        found
    }

    /// What there is to say of what completes the text.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        let Base::Path { spot, .. } = &self.base else {
            return None;
        };
        let here = (Some(spot.database.clone()), self.typed.clone());
        match self.answers.get(&here)? {
            None => Some(tr!(
                "The names seen before could not be read on this device. A path still opens."
            )),
            Some(answer) if answer.more => Some(tr!(
                "Not every name seen before is listed. Type more of it to find the others."
            )),
            Some(_) => None,
        }
    }
}

/// The document at `spot` when its whole name keeps the limits. The collection it is in is there
/// already, whatever the IDs above it.
fn within_limits(spot: &Spot, project: &str) -> Result<Spot, PathError> {
    let path = DocumentPath::from_text(spot.path().unwrap_or_default());
    let name = DatabaseName::new(project, &spot.database);
    if let (Some(path), Some(name)) = (path, name) {
        path.to_any().check_limits(&name)?;
    }
    Ok(spot.clone())
}

impl Front {
    fn base_of(&self, view: &ConnectionView, database: String) -> Base {
        Base::Path {
            spot: Spot::database(&view.id, database),
            project: view.project_id.clone(),
        }
    }

    /// Opens Go to path, for the database shown, or to choose a connection first.
    pub fn open_going(&mut self) {
        let base = self
            .shown()
            .and_then(|view| self.connections.get(&view.id))
            .filter(|view| is_offered(view) && usable(view))
            .map_or(Base::Asks, |view| {
                self.base_of(view, self.database_shown(view))
            });
        self.going = Some(Going::new(base));
        self.type_going("");
    }

    /// Asks for the ID of a document in the collection at `spot`.
    pub fn open_going_to_document(&mut self, spot: Spot) {
        if self.says_why_away(&spot.connection) {
            return;
        }
        let Some(view) = self.connections.get(&spot.connection) else {
            return;
        };
        let project = view.project_id.clone();
        self.going = Some(Going::new(Base::Document { spot, project }));
    }

    #[must_use]
    pub const fn going(&self) -> Option<&Going> {
        self.going.as_ref()
    }

    pub fn close_going(&mut self) {
        if let Some(going) = self.going.take() {
            for (_, reading) in going.reading {
                reading.cancel();
            }
        }
    }

    /// The connections to choose from before a path is typed, that `text` finds.
    #[must_use]
    pub fn going_connections(&self, text: &str) -> Vec<&ConnectionView> {
        let listed = self.connections.listed().iter();
        listed
            .filter(|view| is_offered(view) && usable(view) && matches(view, text))
            .collect()
    }

    /// The path that is typed is one of this connection, in its default database.
    pub fn choose_going_connection(&mut self, id: &str) {
        let Some(view) = self.connections.get(id) else {
            return;
        };
        let base = self.base_of(view, view.default_database.clone());
        self.close_going();
        self.going = Some(Going::new(base));
        self.type_going("");
    }

    /// The databases of the connection that Go to path is about, as far as they are known here.
    fn going_databases(&self) -> BTreeSet<String> {
        let mut ids = BTreeSet::from([DEFAULT_DATABASE_ID.to_owned()]);
        let Some(within) = self.going.as_ref().and_then(Going::within) else {
            return ids;
        };
        ids.insert(within.database.clone());
        if let Some(view) = self.connections.get(&within.connection) {
            ids.insert(view.default_database.clone());
            let own = view.resources.iter();
            let own = own.filter(|one| one.kind == ResourceKindName::FirestoreDatabase);
            ids.extend(own.map(|one| one.name.clone()));
        }
        let tabs = self.workspace.tabs().into_iter();
        let shown = tabs.filter_map(|tab| Spot::of(&tab.visit().place));
        let shown = shown.filter(|spot| spot.connection == within.connection);
        ids.extend(shown.map(|spot| spot.database));
        let listed = self.firestore.databases(&within.connection);
        let listed = listed.into_iter().flat_map(|databases| databases.all());
        ids.extend(listed.map(|database| database.id.clone()));
        ids
    }

    /// `text` is what is typed now. Names are read on this device; nothing is requested.
    pub fn type_going(&mut self, text: &str) {
        let databases = self.going_databases();
        if let Some(going) = &mut self.going {
            text.clone_into(&mut going.typed);
            going.ask_for_typed(&self.engine, &databases);
        }
    }

    pub(super) fn follow_going(&mut self) {
        let databases = self.going_databases();
        if let Some(going) = &mut self.going {
            going.follow(&self.engine, &databases);
        }
    }

    /// The place that `text` names when it is typed over the path of `spot`: a path in the same
    /// database, the database itself for an empty one, or what a whole name says. One slash at
    /// either end is taken for the user being on the way to a document. Which other databases
    /// there are decides nothing here: that is asked in Go to path.
    ///
    /// # Errors
    ///
    /// The rule that the path breaks, and where, in words (FS-007, UX-026).
    pub fn typed_place(&self, spot: &Spot, text: &str) -> Result<Spot, String> {
        let root = Spot::database(&spot.connection, &spot.database);
        let view = self.connections.known(&spot.connection);
        let project = view
            .map(|view| view.project_id.as_str())
            .unwrap_or_default();
        if let Some(whole) = WholeName::of(text) {
            let known = self.known_databases(&spot.connection);
            let known = known.iter().any(|id| id == whole.database);
            // What is known is known at once here.
            return read_whole(text, &whole, spot, project, Some(known)).unwrap_or(Ok(root));
        }
        let text = text.strip_prefix('/').unwrap_or(text);
        let text = text.strip_suffix('/').unwrap_or(text);
        if text.is_empty() {
            return Ok(root);
        }
        read(text, &root, project).map_err(|error| refused(text, error))
    }

    /// What the text that is typed names.
    #[must_use]
    pub fn going_to(&self) -> Typed {
        let databases = self.going_databases();
        let going = self.going.as_ref();
        going.map_or(Typed::Nothing, |going| going.reads(&databases))
    }

    /// What completes the text that is typed.
    #[must_use]
    pub fn going_completions(&self) -> Vec<Completion> {
        let databases = self.going_databases();
        let going = self.going.as_ref();
        going.map_or_else(Vec::new, |going| going.completions(&databases))
    }
}
