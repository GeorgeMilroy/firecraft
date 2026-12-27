//! A change of the log as the Activity view shows it (JOB-121): what was changed in each document,
//! as far as the log still holds it, and what became of one whose outcome is not known (JOB-132).

use std::collections::BTreeMap;

use firecraft_engine::LeadsTo;
use firecraft_engine::commands::activity::{EntryView, GetOutput, LookUpOutput, OutcomeName};
use firecraft_engine::connections::emulators::AddressView;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Map};
use firecraft_model::json::{Style, write};

use super::check;
use super::query::index::{member, part_of};
use super::rows;
use super::running::{Reader, Running};
use super::spot::Spot;
use super::way::Way;
use super::writing::{Landed, Now, Target};
use crate::app::connections;
use crate::app::view::{ErrorReport, report};
use crate::tokens::data::KEPT_TEXT;
use crate::wire;

/// A change of the log as it was shown when something was asked of it. What is asked is done to
/// this one, as it was shown, or not at all.
#[derive(Clone, PartialEq, Eq)]
pub struct Logged {
    pub entry: u64,
    pub connection: String,
    pub project: String,
    /// The emulator that it was sent to, where the log says one.
    emulator: Option<AddressView>,
    pub database: String,
    /// The documents that it changed.
    pub paths: Vec<String>,
    /// What undoing it is: undoing an undo makes the change again.
    pub way: Way,
    pub(super) outcome: OutcomeName,
    /// It could be undone, by what was shown.
    pub undoable: bool,
    /// Its connection as it was shown, named and tagged as it is today; none once it is removed.
    pub today: Option<Target>,
}

/// The rest is the project's (SEC-091).
impl std::fmt::Debug for Logged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(wire!("logged")).field(&self.entry).finish()
    }
}

impl Logged {
    /// The change of `entry`, whose connection is `view` today; none for one of no database.
    #[must_use]
    pub fn of(entry: &EntryView, way: Way, view: Option<&ConnectionView>) -> Option<Self> {
        let database = entry.database.clone()?;
        Some(Self {
            today: view.map(|view| Target::of(view, &database)),
            entry: entry.entry,
            connection: entry.connection.clone(),
            project: entry.project.clone(),
            emulator: entry.emulator.clone(),
            database,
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

/// The fields of a document as the log keeps them.
fn fields(text: &str, this: &DatabaseName) -> Option<Map> {
    rows::document(text, this).map(|document| document.fields)
}

fn told(kept: Option<&Option<String>>, this: &DatabaseName) -> Told {
    match kept {
        None => Told::Not,
        Some(None) => Told::Is(None),
        Some(Some(text)) => fields(text, this).map_or(Told::Not, |fields| Told::Is(Some(fields))),
    }
}

/// What the change of `detail` did to the documents at `paths`, in their order.
#[must_use]
pub fn parts(detail: &GetOutput, this: &DatabaseName, paths: &[String]) -> Vec<Part> {
    let before = detail.before.iter().map(|it| (&*it.path, &it.document));
    let before: BTreeMap<&str, _> = before.collect();
    let after = detail.after.iter().map(|it| (&*it.path, &it.document));
    let after: BTreeMap<&str, _> = after.collect();
    let parts = paths.iter().map(|path| Part {
        before: told(before.get(&**path).copied(), this),
        after: told(after.get(&**path).copied(), this),
    });
    parts.collect()
}

// ----- looking up -------------------------------------------------------------------------------

/// What the log found out of a change, by how its documents are now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// Whether the change was made, once that is known.
    pub made: Option<bool>,
    /// The documents as they were before it.
    pub before: usize,
    /// Those as it was to leave them.
    pub left: usize,
    /// Those that are neither.
    pub other: usize,
    /// Those of which it cannot be told.
    pub silent: usize,
    /// Why the log does not say what the documents seem to, as it names it.
    pub open: Option<&'static str>,
    /// The code of the error of an outcome that the log could not take.
    pub code: Option<String>,
}

impl Found {
    pub(super) fn of(output: &LookUpOutput) -> Self {
        let count = |state: &str| {
            let documents = output.documents.iter();
            documents.filter(|it| it.state == state).count()
        };
        Self {
            made: output.made,
            before: count(wire!("as_before")),
            left: count(wire!("as_left")),
            other: count(wire!("changed")),
            silent: count(wire!("not_told")),
            open: output.open,
            code: output.code.clone(),
        }
    }

    /// Why documents that are as before do not say that the change was never made.
    fn why_open(&self) -> Option<String> {
        let open = self.open?;
        if open == wire!("undone") {
            Some(tr!(
                "An undo of the change was made, or may have been, and leaves them like that too."
            ))
        } else if open == wire!("written_since") {
            Some(tr!(
                "A later change in the activity log wrote the same, or may have, and can have put \
                 that back."
            ))
        } else if open == wire!("later_unreadable") {
            Some(tr!(
                "A later entry of the activity log cannot be read, and can be one that put that \
                 back."
            ))
        } else {
            None
        }
    }

    /// What that says of the change, and whether the log holds it.
    #[must_use]
    pub fn words(&self) -> String {
        let said = self.said();
        match check::unkept(self.open, self.code.as_deref()) {
            Some(more) => format!("{said} {more}"),
            None => said,
        }
    }

    fn said(&self) -> String {
        let read = [self.before, self.left, self.other, self.silent];
        let read = read.into_iter().fold(0, usize::saturating_add);
        match self.made {
            Some(true) if self.left < read || read == 0 => {
                tr!("The change was made: the log knows it by now.")
            }
            Some(false) if self.before < read || read == 0 => {
                tr!("The change was not made: the log knows it by now.")
            }
            Some(true) => tr!(
                one: "{count} document was read. It is as the change was to leave it: the change \
                      was made.",
                other: "{count} documents were read. All are as the change was to leave them: it \
                        was made.",
                count = read
            ),
            Some(false) => tr!(
                one: "{count} document was read. It is as it was before the change: the change was \
                      not made when this was looked up.",
                other: "{count} documents were read. All are as they were before the change: it \
                        was not made when this was looked up.",
                count = read
            ),
            None if read == 0 && self.open.is_some() => tr!(
                "An undo of the change was made, so its documents do not tell what became of it."
            ),
            None if read == 0 => tr!(
                "The log keeps nothing of this change to compare its documents with, so it cannot \
                 tell whether it was made. Look at them."
            ),
            None if self.before == read => {
                let said = tr!(
                    "The documents were read, and are as they were before the change. That does \
                     not tell whether it was made."
                );
                match self.why_open() {
                    Some(why) => format!("{said} {why}"),
                    None => said,
                }
            }
            None => tr!(
                "The documents were read, and do not tell whether the change was made. As before \
                 it: {before}. As it was to leave them: {left}. Changed by others since: {other}. \
                 Not told by what is kept here: {silent}. Look at them.",
                before = self.before,
                left = self.left,
                other = self.other,
                silent = self.silent
            ),
        }
    }
}

/// The log is asked what became of one of its changes.
pub struct Looking {
    pub logged: Logged,
    this: DatabaseName,
    running: Option<Running<LookUpOutput>>,
    found: Option<Found>,
    /// Why it is still not known.
    pub failed: Option<ErrorReport>,
}

/// Why the documents of `logged` cannot be read through `view`: those at the same paths elsewhere
/// say nothing of it (JOB-140). Without a view it is what [`Connections::view`] gave.
///
/// [`Connections::view`]: crate::app::connections::Connections::view
#[must_use]
pub fn why_not_read(view: Result<&ConnectionView, String>, logged: &Logged) -> Option<String> {
    let view = match view {
        Ok(view) => view,
        Err(why) => return Some(why),
    };
    if view.project_id != logged.project {
        return Some(tr!(
            "The connection leads to another project now than when the change was made."
        ));
    }
    let sent_to = logged.emulator.as_ref();
    if sent_to.is_some() && sent_to != LeadsTo::of(view).emulator() {
        return Some(tr!(
            "The connection does not lead to the emulator that the change was sent to."
        ));
    }
    (!connections::usable(view))
        .then(|| tr!("The connection cannot be used now. Its overview says why."))
}

impl Looking {
    /// Asks what became of `logged`; none when it names no database that there can be, or its
    /// connection is gone.
    pub(super) fn begin(engine: &Reader, logged: Logged) -> Option<Self> {
        let base = Spot::database(&logged.connection, &logged.database);
        let to = logged.today.as_ref()?.to();
        let running = check::ask(engine, (&base, to), logged.entry, logged.paths.len());
        Some(Self {
            this: logged.this()?,
            logged,
            running: Some(running),
            found: None,
            failed: None,
        })
    }

    #[must_use]
    pub const fn is_reading(&self) -> bool {
        self.running.is_some()
    }

    /// What was found, once every document was read.
    #[must_use]
    pub const fn found(&self) -> Option<&Found> {
        self.found.as_ref()
    }

    /// Takes in what was read, which every view then shows: whether anything was, and what the log
    /// found.
    pub(super) fn follow(&mut self, landed: &mut Vec<Landed>) -> (bool, Option<LookUpOutput>) {
        let Some(result) = self.running.as_mut().and_then(Running::ended) else {
            return (false, None);
        };
        self.running = None;
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                let what = tr!("It is still not known: the documents could not be read.");
                self.failed = Some(check::failed(&error, &what));
                return (true, None);
            }
        };
        self.found = Some(Found::of(&output));
        let Some(today) = &self.logged.today else {
            return (true, Some(output));
        };
        let base = Spot::database(&self.logged.connection, &self.logged.database);
        let gone = check::time_of(output.gone_at.as_ref());
        for document in &output.documents {
            let now = check::version_of(document, &self.this);
            if let (Some(path), Ok(now)) = (DocumentPath::from_text(&document.path), now) {
                landed.push(Landed {
                    spot: base.at(&document.path),
                    to: today.to().clone(),
                    this: self.this.clone(),
                    path,
                    now: now.map_or(Now::Gone(gone), Now::Is),
                });
            }
        }
        (true, Some(output))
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
