//! A change of the log as the Activity view shows it (JOB-121): what was changed in each document,
//! as far as the log still holds it, and what became of one whose outcome is not known (JOB-132).

use std::collections::VecDeque;

use firecraft_engine::commands::activity::{BeforeView, EntryView, GetOutput, OutcomeName};
use firecraft_engine::commands::firestore::{GetDocument, GetOutput as Read, GetParams};
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::writes::{FIELD_COUNT, UPDATE_MASK};
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, DocumentPath, FieldPath, Map, Timestamp, Value};
use firecraft_model::json::{Style, Value as Json, write};
use firecraft_model::typed_json::decode;

use super::query::index::{member, part_of};
use super::rows;
use super::running::{Reader, Running};
use super::spot::Spot;
use super::versions::{Version, set_at, value_at};
use super::way::Way;
use super::words;
use super::writing::{Landed, Now};
use crate::app::connections;
use crate::app::view::{ErrorReport, report, said};
use crate::tokens::data::{KEPT_TEXT, READ_AGAIN_AT_A_TIME};
use crate::wire;

/// A change of the log as it was shown when something was asked of it. What is asked is done to
/// this one, as it was shown, or not at all.
#[derive(Clone, PartialEq, Eq)]
pub struct Logged {
    pub entry: u64,
    pub connection: String,
    pub project: String,
    pub database: String,
    /// The documents that it changed.
    pub paths: Vec<String>,
    /// What undoing it is: undoing an undo makes the change again.
    pub way: Way,
    pub(super) outcome: OutcomeName,
    /// It could be undone, by what was shown.
    pub undoable: bool,
}

/// The rest is the project's (SEC-091).
impl std::fmt::Debug for Logged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(wire!("logged")).field(&self.entry).finish()
    }
}

impl Logged {
    /// The change of `entry`; none for one of no database.
    #[must_use]
    pub fn of(entry: &EntryView, way: Way) -> Option<Self> {
        Some(Self {
            entry: entry.entry,
            connection: entry.connection.clone(),
            project: entry.project.clone(),
            database: entry.database.clone()?,
            paths: entry.targets.clone(),
            way,
            outcome: entry.outcome,
            undoable: entry.undoable && entry.connection_saved,
        })
    }

    pub(super) fn this(&self) -> Option<DatabaseName> {
        DatabaseName::new(&self.project, &self.database)
    }
}

/// What a document held, as far as the log tells.
#[derive(Clone, PartialEq)]
pub enum Told {
    /// It held this; none is that there was no document.
    Is(Option<Map>),
    /// The log does not hold it.
    Not,
}

/// The fields are the project's data (SEC-091).
impl std::fmt::Debug for Told {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Is(Some(_)) => wire!("held"),
            Self::Is(None) => wire!("absent"),
            Self::Not => wire!("not_kept"),
        })
    }
}

/// What a change did to one document.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub before: Told,
    /// What the change was to leave.
    pub after: Told,
}

/// One value of a set of fields that was written.
enum Written {
    /// Leaves the fields, and these only.
    Whole(Map),
    /// Leaves what was there, with the values at these paths, or without them.
    At(Vec<(FieldPath, Option<Value>)>),
    /// Gives a field another name; which of the two it had is told by the document.
    Renamed(FieldPath, FieldPath),
    /// Leaves no document.
    Gone,
    Unknown,
}

fn texts(json: Option<&Json>) -> Vec<&str> {
    let Some(Json::Array(items)) = json else {
        return Vec::new();
    };
    let texts = items.iter().filter_map(|item| match item {
        Json::String(text) => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// The paths of `json`; none unless each of them is one.
fn paths(json: Option<&Json>) -> Option<Vec<FieldPath>> {
    let texts = texts(json);
    let paths = texts.iter().map(|text| FieldPath::parse(text).ok());
    paths
        .collect::<Option<Vec<_>>>()
        .filter(|it| !it.is_empty())
}

/// What the change with these parameters wrote. The log cuts long parameters, and leaves the
/// values out while no earlier versions are kept: they do not tell then.
fn written(command: &str, parameters: &str, this: &DatabaseName) -> Written {
    if command.starts_with(wire!("firestore.documents.delete")) {
        return Written::Gone;
    }
    let Some(json) = part_of(parameters) else {
        return Written::Unknown;
    };
    if command == wire!("firestore.documents.update_many") {
        let values = match member(&json, wire!("values")) {
            None => Some(Vec::new()),
            Some(Json::Array(values)) => values.iter().map(|it| decode(it, this).ok()).collect(),
            Some(_) => None,
        };
        let fields = paths(member(&json, wire!("fields")));
        // Without its value an added field cannot be told from a removed one.
        let hidden = member(&json, FIELD_COUNT).is_some();
        let (Some(values), Some(fields), false) = (values, fields, hidden) else {
            return Written::Unknown;
        };
        return match (values.as_slice(), fields.as_slice()) {
            ([value], [field]) => Written::At(vec![(field.clone(), Some(value.clone()))]),
            ([], [field]) => Written::At(vec![(field.clone(), None)]),
            ([], [one, other]) => Written::Renamed(one.clone(), other.clone()),
            _ => Written::Unknown,
        };
    }
    let fields = member(&json, wire!("fields")).and_then(|it| decode(it, this).ok());
    let Some(Value::Map(fields)) = fields else {
        return Written::Unknown;
    };
    if command == wire!("firestore.documents.create") {
        return Written::Whole(fields);
    }
    if command != wire!("firestore.documents.update") {
        return Written::Unknown;
    }
    match member(&json, UPDATE_MASK) {
        None => Written::Whole(fields),
        mask => paths(mask).map_or(Written::Unknown, |mask| {
            let at = mask.into_iter().map(|path| {
                let value = value_at(&fields, &path).cloned();
                (path, value)
            });
            Written::At(at.collect())
        }),
    }
}

impl Written {
    fn after(&self, before: &Told) -> Told {
        let change = match self {
            Self::Whole(fields) => return Told::Is(Some(fields.clone())),
            Self::Gone => return Told::Is(None),
            Self::Unknown => return Told::Not,
            Self::At(_) | Self::Renamed(..) => self,
        };
        let Told::Is(Some(before)) = before else {
            return Told::Not;
        };
        let mut after = before.clone();
        match change {
            Self::Renamed(one, other) => {
                let (from, to) = match (value_at(before, one), value_at(before, other)) {
                    (Some(_), None) => (one, other),
                    (None, Some(_)) => (other, one),
                    _ => return Told::Not,
                };
                let value = value_at(before, from).cloned();
                set_at(&mut after, from.segments(), None);
                set_at(&mut after, to.segments(), value);
            }
            Self::At(values) => {
                for (path, value) in values {
                    set_at(&mut after, path.segments(), value.clone());
                }
            }
            _ => {}
        }
        Told::Is(Some(after))
    }
}

/// The document as it was, with when it was last changed.
fn image(kept: &BeforeView, this: &DatabaseName) -> Option<(Option<Map>, Option<Timestamp>)> {
    let Some(text) = &kept.document else {
        return Some((None, None));
    };
    let document = rows::document(text, this)?;
    Some((Some(document.fields), document.update_time))
}

/// What the change of `detail` did to the documents at `paths`, in their order.
#[must_use]
pub fn parts(detail: &GetOutput, this: &DatabaseName, paths: &[String]) -> Vec<Part> {
    let written = written(&detail.change.command, &detail.parameters, this);
    let parts = paths.iter().map(|path| {
        let mut before = detail.before.iter();
        let before = before.find(|it| it.path == *path);
        let before = before.and_then(|it| image(it, this));
        let before = before.map_or(Told::Not, |(fields, _)| Told::Is(fields));
        Part {
            after: written.after(&before),
            before,
        }
    });
    parts.collect()
}

// ----- looking up -------------------------------------------------------------------------------

/// What the documents of a change are, beside what the log holds of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// As they were before it.
    pub before: usize,
    /// As it was to leave them.
    pub left: usize,
    /// Neither, or it cannot be told.
    pub other: usize,
}

impl Found {
    /// What that says of the change.
    #[must_use]
    pub fn words(&self) -> String {
        match (self.before, self.left, self.other) {
            (before, 0, 0) => tr!(
                one: "{count} document was read. It is as it was before the change: the change was \
                      not made when this was looked up, or was put back since.",
                other: "{count} documents were read. All are as they were before the change: it \
                        was not made when this was looked up, or was put back since.",
                count = before
            ),
            (0, left, 0) => tr!(
                one: "{count} document was read. It is as the change was to leave it: the change \
                      was made.",
                other: "{count} documents were read. All are as the change was to leave them: it \
                        was made.",
                count = left
            ),
            (before, left, other) => tr!(
                "The documents were read. As before the change: {before}. As the change was to \
                 leave them: {left}. Neither, or not told by what is kept here: {other}. Others \
                 changed them since, or the change was made and is not kept whole.",
                before = before,
                left = left,
                other = other
            ),
        }
    }
}

/// The documents of a change of the log are read, to find out what became of it.
pub struct Looking {
    pub logged: Logged,
    this: DatabaseName,
    /// What is left to read, with what the log holds of each.
    left: VecDeque<(String, Part, Option<Timestamp>)>,
    running: Vec<(String, Part, Option<Timestamp>, Running<Read>)>,
    found: Found,
    /// Why it is still not known.
    pub failed: Option<ErrorReport>,
}

/// Why the documents of `logged` cannot be read through `view`.
#[must_use]
pub fn why_not_read(view: Option<&ConnectionView>, logged: &Logged) -> Option<String> {
    let Some(view) = view else {
        return Some(tr!("Its connection is not saved any more."));
    };
    if view.project_id != logged.project {
        return Some(tr!(
            "The connection leads to another project now than when the change was made."
        ));
    }
    (!connections::usable(view))
        .then(|| tr!("The connection cannot be used now. Its overview says why."))
}

impl Looking {
    /// Begins to read the documents of `detail`; none when they cannot be told.
    pub(super) fn begin(engine: &Reader, logged: Logged, detail: &GetOutput) -> Option<Self> {
        let this = logged.this()?;
        let parts = parts(detail, &this, &logged.paths);
        let left = logged.paths.iter().zip(parts).map(|(path, part)| {
            let mut before = detail.before.iter();
            let time = before
                .find(|it| it.path == *path)
                .and_then(|it| image(it, &this)?.1);
            (path.clone(), part, time)
        });
        let mut looking = Self {
            left: left.collect(),
            logged,
            this,
            running: Vec::new(),
            found: Found::default(),
            failed: None,
        };
        looking.read_on(engine);
        Some(looking)
    }

    fn read_on(&mut self, engine: &Reader) {
        while self.running.len() < READ_AGAIN_AT_A_TIME
            && let Some((path, part, time)) = self.left.pop_front()
        {
            let running = engine.call::<GetDocument>(GetParams {
                connection: self.logged.connection.clone(),
                database: Some(self.logged.database.clone()),
                path: path.clone(),
            });
            self.running.push((path, part, time, running));
        }
    }

    #[must_use]
    pub fn is_reading(&self) -> bool {
        self.failed.is_none() && !(self.running.is_empty() && self.left.is_empty())
    }

    /// What was found, once every document was read.
    #[must_use]
    pub fn found(&self) -> Option<Found> {
        (self.failed.is_none() && !self.is_reading()).then_some(self.found)
    }

    /// Takes in what was read, which every view then shows. Whether anything was.
    pub(super) fn follow(&mut self, engine: &Reader, landed: &mut Vec<Landed>) -> bool {
        let mut answers = Vec::new();
        self.running.retain_mut(|(path, part, time, running)| {
            let Some(result) = running.ended() else {
                return true;
            };
            answers.push((path.clone(), part.clone(), *time, result));
            false
        });
        let ended = !answers.is_empty();
        for (path, part, time, result) in answers {
            let now = match result {
                Ok(output) => match &output.document {
                    None => Ok(None),
                    Some(json) => rows::document(&json.to_string(), &self.this)
                        .and_then(Version::of)
                        .map(|(_, version)| Some(version))
                        .ok_or_else(|| {
                            said(tr!(
                                "A document arrived in a form this version cannot read."
                            ))
                        }),
                },
                Err(error) => {
                    let what = tr!("It is still not known: a document could not be read.");
                    Err(words::refusal(&error, &what, words::Sought::Documents))
                }
            };
            let now = match now {
                Ok(now) => now,
                Err(report) => {
                    self.failed = Some(report);
                    self.left.clear();
                    self.running.clear();
                    return ended;
                }
            };
            let fields = now.as_ref().map(|now| &now.fields);
            let is = |kept: &Told| matches!(kept, Told::Is(it) if it.as_ref() == fields);
            let same = time.is_some() && now.as_ref().map(|now| now.updated) == time;
            let count = if same {
                &mut self.found.before
            } else if is(&part.after) {
                &mut self.found.left
            } else if is(&part.before) {
                &mut self.found.before
            } else {
                &mut self.found.other
            };
            *count = count.saturating_add(1);
            if let Some(document) = DocumentPath::from_text(&path) {
                let base = Spot::database(&self.logged.connection, &self.logged.database);
                landed.push(Landed {
                    spot: base.at(&path),
                    this: self.this.clone(),
                    path: document,
                    now: now.map_or(Now::Gone, Now::Is),
                });
            }
        }
        self.read_on(engine);
        ended
    }
}

/// A document as the log keeps it, laid out, and whether that is all of it.
#[must_use]
pub fn before_text(kept: &str) -> (String, bool) {
    let text = part_of(kept).map_or_else(
        || kept.to_owned(),
        |json| {
            let fields = member(&json, wire!("data")).unwrap_or(&json);
            write(fields, Style::Indented)
        },
    );
    let whole = text.chars().count() <= KEPT_TEXT;
    let shown = if whole {
        text
    } else {
        text.chars().take(KEPT_TEXT).collect()
    };
    (shown, whole)
}

/// What the change was asked for with, laid out where the log kept it whole.
#[must_use]
pub fn parameters(detail: &GetOutput) -> String {
    part_of(&detail.parameters).map_or_else(
        || detail.parameters.clone(),
        |json| write(&json, Style::Indented),
    )
}

/// Why the log could not be read, for `what`.
#[must_use]
pub fn unread(error: &firecraft_model::Error, what: &str) -> ErrorReport {
    let mut report = report(error, what);
    report.next_step = tr!("Try again. Settings, Data says how the saved data is.");
    report
}
